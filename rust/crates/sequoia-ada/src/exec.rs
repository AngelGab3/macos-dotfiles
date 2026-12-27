//! Configuration, session storage, subprocess runner, Level 0 executors, and agy invocation.

use crate::classify::{
    detect_level2, fold_text, match_level0, match_pending_wa_reply, sanitize_for_speech,
    strip_wake_word, LocalIntent,
};
use crate::whatsapp_watch::{
    clear_pending_wa_alert, default_favorites_path, default_pending_path, load_pending_wa_alert,
    load_wa_fav_config, WA_PENDING_TTL_SECS,
};
use chrono::{Datelike, Local, Timelike};
use regex::Regex;
use sequoia_core::config::{expand_path, home_dir};
use sequoia_core::macos::enriched_path;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MEMORY_TEMPLATE: &str =
    "# Memoria de Ada\n\nPreferencias y datos que Ada debe recordar.\n\n## Notas\n";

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
    #[serde(default = "default_true")]
    pub context_focused_window: bool,
    #[serde(default = "default_memory_path")]
    pub memory_path: String,
    #[serde(default)]
    pub routines: Option<HashMap<String, Vec<RoutineStep>>>,
    #[serde(default)]
    pub whatsapp_db_path: Option<String>,
    #[serde(default)]
    pub whatsapp_favorites_path: Option<String>,
    #[serde(default)]
    pub whatsapp_pending_path: Option<String>,
}

fn default_l1_model() -> String {
    "gemini-4-hydrogen-low".to_string()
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
            context_focused_window: true,
            memory_path: default_memory_path(),
            routines: None,
            whatsapp_db_path: None,
            whatsapp_favorites_path: None,
            whatsapp_pending_path: None,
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

pub fn build_context_prefix(cfg: &AdaConfig, include_memory: bool) -> String {
    let mut chunks: Vec<String> = Vec::new();
    if cfg.context_focused_window {
        let focused = get_focused_window_context();
        if !focused.is_empty() {
            chunks.push(format!("[Contexto: {}]", focused));
        }
    }
    if include_memory {
        let mem = load_memory_snippet(cfg, 1500);
        if !mem.is_empty() {
            chunks.push(format!("[Memoria de Ada (preferencias del usuario): {}]", mem));
        }
    }
    if chunks.is_empty() {
        String::new()
    } else {
        format!("{} ", chunks.join(" "))
    }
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

fn fetch_wa_via_rust(cfg: &AdaConfig, limit: i64, force: bool) -> Value {
    let fetch_bin = home_dir().join("Scripts/bin/sequoia-fetch");
    let fetch_str = fetch_bin.to_string_lossy().into_owned();
    let lim_str = limit.to_string();
    let mut args: Vec<&str> = vec![&fetch_str, "whatsapp", "--limit", &lim_str, "--messages", "0"];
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
    match run_cmd_timeout(&args, 8.0, None) {
        Ok(out) => serde_json::from_str::<Value>(&out.stdout).unwrap_or_else(|_| json!({"status": "error"})),
        Err(_) => json!({"status": "error"}),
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
            clear_session(session_path);
            Ok("Listo, empezamos una conversación nueva.".to_string())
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
                let def = fold_text(&cfg.default_bt_device);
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
            let path = resolve_memory_path(cfg);
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if !path.is_file() {
                let _ = fs::write(&path, MEMORY_TEMPLATE);
            }
            let mut existing = fs::read_to_string(&path).unwrap_or_default();
            if !existing.is_empty() && !existing.ends_with('\n') {
                existing.push('\n');
            }
            let today = Local::now().format("%Y-%m-%d").to_string();
            existing.push_str(&format!("- {} ({})\n", mem_text, today));
            fs::write(&path, existing).map_err(|e| e.to_string())?;
            Ok("Listo, lo guardé en mi memoria.".to_string())
        }
        "routine" => {
            let name = p_str("name");
            let steps = cfg
                .routines
                .as_ref()
                .and_then(|m| m.get(&name))
                .cloned()
                .unwrap_or_else(|| default_routine(&name));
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
                "estudio" => "Modo estudio listo: lectura, bloqueo de redes, Pomodoro, ecualizador de estudio y música lofi.".to_string(),
                "descanso" => "Modo descanso: pausé el Pomodoro, quité el bloqueo y el modo lectura, y detuve la música.".to_string(),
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
        "wa_last_from" => {
            let name_q = p_str("name");
            let data = fetch_wa_via_rust(cfg, 40, true);
            let status = data.get("status").and_then(|v| v.as_str()).unwrap_or("error");
            if status == "permission_denied" {
                return Ok("Todavía necesito permiso de acceso total al disco para Ada en Configuración del Sistema para leer WhatsApp.".to_string());
            }
            if status == "not_signed_in" {
                return Ok("Abre WhatsApp e inicia sesión para que pueda leer tus chats.".to_string());
            }
            let target_f = fold_text(&name_q);
            let chats = data.get("chats").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let hit = chats.iter().find(|c| {
                let cn = fold_text(c.get("name").and_then(|v| v.as_str()).unwrap_or(""));
                !target_f.is_empty()
                    && (cn.contains(&target_f) || (cn.chars().count() >= 2 && target_f.contains(&cn)))
            });
            let c = match hit {
                Some(x) => x,
                None => return Ok(format!("No encontré un chat reciente con {} en WhatsApp.", name_q)),
            };
            let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or(&name_q);
            let preview = c.get("preview").and_then(|v| v.as_str()).unwrap_or("").trim();
            let tlabel = c.get("time_label").and_then(|v| v.as_str()).unwrap_or("").trim();
            let from_me = c.get("from_me").and_then(|v| v.as_bool()).unwrap_or(false);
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
            Ok(format!("En el chat con {}, {}{}: {}", cname, who, when, preview))
        }
        "wa_read_pending" => {
            let pending_path = cfg
                .whatsapp_pending_path
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(expand_path)
                .unwrap_or_else(default_pending_path);
            let alerts = load_pending_wa_alert(&pending_path, WA_PENDING_TTL_SECS);
            clear_pending_wa_alert(&pending_path);
            if alerts.is_empty() {
                Ok("No tengo ningún mensaje reciente pendiente por leer.".to_string())
            } else if alerts.len() == 1 {
                Ok(format!("{} dice: {}", alerts[0].name, alerts[0].preview))
            } else {
                let parts: Vec<String> = alerts
                    .iter()
                    .map(|a| format!("{} dice: {}", a.name, a.preview))
                    .collect();
                Ok(format!("{}.", parts.join(". ")))
            }
        }
        "wa_dismiss_pending" => {
            let pending_path = cfg
                .whatsapp_pending_path
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(expand_path)
                .unwrap_or_else(default_pending_path);
            clear_pending_wa_alert(&pending_path);
            Ok("Entendido, no lo leo.".to_string())
        }
        "wa_open" => {
            let name_q = p_str("name");
            let mut jid = String::new();
            if !name_q.is_empty() {
                let data = fetch_wa_via_rust(cfg, 40, false);
                let target_f = fold_text(&name_q);
                if let Some(chats) = data.get("chats").and_then(|v| v.as_array()) {
                    if let Some(c) = chats.iter().find(|c| {
                        let cn = fold_text(c.get("name").and_then(|v| v.as_str()).unwrap_or(""));
                        !target_f.is_empty()
                            && (cn.contains(&target_f)
                                || (cn.chars().count() >= 2 && target_f.contains(&cn)))
                    }) {
                        jid = c
                            .get("jid")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                    }
                }
            }
            let _ = run_cmd_timeout(&["/bin/bash", &actions_str, "wa-open-chat", &jid], 8.0, None);
            if !name_q.is_empty() {
                if !jid.is_empty() {
                    Ok(format!("Abriendo WhatsApp con {}.", name_q))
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
    let ctx = build_context_prefix(cfg, conversation_id.is_none());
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
        clear_session(session_path);
        json!({})
    } else {
        load_session(session_path, cfg.session_ttl_seconds)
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
        let pending_path = cfg
            .whatsapp_pending_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(expand_path)
            .unwrap_or_else(default_pending_path);
        let has_pending = !load_pending_wa_alert(&pending_path, WA_PENDING_TTL_SECS).is_empty();
        if let Some(local_intent) =
            match_pending_wa_reply(&cleaned, has_pending).or_else(|| match_level0(&cleaned))
        {
            match execute_level0(&local_intent, cfg, session_path) {
                Ok(reply) => {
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

    if !ok && conv_id.is_some() {
        let low = err.to_lowercase();
        if low.contains("not found") || low.contains("resume") || low.contains("conversation") {
            clear_session(session_path);
            conv_id = None;
            (ok, data, err) =
                invoke_agy(&prompt_to_send, tier, &primary_model, cfg, None, use_agent);
        }
    }

    if !ok && err.to_lowercase().contains("agent") {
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
        "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
    })
}
