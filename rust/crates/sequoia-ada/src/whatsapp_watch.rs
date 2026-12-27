//! Lightweight mtime-gated WhatsApp favorite watcher, pending alert cache,
//! and proactive Spanish voice speaker (no extra daemon process).
//!
//! Intentionally does NOT silence alerts during Pomodoro or Social Lock.

use crate::classify::fold_text;
use crate::exec::{run_cmd_timeout, AdaConfig};
use regex::Regex;
use sequoia_core::config::home_dir;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::fs;
use std::io::ErrorKind;
use std::os::raw::{c_char, c_double, c_int};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const COCOA_EPOCH_OFFSET: f64 = 978_307_200.0;
const REAL_MEDIA_TYPES: &str = "(1, 2, 3, 4, 5, 7, 8, 11, 13, 14, 15, 38, 46, 59)";
pub const WA_PENDING_TTL_SECS: f64 = 60.0;

// ── Minimal libsqlite3 FFI (read-only) ───────────────────────────────────────

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_NULL: c_int = 5;
const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
const SQLITE_OPEN_URI: c_int = 0x0000_0040;

enum Sqlite3 {}
enum Sqlite3Stmt {}

#[link(name = "sqlite3")]
extern "C" {
    fn sqlite3_open_v2(
        filename: *const c_char,
        pp_db: *mut *mut Sqlite3,
        flags: c_int,
        z_vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut Sqlite3) -> c_int;
    fn sqlite3_busy_timeout(db: *mut Sqlite3, ms: c_int) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut Sqlite3,
        z_sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut *mut Sqlite3Stmt,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut Sqlite3Stmt, idx: c_int, val: i64) -> c_int;
    fn sqlite3_step(stmt: *mut Sqlite3Stmt) -> c_int;
    fn sqlite3_column_type(stmt: *mut Sqlite3Stmt, i_col: c_int) -> c_int;
    fn sqlite3_column_text(stmt: *mut Sqlite3Stmt, i_col: c_int) -> *const u8;
    fn sqlite3_column_int64(stmt: *mut Sqlite3Stmt, i_col: c_int) -> i64;
    fn sqlite3_column_double(stmt: *mut Sqlite3Stmt, i_col: c_int) -> c_double;
    fn sqlite3_finalize(stmt: *mut Sqlite3Stmt) -> c_int;
}

struct RoDb(*mut Sqlite3);
impl Drop for RoDb {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sqlite3_close(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

struct RoStmt(*mut Sqlite3Stmt);
impl Drop for RoStmt {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sqlite3_finalize(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

impl RoDb {
    fn open_readonly(path: &Path) -> Option<Self> {
        let enc = percent_encode_path(&path.to_string_lossy());
        for suffix in ["?mode=ro", "?mode=ro&immutable=1"] {
            let c_uri = CString::new(format!("file:{}{}", enc, suffix)).ok()?;
            let mut db_ptr: *mut Sqlite3 = ptr::null_mut();
            let rc = unsafe {
                sqlite3_open_v2(
                    c_uri.as_ptr(),
                    &mut db_ptr,
                    SQLITE_OPEN_READONLY | SQLITE_OPEN_URI,
                    ptr::null(),
                )
            };
            let db = RoDb(db_ptr);
            if rc != SQLITE_OK {
                continue;
            }
            unsafe { sqlite3_busy_timeout(db.0, 2000) };
            if let Some(stmt) = db.prepare("SELECT 1 FROM sqlite_master LIMIT 1") {
                let s = stmt.step();
                if s == SQLITE_ROW || s == SQLITE_DONE {
                    return Some(db);
                }
            }
        }
        None
    }

    fn prepare(&self, sql: &str) -> Option<RoStmt> {
        let c_sql = CString::new(sql).ok()?;
        let mut p: *mut Sqlite3Stmt = ptr::null_mut();
        let rc = unsafe { sqlite3_prepare_v2(self.0, c_sql.as_ptr(), -1, &mut p, ptr::null_mut()) };
        if rc == SQLITE_OK && !p.is_null() {
            Some(RoStmt(p))
        } else {
            None
        }
    }

    fn table_columns(&self, name: &str) -> HashSet<String> {
        let mut set = HashSet::new();
        if let Some(stmt) = self.prepare(&format!("PRAGMA table_info({})", name)) {
            while stmt.step() == SQLITE_ROW {
                if let Some(col) = stmt.col_text(1) {
                    set.insert(col);
                }
            }
        }
        set
    }
}

impl RoStmt {
    fn bind_i64(&self, idx: c_int, val: i64) {
        unsafe { sqlite3_bind_int64(self.0, idx, val) };
    }
    fn step(&self) -> c_int {
        unsafe { sqlite3_step(self.0) }
    }
    fn col_text(&self, idx: c_int) -> Option<String> {
        unsafe {
            if sqlite3_column_type(self.0, idx) == SQLITE_NULL {
                return None;
            }
            let p = sqlite3_column_text(self.0, idx);
            if p.is_null() {
                None
            } else {
                Some(CStr::from_ptr(p as *const c_char).to_string_lossy().into_owned())
            }
        }
    }
    fn col_i64(&self, idx: c_int) -> i64 {
        unsafe {
            if sqlite3_column_type(self.0, idx) == SQLITE_NULL {
                0
            } else {
                sqlite3_column_int64(self.0, idx)
            }
        }
    }
    fn col_f64(&self, idx: c_int) -> f64 {
        unsafe {
            if sqlite3_column_type(self.0, idx) == SQLITE_NULL {
                0.0
            } else {
                sqlite3_column_double(self.0, idx)
            }
        }
    }
}

// ── Config & Pending Alert Persistence ───────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaFavConfig {
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_poll")]
    pub poll_seconds: u64,
    #[serde(default)]
    pub announce_preview: bool,
    #[serde(default = "default_true")]
    pub conversational_read: bool,
}

fn default_true() -> bool {
    true
}
fn default_poll() -> u64 {
    30
}

impl Default for WaFavConfig {
    fn default() -> Self {
        Self {
            favorites: Vec::new(),
            enabled: true,
            poll_seconds: 30,
            announce_preview: false,
            conversational_read: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WaAlert {
    pub name: String,
    #[serde(default)]
    pub jid: String,
    pub preview: String,
    #[serde(default)]
    pub pk: i64,
    #[serde(default)]
    pub timestamp: i64,
}

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn default_favorites_path() -> PathBuf {
    home_dir()
        .join(".config")
        .join("sequoia-ada")
        .join("whatsapp_favorites.json")
}

pub fn default_seen_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("whatsapp_seen.json")
}

pub fn default_pending_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("whatsapp_pending.json")
}

fn shared_dir() -> PathBuf {
    home_dir()
        .join("Library")
        .join("Group Containers")
        .join("group.net.whatsapp.WhatsApp.shared")
}

fn atomic_write_json(path: &Path, val: &Value) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(text) = serde_json::to_string_pretty(val) {
        if fs::write(&tmp, text).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

pub fn load_wa_fav_config(path: &Path) -> WaFavConfig {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(mut cfg) = serde_json::from_str::<WaFavConfig>(&raw) {
            cfg.favorites = cfg
                .favorites
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            cfg.poll_seconds = cfg.poll_seconds.clamp(10, 300);
            return cfg;
        }
    }
    WaFavConfig::default()
}

pub fn save_pending_wa_alert(alerts: &[WaAlert], path: &Path) {
    let val = json!({
        "created_at": now_unix(),
        "alerts": alerts,
    });
    atomic_write_json(path, &val);
}

pub fn load_pending_wa_alert(path: &Path, ttl_secs: f64) -> Vec<WaAlert> {
    let raw = match fs::read_to_string(path) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let val: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let created = val.get("created_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if ttl_secs > 0.0 && (now_unix() - created) > ttl_secs {
        return Vec::new();
    }
    val.get("alerts")
        .and_then(|v| serde_json::from_value::<Vec<WaAlert>>(v.clone()).ok())
        .unwrap_or_default()
}

pub fn clear_pending_wa_alert(path: &Path) {
    let _ = fs::remove_file(path);
}

pub fn format_wa_alert(alerts: &[WaAlert], announce_preview: bool, ask_to_read: bool) -> String {
    if alerts.is_empty() {
        return String::new();
    }
    if alerts.len() == 1 {
        let name = if alerts[0].name.is_empty() {
            "un contacto favorito"
        } else {
            &alerts[0].name
        };
        let msg = format!("Te escribió {} por WhatsApp.", name);
        let preview = alerts[0].preview.trim();
        if announce_preview && !preview.is_empty() {
            return format!("{} Dice: {}", msg, preview);
        }
        if ask_to_read {
            return format!("{} ¿Quieres que te lo lea?", msg);
        }
        return msg;
    }
    if alerts.len() == 2 {
        let msg = format!(
            "Te escribieron {} y {} por WhatsApp.",
            alerts[0].name, alerts[1].name
        );
        return if ask_to_read && !announce_preview {
            format!("{} ¿Quieres que te los lea?", msg)
        } else {
            msg
        };
    }
    let rest = alerts.len() - 2;
    let msg = format!(
        "Tienes mensajes nuevos en WhatsApp de {}, {} y otros {}.",
        alerts[0].name, alerts[1].name, rest
    );
    if ask_to_read && !announce_preview {
        format!("{} ¿Quieres que te los lea?", msg)
    } else {
        msg
    }
}

// ── Watcher Helpers ──────────────────────────────────────────────────────────

fn is_favorite_name(chat_name: &str, favorites: &[String]) -> bool {
    let chat_f = fold_text(chat_name);
    if chat_f.is_empty() {
        return false;
    }
    for fav in favorites {
        let fav_f = fold_text(fav);
        if fav_f.is_empty() {
            continue;
        }
        if fav_f == chat_f {
            return true;
        }
        if fav_f.chars().count() >= 2
            && chat_f.chars().count() >= 2
            && (chat_f.contains(&fav_f) || fav_f.contains(&chat_f))
        {
            return true;
        }
    }
    false
}

fn cocoa_to_unix(val: f64) -> f64 {
    if val <= 0.0 || !val.is_finite() {
        return 0.0;
    }
    let num = if val > 1e11 { val / 1000.0 } else { val };
    if num > 1.4e9 {
        num
    } else {
        num + COCOA_EPOCH_OFFSET
    }
}

fn media_label(t: i64) -> &'static str {
    match t {
        1 => "Foto",
        2 => "Video",
        3 => "Audio",
        4 => "Contacto",
        5 => "Ubicación",
        7 => "Enlace",
        8 => "Documento",
        11 | 13 => "GIF",
        14 => "Mensaje eliminado",
        15 => "Sticker",
        38 | 46 => "Encuesta",
        59 => "Llamada",
        _ => "Mensaje",
    }
}

fn safe_preview(text: Option<&str>, mtype: i64, media_title: Option<&str>) -> String {
    let is_hex = |s: &str| s.len() >= 16 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let mut raw = text.unwrap_or("").trim().to_string();
    if !raw.is_empty() && is_hex(&raw) {
        raw.clear();
    }
    if raw.is_empty() {
        if let Some(mt) = media_title {
            let trimmed = mt.trim();
            if !trimmed.is_empty() && !is_hex(trimmed) {
                raw = trimmed.to_string();
            }
        }
    }
    if raw.is_empty() {
        raw = media_label(mtype).to_string();
    }
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > 100 {
        let mut s: String = collapsed.chars().take(99).collect();
        s.push('…');
        s
    } else {
        collapsed
    }
}

fn locate_db(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        return if p.is_file() {
            Some(p.to_path_buf())
        } else {
            None
        };
    }
    let sd = shared_dir();
    for cand in [
        sd.join("ChatStorage.sqlite"),
        sd.join("Message").join("ChatStorage.sqlite"),
    ] {
        if matches!(fs::metadata(&cand), Ok(m) if m.is_file()) {
            return Some(cand);
        }
    }
    None
}

fn get_db_mtime(db_path: &Path) -> Option<f64> {
    let mut mt = fs::metadata(db_path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    if let Ok(wm) = fs::metadata(PathBuf::from(wal_os)).and_then(|m| m.modified()) {
        if let Ok(d) = wm.duration_since(UNIX_EPOCH) {
            let wf = d.as_secs_f64();
            if wf > mt {
                mt = wf;
            }
        }
    }
    Some(mt)
}

fn check_new_favorite_messages(
    db_override: Option<&Path>,
    fav_path: &Path,
    seen_path: &Path,
) -> Vec<WaAlert> {
    let fav_cfg = load_wa_fav_config(fav_path);
    if !fav_cfg.enabled || fav_cfg.favorites.is_empty() {
        return Vec::new();
    }
    let db_path = match locate_db(db_override) {
        Some(p) => p,
        None => return Vec::new(),
    };
    let db = match RoDb::open_readonly(&db_path) {
        Some(d) => d,
        None => return Vec::new(),
    };

    let msg_cols = db.table_columns("ZWAMESSAGE");
    let sess_cols = db.table_columns("ZWACHATSESSION");
    if !msg_cols.contains("Z_PK") || !msg_cols.contains("ZCHATSESSION") || !sess_cols.contains("Z_PK") {
        return Vec::new();
    }

    let (current_max_pk, current_max_ts) = if msg_cols.contains("ZMESSAGEDATE") {
        match db.prepare("SELECT COALESCE(MAX(Z_PK), 0), COALESCE(MAX(ZMESSAGEDATE), 0) FROM ZWAMESSAGE") {
            Some(st) if st.step() == SQLITE_ROW => (st.col_i64(0), cocoa_to_unix(st.col_f64(1))),
            _ => return Vec::new(),
        }
    } else {
        match db.prepare("SELECT COALESCE(MAX(Z_PK), 0) FROM ZWAMESSAGE") {
            Some(st) if st.step() == SQLITE_ROW => (st.col_i64(0), now_unix()),
            _ => return Vec::new(),
        }
    };

    if !seen_path.is_file() {
        atomic_write_json(
            seen_path,
            &json!({"last_pk": current_max_pk, "last_ts": if current_max_ts > 0.0 { current_max_ts } else { now_unix() }}),
        );
        return Vec::new();
    }

    let (last_pk, last_ts) = match fs::read_to_string(seen_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    {
        Some(v) => (
            v.get("last_pk").and_then(|x| x.as_i64()).unwrap_or(0),
            v.get("last_ts").and_then(|x| x.as_f64()).unwrap_or(0.0),
        ),
        None => {
            atomic_write_json(
                seen_path,
                &json!({"last_pk": current_max_pk, "last_ts": now_unix()}),
            );
            return Vec::new();
        }
    };

    if current_max_pk <= last_pk {
        return Vec::new();
    }

    let media_cols = db.table_columns("ZWAMEDIAITEM");
    let has_media = media_cols.contains("Z_PK") && msg_cols.contains("ZMEDIAITEM") && media_cols.contains("ZTITLE");
    let media_join = if has_media {
        "LEFT JOIN ZWAMEDIAITEM mi ON mi.Z_PK = m.ZMEDIAITEM"
    } else {
        ""
    };
    let media_expr = if has_media { "mi.ZTITLE" } else { "NULL" };
    let from_me_expr = if msg_cols.contains("ZISFROMME") {
        "COALESCE(m.ZISFROMME, 0)"
    } else {
        "0"
    };
    let text_expr = if msg_cols.contains("ZTEXT") { "m.ZTEXT" } else { "NULL" };
    let type_expr = if msg_cols.contains("ZMESSAGETYPE") { "m.ZMESSAGETYPE" } else { "0" };
    let date_expr = if msg_cols.contains("ZMESSAGEDATE") { "m.ZMESSAGEDATE" } else { "0" };
    let push_expr = if msg_cols.contains("ZPUSHNAME") { "m.ZPUSHNAME" } else { "NULL" };
    let jid_expr = if sess_cols.contains("ZCONTACTJID") { "s.ZCONTACTJID" } else { "''" };
    let name_expr = if sess_cols.contains("ZPARTNERNAME") { "s.ZPARTNERNAME" } else { "''" };
    let real_sql = if msg_cols.contains("ZTEXT") && msg_cols.contains("ZMESSAGETYPE") {
        format!(
            "(COALESCE(TRIM(m.ZTEXT), '') != '' OR COALESCE(m.ZMESSAGETYPE, 0) IN {})",
            REAL_MEDIA_TYPES
        )
    } else if msg_cols.contains("ZTEXT") {
        "COALESCE(TRIM(m.ZTEXT), '') != ''".to_string()
    } else {
        "1=1".to_string()
    };

    let sql = format!(
        "SELECT m.Z_PK, {text_expr}, {type_expr}, {date_expr}, {push_expr}, {media_expr}, {jid_expr}, {name_expr} \
         FROM ZWAMESSAGE m JOIN ZWACHATSESSION s ON s.Z_PK = m.ZCHATSESSION {media_join} \
         WHERE m.Z_PK > ?1 AND {from_me_expr} = 0 AND {real_sql} \
         ORDER BY m.Z_PK ASC LIMIT 50"
    );

    let stmt = match db.prepare(&sql) {
        Some(s) => s,
        None => return Vec::new(),
    };
    stmt.bind_i64(1, last_pk);

    let mut pushnames: HashMap<String, String> = HashMap::new();
    let p_cols = db.table_columns("ZWAPROFILEPUSHNAME");
    if p_cols.contains("ZJID") && p_cols.contains("ZPUSHNAME") {
        if let Some(ps) = db.prepare("SELECT ZJID, ZPUSHNAME FROM ZWAPROFILEPUSHNAME") {
            while ps.step() == SQLITE_ROW {
                if let (Some(j), Some(p)) = (ps.col_text(0), ps.col_text(1)) {
                    pushnames.insert(j.trim().to_string(), p.trim().to_string());
                }
            }
        }
    }

    let now_ts = now_unix();
    let min_fresh = if last_ts > 0.0 {
        (last_ts - 60.0).max(now_ts - 900.0)
    } else {
        now_ts - 900.0
    };

    let mut max_seen_pk = current_max_pk;
    let mut order: Vec<String> = Vec::new();
    let mut latest_by_chat: HashMap<String, WaAlert> = HashMap::new();

    while stmt.step() == SQLITE_ROW {
        let pk = stmt.col_i64(0);
        if pk > max_seen_pk {
            max_seen_pk = pk;
        }
        let jid = stmt.col_text(6).unwrap_or_default().trim().to_string();
        if jid == "status@broadcast"
            || jid.ends_with("@broadcast")
            || jid.ends_with("@newsletter")
            || jid.ends_with(".status")
            || jid.ends_with("@status")
        {
            continue;
        }
        let msg_unix = cocoa_to_unix(stmt.col_f64(3));
        if msg_unix > 0.0 && msg_unix < min_fresh {
            continue;
        }
        let partner = stmt.col_text(7).unwrap_or_default().trim().to_string();
        let mpush = stmt.col_text(4).unwrap_or_default().trim().to_string();
        let name = if !partner.is_empty() {
            partner
        } else if let Some(pn) = pushnames.get(&jid) {
            pn.clone()
        } else if !mpush.is_empty() {
            mpush
        } else {
            String::new()
        };
        if name.is_empty() || !is_favorite_name(&name, &fav_cfg.favorites) {
            continue;
        }
        let key = if !jid.is_empty() { jid.clone() } else { fold_text(&name) };
        let alert = WaAlert {
            name,
            jid,
            preview: safe_preview(
                stmt.col_text(1).as_deref(),
                stmt.col_i64(2),
                stmt.col_text(5).as_deref(),
            ),
            pk,
            timestamp: msg_unix.floor() as i64,
        };
        if !latest_by_chat.contains_key(&key) {
            order.push(key.clone());
        }
        latest_by_chat.insert(key, alert);
    }

    let new_last_ts = last_ts.max(current_max_ts);
    atomic_write_json(
        seen_path,
        &json!({"last_pk": max_seen_pk, "last_ts": if new_last_ts > 0.0 { new_last_ts } else { now_ts }}),
    );

    order
        .into_iter()
        .filter_map(|k| latest_by_chat.remove(&k))
        .collect()
}

// ── Proactive Speech (matches Ada.app voice settings) ────────────────────────

fn find_edge_tts() -> Option<PathBuf> {
    for p in [
        home_dir().join(".local/bin/edge-tts"),
        PathBuf::from("/opt/homebrew/bin/edge-tts"),
        PathBuf::from("/usr/local/bin/edge-tts"),
    ] {
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn read_ada_tts_prefs() -> (bool, String, f64) {
    let mut enabled = true;
    let mut voice_id = "edge:es-MX-DaliaNeural".to_string();
    let mut rate = 1.0_f64;
    if let Ok(out) = run_cmd_timeout(&["defaults", "read", "com.sequoia.ada-overlay"], 3.0, None) {
        let s = out.stdout;
        if let Ok(rx) = Regex::new(r#""?ada\.ttsEnabled"?\s*=\s*(\d+)"#) {
            if let Some(c) = rx.captures(&s) {
                enabled = c[1].parse::<i64>().unwrap_or(1) != 0;
            }
        }
        if let Ok(rx) = Regex::new(r#""?ada\.voiceId"?\s*=\s*"?([^";\n]+)"?"#) {
            if let Some(c) = rx.captures(&s) {
                voice_id = c[1].trim().to_string();
            }
        }
        if let Ok(rx) = Regex::new(r#""?ada\.speechRate"?\s*=\s*"?([0-9.]+)"?"#) {
            if let Some(c) = rx.captures(&s) {
                rate = c[1].parse::<f64>().unwrap_or(1.0).clamp(0.80, 1.60);
            }
        }
    }
    (enabled, voice_id, rate)
}

pub fn speak_proactive(text: &str, title: &str) {
    let clean = text.trim();
    if clean.is_empty() {
        return;
    }

    // macOS notification banner
    let esc_text = clean.replace('\\', "\\\\").replace('"', "\\\"");
    let esc_title = title.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("display notification \"{}\" with title \"{}\"", esc_text, esc_title);
    let _ = run_cmd_timeout(&["osascript", "-e", &script], 4.0, None);

    let (enabled, voice_id, rate) = read_ada_tts_prefs();
    if !enabled {
        return;
    }

    if let Some(edge_voice) = voice_id.strip_prefix("edge:") {
        if let Some(edge_bin) = find_edge_tts() {
            let pct = ((rate - 1.0) * 100.0).round().clamp(-30.0, 75.0) as i64;
            let rate_arg = if pct >= 0 {
                format!("--rate=+{}%", pct)
            } else {
                format!("--rate={}%", pct)
            };
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let tmp = std::env::temp_dir().join(format!("ada_wa_{}.mp3", nanos));
            let tmp_str = tmp.to_string_lossy().into_owned();
            let edge_str = edge_bin.to_string_lossy().into_owned();
            let res = run_cmd_timeout(
                &[
                    &edge_str,
                    "--voice",
                    edge_voice,
                    &rate_arg,
                    "--text",
                    clean,
                    "--write-media",
                    &tmp_str,
                ],
                6.0,
                None,
            );
            let ok = matches!(res, Ok(r) if r.status == 0)
                && fs::metadata(&tmp).map(|m| m.len() > 256).unwrap_or(false);
            if ok {
                let _ = run_cmd_timeout(&["afplay", &tmp_str], 25.0, None);
                let _ = fs::remove_file(&tmp);
                return;
            }
            let _ = fs::remove_file(&tmp);
        }
    }

    let _ = run_cmd_timeout(&["/usr/bin/say", "-v", "Paulina", clean], 20.0, None);
}

fn sleep_interruptible(stop: &AtomicBool, total_secs: u64) {
    let mut elapsed_ms = 0u64;
    let target_ms = total_secs * 1000;
    while elapsed_ms < target_ms && !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(250));
        elapsed_ms += 250;
    }
}

pub fn whatsapp_watcher_loop(stop: Arc<AtomicBool>, busy: Arc<AtomicBool>, cfg: AdaConfig) {
    let mut last_mtime: Option<f64> = None;
    let actions_sh = home_dir().join("Scripts/widgets/actions.sh");
    let ada_ctl_sh = home_dir().join("Scripts/ada/ada_ctl.sh");
    let db_override = cfg
        .whatsapp_db_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| sequoia_core::config::expand_path(s));
    let fav_path = cfg
        .whatsapp_favorites_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| sequoia_core::config::expand_path(s))
        .unwrap_or_else(default_favorites_path);
    let pending_path = cfg
        .whatsapp_pending_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| sequoia_core::config::expand_path(s))
        .unwrap_or_else(default_pending_path);
    let seen_path = default_seen_path();

    while !stop.load(Ordering::Relaxed) {
        let fav_cfg = load_wa_fav_config(&fav_path);
        let poll_secs = fav_cfg.poll_seconds.clamp(10, 300);

        if fav_cfg.enabled && !fav_cfg.favorites.is_empty() {
            if let Some(db_path) = locate_db(db_override.as_deref()) {
                if let Some(cur_mtime) = get_db_mtime(&db_path) {
                    let changed = match last_mtime {
                        Some(prev) => (cur_mtime - prev).abs() > 1e-6,
                        None => true,
                    };
                    if changed {
                        last_mtime = Some(cur_mtime);
                        let alerts = check_new_favorite_messages(
                            db_override.as_deref(),
                            &fav_path,
                            &seen_path,
                        );
                        if !alerts.is_empty() {
                            let actions_str = actions_sh.to_string_lossy().into_owned();
                            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "wa-refresh"], 5.0, None);

                            let mut waited = 0u64;
                            while busy.load(Ordering::Relaxed)
                                && waited < 5000
                                && !stop.load(Ordering::Relaxed)
                            {
                                thread::sleep(Duration::from_millis(250));
                                waited += 250;
                            }
                            if !stop.load(Ordering::Relaxed) {
                                let ask_to_read =
                                    fav_cfg.conversational_read && !fav_cfg.announce_preview;
                                if ask_to_read {
                                    save_pending_wa_alert(&alerts, &pending_path);
                                }
                                let spoken = format_wa_alert(
                                    &alerts,
                                    fav_cfg.announce_preview,
                                    ask_to_read,
                                );
                                speak_proactive(&spoken, "Ada · WhatsApp");
                                if ask_to_read
                                    && !stop.load(Ordering::Relaxed)
                                    && !busy.load(Ordering::Relaxed)
                                {
                                    thread::sleep(Duration::from_millis(250));
                                    if !stop.load(Ordering::Relaxed)
                                        && !busy.load(Ordering::Relaxed)
                                    {
                                        let ctl_str = ada_ctl_sh.to_string_lossy().into_owned();
                                        let _ = run_cmd_timeout(
                                            &["/bin/bash", &ctl_str, "voice"],
                                            4.0,
                                            None,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        sleep_interruptible(&stop, poll_secs);
    }
}

#[allow(dead_code)]
fn _ignore_err_kind(_: ErrorKind) {}
