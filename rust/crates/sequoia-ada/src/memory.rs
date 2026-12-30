//! Structured persistent memory (SQLite FTS5 + bidirectional Obsidian `memoria.md` sync),
//! L0↔L1 working-memory ring buffer, learned L0 preferences, and Phase 2 async consolidation
//! with episodic summaries (`~/Notes/ada/episodios/YYYY-MM.md`).
//!
//! Zero external SQLite crates: links directly against macOS system `libsqlite3` (with FTS5).

use crate::classify::fold_text;
use crate::exec::{resolve_memory_path, run_cmd_timeout, AdaConfig};
use chrono::{Duration as ChronoDuration, Local, NaiveDate};
use regex::Regex;
use sequoia_core::config::{expand_path, home_dir};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::fs;
use std::os::raw::{c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::OnceLock;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

const MEMORY_HEADER: &str = "# Memoria de Ada\n\nPreferencias y datos que Ada debe recordar.\n";

// ── Shared libsqlite3 FFI (used by both memory.rs & whatsapp_watch.rs) ───────

pub(crate) mod sqlite_ffi {
    use std::os::raw::{c_char, c_double, c_int, c_void};

    pub const SQLITE_OK: c_int = 0;
    pub const SQLITE_ROW: c_int = 100;
    pub const SQLITE_DONE: c_int = 101;
    pub const SQLITE_NULL: c_int = 5;
    pub const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
    pub const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
    pub const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
    pub const SQLITE_OPEN_URI: c_int = 0x0000_0040;
    pub const SQLITE_TRANSIENT: isize = -1;

    pub enum Sqlite3 {}
    pub enum Sqlite3Stmt {}

    #[link(name = "sqlite3")]
    extern "C" {
        pub fn sqlite3_open_v2(
            filename: *const c_char,
            pp_db: *mut *mut Sqlite3,
            flags: c_int,
            z_vfs: *const c_char,
        ) -> c_int;
        pub fn sqlite3_close(db: *mut Sqlite3) -> c_int;
        pub fn sqlite3_busy_timeout(db: *mut Sqlite3, ms: c_int) -> c_int;
        pub fn sqlite3_exec(
            db: *mut Sqlite3,
            sql: *const c_char,
            cb: Option<extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int>,
            arg: *mut c_void,
            errmsg: *mut *mut c_char,
        ) -> c_int;
        pub fn sqlite3_free(ptr: *mut c_void);
        pub fn sqlite3_prepare_v2(
            db: *mut Sqlite3,
            z_sql: *const c_char,
            n_byte: c_int,
            pp_stmt: *mut *mut Sqlite3Stmt,
            pz_tail: *mut *const c_char,
        ) -> c_int;
        pub fn sqlite3_bind_int64(stmt: *mut Sqlite3Stmt, idx: c_int, val: i64) -> c_int;
        pub fn sqlite3_bind_double(stmt: *mut Sqlite3Stmt, idx: c_int, val: c_double) -> c_int;
        pub fn sqlite3_bind_text(
            stmt: *mut Sqlite3Stmt,
            idx: c_int,
            val: *const c_char,
            n_bytes: c_int,
            destructor: isize,
        ) -> c_int;
        pub fn sqlite3_bind_null(stmt: *mut Sqlite3Stmt, idx: c_int) -> c_int;
        pub fn sqlite3_step(stmt: *mut Sqlite3Stmt) -> c_int;
        pub fn sqlite3_column_type(stmt: *mut Sqlite3Stmt, i_col: c_int) -> c_int;
        pub fn sqlite3_column_text(stmt: *mut Sqlite3Stmt, i_col: c_int) -> *const u8;
        pub fn sqlite3_column_int64(stmt: *mut Sqlite3Stmt, i_col: c_int) -> i64;
        pub fn sqlite3_column_double(stmt: *mut Sqlite3Stmt, i_col: c_int) -> c_double;
        pub fn sqlite3_finalize(stmt: *mut Sqlite3Stmt) -> c_int;
        pub fn sqlite3_last_insert_rowid(db: *mut Sqlite3) -> i64;
        pub fn sqlite3_errmsg(db: *mut Sqlite3) -> *const c_char;
    }
}

use sqlite_ffi::*;

struct MemDb(*mut Sqlite3);

impl Drop for MemDb {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sqlite3_close(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

struct MemStmt(*mut Sqlite3Stmt);

impl Drop for MemStmt {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sqlite3_finalize(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

impl MemDb {
    fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let c_path = CString::new(path.to_string_lossy().as_ref())
            .map_err(|_| "invalid memory db path".to_string())?;
        let mut ptr_db: *mut Sqlite3 = ptr::null_mut();
        let rc = unsafe {
            sqlite3_open_v2(
                c_path.as_ptr(),
                &mut ptr_db,
                SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE,
                ptr::null(),
            )
        };
        let db = MemDb(ptr_db);
        if rc != SQLITE_OK || db.0.is_null() {
            return Err(db.errmsg());
        }
        unsafe { sqlite3_busy_timeout(db.0, 3000) };
        db.init_schema()?;
        Ok(db)
    }

    fn errmsg(&self) -> String {
        if self.0.is_null() {
            return "sqlite open error".to_string();
        }
        unsafe {
            let p = sqlite3_errmsg(self.0);
            if p.is_null() {
                "sqlite error".to_string()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    fn exec(&self, sql: &str) -> Result<(), String> {
        let c_sql = CString::new(sql).map_err(|_| "invalid sql".to_string())?;
        let mut err_ptr: *mut c_char = ptr::null_mut();
        let rc = unsafe {
            sqlite3_exec(self.0, c_sql.as_ptr(), None, ptr::null_mut(), &mut err_ptr)
        };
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

    fn prepare(&self, sql: &str) -> Result<MemStmt, String> {
        let c_sql = CString::new(sql).map_err(|_| "invalid sql".to_string())?;
        let mut stmt_ptr: *mut Sqlite3Stmt = ptr::null_mut();
        let rc = unsafe {
            sqlite3_prepare_v2(self.0, c_sql.as_ptr(), -1, &mut stmt_ptr, ptr::null_mut())
        };
        if rc != SQLITE_OK || stmt_ptr.is_null() {
            return Err(self.errmsg());
        }
        Ok(MemStmt(stmt_ptr))
    }

    fn last_insert_rowid(&self) -> i64 {
        unsafe { sqlite3_last_insert_rowid(self.0) }
    }

    fn init_schema(&self) -> Result<(), String> {
        self.exec(
            "
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;
            CREATE TABLE IF NOT EXISTS memories (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                category TEXT NOT NULL DEFAULT 'note',
                mkey TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL,
                folded TEXT NOT NULL DEFAULT '',
                tags TEXT NOT NULL DEFAULT '',
                importance REAL NOT NULL DEFAULT 0.6,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                last_accessed TEXT NOT NULL,
                access_count INTEGER NOT NULL DEFAULT 0,
                expires_at TEXT,
                active INTEGER NOT NULL DEFAULT 1,
                source TEXT NOT NULL DEFAULT 'user'
            );
            CREATE TABLE IF NOT EXISTS meta (
                k TEXT PRIMARY KEY,
                v TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_memories_active_cat ON memories(active, category);
            CREATE INDEX IF NOT EXISTS idx_memories_mkey ON memories(mkey);
            CREATE INDEX IF NOT EXISTS idx_memories_folded ON memories(folded);
            ",
        )?;

        // Try unicode61 with diacritics removal, falling back to plain unicode61.
        let fts_res = self.exec(
            "CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
                content, folded, category, tags, mkey,
                content='memories', content_rowid='id',
                tokenize='unicode61 remove_diacritics 2'
            );",
        );
        if fts_res.is_err() {
            let _ = self.exec(
                "CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
                    content, folded, category, tags, mkey,
                    content='memories', content_rowid='id',
                    tokenize='unicode61'
                );",
            );
        }

        let _ = self.exec(
            "
            CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN
                INSERT INTO memories_fts(rowid, content, folded, category, tags, mkey)
                VALUES (new.id, new.content, new.folded, new.category, new.tags, new.mkey);
            END;
            CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, content, folded, category, tags, mkey)
                VALUES ('delete', old.id, old.content, old.folded, old.category, old.tags, old.mkey);
            END;
            CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, content, folded, category, tags, mkey)
                VALUES ('delete', old.id, old.content, old.folded, old.category, old.tags, old.mkey);
                INSERT INTO memories_fts(rowid, content, folded, category, tags, mkey)
                VALUES (new.id, new.content, new.folded, new.category, new.tags, new.mkey);
            END;
            ",
        );
        Ok(())
    }

    fn get_meta(&self, key: &str) -> Option<String> {
        let stmt = self.prepare("SELECT v FROM meta WHERE k = ?1").ok()?;
        stmt.bind_text(1, key);
        if stmt.step() == SQLITE_ROW {
            stmt.col_text(0)
        } else {
            None
        }
    }

    fn set_meta(&self, key: &str, val: &str) {
        if let Ok(stmt) = self.prepare(
            "INSERT INTO meta(k, v) VALUES(?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
        ) {
            stmt.bind_text(1, key);
            stmt.bind_text(2, val);
            let _ = stmt.step();
        }
    }
}

impl MemStmt {
    fn bind_i64(&self, idx: c_int, val: i64) {
        unsafe { sqlite3_bind_int64(self.0, idx, val) };
    }
    fn bind_f64(&self, idx: c_int, val: f64) {
        unsafe { sqlite3_bind_double(self.0, idx, val) };
    }
    fn bind_text(&self, idx: c_int, val: &str) {
        let bytes = val.as_bytes();
        unsafe {
            sqlite3_bind_text(
                self.0,
                idx,
                bytes.as_ptr() as *const c_char,
                bytes.len() as c_int,
                SQLITE_TRANSIENT,
            );
        }
    }
    fn bind_opt_text(&self, idx: c_int, val: Option<&str>) {
        match val {
            Some(s) if !s.trim().is_empty() => self.bind_text(idx, s.trim()),
            _ => unsafe {
                sqlite3_bind_null(self.0, idx);
            },
        }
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

// ── Public Data Types & Paths ────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: i64,
    pub category: String,
    pub key: String,
    pub content: String,
    pub tags: String,
    pub importance: f64,
    pub created_at: String,
    pub updated_at: String,
    pub last_accessed: String,
    pub access_count: i64,
    pub expires_at: Option<String>,
    pub active: bool,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkingEvent {
    pub seq: u64,
    pub ts: f64,
    pub action: String,
    pub summary: String,
}

#[derive(Debug, Clone, Default)]
pub struct LearnedL0Prefs {
    pub study_music: Option<String>,
    pub study_eq: Option<String>,
    pub default_bt: Option<String>,
    pub contact_aliases: HashMap<String, Vec<String>>,
    pub contact_tones: HashMap<String, String>,
    pub contact_phones: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionTurn {
    pub ts: f64,
    pub role: String,
    pub text: String,
}

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn unique_tmp_path(path: &Path, suffix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    path.with_file_name(format!(".{}.{}.{}.{}", fname, pid, nanos, suffix))
}

fn today_str() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn resolve_memory_db_path(cfg: &AdaConfig) -> PathBuf {
    if let Some(ref p) = cfg.memory_db_path {
        if !p.trim().is_empty() {
            return expand_path(p);
        }
    }
    let md = resolve_memory_path(cfg);
    // Keep custom test paths isolated automatically when memory_path is outside ~/Notes/ada
    let default_md = home_dir().join("Notes/ada/memoria.md");
    if md != default_md {
        return md.with_extension("db");
    }
    home_dir().join(".cache/sequoia-ada/memory.db")
}

pub fn resolve_episodes_dir(cfg: &AdaConfig) -> PathBuf {
    let md = resolve_memory_path(cfg);
    md.parent()
        .map(|p| p.join("episodios"))
        .unwrap_or_else(|| home_dir().join("Notes/ada/episodios"))
}

pub fn resolve_working_memory_path(cfg: &AdaConfig) -> PathBuf {
    if let Some(ref p) = cfg.working_memory_path {
        if !p.trim().is_empty() {
            return expand_path(p);
        }
    }
    let md = resolve_memory_path(cfg);
    let default_md = home_dir().join("Notes/ada/memoria.md");
    if md != default_md {
        return md.with_extension("working.json");
    }
    home_dir().join(".cache/sequoia-ada/working_memory.json")
}

pub fn resolve_session_turns_path(cfg: &AdaConfig) -> PathBuf {
    let md = resolve_memory_path(cfg);
    let default_md = home_dir().join("Notes/ada/memoria.md");
    if md != default_md {
        return md.with_extension("turns.json");
    }
    home_dir().join(".cache/sequoia-ada/session_turns.json")
}

fn file_mtime_str(path: &Path) -> Option<String> {
    let mt = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    Some(format!("{:.6}", mt))
}

pub fn memory_md_mtime(cfg: &AdaConfig) -> f64 {
    let p = resolve_memory_path(cfg);
    fs::metadata(&p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn normalize_category(cat: &str) -> &'static str {
    match fold_text(cat).as_str() {
        "core" | "perfil" | "profile" | "fijo" => "core",
        "preference" | "preferencia" | "preferencias" | "pref" => "preference",
        "contact" | "contacto" | "contactos" | "alias" => "contact",
        "habit" | "habito" | "habitos" | "rutina" => "habit",
        "project" | "proyecto" | "proyectos" => "project",
        "fact" | "hecho" | "dato" => "fact",
        _ => "note",
    }
}

fn section_for_category(cat: &str) -> &'static str {
    match normalize_category(cat) {
        "core" => "Perfil",
        "preference" => "Preferencias",
        "contact" => "Contactos",
        "project" | "habit" => "Proyectos y Hábitos",
        _ => "Notas",
    }
}

fn category_from_section(heading: &str) -> &'static str {
    let h = fold_text(heading);
    if h.contains("perfil") || h.contains("core") {
        "core"
    } else if h.contains("preferencia") {
        "preference"
    } else if h.contains("contacto") || h.contains("alias") {
        "contact"
    } else if h.contains("proyecto") || h.contains("habito") {
        "project"
    } else {
        "note"
    }
}

// ── Auto-Classification, Superseding Keys & Expiration Parsing ───────────────

pub fn parse_expiration_date(text: &str, base_date: NaiveDate) -> Option<String> {
    static DAYS_RE: OnceLock<Regex> = OnceLock::new();
    static WEEKS_RE: OnceLock<Regex> = OnceLock::new();
    static DATE_ES_RE: OnceLock<Regex> = OnceLock::new();
    static ISO_RE: OnceLock<Regex> = OnceLock::new();

    let f = fold_text(text);
    if let Some(c) = ISO_RE
        .get_or_init(|| Regex::new(r"\bhasta\s+(?:el\s+)?(\d{4}-\d{2}-\d{2})\b").unwrap())
        .captures(&f)
    {
        if NaiveDate::parse_from_str(&c[1], "%Y-%m-%d").is_ok() {
            return Some(c[1].to_string());
        }
    }
    if let Some(c) = DAYS_RE
        .get_or_init(|| Regex::new(r"\b(?:por|durante)\s+(\d{1,3})\s+dias?\b").unwrap())
        .captures(&f)
    {
        if let Ok(d) = c[1].parse::<i64>() {
            if (1..=365).contains(&d) {
                return Some((base_date + ChronoDuration::days(d)).format("%Y-%m-%d").to_string());
            }
        }
    }
    if let Some(c) = WEEKS_RE
        .get_or_init(|| Regex::new(r"\b(?:por|durante)\s+(\d{1,2})\s+semanas?\b").unwrap())
        .captures(&f)
    {
        if let Ok(w) = c[1].parse::<i64>() {
            if (1..=52).contains(&w) {
                return Some((base_date + ChronoDuration::days(w * 7)).format("%Y-%m-%d").to_string());
            }
        }
    }
    if f.contains("esta semana") || f.contains("por una semana") {
        return Some((base_date + ChronoDuration::days(7)).format("%Y-%m-%d").to_string());
    }
    if f.contains("este mes") {
        return Some((base_date + ChronoDuration::days(30)).format("%Y-%m-%d").to_string());
    }
    if let Some(c) = DATE_ES_RE
        .get_or_init(|| {
            Regex::new(
                r"\bhasta\s+(?:el\s+)?(\d{1,2})\s+de\s+(enero|febrero|marzo|abril|mayo|junio|julio|agosto|septiembre|octubre|noviembre|diciembre)\b",
            )
            .unwrap()
        })
        .captures(&f)
    {
        let day: u32 = c[1].parse().unwrap_or(0);
        let month: u32 = match &c[2] {
            "enero" => 1,
            "febrero" => 2,
            "marzo" => 3,
            "abril" => 4,
            "mayo" => 5,
            "junio" => 6,
            "julio" => 7,
            "agosto" => 8,
            "septiembre" => 9,
            "octubre" => 10,
            "noviembre" => 11,
            "diciembre" => 12,
            _ => 0,
        };
        if month > 0 && day >= 1 && day <= 31 {
            let mut year = base_date.format("%Y").to_string().parse::<i32>().unwrap_or(2026);
            if let Some(cand) = NaiveDate::from_ymd_opt(year, month, day) {
                let target = if cand < base_date {
                    year += 1;
                    NaiveDate::from_ymd_opt(year, month, day).unwrap_or(cand)
                } else {
                    cand
                };
                return Some(target.format("%Y-%m-%d").to_string());
            }
        }
    }
    None
}

pub fn infer_category_and_key(text: &str) -> (&'static str, String, f64) {
    static ALIAS_RE: OnceLock<Regex> = OnceLock::new();
    static TONE_RE: OnceLock<Regex> = OnceLock::new();
    static PHONE_RE: OnceLock<Regex> = OnceLock::new();

    let f = fold_text(text);

    // Core identity
    if f.starts_with("me llamo ")
        || f.starts_with("soy ")
        || f.starts_with("estudio ")
        || f.contains("mi carrera")
        || f.contains("mi nombre es")
    {
        let key = if f.contains("me llamo") || f.contains("mi nombre") {
            "user_name".to_string()
        } else if f.contains("estudio") || f.contains("mi carrera") {
            "user_studies".to_string()
        } else {
            String::new()
        };
        return ("core", key, 0.95);
    }

    // Study music / EQ / Bluetooth preferences (directly wired to Level 0!)
    if (f.contains("musica")
        || f.contains("lofi")
        || f.contains("lo-fi")
        || f.contains("playlist")
        || f.contains("cancion")
        || f.contains("escuchar")
        || f.contains("jazz")
        || f.contains("piano")
        || f.contains("synthwave")
        || f.contains("instrumental")
        || f.contains("ambient"))
        && (f.contains("estudi") || f.contains("foco") || f.contains("concentr"))
    {
        return ("preference", "music_study".to_string(), 0.9);
    }
    if (f.contains("ecualizador") || f.contains(" eq ") || f.starts_with("eq ") || f.contains("preset"))
        && (f.contains("estudi") || f.contains("foco"))
    {
        return ("preference", "eq_study".to_string(), 0.9);
    }
    if f.contains("audifonos") || f.contains("earbuds") || f.contains("moto buds") || f.contains("airpods") {
        return ("preference", "default_bt".to_string(), 0.85);
    }

    // Contact tone / alias / phone
    if let Some(c) = TONE_RE
        .get_or_init(|| Regex::new(r"\b(?:con|para)\s+([a-z0-9 ]{2,25}?)\s+(?:usa\s+)?tono\s+").unwrap())
        .captures(&f)
    {
        let who = c[1].trim();
        return ("contact", format!("tone:{}", who), 0.85);
    }
    if let Some(c) = ALIAS_RE
        .get_or_init(|| {
            Regex::new(
                r"^(?:mi\s+)?(novia|novio|mama|papa|hermano|hermana|mejor\s+amigo|mejor\s+amiga|jefe|asesor|doctora|doctor|profe|profesor)\s+(?:es|se\s+llama)\s+(.+)$",
            )
            .unwrap()
        })
        .captures(&f)
    {
        return ("contact", format!("alias:{}", c[1].trim()), 0.9);
    }
    if f.contains(" en whatsapp es ") || f.contains(" su contacto es ") || f.contains(" alias ") {
        if let Some((lhs, _)) = f.split_once(" es ") {
            let clean_l = lhs
                .replace("en whatsapp", "")
                .replace("el alias de", "")
                .replace("alias de", "")
                .trim()
                .to_string();
            if !clean_l.is_empty() && clean_l.split_whitespace().count() <= 3 {
                return ("contact", format!("alias:{}", clean_l), 0.85);
            }
        }
    }
    if PHONE_RE
        .get_or_init(|| Regex::new(r"\b(?:telefono|numero|cel|celular)\s+de\s+").unwrap())
        .is_match(&f)
    {
        return ("contact", String::new(), 0.85);
    }

    if f.contains("prefiero") || f.contains("me gusta") || f.contains("no me gusta") || f.contains("siempre pon") {
        return ("preference", String::new(), 0.8);
    }
    if f.contains("proyecto") || f.contains("tesis") || f.contains("materia") || f.contains("examen") {
        return ("project", String::new(), 0.75);
    }
    if f.contains("todos los dias") || f.contains("suelo ") || f.contains("rutina") {
        return ("habit", String::new(), 0.7);
    }

    ("note", String::new(), 0.65)
}

// ── Bidirectional Obsidian Markdown Sync ─────────────────────────────────────

struct ParsedMdBullet {
    category: String,
    key: String,
    content: String,
    created_at: String,
    expires_at: Option<String>,
    tags: String,
}

fn parse_md_line(raw_line: &str, section_cat: &str) -> Option<ParsedMdBullet> {
    static DATE_TRAIL_RE: OnceLock<Regex> = OnceLock::new();
    static META_TAG_RE: OnceLock<Regex> = OnceLock::new();

    let trimmed = raw_line.trim();
    let body = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))?
        .trim();
    if body.is_empty() {
        return None;
    }

    let mut cat = section_cat.to_string();
    let mut key = String::new();
    let mut expires_at: Option<String> = None;
    let mut tags: Vec<String> = Vec::new();
    let mut text = body.to_string();

    let tag_re = META_TAG_RE.get_or_init(|| Regex::new(r"\[(cat|key|exp|tags):([^\]]+)\]").unwrap());
    for caps in tag_re.captures_iter(body) {
        let k = caps[1].trim();
        let v = caps[2].trim();
        match k {
            "cat" => cat = normalize_category(v).to_string(),
            "key" => key = v.to_string(),
            "exp" => expires_at = Some(v.to_string()),
            "tags" => tags.push(v.to_string()),
            _ => {}
        }
    }
    text = tag_re.replace_all(&text, "").trim().to_string();

    let date_re = DATE_TRAIL_RE.get_or_init(|| Regex::new(r"\((\d{4}-\d{2}-\d{2})\)\s*$").unwrap());
    let created_at = if let Some(c) = date_re.captures(&text) {
        let d = c[1].to_string();
        text = date_re.replace(&text, "").trim().to_string();
        d
    } else {
        today_str()
    };

    if text.is_empty() {
        return None;
    }

    // If under generic ## Notas and no explicit key/cat, infer helpful key/cat on import
    if cat == "note" && key.is_empty() {
        let (inf_cat, inf_key, _) = infer_category_and_key(&text);
        if inf_cat != "note" {
            cat = inf_cat.to_string();
        }
        if !inf_key.is_empty() {
            key = inf_key;
        }
    }

    Some(ParsedMdBullet {
        category: cat,
        key,
        content: text,
        created_at,
        expires_at,
        tags: tags.join(","),
    })
}

fn sync_from_markdown_locked(db: &MemDb, md_path: &Path, force: bool) {
    if !md_path.is_file() {
        return;
    }
    let cur_mt = file_mtime_str(md_path).unwrap_or_default();
    let prev_mt = db.get_meta("md_mtime").unwrap_or_default();
    if !force && !cur_mt.is_empty() && cur_mt == prev_mt {
        return;
    }
    let raw = match fs::read_to_string(md_path) {
        Ok(r) => r,
        Err(_) => return,
    };

    let mut cur_section_cat = "note";
    let mut parsed: Vec<ParsedMdBullet> = Vec::new();
    for ln in raw.lines() {
        let t = ln.trim();
        if let Some(h) = t.strip_prefix("## ") {
            cur_section_cat = category_from_section(h);
            continue;
        }
        if t.starts_with("- ") || t.starts_with("* ") {
            if let Some(b) = parse_md_line(t, cur_section_cat) {
                parsed.push(b);
            }
        }
    }

    let today = today_str();
    let mut seen_folded: HashSet<String> = HashSet::new();

    for b in &parsed {
        let folded = fold_text(&b.content);
        if folded.is_empty() {
            continue;
        }
        seen_folded.insert(folded.clone());

        // Check if exact folded content already exists
        let existing_id: Option<i64> = db
            .prepare("SELECT id FROM memories WHERE folded = ?1 LIMIT 1")
            .ok()
            .and_then(|st| {
                st.bind_text(1, &folded);
                if st.step() == SQLITE_ROW {
                    Some(st.col_i64(0))
                } else {
                    None
                }
            });

        if let Some(eid) = existing_id {
            // If this bullet has a non-empty superseding key, deactivate any OTHER active row sharing it
            if !b.key.is_empty() {
                if let Ok(sup) = db.prepare(
                    "UPDATE memories SET active = 0, updated_at = ?1 WHERE active = 1 AND mkey = ?2 AND id != ?3",
                ) {
                    sup.bind_text(1, &today);
                    sup.bind_text(2, &b.key);
                    sup.bind_i64(3, eid);
                    let _ = sup.step();
                }
            }
            if let Ok(up) = db.prepare(
                "UPDATE memories SET active = 1, content = ?1, category = ?2, \
                 mkey = ?3, tags = ?4, expires_at = ?5, updated_at = ?6 WHERE id = ?7",
            ) {
                up.bind_text(1, &b.content);
                up.bind_text(2, &b.category);
                up.bind_text(3, &b.key);
                up.bind_text(4, &b.tags);
                up.bind_opt_text(5, b.expires_at.as_deref());
                up.bind_text(6, &today);
                up.bind_i64(7, eid);
                let _ = up.step();
            }
        } else {
            if !b.key.is_empty() {
                if let Ok(sup) = db.prepare(
                    "UPDATE memories SET active = 0, updated_at = ?1 WHERE active = 1 AND mkey = ?2",
                ) {
                    sup.bind_text(1, &today);
                    sup.bind_text(2, &b.key);
                    let _ = sup.step();
                }
            }
            let imp = if b.category == "core" { 0.95 } else { 0.7 };
            if let Ok(ins) = db.prepare(
                "INSERT INTO memories(category, mkey, content, folded, tags, importance, created_at, updated_at, last_accessed, access_count, expires_at, active, source) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, 0, ?9, 1, 'md_sync')",
            ) {
                ins.bind_text(1, &b.category);
                ins.bind_text(2, &b.key);
                ins.bind_text(3, &b.content);
                ins.bind_text(4, &folded);
                ins.bind_text(5, &b.tags);
                ins.bind_f64(6, imp);
                ins.bind_text(7, &b.created_at);
                ins.bind_text(8, &today);
                ins.bind_opt_text(9, b.expires_at.as_deref());
                let _ = ins.step();
            }
        }
    }

    // If user manually deleted bullets in Obsidian after a previous sync, reflect removal in DB.
    if !prev_mt.is_empty() {
        let mut to_deactivate: Vec<i64> = Vec::new();
        if let Ok(st) = db.prepare("SELECT id, folded FROM memories WHERE active = 1") {
            while st.step() == SQLITE_ROW {
                let id = st.col_i64(0);
                let f = st.col_text(1).unwrap_or_default();
                if !seen_folded.contains(&f) {
                    to_deactivate.push(id);
                }
            }
        }
        for id in to_deactivate {
            if let Ok(up) = db.prepare("UPDATE memories SET active = 0, updated_at = ?1 WHERE id = ?2") {
                up.bind_text(1, &today);
                up.bind_i64(2, id);
                let _ = up.step();
            }
        }
    }

    if !cur_mt.is_empty() {
        db.set_meta("md_mtime", &cur_mt);
    }
}

fn sync_to_markdown_locked(db: &MemDb, md_path: &Path) -> Result<(), String> {
    let today = today_str();
    let items = query_all_active(db, &today);
    if let Some(parent) = md_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let sections = ["Perfil", "Preferencias", "Contactos", "Proyectos y Hábitos", "Notas"];
    let mut grouped: HashMap<&str, Vec<&MemoryItem>> = HashMap::new();
    for item in &items {
        let sec = section_for_category(&item.category);
        grouped.entry(sec).or_default().push(item);
    }

    let mut out = String::from(MEMORY_HEADER);
    for sec in sections {
        let list = grouped.get(sec).map(|v| v.as_slice()).unwrap_or(&[]);
        if list.is_empty() && sec != "Notas" {
            continue;
        }
        out.push_str(&format!("\n## {}\n", sec));
        for item in list {
            let mut line = format!("- {}", item.content.trim());
            if item.category == "habit" {
                line.push_str(" [cat:habit]");
            } else if item.category == "fact" {
                line.push_str(" [cat:fact]");
            }
            if !item.key.is_empty() {
                line.push_str(&format!(" [key:{}]", item.key));
            }
            if let Some(ref exp) = item.expires_at {
                if !exp.is_empty() {
                    line.push_str(&format!(" [exp:{}]", exp));
                }
            }
            if !item.tags.is_empty() {
                line.push_str(&format!(" [tags:{}]", item.tags));
            }
            line.push_str(&format!(" ({})\n", item.created_at));
            out.push_str(&line);
        }
    }

    let tmp = unique_tmp_path(md_path, "md.tmp");
    fs::write(&tmp, out).map_err(|e| e.to_string())?;
    fs::rename(&tmp, md_path).map_err(|e| e.to_string())?;
    if let Some(mt) = file_mtime_str(md_path) {
        db.set_meta("md_mtime", &mt);
    }
    Ok(())
}

fn row_to_item(st: &MemStmt) -> MemoryItem {
    MemoryItem {
        id: st.col_i64(0),
        category: st.col_text(1).unwrap_or_else(|| "note".to_string()),
        key: st.col_text(2).unwrap_or_default(),
        content: st.col_text(3).unwrap_or_default(),
        tags: st.col_text(4).unwrap_or_default(),
        importance: st.col_f64(5),
        created_at: st.col_text(6).unwrap_or_default(),
        updated_at: st.col_text(7).unwrap_or_default(),
        last_accessed: st.col_text(8).unwrap_or_default(),
        access_count: st.col_i64(9),
        expires_at: st.col_text(10).filter(|s| !s.trim().is_empty()),
        active: st.col_i64(11) != 0,
        source: st.col_text(12).unwrap_or_else(|| "user".to_string()),
    }
}

fn query_all_active(db: &MemDb, today: &str) -> Vec<MemoryItem> {
    let mut out = Vec::new();
    let sql = "SELECT id, category, mkey, content, tags, importance, created_at, updated_at, \
               last_accessed, access_count, expires_at, active, source \
               FROM memories \
               WHERE active = 1 AND (expires_at IS NULL OR expires_at = '' OR expires_at >= ?1) \
               ORDER BY importance DESC, updated_at DESC, id DESC";
    if let Ok(st) = db.prepare(sql) {
        st.bind_text(1, today);
        while st.step() == SQLITE_ROW {
            out.push(row_to_item(&st));
        }
    }
    out
}

// ── Public CRUD, Search, Retrieval & Cleanup ─────────────────────────────────

pub struct AddMemoryOpts<'a> {
    pub content: &'a str,
    pub category: Option<&'a str>,
    pub key: Option<&'a str>,
    pub tags: Option<&'a str>,
    pub importance: Option<f64>,
    pub expires_at: Option<&'a str>,
    pub source: &'a str,
}

pub fn add_memory(cfg: &AdaConfig, opts: AddMemoryOpts<'_>) -> Result<(i64, bool), String> {
    let content = opts.content.trim().trim_end_matches('.').trim();
    if content.is_empty() {
        return Err("empty_memory".to_string());
    }
    let db_path = resolve_memory_db_path(cfg);
    let md_path = resolve_memory_path(cfg);
    let db = MemDb::open(&db_path)?;
    sync_from_markdown_locked(&db, &md_path, false);

    let (inf_cat, inf_key, inf_imp) = infer_category_and_key(content);
    let category = opts
        .category
        .filter(|s| !s.trim().is_empty())
        .map(normalize_category)
        .unwrap_or(inf_cat);
    let key = opts
        .key
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(inf_key);
    let importance = opts.importance.unwrap_or(inf_imp).clamp(0.1, 1.0);
    let today_naive = Local::now().date_naive();
    let today = today_naive.format("%Y-%m-%d").to_string();
    let expires_at = opts
        .expires_at
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| parse_expiration_date(content, today_naive));
    let folded = fold_text(content);
    let tags = opts.tags.unwrap_or("").trim();

    let mut superseded = false;

    // 1. If exact folded content already exists, reactivate & update (and supersede competing mkey!)
    if let Ok(st) = db.prepare("SELECT id, mkey FROM memories WHERE folded = ?1 LIMIT 1") {
        st.bind_text(1, &folded);
        if st.step() == SQLITE_ROW {
            let eid = st.col_i64(0);
            let existing_key = st.col_text(1).unwrap_or_default();
            let eff_key = if !key.is_empty() { key.as_str() } else { existing_key.as_str() };
            if !eff_key.is_empty() {
                if let Ok(chk) = db.prepare(
                    "SELECT COUNT(*) FROM memories WHERE active = 1 AND mkey = ?1 AND id != ?2",
                ) {
                    chk.bind_text(1, eff_key);
                    chk.bind_i64(2, eid);
                    if chk.step() == SQLITE_ROW && chk.col_i64(0) > 0 {
                        superseded = true;
                    }
                }
                if superseded {
                    if let Ok(sup) = db.prepare(
                        "UPDATE memories SET active = 0, updated_at = ?1 WHERE active = 1 AND mkey = ?2 AND id != ?3",
                    ) {
                        sup.bind_text(1, &today);
                        sup.bind_text(2, eff_key);
                        sup.bind_i64(3, eid);
                        let _ = sup.step();
                    }
                }
            }
            if let Ok(up) = db.prepare(
                "UPDATE memories SET active = 1, content = ?1, category = ?2, \
                 mkey = CASE WHEN ?3 != '' THEN ?3 ELSE mkey END, \
                 tags = CASE WHEN ?4 != '' THEN ?4 ELSE tags END, importance = MAX(importance, ?5), \
                 updated_at = ?6, last_accessed = ?6, expires_at = COALESCE(?7, expires_at) WHERE id = ?8",
            ) {
                up.bind_text(1, content);
                up.bind_text(2, category);
                up.bind_text(3, &key);
                up.bind_text(4, tags);
                up.bind_f64(5, importance);
                up.bind_text(6, &today);
                up.bind_opt_text(7, expires_at.as_deref());
                up.bind_i64(8, eid);
                let _ = up.step();
            }
            let _ = sync_to_markdown_locked(&db, &md_path);
            return Ok((eid, superseded));
        }
    }

    // 2. Supersede any active memory sharing the same non-empty key
    if !key.is_empty() {
        if let Ok(chk) = db.prepare("SELECT COUNT(*) FROM memories WHERE active = 1 AND mkey = ?1") {
            chk.bind_text(1, &key);
            if chk.step() == SQLITE_ROW && chk.col_i64(0) > 0 {
                superseded = true;
            }
        }
        if superseded {
            if let Ok(up) = db.prepare("UPDATE memories SET active = 0, updated_at = ?1 WHERE active = 1 AND mkey = ?2") {
                up.bind_text(1, &today);
                up.bind_text(2, &key);
                let _ = up.step();
            }
        }
    }

    let ins = db.prepare(
        "INSERT INTO memories(category, mkey, content, folded, tags, importance, created_at, updated_at, last_accessed, access_count, expires_at, active, source) \
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7, 0, ?8, 1, ?9)",
    )?;
    ins.bind_text(1, category);
    ins.bind_text(2, &key);
    ins.bind_text(3, content);
    ins.bind_text(4, &folded);
    ins.bind_text(5, tags);
    ins.bind_f64(6, importance);
    ins.bind_text(7, &today);
    ins.bind_opt_text(8, expires_at.as_deref());
    ins.bind_text(9, opts.source);
    let _ = ins.step();
    let new_id = db.last_insert_rowid();

    let _ = sync_to_markdown_locked(&db, &md_path);
    Ok((new_id, superseded))
}

fn is_spanish_stopword(w: &str) -> bool {
    matches!(
        w,
        "de" | "la" | "el" | "en" | "y" | "a" | "los" | "las" | "un" | "una" | "que" | "es"
            | "por" | "con" | "para" | "del" | "al" | "lo" | "se" | "su" | "mi" | "me" | "te"
            | "tu" | "mis" | "tus" | "sus" | "como" | "pero" | "mas" | "muy" | "sobre"
            | "cual" | "cuales" | "quien" | "donde" | "cuando" | "tienes" | "recuerdas" | "sabes"
            | "dime" | "ada" | "hola" | "oye" | "hay" | "esto" | "eso" | "esta" | "este"
    )
}

fn extract_query_tokens(text: &str) -> Vec<String> {
    let f = fold_text(text);
    let mut seen = HashSet::new();
    let mut toks = Vec::new();
    for raw in f.split(|c: char| !c.is_alphanumeric()) {
        if raw.chars().count() < 2 || is_spanish_stopword(raw) {
            continue;
        }
        if seen.insert(raw.to_string()) {
            toks.push(raw.to_string());
        }
        if toks.len() >= 12 {
            break;
        }
    }
    toks
}

fn build_fts_query(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|t| format!("\"{}\"*", t.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn search_in_db(db: &MemDb, query: &str, limit: usize, today: &str) -> Vec<MemoryItem> {
    let tokens = extract_query_tokens(query);
    let mut results: Vec<MemoryItem> = Vec::new();
    let mut seen_ids: HashSet<i64> = HashSet::new();

    if !tokens.is_empty() {
        let fts_q = build_fts_query(&tokens);
        let sql = "SELECT m.id, m.category, m.mkey, m.content, m.tags, m.importance, m.created_at, \
                   m.updated_at, m.last_accessed, m.access_count, m.expires_at, m.active, m.source \
                   FROM memories_fts f JOIN memories m ON m.id = f.rowid \
                   WHERE memories_fts MATCH ?1 AND m.active = 1 \
                   AND (m.expires_at IS NULL OR m.expires_at = '' OR m.expires_at >= ?2) \
                   ORDER BY bm25(memories_fts) - (m.importance * 1.5) ASC, m.updated_at DESC \
                   LIMIT ?3";
        if let Ok(st) = db.prepare(sql) {
            st.bind_text(1, &fts_q);
            st.bind_text(2, today);
            st.bind_i64(3, limit as i64);
            while st.step() == SQLITE_ROW {
                let item = row_to_item(&st);
                if seen_ids.insert(item.id) {
                    results.push(item);
                }
            }
        }
    }

    // Fallback folded substring search if FTS returned fewer than limit
    if results.len() < limit {
        let qf = fold_text(query);
        let all = query_all_active(db, today);
        for item in all {
            if seen_ids.contains(&item.id) {
                continue;
            }
            let hay = fold_text(&format!("{} {} {} {}", item.content, item.category, item.tags, item.key));
            let matched = (!qf.is_empty() && hay.contains(&qf))
                || (!tokens.is_empty() && tokens.iter().any(|t| hay.contains(t.as_str())));
            if matched {
                seen_ids.insert(item.id);
                results.push(item);
                if results.len() >= limit {
                    break;
                }
            }
        }
    }

    results
}

pub fn search_memories(cfg: &AdaConfig, query: &str, limit: usize) -> Vec<MemoryItem> {
    let db_path = resolve_memory_db_path(cfg);
    let md_path = resolve_memory_path(cfg);
    let Ok(db) = MemDb::open(&db_path) else {
        return Vec::new();
    };
    sync_from_markdown_locked(&db, &md_path, false);
    let today = today_str();
    let items = search_in_db(&db, query, limit.clamp(1, 50), &today);
    bump_access(&db, &items, &today);
    items
}

pub fn list_memories(cfg: &AdaConfig, category: Option<&str>, limit: usize) -> Vec<MemoryItem> {
    let db_path = resolve_memory_db_path(cfg);
    let md_path = resolve_memory_path(cfg);
    let Ok(db) = MemDb::open(&db_path) else {
        return Vec::new();
    };
    sync_from_markdown_locked(&db, &md_path, false);
    let today = today_str();
    let all = query_all_active(&db, &today);
    let cat_filter = category.filter(|s| !s.trim().is_empty()).map(normalize_category);
    all.into_iter()
        .filter(|m| cat_filter.map(|c| m.category == c).unwrap_or(true))
        .take(limit.clamp(1, 200))
        .collect()
}

pub fn forget_memory(cfg: &AdaConfig, query_or_id: &str) -> Result<Vec<MemoryItem>, String> {
    let q = query_or_id.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let db_path = resolve_memory_db_path(cfg);
    let md_path = resolve_memory_path(cfg);
    let db = MemDb::open(&db_path)?;
    sync_from_markdown_locked(&db, &md_path, false);
    let today = today_str();

    let mut targets: Vec<MemoryItem> = Vec::new();
    if let Ok(id_num) = q.parse::<i64>() {
        if let Ok(st) = db.prepare(
            "SELECT id, category, mkey, content, tags, importance, created_at, updated_at, \
             last_accessed, access_count, expires_at, active, source \
             FROM memories WHERE id = ?1 AND active = 1",
        ) {
            st.bind_i64(1, id_num);
            if st.step() == SQLITE_ROW {
                targets.push(row_to_item(&st));
            }
        }
    } else {
        let hits = search_in_db(&db, q, 3, &today);
        if let Some(first) = hits.into_iter().next() {
            targets.push(first);
        }
    }

    for t in &targets {
        if let Ok(up) = db.prepare("UPDATE memories SET active = 0, updated_at = ?1 WHERE id = ?2") {
            up.bind_text(1, &today);
            up.bind_i64(2, t.id);
            let _ = up.step();
        }
    }
    if !targets.is_empty() {
        let _ = sync_to_markdown_locked(&db, &md_path);
    }
    Ok(targets)
}

pub fn sync_memory_now(cfg: &AdaConfig) -> Result<usize, String> {
    let db_path = resolve_memory_db_path(cfg);
    let md_path = resolve_memory_path(cfg);
    let db = MemDb::open(&db_path)?;
    sync_from_markdown_locked(&db, &md_path, true);
    sync_to_markdown_locked(&db, &md_path)?;
    let count = query_all_active(&db, &today_str()).len();
    Ok(count)
}

fn cleanup_memories_locked(db: &MemDb, md_path: &Path, force: bool) -> Result<usize, String> {
    let today_naive = Local::now().date_naive();
    let today = today_naive.format("%Y-%m-%d").to_string();
    if !force && db.get_meta("last_cleanup_date").as_deref() == Some(today.as_str()) {
        return Ok(0);
    }

    let stale_cutoff = (today_naive - ChronoDuration::days(90))
        .format("%Y-%m-%d")
        .to_string();
    let mut removed = 0usize;

    // 1. Deactivate expired items
    if let Ok(st) = db.prepare(
        "SELECT id FROM memories WHERE active = 1 AND expires_at IS NOT NULL AND expires_at != '' AND expires_at < ?1",
    ) {
        st.bind_text(1, &today);
        let mut ids = Vec::new();
        while st.step() == SQLITE_ROW {
            ids.push(st.col_i64(0));
        }
        for id in ids {
            if let Ok(up) = db.prepare("UPDATE memories SET active = 0, updated_at = ?1 WHERE id = ?2") {
                up.bind_text(1, &today);
                up.bind_i64(2, id);
                let _ = up.step();
                removed += 1;
            }
        }
    }

    // 2. Deactivate stale, never-accessed, low-importance non-core items
    if let Ok(st) = db.prepare(
        "SELECT id FROM memories WHERE active = 1 AND category != 'core' AND importance < 0.35 \
         AND access_count = 0 AND updated_at < ?1",
    ) {
        st.bind_text(1, &stale_cutoff);
        let mut ids = Vec::new();
        while st.step() == SQLITE_ROW {
            ids.push(st.col_i64(0));
        }
        for id in ids {
            if let Ok(up) = db.prepare("UPDATE memories SET active = 0, updated_at = ?1 WHERE id = ?2") {
                up.bind_text(1, &today);
                up.bind_i64(2, id);
                let _ = up.step();
                removed += 1;
            }
        }
    }

    db.set_meta("last_cleanup_date", &today);
    if removed > 0 {
        let _ = sync_to_markdown_locked(db, md_path);
    }
    Ok(removed)
}

pub fn cleanup_memories(cfg: &AdaConfig, force: bool) -> Result<usize, String> {
    let db_path = resolve_memory_db_path(cfg);
    let md_path = resolve_memory_path(cfg);
    let db = MemDb::open(&db_path)?;
    sync_from_markdown_locked(&db, &md_path, false);
    cleanup_memories_locked(&db, &md_path, force)
}

fn bump_access(db: &MemDb, items: &[MemoryItem], today: &str) {
    for it in items {
        if let Ok(up) = db.prepare(
            "UPDATE memories SET access_count = access_count + 1, last_accessed = ?1 WHERE id = ?2",
        ) {
            up.bind_text(1, today);
            up.bind_i64(2, it.id);
            let _ = up.step();
        }
    }
}

/// Context-aware memory retrieval combining fixed Core profile + FTS5 semantic retrieval
/// driven by both the user's current query and the focused AeroSpace window.
///
/// When `include_core` is false (Turn 2+ of a persistent warm session), only newly relevant
/// FTS5 hits not yet present in `injected_ids` are returned.
pub fn retrieve_context_for_turn(
    cfg: &AdaConfig,
    query: &str,
    focused_window: &str,
    max_chars: usize,
    include_core: bool,
    injected_ids: &mut HashSet<i64>,
) -> String {
    let db_path = resolve_memory_db_path(cfg);
    let md_path = resolve_memory_path(cfg);
    let Ok(db) = MemDb::open(&db_path) else {
        return String::new();
    };
    sync_from_markdown_locked(&db, &md_path, false);

    let today = today_str();
    // Run automatic daily cleanup opportunistically on the same DB connection
    if db.get_meta("last_cleanup_date").as_deref() != Some(today.as_str()) {
        let _ = cleanup_memories_locked(&db, &md_path, false);
    }

    let all_active = query_all_active(&db, &today);
    if all_active.is_empty() {
        return String::new();
    }

    let mut core_lines: Vec<String> = Vec::new();
    let mut fts_items: Vec<MemoryItem> = Vec::new();
    let mut pad_items: Vec<MemoryItem> = Vec::new();

    // 1. Always inject Core profile memories on Turn 1 / mtime refresh (capped at ~400 chars)
    if include_core {
        let mut core_chars = 0usize;
        for item in &all_active {
            if item.category == "core" {
                let line = format!("- {}", item.content);
                if core_chars + line.chars().count() > 400 && !core_lines.is_empty() {
                    break;
                }
                core_chars += line.chars().count() + 1;
                injected_ids.insert(item.id);
                core_lines.push(line);
            }
        }
    }

    // 2. Context-aware FTS5 retrieval using query + focused window (runs on EVERY turn!)
    let combined_q = format!("{} {}", query, focused_window);
    if !combined_q.trim().is_empty() {
        for hit in search_in_db(&db, &combined_q, 8, &today) {
            if injected_ids.insert(hit.id) {
                fts_items.push(hit);
            }
        }
    }

    // 3. On Turn 1 / refresh, pad with highest-importance non-core memories if budget allows
    if include_core {
        for item in &all_active {
            if fts_items.len() + pad_items.len() >= 10 {
                break;
            }
            if injected_ids.insert(item.id) {
                pad_items.push(item.clone());
            }
        }
    }

    // Only bump access_count on actual FTS5 semantic matches so stale low-importance cleanup works!
    if !fts_items.is_empty() {
        bump_access(&db, &fts_items, &today);
    }

    let mut out = String::new();
    if !core_lines.is_empty() {
        out.push_str("Perfil: ");
        out.push_str(&core_lines.join(" "));
    }

    let mut rel_lines: Vec<String> = Vec::new();
    let mut budget = max_chars.saturating_sub(out.chars().count() + 20);
    for item in fts_items.iter().chain(pad_items.iter()) {
        let line = format!("- {}", item.content);
        let len = line.chars().count() + 1;
        if len > budget && !rel_lines.is_empty() {
            break;
        }
        budget = budget.saturating_sub(len);
        rel_lines.push(line);
    }

    if !rel_lines.is_empty() {
        if !out.is_empty() {
            out.push_str(" | ");
        }
        out.push_str(&rel_lines.join(" "));
    }

    if out.chars().count() > max_chars {
        out.chars().take(max_chars).collect()
    } else {
        out
    }
}

#[allow(dead_code)]
pub fn retrieve_context_snippet(
    cfg: &AdaConfig,
    query: &str,
    focused_window: &str,
    max_chars: usize,
) -> String {
    let mut ids = HashSet::new();
    retrieve_context_for_turn(cfg, query, focused_window, max_chars, true, &mut ids)
}

// ── Learned Preferences Bridge for Level 0 ───────────────────────────────────

pub fn resolve_l0_preferences(cfg: &AdaConfig) -> LearnedL0Prefs {
    let mut prefs = LearnedL0Prefs::default();
    let db_path = resolve_memory_db_path(cfg);
    let md_path = resolve_memory_path(cfg);
    let Ok(db) = MemDb::open(&db_path) else {
        return prefs;
    };
    sync_from_markdown_locked(&db, &md_path, false);
    let items = query_all_active(&db, &today_str());

    static MUSIC_EXTRACT: OnceLock<Regex> = OnceLock::new();
    static EQ_EXTRACT: OnceLock<Regex> = OnceLock::new();
    static BT_EXTRACT: OnceLock<Regex> = OnceLock::new();
    static ALIAS_REL_RE: OnceLock<Regex> = OnceLock::new();
    static ALIAS_EQ_RE: OnceLock<Regex> = OnceLock::new();
    static TONE_EXTRACT: OnceLock<Regex> = OnceLock::new();
    static PHONE_EXTRACT: OnceLock<Regex> = OnceLock::new();

    for item in items {
        let f = fold_text(&item.content);
        // Study music
        if prefs.study_music.is_none()
            && (item.key == "music_study"
                || ((f.contains("lofi") || f.contains("lo-fi") || f.contains("musica") || f.contains("playlist"))
                    && (f.contains("estudi") || f.contains("foco") || f.contains("prefiero"))))
        {
            let rx = MUSIC_EXTRACT.get_or_init(|| {
                Regex::new(
                    r"(?i)(?:(?:prefiero|me\s+gusta|usa|pon)\s+(?:escuchar\s+)?(?:m[uú]sica\s+)?|m[uú]sica\s+(?:de|para)\s+(?:estudiar|estudio|foco)\s*(?:es|:)\s*)(.+?)(?:\s+para\s+(?:estudiar|foco|concentrarme)|$)",
                )
                .unwrap()
            });
            if let Some(c) = rx.captures(&item.content) {
                let q = c[1].trim().trim_end_matches('.').trim();
                if !q.is_empty() && q.chars().count() <= 80 {
                    prefs.study_music = Some(q.to_string());
                }
            }
        }

        // Study EQ preset
        if prefs.study_eq.is_none()
            && (item.key == "eq_study"
                || ((f.contains("ecualizador") || f.contains("preset") || f.contains("eq"))
                    && (f.contains("estudi") || f.contains("foco") || f.contains("prefiero"))))
        {
            let rx = EQ_EXTRACT.get_or_init(|| {
                Regex::new(r"\b(standard|estandar|bass boost|bajos|vocal|voz|acoustic|acustico|studio|estudio|night|noche)\b").unwrap()
            });
            if let Some(c) = rx.captures(&f) {
                let canon = match &c[1] {
                    "standard" | "estandar" => "Standard",
                    "bass boost" | "bajos" => "Bass Boost",
                    "vocal" | "voz" => "Vocal",
                    "acoustic" | "acustico" => "Acoustic",
                    "studio" | "estudio" => "Studio",
                    "night" | "noche" => "Night",
                    _ => "",
                };
                if !canon.is_empty() {
                    prefs.study_eq = Some(canon.to_string());
                }
            }
        }

        // Default Bluetooth device
        if prefs.default_bt.is_none()
            && (item.key == "default_bt" || f.contains("audifonos") || f.contains("moto buds") || f.contains("airpods"))
        {
            let rx = BT_EXTRACT.get_or_init(|| {
                Regex::new(r"(?i)(?:mis\s+aud[ií]fonos(?:\s+favoritos|\s+principales)?\s+(?:son|se\s+llaman)|aud[ií]fonos\s+por\s+defecto\s*:?)\s*(.+)$").unwrap()
            });
            if let Some(c) = rx.captures(&item.content) {
                let d = c[1].trim().trim_end_matches('.').trim();
                if !d.is_empty() && d.chars().count() <= 40 {
                    prefs.default_bt = Some(d.to_string());
                }
            }
        }

        // Contact aliases ("mi novia es Rosh", "Papá en WhatsApp es Citelum y AIMT", "Mamá en WhatsApp está guardada como 'Mamá <3'")
        static ALIAS_SPLIT_RE: OnceLock<Regex> = OnceLock::new();
        let split_re = ALIAS_SPLIT_RE.get_or_init(|| {
            Regex::new(r"(?i)\s+(?:y|o)\s+|[,;/]+").unwrap()
        });
        let strip_outer_quotes = |s: &str| -> String {
            s.trim()
                .trim_end_matches('.')
                .trim()
                .trim_matches(|c| matches!(c, '\'' | '"' | '«' | '»' | '“' | '”'))
                .trim()
                .to_string()
        };
        let parse_alias_targets = |raw: &str| -> Vec<String> {
            let cleaned = strip_outer_quotes(raw);
            let mut targets = Vec::new();
            for part in split_re.split(&cleaned) {
                let t = strip_outer_quotes(part);
                if !t.is_empty() && t.split_whitespace().count() <= 5 {
                    let tf = fold_text(&t);
                    if !targets.iter().any(|x: &String| fold_text(x) == tf) {
                        targets.push(t);
                    }
                }
            }
            targets
        };
        let push_alias_targets = |map: &mut HashMap<String, Vec<String>>, alias: &str, targets: &[String]| {
            if alias.is_empty() || targets.is_empty() {
                return;
            }
            let entry = map.entry(alias.to_string()).or_default();
            for t in targets {
                let tf = fold_text(t);
                if !entry.iter().any(|existing| fold_text(existing) == tf) {
                    entry.push(t.clone());
                }
            }
        };
        let is_kinship = |alias: &str| -> bool {
            matches!(
                alias,
                "novia"
                    | "novio"
                    | "mama"
                    | "papa"
                    | "hermano"
                    | "hermana"
                    | "mejor amigo"
                    | "mejor amiga"
                    | "jefe"
                    | "asesor"
                    | "doctor"
                    | "doctora"
                    | "profe"
                    | "profesor"
            )
        };

        let rel_rx = ALIAS_REL_RE.get_or_init(|| {
            Regex::new(r"(?i)^(?:mi\s+)?(novia|novio|mam[aá]|pap[aá]|hermano|hermana|mejor\s+amig[oa]|jefe|asesor|doctor[a]?|profe(?:sor)?)\s+(?:es|se\s+llama|en\s+whatsapp\s+(?:es|est[aá]\s+guardad[oa]\s+como|se\s+llama))\s+(.+)$").unwrap()
        });
        if let Some(c) = rel_rx.captures(&item.content) {
            let alias = fold_text(&c[1]);
            let targets = parse_alias_targets(&c[2]);
            if !alias.is_empty() && !targets.is_empty() {
                push_alias_targets(&mut prefs.contact_aliases, &alias, &targets);
                push_alias_targets(&mut prefs.contact_aliases, &format!("mi {}", alias), &targets);
            }
        }
        let eq_rx = ALIAS_EQ_RE.get_or_init(|| {
            Regex::new(r"(?i)^(?:el\s+alias\s+de\s+|alias\s+de\s+)?(.+?)\s+(?:en\s+whatsapp\s+(?:es|est[aá]\s+guardad[oa]\s+como|se\s+llama)|es\s+el\s+contacto|su\s+contacto\s+es|es)\s+(.+)$").unwrap()
        });
        if item.category == "contact"
            || item.key.starts_with("alias:")
            || item.key.starts_with("whatsapp_")
        {
            if let Some(c) = eq_rx.captures(&item.content) {
                let lhs = fold_text(&c[1]);
                let raw_rhs = strip_outer_quotes(&c[2]);
                let rhs_f = fold_text(&raw_rhs);
                let bad_lhs = lhs.contains("telefono") || lhs.contains("numero") || lhs.contains("cel");
                let bad_rhs = rhs_f.starts_with("mi ")
                    || rhs_f.starts_with("de ")
                    || rhs_f.starts_with("un ")
                    || rhs_f.starts_with("una ")
                    || rhs_f.starts_with("el ")
                    || rhs_f.starts_with("la ")
                    || raw_rhs.chars().filter(|ch| ch.is_ascii_digit()).count() >= 7;
                if !bad_lhs
                    && !bad_rhs
                    && !lhs.is_empty()
                    && lhs.split_whitespace().count() <= 3
                    && !raw_rhs.is_empty()
                    && raw_rhs.split_whitespace().count() <= 6
                {
                    let targets = parse_alias_targets(&raw_rhs);
                    if !targets.is_empty() {
                        push_alias_targets(&mut prefs.contact_aliases, &lhs, &targets);
                        if is_kinship(&lhs) {
                            push_alias_targets(&mut prefs.contact_aliases, &format!("mi {}", lhs), &targets);
                        }
                    }
                }
            }
        }

        // Contact tones ("con Mamá usa tono cariñoso")
        let tone_rx = TONE_EXTRACT.get_or_init(|| {
            Regex::new(r"(?i)(?:con|para)\s+(.+?)\s+(?:usa\s+)?tono\s+(.+)$").unwrap()
        });
        if let Some(c) = tone_rx.captures(&item.content) {
            let who = fold_text(&c[1]);
            let tone = c[2].trim().trim_end_matches('.').trim().to_string();
            if !who.is_empty() && !tone.is_empty() {
                prefs.contact_tones.entry(who).or_insert(tone);
            }
        }

        // Contact phone numbers ("el teléfono de David es +52 55 1234 5678")
        let ph_rx = PHONE_EXTRACT.get_or_init(|| {
            Regex::new(r"(?i)(?:tel[eé]fono|n[uú]mero|cel(?:ular)?)\s+de\s+(.+?)\s+(?:es|:)\s*([+\d\s\-()]{7,24})").unwrap()
        });
        if let Some(c) = ph_rx.captures(&item.content) {
            let who = fold_text(&c[1]);
            let digits: String = c[2].chars().filter(|ch| ch.is_ascii_digit()).collect();
            if !who.is_empty() && digits.len() >= 7 {
                prefs.contact_phones.entry(who).or_insert(digits);
            }
        }
    }

    prefs
}

// ── L0 ↔ L1 Working Memory Ring Buffer ───────────────────────────────────────

const WORKING_RING_CAP: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct WorkingRing {
    #[serde(default)]
    next_seq: u64,
    #[serde(default)]
    events: Vec<WorkingEvent>,
}

fn load_working_ring(path: &Path) -> WorkingRing {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<WorkingRing>(&s).ok())
        .unwrap_or_default()
}

fn save_working_ring(path: &Path, ring: &WorkingRing) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = unique_tmp_path(path, "json.tmp");
    if let Ok(txt) = serde_json::to_string_pretty(ring) {
        if fs::write(&tmp, txt).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

pub fn record_l0_action(cfg: &AdaConfig, action: &str, summary: &str) -> u64 {
    let clean = summary.trim();
    if clean.is_empty() {
        return 0;
    }
    let path = resolve_working_memory_path(cfg);
    let mut ring = load_working_ring(&path);
    ring.next_seq += 1;
    let seq = ring.next_seq;
    let truncated: String = if clean.chars().count() > 260 {
        format!("{}…", clean.chars().take(259).collect::<String>())
    } else {
        clean.to_string()
    };
    ring.events.push(WorkingEvent {
        seq,
        ts: now_unix(),
        action: action.to_string(),
        summary: truncated,
    });
    if ring.events.len() > WORKING_RING_CAP {
        let drop_n = ring.events.len() - WORKING_RING_CAP;
        ring.events.drain(0..drop_n);
    }
    save_working_ring(&path, &ring);
    seq
}

pub fn recent_l0_actions_since(cfg: &AdaConfig, since_seq: u64, max_age_secs: f64) -> (Vec<WorkingEvent>, u64) {
    let path = resolve_working_memory_path(cfg);
    let ring = load_working_ring(&path);
    let cutoff = now_unix() - max_age_secs;
    let evs: Vec<WorkingEvent> = ring
        .events
        .into_iter()
        .filter(|e| e.seq > since_seq && e.ts >= cutoff)
        .collect();
    (evs, ring.next_seq)
}

pub fn format_working_events(events: &[WorkingEvent]) -> String {
    if events.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = events
        .iter()
        .rev()
        .take(5)
        .rev()
        .map(|e| format!("{}: {}", e.action, e.summary))
        .collect();
    parts.join("; ")
}

// ── Phase 2: Session Transcript & Async Consolidation + Episodic Log ─────────

pub fn record_session_turn(cfg: &AdaConfig, role: &str, text: &str) {
    let clean = text.trim();
    if clean.is_empty() {
        return;
    }
    let path = resolve_session_turns_path(cfg);
    let mut turns: Vec<SessionTurn> = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let snippet: String = if clean.chars().count() > 500 {
        format!("{}…", clean.chars().take(499).collect::<String>())
    } else {
        clean.to_string()
    };
    turns.push(SessionTurn {
        ts: now_unix(),
        role: role.to_string(),
        text: snippet,
    });
    if turns.len() > 40 {
        let drop_n = turns.len() - 40;
        turns.drain(0..drop_n);
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = unique_tmp_path(&path, "json.tmp");
    if let Ok(txt) = serde_json::to_string_pretty(&turns) {
        if fs::write(&tmp, txt).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

pub fn take_session_turns(cfg: &AdaConfig) -> Vec<SessionTurn> {
    let path = resolve_session_turns_path(cfg);
    let turns: Vec<SessionTurn> = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let _ = fs::remove_file(&path);
    turns
}

fn append_episodic_summary(cfg: &AdaConfig, summary_lines: &[String]) {
    if summary_lines.is_empty() {
        return;
    }
    let dir = resolve_episodes_dir(cfg);
    let _ = fs::create_dir_all(&dir);
    let now = Local::now();
    let file = dir.join(format!("{}.md", now.format("%Y-%m")));
    let mut existing = fs::read_to_string(&file).unwrap_or_else(|_| {
        format!("# Episodios de Ada — {}\n", now.format("%Y-%m"))
    });
    if !existing.ends_with('\n') {
        existing.push('\n');
    }
    existing.push_str(&format!("\n### {}\n", now.format("%Y-%m-%d %H:%M")));
    for ln in summary_lines {
        let clean = ln.trim().trim_start_matches('-').trim();
        if !clean.is_empty() {
            existing.push_str(&format!("- {}\n", clean));
        }
    }
    let tmp = unique_tmp_path(&file, "md.tmp");
    if fs::write(&tmp, existing).is_ok() {
        let _ = fs::rename(&tmp, &file);
    }
}

fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Some(trimmed);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end > start {
        Some(&trimmed[start..=end])
    } else {
        None
    }
}

/// Deterministic extraction of durable preferences/facts from user turns,
/// plus optional lightweight LLM consolidation when enabled.
pub fn consolidate_turns_sync(cfg: &AdaConfig, turns: &[SessionTurn], allow_llm: bool) -> (usize, bool) {
    let user_turns: Vec<&SessionTurn> = turns.iter().filter(|t| t.role == "user").collect();
    if user_turns.is_empty() {
        return (0, false);
    }

    let mut extracted_count = 0usize;
    let mut episode_bullets: Vec<String> = Vec::new();

    // 1. Optional lightweight LLM consolidation when >= 2 user turns
    let mut llm_ok = false;
    if allow_llm && user_turns.len() >= 2 && Path::new(&cfg.agy_bin).is_file() {
        let transcript: String = turns
            .iter()
            .take(20)
            .map(|t| format!("{}: {}", t.role, t.text))
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "Analiza esta conversación breve con el usuario y devuelve SOLO JSON válido sin markdown con el esquema:\n\
             {{\"summary\":\"resumen en 1 frase\",\"memories\":[{{\"category\":\"core|preference|contact|habit|project|fact\",\"key\":\"clave opcional para sobrescribir contradicciones\",\"content\":\"hecho duradero conciso\",\"importance\":0.7,\"expires_at\":null}}]}}\n\
             Solo incluye hechos/preferencias realmente duraderos o útiles a futuro; si no hay ninguno, usa \"memories\":[].\n\n{}",
            transcript
        );
        let args = [
            cfg.agy_bin.as_str(),
            "-p",
            &prompt,
            "--model",
            cfg.level1_model.as_str(),
            "--output-format",
            "json",
            "--print-timeout",
            "20s",
        ];
        if let Ok(out) = run_cmd_timeout(&args, 25.0, Some(&home_dir())) {
            if out.status == 0 {
                if let Some(outer) = crate::exec::parse_agy_json(&out.stdout) {
                    if let Some(resp) = outer.get("response").and_then(|v| v.as_str()) {
                        if let Some(clean_json) = extract_json_object(resp) {
                            if let Ok(parsed) = serde_json::from_str::<Value>(clean_json) {
                                llm_ok = true;
                                if let Some(sum) = parsed.get("summary").and_then(|v| v.as_str()) {
                                    if !sum.trim().is_empty() {
                                        episode_bullets.push(sum.trim().to_string());
                                    }
                                }
                                if let Some(mems) = parsed.get("memories").and_then(|v| v.as_array()) {
                                    for m in mems.iter().take(6) {
                                        let content = m.get("content").and_then(|v| v.as_str()).unwrap_or("").trim();
                                        if content.chars().count() < 5 {
                                            continue;
                                        }
                                        let cat = m.get("category").and_then(|v| v.as_str());
                                        let key = m.get("key").and_then(|v| v.as_str());
                                        let imp = m.get("importance").and_then(|v| v.as_f64());
                                        let exp = m.get("expires_at").and_then(|v| v.as_str());
                                        if add_memory(
                                            cfg,
                                            AddMemoryOpts {
                                                content,
                                                category: cat,
                                                key,
                                                tags: Some("auto"),
                                                importance: imp,
                                                expires_at: exp,
                                                source: "auto",
                                            },
                                        )
                                        .is_ok()
                                        {
                                            extracted_count += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Deterministic fast extraction fallback / supplement (always catches clear durable cues)
    if !llm_ok {
        static DURABLE_RE: OnceLock<Regex> = OnceLock::new();
        let dur_re = DURABLE_RE.get_or_init(|| {
            Regex::new(
                r"\b(?:prefiero|me\s+gusta|no\s+me\s+gusta|mi\s+(?:novia|novio|mama|papa|carrera|tesis)\s+es|estudio\b|mis\s+audifonos\s+son|tengo\s+examen|viajo\b)",
            )
            .unwrap()
        });
        for ut in &user_turns {
            let f = fold_text(&ut.text);
            if dur_re.is_match(&f) && ut.text.chars().count() >= 10 && ut.text.chars().count() <= 180 {
                if add_memory(
                    cfg,
                    AddMemoryOpts {
                        content: &ut.text,
                        category: None,
                        key: None,
                        tags: Some("auto"),
                        importance: None,
                        expires_at: None,
                        source: "auto",
                    },
                )
                .is_ok()
                {
                    extracted_count += 1;
                }
            }
        }
        let topics: Vec<String> = user_turns
            .iter()
            .take(3)
            .map(|t| {
                if t.text.chars().count() > 80 {
                    format!("{}…", t.text.chars().take(79).collect::<String>())
                } else {
                    t.text.clone()
                }
            })
            .collect();
        if !topics.is_empty() {
            episode_bullets.push(format!(
                "Sesión ({} turnos): {}",
                user_turns.len(),
                topics.join(" / ")
            ));
        }
    }

    if !episode_bullets.is_empty() && (user_turns.len() >= 2 || extracted_count > 0) {
        append_episodic_summary(cfg, &episode_bullets);
    }

    let _ = cleanup_memories(cfg, false);
    (extracted_count, !episode_bullets.is_empty())
}

pub fn trigger_async_consolidation(cfg: &AdaConfig) {
    let turns = take_session_turns(cfg);
    if turns.is_empty() {
        return;
    }
    let cfg_clone = cfg.clone();
    thread::spawn(move || {
        let _ = consolidate_turns_sync(&cfg_clone, &turns, cfg_clone.consolidation_use_llm);
    });
}

// ── CLI Helper (`sequoia-ada memory ...`) ────────────────────────────────────

pub fn run_memory_cli(args: &[String], cfg: &AdaConfig) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("list");
    let rest = if args.len() > 1 { &args[1..] } else { &[] };

    match sub {
        "add" => {
            let mut text_parts: Vec<String> = Vec::new();
            let mut cat: Option<String> = None;
            let mut key: Option<String> = None;
            let mut tags: Option<String> = None;
            let mut importance: Option<f64> = None;
            let mut expires: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--category" | "-c" => {
                        if let Some(v) = rest.get(i + 1) {
                            cat = Some(v.clone());
                            i += 1;
                        }
                    }
                    "--key" | "-k" => {
                        if let Some(v) = rest.get(i + 1) {
                            key = Some(v.clone());
                            i += 1;
                        }
                    }
                    "--tags" => {
                        if let Some(v) = rest.get(i + 1) {
                            tags = Some(v.clone());
                            i += 1;
                        }
                    }
                    "--importance" => {
                        if let Some(v) = rest.get(i + 1) {
                            importance = v.parse::<f64>().ok();
                            i += 1;
                        }
                    }
                    "--expires" => {
                        if let Some(v) = rest.get(i + 1) {
                            expires = Some(v.clone());
                            i += 1;
                        }
                    }
                    other => text_parts.push(other.to_string()),
                }
                i += 1;
            }
            let content = text_parts.join(" ");
            match add_memory(
                cfg,
                AddMemoryOpts {
                    content: &content,
                    category: cat.as_deref(),
                    key: key.as_deref(),
                    tags: tags.as_deref(),
                    importance,
                    expires_at: expires.as_deref(),
                    source: "cli",
                },
            ) {
                Ok((id, superseded)) => {
                    println!(
                        "{}",
                        json!({"ok": true, "id": id, "superseded": superseded, "content": content})
                    );
                    0
                }
                Err(e) => {
                    println!("{}", json!({"ok": false, "error": e}));
                    1
                }
            }
        }
        "search" => {
            let mut limit = 8usize;
            let mut qparts = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                if rest[i] == "--limit" {
                    if let Some(v) = rest.get(i + 1) {
                        limit = v.parse::<usize>().unwrap_or(8);
                        i += 1;
                    }
                } else {
                    qparts.push(rest[i].clone());
                }
                i += 1;
            }
            let q = qparts.join(" ");
            let hits = search_memories(cfg, &q, limit);
            println!("{}", json!({"ok": true, "query": q, "results": hits}));
            0
        }
        "list" => {
            let mut cat: Option<String> = None;
            let mut limit = 50usize;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--category" | "-c" => {
                        if let Some(v) = rest.get(i + 1) {
                            cat = Some(v.clone());
                            i += 1;
                        }
                    }
                    "--limit" => {
                        if let Some(v) = rest.get(i + 1) {
                            limit = v.parse::<usize>().unwrap_or(50);
                            i += 1;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let items = list_memories(cfg, cat.as_deref(), limit);
            println!("{}", json!({"ok": true, "count": items.len(), "memories": items}));
            0
        }
        "forget" | "delete" | "remove" => {
            let q = rest.join(" ");
            match forget_memory(cfg, &q) {
                Ok(removed) => {
                    println!("{}", json!({"ok": true, "removed_count": removed.len(), "removed": removed}));
                    0
                }
                Err(e) => {
                    println!("{}", json!({"ok": false, "error": e}));
                    1
                }
            }
        }
        "sync" => match sync_memory_now(cfg) {
            Ok(n) => {
                println!("{}", json!({"ok": true, "active_count": n}));
                0
            }
            Err(e) => {
                println!("{}", json!({"ok": false, "error": e}));
                1
            }
        },
        "cleanup" => match cleanup_memories(cfg, true) {
            Ok(n) => {
                println!("{}", json!({"ok": true, "cleaned": n}));
                0
            }
            Err(e) => {
                println!("{}", json!({"ok": false, "error": e}));
                1
            }
        },
        "consolidate" => {
            let turns = take_session_turns(cfg);
            let (n, ep) = consolidate_turns_sync(cfg, &turns, cfg.consolidation_use_llm);
            println!("{}", json!({"ok": true, "extracted": n, "episode_written": ep}));
            0
        }
        _ => {
            eprintln!("Usage: sequoia-ada memory <add|search|list|forget|sync|cleanup|consolidate> [args]");
            1
        }
    }
}
