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
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::raw::{c_char, c_int};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const COCOA_EPOCH_OFFSET: f64 = 978_307_200.0;
const REAL_MEDIA_TYPES: &str = "(1, 2, 3, 4, 5, 7, 8, 11, 13, 14, 15, 38, 46, 59)";
pub const WA_PENDING_TTL_SECS: f64 = 90.0;
pub const WA_PENDING_SEND_TTL_SECS: f64 = 90.0;
pub const WA_LAST_CONTACT_TTL_SECS: f64 = 300.0;
pub const WA_PENDING_CALL_TTL_SECS: f64 = 60.0;
pub const WA_PENDING_DISAMBIG_TTL_SECS: f64 = 60.0;
pub const WA_BURST_DEBOUNCE_MS: u64 = 4500;
pub const WA_BURST_MAX_WAIT_MS: u64 = 10000;

// ── Shared libsqlite3 FFI (read-only wrapper) ────────────────────────────────

use crate::memory::sqlite_ffi::{
    sqlite3_bind_int64, sqlite3_busy_timeout, sqlite3_close, sqlite3_column_double,
    sqlite3_column_int64, sqlite3_column_text, sqlite3_column_type, sqlite3_finalize,
    sqlite3_open_v2, sqlite3_prepare_v2, sqlite3_step, Sqlite3, Sqlite3Stmt, SQLITE_DONE,
    SQLITE_NULL, SQLITE_OK, SQLITE_OPEN_READONLY, SQLITE_OPEN_URI, SQLITE_ROW,
};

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
    #[serde(default = "default_true")]
    pub defer_non_favorites_in_focus: bool,
    #[serde(default = "default_burst_ms")]
    pub burst_debounce_ms: u64,
}

fn default_true() -> bool {
    true
}
fn default_poll() -> u64 {
    30
}
fn default_burst_ms() -> u64 {
    WA_BURST_DEBOUNCE_MS
}

impl Default for WaFavConfig {
    fn default() -> Self {
        Self {
            favorites: Vec::new(),
            enabled: true,
            poll_seconds: 30,
            announce_preview: false,
            conversational_read: true,
            defer_non_favorites_in_focus: true,
            burst_debounce_ms: WA_BURST_DEBOUNCE_MS,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct WaAlert {
    pub name: String,
    #[serde(default)]
    pub jid: String,
    #[serde(default)]
    pub phone: String,
    pub preview: String,
    #[serde(default)]
    pub messages: Vec<String>,
    #[serde(default)]
    pub pk: i64,
    #[serde(default)]
    pub timestamp: i64,
    #[serde(default)]
    pub urgent: bool,
}

impl WaAlert {
    pub fn full_spoken_body(&self) -> String {
        if self.messages.len() > 1 {
            self.messages.join(". ")
        } else if let Some(m) = self.messages.first() {
            if !m.trim().is_empty() {
                m.trim().to_string()
            } else {
                self.preview.trim().to_string()
            }
        } else {
            self.preview.trim().to_string()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WaPendingSend {
    pub name: String,
    #[serde(default)]
    pub jid: String,
    #[serde(default)]
    pub phone: String,
    pub message: String,
    #[serde(default)]
    pub avatar_path: String,
    #[serde(default)]
    pub avatar_data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WaLastContact {
    pub name: String,
    #[serde(default)]
    pub jid: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub avatar_path: String,
    #[serde(default)]
    pub avatar_data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WaPendingCall {
    pub name: String,
    #[serde(default)]
    pub jid: String,
    #[serde(default)]
    pub phone: String,
    /// `"phone"` | `"whatsapp"` | `"facetime_audio"` | `"facetime"`
    pub channel: String,
    #[serde(default)]
    pub video: bool,
    #[serde(default)]
    pub avatar_path: String,
    #[serde(default)]
    pub avatar_data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WaContactCandidate {
    pub name: String,
    #[serde(default)]
    pub jid: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub avatar_path: String,
    #[serde(default)]
    pub avatar_data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WaPendingDisambig {
    pub action: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub channel: String,
    #[serde(default)]
    pub video: bool,
    pub candidates: Vec<WaContactCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeferredWaEntry {
    pub name: String,
    #[serde(default)]
    pub jid: String,
    pub count: usize,
    pub messages: Vec<String>,
    pub last_ts: i64,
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

pub fn default_pending_send_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("whatsapp_pending_send.json")
}

pub fn default_last_contact_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("whatsapp_last_contact.json")
}

pub fn save_pending_wa_send(draft: &WaPendingSend, path: &Path) {
    let val = json!({
        "created_at": now_unix(),
        "name": draft.name,
        "jid": draft.jid,
        "phone": draft.phone,
        "message": draft.message,
        "avatar_path": draft.avatar_path,
        "avatar_data": draft.avatar_data,
    });
    atomic_write_json(path, &val);
}

pub fn load_pending_wa_send(path: &Path, ttl_secs: f64) -> Option<WaPendingSend> {
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let created = val.get("created_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if ttl_secs > 0.0 && (now_unix() - created) > ttl_secs {
        return None;
    }
    let name = val.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let message = val.get("message").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() || message.is_empty() {
        return None;
    }
    Some(WaPendingSend {
        name,
        jid: val.get("jid").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        phone: val.get("phone").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        message,
        avatar_path: val.get("avatar_path").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        avatar_data: val.get("avatar_data").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    })
}

pub fn clear_pending_wa_send(path: &Path) {
    let _ = fs::remove_file(path);
}

pub fn save_last_wa_contact(contact: &WaLastContact, path: &Path) {
    if contact.name.trim().is_empty() {
        return;
    }
    let val = json!({
        "updated_at": now_unix(),
        "name": contact.name.trim(),
        "jid": contact.jid,
        "phone": contact.phone,
        "avatar_path": contact.avatar_path,
        "avatar_data": contact.avatar_data,
    });
    atomic_write_json(path, &val);
}

pub fn load_last_wa_contact(path: &Path, ttl_secs: f64) -> Option<WaLastContact> {
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let updated = val.get("updated_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if ttl_secs > 0.0 && (now_unix() - updated) > ttl_secs {
        return None;
    }
    let name = val.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() {
        return None;
    }
    Some(WaLastContact {
        name,
        jid: val.get("jid").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        phone: val.get("phone").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        avatar_path: val.get("avatar_path").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        avatar_data: val.get("avatar_data").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    })
}

pub fn phone_from_jid(jid: &str) -> String {
    if let Some((digits, domain)) = jid.split_once('@') {
        if domain == "s.whatsapp.net" && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return digits.to_string();
        }
    }
    String::new()
}

pub fn default_widget_cache_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-widgets")
        .join("whatsapp.json")
}

pub fn default_index_cache_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-widgets")
        .join("whatsapp_index.json")
}

pub fn default_pending_call_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("pending_call.json")
}

pub fn default_pending_disambig_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("pending_disambig.json")
}

pub fn default_deferred_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("whatsapp_deferred.json")
}

pub fn default_focus_mode_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("focus_mode.json")
}

pub fn save_pending_call(draft: &WaPendingCall, path: &Path) {
    let val = json!({
        "created_at": now_unix(),
        "name": draft.name,
        "jid": draft.jid,
        "phone": draft.phone,
        "channel": draft.channel,
        "video": draft.video,
        "avatar_path": draft.avatar_path,
        "avatar_data": draft.avatar_data,
    });
    atomic_write_json(path, &val);
}

pub fn load_pending_call(path: &Path, ttl_secs: f64) -> Option<WaPendingCall> {
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let created = val.get("created_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if ttl_secs > 0.0 && (now_unix() - created) > ttl_secs {
        return None;
    }
    let name = val.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let channel = val.get("channel").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() || channel.is_empty() {
        return None;
    }
    Some(WaPendingCall {
        name,
        jid: val.get("jid").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        phone: val.get("phone").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        channel,
        video: val.get("video").and_then(|v| v.as_bool()).unwrap_or(false),
        avatar_path: val.get("avatar_path").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        avatar_data: val.get("avatar_data").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    })
}

pub fn clear_pending_call(path: &Path) {
    let _ = fs::remove_file(path);
}

pub fn save_pending_disambig(dis: &WaPendingDisambig, path: &Path) {
    let val = json!({
        "created_at": now_unix(),
        "action": dis.action,
        "message": dis.message,
        "channel": dis.channel,
        "video": dis.video,
        "candidates": dis.candidates,
    });
    atomic_write_json(path, &val);
}

pub fn load_pending_disambig(path: &Path, ttl_secs: f64) -> Option<WaPendingDisambig> {
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let created = val.get("created_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if ttl_secs > 0.0 && (now_unix() - created) > ttl_secs {
        return None;
    }
    let action = val.get("action").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let candidates: Vec<WaContactCandidate> = val
        .get("candidates")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    if action.is_empty() || candidates.is_empty() {
        return None;
    }
    Some(WaPendingDisambig {
        action,
        message: val.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        channel: val.get("channel").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        video: val.get("video").and_then(|v| v.as_bool()).unwrap_or(false),
        candidates,
    })
}

pub fn clear_pending_disambig(path: &Path) {
    let _ = fs::remove_file(path);
}

pub fn set_focus_mode(path: &Path, active: bool) {
    let val = json!({
        "active": active,
        "updated_at": now_unix(),
    });
    atomic_write_json(path, &val);
}

pub fn is_focus_mode_active(focus_path: &Path) -> bool {
    if let Ok(raw) = fs::read_to_string(focus_path) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if val.get("active").and_then(|v| v.as_bool()).unwrap_or(false) {
                return true;
            }
        }
    }
    let pomo = sequoia_core::pomo::load_state();
    pomo.running && pomo.state == "work"
}

pub fn is_urgent_message(messages: &[String], preview: &str) -> bool {
    if messages.len() >= 3 {
        return true;
    }
    let combined = if messages.is_empty() {
        fold_text(preview)
    } else {
        fold_text(&messages.join(" "))
    };
    let urgent_kws = [
        "urgente",
        "emergencia",
        "llamame",
        "ayuda",
        "hospital",
        "accidente",
        "ya llegue",
        "abreme",
        "en la puerta",
        "911",
        "importante",
        "contesta porfa",
        "llamada",
    ];
    urgent_kws.iter().any(|kw| combined.contains(kw))
}

pub fn queue_deferred_wa_alerts(alerts: &[WaAlert], path: &Path) {
    if alerts.is_empty() {
        return;
    }
    let mut entries: Vec<DeferredWaEntry> = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    for a in alerts {
        let key = if !a.jid.is_empty() {
            a.jid.clone()
        } else {
            fold_text(&a.name)
        };
        let msgs: Vec<String> = if a.messages.is_empty() {
            if a.preview.trim().is_empty() {
                Vec::new()
            } else {
                vec![a.preview.trim().to_string()]
            }
        } else {
            a.messages.clone()
        };
        let add_n = msgs.len().max(1);
        if let Some(existing) = entries.iter_mut().find(|e| {
            let ek = if !e.jid.is_empty() {
                e.jid.clone()
            } else {
                fold_text(&e.name)
            };
            ek == key
        }) {
            existing.count += add_n;
            for m in msgs {
                if existing.messages.last().map(|s| s.as_str()) != Some(m.as_str()) {
                    existing.messages.push(m);
                }
            }
            if existing.messages.len() > 8 {
                let drop_n = existing.messages.len() - 8;
                existing.messages.drain(0..drop_n);
            }
            existing.last_ts = existing.last_ts.max(a.timestamp);
        } else {
            entries.push(DeferredWaEntry {
                name: a.name.clone(),
                jid: a.jid.clone(),
                count: add_n,
                messages: msgs,
                last_ts: a.timestamp,
            });
        }
    }

    if let Ok(val) = serde_json::to_value(&entries) {
        atomic_write_json(path, &val);
    }
}

pub fn take_deferred_wa_entries(path: &Path) -> Vec<DeferredWaEntry> {
    let entries: Vec<DeferredWaEntry> = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let _ = fs::remove_file(path);
    entries
}

pub fn format_deferred_summary(entries: &[DeferredWaEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = entries
        .iter()
        .take(5)
        .map(|e| {
            if e.count <= 1 {
                format!("{} (1 mensaje)", e.name)
            } else {
                format!("{} ({} mensajes)", e.name, e.count)
            }
        })
        .collect();
    let joined = if parts.len() == 1 {
        parts[0].clone()
    } else {
        format!(
            "{} y {}",
            parts[..parts.len() - 1].join(", "),
            parts[parts.len() - 1]
        )
    };
    format!("Mientras estabas concentrado te escribieron {}.", joined)
}

pub fn default_watcher_log_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("wa_watcher.log")
}

fn log_watcher_event(msg: &str) {
    let path = default_watcher_log_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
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
        let a = &alerts[0];
        let name = if a.name.is_empty() {
            "un contacto favorito"
        } else {
            &a.name
        };
        let n_msgs = a.messages.len();
        let urgent_prefix = if a.urgent { "Aviso urgente. " } else { "" };
        let msg = if n_msgs > 1 {
            format!("{}Te escribió {} {} mensajes por WhatsApp.", urgent_prefix, name, n_msgs)
        } else {
            format!("{}Te escribió {} por WhatsApp.", urgent_prefix, name)
        };
        let body = a.full_spoken_body();
        if announce_preview && !body.is_empty() {
            return format!("{} Dice: {}", msg, body);
        }
        if ask_to_read {
            let ask = if n_msgs > 1 {
                "¿Quieres que te los lea?"
            } else {
                "¿Quieres que te lo lea?"
            };
            return format!("{} {}", msg, ask);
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

// ── Burst Debouncer (groups consecutive messages for 4–5s before speaking) ───

struct BufferedBurst {
    alert: WaAlert,
    first_seen: Instant,
    last_seen: Instant,
}

#[derive(Default)]
pub struct BurstAccumulator {
    order: Vec<String>,
    pending: HashMap<String, BufferedBurst>,
}

impl BurstAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn push(&mut self, mut alert: WaAlert, now: Instant) {
        let key = if !alert.jid.is_empty() {
            alert.jid.clone()
        } else {
            fold_text(&alert.name)
        };
        if alert.messages.is_empty() && !alert.preview.trim().is_empty() {
            alert.messages.push(alert.preview.trim().to_string());
        }
        if let Some(existing) = self.pending.get_mut(&key) {
            for m in alert.messages {
                if !m.trim().is_empty()
                    && existing.alert.messages.last().map(|s| s.as_str()) != Some(m.as_str())
                {
                    existing.alert.messages.push(m);
                }
            }
            if existing.alert.messages.len() > 8 {
                let drop_n = existing.alert.messages.len() - 8;
                existing.alert.messages.drain(0..drop_n);
            }
            if !alert.preview.trim().is_empty() {
                existing.alert.preview = alert.preview;
            }
            if !alert.phone.is_empty() {
                existing.alert.phone = alert.phone;
            }
            existing.alert.pk = existing.alert.pk.max(alert.pk);
            existing.alert.timestamp = existing.alert.timestamp.max(alert.timestamp);
            existing.alert.urgent = existing.alert.urgent || alert.urgent;
            existing.last_seen = now;
        } else {
            self.order.push(key.clone());
            self.pending.insert(
                key,
                BufferedBurst {
                    alert,
                    first_seen: now,
                    last_seen: now,
                },
            );
        }
    }

    pub fn flush_ready(
        &mut self,
        now: Instant,
        debounce: Duration,
        max_wait: Duration,
    ) -> Vec<WaAlert> {
        let mut ready_keys: Vec<String> = Vec::new();
        for k in &self.order {
            if let Some(b) = self.pending.get(k) {
                let since_last = now.saturating_duration_since(b.last_seen);
                let since_first = now.saturating_duration_since(b.first_seen);
                if since_last >= debounce || since_first >= max_wait {
                    ready_keys.push(k.clone());
                }
            }
        }
        let mut out = Vec::new();
        for k in ready_keys {
            if let Some(b) = self.pending.remove(&k) {
                out.push(b.alert);
            }
            self.order.retain(|x| x != &k);
        }
        out
    }
}

// ── Watcher Helpers ──────────────────────────────────────────────────────────

fn alpha_tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 2 && t.chars().any(|c| c.is_alphabetic()))
        .map(|t| t.to_string())
        .collect()
}

pub fn is_favorite_name(chat_name: &str, favorites: &[String]) -> bool {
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
        // Single-token favorite (e.g. "David", "Mamá", "Rosh") matches any chat containing that whole token
        // (e.g. "David Papu", "Mamá <3", "Rosh💜"), without matching substrings like "Ana" in "Susana".
        if fav_tokens.len() == 1 {
            if chat_tokens.iter().any(|ct| ct == &fav_tokens[0]) {
                return true;
            }
            continue;
        }
        // Multi-token favorite (e.g. "David Papu"): matches if chat has all favorite tokens,
        // OR if chat is a single-token primary name matching the first token (e.g. chat "David").
        // Does NOT falsely match a distinct multi-token contact like "David Trabajo".
        if fav_tokens.iter().all(|ft| chat_tokens.iter().any(|ct| ct == ft)) {
            return true;
        }
        if chat_tokens.len() == 1 && chat_tokens[0].chars().count() >= 3 && chat_tokens[0] == fav_tokens[0] {
            return true;
        }
    }
    false
}

fn is_favorite_with_aliases(name: &str, aliases: &[String], favorites: &[String]) -> bool {
    is_favorite_name(name, favorites) || aliases.iter().any(|a| is_favorite_name(a, favorites))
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

fn safe_preview_len(text: Option<&str>, mtype: i64, media_title: Option<&str>, max_len: usize) -> String {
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
    if max_len > 1 && collapsed.chars().count() > max_len {
        let mut s: String = collapsed.chars().take(max_len - 1).collect();
        s.push('…');
        s
    } else {
        collapsed
    }
}

fn safe_preview(text: Option<&str>, mtype: i64, media_title: Option<&str>) -> String {
    safe_preview_len(text, mtype, media_title, 400)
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

fn lookup_phone_in_index(index_path: &Path, jid: &str, name: &str) -> String {
    let raw = match fs::read_to_string(index_path) {
        Ok(r) => r,
        Err(_) => return String::new(),
    };
    let val: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return String::new(),
    };
    let Some(chats) = val.get("chats").and_then(|v| v.as_array()) else {
        return String::new();
    };
    let nf = fold_text(name);
    for c in chats {
        let cjid = c.get("jid").and_then(|v| v.as_str()).unwrap_or("");
        let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let cphone = c.get("phone").and_then(|v| v.as_str()).unwrap_or("");
        if cphone.is_empty() {
            continue;
        }
        if (!jid.is_empty() && cjid == jid) || (!nf.is_empty() && fold_text(cname) == nf) {
            return cphone.to_string();
        }
    }
    String::new()
}

fn check_new_messages_split(
    db_override: Option<&Path>,
    fav_path: &Path,
    seen_path: &Path,
    index_cache_path: &Path,
    in_focus: bool,
) -> (Vec<WaAlert>, Vec<WaAlert>) {
    let fav_cfg = load_wa_fav_config(fav_path);
    if !fav_cfg.enabled {
        return (Vec::new(), Vec::new());
    }
    let db_path = match locate_db(db_override) {
        Some(p) => p,
        None => return (Vec::new(), Vec::new()),
    };
    let db = match RoDb::open_readonly(&db_path) {
        Some(d) => d,
        None => return (Vec::new(), Vec::new()),
    };

    let msg_cols = db.table_columns("ZWAMESSAGE");
    let sess_cols = db.table_columns("ZWACHATSESSION");
    if !msg_cols.contains("Z_PK") || !msg_cols.contains("ZCHATSESSION") || !sess_cols.contains("Z_PK") {
        return (Vec::new(), Vec::new());
    }

    let (current_max_pk, current_max_ts) = if msg_cols.contains("ZMESSAGEDATE") {
        match db.prepare("SELECT COALESCE(MAX(Z_PK), 0), COALESCE(MAX(ZMESSAGEDATE), 0) FROM ZWAMESSAGE") {
            Some(st) if st.step() == SQLITE_ROW => (st.col_i64(0), cocoa_to_unix(st.col_f64(1))),
            _ => return (Vec::new(), Vec::new()),
        }
    } else {
        match db.prepare("SELECT COALESCE(MAX(Z_PK), 0) FROM ZWAMESSAGE") {
            Some(st) if st.step() == SQLITE_ROW => (st.col_i64(0), now_unix()),
            _ => return (Vec::new(), Vec::new()),
        }
    };

    if !seen_path.is_file() {
        atomic_write_json(
            seen_path,
            &json!({"last_pk": current_max_pk, "last_ts": if current_max_ts > 0.0 { current_max_ts } else { now_unix() }}),
        );
        return (Vec::new(), Vec::new());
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
            return (Vec::new(), Vec::new());
        }
    };

    if current_max_pk <= last_pk {
        return (Vec::new(), Vec::new());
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
         ORDER BY m.Z_PK ASC LIMIT 60"
    );

    let stmt = match db.prepare(&sql) {
        Some(s) => s,
        None => return (Vec::new(), Vec::new()),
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
    let mut by_chat: HashMap<String, (WaAlert, bool)> = HashMap::new();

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
        let mut aliases: Vec<String> = Vec::new();
        if !partner.is_empty() {
            aliases.push(partner.clone());
        }
        if let Some(pn) = pushnames.get(&jid) {
            aliases.push(pn.clone());
        }
        if !mpush.is_empty() {
            aliases.push(mpush.clone());
        }
        let name = if !partner.is_empty() {
            partner
        } else if let Some(pn) = pushnames.get(&jid) {
            pn.clone()
        } else if !mpush.is_empty() {
            mpush
        } else {
            String::new()
        };
        if name.is_empty() {
            continue;
        }
        let is_fav = is_favorite_with_aliases(&name, &aliases, &fav_cfg.favorites);
        if !is_fav && !(in_focus && fav_cfg.defer_non_favorites_in_focus) {
            continue;
        }
        let body = safe_preview(
            stmt.col_text(1).as_deref(),
            stmt.col_i64(2),
            stmt.col_text(5).as_deref(),
        );
        let key = if !jid.is_empty() { jid.clone() } else { fold_text(&name) };
        if let Some((existing, _)) = by_chat.get_mut(&key) {
            if !body.is_empty() {
                existing.messages.push(body.clone());
                existing.preview = body;
            }
            existing.pk = existing.pk.max(pk);
            existing.timestamp = existing.timestamp.max(msg_unix.floor() as i64);
        } else {
            order.push(key.clone());
            let mut phone = phone_from_jid(&jid);
            if phone.is_empty() {
                phone = lookup_phone_in_index(index_cache_path, &jid, &name);
            }
            by_chat.insert(
                key,
                (
                    WaAlert {
                        name,
                        jid,
                        phone,
                        preview: body.clone(),
                        messages: if body.is_empty() { Vec::new() } else { vec![body] },
                        pk,
                        timestamp: msg_unix.floor() as i64,
                        urgent: false,
                    },
                    is_fav,
                ),
            );
        }
    }

    let new_last_ts = last_ts.max(current_max_ts);
    atomic_write_json(
        seen_path,
        &json!({"last_pk": max_seen_pk, "last_ts": if new_last_ts > 0.0 { new_last_ts } else { now_ts }}),
    );

    let mut notify_now = Vec::new();
    let mut defer = Vec::new();
    for k in order {
        if let Some((mut alert, is_fav)) = by_chat.remove(&k) {
            if is_fav {
                notify_now.push(alert);
            } else if is_urgent_message(&alert.messages, &alert.preview) {
                alert.urgent = true;
                notify_now.push(alert);
            } else if in_focus && fav_cfg.defer_non_favorites_in_focus {
                defer.push(alert);
            }
        }
    }
    (notify_now, defer)
}

/// Extract recent consecutive incoming message texts from a cached chat entry.
fn extract_incoming_tail_messages(chat: &Value, prev_ts: i64, unread: i64) -> Vec<String> {
    let Some(arr) = chat.get("messages").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut incoming: Vec<String> = Vec::new();
    for m in arr.iter().rev() {
        let fm = m.get("from_me").and_then(|v| v.as_bool()).unwrap_or(false);
        if fm {
            break;
        }
        let mts = m.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
        if prev_ts > 0 && mts > 0 && mts <= prev_ts {
            break;
        }
        let txt = m.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !txt.is_empty() {
            incoming.push(txt.to_string());
        }
        if incoming.len() >= (unread.max(1).min(6) as usize) {
            break;
        }
    }
    incoming.reverse();
    incoming
}

/// Fallback watcher reading Übersicht's fresh `whatsapp_index.json` or `whatsapp.json`
/// when `Ada.app` lacks Full Disk Access to open `ChatStorage.sqlite` directly.
pub fn check_new_messages_from_cache_split(
    cache_path: &Path,
    fav_path: &Path,
    seen_path: &Path,
    in_focus: bool,
) -> (Vec<WaAlert>, Vec<WaAlert>) {
    let fav_cfg = load_wa_fav_config(fav_path);
    if !fav_cfg.enabled {
        return (Vec::new(), Vec::new());
    }
    let raw = match fs::read_to_string(cache_path) {
        Ok(r) => r,
        Err(_) => return (Vec::new(), Vec::new()),
    };
    let data: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return (Vec::new(), Vec::new()),
    };
    if data.get("status").and_then(|v| v.as_str()) != Some("ok") {
        return (Vec::new(), Vec::new());
    }
    let chats = match data.get("chats").and_then(|v| v.as_array()) {
        Some(a) => a,
        None => return (Vec::new(), Vec::new()),
    };

    let mut seen_obj: Value = fs::read_to_string(seen_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| json!({}));

    let has_watermarks = seen_obj
        .get("cache_watermarks")
        .and_then(|v| v.as_object())
        .is_some();

    let mut prev_wm: HashMap<String, (i64, i64, String)> = HashMap::new();
    if let Some(map) = seen_obj.get("cache_watermarks").and_then(|v| v.as_object()) {
        for (k, v) in map {
            let ts = v.get("ts").and_then(|x| x.as_i64()).unwrap_or(0);
            let u = v.get("unread").and_then(|x| x.as_i64()).unwrap_or(0);
            let pv = v.get("preview").and_then(|x| x.as_str()).unwrap_or("").to_string();
            prev_wm.insert(k.clone(), (ts, u, pv));
        }
    }

    let now_ts = now_unix().floor() as i64;
    let mut new_wm = serde_json::Map::new();
    for (k, (ts, u, pv)) in &prev_wm {
        new_wm.insert(k.clone(), json!({"ts": ts, "unread": u, "preview": pv}));
    }

    let mut notify_now: Vec<WaAlert> = Vec::new();
    let mut defer: Vec<WaAlert> = Vec::new();
    let mut seen_alert_keys: HashSet<String> = HashSet::new();

    for c in chats {
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        let jid = c.get("jid").and_then(|v| v.as_str()).unwrap_or("").trim();
        let phone = c
            .get("phone")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| phone_from_jid(jid));
        let aliases: Vec<String> = c
            .get("aliases")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        let key = if !jid.is_empty() {
            jid.to_string()
        } else {
            fold_text(name)
        };
        let ts = c.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
        let unread = c.get("unread").and_then(|v| v.as_i64()).unwrap_or(0);
        let from_me = c.get("from_me").and_then(|v| v.as_bool()).unwrap_or(false);
        let preview = c.get("preview").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();

        new_wm.insert(key.clone(), json!({"ts": ts, "unread": unread, "preview": preview}));

        if !has_watermarks {
            continue;
        }
        if from_me || unread <= 0 {
            continue;
        }
        let is_fav = is_favorite_with_aliases(name, &aliases, &fav_cfg.favorites);
        if !is_fav && !(in_focus && fav_cfg.defer_non_favorites_in_focus) {
            continue;
        }
        if ts > 0 && ts < (now_ts - 900) {
            continue;
        }
        let prev_ts = prev_wm.get(&key).map(|(pts, _, _)| *pts).unwrap_or(0);
        let is_new = match prev_wm.get(&key) {
            None => true,
            Some((pts, prev_unread, prev_preview)) => {
                ts > *pts
                    || (ts == *pts
                        && (unread > *prev_unread
                            || (!preview.is_empty() && preview != *prev_preview)))
            }
        };
        if is_new && seen_alert_keys.insert(key.clone()) {
            let mut msgs = extract_incoming_tail_messages(c, prev_ts, unread);
            if msgs.is_empty() && !preview.is_empty() {
                msgs.push(preview.clone());
            }
            let mut alert = WaAlert {
                name: name.to_string(),
                jid: jid.to_string(),
                phone,
                preview,
                messages: msgs,
                pk: c.get("pk").and_then(|v| v.as_i64()).unwrap_or(0),
                timestamp: ts,
                urgent: false,
            };
            if is_fav {
                notify_now.push(alert);
            } else if is_urgent_message(&alert.messages, &alert.preview) {
                alert.urgent = true;
                notify_now.push(alert);
            } else if in_focus && fav_cfg.defer_non_favorites_in_focus {
                defer.push(alert);
            }
        }
    }

    if let Some(obj) = seen_obj.as_object_mut() {
        obj.insert("cache_watermarks".to_string(), Value::Object(new_wm));
    }
    atomic_write_json(seen_path, &seen_obj);

    if !has_watermarks {
        log_watcher_event(&format!(
            "initialized widget_cache watermark ({} chats)",
            chats.len()
        ));
    }
    (notify_now, defer)
}

#[allow(dead_code)]
pub fn check_new_favorite_messages_from_cache(
    cache_path: &Path,
    fav_path: &Path,
    seen_path: &Path,
) -> Vec<WaAlert> {
    check_new_messages_from_cache_split(cache_path, fav_path, seen_path, false).0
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
                8.0,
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

fn trigger_ada_voice_listen() -> bool {
    let bin = home_dir().join("Scripts/widgets/Ada.app/Contents/MacOS/Ada");
    let ok = match std::process::Command::new(&bin)
        .args(["--action", "voice"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(st) => st.success(),
        Err(_) => false,
    };
    log_watcher_event(&format!("voice_listen_triggered ok={}", ok));
    ok
}

/// Tracks recent non-VIP deferred messages across polls during focus mode so that
/// 3+ consecutive messages from the same chat within `window` escalate to an urgent alert.
#[derive(Default)]
pub struct FocusBurstTracker {
    recent: HashMap<String, Vec<(Instant, String)>>,
}

impl FocusBurstTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn filter_escalations(
        &mut self,
        deferred: Vec<WaAlert>,
        now: Instant,
        window: Duration,
    ) -> (Vec<WaAlert>, Vec<WaAlert>) {
        let mut escalated = Vec::new();
        let mut still_deferred = Vec::new();
        for mut a in deferred {
            let key = if !a.jid.is_empty() {
                a.jid.clone()
            } else {
                fold_text(&a.name)
            };
            let list = self.recent.entry(key.clone()).or_default();
            list.retain(|(t, _)| now.saturating_duration_since(*t) <= window);
            if a.messages.is_empty() && !a.preview.trim().is_empty() {
                list.push((now, a.preview.trim().to_string()));
            } else {
                for m in &a.messages {
                    if !m.trim().is_empty() {
                        list.push((now, m.trim().to_string()));
                    }
                }
            }
            if list.len() >= 3 {
                a.urgent = true;
                a.messages = list.iter().map(|(_, m)| m.clone()).collect();
                if let Some(last) = a.messages.last() {
                    a.preview = last.clone();
                }
                self.recent.remove(&key);
                escalated.push(a);
            } else {
                still_deferred.push(a);
            }
        }
        (escalated, still_deferred)
    }

    pub fn clear(&mut self) {
        self.recent.clear();
    }
}

fn file_mtime_secs(path: &Path) -> Option<f64> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .and_then(|t| {
            t.duration_since(UNIX_EPOCH)
                .map_err(|_| std::io::Error::new(ErrorKind::Other, "time"))
        })
        .ok()
        .map(|d| d.as_secs_f64())
}

pub fn whatsapp_watcher_loop(stop: Arc<AtomicBool>, busy: Arc<AtomicBool>, cfg: AdaConfig) {
    let mut last_db_mtime: Option<f64> = None;
    let mut last_cache_mtime: Option<f64> = None;
    let mut active_mode = "";
    let mut burst_buf = BurstAccumulator::new();
    let mut focus_tracker = FocusBurstTracker::new();
    let actions_sh = home_dir().join("Scripts/widgets/actions.sh");
    let db_override = cfg
        .whatsapp_db_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(sequoia_core::config::expand_path);
    let fav_path = cfg
        .whatsapp_favorites_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(sequoia_core::config::expand_path)
        .unwrap_or_else(default_favorites_path);
    let pending_path = cfg
        .whatsapp_pending_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(sequoia_core::config::expand_path)
        .unwrap_or_else(default_pending_path);
    let last_contact_path = cfg
        .whatsapp_last_contact_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(sequoia_core::config::expand_path)
        .unwrap_or_else(default_last_contact_path);
    let deferred_path = cfg
        .whatsapp_deferred_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(sequoia_core::config::expand_path)
        .unwrap_or_else(default_deferred_path);
    let focus_path = cfg
        .focus_mode_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(sequoia_core::config::expand_path)
        .unwrap_or_else(default_focus_mode_path);
    let seen_path = default_seen_path();
    let index_cache_path = cfg
        .whatsapp_index_cache_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(sequoia_core::config::expand_path)
        .unwrap_or_else(default_index_cache_path);
    let widget_cache_path = default_widget_cache_path();

    log_watcher_event("watcher started");

    while !stop.load(Ordering::Relaxed) {
        let fav_cfg = load_wa_fav_config(&fav_path);
        let in_focus = is_focus_mode_active(&focus_path);
        if !in_focus {
            focus_tracker.clear();
        }
        let debounce_dur = Duration::from_millis(fav_cfg.burst_debounce_ms.clamp(2000, 10000));
        let max_wait_dur = Duration::from_millis(WA_BURST_MAX_WAIT_MS);

        if fav_cfg.enabled {
            let mut new_notify: Vec<WaAlert> = Vec::new();
            let mut new_defer: Vec<WaAlert> = Vec::new();
            let mut used_direct = false;

            if let Some(db_path) = locate_db(db_override.as_deref()) {
                if RoDb::open_readonly(&db_path).is_some() {
                    used_direct = true;
                    if active_mode != "direct_sqlite" {
                        active_mode = "direct_sqlite";
                        log_watcher_event("mode=direct_sqlite");
                    }
                    if let Some(cur_mtime) = get_db_mtime(&db_path) {
                        let changed = match last_db_mtime {
                            Some(prev) => (cur_mtime - prev).abs() > 1e-6,
                            None => true,
                        };
                        if changed {
                            last_db_mtime = Some(cur_mtime);
                            let (n, d) = check_new_messages_split(
                                db_override.as_deref(),
                                &fav_path,
                                &seen_path,
                                &index_cache_path,
                                in_focus,
                            );
                            new_notify = n;
                            new_defer = d;
                            if !new_notify.is_empty() {
                                let actions_str = actions_sh.to_string_lossy().into_owned();
                                let _ = run_cmd_timeout(
                                    &["/bin/bash", &actions_str, "wa-refresh"],
                                    5.0,
                                    None,
                                );
                            }
                        }
                    }
                }
            }

            if !used_direct {
                if active_mode != "widget_cache" {
                    active_mode = "widget_cache";
                    log_watcher_event("mode=widget_cache (direct sqlite unavailable / no FDA)");
                }
                let idx_mt = file_mtime_secs(&index_cache_path);
                let wid_mt = file_mtime_secs(&widget_cache_path);
                let chosen: Option<(&PathBuf, f64)> = match (idx_mt, wid_mt) {
                    (Some(im), Some(wm)) => {
                        if wm > im + 1.0 {
                            Some((&widget_cache_path, wm))
                        } else {
                            Some((&index_cache_path, im))
                        }
                    }
                    (Some(im), None) => Some((&index_cache_path, im)),
                    (None, Some(wm)) => Some((&widget_cache_path, wm)),
                    (None, None) => None,
                };
                if let Some((chosen_cache, cur_cm)) = chosen {
                    let changed = match last_cache_mtime {
                        Some(prev) => (cur_cm - prev).abs() > 1e-6,
                        None => true,
                    };
                    if changed {
                        last_cache_mtime = Some(cur_cm);
                        let (n, d) = check_new_messages_from_cache_split(
                            chosen_cache,
                            &fav_path,
                            &seen_path,
                            in_focus,
                        );
                        new_notify = n;
                        new_defer = d;
                    }
                }
            }

            let now_inst = Instant::now();
            if !new_defer.is_empty() {
                let (escalated, still_defer) = focus_tracker.filter_escalations(
                    new_defer,
                    now_inst,
                    Duration::from_secs(60),
                );
                if !escalated.is_empty() {
                    log_watcher_event(&format!(
                        "escalated {} urgent non-VIP burst(s) during focus",
                        escalated.len()
                    ));
                    new_notify.extend(escalated);
                }
                if !still_defer.is_empty() {
                    log_watcher_event(&format!("deferred {} non-VIP chats during focus", still_defer.len()));
                    queue_deferred_wa_alerts(&still_defer, &deferred_path);
                }
            }

            for a in new_notify {
                burst_buf.push(a, now_inst);
            }

            let ready_alerts = burst_buf.flush_ready(now_inst, debounce_dur, max_wait_dur);

            if !ready_alerts.is_empty() {
                let names: Vec<&str> = ready_alerts.iter().map(|a| a.name.as_str()).collect();
                log_watcher_event(&format!(
                    "alert mode={} count={} contacts={}",
                    active_mode,
                    ready_alerts.len(),
                    names.join(", ")
                ));

                let mut waited = 0u64;
                while busy.load(Ordering::Relaxed)
                    && waited < 5000
                    && !stop.load(Ordering::Relaxed)
                {
                    thread::sleep(Duration::from_millis(250));
                    waited += 250;
                }
                if !stop.load(Ordering::Relaxed) {
                    if ready_alerts.len() == 1 {
                        let a = &ready_alerts[0];
                        let ph = if !a.phone.is_empty() {
                            a.phone.clone()
                        } else {
                            phone_from_jid(&a.jid)
                        };
                        save_last_wa_contact(
                            &WaLastContact {
                                name: a.name.clone(),
                                jid: a.jid.clone(),
                                phone: ph,
                                avatar_path: String::new(),
                                avatar_data: String::new(),
                            },
                            &last_contact_path,
                        );
                    }
                    let ask_to_read = fav_cfg.conversational_read && !fav_cfg.announce_preview;
                    if ask_to_read {
                        save_pending_wa_alert(&ready_alerts, &pending_path);
                    }
                    let spoken = format_wa_alert(
                        &ready_alerts,
                        fav_cfg.announce_preview,
                        ask_to_read,
                    );
                    speak_proactive(&spoken, "Ada · WhatsApp");
                    if ask_to_read {
                        save_pending_wa_alert(&ready_alerts, &pending_path);
                    }
                    if ask_to_read
                        && !stop.load(Ordering::Relaxed)
                        && !busy.load(Ordering::Relaxed)
                    {
                        thread::sleep(Duration::from_millis(200));
                        if !stop.load(Ordering::Relaxed) && !busy.load(Ordering::Relaxed) {
                            let _ = trigger_ada_voice_listen();
                        }
                    }
                }
            }
        }

        // Poll every 1s while a burst is debouncing, otherwise every 2s.
        let check_interval = if !burst_buf.is_empty() { 1 } else { 2 };
        sleep_interruptible(&stop, check_interval);
    }
}

#[allow(dead_code)]
fn _ignore_err_kind(_: ErrorKind) {}
