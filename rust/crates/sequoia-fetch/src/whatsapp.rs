//! Native arm64 read-only WhatsApp Desktop reader, avatar cache, and favorites manager.
//!
//! Zero external SQLite crates: links directly against macOS system `libsqlite3`.
//! Maintains full JSON schema parity with `~/Scripts/widgets/fetch_whatsapp.py`
//! (used by the resident `ada_router.py --worker` thread).

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use sequoia_core::config::home_dir;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::fs;
use std::io::ErrorKind;
use std::os::raw::{c_char, c_double, c_int, c_void};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

const COCOA_EPOCH_OFFSET: f64 = 978_307_200.0;
const REAL_MEDIA_TYPES: &str = "(1, 2, 3, 4, 5, 7, 8, 11, 13, 14, 15, 38, 46, 59)";
const SHORT_DAYS: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
const SHORT_MONTHS: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
];
const IMG_EXTS: [&str; 5] = [".jpg", ".jpeg", ".png", ".thumb", ".webp"];

// ── Minimal libsqlite3 FFI ───────────────────────────────────────────────────

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_NULL: c_int = 5;
const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
const SQLITE_OPEN_URI: c_int = 0x0000_0040;
#[cfg(test)]
const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
#[cfg(test)]
const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;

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
    fn sqlite3_errmsg(db: *mut Sqlite3) -> *const c_char;
    #[cfg(test)]
    fn sqlite3_exec(
        db: *mut Sqlite3,
        sql: *const c_char,
        callback: Option<extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int>,
        arg: *mut c_void,
        errmsg: *mut *mut c_char,
    ) -> c_int;
    #[cfg(test)]
    fn sqlite3_free(ptr: *mut c_void);
}

struct SqliteDb {
    ptr: *mut Sqlite3,
}

impl Drop for SqliteDb {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                sqlite3_close(self.ptr);
            }
            self.ptr = ptr::null_mut();
        }
    }
}

struct SqliteStmt {
    ptr: *mut Sqlite3Stmt,
}

impl Drop for SqliteStmt {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                sqlite3_finalize(self.ptr);
            }
            self.ptr = ptr::null_mut();
        }
    }
}

impl SqliteDb {
    fn errmsg(&self) -> String {
        if self.ptr.is_null() {
            return "unable to open database file".to_string();
        }
        unsafe {
            let msg = sqlite3_errmsg(self.ptr);
            if msg.is_null() {
                "sqlite error".to_string()
            } else {
                CStr::from_ptr(msg).to_string_lossy().into_owned()
            }
        }
    }

    fn open_readonly(path: &Path) -> Result<Self, String> {
        let encoded = percent_encode_path(&path.to_string_lossy());
        let mut last_err = "unable to open database file".to_string();
        for suffix in ["?mode=ro", "?mode=ro&immutable=1"] {
            let uri = format!("file:{}{}", encoded, suffix);
            let c_uri = match CString::new(uri) {
                Ok(c) => c,
                Err(_) => return Err("invalid database path".to_string()),
            };
            let mut db_ptr: *mut Sqlite3 = ptr::null_mut();
            let rc = unsafe {
                sqlite3_open_v2(
                    c_uri.as_ptr(),
                    &mut db_ptr,
                    SQLITE_OPEN_READONLY | SQLITE_OPEN_URI,
                    ptr::null(),
                )
            };
            let db = SqliteDb { ptr: db_ptr };
            if rc != SQLITE_OK {
                last_err = db.errmsg();
                continue;
            }
            unsafe {
                sqlite3_busy_timeout(db.ptr, 2000);
            }
            // Force a cheap read to surface TCC/permission errors immediately.
            match db.prepare("SELECT 1 FROM sqlite_master LIMIT 1") {
                Ok(stmt) => {
                    let src = stmt.step();
                    if src == SQLITE_ROW || src == SQLITE_DONE {
                        return Ok(db);
                    }
                    last_err = db.errmsg();
                }
                Err(e) => {
                    last_err = e;
                }
            }
        }
        Err(last_err)
    }

    #[cfg(test)]
    fn open_rw_create(path: &Path) -> Result<Self, String> {
        let c_path = CString::new(path.to_string_lossy().as_ref()).map_err(|_| "bad path".to_string())?;
        let mut db_ptr: *mut Sqlite3 = ptr::null_mut();
        let rc = unsafe {
            sqlite3_open_v2(
                c_path.as_ptr(),
                &mut db_ptr,
                SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE,
                ptr::null(),
            )
        };
        let db = SqliteDb { ptr: db_ptr };
        if rc != SQLITE_OK {
            return Err(db.errmsg());
        }
        Ok(db)
    }

    #[cfg(test)]
    fn exec(&self, sql: &str) -> Result<(), String> {
        let c_sql = CString::new(sql).map_err(|_| "bad sql".to_string())?;
        let mut err_ptr: *mut c_char = ptr::null_mut();
        let rc = unsafe { sqlite3_exec(self.ptr, c_sql.as_ptr(), None, ptr::null_mut(), &mut err_ptr) };
        if rc != SQLITE_OK {
            let msg = if !err_ptr.is_null() {
                let s = unsafe { CStr::from_ptr(err_ptr).to_string_lossy().into_owned() };
                unsafe { sqlite3_free(err_ptr as *mut c_void) };
                s
            } else {
                self.errmsg()
            };
            return Err(msg);
        }
        Ok(())
    }

    fn prepare(&self, sql: &str) -> Result<SqliteStmt, String> {
        let c_sql = CString::new(sql).map_err(|_| "invalid sql".to_string())?;
        let mut stmt_ptr: *mut Sqlite3Stmt = ptr::null_mut();
        let rc = unsafe {
            sqlite3_prepare_v2(self.ptr, c_sql.as_ptr(), -1, &mut stmt_ptr, ptr::null_mut())
        };
        if rc != SQLITE_OK || stmt_ptr.is_null() {
            return Err(self.errmsg());
        }
        Ok(SqliteStmt { ptr: stmt_ptr })
    }

    fn table_columns(&self, table_name: &str) -> HashSet<String> {
        let mut cols = HashSet::new();
        let sql = format!("PRAGMA table_info({})", table_name);
        if let Ok(stmt) = self.prepare(&sql) {
            while stmt.step() == SQLITE_ROW {
                if let Some(name) = stmt.col_text(1) {
                    cols.insert(name);
                }
            }
        }
        cols
    }
}

impl SqliteStmt {
    fn bind_i64(&self, idx: c_int, val: i64) {
        unsafe {
            sqlite3_bind_int64(self.ptr, idx, val);
        }
    }

    fn step(&self) -> c_int {
        unsafe { sqlite3_step(self.ptr) }
    }

    fn col_text(&self, idx: c_int) -> Option<String> {
        unsafe {
            if sqlite3_column_type(self.ptr, idx) == SQLITE_NULL {
                return None;
            }
            let p = sqlite3_column_text(self.ptr, idx);
            if p.is_null() {
                None
            } else {
                Some(CStr::from_ptr(p as *const c_char).to_string_lossy().into_owned())
            }
        }
    }

    fn col_i64(&self, idx: c_int) -> i64 {
        unsafe {
            if sqlite3_column_type(self.ptr, idx) == SQLITE_NULL {
                0
            } else {
                sqlite3_column_int64(self.ptr, idx)
            }
        }
    }

    fn col_f64(&self, idx: c_int) -> f64 {
        unsafe {
            if sqlite3_column_type(self.ptr, idx) == SQLITE_NULL {
                0.0
            } else {
                sqlite3_column_double(self.ptr, idx)
            }
        }
    }
}

fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for b in s.bytes() {
        let is_safe = b.is_ascii_alphanumeric()
            || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~');
        if is_safe {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

// ── Paths & Config ───────────────────────────────────────────────────────────

fn shared_dir() -> PathBuf {
    home_dir()
        .join("Library")
        .join("Group Containers")
        .join("group.net.whatsapp.WhatsApp.shared")
}

fn default_db_candidates() -> Vec<PathBuf> {
    let sd = shared_dir();
    vec![
        sd.join("ChatStorage.sqlite"),
        sd.join("Message").join("ChatStorage.sqlite"),
    ]
}

fn default_favorites_path() -> PathBuf {
    home_dir()
        .join(".config")
        .join("sequoia-ada")
        .join("whatsapp_favorites.json")
}

fn default_cache_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-widgets")
        .join("whatsapp.json")
}

fn default_avatar_cache_dir() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-widgets")
        .join("wa_avatars")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FavoritesConfig {
    #[serde(default)]
    favorites: Vec<String>,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default = "default_poll_secs")]
    poll_seconds: i64,
    #[serde(default)]
    announce_preview: bool,
    #[serde(default = "default_true")]
    conversational_read: bool,
}

fn default_true() -> bool {
    true
}

fn default_poll_secs() -> i64 {
    30
}

impl Default for FavoritesConfig {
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

fn atomic_write_json(path: &Path, val: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!("{}.tmp", e))
        .unwrap_or_else(|| "tmp".to_string());
    let tmp = path.with_extension(ext);
    let data = serde_json::to_string_pretty(val)
        .map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e))?;
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn load_favorites_config(path: &Path) -> FavoritesConfig {
    let mut cfg = FavoritesConfig::default();
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(loaded) = serde_json::from_str::<FavoritesConfig>(&raw) {
            cfg.favorites = loaded
                .favorites
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            cfg.enabled = loaded.enabled;
            cfg.poll_seconds = loaded.poll_seconds.clamp(10, 300);
            cfg.announce_preview = loaded.announce_preview;
            cfg.conversational_read = loaded.conversational_read;
        }
    }
    cfg
}

fn save_favorites_config(cfg: &FavoritesConfig, path: &Path) {
    let payload = json!({
        "favorites": cfg.favorites.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>(),
        "enabled": cfg.enabled,
        "poll_seconds": cfg.poll_seconds.clamp(10, 300),
        "announce_preview": cfg.announce_preview,
        "conversational_read": cfg.conversational_read,
    });
    let _ = atomic_write_json(path, &payload);
}

fn invalidate_cache(cache_path: Option<&Path>) {
    if let Some(p) = cache_path {
        let _ = fs::remove_file(p);
    }
}

// ── Text Helpers ─────────────────────────────────────────────────────────────

pub fn fold_text(text: &str) -> String {
    let lowered: String = text
        .nfkd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(|ch| ch.to_lowercase())
        .collect();
    lowered.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn add_favorite(name: &str, fav_path: &Path, cache_path: Option<&Path>) -> (bool, Vec<String>) {
    let clean = name.trim();
    let mut cfg = load_favorites_config(fav_path);
    if clean.is_empty() {
        return (false, cfg.favorites);
    }
    let folded = fold_text(clean);
    if cfg.favorites.iter().any(|x| fold_text(x) == folded) {
        return (false, cfg.favorites);
    }
    cfg.favorites.push(clean.to_string());
    save_favorites_config(&cfg, fav_path);
    invalidate_cache(cache_path);
    (true, cfg.favorites)
}

fn remove_favorite(name: &str, fav_path: &Path, cache_path: Option<&Path>) -> (bool, Vec<String>) {
    let clean = name.trim();
    let mut cfg = load_favorites_config(fav_path);
    let folded = fold_text(clean);
    let orig_len = cfg.favorites.len();
    let mut new_favs: Vec<String> = cfg
        .favorites
        .iter()
        .filter(|x| fold_text(x) != folded)
        .cloned()
        .collect();
    let mut removed = new_favs.len() != orig_len;
    if !removed && folded.chars().count() >= 2 {
        new_favs = cfg
            .favorites
            .iter()
            .filter(|x| {
                let xf = fold_text(x);
                !xf.contains(&folded) && !folded.contains(&xf)
            })
            .cloned()
            .collect();
        removed = new_favs.len() != orig_len;
    }
    if removed {
        cfg.favorites = new_favs;
        save_favorites_config(&cfg, fav_path);
        invalidate_cache(cache_path);
    }
    (removed, cfg.favorites)
}

fn toggle_favorite(name: &str, fav_path: &Path, cache_path: Option<&Path>) -> (bool, Vec<String>) {
    let clean = name.trim();
    let mut cfg = load_favorites_config(fav_path);
    if clean.is_empty() {
        return (false, cfg.favorites);
    }
    let folded = fold_text(clean);
    if cfg.favorites.iter().any(|x| fold_text(x) == folded) {
        cfg.favorites.retain(|x| fold_text(x) != folded);
        save_favorites_config(&cfg, fav_path);
        invalidate_cache(cache_path);
        return (false, cfg.favorites);
    }
    cfg.favorites.push(clean.to_string());
    save_favorites_config(&cfg, fav_path);
    invalidate_cache(cache_path);
    (true, cfg.favorites)
}

fn is_favorite_name(chat_name: &str, favorites: &[String]) -> bool {
    let chat_f = fold_text(chat_name);
    if chat_f.is_empty() {
        return false;
    }
    let chat_len = chat_f.chars().count();
    for fav in favorites {
        let fav_f = fold_text(fav);
        if fav_f.is_empty() {
            continue;
        }
        if fav_f == chat_f {
            return true;
        }
        if fav_f.chars().count() >= 2
            && chat_len >= 2
            && (chat_f.contains(&fav_f) || fav_f.contains(&chat_f))
        {
            return true;
        }
    }
    false
}

fn is_hex_id(s: &str) -> bool {
    s.len() >= 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn media_label(msg_type: i64) -> &'static str {
    match msg_type {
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

fn safe_preview(
    text: Option<&str>,
    msg_type: i64,
    media_title: Option<&str>,
    max_len: usize,
) -> String {
    let mut raw = text.unwrap_or("").trim().to_string();
    if !raw.is_empty() && is_hex_id(&raw) {
        raw.clear();
    }
    if raw.is_empty() {
        if let Some(mt) = media_title {
            let trimmed = mt.trim();
            if !trimmed.is_empty() && !is_hex_id(trimmed) {
                raw = trimmed.to_string();
            }
        }
    }
    if raw.is_empty() {
        raw = media_label(msg_type).to_string();
    }
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let char_count = collapsed.chars().count();
    if max_len > 1 && char_count > max_len {
        let mut cut: String = collapsed.chars().take(max_len - 1).collect();
        while cut.ends_with(' ') {
            cut.pop();
        }
        cut.push('…');
        cut
    } else {
        collapsed
    }
}

fn extract_initials(name: &str) -> String {
    let mut letters_words: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if ch.is_alphabetic() {
            cur.push(ch);
        } else if !cur.is_empty() {
            letters_words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        letters_words.push(cur);
    }

    let words = if !letters_words.is_empty() {
        letters_words
    } else {
        let mut alnum_words: Vec<String> = Vec::new();
        let mut c2 = String::new();
        for ch in name.chars() {
            if ch.is_alphanumeric() {
                c2.push(ch);
            } else if !c2.is_empty() {
                alnum_words.push(std::mem::take(&mut c2));
            }
        }
        if !c2.is_empty() {
            alnum_words.push(c2);
        }
        alnum_words
    };

    if words.is_empty() {
        return "?".to_string();
    }
    if words.len() == 1 {
        return words[0].chars().take(2).flat_map(|c| c.to_uppercase()).collect();
    }
    let mut out = String::new();
    if let Some(c1) = words[0].chars().next() {
        out.extend(c1.to_uppercase());
    }
    if let Some(c2) = words[1].chars().next() {
        out.extend(c2.to_uppercase());
    }
    out
}

fn extract_phone(jid: &str) -> String {
    if let Some((digits, domain)) = jid.split_once('@') {
        if domain == "s.whatsapp.net" && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return digits.to_string();
        }
    }
    String::new()
}

fn format_phone(digits: &str) -> String {
    if digits.is_empty() {
        String::new()
    } else if digits.len() >= 10 {
        format!("+{}", digits)
    } else {
        digits.to_string()
    }
}

// ── Time Formatting ──────────────────────────────────────────────────────────

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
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

fn unix_to_local(unix_ts: f64) -> Option<DateTime<Local>> {
    let secs = unix_ts.floor() as i64;
    Local.timestamp_opt(secs, 0).single()
}

fn format_relative_time(unix_ts: f64, now_ts: f64) -> String {
    if unix_ts <= 0.0 {
        return String::new();
    }
    let diff = now_ts - unix_ts;
    if diff < 60.0 {
        return "ahora".to_string();
    }
    if diff < 3600.0 {
        return format!("{}m", (diff / 60.0).floor() as i64);
    }
    let (Some(dt), Some(now_dt)) = (unix_to_local(unix_ts), unix_to_local(now_ts)) else {
        return String::new();
    };
    let day_diff = (now_dt.date_naive() - dt.date_naive()).num_days();
    if day_diff == 0 {
        return format!("{}h", (diff / 3600.0).floor() as i64);
    }
    if day_diff == 1 {
        return "ayer".to_string();
    }
    if day_diff > 1 && day_diff < 7 {
        let idx = dt.weekday().num_days_from_monday() as usize;
        return SHORT_DAYS[idx].to_string();
    }
    let m_idx = (dt.month().saturating_sub(1) as usize).min(11);
    format!("{} {}", dt.day(), SHORT_MONTHS[m_idx])
}

fn format_clock_12(dt: &DateTime<Local>) -> String {
    let h24 = dt.hour();
    let h12 = if h24 % 12 == 0 { 12 } else { h24 % 12 };
    let ampm = if h24 < 12 { "am" } else { "pm" };
    format!("{}:{:02} {}", h12, dt.minute(), ampm)
}

fn format_msg_clock(unix_ts: f64, now_ts: f64) -> String {
    if unix_ts <= 0.0 {
        return String::new();
    }
    let (Some(dt), Some(now_dt)) = (unix_to_local(unix_ts), unix_to_local(now_ts)) else {
        return String::new();
    };
    let clock = format_clock_12(&dt);
    let days = (now_dt.date_naive() - dt.date_naive()).num_days();
    if days == 0 {
        return clock;
    }
    if days == 1 {
        return format!("ayer {}", clock);
    }
    if days > 1 && days < 7 {
        let idx = dt.weekday().num_days_from_monday() as usize;
        return format!("{} {}", SHORT_DAYS[idx], clock);
    }
    let m_idx = (dt.month().saturating_sub(1) as usize).min(11);
    format!("{} {}", dt.day(), SHORT_MONTHS[m_idx])
}

// ── File / DB Discovery ──────────────────────────────────────────────────────

fn system_time_to_f64(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn get_db_mtime(db_path: &Path) -> Result<f64, std::io::Error> {
    let mut mtime = system_time_to_f64(fs::metadata(db_path)?.modified()?);
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_path = PathBuf::from(wal_os);
    if let Ok(meta) = fs::metadata(&wal_path) {
        if let Ok(wm) = meta.modified() {
            let wf = system_time_to_f64(wm);
            if wf > mtime {
                mtime = wf;
            }
        }
    }
    Ok(mtime)
}

enum LocateResult {
    Ok(PathBuf),
    PermissionDenied,
    NotSignedIn,
}

fn locate_db(override_path: Option<&Path>) -> LocateResult {
    if let Some(p) = override_path {
        if p.is_file() {
            return LocateResult::Ok(p.to_path_buf());
        }
        if let Some(parent) = p.parent() {
            if parent.exists() {
                if let Err(e) = fs::read_dir(parent) {
                    if e.kind() == ErrorKind::PermissionDenied {
                        return LocateResult::PermissionDenied;
                    }
                }
            }
        }
        return LocateResult::NotSignedIn;
    }

    let mut saw_perm_err = false;
    for cand in default_db_candidates() {
        match fs::metadata(&cand) {
            Ok(meta) if meta.is_file() => return LocateResult::Ok(cand),
            Err(e) if e.kind() == ErrorKind::PermissionDenied => saw_perm_err = true,
            _ => {}
        }
    }

    let sd = shared_dir();
    if sd.exists() {
        if let Err(e) = fs::read_dir(&sd) {
            if e.kind() == ErrorKind::PermissionDenied {
                return LocateResult::PermissionDenied;
            }
        }
    }

    if saw_perm_err {
        LocateResult::PermissionDenied
    } else {
        LocateResult::NotSignedIn
    }
}

fn error_payload(status: &str, message: &str, favorites: &[String]) -> Value {
    json!({
        "status": status,
        "message": message,
        "updated_at": now_unix().floor() as i64,
        "unread_total": 0,
        "favorites": favorites,
        "chats": [],
    })
}

fn is_permission_sqlite_err(err: &str, db_path: &Path) -> bool {
    let low = err.to_lowercase();
    if low.contains("permission") || low.contains("authorization denied") {
        return true;
    }
    if low.contains("unable to open database") {
        if fs::File::open(db_path).is_err() {
            if let Some(parent) = db_path.parent() {
                if let Err(e) = fs::read_dir(parent) {
                    if e.kind() == ErrorKind::PermissionDenied {
                        return true;
                    }
                }
            }
        }
    }
    false
}

// ── Profile Photos & Avatars ─────────────────────────────────────────────────

fn profile_keys_for_jid(jid: &str) -> Vec<String> {
    if jid.is_empty() {
        return Vec::new();
    }
    let mut keys = vec![jid.to_string()];
    if let Some((local, _)) = jid.split_once('@') {
        if !local.is_empty() && local != jid {
            keys.push(local.to_string());
            if let Some((head, _)) = local.split_once('-') {
                if !head.is_empty() {
                    keys.push(head.to_string());
                }
            }
            if let Some((head, _)) = local.split_once('.') {
                if !head.is_empty() {
                    keys.push(head.to_string());
                }
            }
        }
    }
    keys
}

fn resolve_profile_path(raw_path: &str, sd: &Path) -> Option<PathBuf> {
    let rel = raw_path.trim().trim_start_matches('/');
    if rel.is_empty() {
        return None;
    }
    let bases = [
        sd.join(rel),
        sd.join("Media").join(rel),
        sd.join("Media").join("Profile").join(rel),
    ];
    for base in bases {
        let mut t = base.as_os_str().to_os_string();
        t.push(".thumb");
        let mut j = base.as_os_str().to_os_string();
        j.push(".jpg");
        for cand in [base, PathBuf::from(t), PathBuf::from(j)] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn load_profile_pic_map(
    db: &SqliteDb,
    sd: &Path,
    sess_cols: &HashSet<String>,
) -> HashMap<String, PathBuf> {
    let mut pic_map: HashMap<String, PathBuf> = HashMap::new();

    // Strategy A: ZWAPROFILEPICTUREITEM (ZJID, ZPATH)
    let ppi_cols = db.table_columns("ZWAPROFILEPICTUREITEM");
    if ppi_cols.contains("ZJID") && ppi_cols.contains("ZPATH") {
        if let Ok(stmt) = db.prepare("SELECT ZJID, ZPATH FROM ZWAPROFILEPICTUREITEM WHERE ZPATH IS NOT NULL") {
            while stmt.step() == SQLITE_ROW {
                if let (Some(jid), Some(ppath)) = (stmt.col_text(0), stmt.col_text(1)) {
                    let jid = jid.trim();
                    if let Some(resolved) = resolve_profile_path(&ppath, sd) {
                        for k in profile_keys_for_jid(jid) {
                            pic_map.entry(k).or_insert_with(|| resolved.clone());
                        }
                    }
                }
            }
        }
    }

    // Strategy B: ZWAGROUPINFO (ZPICTUREPATH)
    let gi_cols = db.table_columns("ZWAGROUPINFO");
    if sess_cols.contains("ZGROUPINFO")
        && sess_cols.contains("ZCONTACTJID")
        && gi_cols.contains("Z_PK")
        && gi_cols.contains("ZPICTUREPATH")
    {
        let sql = "SELECT s.ZCONTACTJID, g.ZPICTUREPATH \
                   FROM ZWACHATSESSION s JOIN ZWAGROUPINFO g ON g.Z_PK = s.ZGROUPINFO \
                   WHERE g.ZPICTUREPATH IS NOT NULL";
        if let Ok(stmt) = db.prepare(sql) {
            while stmt.step() == SQLITE_ROW {
                if let (Some(jid), Some(ppath)) = (stmt.col_text(0), stmt.col_text(1)) {
                    let jid = jid.trim();
                    if let Some(resolved) = resolve_profile_path(&ppath, sd) {
                        for k in profile_keys_for_jid(jid) {
                            pic_map.entry(k).or_insert_with(|| resolved.clone());
                        }
                    }
                }
            }
        }
    }

    // Strategy C: single-pass scan of Media/Profile (most recent per JID prefix)
    let profile_dir = sd.join("Media").join("Profile");
    if let Ok(entries) = fs::read_dir(&profile_dir) {
        let mut newest: HashMap<String, (f64, PathBuf)> = HashMap::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let meta = match entry.metadata() {
                Ok(m) if m.is_file() => m,
                _ => continue,
            };
            let fname = entry.file_name().to_string_lossy().into_owned();
            let low = fname.to_lowercase();
            if !IMG_EXTS.iter().any(|ext| low.ends_with(ext)) {
                continue;
            }
            let mtime = meta.modified().map(system_time_to_f64).unwrap_or(0.0);
            let stem = match fname.rsplit_once('.') {
                Some((s, _)) => s,
                None => fname.as_str(),
            };
            let mut cand_keys = vec![stem.to_string()];
            if let Some((local, _)) = stem.split_once('@') {
                cand_keys.push(local.to_string());
            }
            let local_part = stem.split_once('@').map(|(l, _)| l).unwrap_or(stem);
            let after_dash = local_part
                .split_once('-')
                .map(|(h, _)| h)
                .unwrap_or(local_part);
            let head = after_dash
                .split_once('.')
                .map(|(h, _)| h)
                .unwrap_or(after_dash);
            if !head.is_empty() {
                cand_keys.push(head.to_string());
            }
            for ck in cand_keys {
                let replace = match newest.get(&ck) {
                    Some((prev_t, _)) => mtime > *prev_t,
                    None => true,
                };
                if replace {
                    newest.insert(ck, (mtime, path.clone()));
                }
            }
        }
        for (ck, (_, p)) in newest {
            pic_map.entry(ck).or_insert(p);
        }
    }

    pic_map
}

fn lookup_avatar_path<'a>(jid: &str, pic_map: &'a HashMap<String, PathBuf>) -> Option<&'a PathBuf> {
    for k in profile_keys_for_jid(jid) {
        if let Some(p) = pic_map.get(&k) {
            return Some(p);
        }
    }
    None
}

fn encode_avatar_data_url(src_path: Option<&Path>, cache_dir: &Path) -> String {
    let src = match src_path {
        Some(p) => p,
        None => return String::new(),
    };
    let meta = match fs::metadata(src) {
        Ok(m) if m.len() > 0 => m,
        _ => return String::new(),
    };
    let mtime = meta.modified().map(system_time_to_f64).unwrap_or(0.0);
    let key_input = format!("{}:{:.6}:{}", src.display(), mtime, meta.len());
    let mut hasher = Sha1::new();
    hasher.update(key_input.as_bytes());
    let digest = hasher.finalize();
    let hex_key: String = digest.iter().take(8).map(|b| format!("{:02x}", b)).collect();
    let cached_jpg = cache_dir.join(format!("{}.jpg", hex_key));

    let raw_bytes: Option<Vec<u8>> = if cached_jpg.is_file() {
        fs::read(&cached_jpg).ok()
    } else {
        let _ = fs::create_dir_all(cache_dir);
        let file_bytes = match fs::read(src) {
            Ok(b) if !b.is_empty() => b,
            _ => return String::new(),
        };
        let is_jpeg = file_bytes.len() >= 2 && file_bytes[0] == 0xff && file_bytes[1] == 0xd8;
        let is_png = file_bytes.len() >= 4 && &file_bytes[..4] == b"\x89PNG";
        if meta.len() <= 32_768 && (is_jpeg || is_png) {
            if is_jpeg {
                let _ = fs::write(&cached_jpg, &file_bytes);
            }
            Some(file_bytes)
        } else {
            let status = Command::new("/usr/bin/sips")
                .args([
                    "-s",
                    "format",
                    "jpeg",
                    "-s",
                    "formatOptions",
                    "72",
                    "-Z",
                    "96",
                ])
                .arg(src)
                .arg("--out")
                .arg(&cached_jpg)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match status {
                Ok(st) if st.success() && cached_jpg.is_file() => fs::read(&cached_jpg).ok(),
                _ => None,
            }
        }
    };

    let bytes = match raw_bytes {
        Some(b) if !b.is_empty() && b.len() <= 96_000 => b,
        _ => return String::new(),
    };
    let mime = if bytes.len() >= 4 && &bytes[..4] == b"\x89PNG" {
        "image/png"
    } else {
        "image/jpeg"
    };
    format!("data:{};base64,{}", mime, B64.encode(&bytes))
}

// ── CoreData Queries ─────────────────────────────────────────────────────────

fn real_msg_sql(alias: &str, msg_cols: &HashSet<String>) -> String {
    if msg_cols.contains("ZTEXT") && msg_cols.contains("ZMESSAGETYPE") {
        format!(
            "(COALESCE(TRIM({a}.ZTEXT), '') != '' OR COALESCE({a}.ZMESSAGETYPE, 0) IN {t})",
            a = alias,
            t = REAL_MEDIA_TYPES
        )
    } else if msg_cols.contains("ZTEXT") {
        format!("COALESCE(TRIM({}.ZTEXT), '') != ''", alias)
    } else {
        "1=1".to_string()
    }
}

fn load_pushnames(db: &SqliteDb) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let cols = db.table_columns("ZWAPROFILEPUSHNAME");
    if cols.contains("ZJID") && cols.contains("ZPUSHNAME") {
        if let Ok(stmt) = db.prepare("SELECT ZJID, ZPUSHNAME FROM ZWAPROFILEPUSHNAME") {
            while stmt.step() == SQLITE_ROW {
                if let (Some(j), Some(p)) = (stmt.col_text(0), stmt.col_text(1)) {
                    let j = j.trim();
                    let p = p.trim();
                    if !j.is_empty() && !p.is_empty() {
                        map.insert(j.to_string(), p.to_string());
                    }
                }
            }
        }
    }
    map
}

fn fetch_chat_messages(
    db: &SqliteDb,
    session_pk: i64,
    is_group: bool,
    msg_cols: &HashSet<String>,
    media_cols: &HashSet<String>,
    pushnames: &HashMap<String, String>,
    limit: i64,
    now_ts: f64,
) -> Vec<Value> {
    if !msg_cols.contains("Z_PK") || !msg_cols.contains("ZCHATSESSION") || limit <= 0 {
        return Vec::new();
    }

    let real_m = real_msg_sql("m", msg_cols);
    let mut joins: Vec<&str> = Vec::new();
    let mut media_expr = "NULL";
    if media_cols.contains("Z_PK") && msg_cols.contains("ZMEDIAITEM") && media_cols.contains("ZTITLE") {
        joins.push("LEFT JOIN ZWAMEDIAITEM mi ON mi.Z_PK = m.ZMEDIAITEM");
        media_expr = "mi.ZTITLE";
    }

    let gm_cols = if is_group {
        db.table_columns("ZWAGROUPMEMBER")
    } else {
        HashSet::new()
    };
    let mut gm_contact = "NULL";
    let mut gm_first = "NULL";
    let mut gm_jid = "NULL";
    if is_group && msg_cols.contains("ZGROUPMEMBER") && gm_cols.contains("Z_PK") {
        joins.push("LEFT JOIN ZWAGROUPMEMBER gm ON gm.Z_PK = m.ZGROUPMEMBER");
        if gm_cols.contains("ZCONTACTNAME") {
            gm_contact = "gm.ZCONTACTNAME";
        }
        if gm_cols.contains("ZFIRSTNAME") {
            gm_first = "gm.ZFIRSTNAME";
        }
        if gm_cols.contains("ZMEMBERJID") {
            gm_jid = "gm.ZMEMBERJID";
        }
    }

    let text_expr = if msg_cols.contains("ZTEXT") { "m.ZTEXT" } else { "NULL" };
    let from_me_expr = if msg_cols.contains("ZISFROMME") {
        "COALESCE(m.ZISFROMME, 0)"
    } else {
        "0"
    };
    let type_expr = if msg_cols.contains("ZMESSAGETYPE") {
        "m.ZMESSAGETYPE"
    } else {
        "0"
    };
    let date_expr = if msg_cols.contains("ZMESSAGEDATE") {
        "COALESCE(m.ZMESSAGEDATE, 0)"
    } else {
        "0"
    };
    let push_expr = if msg_cols.contains("ZPUSHNAME") { "m.ZPUSHNAME" } else { "NULL" };
    let from_jid_expr = if msg_cols.contains("ZFROMJID") { "m.ZFROMJID" } else { "NULL" };

    let sql = format!(
        "SELECT {text_expr}, {from_me_expr}, {type_expr}, {date_expr}, {push_expr}, \
                {from_jid_expr}, {media_expr}, {gm_contact}, {gm_first}, {gm_jid} \
         FROM ZWAMESSAGE m {joins} \
         WHERE m.ZCHATSESSION = ?1 AND {real_m} \
         ORDER BY {date_expr} DESC, m.Z_PK DESC \
         LIMIT ?2",
        joins = joins.join(" "),
    );

    let stmt = match db.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    stmt.bind_i64(1, session_pk);
    stmt.bind_i64(2, limit);

    let mut rows: Vec<Value> = Vec::new();
    while stmt.step() == SQLITE_ROW {
        let m_text = stmt.col_text(0);
        let from_me = stmt.col_i64(1) != 0;
        let m_type = stmt.col_i64(2);
        let m_date = stmt.col_f64(3);
        let m_push = stmt.col_text(4).unwrap_or_default();
        let from_jid = stmt.col_text(5).unwrap_or_default();
        let media_title = stmt.col_text(6);
        let g_contact = stmt.col_text(7).unwrap_or_default();
        let g_first = stmt.col_text(8).unwrap_or_default();
        let g_jid = stmt.col_text(9).unwrap_or_default();

        let sender = if is_group && !from_me {
            let cand_jid = if !g_jid.trim().is_empty() {
                g_jid.trim()
            } else {
                from_jid.trim()
            };
            if !g_contact.trim().is_empty() {
                g_contact.trim().to_string()
            } else if !g_first.trim().is_empty() {
                g_first.trim().to_string()
            } else if !m_push.trim().is_empty() {
                m_push.trim().to_string()
            } else if let Some(pn) = pushnames.get(cand_jid) {
                pn.clone()
            } else {
                format_phone(&extract_phone(cand_jid))
            }
        } else {
            String::new()
        };

        let unix_ts = cocoa_to_unix(m_date);
        rows.push(json!({
            "text": safe_preview(m_text.as_deref(), m_type, media_title.as_deref(), 240),
            "from_me": from_me,
            "sender": sender,
            "time": format_msg_clock(unix_ts, now_ts),
        }));
    }
    rows.reverse();
    rows
}

fn s_col(sess_cols: &HashSet<String>, name: &str, default: &str) -> String {
    if sess_cols.contains(name) {
        format!("s.{}", name)
    } else {
        default.to_string()
    }
}

fn m_col(msg_cols: &HashSet<String>, name: &str, default: &str) -> String {
    if msg_cols.contains(name) {
        format!("m.{}", name)
    } else {
        default.to_string()
    }
}

pub fn fetch_recent_chats(
    limit: i64,
    db_override: Option<&Path>,
    favorites_path: &Path,
    cache_path: Option<&Path>,
    force: bool,
    messages_per_chat: i64,
    avatar_cache_dir: &Path,
) -> Value {
    let fav_cfg = load_favorites_config(favorites_path);
    let favorites = fav_cfg.favorites;
    let limit = limit.clamp(1, 50);
    let messages_per_chat = messages_per_chat.clamp(0, 20);

    let resolved_db = match locate_db(db_override) {
        LocateResult::Ok(p) => p,
        LocateResult::PermissionDenied => {
            return error_payload(
                "permission_denied",
                "Activa Acceso total al disco en Configuración del Sistema.",
                &favorites,
            );
        }
        LocateResult::NotSignedIn => {
            return error_payload("not_signed_in", "Abre WhatsApp e inicia sesión.", &favorites);
        }
    };

    let db_mtime = match get_db_mtime(&resolved_db) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            return error_payload(
                "permission_denied",
                "Activa Acceso total al disco en Configuración del Sistema.",
                &favorites,
            );
        }
        Err(_) => {
            return error_payload("not_signed_in", "Abre WhatsApp e inicia sesión.", &favorites);
        }
    };

    let favs_mtime = fs::metadata(favorites_path)
        .and_then(|m| m.modified())
        .map(system_time_to_f64)
        .unwrap_or(0.0);

    if !force {
        if let Some(cp) = cache_path {
            if let Ok(raw) = fs::read_to_string(cp) {
                if let Ok(mut cached) = serde_json::from_str::<Value>(&raw) {
                    let hit = cached
                        .get("_cache")
                        .and_then(|m| m.as_object())
                        .map(|m| {
                            let cm = m.get("db_mtime").and_then(|v| v.as_f64()).unwrap_or(-1.0);
                            let fm = m.get("favs_mtime").and_then(|v| v.as_f64()).unwrap_or(-1.0);
                            let cl = m.get("limit").and_then(|v| v.as_i64()).unwrap_or(-1);
                            let cmsg = m
                                .get("messages_per_chat")
                                .and_then(|v| v.as_i64())
                                .unwrap_or(-1);
                            (cm - db_mtime).abs() < 1e-6
                                && (fm - favs_mtime).abs() < 1e-6
                                && cl == limit
                                && cmsg == messages_per_chat
                        })
                        .unwrap_or(false);
                    if hit {
                        let now_ts = now_unix();
                        if let Some(arr) = cached.get_mut("chats").and_then(|v| v.as_array_mut()) {
                            for c in arr.iter_mut() {
                                if let Some(obj) = c.as_object_mut() {
                                    let ts = obj
                                        .get("timestamp")
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(0.0);
                                    obj.insert(
                                        "time_label".to_string(),
                                        Value::String(format_relative_time(ts, now_ts)),
                                    );
                                }
                            }
                        }
                        if let Some(obj) = cached.as_object_mut() {
                            obj.remove("_cache");
                        }
                        return cached;
                    }
                }
            }
        }
    }

    let sd = if let Some(_) = db_override {
        let p = resolved_db.parent().unwrap_or(Path::new("."));
        if p.file_name().and_then(|n| n.to_str()) == Some("Message") {
            p.parent().unwrap_or(p).to_path_buf()
        } else {
            p.to_path_buf()
        }
    } else {
        shared_dir()
    };

    let db = match SqliteDb::open_readonly(&resolved_db) {
        Ok(d) => d,
        Err(e) => {
            if is_permission_sqlite_err(&e, &resolved_db) {
                return error_payload(
                    "permission_denied",
                    "Activa Acceso total al disco en Configuración del Sistema.",
                    &favorites,
                );
            }
            return error_payload("error", &format!("No pude leer WhatsApp: {}", e), &favorites);
        }
    };

    let sess_cols = db.table_columns("ZWACHATSESSION");
    if !sess_cols.contains("Z_PK") {
        return error_payload("error", "Esquema de WhatsApp no reconocido.", &favorites);
    }
    let msg_cols = db.table_columns("ZWAMESSAGE");
    let media_cols = db.table_columns("ZWAMEDIAITEM");

    let pushnames = load_pushnames(&db);
    let pic_map = load_profile_pic_map(&db, &sd, &sess_cols);

    let mut where_clauses: Vec<&str> = Vec::new();
    if sess_cols.contains("ZARCHIVED") {
        where_clauses.push("COALESCE(s.ZARCHIVED, 0) = 0");
    }
    if sess_cols.contains("ZREMOVED") {
        where_clauses.push("COALESCE(s.ZREMOVED, 0) = 0");
    }
    if sess_cols.contains("ZHIDDEN") {
        where_clauses.push("COALESCE(s.ZHIDDEN, 0) = 0");
    }
    if sess_cols.contains("ZCONTACTJID") {
        where_clauses.push("COALESCE(s.ZCONTACTJID, '') != 'status@broadcast'");
        where_clauses.push("COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@broadcast'");
        where_clauses.push("COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@newsletter'");
        where_clauses.push("COALESCE(s.ZCONTACTJID, '') NOT LIKE '%.status'");
        where_clauses.push("COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@status'");
    }
    let where_sql = if where_clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", where_clauses.join(" AND "))
    };

    let pinned_expr = if sess_cols.contains("ZPINNED") && sess_cols.contains("ZLASTMESSAGEDATE") {
        "(CASE WHEN COALESCE(s.ZPINNED, 0) > 0 OR COALESCE(s.ZLASTMESSAGEDATE, 0) > 1e10 THEN 1 ELSE 0 END)"
    } else if sess_cols.contains("ZPINNED") {
        "(CASE WHEN COALESCE(s.ZPINNED, 0) > 0 THEN 1 ELSE 0 END)"
    } else if sess_cols.contains("ZLASTMESSAGEDATE") {
        "(CASE WHEN COALESCE(s.ZLASTMESSAGEDATE, 0) > 1e10 THEN 1 ELSE 0 END)"
    } else {
        "0"
    };

    let real_m = real_msg_sql("m", &msg_cols);
    let real_m2 = real_msg_sql("m2", &msg_cols);
    let mut join_sql = String::new();
    let mut media_title_expr = "NULL";
    if msg_cols.contains("Z_PK") {
        if msg_cols.contains("ZCHATSESSION") {
            let m2_date = if msg_cols.contains("ZMESSAGEDATE") {
                "COALESCE(m2.ZMESSAGEDATE, 0)"
            } else {
                "0"
            };
            let subq = format!(
                "(SELECT m2.Z_PK FROM ZWAMESSAGE m2 WHERE m2.ZCHATSESSION = s.Z_PK AND {} ORDER BY {} DESC, m2.Z_PK DESC LIMIT 1)",
                real_m2, m2_date
            );
            if sess_cols.contains("ZLASTMESSAGE") {
                join_sql = format!(
                    "LEFT JOIN ZWAMESSAGE m ON m.Z_PK = COALESCE({}, s.ZLASTMESSAGE)",
                    subq
                );
            } else {
                join_sql = format!("LEFT JOIN ZWAMESSAGE m ON m.Z_PK = {}", subq);
            }
        } else if sess_cols.contains("ZLASTMESSAGE") {
            join_sql = "LEFT JOIN ZWAMESSAGE m ON m.Z_PK = s.ZLASTMESSAGE".to_string();
        }
        if !join_sql.is_empty()
            && media_cols.contains("Z_PK")
            && msg_cols.contains("ZMEDIAITEM")
            && media_cols.contains("ZTITLE")
        {
            join_sql.push_str(" LEFT JOIN ZWAMEDIAITEM mi ON mi.Z_PK = m.ZMEDIAITEM");
            media_title_expr = "mi.ZTITLE";
        }
    }

    let msg_select = if !join_sql.is_empty() {
        format!(
            "{}, {}, {}, {}, {}, {}",
            m_col(&msg_cols, "ZTEXT", "NULL"),
            m_col(&msg_cols, "ZISFROMME", "0"),
            m_col(&msg_cols, "ZMESSAGETYPE", "0"),
            m_col(&msg_cols, "ZMESSAGEDATE", "0"),
            m_col(&msg_cols, "ZPUSHNAME", "NULL"),
            media_title_expr,
        )
    } else {
        "NULL, 0, 0, 0, NULL, NULL".to_string()
    };

    let order_expr = if !join_sql.is_empty() && msg_cols.contains("ZMESSAGEDATE") {
        let has_real = format!(
            "CASE WHEN m.Z_PK IS NOT NULL AND {} THEN 1 ELSE 0 END DESC, ",
            real_m
        );
        if sess_cols.contains("ZLASTMESSAGEDATE") {
            format!(
                "{} DESC, {}COALESCE(m.ZMESSAGEDATE, CASE WHEN COALESCE(s.ZLASTMESSAGEDATE, 0) < 1e10 THEN s.ZLASTMESSAGEDATE ELSE 0 END, 0)",
                pinned_expr, has_real
            )
        } else {
            format!("{} DESC, {}COALESCE(m.ZMESSAGEDATE, 0)", pinned_expr, has_real)
        }
    } else if sess_cols.contains("ZLASTMESSAGEDATE") {
        format!("{} DESC, COALESCE(s.ZLASTMESSAGEDATE, 0)", pinned_expr)
    } else {
        format!("{} DESC, s.Z_PK", pinned_expr)
    };

    let sql = format!(
        "SELECT s.Z_PK, {jid}, {partner}, {unread}, {last_date}, {stype}, {pinned_expr}, {msg_select} \
         FROM ZWACHATSESSION s {join_sql} {where_sql} \
         ORDER BY {order_expr} DESC, s.Z_PK DESC \
         LIMIT ?1",
        jid = s_col(&sess_cols, "ZCONTACTJID", "''"),
        partner = s_col(&sess_cols, "ZPARTNERNAME", "''"),
        unread = s_col(&sess_cols, "ZUNREADCOUNT", "0"),
        last_date = s_col(&sess_cols, "ZLASTMESSAGEDATE", "0"),
        stype = s_col(&sess_cols, "ZSESSIONTYPE", "0"),
    );

    let stmt = match db.prepare(&sql) {
        Ok(s) => s,
        Err(e) => return error_payload("error", &format!("No pude leer WhatsApp: {}", e), &favorites),
    };
    stmt.bind_i64(1, limit);

    let mut unread_total: i64 = 0;
    if sess_cols.contains("ZUNREADCOUNT") {
        let u_sql = format!(
            "SELECT COALESCE(SUM(s.ZUNREADCOUNT), 0) FROM ZWACHATSESSION s {}",
            where_sql
        );
        if let Ok(u_stmt) = db.prepare(&u_sql) {
            if u_stmt.step() == SQLITE_ROW {
                unread_total = u_stmt.col_i64(0);
            }
        }
    }

    let now_ts = now_unix();
    let mut chats: Vec<Value> = Vec::new();
    while stmt.step() == SQLITE_ROW {
        let pk = stmt.col_i64(0);
        let jid = stmt.col_text(1).unwrap_or_default().trim().to_string();
        let partner = stmt.col_text(2).unwrap_or_default().trim().to_string();
        let unread = stmt.col_i64(3).max(0);
        let last_date = stmt.col_f64(4);
        let session_type = stmt.col_i64(5);
        let is_pinned = stmt.col_i64(6) != 0;
        let msg_text = stmt.col_text(7);
        let from_me = stmt.col_i64(8) != 0;
        let msg_type = stmt.col_i64(9);
        let msg_date = stmt.col_f64(10);
        let msg_push = stmt.col_text(11).unwrap_or_default();
        let media_title = stmt.col_text(12);

        let phone = extract_phone(&jid);
        let name = if !partner.is_empty() {
            partner
        } else if let Some(pn) = pushnames.get(&jid) {
            pn.clone()
        } else if !msg_push.trim().is_empty() {
            msg_push.trim().to_string()
        } else {
            let fp = format_phone(&phone);
            if !fp.is_empty() {
                fp
            } else {
                "Chat".to_string()
            }
        };

        let is_group = jid.ends_with("@g.us") || session_type == 1;
        let raw_ts = if msg_date > 0.0 { msg_date } else { last_date };
        let unix_ts = cocoa_to_unix(raw_ts);
        let preview = safe_preview(msg_text.as_deref(), msg_type, media_title.as_deref(), 90);
        let is_fav = is_favorite_name(&name, &favorites);

        let avatar_url = encode_avatar_data_url(
            lookup_avatar_path(&jid, &pic_map).map(|p| p.as_path()),
            avatar_cache_dir,
        );
        let messages = if messages_per_chat > 0 {
            fetch_chat_messages(
                &db,
                pk,
                is_group,
                &msg_cols,
                &media_cols,
                &pushnames,
                messages_per_chat,
                now_ts,
            )
        } else {
            Vec::new()
        };

        chats.push(json!({
            "pk": pk,
            "jid": jid,
            "phone": phone,
            "name": name,
            "initials": extract_initials(&name),
            "avatar": avatar_url,
            "is_group": is_group,
            "is_favorite": is_fav,
            "is_pinned": is_pinned,
            "unread": unread,
            "preview": preview,
            "from_me": from_me,
            "timestamp": if unix_ts > 0.0 { unix_ts.floor() as i64 } else { 0 },
            "time_label": format_relative_time(unix_ts, now_ts),
            "messages": messages,
        }));
    }

    let payload = json!({
        "status": "ok",
        "updated_at": now_ts.floor() as i64,
        "unread_total": unread_total,
        "favorites": favorites,
        "chats": chats,
    });

    if let Some(cp) = cache_path {
        let mut cached_obj = payload.clone();
        if let Some(obj) = cached_obj.as_object_mut() {
            obj.insert(
                "_cache".to_string(),
                json!({
                    "db_mtime": db_mtime,
                    "favs_mtime": favs_mtime,
                    "limit": limit,
                    "messages_per_chat": messages_per_chat,
                }),
            );
        }
        let _ = atomic_write_json(cp, &cached_obj);
    }

    payload
}

// ── CLI Entrypoint ───────────────────────────────────────────────────────────

pub fn run_cli(args: &[String]) {
    let mut limit: i64 = 6;
    let mut messages: i64 = 7;
    let mut force = false;
    let mut db_override: Option<PathBuf> = None;
    let mut fav_toggle: Option<String> = None;
    let mut fav_add: Option<String> = None;
    let mut fav_remove: Option<String> = None;
    let mut fav_list = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--limit" => {
                if let Some(v) = args.get(i + 1) {
                    limit = v.parse::<i64>().unwrap_or(6);
                    i += 1;
                }
            }
            "--messages" => {
                if let Some(v) = args.get(i + 1) {
                    messages = v.parse::<i64>().unwrap_or(7);
                    i += 1;
                }
            }
            "--force" => force = true,
            "--db" => {
                if let Some(v) = args.get(i + 1) {
                    db_override = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--fav-toggle" => {
                if let Some(v) = args.get(i + 1) {
                    fav_toggle = Some(v.clone());
                    i += 1;
                }
            }
            "--fav-add" => {
                if let Some(v) = args.get(i + 1) {
                    fav_add = Some(v.clone());
                    i += 1;
                }
            }
            "--fav-remove" => {
                if let Some(v) = args.get(i + 1) {
                    fav_remove = Some(v.clone());
                    i += 1;
                }
            }
            "--fav-list" => fav_list = true,
            _ => {}
        }
        i += 1;
    }

    let fav_path = default_favorites_path();
    let cache_path = default_cache_path();
    let avatar_dir = default_avatar_cache_dir();

    if let Some(name) = fav_toggle {
        let (is_fav, favs) = toggle_favorite(&name, &fav_path, Some(&cache_path));
        println!(
            "{}",
            json!({"ok": true, "name": name, "is_favorite": is_fav, "favorites": favs})
        );
        return;
    }
    if let Some(name) = fav_add {
        let (added, favs) = add_favorite(&name, &fav_path, Some(&cache_path));
        println!(
            "{}",
            json!({"ok": true, "name": name, "added": added, "favorites": favs})
        );
        return;
    }
    if let Some(name) = fav_remove {
        let (removed, favs) = remove_favorite(&name, &fav_path, Some(&cache_path));
        println!(
            "{}",
            json!({"ok": true, "name": name, "removed": removed, "favorites": favs})
        );
        return;
    }
    if fav_list {
        let cfg = load_favorites_config(&fav_path);
        println!(
            "{}",
            serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string())
        );
        return;
    }

    let payload = fetch_recent_chats(
        limit,
        db_override.as_deref(),
        &fav_path,
        Some(&cache_path),
        force,
        messages,
        &avatar_dir,
    );
    println!("{}", payload);
}

// ── Unit Tests ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("sequoia_wa_test_{}_{}", tag, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_db(db_path: &Path) {
        let db = SqliteDb::open_rw_create(db_path).unwrap();
        let now_cocoa = now_unix() - COCOA_EPOCH_OFFSET;
        let sql = format!(
            "
            CREATE TABLE ZWACHATSESSION (
                Z_PK INTEGER PRIMARY KEY,
                ZCONTACTJID TEXT,
                ZPARTNERNAME TEXT,
                ZUNREADCOUNT INTEGER,
                ZLASTMESSAGEDATE REAL,
                ZLASTMESSAGE INTEGER,
                ZARCHIVED INTEGER,
                ZREMOVED INTEGER,
                ZHIDDEN INTEGER,
                ZSESSIONTYPE INTEGER
            );
            CREATE TABLE ZWAMESSAGE (
                Z_PK INTEGER PRIMARY KEY,
                ZCHATSESSION INTEGER,
                ZTEXT TEXT,
                ZISFROMME INTEGER,
                ZMESSAGETYPE INTEGER,
                ZMESSAGEDATE REAL,
                ZPUSHNAME TEXT,
                ZMEDIAITEM INTEGER
            );
            CREATE TABLE ZWAMEDIAITEM (
                Z_PK INTEGER PRIMARY KEY,
                ZTITLE TEXT
            );
            INSERT INTO ZWAMEDIAITEM VALUES (10, '3A9CE653433E973FA391');
            INSERT INTO ZWACHATSESSION VALUES (1, '5215511112222@s.whatsapp.net', 'Mamá <3', 0, 221718575000, 101, 0, 0, 0, 0);
            INSERT INTO ZWACHATSESSION VALUES (2, '1203630000@g.us', 'Grupo Física', 2, {t1}, 103, 0, 0, 0, 1);
            INSERT INTO ZWACHATSESSION VALUES (3, '222131497480373@lid.status', 'Rosh', 21, {t0}, 104, 0, 0, 0, 0);
            INSERT INTO ZWACHATSESSION VALUES (4, '5215599990000@s.whatsapp.net', 'Stub Only', 0, {t0}, 105, 0, 0, 0, 0);
            INSERT INTO ZWACHATSESSION VALUES (5, '5215577776666@s.whatsapp.net', 'PacoYork', 1, {t2}, 999, 0, 0, 0, 0);

            INSERT INTO ZWAMESSAGE VALUES (101, 1, 'Weno', 0, 0, {t3}, NULL, NULL);
            INSERT INTO ZWAMESSAGE VALUES (102, 1, NULL, 0, 6, {t0}, NULL, NULL);
            INSERT INTO ZWAMESSAGE VALUES (103, 2, NULL, 0, 1, {t1}, 'Ana', 10);
            INSERT INTO ZWAMESSAGE VALUES (104, 3, 'Estado', 0, 1, {t0}, NULL, NULL);
            INSERT INTO ZWAMESSAGE VALUES (105, 4, NULL, 0, 6, {t0}, NULL, NULL);
            INSERT INTO ZWAMESSAGE VALUES (130, 5, 'Mensaje de hoy', 0, 0, {t2}, NULL, NULL);
            INSERT INTO ZWAMESSAGE VALUES (999, 5, 'Viejo backfill', 0, 0, {t4}, NULL, NULL);
            ",
            t0 = now_cocoa - 5.0,
            t1 = now_cocoa - 600.0,
            t2 = now_cocoa - 30.0,
            t3 = now_cocoa - 86400.0 * 2.0,
            t4 = now_cocoa - 36000.0,
        );
        db.exec(&sql).unwrap();
    }

    #[test]
    fn test_initials_and_fold_and_hex() {
        assert_eq!(extract_initials("Mamá <3"), "MA");
        assert_eq!(extract_initials("Otoño 2026"), "OT");
        assert_eq!(fold_text("Mamá <3"), "mama <3");
        assert_eq!(safe_preview(Some("3A9CE653433E973FA391"), 1, None, 90), "Foto");
        assert_eq!(safe_preview(None, 59, None, 90), "Llamada");
    }

    #[test]
    fn test_favorites_crud_accent_insensitive() {
        let dir = make_temp_dir("favs");
        let fav_path = dir.join("favs.json");
        let cache_path = dir.join("cache.json");

        let (added, favs) = add_favorite("Mamá <3", &fav_path, Some(&cache_path));
        assert!(added);
        assert_eq!(favs, vec!["Mamá <3"]);

        let (dup, favs) = add_favorite("mama <3", &fav_path, Some(&cache_path));
        assert!(!dup);
        assert_eq!(favs.len(), 1);

        let (now_fav, favs) = toggle_favorite("Juan Pérez", &fav_path, Some(&cache_path));
        assert!(now_fav);
        assert_eq!(favs.len(), 2);

        assert!(is_favorite_name("mama", &favs));
        let (removed, favs) = remove_favorite("mama <3", &fav_path, Some(&cache_path));
        assert!(removed);
        assert_eq!(favs, vec!["Juan Pérez"]);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_fetch_recent_chats_parity_and_avatar() {
        let dir = make_temp_dir("db");
        let db_path = dir.join("ChatStorage.sqlite");
        let fav_path = dir.join("favs.json");
        let cache_path = dir.join("cache.json");
        let avatar_cache = dir.join("avatars");
        seed_db(&db_path);
        add_favorite("Mamá <3", &fav_path, None);

        // Place tiny PNG matching Grupo Física
        let prof = dir.join("Media").join("Profile");
        fs::create_dir_all(&prof).unwrap();
        let tiny_png: [u8; 67] = [
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        fs::write(prof.join("1203630000-1700000.png"), &tiny_png).unwrap();

        let out = fetch_recent_chats(
            6,
            Some(&db_path),
            &fav_path,
            Some(&cache_path),
            false,
            7,
            &avatar_cache,
        );
        assert_eq!(out["status"], "ok");
        // Status unread (21) must be excluded -> 2 + 1 = 3
        assert_eq!(out["unread_total"], 3);

        let chats = out["chats"].as_array().unwrap();
        let names: Vec<&str> = chats.iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["Mamá <3", "PacoYork", "Grupo Física", "Stub Only"]);

        // Pinned chat keeps real message text & favorite flag & clean initials
        assert_eq!(chats[0]["is_pinned"], true);
        assert_eq!(chats[0]["is_favorite"], true);
        assert_eq!(chats[0]["preview"], "Weno");
        assert_eq!(chats[0]["initials"], "MA");

        // Backfilled higher PK does not override newer message
        assert_eq!(chats[1]["preview"], "Mensaje de hoy");
        let paco_msgs = chats[1]["messages"].as_array().unwrap();
        assert_eq!(paco_msgs[0]["text"], "Viejo backfill");
        assert_eq!(paco_msgs[1]["text"], "Mensaje de hoy");

        // Hex stanza ID stripped to Foto, avatar PNG embedded, group sender resolved
        assert_eq!(chats[2]["preview"], "Foto");
        assert!(chats[2]["avatar"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert_eq!(chats[2]["messages"][0]["sender"], "Ana");

        // Cache file created & readable on second call
        assert!(cache_path.is_file());
        let cached_out = fetch_recent_chats(
            6,
            Some(&db_path),
            &fav_path,
            Some(&cache_path),
            false,
            7,
            &avatar_cache,
        );
        assert_eq!(cached_out["status"], "ok");
        assert_eq!(cached_out["chats"].as_array().unwrap().len(), 4);

        let _ = fs::remove_dir_all(dir);
    }
}
