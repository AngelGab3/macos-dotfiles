//! Configuration, session storage, subprocess runner, Level 0 executors, and agy invocation.

use crate::classify::{
    detect_level2, fold_text, match_level0, match_pending_call_reply,
    match_pending_disambig_reply, match_pending_send_reply, match_pending_wa_reply,
    sanitize_for_speech, strip_wake_word, LocalIntent,
};
use crate::memory::{
    add_memory, forget_memory, format_working_events, list_memories, recent_l0_actions_since,
    record_l0_action, record_session_turn, resolve_l0_preferences, retrieve_context_for_turn,
    search_memories, trigger_async_consolidation, AddMemoryOpts,
};
use crate::whatsapp_watch::{
    clear_pending_call, clear_pending_disambig, clear_pending_wa_alert, clear_pending_wa_send,
    default_deferred_path, default_favorites_path, default_focus_mode_path,
    default_index_cache_path, default_last_contact_path, default_pending_call_path,
    default_pending_disambig_path, default_pending_path, default_pending_send_path,
    default_widget_cache_path, format_deferred_summary, load_last_wa_contact, load_pending_call,
    load_pending_disambig, load_pending_wa_alert, load_pending_wa_send, load_wa_fav_config,
    phone_from_jid, save_last_wa_contact, save_pending_call, save_pending_disambig,
    save_pending_wa_send, set_focus_mode, take_deferred_wa_entries, WaContactCandidate,
    WaLastContact, WaPendingCall, WaPendingDisambig, WaPendingSend, WA_LAST_CONTACT_TTL_SECS,
    WA_PENDING_CALL_TTL_SECS, WA_PENDING_DISAMBIG_TTL_SECS, WA_PENDING_SEND_TTL_SECS,
    WA_PENDING_TTL_SECS,
};
use chrono::{Datelike, Local, Timelike};
use regex::Regex;
use sequoia_core::config::{expand_path, home_dir};
use sequoia_core::macos::enriched_path;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineStep {
    pub action: String,
    #[serde(default)]
    pub params: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdaConfig {
    #[serde(default = "default_l1_model")]
    pub level1_model: String,
    #[serde(default = "default_l2_model")]
    pub level2_model: String,
    #[serde(default = "default_l2_fb_model")]
    pub level2_fallback_model: String,
    #[serde(default)]
    pub agent: String,
    #[serde(default = "default_session_ttl")]
    pub session_ttl_seconds: i64,
    #[serde(default = "default_l1_timeout")]
    pub level1_timeout_seconds: u64,
    #[serde(default = "default_l2_timeout")]
    pub level2_timeout_seconds: u64,
    #[serde(default = "default_max_spoken")]
    pub max_spoken_chars: usize,
    #[serde(default = "default_yt_url")]
    pub yt_daemon_url: String,
    #[serde(default = "default_agy_bin")]
    pub agy_bin: String,
    #[serde(default = "default_true")]
    pub skip_permissions: bool,
    #[serde(default)]
    pub default_bt_device: String,
    #[serde(default = "default_call_channel")]
    pub default_call_channel: String,
    #[serde(default = "default_true")]
    pub context_focused_window: bool,
    #[serde(default = "default_memory_path")]
    pub memory_path: String,
    #[serde(default)]
    pub memory_db_path: Option<String>,
    #[serde(default)]
    pub working_memory_path: Option<String>,
    #[serde(default = "default_true")]
    pub consolidation_use_llm: bool,
    #[serde(default)]
    pub routines: Option<HashMap<String, Vec<RoutineStep>>>,
    #[serde(default)]
    pub whatsapp_db_path: Option<String>,
    #[serde(default)]
    pub whatsapp_favorites_path: Option<String>,
    #[serde(default)]
    pub whatsapp_pending_path: Option<String>,
    #[serde(default)]
    pub whatsapp_pending_send_path: Option<String>,
    #[serde(default)]
    pub whatsapp_last_contact_path: Option<String>,
    #[serde(default)]
    pub whatsapp_index_cache_path: Option<String>,
    #[serde(default)]
    pub whatsapp_deferred_path: Option<String>,
    #[serde(default)]
    pub focus_mode_path: Option<String>,
    #[serde(default)]
    pub pending_call_path: Option<String>,
    #[serde(default)]
    pub pending_disambig_path: Option<String>,
    #[serde(default = "default_true")]
    pub github_watch_enabled: bool,
    #[serde(default = "default_gh_poll_secs")]
    pub github_poll_seconds: u64,
}

fn default_l1_model() -> String {
    "gemini-helium-low".to_string()
}
fn default_l2_model() -> String {
    "gemini-pro-orchestrator-neon".to_string()
}
fn default_l2_fb_model() -> String {
    "gemini-4-neon-high".to_string()
}
fn default_session_ttl() -> i64 {
    900
}
fn default_l1_timeout() -> u64 {
    90
}
fn default_l2_timeout() -> u64 {
    240
}
fn default_max_spoken() -> usize {
    650
}
fn default_yt_url() -> String {
    "http://127.0.0.1:8767".to_string()
}
fn default_agy_bin() -> String {
    "/opt/homebrew/bin/agy".to_string()
}
fn default_true() -> bool {
    true
}
fn default_gh_poll_secs() -> u64 {
    30
}
fn default_call_channel() -> String {
    "whatsapp".to_string()
}
fn default_memory_path() -> String {
    home_dir()
        .join("Notes/ada/memoria.md")
        .to_string_lossy()
        .into_owned()
}

impl Default for AdaConfig {
    fn default() -> Self {
        Self {
            level1_model: default_l1_model(),
            level2_model: default_l2_model(),
            level2_fallback_model: default_l2_fb_model(),
            agent: String::new(),
            session_ttl_seconds: default_session_ttl(),
            level1_timeout_seconds: default_l1_timeout(),
            level2_timeout_seconds: default_l2_timeout(),
            max_spoken_chars: default_max_spoken(),
            yt_daemon_url: default_yt_url(),
            agy_bin: default_agy_bin(),
            skip_permissions: true,
            default_bt_device: String::new(),
            default_call_channel: default_call_channel(),
            context_focused_window: true,
            memory_path: default_memory_path(),
            memory_db_path: None,
            working_memory_path: None,
            consolidation_use_llm: true,
            routines: None,
            whatsapp_db_path: None,
            whatsapp_favorites_path: None,
            whatsapp_pending_path: None,
            whatsapp_pending_send_path: None,
            whatsapp_last_contact_path: None,
            whatsapp_index_cache_path: None,
            whatsapp_deferred_path: None,
            focus_mode_path: None,
            pending_call_path: None,
            pending_disambig_path: None,
            github_watch_enabled: true,
            github_poll_seconds: default_gh_poll_secs(),
        }
    }
}

pub fn config_path() -> PathBuf {
    home_dir().join(".config/sequoia-ada/config.json")
}

pub fn session_path_default() -> PathBuf {
    home_dir().join(".cache/sequoia-ada/session.json")
}

pub fn load_config() -> AdaConfig {
    let p = config_path();
    if let Ok(raw) = fs::read_to_string(&p) {
        if let Ok(cfg) = serde_json::from_str::<AdaConfig>(&raw) {
            return cfg;
        }
    }
    AdaConfig::default()
}

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn load_session(path: &Path, ttl_seconds: i64) -> Value {
    let raw = match fs::read_to_string(path) {
        Ok(r) => r,
        Err(_) => return json!({}),
    };
    let data: Value = match serde_json::from_str::<Value>(&raw) {
        Ok(v) if v.is_object() => v,
        _ => return json!({}),
    };
    let updated = data.get("updated_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if ttl_seconds > 0 && updated > 0.0 && (now_unix() - updated) > (ttl_seconds as f64) {
        return json!({});
    }
    data
}

pub fn load_session_with_expiry(path: &Path, ttl_seconds: i64) -> (Value, bool) {
    let raw = match fs::read_to_string(path) {
        Ok(r) => r,
        Err(_) => return (json!({}), false),
    };
    let data: Value = match serde_json::from_str::<Value>(&raw) {
        Ok(v) if v.is_object() => v,
        _ => return (json!({}), false),
    };
    let updated = data.get("updated_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if ttl_seconds > 0 && updated > 0.0 && (now_unix() - updated) > (ttl_seconds as f64) {
        return (json!({}), true);
    }
    (data, false)
}

pub fn save_session(mut payload: Value, path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("updated_at".to_string(), json!(now_unix()));
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(text) = serde_json::to_string_pretty(&payload) {
        if fs::write(&tmp, text).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

pub fn clear_session(path: &Path) {
    let _ = fs::remove_file(path);
}

// ── Subprocess Runner (process-group timeout safe) ───────────────────────────

#[derive(Debug, Clone)]
pub struct CmdOut {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

static ACTIVE_CHILD_PGID: Mutex<Option<i32>> = Mutex::new(None);

pub fn terminate_active_child() {
    if let Ok(guard) = ACTIVE_CHILD_PGID.lock() {
        if let Some(pgid) = *guard {
            unsafe {
                libc::killpg(pgid, libc::SIGTERM);
            }
        }
    }
}

pub fn run_cmd_timeout(
    args: &[&str],
    timeout_secs: f64,
    cwd: Option<&Path>,
) -> Result<CmdOut, String> {
    if args.is_empty() {
        return Err("empty_cmd".to_string());
    }
    let mut cmd = Command::new(args[0]);
    if args.len() > 1 {
        cmd.args(&args[1..]);
    }
    cmd.env("PATH", enriched_path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let pid = child.id() as i32;
    if let Ok(mut g) = ACTIVE_CHILD_PGID.lock() {
        *g = Some(pid);
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let h_out = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut r) = stdout_pipe {
            let _ = r.read_to_string(&mut buf);
        }
        buf
    });
    let h_err = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut r) = stderr_pipe {
            let _ = r.read_to_string(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_secs_f64(timeout_secs.max(0.5));
    let mut timed_out = false;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(-1),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    unsafe {
                        libc::killpg(pid, libc::SIGTERM);
                    }
                    let kill_at = Instant::now() + Duration::from_secs(2);
                    loop {
                        match child.try_wait() {
                            Ok(Some(_)) => break,
                            Ok(None) if Instant::now() < kill_at => {
                                thread::sleep(Duration::from_millis(40));
                            }
                            _ => {
                                unsafe {
                                    libc::killpg(pid, libc::SIGKILL);
                                }
                                let _ = child.wait();
                                break;
                            }
                        }
                    }
                    break -1;
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => break -1,
        }
    };

    if let Ok(mut g) = ACTIVE_CHILD_PGID.lock() {
        if *g == Some(pid) {
            *g = None;
        }
    }

    let stdout = h_out.join().unwrap_or_default();
    let stderr = h_err.join().unwrap_or_default();

    if timed_out {
        return Err("timeout".to_string());
    }
    Ok(CmdOut {
        status: exit_code,
        stdout,
        stderr,
    })
}

fn http_post_json(url: &str, payload: &Value, timeout_secs: u64) -> Option<Value> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_secs))
        .build();
    let resp = agent
        .post(url)
        .set("Content-Type", "application/json")
        .send_json(payload.clone())
        .ok()?;
    resp.into_json::<Value>().ok()
}

fn port_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(400)).is_ok()
}

// ── Context Injection (Focused Window + Persistent Memory) ───────────────────

pub fn resolve_memory_path(cfg: &AdaConfig) -> PathBuf {
    let raw = cfg.memory_path.trim();
    if raw.is_empty() {
        home_dir().join("Notes/ada/memoria.md")
    } else {
        expand_path(raw)
    }
}

pub fn load_memory_snippet(cfg: &AdaConfig, max_chars: usize) -> String {
    let path = resolve_memory_path(cfg);
    let raw = match fs::read_to_string(&path) {
        Ok(r) => r,
        Err(_) => return String::new(),
    };
    let lines: Vec<String> = raw
        .lines()
        .map(|ln| ln.trim())
        .filter(|ln| !ln.is_empty() && !ln.starts_with('#'))
        .map(|ln| ln.to_string())
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let mut selected: Vec<&str> = Vec::new();
    let mut total = 0usize;
    for ln in lines.iter().rev() {
        let add = ln.chars().count() + if selected.is_empty() { 0 } else { 1 };
        if !selected.is_empty() && total + add > max_chars {
            break;
        }
        selected.push(ln.as_str());
        total += add;
    }
    selected.reverse();
    let joined = selected.join("\n");
    if joined.chars().count() > max_chars {
        let skip = joined.chars().count() - max_chars;
        joined.chars().skip(skip).collect()
    } else {
        joined
    }
}

pub fn get_focused_window_context() -> String {
    let res = match run_cmd_timeout(
        &[
            "aerospace",
            "list-windows",
            "--focused",
            "--format",
            "%{app-name}|%{window-title}|%{workspace}",
        ],
        1.5,
        None,
    ) {
        Ok(r) if r.status == 0 => r,
        _ => return String::new(),
    };
    let line = match res.stdout.lines().find(|l| !l.trim().is_empty()) {
        Some(l) => l.trim(),
        None => return String::new(),
    };
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() < 3 {
        return String::new();
    }
    let app = parts[0].trim();
    let ws = parts[parts.len() - 1].trim();
    let mut title = parts[1..parts.len() - 1].join("|").trim().to_string();
    if app.is_empty() || fold_text(app) == "ada" {
        return String::new();
    }
    if title.chars().count() > 120 {
        title = title.chars().take(120).collect::<String>().trim_end().to_string();
    }
    if !title.is_empty() {
        format!("App enfocada: {}; ventana: {}; workspace: {}.", app, title, ws)
    } else {
        format!("App enfocada: {}; workspace: {}.", app, ws)
    }
}

fn contact_hint_for_query(cfg: &AdaConfig, query: &str) -> String {
    let qf = fold_text(query);
    if qf.is_empty() {
        return String::new();
    }
    let prefs = resolve_l0_preferences(cfg);
    if prefs.contact_aliases.is_empty() && prefs.contact_tones.is_empty() {
        return String::new();
    }
    let mut hints: Vec<String> = Vec::new();
    let mut resolved_targets: Vec<String> = Vec::new();
    for (alias, targets) in &prefs.contact_aliases {
        if alias.len() >= 3 && qf.contains(alias.as_str()) {
            hints.push(format!("alias '{}' -> {}", alias, targets.join(" / ")));
            for t in targets {
                resolved_targets.push(fold_text(t));
            }
        }
    }
    for (who, tone) in &prefs.contact_tones {
        if who.len() >= 2
            && (qf.contains(who.as_str())
                || resolved_targets.iter().any(|t| t.contains(who.as_str()) || who.contains(t.as_str())))
        {
            hints.push(format!("tono con {}: {}", who, tone));
        }
    }
    hints.sort();
    hints.dedup();
    hints.into_iter().take(4).collect::<Vec<_>>().join("; ")
}

pub fn build_context_prefix_for_turn(
    cfg: &AdaConfig,
    query: &str,
    include_core: bool,
    injected_ids: &mut HashSet<i64>,
    since_working_seq: u64,
) -> (String, u64) {
    let mut chunks: Vec<String> = Vec::new();
    let focused = if cfg.context_focused_window {
        get_focused_window_context()
    } else {
        String::new()
    };
    if !focused.is_empty() {
        chunks.push(format!("[Contexto: {}]", focused));
    }
    let mem = retrieve_context_for_turn(cfg, query, &focused, 1500, include_core, injected_ids);
    let mem = if mem.is_empty() && include_core {
        load_memory_snippet(cfg, 1500)
    } else {
        mem
    };
    if !mem.is_empty() {
        chunks.push(format!("[Memoria de Ada: {}]", mem));
    }
    let chint = contact_hint_for_query(cfg, query);
    if !chint.is_empty() {
        chunks.push(format!("[Preferencias de contacto: {}]", chint));
    }
    let (recent_l0, latest_seq) = recent_l0_actions_since(cfg, since_working_seq, 900.0);
    if !recent_l0.is_empty() {
        let formatted = format_working_events(&recent_l0);
        if !formatted.is_empty() {
            chunks.push(format!("[Acciones recientes L0: {}]", formatted));
        }
    }
    if chunks.is_empty() {
        (String::new(), latest_seq)
    } else {
        (format!("{} ", chunks.join(" ")), latest_seq)
    }
}

pub fn build_context_prefix_full(
    cfg: &AdaConfig,
    query: &str,
    include_memory: bool,
    since_working_seq: u64,
) -> (String, u64) {
    let mut ids = HashSet::new();
    if include_memory {
        build_context_prefix_for_turn(cfg, query, true, &mut ids, since_working_seq)
    } else {
        let mut chunks: Vec<String> = Vec::new();
        let focused = if cfg.context_focused_window {
            get_focused_window_context()
        } else {
            String::new()
        };
        if !focused.is_empty() {
            chunks.push(format!("[Contexto: {}]", focused));
        }
        let (recent_l0, latest_seq) = recent_l0_actions_since(cfg, since_working_seq, 900.0);
        if !recent_l0.is_empty() {
            let formatted = format_working_events(&recent_l0);
            if !formatted.is_empty() {
                chunks.push(format!("[Acciones recientes L0: {}]", formatted));
            }
        }
        if chunks.is_empty() {
            (String::new(), latest_seq)
        } else {
            (format!("{} ", chunks.join(" ")), latest_seq)
        }
    }
}

#[allow(dead_code)]
pub fn build_context_prefix(cfg: &AdaConfig, include_memory: bool) -> String {
    build_context_prefix_full(cfg, "", include_memory, 0).0
}

// ── Level 0 Executors ────────────────────────────────────────────────────────

fn default_routine(name: &str) -> Vec<RoutineStep> {
    match name {
        "estudio" => vec![
            RoutineStep { action: "reading_on".into(), params: Default::default() },
            RoutineStep { action: "lock_on".into(), params: Default::default() },
            RoutineStep { action: "pomo_start".into(), params: Default::default() },
            RoutineStep {
                action: "audio_eq_preset".into(),
                params: [("preset".into(), json!("Studio"))].into_iter().collect(),
            },
            RoutineStep {
                action: "yt_play_query".into(),
                params: [("query".into(), json!("lofi hip hop para estudiar"))]
                    .into_iter()
                    .collect(),
            },
        ],
        "descanso" => vec![
            RoutineStep { action: "pomo_pause".into(), params: Default::default() },
            RoutineStep { action: "lock_off".into(), params: Default::default() },
            RoutineStep { action: "reading_off".into(), params: Default::default() },
            RoutineStep { action: "yt_stop".into(), params: Default::default() },
            RoutineStep {
                action: "audio_eq_preset".into(),
                params: [("preset".into(), json!("Standard"))].into_iter().collect(),
            },
        ],
        _ => Vec::new(),
    }
}

fn get_volume() -> (i64, bool) {
    let res = run_cmd_timeout(
        &[
            "osascript",
            "-e",
            "set v to get volume settings\nreturn (output volume of v as text) & \",\" & (output muted of v as text)",
        ],
        5.0,
        None,
    );
    let out = res.map(|r| r.stdout.trim().to_string()).unwrap_or_default();
    let parts: Vec<&str> = out.split(',').map(|s| s.trim()).collect();
    let level = parts
        .first()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(50);
    let muted = parts
        .get(1)
        .map(|s| s.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    (level, muted)
}

fn resolve_opt_path(opt: &Option<String>, fallback: fn() -> PathBuf) -> PathBuf {
    opt.as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(expand_path)
        .unwrap_or_else(fallback)
}

fn levenshtein_bounded(a: &str, b: &str, max_dist: usize) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.len().abs_diff(b_chars.len()) > max_dist {
        return max_dist + 1;
    }
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0usize; b_chars.len() + 1];
    for (i, &ca) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        let mut row_min = curr[0];
        for (j, &cb) in b_chars.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            curr[j + 1] = (prev[j + 1] + 1)
                .min(curr[j] + 1)
                .min(prev[j] + cost);
            if curr[j + 1] < row_min {
                row_min = curr[j + 1];
            }
        }
        if row_min > max_dist {
            return max_dist + 1;
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}

fn merge_chat_avatar_fields(dst: &mut serde_json::Map<String, Value>, src: &Value) {
    let dst_path = dst.get("avatar_path").and_then(|v| v.as_str()).unwrap_or("");
    if dst_path.is_empty() {
        if let Some(sp) = src.get("avatar_path").and_then(|v| v.as_str()) {
            if !sp.is_empty() {
                dst.insert("avatar_path".to_string(), Value::String(sp.to_string()));
            }
        }
    }
    let dst_av = dst.get("avatar").and_then(|v| v.as_str()).unwrap_or("");
    if dst_av.is_empty() {
        if let Some(sa) = src.get("avatar").and_then(|v| v.as_str()) {
            if !sa.is_empty() {
                dst.insert("avatar".to_string(), Value::String(sa.to_string()));
            }
        }
    }
}

fn extract_avatar_pair(chat_val: Option<&Value>) -> (String, String) {
    let Some(v) = chat_val else {
        return (String::new(), String::new());
    };
    let ap = v
        .get("avatar_path")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let ad = if !ap.is_empty() && Path::new(&ap).is_file() {
        String::new()
    } else {
        v.get("avatar")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    (ap, ad)
}

fn lookup_cached_avatar(cfg: &AdaConfig, jid: &str, name: &str) -> (String, String) {
    let Some(data) = load_cached_wa_data(cfg) else {
        return (String::new(), String::new());
    };
    let name_f = fold_text(name);
    let Some(chats) = data.get("chats").and_then(|v| v.as_array()) else {
        return (String::new(), String::new());
    };
    let hit = chats.iter().find(|c| {
        let cj = c.get("jid").and_then(|v| v.as_str()).unwrap_or("");
        if !jid.is_empty() && cj == jid {
            return true;
        }
        let cn = fold_text(c.get("name").and_then(|v| v.as_str()).unwrap_or(""));
        !name_f.is_empty() && cn == name_f
    });
    extract_avatar_pair(hit)
}

fn load_cached_wa_data(cfg: &AdaConfig) -> Option<Value> {
    let idx_path = resolve_opt_path(&cfg.whatsapp_index_cache_path, default_index_cache_path);
    let widget_path = default_widget_cache_path();

    let read_fresh = |p: &Path, max_age: f64| -> Option<Value> {
        let raw = fs::read_to_string(p).ok()?;
        let v: Value = serde_json::from_str(&raw).ok()?;
        if v.get("status").and_then(|s| s.as_str()) != Some("ok") {
            return None;
        }
        let updated = v.get("updated_at").and_then(|x| x.as_f64()).unwrap_or(0.0);
        if max_age > 0.0 && updated > 0.0 && (now_unix() - updated) > max_age {
            return None;
        }
        Some(v)
    };

    // Index cache (50 chats, lightweight) is preferred over 6-chat widget cache.
    // If custom whatsapp_index_cache_path is provided (e.g. in tests), allow any age.
    let idx_max_age = if cfg.whatsapp_index_cache_path.is_some() { 0.0 } else { 3600.0 };
    let idx_data = read_fresh(&idx_path, idx_max_age);
    let widget_data = if cfg.whatsapp_index_cache_path.is_some() {
        None
    } else {
        read_fresh(&widget_path, 300.0)
    };

    match (idx_data, widget_data) {
        (Some(mut idx), Some(wid)) => {
            // Merge any newer top-6 entries and avatar fields from widget_cache into the 50-chat index.
            if let (Some(idx_chats), Some(wid_chats)) = (
                idx.get_mut("chats").and_then(|v| v.as_array_mut()),
                wid.get("chats").and_then(|v| v.as_array()),
            ) {
                for wc in wid_chats {
                    let wjid = wc.get("jid").and_then(|v| v.as_str()).unwrap_or("");
                    let wts = wc.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
                    if let Some(pos) = idx_chats
                        .iter()
                        .position(|ic| !wjid.is_empty() && ic.get("jid").and_then(|v| v.as_str()) == Some(wjid))
                    {
                        let its = idx_chats[pos].get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
                        if wts > its {
                            let saved_phone = idx_chats[pos]
                                .get("phone")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let saved_aliases = idx_chats[pos].get("aliases").cloned();
                            let saved_av_path = idx_chats[pos]
                                .get("avatar_path")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let mut merged = wc.clone();
                            if let Some(obj) = merged.as_object_mut() {
                                if obj.get("phone").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !saved_phone.is_empty() {
                                    obj.insert("phone".to_string(), Value::String(saved_phone));
                                }
                                if obj.get("aliases").is_none() {
                                    if let Some(al) = saved_aliases {
                                        obj.insert("aliases".to_string(), al);
                                    }
                                }
                                if obj.get("avatar_path").and_then(|v| v.as_str()).unwrap_or("").is_empty() && !saved_av_path.is_empty() {
                                    obj.insert("avatar_path".to_string(), Value::String(saved_av_path));
                                }
                            }
                            idx_chats[pos] = merged;
                        } else if let Some(obj) = idx_chats[pos].as_object_mut() {
                            merge_chat_avatar_fields(obj, wc);
                        }
                    } else {
                        idx_chats.push(wc.clone());
                    }
                }
            }
            Some(idx)
        }
        (Some(idx), None) => Some(idx),
        (None, Some(wid)) => Some(wid),
        (None, None) => None,
    }
}

fn fetch_wa_via_rust(cfg: &AdaConfig, limit: i64, force: bool) -> Value {
    if cfg.whatsapp_index_cache_path.is_some() && cfg.whatsapp_db_path.is_none() {
        if let Some(cached) = load_cached_wa_data(cfg) {
            return cached;
        }
    }
    let fetch_bin = home_dir().join("Scripts/bin/sequoia-fetch");
    let fetch_str = fetch_bin.to_string_lossy().into_owned();
    let lim_str = limit.to_string();
    let mut args: Vec<&str> = vec![&fetch_str, "whatsapp", "--limit", &lim_str, "--messages", "6"];
    if force {
        args.push("--force");
    }
    let db_expanded = cfg
        .whatsapp_db_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| expand_path(s).to_string_lossy().into_owned());
    if let Some(ref db_s) = db_expanded {
        args.push("--db");
        args.push(db_s);
    }
    let data = match run_cmd_timeout(&args, 8.0, None) {
        Ok(out) => serde_json::from_str::<Value>(&out.stdout).unwrap_or_else(|_| json!({"status": "error"})),
        Err(_) => json!({"status": "error"}),
    };
    if data.get("status").and_then(|v| v.as_str()) == Some("permission_denied") && db_expanded.is_none() {
        if let Some(cached) = load_cached_wa_data(cfg) {
            return cached;
        }
    }
    data
}

fn fetch_wa_chat_via_rust(cfg: &AdaConfig, query: &str, messages: i64) -> Option<Value> {
    if cfg.whatsapp_index_cache_path.is_some() && cfg.whatsapp_db_path.is_none() {
        return None;
    }
    let fetch_bin = home_dir().join("Scripts/bin/sequoia-fetch");
    if !fetch_bin.is_file() {
        return None;
    }
    let fetch_str = fetch_bin.to_string_lossy().into_owned();
    let msg_str = messages.to_string();
    let mut args: Vec<&str> = vec![&fetch_str, "whatsapp", "--chat", query, "--messages", &msg_str];
    let db_expanded = cfg
        .whatsapp_db_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| expand_path(s).to_string_lossy().into_owned());
    if let Some(ref db_s) = db_expanded {
        args.push("--db");
        args.push(db_s);
    }
    let out = run_cmd_timeout(&args, 8.0, None).ok()?;
    let val = serde_json::from_str::<Value>(&out.stdout).ok()?;
    if val.get("status").and_then(|v| v.as_str()) == Some("ok") {
        Some(val)
    } else {
        None
    }
}

pub enum ContactLookup {
    Found(WaContactCandidate, Option<Value>),
    Ambiguous(Vec<WaContactCandidate>),
    NotFound,
}

fn score_wa_candidate(query_f: &str, name: &str, aliases: &[String], phone: &str, jid: &str) -> i32 {
    if query_f.is_empty() {
        return 0;
    }
    let q_digits: String = query_f.chars().filter(|c| c.is_ascii_digit()).collect();
    if q_digits.len() >= 7 && !phone.is_empty() && phone.ends_with(&q_digits) {
        return 100;
    }
    if !jid.is_empty() && fold_text(jid) == query_f {
        return 100;
    }
    let q_tokens: Vec<&str> = query_f
        .split_whitespace()
        .filter(|t| t.chars().count() >= 2)
        .collect();
    let mut best = 0;
    let mut cands: Vec<&str> = vec![name];
    for a in aliases {
        cands.push(a.as_str());
    }
    for cand in cands {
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
            // e.g. user says "David Papu", chat name is "David"
            best = best.max(82);
        } else if !q_tokens.is_empty()
            && q_tokens
                .iter()
                .any(|qt| qt.chars().count() >= 3 && cf.split_whitespace().any(|cw| cw == *qt))
        {
            best = best.max(75);
        } else if cf.contains(query_f) || (cf.chars().count() >= 3 && query_f.contains(&cf)) {
            best = best.max(60);
        } else if query_f.chars().count() >= 4 {
            let max_d = if query_f.chars().count() >= 6 { 2 } else { 1 };
            for cw in cf.split_whitespace() {
                if cw.chars().count() >= 4 && levenshtein_bounded(query_f, cw, max_d) <= max_d {
                    best = best.max(48);
                }
            }
        }
    }
    best
}

pub fn resolve_wa_contact(cfg: &AdaConfig, raw_query: &str, force: bool) -> ContactLookup {
    let prefs = resolve_l0_preferences(cfg);
    let q_f_raw = fold_text(raw_query);
    if q_f_raw.is_empty() {
        return ContactLookup::NotFound;
    }
    let alias_targets: Option<&Vec<String>> = prefs.contact_aliases.get(&q_f_raw);
    let effective_query = alias_targets
        .and_then(|v| v.first())
        .map(|s| s.as_str())
        .unwrap_or(raw_query);
    let target_f = fold_text(effective_query);
    if target_f.is_empty() {
        return ContactLookup::NotFound;
    }

    let data = fetch_wa_via_rust(cfg, 50, force);
    let make_candidate = |c: &Value, cname: &str, cjid: &str| -> WaContactCandidate {
        let mut cphone = c
            .get("phone")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| phone_from_jid(cjid));
        if cphone.is_empty() {
            if let Some(mp) = prefs.contact_phones.get(&fold_text(cname)) {
                cphone = mp.clone();
            } else if let Some(mp) = prefs.contact_phones.get(&target_f) {
                cphone = mp.clone();
            } else if let Some(targets) = alias_targets {
                for t in targets {
                    if let Some(mp) = prefs.contact_phones.get(&fold_text(t)) {
                        cphone = mp.clone();
                        break;
                    }
                }
            }
        }
        let (av_path, av_data) = extract_avatar_pair(Some(c));
        WaContactCandidate {
            name: cname.to_string(),
            jid: cjid.to_string(),
            phone: cphone,
            avatar_path: av_path,
            avatar_data: av_data,
        }
    };

    // Multi-target alias (e.g. "Papá" -> ["Citelum", "AIMT"]): pick best chat per target and disambiguate!
    if let Some(targets) = alias_targets {
        if targets.len() >= 2 {
            let mut found_multi: Vec<(WaContactCandidate, Value)> = Vec::new();
            if let Some(chats) = data.get("chats").and_then(|v| v.as_array()) {
                for t in targets {
                    let tf = fold_text(t);
                    if tf.is_empty() {
                        continue;
                    }
                    let mut best_match: Option<(i32, i64, WaContactCandidate, Value)> = None;
                    for c in chats {
                        let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
                        if cname.is_empty() {
                            continue;
                        }
                        let cjid = c.get("jid").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let cand = make_candidate(c, cname, &cjid);
                        let aliases: Vec<String> = c
                            .get("aliases")
                            .and_then(|v| v.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                            .unwrap_or_default();
                        let sc = score_wa_candidate(&tf, cname, &aliases, &cand.phone, &cjid);
                        if sc >= 60 {
                            let ts = c.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
                            let replace = match &best_match {
                                None => true,
                                Some((bsc, bts, _, _)) => (sc, ts) > (*bsc, *bts),
                            };
                            if replace {
                                best_match = Some((sc, ts, cand, c.clone()));
                            }
                        }
                    }
                    if let Some((_, _, cand, val)) = best_match {
                        let key = if !cand.jid.is_empty() {
                            cand.jid.clone()
                        } else {
                            fold_text(&cand.name)
                        };
                        if !found_multi.iter().any(|(existing, _)| {
                            let ek = if !existing.jid.is_empty() {
                                existing.jid.clone()
                            } else {
                                fold_text(&existing.name)
                            };
                            ek == key
                        }) {
                            found_multi.push((cand, val));
                        }
                    }
                }
            }
            if found_multi.len() >= 2 {
                let cands: Vec<WaContactCandidate> = found_multi.into_iter().map(|(c, _)| c).collect();
                return ContactLookup::Ambiguous(cands);
            } else if let Some((cand, val)) = found_multi.into_iter().next() {
                return ContactLookup::Found(cand, Some(val));
            }
        }
    }

    let mut scored: Vec<(i32, i64, WaContactCandidate, Value)> = Vec::new();
    if let Some(chats) = data.get("chats").and_then(|v| v.as_array()) {
        for c in chats {
            let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            if cname.is_empty() {
                continue;
            }
            let cjid = c.get("jid").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let cand = make_candidate(c, cname, &cjid);
            let aliases: Vec<String> = c
                .get("aliases")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            let mut sc = score_wa_candidate(&target_f, cname, &aliases, &cand.phone, &cjid);
            if effective_query != raw_query {
                sc = sc.max(score_wa_candidate(&q_f_raw, cname, &aliases, &cand.phone, &cjid));
            }
            if sc > 0 {
                let ts = c.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
                scored.push((sc, ts, cand, c.clone()));
            }
        }
    }

    if !scored.is_empty() {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        // Deduplicate by jid/name
        let mut dedup: Vec<(i32, WaContactCandidate, Value)> = Vec::new();
        for (sc, _, cand, val) in scored {
            let key = if !cand.jid.is_empty() {
                cand.jid.clone()
            } else {
                fold_text(&cand.name)
            };
            if !dedup.iter().any(|(_, existing, _)| {
                let ek = if !existing.jid.is_empty() {
                    existing.jid.clone()
                } else {
                    fold_text(&existing.name)
                };
                ek == key
            }) {
                dedup.push((sc, cand, val));
            }
        }
        if dedup.len() >= 2 && dedup[0].0 < 100 && (dedup[0].0 - dedup[1].0) <= 6 {
            let close: Vec<WaContactCandidate> = dedup
                .iter()
                .take(3)
                .filter(|(sc, _, _)| *sc >= 60)
                .map(|(_, c, _)| c.clone())
                .collect();
            if close.len() >= 2 {
                return ContactLookup::Ambiguous(close);
            }
        }
        if let Some((_, cand, val)) = dedup.into_iter().next() {
            return ContactLookup::Found(cand, Some(val));
        }
    }

    // Fallback: pending alerts
    let pending_path = resolve_opt_path(&cfg.whatsapp_pending_path, default_pending_path);
    let alerts = load_pending_wa_alert(&pending_path, WA_PENDING_TTL_SECS);
    if let Some(a) = alerts.iter().find(|a| score_wa_candidate(&target_f, &a.name, &[], &a.phone, &a.jid) >= 60) {
        let ph = if !a.phone.is_empty() {
            a.phone.clone()
        } else {
            phone_from_jid(&a.jid)
        };
        let (av_path, av_data) = lookup_cached_avatar(cfg, &a.jid, &a.name);
        return ContactLookup::Found(
            WaContactCandidate {
                name: a.name.clone(),
                jid: a.jid.clone(),
                phone: ph,
                avatar_path: av_path,
                avatar_data: av_data,
            },
            None,
        );
    }

    // Fallback: last contact
    let last_c_path = resolve_opt_path(&cfg.whatsapp_last_contact_path, default_last_contact_path);
    if let Some(lc) = load_last_wa_contact(&last_c_path, WA_LAST_CONTACT_TTL_SECS) {
        if score_wa_candidate(&target_f, &lc.name, &[], &lc.phone, &lc.jid) >= 60 {
            let (mut av_path, mut av_data) = (lc.avatar_path, lc.avatar_data);
            if av_path.is_empty() && av_data.is_empty() {
                (av_path, av_data) = lookup_cached_avatar(cfg, &lc.jid, &lc.name);
            }
            return ContactLookup::Found(
                WaContactCandidate {
                    name: lc.name,
                    jid: lc.jid,
                    phone: lc.phone,
                    avatar_path: av_path,
                    avatar_data: av_data,
                },
                None,
            );
        }
    }

    ContactLookup::NotFound
}

fn lookup_macos_contacts_phone(query: &str) -> Option<(String, String)> {
    let q_f = fold_text(query);
    if q_f.is_empty() {
        return None;
    }
    // Try osascript Contacts.app query only as a bounded fallback (3.5s timeout).
    let escaped = query.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "try\n\
           tell application \"Contacts\"\n\
             set hits to (every person whose name contains \"{q}\")\n\
             if (count of hits) > 0 then\n\
               set p to item 1 of hits\n\
               set pname to name of p\n\
               if (count of phones of p) > 0 then\n\
                 set pval to value of phone 1 of p\n\
                 return pname & \"|\" & pval\n\
               end if\n\
             end if\n\
           end tell\n\
         end try\n\
         return \"\"",
        q = escaped
    );
    let res = run_cmd_timeout(&["osascript", "-e", &script], 3.5, None).ok()?;
    let line = res.stdout.trim();
    if let Some((name, phone)) = line.split_once('|') {
        let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 7 {
            return Some((name.trim().to_string(), digits));
        }
    }
    None
}

pub fn normalize_wa_and_dial_phone(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 13 && digits.starts_with("521") {
        return format!("52{}", &digits[3..]);
    }
    digits
}

fn format_dial_target(raw_phone: &str) -> String {
    let trimmed = raw_phone.trim();
    let had_plus = trimmed.starts_with('+');
    let digits = normalize_wa_and_dial_phone(trimmed);
    if digits.is_empty() {
        return String::new();
    }
    // Only prepend '+' for international E.164 numbers with country code (>= 11 digits, e.g. 5255... / 1415...).
    // 10-digit local numbers (e.g. MX 5512345678) MUST NOT get '+' prepended (which would dial +55 Brazil!).
    if had_plus || digits.len() >= 11 {
        format!("+{}", digits)
    } else {
        digits
    }
}

pub fn format_human_phone(raw_phone: &str) -> String {
    let digits = normalize_wa_and_dial_phone(raw_phone);
    if digits.is_empty() {
        return String::new();
    }
    if digits.len() == 12 && digits.starts_with("52") {
        return format!(
            "+52 {} {} {}",
            &digits[2..4],
            &digits[4..8],
            &digits[8..12]
        );
    }
    if digits.len() == 10 {
        return format!("{} {} {}", &digits[0..2], &digits[2..6], &digits[6..10]);
    }
    if (11..=15).contains(&digits.len()) {
        return format!("+{}", digits);
    }
    digits
}

fn compute_initials(name: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if ch.is_alphabetic() {
            cur.push(ch);
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    if words.is_empty() {
        let alnum: String = name.chars().filter(|c| c.is_alphanumeric()).take(2).collect();
        return if alnum.is_empty() {
            "?".to_string()
        } else {
            alnum.to_uppercase()
        };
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

fn call_channel_badge(channel: &str, video: bool) -> &'static str {
    match channel {
        "whatsapp" => {
            if video { "WhatsApp Video" } else { "WhatsApp Voz" }
        }
        "facetime" => "FaceTime Video",
        "facetime_audio" => "FaceTime Audio",
        _ => "Teléfono",
    }
}

fn disambig_channel_badge(action: &str, channel: &str, video: bool) -> &'static str {
    match action {
        "wa_send_draft" => "WhatsApp",
        "call_draft" => {
            if channel.is_empty() || channel == "auto" {
                if video { "Videollamada" } else { "Llamada" }
            } else {
                call_channel_badge(channel, video)
            }
        }
        "wa_open" => "Abrir chat",
        "wa_last_from" => "Leer chat",
        _ => "Contacto",
    }
}

pub fn build_active_contact_card(cfg: &AdaConfig) -> Option<Value> {
    let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
    if let Some(d) = load_pending_wa_send(&send_path, WA_PENDING_SEND_TTL_SECS) {
        let (mut av_path, mut av_data) = (d.avatar_path, d.avatar_data);
        if av_path.is_empty() && av_data.is_empty() {
            (av_path, av_data) = lookup_cached_avatar(cfg, &d.jid, &d.name);
        }
        return Some(json!({
            "kind": "message",
            "channel": "WhatsApp",
            "name": d.name,
            "subtitle": format_human_phone(&d.phone),
            "preview": d.message,
            "avatar_path": av_path,
            "avatar_data": av_data,
            "initials": compute_initials(&d.name),
            "confirmable": true,
            "candidates": [],
        }));
    }

    let call_path = resolve_opt_path(&cfg.pending_call_path, default_pending_call_path);
    if let Some(d) = load_pending_call(&call_path, WA_PENDING_CALL_TTL_SECS) {
        let (mut av_path, mut av_data) = (d.avatar_path, d.avatar_data);
        if av_path.is_empty() && av_data.is_empty() {
            (av_path, av_data) = lookup_cached_avatar(cfg, &d.jid, &d.name);
        }
        return Some(json!({
            "kind": "call",
            "channel": call_channel_badge(&d.channel, d.video),
            "name": d.name,
            "subtitle": format_human_phone(&d.phone),
            "preview": "",
            "avatar_path": av_path,
            "avatar_data": av_data,
            "initials": compute_initials(&d.name),
            "confirmable": true,
            "candidates": [],
        }));
    }

    let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
    if let Some(d) = load_pending_disambig(&dis_path, WA_PENDING_DISAMBIG_TTL_SECS) {
        let cands: Vec<Value> = d
            .candidates
            .iter()
            .take(4)
            .enumerate()
            .map(|(i, c)| {
                let (mut av_path, mut av_data) = (c.avatar_path.clone(), c.avatar_data.clone());
                if av_path.is_empty() && av_data.is_empty() {
                    (av_path, av_data) = lookup_cached_avatar(cfg, &c.jid, &c.name);
                }
                json!({
                    "index": i + 1,
                    "name": c.name,
                    "subtitle": format_human_phone(&c.phone),
                    "avatar_path": av_path,
                    "avatar_data": av_data,
                    "initials": compute_initials(&c.name),
                })
            })
            .collect();
        return Some(json!({
            "kind": "disambig",
            "channel": disambig_channel_badge(&d.action, &d.channel, d.video),
            "name": "¿A cuál contacto?",
            "subtitle": "",
            "preview": d.message,
            "avatar_path": "",
            "avatar_data": "",
            "initials": "?",
            "confirmable": false,
            "candidates": cands,
        }));
    }

    None
}

fn finalize_call_draft(
    cfg: &AdaConfig,
    mut cand: WaContactCandidate,
    req_channel: &str,
    video: bool,
) -> String {
    if cand.avatar_path.is_empty() && cand.avatar_data.is_empty() {
        (cand.avatar_path, cand.avatar_data) = lookup_cached_avatar(cfg, &cand.jid, &cand.name);
    }
    if cand.phone.is_empty() && req_channel != "whatsapp" {
        if let Some((_, cphone)) = lookup_macos_contacts_phone(&cand.name) {
            cand.phone = cphone;
        }
    }

    let effective_channel = if req_channel.is_empty() || req_channel == "auto" {
        let pref = cfg.default_call_channel.trim().to_lowercase();
        if pref == "whatsapp" {
            if !cand.jid.is_empty() || cand.phone.is_empty() {
                "whatsapp".to_string()
            } else if video {
                "facetime".to_string()
            } else {
                "phone".to_string()
            }
        } else if !cand.phone.is_empty() {
            if video {
                "facetime".to_string()
            } else {
                "phone".to_string()
            }
        } else {
            "whatsapp".to_string()
        }
    } else {
        req_channel.to_string()
    };

    if matches!(effective_channel.as_str(), "phone" | "facetime" | "facetime_audio") && cand.phone.is_empty() {
        let draft = WaPendingCall {
            name: cand.name.clone(),
            jid: cand.jid,
            phone: String::new(),
            channel: "whatsapp".to_string(),
            video,
            avatar_path: cand.avatar_path,
            avatar_data: cand.avatar_data,
        };
        let call_path = resolve_opt_path(&cfg.pending_call_path, default_pending_call_path);
        save_pending_call(&draft, &call_path);
        return format!(
            "No encontré el número de teléfono de {}, pero lo tengo en WhatsApp. {}",
            cand.name,
            format_call_confirmation(&draft)
        );
    }

    let draft = WaPendingCall {
        name: cand.name,
        jid: cand.jid,
        phone: cand.phone,
        channel: effective_channel,
        video,
        avatar_path: cand.avatar_path,
        avatar_data: cand.avatar_data,
    };
    let call_path = resolve_opt_path(&cfg.pending_call_path, default_pending_call_path);
    save_pending_call(&draft, &call_path);
    format_call_confirmation(&draft)
}

fn format_call_confirmation(draft: &WaPendingCall) -> String {
    match draft.channel.as_str() {
        "whatsapp" => {
            if draft.video {
                format!("¿Confirmas que quieres hacer una videollamada a {} por WhatsApp?", draft.name)
            } else {
                format!("¿Confirmas que quieres llamar a {} por WhatsApp?", draft.name)
            }
        }
        "facetime" => format!("¿Confirmas que quieres hacer una videollamada a {} por FaceTime?", draft.name),
        "facetime_audio" => format!("¿Confirmas que quieres llamar a {} por FaceTime audio?", draft.name),
        _ => format!("¿Confirmas que quieres llamar a {} por teléfono?", draft.name),
    }
}

fn format_disambig_prompt(candidates: &[WaContactCandidate]) -> String {
    let names: Vec<&str> = candidates.iter().map(|c| c.name.as_str()).collect();
    if names.len() == 2 {
        format!("Encontré varios contactos: {} y {}. ¿A cuál te refieres?", names[0], names[1])
    } else if names.len() > 2 {
        format!(
            "Encontré varios contactos: {} y {}. ¿A cuál te refieres?",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        )
    } else {
        "¿A qué contacto te refieres?".to_string()
    }
}

fn extract_thread_reply_text(chat: &Value, cname: &str) -> String {
    if let Some(arr) = chat.get("messages").and_then(|v| v.as_array()) {
        // Collect consecutive incoming messages from the end of the thread (up to 6).
        let mut incoming: Vec<String> = Vec::new();
        for m in arr.iter().rev() {
            let fm = m.get("from_me").and_then(|v| v.as_bool()).unwrap_or(false);
            if fm {
                break;
            }
            let txt = m.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
            if !txt.is_empty() {
                incoming.push(txt.to_string());
            }
            if incoming.len() >= 6 {
                break;
            }
        }
        incoming.reverse();
        if incoming.len() > 1 {
            let joined = incoming.join(". ");
            let body: String = if joined.chars().count() > 550 {
                format!("{}…", joined.chars().take(549).collect::<String>())
            } else {
                joined
            };
            return format!("{} escribió {} mensajes: {}", cname, incoming.len(), body);
        }
        if incoming.len() == 1 {
            let tlabel = chat.get("time_label").and_then(|v| v.as_str()).unwrap_or("").trim();
            let when = if tlabel == "ahora" || tlabel == "ayer" {
                format!(" {}", tlabel)
            } else if !tlabel.is_empty() {
                format!(" hace {}", tlabel)
            } else {
                String::new()
            };
            return format!("En el chat con {}, {} escribió{}: {}", cname, cname, when, incoming[0]);
        }
    }
    let preview = chat.get("preview").and_then(|v| v.as_str()).unwrap_or("").trim();
    let tlabel = chat.get("time_label").and_then(|v| v.as_str()).unwrap_or("").trim();
    let from_me = chat.get("from_me").and_then(|v| v.as_bool()).unwrap_or(false);
    let who = if from_me {
        "Tú enviaste".to_string()
    } else {
        format!("{} escribió", cname)
    };
    let when = if tlabel == "ahora" || tlabel == "ayer" {
        format!(" {}", tlabel)
    } else if !tlabel.is_empty() {
        format!(" hace {}", tlabel)
    } else {
        String::new()
    };
    format!("En el chat con {}, {}{}: {}", cname, who, when, preview)
}

pub fn run_wa_draft_cli(args: &[String], cfg: &AdaConfig) -> i32 {
    let mut to = String::new();
    let mut message = String::new();
    let mut as_json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--to" => {
                if let Some(v) = args.get(i + 1) {
                    to = v.clone();
                    i += 1;
                }
            }
            "--message" | "-m" => {
                if let Some(v) = args.get(i + 1) {
                    message = v.clone();
                    i += 1;
                }
            }
            "--json" => as_json = true,
            _ => {}
        }
        i += 1;
    }
    if to.trim().is_empty() || message.trim().is_empty() {
        let out = json!({"ok": false, "error": "Usage: sequoia-ada wa-draft --to <name> --message <text>"});
        println!("{}", out);
        return 1;
    }
    let prefs = resolve_l0_preferences(cfg);
    let to_f = fold_text(&to);
    let eff_to = prefs
        .contact_aliases
        .get(&to_f)
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_else(|| to.clone());
    let mut tone = prefs
        .contact_tones
        .get(&to_f)
        .or_else(|| prefs.contact_tones.get(&fold_text(&eff_to)))
        .cloned();
    if tone.is_none() {
        if let Some(targets) = prefs.contact_aliases.get(&to_f) {
            for t in targets {
                if let Some(tn) = prefs.contact_tones.get(&fold_text(t)) {
                    tone = Some(tn.clone());
                    break;
                }
            }
        }
    }

    let mut params = serde_json::Map::new();
    params.insert("name".to_string(), Value::String(to));
    params.insert("message".to_string(), Value::String(message));
    let intent = LocalIntent {
        action: "wa_send_draft".to_string(),
        params,
    };
    let sess = session_path_default();
    match execute_level0(&intent, cfg, &sess) {
        Ok(reply) => {
            if as_json {
                println!("{}", json!({"ok": true, "prompt": reply, "tone": tone}));
            } else {
                println!("{}", reply);
            }
            0
        }
        Err(e) => {
            println!("{}", json!({"ok": false, "error": e}));
            1
        }
    }
}

pub fn run_call_draft_cli(args: &[String], cfg: &AdaConfig) -> i32 {
    let mut to = String::new();
    let mut channel = "auto".to_string();
    let mut video = false;
    let mut as_json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--to" => {
                if let Some(v) = args.get(i + 1) {
                    to = v.clone();
                    i += 1;
                }
            }
            "--channel" => {
                if let Some(v) = args.get(i + 1) {
                    channel = v.clone();
                    i += 1;
                }
            }
            "--video" => video = true,
            "--json" => as_json = true,
            _ => {}
        }
        i += 1;
    }
    if to.trim().is_empty() {
        println!("{}", json!({"ok": false, "error": "Usage: sequoia-ada call-draft --to <name> [--channel auto|phone|whatsapp|facetime|facetime_audio] [--video]"}));
        return 1;
    }
    let mut params = serde_json::Map::new();
    params.insert("name".to_string(), Value::String(to));
    params.insert("channel".to_string(), Value::String(channel));
    params.insert("video".to_string(), Value::Bool(video));
    let intent = LocalIntent {
        action: "call_draft".to_string(),
        params,
    };
    let sess = session_path_default();
    match execute_level0(&intent, cfg, &sess) {
        Ok(reply) => {
            if as_json {
                println!("{}", json!({"ok": true, "prompt": reply}));
            } else {
                println!("{}", reply);
            }
            0
        }
        Err(e) => {
            println!("{}", json!({"ok": false, "error": e}));
            1
        }
    }
}

fn wa_fav_cli(op: &str, name: &str) -> Value {
    let fetch_bin = home_dir().join("Scripts/bin/sequoia-fetch");
    let fetch_str = fetch_bin.to_string_lossy().into_owned();
    match run_cmd_timeout(&[&fetch_str, "whatsapp", op, name], 5.0, None) {
        Ok(out) => serde_json::from_str::<Value>(&out.stdout).unwrap_or_else(|_| json!({"ok": false})),
        Err(_) => json!({"ok": false}),
    }
}

pub fn execute_level0(intent: &LocalIntent, cfg: &AdaConfig, session_path: &Path) -> Result<String, String> {
    let scripts = home_dir().join("Scripts");
    let bin_dir = scripts.join("bin");
    let actions_sh = scripts.join("widgets/actions.sh");
    let actions_str = actions_sh.to_string_lossy().into_owned();
    let pomo_str = bin_dir.join("sequoia-pomo").to_string_lossy().into_owned();
    let lock_str = bin_dir.join("sequoia-lock").to_string_lossy().into_owned();
    let reading_str = scripts.join("toggle_reading_mode.sh").to_string_lossy().into_owned();
    let wp_str = scripts.join("set_wallpaper.sh").to_string_lossy().into_owned();

    let p = &intent.params;
    let p_str = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let p_i64 = |k: &str, d: i64| p.get(k).and_then(|v| v.as_i64()).unwrap_or(d);

    match intent.action.as_str() {
        "session_reset" => {
            trigger_async_consolidation(cfg);
            clear_session(session_path);
            Ok("Listo, empezamos una conversación nueva.".to_string())
        }
        "greeting" => {
            if p_str("kind") == "how_are_you" {
                Ok("Muy bien, gracias por preguntar. ¿En qué te ayudo hoy?".to_string())
            } else {
                let h = Local::now().hour();
                let msg = if h < 12 {
                    "¡Hola, buenos días! Aquí estoy, ¿en qué te ayudo?"
                } else if h < 19 {
                    "¡Hola! Aquí estoy, ¿en qué te ayudo?"
                } else {
                    "¡Hola, buenas noches! Aquí estoy, ¿en qué te ayudo?"
                };
                Ok(msg.to_string())
            }
        }
        "time_now" => {
            let now = Local::now();
            let h = now.hour();
            let hour12 = if h % 12 == 0 { 12 } else { h % 12 };
            let period = if h < 12 {
                "de la mañana"
            } else if h < 19 {
                "de la tarde"
            } else {
                "de la noche"
            };
            if now.minute() == 0 {
                Ok(format!("Son las {} en punto {}.", hour12, period))
            } else {
                Ok(format!("Son las {} con {} minutos {}.", hour12, now.minute(), period))
            }
        }
        "date_now" => {
            let now = Local::now();
            let days = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
            let months = [
                "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto",
                "septiembre", "octubre", "noviembre", "diciembre",
            ];
            let d_idx = now.weekday().num_days_from_monday() as usize;
            let m_idx = (now.month().saturating_sub(1) as usize).min(11);
            Ok(format!(
                "Hoy es {} {} de {} de {}.",
                days[d_idx],
                now.day(),
                months[m_idx],
                now.year()
            ))
        }
        "battery_status" => {
            let res = run_cmd_timeout(&["pmset", "-g", "batt"], 5.0, None)?;
            let rx = Regex::new(r"(\d+)%;\s*([^;]+);").unwrap();
            if let Some(c) = rx.captures(&res.stdout) {
                let pct = &c[1];
                let st_raw = c[2].trim().to_lowercase();
                let st = match st_raw.as_str() {
                    "charging" => "cargando",
                    "discharging" => "sin cargador",
                    "charged" => "cargada al máximo",
                    "finishing charge" => "terminando de cargar",
                    other => other,
                };
                Ok(format!("Tienes {} por ciento de batería, {}.", pct, st))
            } else {
                Ok("No pude leer el estado de la batería.".to_string())
            }
        }
        "pomo_status" => {
            let res = run_cmd_timeout(&[&pomo_str, "status"], 5.0, None)?;
            let out = res.stdout.trim();
            if out.is_empty() {
                return Ok("No pude leer el estado del Pomodoro.".to_string());
            }
            let paused = out.contains('⏸');
            let clean_time: String = out
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == ':')
                .collect();
            let state = if paused { "en pausa" } else { "corriendo" };
            if !clean_time.is_empty() {
                Ok(format!("El Pomodoro está {}, con {} restantes.", state, clean_time))
            } else {
                Ok(format!("Pomodoro: {}.", out))
            }
        }
        "pomo_toggle" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "pomo-toggle"], 8.0, None);
            let res = run_cmd_timeout(&[&pomo_str, "status"], 5.0, None).ok();
            let out = res.map(|r| r.stdout).unwrap_or_default();
            if out.contains('⏸') {
                Ok("Pomodoro en pausa.".to_string())
            } else {
                Ok("Pomodoro en marcha.".to_string())
            }
        }
        "pomo_start" => {
            let res = run_cmd_timeout(&[&pomo_str, "status"], 5.0, None).ok();
            let out = res.map(|r| r.stdout.trim().to_string()).unwrap_or_default();
            if out.is_empty() || out.contains('⏸') {
                let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "pomo-toggle"], 8.0, None);
            }
            Ok("Pomodoro en marcha.".to_string())
        }
        "pomo_pause" => {
            let res = run_cmd_timeout(&[&pomo_str, "status"], 5.0, None).ok();
            let out = res.map(|r| r.stdout.trim().to_string()).unwrap_or_default();
            if !out.is_empty() && !out.contains('⏸') {
                let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "pomo-toggle"], 8.0, None);
            }
            Ok("Pomodoro en pausa.".to_string())
        }
        "pomo_skip" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "pomo-skip"], 8.0, None);
            Ok("Salté a la siguiente fase del Pomodoro.".to_string())
        }
        "pomo_reset" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "pomo-reset"], 8.0, None);
            Ok("Pomodoro reiniciado.".to_string())
        }
        a @ ("reading_on" | "reading_off" | "reading_toggle" | "reading_status") => {
            let sub = a.split_once('_').map(|x| x.1).unwrap_or("toggle");
            let res = run_cmd_timeout(&["/bin/bash", &reading_str, sub], 8.0, None)?;
            let state = res
                .stdout
                .lines()
                .last()
                .map(|s| s.trim().to_uppercase())
                .unwrap_or_default();
            if sub != "status" {
                let _ = run_cmd_timeout(
                    &["osascript", "-e", "tell application id \"tracesOf.Uebersicht\" to refresh"],
                    4.0,
                    None,
                );
            }
            match state.as_str() {
                "ON" => Ok(if sub == "status" {
                    "El modo lectura está activado.".to_string()
                } else {
                    "Modo lectura activado.".to_string()
                }),
                "OFF" => Ok(if sub == "status" {
                    "El modo lectura está desactivado.".to_string()
                } else {
                    "Modo lectura desactivado.".to_string()
                }),
                _ => Ok("Actualicé el modo lectura.".to_string()),
            }
        }
        a @ ("lock_on" | "lock_off" | "lock_toggle" | "lock_status") => {
            let sub = a.split_once('_').map(|x| x.1).unwrap_or("toggle");
            if sub == "toggle" {
                let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "lock-toggle"], 8.0, None);
            } else if sub == "on" || sub == "off" {
                let _ = run_cmd_timeout(&[&lock_str, sub], 8.0, None);
                let _ = run_cmd_timeout(
                    &["osascript", "-e", "tell application id \"tracesOf.Uebersicht\" to refresh"],
                    4.0,
                    None,
                );
            }
            let res = run_cmd_timeout(&[&lock_str, "status"], 5.0, None).ok();
            let active = res
                .and_then(|r| serde_json::from_str::<Value>(&r.stdout).ok())
                .and_then(|v| v.get("active").and_then(|b| b.as_bool()));
            match active {
                Some(true) => Ok(if sub == "status" {
                    "El modo lock de redes está activo.".to_string()
                } else {
                    "Modo lock activado, redes bloqueadas.".to_string()
                }),
                Some(false) => Ok(if sub == "status" {
                    "El modo lock de redes está apagado.".to_string()
                } else {
                    "Modo lock desactivado.".to_string()
                }),
                None => Ok("Actualicé el modo lock.".to_string()),
            }
        }
        "volume_set" => {
            let lvl = p_i64("level", 50).clamp(0, 100);
            let script = format!("set volume output volume {}", lvl);
            let _ = run_cmd_timeout(&["osascript", "-e", &script], 5.0, None);
            Ok(format!("Volumen al {} por ciento.", lvl))
        }
        a @ ("volume_up" | "volume_down") => {
            let (cur, _) = get_volume();
            let delta = p_i64("delta", 15);
            let nxt = if a == "volume_up" {
                (cur + delta).min(100)
            } else {
                (cur - delta).max(0)
            };
            let script = format!(
                "set volume without output muted\nset volume output volume {}",
                nxt
            );
            let _ = run_cmd_timeout(&["osascript", "-e", &script], 5.0, None);
            Ok(format!("Volumen al {} por ciento.", nxt))
        }
        "volume_mute" => {
            let _ = run_cmd_timeout(&["osascript", "-e", "set volume with output muted"], 5.0, None);
            Ok("Audio silenciado.".to_string())
        }
        "volume_unmute" => {
            let _ = run_cmd_timeout(&["osascript", "-e", "set volume without output muted"], 5.0, None);
            Ok("Sonido reactivado.".to_string())
        }
        "volume_status" => {
            let (cur, muted) = get_volume();
            if muted {
                Ok(format!("El audio está silenciado, con nivel en {} por ciento.", cur))
            } else {
                Ok(format!("El volumen está al {} por ciento.", cur))
            }
        }
        "yt_toggle" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "yt-toggle"], 8.0, None);
            Ok("Listo con la reproducción.".to_string())
        }
        "yt_stop" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "yt-stop"], 8.0, None);
            Ok("Música detenida.".to_string())
        }
        "yt_next" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "yt-next"], 8.0, None);
            Ok("Siguiente canción.".to_string())
        }
        "yt_prev" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "yt-prev"], 8.0, None);
            Ok("Canción anterior.".to_string())
        }
        "yt_play_query" => {
            let query = p_str("query");
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "yt-ensure"], 10.0, None);
            let base = cfg.yt_daemon_url.trim_end_matches('/');
            let payload = match http_post_json(&format!("{}/api/search", base), &json!({"query": query}), 22) {
                Some(v) => v,
                None => return Ok("No pude conectar con el reproductor de YouTube.".to_string()),
            };
            let mode = payload.get("mode").and_then(|v| v.as_str()).unwrap_or("");
            if mode == "play" || mode == "playlist" {
                return Ok(format!("Reproduciendo {}.", query));
            }
            if let Some(top) = payload
                .get("results")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
            {
                let play_body = json!({
                    "id": top.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                    "url": top.get("url").and_then(|v| v.as_str()).unwrap_or(""),
                    "title": top.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                    "channel": top.get("channel").and_then(|v| v.as_str()).unwrap_or(""),
                    "duration": top.get("duration").cloned().unwrap_or(json!(0)),
                });
                if http_post_json(&format!("{}/api/play", base), &play_body, 10).is_none() {
                    return Ok("Encontré la canción, pero no pude iniciar la reproducción en YouTube.".to_string());
                }
                let title = top.get("title").and_then(|v| v.as_str()).unwrap_or(&query);
                return Ok(format!("Reproduciendo {}.", title));
            }
            Ok(format!("No encontré resultados en YouTube para {}.", query))
        }
        "wallpaper_next" => {
            let _ = run_cmd_timeout(&["/bin/bash", &wp_str], 15.0, None);
            Ok("Cambié el fondo y recargué la paleta de colores.".to_string())
        }
        "audio_eq_toggle" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "audio-eq-toggle"], 8.0, None);
            Ok("Cambié el estado del ecualizador.".to_string())
        }
        "audio_eq_preset" => {
            let preset = {
                let s = p_str("preset");
                if s.is_empty() { "Standard".to_string() } else { s }
            };
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "audio-eq-preset", &preset], 8.0, None);
            Ok(format!("Ecualizador en modo {}.", preset))
        }
        "audio_mic_toggle" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "audio-toggle-mic"], 8.0, None);
            Ok("Cambié el bloqueo del micrófono.".to_string())
        }
        "audio_find_buds" => {
            let side = {
                let s = p_str("side");
                if s.is_empty() { "both".to_string() } else { s }
            };
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "audio-find-buds", &side], 8.0, None);
            if side == "stop" {
                Ok("Detuve el sonido de búsqueda de audífonos.".to_string())
            } else {
                Ok("Emitiendo sonido para encontrar tus audífonos.".to_string())
            }
        }
        "aerospace_workspace" => {
            let n = p_i64("n", 1);
            let ns = n.to_string();
            let _ = run_cmd_timeout(&["aerospace", "workspace", &ns], 4.0, None);
            Ok(format!("Listo, workspace {}.", n))
        }
        a @ ("bt_connect" | "bt_disconnect") => {
            let res = run_cmd_timeout(&["/opt/homebrew/bin/blueutil", "--paired", "--format", "json"], 6.0, None)?;
            let paired: Vec<Value> = serde_json::from_str::<Value>(&res.stdout)
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            let cands: Vec<&Value> = paired
                .iter()
                .filter(|d| d.get("address").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false))
                .collect();
            let q = fold_text(&p_str("name"));
            let kw = Regex::new(r"(?:buds|airpods|audifonos|headphones|freebuds|galaxy)").unwrap();
            let mut target: Option<&Value> = None;

            if !q.is_empty() {
                target = cands.iter().copied().find(|d| {
                    let nm = fold_text(d.get("name").and_then(|v| v.as_str()).unwrap_or(""));
                    nm.contains(&q)
                });
            } else {
                let learned_bt = resolve_l0_preferences(cfg).default_bt.unwrap_or_default();
                let def = if !cfg.default_bt_device.trim().is_empty() {
                    fold_text(&cfg.default_bt_device)
                } else {
                    fold_text(&learned_bt)
                };
                if !def.is_empty() {
                    target = cands.iter().copied().find(|d| {
                        let nm = fold_text(d.get("name").and_then(|v| v.as_str()).unwrap_or(""));
                        nm.contains(&def)
                    });
                }
                if target.is_none() && a == "bt_disconnect" {
                    target = cands.iter().copied().find(|d| {
                        d.get("connected").and_then(|v| v.as_bool()).unwrap_or(false)
                            && kw.is_match(&fold_text(d.get("name").and_then(|v| v.as_str()).unwrap_or("")))
                    });
                    if target.is_none() {
                        target = cands
                            .iter()
                            .copied()
                            .find(|d| d.get("connected").and_then(|v| v.as_bool()).unwrap_or(false));
                    }
                }
                if target.is_none() {
                    target = cands.iter().copied().find(|d| {
                        kw.is_match(&fold_text(d.get("name").and_then(|v| v.as_str()).unwrap_or("")))
                    });
                }
            }

            let dev = match target {
                Some(d) => d,
                None => return Ok("No encontré esos audífonos entre tus dispositivos emparejados.".to_string()),
            };
            let addr = dev.get("address").and_then(|v| v.as_str()).unwrap_or("");
            let dev_name = dev.get("name").and_then(|v| v.as_str()).unwrap_or(addr);
            if a == "bt_connect" {
                let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "audio-bt-connect", addr, dev_name], 12.0, None);
                Ok(format!("Conectando tus {}.", dev_name))
            } else {
                let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "audio-bt-disconnect", addr], 12.0, None);
                Ok(format!("Desconecté {}.", dev_name))
            }
        }
        "open_daily_note" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "open-daily-note"], 8.0, None);
            Ok("Abriendo tu nota diaria de hoy.".to_string())
        }
        "open_calendar" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "open-notion-cal"], 8.0, None);
            Ok("Abriendo tu calendario.".to_string())
        }
        "open_kandly" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "kandly-open-web"], 8.0, None);
            Ok("Abriendo Kandly.".to_string())
        }
        "open_geometry" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "open-geometry-nvim"], 8.0, None);
            Ok("Abriendo Geometría y Física.".to_string())
        }
        "open_piano" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "open-piano"], 8.0, None);
            Ok("Abriendo Piano Studio.".to_string())
        }
        "kandly_unload" => {
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "kandly-unload-models"], 8.0, None);
            Ok("Listo, descargué los modelos locales de Kandly para liberar memoria.".to_string())
        }
        "memory_add" => {
            let mem_text = p_str("text").trim().to_string();
            let cat_opt = p_str("category");
            let (_, superseded) = add_memory(
                cfg,
                AddMemoryOpts {
                    content: &mem_text,
                    category: if cat_opt.is_empty() { None } else { Some(cat_opt.as_str()) },
                    key: None,
                    tags: None,
                    importance: None,
                    expires_at: None,
                    source: "user",
                },
            )?;
            if superseded {
                Ok("Listo, actualicé esa preferencia en mi memoria.".to_string())
            } else {
                Ok("Listo, lo guardé en mi memoria.".to_string())
            }
        }
        "memory_query" => {
            let q = p_str("query").trim().to_string();
            let items = if q.is_empty() {
                list_memories(cfg, None, 6)
            } else {
                search_memories(cfg, &q, 5)
            };
            if items.is_empty() {
                if q.is_empty() {
                    Ok("Todavía no tengo recuerdos guardados en mi memoria.".to_string())
                } else {
                    Ok(format!("No encontré nada en mi memoria sobre {}.", q))
                }
            } else {
                let summary: Vec<String> = items.iter().take(4).map(|m| m.content.clone()).collect();
                if q.is_empty() {
                    Ok(format!("Esto es lo principal que recuerdo: {}.", summary.join(". ")))
                } else {
                    Ok(format!("Sobre {}, recuerdo esto: {}.", q, summary.join(". ")))
                }
            }
        }
        "memory_forget" => {
            let q = p_str("query").trim().to_string();
            let removed = forget_memory(cfg, &q)?;
            if removed.is_empty() {
                Ok(format!("No encontré nada en mi memoria relacionado con {}.", q))
            } else {
                Ok(format!("Listo, borré de mi memoria: {}.", removed[0].content))
            }
        }
        "routine" => {
            let name = p_str("name");
            let focus_path = resolve_opt_path(&cfg.focus_mode_path, default_focus_mode_path);
            let deferred_path = resolve_opt_path(&cfg.whatsapp_deferred_path, default_deferred_path);

            let mut steps = cfg
                .routines
                .as_ref()
                .and_then(|m| m.get(&name))
                .cloned()
                .unwrap_or_else(|| default_routine(&name));

            // Apply learned preferences from Ada's memory to Level 0 routines!
            if name == "estudio" {
                set_focus_mode(&focus_path, true);
                let prefs = resolve_l0_preferences(cfg);
                for st in &mut steps {
                    if st.action == "yt_play_query" {
                        if let Some(ref learned_music) = prefs.study_music {
                            st.params.insert("query".to_string(), json!(learned_music));
                        }
                    } else if st.action == "audio_eq_preset" {
                        if let Some(ref learned_eq) = prefs.study_eq {
                            st.params.insert("preset".to_string(), json!(learned_eq));
                        }
                    }
                }
            } else if name == "descanso" {
                set_focus_mode(&focus_path, false);
            }

            let mut failures = 0usize;
            for step in steps {
                let sub_intent = LocalIntent {
                    action: step.action,
                    params: step.params,
                };
                if execute_level0(&sub_intent, cfg, session_path).is_err() {
                    failures += 1;
                }
            }
            let _ = run_cmd_timeout(
                &["osascript", "-e", "tell application id \"tracesOf.Uebersicht\" to refresh"],
                4.0,
                None,
            );
            let mut msg = match name.as_str() {
                "estudio" => "Modo estudio listo: lectura, bloqueo de redes, Pomodoro, ecualizador y tu música para estudiar.".to_string(),
                "descanso" => {
                    let mut base = "Modo descanso: pausé el Pomodoro, quité el bloqueo y el modo lectura, y detuve la música.".to_string();
                    let deferred = take_deferred_wa_entries(&deferred_path);
                    let sum = format_deferred_summary(&deferred);
                    if !sum.is_empty() {
                        base.push(' ');
                        base.push_str(&sum);
                    }
                    base
                }
                other => format!("Rutina {} lista.", other),
            };
            if failures > 0 {
                msg.push_str(" Algunos pasos fallaron.");
            }
            Ok(msg)
        }
        "health_check" => {
            let mut issues: Vec<String> = Vec::new();
            let mut info: Vec<&str> = Vec::new();
            let kandly_ok = port_open(8765);
            let yt_ok = port_open(8767);
            if !kandly_ok && !yt_ok {
                info.push("Kandly y el reproductor están apagados.");
            } else if !kandly_ok {
                info.push("Kandly está apagado.");
            } else if !yt_ok {
                info.push("El reproductor está apagado.");
            }

            let ub_ok = matches!(
                run_cmd_timeout(&["pgrep", "-f", r"bersicht\.app/Contents/MacOS"], 4.0, None),
                Ok(r) if r.status == 0
            );
            if !ub_ok {
                issues.push("Übersicht no está corriendo".to_string());
            }

            let bh_ok = matches!(
                run_cmd_timeout(&["SwitchAudioSource", "-a", "-t", "output"], 4.0, None),
                Ok(r) if r.status == 0 && r.stdout.to_lowercase().contains("blackhole")
            );
            if !bh_ok {
                issues.push("no encuentro BlackHole".to_string());
            }

            let srv_ok = matches!(
                run_cmd_timeout(&[cfg.agy_bin.as_str(), "server", "status"], 6.0, None),
                Ok(r) if r.status == 0 && r.stdout.contains("Status: running")
            );
            if !srv_ok {
                issues.push("el servidor de Antigravity está caído".to_string());
            }

            let mut mem_free: Option<i64> = None;
            if let Ok(mp) = run_cmd_timeout(&["memory_pressure", "-Q"], 4.0, None) {
                let rx = Regex::new(r"(\d+)%").unwrap();
                if let Some(c) = rx.captures(&mp.stdout) {
                    if let Ok(v) = c[1].parse::<i64>() {
                        mem_free = Some(v);
                        if v < 20 {
                            issues.push(format!("memoria libre baja, {} por ciento", v));
                        }
                    }
                }
            }

            let mut parts: Vec<String> = Vec::new();
            if issues.is_empty() {
                parts.push("Todo en orden.".to_string());
                if let Some(mf) = mem_free {
                    parts.push(format!("Tienes {} por ciento de memoria libre.", mf));
                }
            } else {
                parts.push(format!("Encontré detalles: {}.", issues.join(", ")));
                if let Some(mf) = mem_free {
                    if mf >= 20 {
                        parts.push(format!("Memoria libre al {} por ciento.", mf));
                    }
                }
            }
            for n in info {
                parts.push(n.to_string());
            }
            Ok(parts.join(" "))
        }
        "wa_fav_add" => {
            let name = p_str("name");
            let _ = wa_fav_cli("--fav-add", &name);
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "wa-refresh"], 5.0, None);
            Ok(format!(
                "Listo, agregué a {} a tus favoritos de WhatsApp. Te avisaré cuando te escriba.",
                name
            ))
        }
        "wa_fav_remove" => {
            let name = p_str("name");
            let resp = wa_fav_cli("--fav-remove", &name);
            let removed = resp.get("removed").and_then(|v| v.as_bool()).unwrap_or(false);
            if !removed {
                return Ok(format!("No encontré a {} en tus favoritos de WhatsApp.", name));
            }
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "wa-refresh"], 5.0, None);
            Ok(format!("Listo, quité a {} de tus favoritos de WhatsApp.", name))
        }
        "wa_fav_list" => {
            let fav_path = cfg
                .whatsapp_favorites_path
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(expand_path)
                .unwrap_or_else(default_favorites_path);
            let favs = load_wa_fav_config(&fav_path).favorites;
            if favs.is_empty() {
                Ok("Todavía no tienes contactos favoritos en WhatsApp. Puedes decir: avísame cuando me escriba tal persona, o marcar la estrella en el widget.".to_string())
            } else if favs.len() == 1 {
                Ok(format!("Te aviso cuando te escriba {} en WhatsApp.", favs[0]))
            } else {
                let joined = format!(
                    "{} y {}",
                    favs[..favs.len() - 1].join(", "),
                    favs[favs.len() - 1]
                );
                Ok(format!("Tus favoritos de WhatsApp son {}.", joined))
            }
        }
        "wa_unread" => {
            let data = fetch_wa_via_rust(cfg, 15, true);
            let status = data.get("status").and_then(|v| v.as_str()).unwrap_or("error");
            if status == "permission_denied" {
                return Ok("Todavía necesito permiso de acceso total al disco para Ada en Configuración del Sistema para leer WhatsApp.".to_string());
            }
            if status == "not_signed_in" {
                return Ok("Abre WhatsApp e inicia sesión para que pueda leer tus chats.".to_string());
            }
            if status != "ok" {
                return Ok("No pude leer tus mensajes de WhatsApp en este momento.".to_string());
            }
            let chats = data.get("chats").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let unread: Vec<&Value> = chats
                .iter()
                .filter(|c| c.get("unread").and_then(|v| v.as_i64()).unwrap_or(0) > 0)
                .collect();
            if unread.is_empty() {
                if let Some(top) = chats.first() {
                    let top_name = top.get("name").and_then(|v| v.as_str()).unwrap_or("alguien");
                    return Ok(format!(
                        "No tienes mensajes sin leer en WhatsApp. El chat más reciente es de {}.",
                        top_name
                    ));
                }
                return Ok("No tienes mensajes sin leer en WhatsApp.".to_string());
            }
            if unread.len() == 1 {
                let c = unread[0];
                let count = c.get("unread").and_then(|v| v.as_i64()).unwrap_or(1);
                let plural = if count == 1 {
                    "mensaje sin leer".to_string()
                } else {
                    format!("{} mensajes sin leer", count)
                };
                let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("tu contacto");
                let preview = c.get("preview").and_then(|v| v.as_str()).unwrap_or("").trim();
                let mut msg = format!("Tienes {} de {}.", plural, name);
                if !preview.is_empty() {
                    msg.push_str(&format!(" Dice: {}", preview));
                }
                return Ok(msg);
            }
            let names: Vec<&str> = unread
                .iter()
                .take(4)
                .map(|c| c.get("name").and_then(|v| v.as_str()).unwrap_or("un chat"))
                .collect();
            let total_u = data
                .get("unread_total")
                .and_then(|v| v.as_i64())
                .unwrap_or_else(|| {
                    unread
                        .iter()
                        .map(|c| c.get("unread").and_then(|v| v.as_i64()).unwrap_or(0))
                        .sum()
                });
            let names_str = format!(
                "{} y {}",
                names[..names.len() - 1].join(", "),
                names[names.len() - 1]
            );
            Ok(format!(
                "Tienes {} mensajes sin leer en WhatsApp, de {}.",
                total_u, names_str
            ))
        }
        "wa_deferred_summary" => {
            let deferred_path = resolve_opt_path(&cfg.whatsapp_deferred_path, default_deferred_path);
            let entries = take_deferred_wa_entries(&deferred_path);
            let sum = format_deferred_summary(&entries);
            if sum.is_empty() {
                Ok("No tienes mensajes pendientes acumulados de WhatsApp.".to_string())
            } else {
                Ok(sum)
            }
        }
        "wa_last_from" => {
            let name_q = p_str("name");
            let pending_path = resolve_opt_path(&cfg.whatsapp_pending_path, default_pending_path);
            let pending_alerts = load_pending_wa_alert(&pending_path, WA_PENDING_TTL_SECS);
            let target_f = fold_text(&name_q);
            let pending_hit = pending_alerts.iter().find(|a| {
                score_wa_candidate(&target_f, &a.name, &[], &a.phone, &a.jid) >= 60
            });

            match resolve_wa_contact(cfg, &name_q, true) {
                ContactLookup::Ambiguous(cands) => {
                    let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
                    save_pending_disambig(
                        &WaPendingDisambig {
                            action: "wa_last_from".to_string(),
                            message: String::new(),
                            channel: String::new(),
                            video: false,
                            candidates: cands.clone(),
                        },
                        &dis_path,
                    );
                    Ok(format_disambig_prompt(&cands))
                }
                ContactLookup::Found(cand, chat_opt) => {
                    if pending_hit.is_some() {
                        clear_pending_wa_alert(&pending_path);
                    }
                    let last_c_path = resolve_opt_path(&cfg.whatsapp_last_contact_path, default_last_contact_path);
                    save_last_wa_contact(
                        &WaLastContact {
                            name: cand.name.clone(),
                            jid: cand.jid.clone(),
                            phone: cand.phone.clone(),
                            avatar_path: cand.avatar_path.clone(),
                            avatar_data: cand.avatar_data.clone(),
                        },
                        &last_c_path,
                    );
                    // Prefer detailed thread via --chat if available, else cached chat JSON
                    let rich_chat = fetch_wa_chat_via_rust(cfg, &cand.name, 10)
                        .and_then(|v| v.get("chats").and_then(|a| a.as_array()).and_then(|a| a.first()).cloned())
                        .or(chat_opt);
                    if let Some(chat_val) = rich_chat {
                        let reply = extract_thread_reply_text(&chat_val, &cand.name);
                        return Ok(reply);
                    }
                    if let Some(a) = pending_hit {
                        clear_pending_wa_alert(&pending_path);
                        return Ok(format!("{} dice: {}", a.name, a.full_spoken_body()));
                    }
                    Ok(format!("No pude leer los mensajes recientes de {}.", cand.name))
                }
                ContactLookup::NotFound => {
                    if let Some(a) = pending_hit {
                        let last_c_path = resolve_opt_path(&cfg.whatsapp_last_contact_path, default_last_contact_path);
                        let ph = if !a.phone.is_empty() { a.phone.clone() } else { phone_from_jid(&a.jid) };
                        save_last_wa_contact(
                            &WaLastContact {
                                name: a.name.clone(),
                                jid: a.jid.clone(),
                                phone: ph,
                                avatar_path: String::new(),
                                avatar_data: String::new(),
                            },
                            &last_c_path,
                        );
                        let resp = format!("{} dice: {}", a.name, a.full_spoken_body());
                        clear_pending_wa_alert(&pending_path);
                        return Ok(resp);
                    }
                    let data = fetch_wa_via_rust(cfg, 10, false);
                    let status = data.get("status").and_then(|v| v.as_str()).unwrap_or("error");
                    if status == "permission_denied" {
                        return Ok("Todavía necesito permiso de acceso total al disco para Ada en Configuración del Sistema para leer WhatsApp.".to_string());
                    }
                    if status == "not_signed_in" {
                        return Ok("Abre WhatsApp e inicia sesión para que pueda leer tus chats.".to_string());
                    }
                    Ok(format!("No encontré un chat reciente con {} en WhatsApp.", name_q))
                }
            }
        }
        "wa_read_pending" => {
            let pending_path = resolve_opt_path(&cfg.whatsapp_pending_path, default_pending_path);
            let alerts = load_pending_wa_alert(&pending_path, WA_PENDING_TTL_SECS);
            clear_pending_wa_alert(&pending_path);
            if alerts.is_empty() {
                Ok("No tengo ningún mensaje reciente pendiente por leer.".to_string())
            } else if alerts.len() == 1 {
                let last_c_path = resolve_opt_path(&cfg.whatsapp_last_contact_path, default_last_contact_path);
                let ph = if !alerts[0].phone.is_empty() {
                    alerts[0].phone.clone()
                } else {
                    phone_from_jid(&alerts[0].jid)
                };
                save_last_wa_contact(
                    &WaLastContact {
                        name: alerts[0].name.clone(),
                        jid: alerts[0].jid.clone(),
                        phone: ph,
                        avatar_path: String::new(),
                        avatar_data: String::new(),
                    },
                    &last_c_path,
                );
                Ok(format!("{} dice: {}", alerts[0].name, alerts[0].full_spoken_body()))
            } else {
                let parts: Vec<String> = alerts
                    .iter()
                    .map(|a| format!("{} dice: {}", a.name, a.full_spoken_body()))
                    .collect();
                Ok(format!("{}.", parts.join(". ")))
            }
        }
        "wa_dismiss_pending" => {
            let pending_path = resolve_opt_path(&cfg.whatsapp_pending_path, default_pending_path);
            clear_pending_wa_alert(&pending_path);
            Ok("Entendido, no lo leo.".to_string())
        }
        "wa_send_draft" => {
            let name_q = p_str("name");
            let message = p_str("message").trim().to_string();
            if name_q.trim().is_empty() || message.is_empty() {
                return Ok("Necesito el nombre del contacto y el mensaje para enviarlo.".to_string());
            }
            match resolve_wa_contact(cfg, &name_q, false) {
                ContactLookup::Ambiguous(cands) => {
                    let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
                    save_pending_disambig(
                        &WaPendingDisambig {
                            action: "wa_send_draft".to_string(),
                            message,
                            channel: String::new(),
                            video: false,
                            candidates: cands.clone(),
                        },
                        &dis_path,
                    );
                    Ok(format_disambig_prompt(&cands))
                }
                ContactLookup::Found(cand, _) => {
                    let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
                    save_pending_wa_send(
                        &WaPendingSend {
                            name: cand.name.clone(),
                            jid: cand.jid,
                            phone: cand.phone,
                            message: message.clone(),
                            avatar_path: cand.avatar_path,
                            avatar_data: cand.avatar_data,
                        },
                        &send_path,
                    );
                    Ok(format!(
                        "¿Confirmas que quieres enviar a {} por WhatsApp: {}?",
                        cand.name, message
                    ))
                }
                ContactLookup::NotFound => {
                    Ok(format!("No encontré a {} entre tus chats recientes de WhatsApp.", name_q))
                }
            }
        }
        "wa_send_edit_replace" => {
            let new_msg = p_str("message").trim().to_string();
            let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
            let Some(mut draft) = load_pending_wa_send(&send_path, WA_PENDING_SEND_TTL_SECS) else {
                return Ok("No tengo ningún borrador pendiente por editar.".to_string());
            };
            draft.message = new_msg;
            save_pending_wa_send(&draft, &send_path);
            Ok(format!(
                "Actualizado. ¿Confirmas que quieres enviar a {} por WhatsApp: {}?",
                draft.name, draft.message
            ))
        }
        "wa_send_edit_append" => {
            let extra = p_str("extra").trim().to_string();
            let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
            let Some(mut draft) = load_pending_wa_send(&send_path, WA_PENDING_SEND_TTL_SECS) else {
                return Ok("No tengo ningún borrador pendiente por editar.".to_string());
            };
            if !extra.is_empty() {
                if !draft.message.ends_with(['.', ',', '!', '?']) {
                    draft.message.push(',');
                }
                draft.message.push(' ');
                draft.message.push_str(&extra);
            }
            save_pending_wa_send(&draft, &send_path);
            Ok(format!(
                "Actualizado. ¿Confirmas que quieres enviar a {} por WhatsApp: {}?",
                draft.name, draft.message
            ))
        }
        "wa_send_edit_recipient" => {
            let new_name = p_str("name");
            let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
            let Some(mut draft) = load_pending_wa_send(&send_path, WA_PENDING_SEND_TTL_SECS) else {
                return Ok("No tengo ningún borrador pendiente por editar.".to_string());
            };
            match resolve_wa_contact(cfg, &new_name, false) {
                ContactLookup::Found(cand, _) => {
                    draft.name = cand.name;
                    draft.jid = cand.jid;
                    draft.phone = cand.phone;
                    draft.avatar_path = cand.avatar_path;
                    draft.avatar_data = cand.avatar_data;
                    save_pending_wa_send(&draft, &send_path);
                    Ok(format!(
                        "Actualizado. ¿Confirmas que quieres enviar a {} por WhatsApp: {}?",
                        draft.name, draft.message
                    ))
                }
                ContactLookup::Ambiguous(cands) => {
                    let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
                    save_pending_disambig(
                        &WaPendingDisambig {
                            action: "wa_send_draft".to_string(),
                            message: draft.message,
                            channel: String::new(),
                            video: false,
                            candidates: cands.clone(),
                        },
                        &dis_path,
                    );
                    Ok(format_disambig_prompt(&cands))
                }
                ContactLookup::NotFound => Ok(format!("No encontré a {} entre tus chats recientes.", new_name)),
            }
        }
        "wa_reply_last" => {
            let message = p_str("message").trim().to_string();
            if message.is_empty() {
                return Ok("Dime qué mensaje quieres responder.".to_string());
            }
            let last_c_path = resolve_opt_path(&cfg.whatsapp_last_contact_path, default_last_contact_path);
            let mut contact = load_last_wa_contact(&last_c_path, WA_LAST_CONTACT_TTL_SECS);
            if contact.is_none() {
                let pending_path = resolve_opt_path(&cfg.whatsapp_pending_path, default_pending_path);
                let alerts = load_pending_wa_alert(&pending_path, WA_PENDING_TTL_SECS);
                if alerts.len() == 1 {
                    let ph = if !alerts[0].phone.is_empty() {
                        alerts[0].phone.clone()
                    } else {
                        phone_from_jid(&alerts[0].jid)
                    };
                    contact = Some(WaLastContact {
                        name: alerts[0].name.clone(),
                        jid: alerts[0].jid.clone(),
                        phone: ph,
                        avatar_path: String::new(),
                        avatar_data: String::new(),
                    });
                }
            }
            let c = match contact {
                Some(x) => x,
                None => return Ok("No sé a quién responderle; dime el nombre del contacto.".to_string()),
            };
            let (mut av_path, mut av_data) = (c.avatar_path, c.avatar_data);
            if av_path.is_empty() && av_data.is_empty() {
                (av_path, av_data) = lookup_cached_avatar(cfg, &c.jid, &c.name);
            }
            let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
            save_pending_wa_send(
                &WaPendingSend {
                    name: c.name.clone(),
                    jid: c.jid,
                    phone: c.phone,
                    message: message.clone(),
                    avatar_path: av_path,
                    avatar_data: av_data,
                },
                &send_path,
            );
            Ok(format!(
                "¿Confirmas que quieres enviar a {} por WhatsApp: {}?",
                c.name, message
            ))
        }
        "wa_send_confirm" => {
            let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
            let draft = match load_pending_wa_send(&send_path, WA_PENDING_SEND_TTL_SECS) {
                Some(d) => d,
                None => return Ok("No tengo ningún mensaje pendiente por enviar.".to_string()),
            };
            clear_pending_wa_send(&send_path);

            let norm_phone = normalize_wa_and_dial_phone(&draft.phone);
            let out = run_cmd_timeout(
                &[
                    "/bin/bash",
                    &actions_str,
                    "wa-send-message",
                    &norm_phone,
                    &draft.name,
                    &draft.message,
                ],
                15.0,
                None,
            );
            match out {
                Ok(res) => match res.status {
                    0 => Ok(format!("Listo, envié el mensaje a {} por WhatsApp.", draft.name)),
                    2 => Ok("Necesito permiso de Accesibilidad para Ada en Configuración del Sistema para enviar mensajes en WhatsApp.".to_string()),
                    _ => Ok("No pude enviar el mensaje por WhatsApp. Verifica que WhatsApp esté abierto.".to_string()),
                },
                Err(e) if e == "timeout" => Ok("WhatsApp tardó demasiado en responder al enviar el mensaje.".to_string()),
                Err(_) => Ok("No pude enviar el mensaje por WhatsApp. Verifica que WhatsApp esté abierto.".to_string()),
            }
        }
        "wa_send_cancel" => {
            let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
            clear_pending_wa_send(&send_path);
            Ok("Cancelado, no envié el mensaje.".to_string())
        }
        "wa_open" => {
            let name_q = p_str("name");
            let mut jid = String::new();
            let mut phone = String::new();
            let mut resolved_name = name_q.clone();
            if !name_q.is_empty() {
                match resolve_wa_contact(cfg, &name_q, false) {
                    ContactLookup::Ambiguous(cands) => {
                        let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
                        save_pending_disambig(
                            &WaPendingDisambig {
                                action: "wa_open".to_string(),
                                message: String::new(),
                                channel: String::new(),
                                video: false,
                                candidates: cands.clone(),
                            },
                            &dis_path,
                        );
                        return Ok(format_disambig_prompt(&cands));
                    }
                    ContactLookup::Found(cand, _) => {
                        resolved_name = cand.name;
                        jid = cand.jid;
                        phone = cand.phone;
                    }
                    ContactLookup::NotFound => {}
                }
            }
            let norm_phone = normalize_wa_and_dial_phone(&phone);
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "wa-open-chat", &jid, &norm_phone], 8.0, None);
            if !name_q.is_empty() {
                if !jid.is_empty() || !phone.is_empty() {
                    Ok(format!("Abriendo WhatsApp con {}.", resolved_name))
                } else {
                    Ok(format!(
                        "Abriendo WhatsApp. No encontré el chat de {} en recientes.",
                        name_q
                    ))
                }
            } else {
                Ok("Abriendo WhatsApp.".to_string())
            }
        }
        "call_draft" | "call_last" => {
            let mut name_q = p_str("name");
            let req_channel = {
                let s = p_str("channel");
                if s.is_empty() { "auto".to_string() } else { s }
            };
            let video = p.get("video").and_then(|v| v.as_bool()).unwrap_or(false);

            let mut resolved_cand: Option<WaContactCandidate> = None;
            if intent.action == "call_last" || name_q.trim().is_empty() {
                let last_c_path = resolve_opt_path(&cfg.whatsapp_last_contact_path, default_last_contact_path);
                if let Some(lc) = load_last_wa_contact(&last_c_path, WA_LAST_CONTACT_TTL_SECS) {
                    name_q = lc.name.clone();
                    resolved_cand = Some(WaContactCandidate {
                        name: lc.name,
                        jid: lc.jid,
                        phone: lc.phone,
                        avatar_path: lc.avatar_path,
                        avatar_data: lc.avatar_data,
                    });
                } else {
                    return Ok("No sé a quién llamar; dime el nombre o número del contacto.".to_string());
                }
            } else {
                // Check raw phone digits first
                let raw_digits: String = name_q.chars().filter(|c| c.is_ascii_digit()).collect();
                if raw_digits.len() >= 7 && name_q.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | ' ' | '(' | ')')) {
                    resolved_cand = Some(WaContactCandidate {
                        name: name_q.trim().to_string(),
                        jid: String::new(),
                        phone: raw_digits,
                        avatar_path: String::new(),
                        avatar_data: String::new(),
                    });
                } else {
                    match resolve_wa_contact(cfg, &name_q, false) {
                        ContactLookup::Ambiguous(cands) => {
                            let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
                            save_pending_disambig(
                                &WaPendingDisambig {
                                    action: "call_draft".to_string(),
                                    message: String::new(),
                                    channel: req_channel,
                                    video,
                                    candidates: cands.clone(),
                                },
                                &dis_path,
                            );
                            return Ok(format_disambig_prompt(&cands));
                        }
                        ContactLookup::Found(cand, _) => {
                            resolved_cand = Some(cand);
                        }
                        ContactLookup::NotFound => {
                            // Try memory phones and macOS Contacts
                            let prefs = resolve_l0_preferences(cfg);
                            let qf = fold_text(&name_q);
                            let eff = prefs
                                .contact_aliases
                                .get(&qf)
                                .and_then(|v| v.first())
                                .cloned()
                                .unwrap_or_else(|| name_q.clone());
                            let mem_phone = prefs
                                .contact_phones
                                .get(&qf)
                                .or_else(|| prefs.contact_phones.get(&fold_text(&eff)))
                                .or_else(|| {
                                    prefs.contact_aliases.get(&qf).and_then(|targets| {
                                        targets.iter().find_map(|t| prefs.contact_phones.get(&fold_text(t)))
                                    })
                                });
                            if let Some(ph) = mem_phone {
                                resolved_cand = Some(WaContactCandidate {
                                    name: eff,
                                    jid: String::new(),
                                    phone: ph.clone(),
                                    avatar_path: String::new(),
                                    avatar_data: String::new(),
                                });
                            } else if let Some((cname, cphone)) = lookup_macos_contacts_phone(&eff) {
                                resolved_cand = Some(WaContactCandidate {
                                    name: cname,
                                    jid: String::new(),
                                    phone: cphone,
                                    avatar_path: String::new(),
                                    avatar_data: String::new(),
                                });
                            }
                        }
                    }
                }
            }

            let cand = match resolved_cand {
                Some(c) => c,
                None => return Ok(format!("No encontré a {} entre tus contactos o chats recientes.", name_q)),
            };

            Ok(finalize_call_draft(cfg, cand, &req_channel, video))
        }
        "call_edit" => {
            let call_path = resolve_opt_path(&cfg.pending_call_path, default_pending_call_path);
            let Some(mut draft) = load_pending_call(&call_path, WA_PENDING_CALL_TTL_SECS) else {
                return Ok("No tengo ninguna llamada pendiente.".to_string());
            };
            let new_ch = p_str("channel");
            let new_vid = p.get("video").and_then(|v| v.as_bool()).unwrap_or(draft.video);
            if !new_ch.is_empty() {
                draft.channel = new_ch;
            }
            draft.video = new_vid;
            if draft.channel == "facetime_audio" && draft.video {
                draft.channel = "facetime".to_string();
            }
            if matches!(draft.channel.as_str(), "phone" | "facetime" | "facetime_audio") && draft.phone.is_empty() {
                return Ok(format!("No tengo el número de teléfono de {}; mejor puedo llamarlo por WhatsApp. ¿Confirmas?", draft.name));
            }
            save_pending_call(&draft, &call_path);
            Ok(format!("Actualizado. {}", format_call_confirmation(&draft)))
        }
        "call_confirm" => {
            let call_path = resolve_opt_path(&cfg.pending_call_path, default_pending_call_path);
            let Some(draft) = load_pending_call(&call_path, WA_PENDING_CALL_TTL_SECS) else {
                return Ok("No tengo ninguna llamada pendiente por confirmar.".to_string());
            };
            // Clear immediately to avoid duplicate dialing.
            clear_pending_call(&call_path);

            match draft.channel.as_str() {
                "phone" => {
                    let target = format_dial_target(&draft.phone);
                    if target.is_empty() {
                        return Ok(format!("No tengo un número válido para llamar a {}.", draft.name));
                    }
                    match run_cmd_timeout(&["/bin/bash", &actions_str, "call-phone", &target], 8.0, None) {
                        Ok(res) if res.status == 0 => Ok(format!("Llamando a {} por teléfono.", draft.name)),
                        _ => Ok(format!("No pude iniciar la llamada telefónica a {}.", draft.name)),
                    }
                }
                "facetime" | "facetime_audio" => {
                    let mode = if draft.channel == "facetime" || draft.video { "video" } else { "audio" };
                    let target = format_dial_target(&draft.phone);
                    if target.is_empty() {
                        return Ok(format!("No tengo un número válido para llamar a {} por FaceTime.", draft.name));
                    }
                    match run_cmd_timeout(&["/bin/bash", &actions_str, "call-facetime", &target, mode], 8.0, None) {
                        Ok(res) if res.status == 0 => {
                            if mode == "video" {
                                Ok(format!("Iniciando videollamada por FaceTime con {}.", draft.name))
                            } else {
                                Ok(format!("Llamando a {} por FaceTime audio.", draft.name))
                            }
                        }
                        _ => Ok(format!("No pude iniciar la llamada por FaceTime con {}.", draft.name)),
                    }
                }
                "whatsapp" => {
                    let mode = if draft.video { "video" } else { "audio" };
                    let norm_phone = normalize_wa_and_dial_phone(&draft.phone);
                    let out = run_cmd_timeout(
                        &["/bin/bash", &actions_str, "call-whatsapp", &norm_phone, &draft.name, mode],
                        15.0,
                        None,
                    );
                    match out {
                        Ok(res) => match res.status {
                            0 => {
                                if draft.video {
                                    Ok(format!("Iniciando videollamada con {} en WhatsApp.", draft.name))
                                } else {
                                    Ok(format!("Llamando a {} por WhatsApp.", draft.name))
                                }
                            }
                            2 => Ok("Necesito permiso de Accesibilidad para Ada en Configuración del Sistema para iniciar llamadas en WhatsApp.".to_string()),
                            3 => Ok(format!("Abrí el chat con {} en WhatsApp, pero no pude ubicar el botón de llamada con seguridad; puedes pulsar llamar en pantalla.", draft.name)),
                            _ => Ok(format!("No pude iniciar la llamada con {} en WhatsApp. Verifica que WhatsApp esté abierto.", draft.name)),
                        },
                        Err(e) if e == "timeout" => Ok(format!("Abrí WhatsApp, pero tardó demasiado en responder al iniciar la llamada con {}.", draft.name)),
                        Err(_) => Ok("No pude iniciar la llamada en WhatsApp.".to_string()),
                    }
                }
                _ => Ok("Canal de llamada no soportado.".to_string()),
            }
        }
        "call_cancel" => {
            let call_path = resolve_opt_path(&cfg.pending_call_path, default_pending_call_path);
            clear_pending_call(&call_path);
            Ok("Cancelado, no hice la llamada.".to_string())
        }
        "disambig_cancel" => {
            let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
            clear_pending_disambig(&dis_path);
            Ok("Entendido, cancelado.".to_string())
        }
        "disambig_select" => {
            let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
            let Some(dis) = load_pending_disambig(&dis_path, WA_PENDING_DISAMBIG_TTL_SECS) else {
                return Ok("No tengo ninguna selección pendiente.".to_string());
            };
            clear_pending_disambig(&dis_path);
            let idx = p_i64("index", 0) as usize;
            let Some(chosen) = dis.candidates.get(idx) else {
                return Ok("Esa opción no es válida.".to_string());
            };
            match dis.action.as_str() {
                "wa_send_draft" => {
                    let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
                    save_pending_wa_send(
                        &WaPendingSend {
                            name: chosen.name.clone(),
                            jid: chosen.jid.clone(),
                            phone: chosen.phone.clone(),
                            message: dis.message.clone(),
                            avatar_path: chosen.avatar_path.clone(),
                            avatar_data: chosen.avatar_data.clone(),
                        },
                        &send_path,
                    );
                    Ok(format!(
                        "¿Confirmas que quieres enviar a {} por WhatsApp: {}?",
                        chosen.name, dis.message
                    ))
                }
                "call_draft" => {
                    Ok(finalize_call_draft(cfg, chosen.clone(), &dis.channel, dis.video))
                }
                "wa_open" => {
                    let norm_phone = normalize_wa_and_dial_phone(&chosen.phone);
                    let _ = run_cmd_timeout(
                        &["/bin/bash", &actions_str, "wa-open-chat", &chosen.jid, &norm_phone],
                        8.0,
                        None,
                    );
                    Ok(format!("Abriendo WhatsApp con {}.", chosen.name))
                }
                "wa_last_from" => {
                    let last_c_path = resolve_opt_path(&cfg.whatsapp_last_contact_path, default_last_contact_path);
                    save_last_wa_contact(
                        &WaLastContact {
                            name: chosen.name.clone(),
                            jid: chosen.jid.clone(),
                            phone: chosen.phone.clone(),
                            avatar_path: chosen.avatar_path.clone(),
                            avatar_data: chosen.avatar_data.clone(),
                        },
                        &last_c_path,
                    );
                    let lookup_key = if !chosen.jid.is_empty() {
                        chosen.jid.as_str()
                    } else {
                        chosen.name.as_str()
                    };
                    let rich_chat = fetch_wa_chat_via_rust(cfg, lookup_key, 10)
                        .and_then(|v| v.get("chats").and_then(|a| a.as_array()).and_then(|a| a.first()).cloned())
                        .or_else(|| {
                            let data = fetch_wa_via_rust(cfg, 50, false);
                            data.get("chats").and_then(|v| v.as_array()).and_then(|arr| {
                                arr.iter()
                                    .find(|c| {
                                        (!chosen.jid.is_empty()
                                            && c.get("jid").and_then(|x| x.as_str()) == Some(chosen.jid.as_str()))
                                            || fold_text(c.get("name").and_then(|x| x.as_str()).unwrap_or(""))
                                                == fold_text(&chosen.name)
                                    })
                                    .cloned()
                            })
                        });
                    if let Some(chat_val) = rich_chat {
                        Ok(extract_thread_reply_text(&chat_val, &chosen.name))
                    } else {
                        Ok(format!("No pude leer los mensajes recientes de {}.", chosen.name))
                    }
                }
                _ => Ok("Listo.".to_string()),
            }
        }
        _ => Ok("Listo.".to_string()),
    }
}

// ── Level 1 & Level 2 Antigravity Bridge ─────────────────────────────────────

pub fn parse_agy_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if v.is_object() {
            return Some(v);
        }
    }
    for line in trimmed.lines().rev() {
        let ln = line.trim();
        if ln.starts_with('{') && ln.ends_with('}') {
            if let Ok(v) = serde_json::from_str::<Value>(ln) {
                if v.is_object() {
                    return Some(v);
                }
            }
        }
    }
    None
}

pub fn match_any_l0_intent(cleaned: &str, cfg: &AdaConfig) -> Option<LocalIntent> {
    let dis_path = resolve_opt_path(&cfg.pending_disambig_path, default_pending_disambig_path);
    if let Some(dis) = load_pending_disambig(&dis_path, WA_PENDING_DISAMBIG_TTL_SECS) {
        let names: Vec<String> = dis.candidates.iter().map(|c| c.name.clone()).collect();
        if let Some(intent) = match_pending_disambig_reply(cleaned, &names) {
            return Some(intent);
        }
    }
    let call_path = resolve_opt_path(&cfg.pending_call_path, default_pending_call_path);
    let has_pending_call = load_pending_call(&call_path, WA_PENDING_CALL_TTL_SECS).is_some();
    if let Some(intent) = match_pending_call_reply(cleaned, has_pending_call) {
        return Some(intent);
    }
    let send_path = resolve_opt_path(&cfg.whatsapp_pending_send_path, default_pending_send_path);
    let has_pending_send = load_pending_wa_send(&send_path, WA_PENDING_SEND_TTL_SECS).is_some();
    if let Some(intent) = match_pending_send_reply(cleaned, has_pending_send) {
        return Some(intent);
    }
    let pending_path = resolve_opt_path(&cfg.whatsapp_pending_path, default_pending_path);
    let has_pending = !load_pending_wa_alert(&pending_path, WA_PENDING_TTL_SECS).is_empty();
    if let Some(intent) = match_pending_wa_reply(cleaned, has_pending) {
        return Some(intent);
    }
    match_level0(cleaned)
}

pub fn invoke_agy(
    prompt: &str,
    tier: i64,
    model: &str,
    cfg: &AdaConfig,
    conversation_id: Option<&str>,
    use_agent: bool,
) -> (bool, Option<Value>, String) {
    let timeout_sec = if tier == 2 {
        cfg.level2_timeout_seconds
    } else {
        cfg.level1_timeout_seconds
    };
    let (ctx, _) = build_context_prefix_full(cfg, prompt, conversation_id.is_none(), 0);
    let voice_prompt = format!("[ADA_VOICE] {}{}", ctx, prompt);
    let timeout_flag = format!("{}s", timeout_sec);

    let mut args: Vec<&str> = vec![cfg.agy_bin.as_str(), "-p", &voice_prompt, "--model", model];
    if cfg.skip_permissions {
        args.push("--dangerously-skip-permissions");
    } else {
        args.push("--mode");
        args.push("auto");
    }
    args.extend(["--output-format", "json", "--print-timeout", &timeout_flag]);
    let agent_name = cfg.agent.trim();
    if use_agent && !agent_name.is_empty() {
        args.push("--agent");
        args.push(agent_name);
    }
    if let Some(cid) = conversation_id {
        if !cid.is_empty() {
            args.push("--resume");
            args.push(cid);
        }
    }

    let home = home_dir();
    let res = match run_cmd_timeout(&args, (timeout_sec + 15) as f64, Some(&home)) {
        Ok(r) => r,
        Err(e) if e == "timeout" => {
            return (
                false,
                None,
                "Se agotó el tiempo esperando respuesta de Antigravity.".to_string(),
            );
        }
        Err(e) => {
            return (false, None, format!("Error al ejecutar Antigravity: {}", e));
        }
    };

    let parsed = parse_agy_json(&res.stdout);
    if res.status == 0 {
        if let Some(ref d) = parsed {
            let status_err = d
                .get("status")
                .and_then(|v| v.as_str())
                .map(|s| s.eq_ignore_ascii_case("ERROR"))
                .unwrap_or(false);
            let has_err = d.get("error").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false);
            if d.get("response").is_some() && !status_err && !has_err {
                return (true, parsed, String::new());
            }
        }
    }

    let json_err = parsed
        .as_ref()
        .and_then(|d| d.get("error"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let err = if !json_err.is_empty() {
        json_err
    } else if !res.stderr.trim().is_empty() {
        res.stderr.trim().to_string()
    } else if !res.stdout.trim().is_empty() {
        res.stdout.trim().to_string()
    } else {
        format!("agy terminó con código {}", res.status)
    };
    (false, parsed, err)
}

pub fn route_query(
    raw_query: &str,
    force_deep: bool,
    force_tier: Option<i64>,
    new_session: bool,
    escalate_last: bool,
    cfg: &AdaConfig,
    session_path: &Path,
) -> Value {
    let t0 = Instant::now();
    let session = if new_session {
        trigger_async_consolidation(cfg);
        clear_session(session_path);
        json!({})
    } else {
        let (s, expired) = load_session_with_expiry(session_path, cfg.session_ttl_seconds);
        if expired {
            trigger_async_consolidation(cfg);
        }
        s
    };

    let mut cleaned = strip_wake_word(raw_query);

    if new_session && cleaned.is_empty() && !escalate_last {
        return json!({
            "ok": true,
            "tier": 0,
            "model": "local",
            "action": "session_reset",
            "conversation_id": Value::Null,
            "display_text": "Conversación reiniciada.",
            "spoken_text": "Conversación reiniciada.",
            "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
        });
    }

    let mut eff_deep = force_deep;
    if escalate_last {
        eff_deep = true;
        if cleaned.is_empty() {
            let last_p = session
                .get("last_prompt")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            cleaned = if !last_p.is_empty() {
                format!("Profundiza y verifica con máximo detalle mi petición anterior: {}", last_p)
            } else {
                "Profundiza en nuestra conversación actual con mayor detalle.".to_string()
            };
        }
    }

    if cleaned.is_empty() {
        return json!({
            "ok": false,
            "tier": 0,
            "model": "local",
            "conversation_id": session.get("conversation_id").cloned().unwrap_or(Value::Null),
            "display_text": "No escuché ninguna instrucción.",
            "spoken_text": "No escuché ninguna instrucción.",
            "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
            "error": "empty_query",
        });
    }

    let (is_deep, deep_prompt) = detect_level2(&cleaned, eff_deep || force_tier == Some(2));

    // Level 0 Fast-Path
    if !is_deep && force_tier != Some(1) && force_tier != Some(2) {
        if let Some(local_intent) = match_any_l0_intent(&cleaned, cfg) {
            match execute_level0(&local_intent, cfg, session_path) {
                Ok(reply) => {
                    if !matches!(
                        local_intent.action.as_str(),
                        "time_now" | "date_now" | "battery_status" | "greeting"
                    ) {
                        record_l0_action(cfg, &local_intent.action, &reply);
                    }
                    let spoken = sanitize_for_speech(&reply, cfg.max_spoken_chars);
                    let conv_val = if local_intent.action == "session_reset" {
                        Value::Null
                    } else {
                        session.get("conversation_id").cloned().unwrap_or(Value::Null)
                    };
                    return json!({
                        "ok": true,
                        "tier": 0,
                        "model": "local",
                        "action": local_intent.action,
                        "conversation_id": conv_val,
                        "display_text": reply,
                        "spoken_text": spoken,
                        "contact_card": build_active_contact_card(cfg).unwrap_or(Value::Null),
                        "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
                    });
                }
                Err(err) => {
                    let is_to = err == "timeout";
                    let msg = if is_to {
                        "El comando local tardó demasiado en responder.".to_string()
                    } else {
                        format!("No pude ejecutar el comando local ({}).", err)
                    };
                    let sp = if is_to {
                        msg.clone()
                    } else {
                        "No pude ejecutar ese comando en el Mac.".to_string()
                    };
                    return json!({
                        "ok": false,
                        "tier": 0,
                        "model": "local",
                        "action": local_intent.action,
                        "conversation_id": session.get("conversation_id").cloned().unwrap_or(Value::Null),
                        "display_text": msg,
                        "spoken_text": sp,
                        "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
                        "error": if is_to { "local_timeout".to_string() } else { err },
                    });
                }
            }
        }
    }

    // Level 1 / Level 2 via agy
    let tier = if is_deep || force_tier == Some(2) { 2 } else { 1 };
    let prompt_to_send = if tier == 2 { deep_prompt } else { cleaned };
    let primary_model = if tier == 2 {
        cfg.level2_model.clone()
    } else {
        cfg.level1_model.clone()
    };
    let mut conv_id: Option<String> = if new_session {
        None
    } else {
        session
            .get("conversation_id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    };
    let mut use_agent = true;

    let (mut ok, mut data, mut err) = invoke_agy(
        &prompt_to_send,
        tier,
        &primary_model,
        cfg,
        conv_id.as_deref(),
        use_agent,
    );

    let err_low = err.to_lowercase();
    let is_registry_err = err_low.contains("not found in registry")
        || err_low.contains("failed to construct executor")
        || err_low.contains("unknown component");

    if !ok && conv_id.is_some() && !is_registry_err {
        if err_low.contains("not found") || err_low.contains("resume") || err_low.contains("conversation") {
            clear_session(session_path);
            conv_id = None;
            (ok, data, err) =
                invoke_agy(&prompt_to_send, tier, &primary_model, cfg, None, use_agent);
        }
    }

    let retry_low = err.to_lowercase();
    let retry_is_registry = retry_low.contains("not found in registry")
        || retry_low.contains("failed to construct executor")
        || retry_low.contains("unknown component");
    if !ok && (retry_low.contains("agent") || retry_is_registry) {
        use_agent = false;
        (ok, data, err) = invoke_agy(
            &prompt_to_send,
            tier,
            &primary_model,
            cfg,
            conv_id.as_deref(),
            use_agent,
        );
    }

    let mut used_model = primary_model.clone();
    if !ok && tier == 2 {
        let fb = cfg.level2_fallback_model.trim();
        if !fb.is_empty() && fb != primary_model {
            used_model = fb.to_string();
            (ok, data, err) = invoke_agy(
                &prompt_to_send,
                tier,
                &used_model,
                cfg,
                conv_id.as_deref(),
                use_agent,
            );
            if !ok && conv_id.is_some() {
                let low = err.to_lowercase();
                if low.contains("not found") || low.contains("resume") || low.contains("conversation") {
                    clear_session(session_path);
                    conv_id = None;
                    (ok, data, err) =
                        invoke_agy(&prompt_to_send, tier, &used_model, cfg, None, use_agent);
                }
            }
        }
    }

    if !ok {
        return json!({
            "ok": false,
            "tier": tier,
            "model": used_model,
            "conversation_id": conv_id,
            "display_text": format!("No pude completar la consulta ({}).", err),
            "spoken_text": "Tuve un problema al consultar Antigravity. Revisa el detalle en pantalla.",
            "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
            "error": err,
        });
    }

    let d = data.unwrap_or_else(|| json!({}));
    let new_conv = d
        .get("conversation_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or(conv_id);
    let display_text = d
        .get("response")
        .and_then(|v| v.as_str())
        .unwrap_or("Listo.")
        .trim()
        .to_string();
    let spoken = sanitize_for_speech(&display_text, cfg.max_spoken_chars);

    record_session_turn(cfg, "user", &prompt_to_send);
    record_session_turn(cfg, "assistant", &display_text);

    if let Some(ref cid) = new_conv {
        save_session(
            json!({
                "conversation_id": cid,
                "last_tier": tier,
                "last_model": used_model,
                "last_prompt": prompt_to_send,
            }),
            session_path,
        );
    }

    json!({
        "ok": true,
        "tier": tier,
        "model": used_model,
        "conversation_id": new_conv,
        "display_text": display_text,
        "spoken_text": spoken,
        "contact_card": build_active_contact_card(cfg).unwrap_or(Value::Null),
        "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
    })
}
