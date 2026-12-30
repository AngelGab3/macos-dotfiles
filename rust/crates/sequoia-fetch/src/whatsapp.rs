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
use std::os::raw::{c_char, c_double, c_int};
#[cfg(test)]
use std::os::raw::c_void;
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

    fn table_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        if let Ok(stmt) = self.prepare("SELECT name FROM sqlite_master WHERE type='table'") {
            while stmt.step() == SQLITE_ROW {
                if let Some(n) = stmt.col_text(0) {
                    names.push(n);
                }
            }
        }
        names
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

fn default_index_cache_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-widgets")
        .join("whatsapp_index.json")
}

fn index_cache_path_for(cache_path: &Path) -> PathBuf {
    cache_path
        .parent()
        .map(|p| p.join("whatsapp_index.json"))
        .unwrap_or_else(default_index_cache_path)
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
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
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
            extra: serde_json::Map::new(),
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
            cfg.extra = loaded.extra;
        }
    }
    cfg
}

fn save_favorites_config(cfg: &FavoritesConfig, path: &Path) {
    let mut map = cfg.extra.clone();
    map.insert(
        "favorites".to_string(),
        json!(cfg
            .favorites
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()),
    );
    map.insert("enabled".to_string(), json!(cfg.enabled));
    map.insert("poll_seconds".to_string(), json!(cfg.poll_seconds.clamp(10, 300)));
    map.insert("announce_preview".to_string(), json!(cfg.announce_preview));
    map.insert("conversational_read".to_string(), json!(cfg.conversational_read));
    let payload = Value::Object(map);
    let _ = atomic_write_json(path, &payload);
}

fn invalidate_cache(cache_path: Option<&Path>) {
    if let Some(p) = cache_path {
        let _ = fs::remove_file(p);
        let idx = index_cache_path_for(p);
        if idx != p {
            let _ = fs::remove_file(idx);
        }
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

fn alpha_tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 2 && t.chars().any(|c| c.is_alphabetic()))
        .map(|t| t.to_string())
        .collect()
}

fn is_favorite_name(chat_name: &str, favorites: &[String]) -> bool {
    let chat_f = fold_text(chat_name);
    if chat_f.is_empty() {
        return false;
    }
    let chat_tokens = alpha_tokens(&chat_f);
    for fav in favorites {
        let fav_f = fold_text(fav);
        if fav_f.is_empty() {
            continue;
        }
        if fav_f == chat_f {
            return true;
        }
        let fav_tokens = alpha_tokens(&fav_f);
        if fav_tokens.is_empty() || chat_tokens.is_empty() {
            if fav_f.chars().count() >= 2
                && chat_f.chars().count() >= 2
                && (chat_f.contains(&fav_f) || fav_f.contains(&chat_f))
            {
                return true;
            }
            continue;
        }
        if fav_tokens.len() == 1 {
            if chat_tokens.iter().any(|ct| ct == &fav_tokens[0]) {
                return true;
            }
            continue;
        }
        if fav_tokens.iter().all(|ft| chat_tokens.iter().any(|ct| ct == ft)) {
            return true;
        }
        if chat_tokens.len() == 1
            && chat_tokens[0].chars().count() >= 3
            && chat_tokens[0] == fav_tokens[0]
        {
            return true;
        }
    }
    false
}

fn is_favorite_with_aliases(name: &str, aliases: &[String], favorites: &[String]) -> bool {
    if is_favorite_name(name, favorites) {
        return true;
    }
    aliases.iter().any(|a| is_favorite_name(a, favorites))
}

fn sanitize_phone_digits(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((digits, domain)) = trimmed.split_once('@') {
        if domain == "s.whatsapp.net" && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return digits.to_string();
        }
        return String::new();
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 7 && digits.len() <= 15 {
        digits
    } else {
        String::new()
    }
}

fn lid_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((head, _)) = trimmed.split_once('@') {
        head.trim().to_string()
    } else {
        trimmed.to_string()
    }
}

#[derive(Default)]
struct ContactResolution {
    lid_to_phone: HashMap<String, String>,
    jid_aliases: HashMap<String, Vec<String>>,
    name_to_phone: HashMap<String, String>,
}

fn is_base64_blob(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 4 || t.contains(' ') {
        return false;
    }
    if t.ends_with('=') && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-')) {
        return true;
    }
    if t.starts_with('+')
        && t.len() >= 6
        && t[1..].bytes().any(|b| b.is_ascii_alphabetic())
        && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    {
        return true;
    }
    if t.len() >= 24
        && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-'))
        && t.bytes().any(|b| b.is_ascii_digit())
        && t.bytes().any(|b| b.is_ascii_uppercase())
        && t.bytes().any(|b| b.is_ascii_lowercase())
    {
        return true;
    }
    false
}

impl ContactResolution {
    fn add_alias(&mut self, jid: &str, alias: &str) {
        let a = alias.trim();
        if jid.is_empty() || a.is_empty() || is_base64_blob(a) {
            return;
        }
        let af = fold_text(a);
        let entry = self.jid_aliases.entry(jid.to_string()).or_default();
        if !entry.iter().any(|existing| fold_text(existing) == af) {
            entry.push(a.to_string());
        }
    }

    fn record_lid_phone(&mut self, lid: &str, phone: &str) {
        let digits = sanitize_phone_digits(phone);
        if digits.is_empty() || lid.trim().is_empty() {
            return;
        }
        let lfull = lid.trim().to_string();
        let lbare = lid_key(&lfull);
        self.lid_to_phone.entry(lfull).or_insert_with(|| digits.clone());
        if !lbare.is_empty() {
            self.lid_to_phone.entry(lbare).or_insert(digits);
        }
    }

    fn resolve_phone(&self, jid: &str, names: &[&str]) -> String {
        let direct = extract_phone(jid);
        if !direct.is_empty() {
            return direct;
        }
        if let Some(p) = self.lid_to_phone.get(jid) {
            return p.clone();
        }
        let bare = lid_key(jid);
        if let Some(p) = self.lid_to_phone.get(&bare) {
            return p.clone();
        }
        for n in names {
            let nf = fold_text(n);
            if !nf.is_empty() {
                if let Some(p) = self.name_to_phone.get(&nf) {
                    return p.clone();
                }
            }
        }
        String::new()
    }
}

fn ingest_lid_tables_from_db(db: &SqliteDb, res: &mut ContactResolution) {
    let tables = db.table_names();
    for table in tables {
        let upper = table.to_uppercase();
        if !upper.contains("LID")
            && !upper.contains("JID")
            && !upper.contains("CONTACT")
            && !upper.contains("MAPPING")
            && !upper.contains("ACCOUNT")
        {
            continue;
        }
        let cols = db.table_columns(&table);
        if cols.is_empty() {
            continue;
        }
        let pick_col = |priority: &[&str]| -> Option<String> {
            for want in priority {
                if let Some(found) = cols.iter().find(|c| c.eq_ignore_ascii_case(want)) {
                    return Some(found.clone());
                }
            }
            None
        };
        let lid_col = pick_col(&["ZLID", "ZLIDJID", "ZACCOUNTLID"])
            .or_else(|| cols.iter().find(|c| c.to_uppercase().contains("LID")).cloned());
        let phone_cols: Vec<String> = [
            "ZWHATSAPPID",
            "ZPNJID",
            "ZPHONENUMBER",
            "ZPN",
            "ZPHONE",
            "ZCONTACTJID",
            "ZJID",
        ]
        .iter()
        .filter_map(|want| cols.iter().find(|c| c.eq_ignore_ascii_case(want)).cloned())
        .collect();
        let phone_expr = if phone_cols.is_empty() {
            None
        } else if phone_cols.len() == 1 {
            Some(phone_cols[0].clone())
        } else {
            let parts: Vec<String> = phone_cols
                .iter()
                .map(|c| format!("NULLIF(TRIM(COALESCE({}, '')), '')", c))
                .collect();
            Some(format!("COALESCE({})", parts.join(", ")))
        };
        let name_col = pick_col(&["ZFULLNAME", "ZPARTNERNAME", "ZNAME", "ZPUSHNAME"]);
        let given_col = pick_col(&["ZGIVENNAME", "ZFIRSTNAME"]);

        if let (Some(lc), Some(pc)) = (&lid_col, &phone_expr) {
            if !phone_cols.iter().any(|p| p == lc) {
                let n_expr = name_col.as_deref().unwrap_or("NULL");
                let g_expr = given_col.as_deref().unwrap_or("NULL");
                let sql = format!("SELECT {}, {}, {}, {} FROM {}", lc, pc, n_expr, g_expr, table);
                if let Ok(stmt) = db.prepare(&sql) {
                    while stmt.step() == SQLITE_ROW {
                        let lv = stmt.col_text(0).unwrap_or_default();
                        let pv = stmt.col_text(1).unwrap_or_default();
                        let nv = stmt.col_text(2).unwrap_or_default();
                        let gv = stmt.col_text(3).unwrap_or_default();
                        res.record_lid_phone(&lv, &pv);
                        let digits = sanitize_phone_digits(&pv);
                        if !lv.trim().is_empty() {
                            let jid_norm = if lv.contains('@') {
                                lv.trim().to_string()
                            } else {
                                format!("{}@lid", lv.trim())
                            };
                            res.add_alias(&jid_norm, &nv);
                            res.add_alias(&jid_norm, &gv);
                        }
                        if !digits.is_empty() {
                            for cand in [&nv, &gv] {
                                let nf = fold_text(cand);
                                if nf.chars().count() >= 2 {
                                    res.name_to_phone.entry(nf).or_insert_with(|| digits.clone());
                                }
                            }
                        }
                    }
                }
            }
        } else if let (Some(pc), Some(nc)) = (&phone_expr, &name_col) {
            let g_expr = given_col.as_deref().unwrap_or("NULL");
            let sql = format!("SELECT {}, {}, {} FROM {}", pc, nc, g_expr, table);
            if let Ok(stmt) = db.prepare(&sql) {
                while stmt.step() == SQLITE_ROW {
                    let pv = stmt.col_text(0).unwrap_or_default();
                    let nv = stmt.col_text(1).unwrap_or_default();
                    let gv = stmt.col_text(2).unwrap_or_default();
                    let digits = sanitize_phone_digits(&pv);
                    if !digits.is_empty() {
                        for cand in [&nv, &gv] {
                            let nf = fold_text(cand);
                            if nf.chars().count() >= 2 {
                                res.name_to_phone.entry(nf).or_insert_with(|| digits.clone());
                            }
                        }
                    }
                }
            }
        }
    }
}

fn build_contact_resolution(
    db: &SqliteDb,
    sd: &Path,
    sess_cols: &HashSet<String>,
    pushnames: &HashMap<String, String>,
) -> ContactResolution {
    let mut res = ContactResolution::default();

    // 1. Inspect ChatStorage.sqlite for any LID/JID/Contact tables
    ingest_lid_tables_from_db(db, &mut res);

    // 2. Sibling ZWACHATSESSION rows mapping partner name -> @s.whatsapp.net phone
    if sess_cols.contains("ZCONTACTJID") && sess_cols.contains("ZPARTNERNAME") {
        if let Ok(stmt) = db.prepare(
            "SELECT ZCONTACTJID, ZPARTNERNAME FROM ZWACHATSESSION \
             WHERE COALESCE(ZCONTACTJID, '') LIKE '%@s.whatsapp.net' \
             AND COALESCE(TRIM(ZPARTNERNAME), '') != ''",
        ) {
            while stmt.step() == SQLITE_ROW {
                let jid = stmt.col_text(0).unwrap_or_default();
                let partner = stmt.col_text(1).unwrap_or_default();
                let digits = extract_phone(&jid);
                let pf = fold_text(&partner);
                if !digits.is_empty() && pf.chars().count() >= 2 {
                    res.name_to_phone.entry(pf).or_insert(digits);
                }
            }
        }
    }

    // 3. Pushnames as aliases
    for (jid, pn) in pushnames {
        res.add_alias(jid, pn);
    }

    // 4. WhatsApp ContactsV2.sqlite (lives in the same shared container!)
    for cand in [
        sd.join("ContactsV2.sqlite"),
        sd.join("Contacts").join("ContactsV2.sqlite"),
    ] {
        if cand.is_file() {
            if let Ok(cdb) = SqliteDb::open_readonly(&cand) {
                ingest_lid_tables_from_db(&cdb, &mut res);
            }
        }
    }

    res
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

fn ensure_cached_avatar_path(src_path: Option<&Path>, cache_dir: &Path) -> Option<PathBuf> {
    let src = src_path?;
    let meta = fs::metadata(src).ok()?;
    if meta.len() == 0 {
        return None;
    }
    let mtime = meta.modified().map(system_time_to_f64).unwrap_or(0.0);
    let key_input = format!("{}:{:.6}:{}", src.display(), mtime, meta.len());
    let mut hasher = Sha1::new();
    hasher.update(key_input.as_bytes());
    let digest = hasher.finalize();
    let hex_key: String = digest.iter().take(8).map(|b| format!("{:02x}", b)).collect();
    let cached_jpg = cache_dir.join(format!("{}.jpg", hex_key));
    let cached_png = cache_dir.join(format!("{}.png", hex_key));

    if cached_jpg.is_file() {
        return Some(cached_jpg);
    }
    if cached_png.is_file() {
        return Some(cached_png);
    }

    let _ = fs::create_dir_all(cache_dir);
    let file_bytes = fs::read(src).ok()?;
    if file_bytes.is_empty() {
        return None;
    }
    let is_jpeg = file_bytes.len() >= 2 && file_bytes[0] == 0xff && file_bytes[1] == 0xd8;
    let is_png = file_bytes.len() >= 4 && &file_bytes[..4] == b"\x89PNG";
    if meta.len() <= 32_768 && (is_jpeg || is_png) {
        let dest = if is_png { cached_png } else { cached_jpg };
        if fs::write(&dest, &file_bytes).is_ok() {
            return Some(dest);
        }
        return None;
    }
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
        Ok(st) if st.success() && cached_jpg.is_file() => Some(cached_jpg),
        _ => None,
    }
}

fn encode_avatar_data_url_from_path(cached_path: Option<&Path>) -> String {
    let path = match cached_path {
        Some(p) => p,
        None => return String::new(),
    };
    let bytes = match fs::read(path) {
        Ok(b) if !b.is_empty() && b.len() <= 96_000 => b,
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
                    if !j.is_empty() && !p.is_empty() && !is_base64_blob(p) {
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
    max_text_len: usize,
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
            if !g_contact.trim().is_empty() && !is_base64_blob(&g_contact) {
                g_contact.trim().to_string()
            } else if !g_first.trim().is_empty() && !is_base64_blob(&g_first) {
                g_first.trim().to_string()
            } else if !m_push.trim().is_empty() && !is_base64_blob(&m_push) {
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
            "text": safe_preview(m_text.as_deref(), m_type, media_title.as_deref(), max_text_len),
            "from_me": from_me,
            "sender": sender,
            "timestamp": if unix_ts > 0.0 { unix_ts.floor() as i64 } else { 0 },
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
    fetch_recent_chats_inner(
        limit,
        db_override,
        favorites_path,
        cache_path,
        force,
        messages_per_chat,
        avatar_cache_dir,
        true,
    )
}

fn fetch_recent_chats_inner(
    limit: i64,
    db_override: Option<&Path>,
    favorites_path: &Path,
    cache_path: Option<&Path>,
    force: bool,
    messages_per_chat: i64,
    avatar_cache_dir: &Path,
    include_avatars: bool,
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
            if index_cache_path_for(cp).is_file() {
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
    let contact_res = build_contact_resolution(&db, &sd, &sess_cols, &pushnames);
    let pic_map = if include_avatars {
        load_profile_pic_map(&db, &sd, &sess_cols)
    } else {
        HashMap::new()
    };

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
    let should_write_index = cache_path.is_some();
    let query_limit = if should_write_index { limit.max(50) } else { limit };
    stmt.bind_i64(1, query_limit);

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
    let mut index_chats: Vec<Value> = Vec::new();
    let mut row_idx: i64 = 0;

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

        let mut alias_list: Vec<String> = Vec::new();
        let mut push_alias = |s: &str| {
            let t = s.trim();
            if t.is_empty() || is_base64_blob(t) {
                return;
            }
            let tf = fold_text(t);
            if !alias_list.iter().any(|x| fold_text(x) == tf) {
                alias_list.push(t.to_string());
            }
        };
        if !partner.is_empty() {
            push_alias(&partner);
        }
        if let Some(pn) = pushnames.get(&jid) {
            push_alias(pn);
        }
        if !msg_push.trim().is_empty() {
            push_alias(&msg_push);
        }
        if let Some(extra) = contact_res.jid_aliases.get(&jid) {
            for e in extra {
                push_alias(e);
            }
        }

        let name_refs: Vec<&str> = alias_list.iter().map(|s| s.as_str()).collect();
        let phone = contact_res.resolve_phone(&jid, &name_refs);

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
        let is_fav = is_favorite_with_aliases(&name, &alias_list, &favorites);

        let in_primary = row_idx < limit;
        let messages = if in_primary && messages_per_chat > 0 {
            fetch_chat_messages(
                &db,
                pk,
                is_group,
                &msg_cols,
                &media_cols,
                &pushnames,
                messages_per_chat,
                now_ts,
                280,
            )
        } else if should_write_index {
            fetch_chat_messages(
                &db,
                pk,
                is_group,
                &msg_cols,
                &media_cols,
                &pushnames,
                5,
                now_ts,
                350,
            )
        } else {
            Vec::new()
        };

        let cached_avatar_path = if should_write_index || (in_primary && include_avatars) {
            ensure_cached_avatar_path(
                lookup_avatar_path(&jid, &pic_map).map(|p| p.as_path()),
                avatar_cache_dir,
            )
        } else {
            None
        };
        let avatar_path_str = cached_avatar_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        if should_write_index {
            let idx_msgs: Vec<Value> = if messages.len() > 5 {
                messages[messages.len() - 5..].to_vec()
            } else {
                messages.clone()
            };
            index_chats.push(json!({
                "pk": pk,
                "jid": jid,
                "phone": phone,
                "name": name,
                "aliases": alias_list,
                "avatar": "",
                "avatar_path": avatar_path_str,
                "is_group": is_group,
                "is_favorite": is_fav,
                "is_pinned": is_pinned,
                "unread": unread,
                "preview": preview,
                "from_me": from_me,
                "timestamp": if unix_ts > 0.0 { unix_ts.floor() as i64 } else { 0 },
                "time_label": format_relative_time(unix_ts, now_ts),
                "messages": idx_msgs,
            }));
        }

        if in_primary {
            let avatar_url = if include_avatars {
                encode_avatar_data_url_from_path(cached_avatar_path.as_deref())
            } else {
                String::new()
            };
            chats.push(json!({
                "pk": pk,
                "jid": jid,
                "phone": phone,
                "name": name,
                "aliases": alias_list,
                "initials": extract_initials(&name),
                "avatar": avatar_url,
                "avatar_path": avatar_path_str,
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
        row_idx += 1;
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

        let idx_path = index_cache_path_for(cp);
        let idx_payload = json!({
            "status": "ok",
            "updated_at": now_ts.floor() as i64,
            "unread_total": unread_total,
            "favorites": favorites,
            "chats": index_chats,
            "_cache": {
                "db_mtime": db_mtime,
                "favs_mtime": favs_mtime,
                "count": index_chats.len(),
            }
        });
        let _ = atomic_write_json(&idx_path, &idx_payload);
    }

    payload
}

// ── Rich Query Modes (--chat, --search, --since-minutes) ─────────────────────

fn load_best_cache(cache_path: &Path) -> Option<Value> {
    let idx_path = index_cache_path_for(cache_path);
    for p in [idx_path, cache_path.to_path_buf()] {
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if v.get("status").and_then(|s| s.as_str()) == Some("ok") {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn score_contact_match(query_f: &str, name: &str, aliases: &[String], phone: &str, jid: &str) -> i32 {
    if query_f.is_empty() {
        return 0;
    }
    let q_digits: String = query_f.chars().filter(|c| c.is_ascii_digit()).collect();
    if q_digits.len() >= 7 && !phone.is_empty() && phone.ends_with(&q_digits) {
        return 100;
    }
    if fold_text(jid) == query_f {
        return 100;
    }
    let mut best = 0;
    let q_tokens: Vec<&str> = query_f.split_whitespace().filter(|t| t.chars().count() >= 2).collect();
    let mut candidates: Vec<&str> = vec![name];
    for a in aliases {
        candidates.push(a.as_str());
    }
    for cand in candidates {
        let cf = fold_text(cand);
        if cf.is_empty() {
            continue;
        }
        if cf == query_f {
            best = best.max(100);
        } else if cf.starts_with(query_f) {
            best = best.max(88);
        } else if cf.split_whitespace().any(|w| w == query_f) {
            best = best.max(85);
        } else if query_f.split_whitespace().any(|w| w == cf && cf.chars().count() >= 3) {
            best = best.max(82);
        } else if !q_tokens.is_empty()
            && q_tokens
                .iter()
                .any(|qt| qt.chars().count() >= 3 && cf.split_whitespace().any(|cw| cw == *qt))
        {
            best = best.max(72);
        } else if cf.contains(query_f) || (cf.chars().count() >= 3 && query_f.contains(&cf)) {
            best = best.max(60);
        }
    }
    best
}

pub fn fetch_chat_thread(
    query: &str,
    messages_limit: i64,
    db_override: Option<&Path>,
    favorites_path: &Path,
    cache_path: &Path,
) -> Value {
    let fav_cfg = load_favorites_config(favorites_path);
    let favorites = fav_cfg.favorites;
    let query_f = fold_text(query);
    let msg_limit = messages_limit.clamp(1, 50);

    let resolved_db = match locate_db(db_override) {
        LocateResult::Ok(p) => Some(p),
        LocateResult::PermissionDenied => None,
        LocateResult::NotSignedIn => {
            return error_payload("not_signed_in", "Abre WhatsApp e inicia sesión.", &favorites);
        }
    };

    if let Some(ref db_path) = resolved_db {
        if let Ok(db) = SqliteDb::open_readonly(db_path) {
            let sd = if db_override.is_some() {
                let p = db_path.parent().unwrap_or(Path::new("."));
                if p.file_name().and_then(|n| n.to_str()) == Some("Message") {
                    p.parent().unwrap_or(p).to_path_buf()
                } else {
                    p.to_path_buf()
                }
            } else {
                shared_dir()
            };
            let sess_cols = db.table_columns("ZWACHATSESSION");
            let msg_cols = db.table_columns("ZWAMESSAGE");
            let media_cols = db.table_columns("ZWAMEDIAITEM");
            let pushnames = load_pushnames(&db);
            let contact_res = build_contact_resolution(&db, &sd, &sess_cols, &pushnames);

            let mut where_clauses: Vec<&str> = Vec::new();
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
            let sql = format!(
                "SELECT s.Z_PK, {jid}, {partner}, {unread}, {last_date}, {stype} \
                 FROM ZWACHATSESSION s {where_sql} \
                 ORDER BY {last_date} DESC, s.Z_PK DESC LIMIT 200",
                jid = s_col(&sess_cols, "ZCONTACTJID", "''"),
                partner = s_col(&sess_cols, "ZPARTNERNAME", "''"),
                unread = s_col(&sess_cols, "ZUNREADCOUNT", "0"),
                last_date = s_col(&sess_cols, "ZLASTMESSAGEDATE", "0"),
                stype = s_col(&sess_cols, "ZSESSIONTYPE", "0"),
            );
            let now_ts = now_unix();
            let mut scored: Vec<(i32, i64, Value)> = Vec::new();
            if let Ok(stmt) = db.prepare(&sql) {
                while stmt.step() == SQLITE_ROW {
                    let pk = stmt.col_i64(0);
                    let jid = stmt.col_text(1).unwrap_or_default().trim().to_string();
                    let partner = stmt.col_text(2).unwrap_or_default().trim().to_string();
                    let unread = stmt.col_i64(3).max(0);
                    let last_date = stmt.col_f64(4);
                    let session_type = stmt.col_i64(5);

                    let mut aliases: Vec<String> = Vec::new();
                    if !partner.is_empty() {
                        aliases.push(partner.clone());
                    }
                    if let Some(pn) = pushnames.get(&jid) {
                        if !aliases.iter().any(|x| fold_text(x) == fold_text(pn)) {
                            aliases.push(pn.clone());
                        }
                    }
                    if let Some(extra) = contact_res.jid_aliases.get(&jid) {
                        for e in extra {
                            if !aliases.iter().any(|x| fold_text(x) == fold_text(e)) {
                                aliases.push(e.clone());
                            }
                        }
                    }
                    let name_refs: Vec<&str> = aliases.iter().map(|s| s.as_str()).collect();
                    let phone = contact_res.resolve_phone(&jid, &name_refs);
                    let name = if !partner.is_empty() {
                        partner
                    } else if let Some(pn) = pushnames.get(&jid) {
                        pn.clone()
                    } else {
                        let fp = format_phone(&phone);
                        if !fp.is_empty() { fp } else { "Chat".to_string() }
                    };

                    let score = score_contact_match(&query_f, &name, &aliases, &phone, &jid);
                    if score <= 0 {
                        continue;
                    }
                    let is_group = jid.ends_with("@g.us") || session_type == 1;
                    let unix_ts = cocoa_to_unix(last_date);
                    let msgs = fetch_chat_messages(
                        &db,
                        pk,
                        is_group,
                        &msg_cols,
                        &media_cols,
                        &pushnames,
                        msg_limit,
                        now_ts,
                        500,
                    );
                    let preview = msgs
                        .last()
                        .and_then(|m| m.get("text"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    scored.push((
                        score,
                        unix_ts.floor() as i64,
                        json!({
                            "pk": pk,
                            "jid": jid,
                            "phone": phone,
                            "name": name,
                            "aliases": aliases,
                            "is_group": is_group,
                            "is_favorite": is_favorite_with_aliases(&name, &aliases, &favorites),
                            "unread": unread,
                            "preview": preview,
                            "timestamp": if unix_ts > 0.0 { unix_ts.floor() as i64 } else { 0 },
                            "time_label": format_relative_time(unix_ts, now_ts),
                            "messages": msgs,
                        }),
                    ));
                }
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
            let chats: Vec<Value> = scored.into_iter().take(5).map(|(_, _, v)| v).collect();
            return json!({
                "status": "ok",
                "source": "sqlite",
                "query": query,
                "updated_at": now_ts.floor() as i64,
                "chats": chats,
            });
        }
    }

    // Fallback to index/widget cache
    if let Some(cached) = load_best_cache(cache_path) {
        let now_ts = now_unix();
        let mut scored: Vec<(i32, i64, Value)> = Vec::new();
        if let Some(arr) = cached.get("chats").and_then(|v| v.as_array()) {
            for c in arr {
                let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let phone = c.get("phone").and_then(|v| v.as_str()).unwrap_or("");
                let jid = c.get("jid").and_then(|v| v.as_str()).unwrap_or("");
                let aliases: Vec<String> = c
                    .get("aliases")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                let sc = score_contact_match(&query_f, name, &aliases, phone, jid);
                if sc > 0 {
                    let ts = c.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
                    let mut c_fresh = c.clone();
                    if let Some(obj) = c_fresh.as_object_mut() {
                        obj.insert(
                            "time_label".to_string(),
                            Value::String(format_relative_time(ts as f64, now_ts)),
                        );
                    }
                    scored.push((sc, ts, c_fresh));
                }
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        let chats: Vec<Value> = scored.into_iter().take(5).map(|(_, _, v)| v).collect();
        return json!({
            "status": "ok",
            "source": "cache",
            "query": query,
            "updated_at": now_ts.floor() as i64,
            "chats": chats,
        });
    }

    error_payload(
        "permission_denied",
        "Activa Acceso total al disco en Configuración del Sistema.",
        &favorites,
    )
}

pub fn search_messages(
    query: &str,
    limit: i64,
    db_override: Option<&Path>,
    favorites_path: &Path,
    cache_path: &Path,
) -> Value {
    let fav_cfg = load_favorites_config(favorites_path);
    let favorites = fav_cfg.favorites;
    let query_f = fold_text(query);
    let max_hits = limit.clamp(1, 50) as usize;
    let now_ts = now_unix();

    if query_f.is_empty() {
        return json!({
            "status": "ok",
            "query": query,
            "updated_at": now_ts.floor() as i64,
            "matches": [],
        });
    }

    if let LocateResult::Ok(db_path) = locate_db(db_override) {
        if let Ok(db) = SqliteDb::open_readonly(&db_path) {
            let sess_cols = db.table_columns("ZWACHATSESSION");
            let msg_cols = db.table_columns("ZWAMESSAGE");
            if sess_cols.contains("Z_PK") && msg_cols.contains("ZTEXT") && msg_cols.contains("ZCHATSESSION") {
                let pushnames = load_pushnames(&db);
                let sql = format!(
                    "SELECT m.ZTEXT, {from_me}, {date_expr}, {push_expr}, {jid}, {partner} \
                     FROM ZWAMESSAGE m JOIN ZWACHATSESSION s ON s.Z_PK = m.ZCHATSESSION \
                     WHERE COALESCE(TRIM(m.ZTEXT), '') != '' \
                     ORDER BY {date_expr} DESC, m.Z_PK DESC LIMIT 3000",
                    from_me = m_col(&msg_cols, "ZISFROMME", "0"),
                    date_expr = m_col(&msg_cols, "ZMESSAGEDATE", "0"),
                    push_expr = m_col(&msg_cols, "ZPUSHNAME", "NULL"),
                    jid = s_col(&sess_cols, "ZCONTACTJID", "''"),
                    partner = s_col(&sess_cols, "ZPARTNERNAME", "''"),
                );
                let mut matches: Vec<Value> = Vec::new();
                if let Ok(stmt) = db.prepare(&sql) {
                    while stmt.step() == SQLITE_ROW {
                        let text = stmt.col_text(0).unwrap_or_default();
                        if !fold_text(&text).contains(&query_f) {
                            continue;
                        }
                        let from_me = stmt.col_i64(1) != 0;
                        let unix_ts = cocoa_to_unix(stmt.col_f64(2));
                        let mpush = stmt.col_text(3).unwrap_or_default();
                        let jid = stmt.col_text(4).unwrap_or_default().trim().to_string();
                        if jid.ends_with("@broadcast") || jid.ends_with("@newsletter") || jid.ends_with(".status") {
                            continue;
                        }
                        let partner = stmt.col_text(5).unwrap_or_default().trim().to_string();
                        let chat_name = if !partner.is_empty() {
                            partner
                        } else if let Some(pn) = pushnames.get(&jid) {
                            pn.clone()
                        } else if !mpush.trim().is_empty() {
                            mpush.trim().to_string()
                        } else {
                            "Chat".to_string()
                        };
                        matches.push(json!({
                            "chat_name": chat_name,
                            "jid": jid,
                            "from_me": from_me,
                            "text": safe_preview(Some(&text), 0, None, 320),
                            "timestamp": if unix_ts > 0.0 { unix_ts.floor() as i64 } else { 0 },
                            "time": format_msg_clock(unix_ts, now_ts),
                        }));
                        if matches.len() >= max_hits {
                            break;
                        }
                    }
                }
                return json!({
                    "status": "ok",
                    "source": "sqlite",
                    "query": query,
                    "updated_at": now_ts.floor() as i64,
                    "matches": matches,
                });
            }
        }
    }

    // Cache fallback
    if let Some(cached) = load_best_cache(cache_path) {
        let mut matches: Vec<Value> = Vec::new();
        if let Some(arr) = cached.get("chats").and_then(|v| v.as_array()) {
            for c in arr {
                let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or("Chat");
                let jid = c.get("jid").and_then(|v| v.as_str()).unwrap_or("");
                if let Some(msgs) = c.get("messages").and_then(|v| v.as_array()) {
                    for m in msgs.iter().rev() {
                        let txt = m.get("text").and_then(|v| v.as_str()).unwrap_or("");
                        if fold_text(txt).contains(&query_f) {
                            matches.push(json!({
                                "chat_name": cname,
                                "jid": jid,
                                "from_me": m.get("from_me").and_then(|v| v.as_bool()).unwrap_or(false),
                                "text": txt,
                                "timestamp": m.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0),
                                "time": m.get("time").and_then(|v| v.as_str()).unwrap_or(""),
                            }));
                            if matches.len() >= max_hits {
                                break;
                            }
                        }
                    }
                }
                if matches.len() >= max_hits {
                    break;
                }
            }
        }
        return json!({
            "status": "ok",
            "source": "cache",
            "query": query,
            "updated_at": now_ts.floor() as i64,
            "matches": matches,
        });
    }

    error_payload(
        "permission_denied",
        "Activa Acceso total al disco en Configuración del Sistema.",
        &favorites,
    )
}

pub fn fetch_since_minutes(
    minutes: i64,
    db_override: Option<&Path>,
    favorites_path: &Path,
    cache_path: &Path,
    avatar_dir: &Path,
) -> Value {
    let mins = minutes.clamp(1, 10_080);
    let now_ts = now_unix();
    let cutoff = (now_ts - (mins as f64) * 60.0).floor() as i64;

    let mut base = fetch_recent_chats_inner(
        30,
        db_override,
        favorites_path,
        None,
        true,
        12,
        avatar_dir,
        false,
    );
    let mut source = "sqlite";
    if base.get("status").and_then(|v| v.as_str()) != Some("ok") {
        if let Some(cached) = load_best_cache(cache_path) {
            base = cached;
            source = "cache";
        } else {
            return base;
        }
    }

    let mut filtered: Vec<Value> = Vec::new();
    if let Some(arr) = base.get("chats").and_then(|v| v.as_array()) {
        for c in arr {
            let cts = c.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
            if cts < cutoff {
                continue;
            }
            let mut obj = c.clone();
            if let Some(m) = obj.as_object_mut() {
                m.remove("avatar");
                if let Some(msgs) = m.get("messages").and_then(|v| v.as_array()) {
                    let recent_msgs: Vec<Value> = msgs
                        .iter()
                        .filter(|msg| {
                            let mts = msg.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
                            mts == 0 || mts >= cutoff
                        })
                        .cloned()
                        .collect();
                    m.insert("messages".to_string(), Value::Array(recent_msgs));
                }
            }
            filtered.push(obj);
        }
    }

    json!({
        "status": "ok",
        "source": source,
        "since_minutes": mins,
        "cutoff_timestamp": cutoff,
        "updated_at": now_ts.floor() as i64,
        "chats": filtered,
    })
}

// ── CLI Entrypoint ───────────────────────────────────────────────────────────

pub fn run_cli(args: &[String]) {
    let mut limit: i64 = 6;
    let mut messages: Option<i64> = None;
    let mut force = false;
    let mut db_override: Option<PathBuf> = None;
    let mut fav_toggle: Option<String> = None;
    let mut fav_add: Option<String> = None;
    let mut fav_remove: Option<String> = None;
    let mut fav_list = false;
    let mut chat_query: Option<String> = None;
    let mut search_query: Option<String> = None;
    let mut since_minutes: Option<i64> = None;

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
                    messages = v.parse::<i64>().ok();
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
            "--chat" => {
                if let Some(v) = args.get(i + 1) {
                    chat_query = Some(v.clone());
                    i += 1;
                }
            }
            "--search" => {
                if let Some(v) = args.get(i + 1) {
                    search_query = Some(v.clone());
                    i += 1;
                }
            }
            "--since-minutes" => {
                if let Some(v) = args.get(i + 1) {
                    since_minutes = v.parse::<i64>().ok();
                    i += 1;
                }
            }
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
    if let Some(q) = chat_query {
        let payload = fetch_chat_thread(
            &q,
            messages.unwrap_or(15),
            db_override.as_deref(),
            &fav_path,
            &cache_path,
        );
        println!("{}", payload);
        return;
    }
    if let Some(q) = search_query {
        let payload = search_messages(
            &q,
            limit.max(10),
            db_override.as_deref(),
            &fav_path,
            &cache_path,
        );
        println!("{}", payload);
        return;
    }
    if let Some(mins) = since_minutes {
        let payload = fetch_since_minutes(
            mins,
            db_override.as_deref(),
            &fav_path,
            &cache_path,
            &avatar_dir,
        );
        println!("{}", payload);
        return;
    }

    // Showcase / privacy mode applies ONLY to default widget listing so ada_router and tests stay untouched.
    if db_override.is_none() && sequoia_core::features::load_features().showcase_mode {
        let demo = json!({
            "status": "ok",
            "showcase": true,
            "unread_total": 3,
            "favorites": ["Ada Lab"],
            "chats": [
                {
                    "jid": "demo1@s.whatsapp.net",
                    "name": "Ada Lab",
                    "initials": "AL",
                    "phone": "",
                    "unread": 2,
                    "is_favorite": true,
                    "avatar": "",
                    "avatar_path": "",
                    "last_time": "10:12",
                    "last_msg": "Te compartí el PDF de notas en Typst",
                    "messages": [
                        { "from_me": false, "text": "Te compartí el PDF de notas en Typst", "time": "10:12" },
                        { "from_me": true, "text": "¡Gracias! Lo reviso en un momento.", "time": "10:14" }
                    ]
                },
                {
                    "jid": "demo2@s.whatsapp.net",
                    "name": "Equipo Física",
                    "initials": "EF",
                    "phone": "",
                    "unread": 1,
                    "is_favorite": false,
                    "avatar": "",
                    "avatar_path": "",
                    "last_time": "09:48",
                    "last_msg": "¿Nos vemos en el seminario a las 11:30?",
                    "messages": [
                        { "from_me": false, "text": "¿Nos vemos en el seminario a las 11:30?", "time": "09:48" }
                    ]
                },
                {
                    "jid": "demo3@s.whatsapp.net",
                    "name": "Café & Código",
                    "initials": "CC",
                    "phone": "",
                    "unread": 0,
                    "is_favorite": false,
                    "avatar": "",
                    "avatar_path": "",
                    "last_time": "Ayer",
                    "last_msg": "Quedó limpio el rice ✨",
                    "messages": [
                        { "from_me": false, "text": "Quedó limpio el rice ✨", "time": "Ayer" }
                    ]
                }
            ]
        });
        println!("{}", demo);
        return;
    }

    let payload = fetch_recent_chats(
        limit,
        db_override.as_deref(),
        &fav_path,
        Some(&cache_path),
        force,
        messages.unwrap_or(7),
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
        assert!(!is_favorite_name("Susana", &["Ana".to_string()]));
        assert!(is_favorite_name("David", &["David Papu".to_string()]));
        assert!(!is_favorite_name("David Trabajo", &["David Papu".to_string()]));
        let (removed, favs) = remove_favorite("mama <3", &fav_path, Some(&cache_path));
        assert!(removed);
        assert_eq!(favs, vec!["Juan Pérez"]);

        // Preserves extra watcher settings (defer_non_favorites_in_focus, burst_debounce_ms) on save!
        fs::write(
            &fav_path,
            r#"{"favorites":["Juan Pérez"],"enabled":true,"poll_seconds":30,"defer_non_favorites_in_focus":false,"burst_debounce_ms":5200}"#,
        )
        .unwrap();
        let (added2, _) = add_favorite("David Papu", &fav_path, Some(&cache_path));
        assert!(added2);
        let saved: Value = serde_json::from_str(&fs::read_to_string(&fav_path).unwrap()).unwrap();
        assert_eq!(saved["defer_non_favorites_in_focus"], false);
        assert_eq!(saved["burst_debounce_ms"], 5200);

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

        // Index cache must also be created alongside whatsapp.json
        let idx_path = index_cache_path_for(&cache_path);
        assert!(idx_path.is_file());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_lid_phone_resolution_david_and_rich_queries() {
        let dir = make_temp_dir("lid_david");
        let db_path = dir.join("ChatStorage.sqlite");
        let contacts_path = dir.join("ContactsV2.sqlite");
        let fav_path = dir.join("favs.json");
        let cache_path = dir.join("whatsapp.json");
        let avatar_cache = dir.join("avatars");

        let now_cocoa = now_unix() - COCOA_EPOCH_OFFSET;
        let db = SqliteDb::open_rw_create(&db_path).unwrap();
        db.exec(&format!(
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
            CREATE TABLE ZWAPROFILEPUSHNAME (
                ZJID TEXT,
                ZPUSHNAME TEXT
            );
            INSERT INTO ZWAPROFILEPUSHNAME VALUES ('103934786064414@lid', 'David Papu');
            INSERT INTO ZWACHATSESSION VALUES (1, '103934786064414@lid', 'David', 2, {t_recent}, 12, 0, 0, 0, 0);
            INSERT INTO ZWACHATSESSION VALUES (2, '5215511112222@s.whatsapp.net', 'Mamá <3', 0, {t_old}, 20, 0, 0, 0, 0);
            INSERT INTO ZWACHATSESSION VALUES (3, '5215599998888@s.whatsapp.net', 'Rosh', 1, {t_mid}, 30, 0, 0, 0, 0);
            INSERT INTO ZWAMESSAGE VALUES (10, 1, 'Oye bro', 0, 0, {t_recent_m2}, 'David Papu', NULL);
            INSERT INTO ZWAMESSAGE VALUES (11, 1, 'Ya compré los chilaquiles', 0, 0, {t_recent_m1}, 'David Papu', NULL);
            INSERT INTO ZWAMESSAGE VALUES (12, 1, 'Bajas ahorita?', 0, 0, {t_recent}, 'David Papu', NULL);
            INSERT INTO ZWAMESSAGE VALUES (20, 2, 'Cena lista', 0, 0, {t_old}, NULL, NULL);
            INSERT INTO ZWAMESSAGE VALUES (30, 3, 'Nos vemos en física', 0, 0, {t_mid}, NULL, NULL);
            ",
            t_recent = now_cocoa - 30.0,
            t_recent_m1 = now_cocoa - 40.0,
            t_recent_m2 = now_cocoa - 50.0,
            t_mid = now_cocoa - 1800.0,
            t_old = now_cocoa - 7200.0,
        ))
        .unwrap();

        // ContactsV2 maps David's LID -> real phone number
        let cdb = SqliteDb::open_rw_create(&contacts_path).unwrap();
        cdb.exec(
            "
            CREATE TABLE ZWAADDRESSBOOKCONTACT (
                Z_PK INTEGER PRIMARY KEY,
                ZFULLNAME TEXT,
                ZGIVENNAME TEXT,
                ZPHONENUMBER TEXT,
                ZWHATSAPPID TEXT,
                ZLID TEXT
            );
            INSERT INTO ZWAADDRESSBOOKCONTACT VALUES (1, 'David Papu', 'David', '+52 55 4321 9876', '5215543219876@s.whatsapp.net', '103934786064414@lid');
            ",
        )
        .unwrap();

        add_favorite("David Papu", &fav_path, None);

        // Fetch with widget limit=1 -> primary payload has 1 chat, index cache has all 3!
        let out = fetch_recent_chats(
            1,
            Some(&db_path),
            &fav_path,
            Some(&cache_path),
            true,
            5,
            &avatar_cache,
        );
        assert_eq!(out["status"], "ok");
        let chats = out["chats"].as_array().unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0]["name"], "David");
        assert_eq!(chats[0]["phone"], "5215543219876");
        assert_eq!(chats[0]["is_favorite"], true);

        let idx_raw = fs::read_to_string(index_cache_path_for(&cache_path)).unwrap();
        let idx_json: Value = serde_json::from_str(&idx_raw).unwrap();
        assert_eq!(idx_json["chats"].as_array().unwrap().len(), 3);

        // --chat matches both "David" and "David Papu"
        let thread = fetch_chat_thread("David Papu", 10, Some(&db_path), &fav_path, &cache_path);
        assert_eq!(thread["status"], "ok");
        let tchats = thread["chats"].as_array().unwrap();
        assert_eq!(tchats.len(), 1);
        assert_eq!(tchats[0]["phone"], "5215543219876");
        assert_eq!(tchats[0]["messages"].as_array().unwrap().len(), 3);

        // --search is accent-insensitive
        let srch = search_messages("fisica", 10, Some(&db_path), &fav_path, &cache_path);
        assert_eq!(srch["status"], "ok");
        let hits = srch["matches"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["chat_name"], "Rosh");

        // --since-minutes filters out old chat (2h ago)
        let recent = fetch_since_minutes(45, Some(&db_path), &fav_path, &cache_path, &avatar_cache);
        assert_eq!(recent["status"], "ok");
        let rnames: Vec<&str> = recent["chats"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        assert!(rnames.contains(&"David"));
        assert!(rnames.contains(&"Rosh"));
        assert!(!rnames.contains(&"Mamá <3"));

        // Non-padded protobuf/base64 blobs must be rejected as aliases
        assert!(is_base64_blob("CP6QwtkGGhI0NzMwOTE2NTQ1NzQ2NkBsaWQgAcABAKoCAPgCAYIEAggA"));
        assert!(!is_base64_blob("David Papu"));

        // Avatar path is exposed in both primary and index caches
        let profile_dir = dir.join("Media").join("Profile");
        fs::create_dir_all(&profile_dir).unwrap();
        let tiny_jpg: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0xff, 0xd9];
        fs::write(profile_dir.join("103934786064414@lid.jpg"), tiny_jpg).unwrap();
        let out_av = fetch_recent_chats(
            1,
            Some(&db_path),
            &fav_path,
            Some(&cache_path),
            true,
            5,
            &avatar_cache,
        );
        let av_path = out_av["chats"][0]["avatar_path"].as_str().unwrap_or("");
        assert!(!av_path.is_empty());
        assert!(Path::new(av_path).is_file());
        assert!(out_av["chats"][0]["avatar"].as_str().unwrap_or("").starts_with("data:image/jpeg;base64,"));
        let idx_av_raw = fs::read_to_string(index_cache_path_for(&cache_path)).unwrap();
        let idx_av_json: Value = serde_json::from_str(&idx_av_raw).unwrap();
        assert_eq!(idx_av_json["chats"][0]["avatar_path"].as_str().unwrap_or(""), av_path);
        assert_eq!(idx_av_json["chats"][0]["avatar"].as_str().unwrap_or(""), "");

        let _ = fs::remove_dir_all(dir);
    }
}
