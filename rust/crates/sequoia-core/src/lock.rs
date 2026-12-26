use crate::config::{cache_dir, config_dir, scripts_bin_dir, scripts_dir};
use crate::macos::{is_pid_alive, notify_macos, run_command_timeout};
use crate::pomo;
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

pub const DEFAULT_DOMAINS: &[&str] = &[
    "facebook.com",
    "fb.com",
    "fb.watch",
    "instagram.com",
    "linkedin.com",
    "tiktok.com",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SocialLockConfig {
    pub link_pomodoro: bool,
    pub manual_lock: bool,
    pub domains: Vec<String>,
    pub blocked_today: i64,
    pub blocked_date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SocialLockStatus {
    pub active: bool,
    pub manual_lock: bool,
    pub link_pomodoro: bool,
    pub pomo_active: bool,
    pub reason: String,
    pub domains: Vec<String>,
    pub blocked_today: i64,
    pub watcher_running: bool,
}

pub fn lock_config_file() -> PathBuf {
    std::env::var_os("SEQUOIA_LOCK_CONFIG_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| config_dir().join("social_lock.json"))
}

pub fn lock_pid_file() -> PathBuf {
    std::env::var_os("SEQUOIA_LOCK_PID_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_dir().join("social_lock.pid"))
}

fn today_iso() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

fn default_domains_vec() -> Vec<String> {
    DEFAULT_DOMAINS.iter().map(|s| (*s).to_string()).collect()
}

impl Default for SocialLockConfig {
    fn default() -> Self {
        Self {
            link_pomodoro: true,
            manual_lock: false,
            domains: default_domains_vec(),
            blocked_today: 0,
            blocked_date: today_iso(),
        }
    }
}

pub fn save_lock_config(cfg: &SocialLockConfig) {
    let path = lock_config_file();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(pretty) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(path, format!("{}\n", pretty));
    }
}

pub fn load_lock_config() -> SocialLockConfig {
    let path = lock_config_file();
    let today = today_iso();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    if !path.exists() {
        let cfg = SocialLockConfig {
            blocked_date: today,
            ..Default::default()
        };
        save_lock_config(&cfg);
        return cfg;
    }

    let Ok(raw) = fs::read_to_string(&path) else {
        return SocialLockConfig {
            blocked_date: today,
            ..Default::default()
        };
    };

    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return SocialLockConfig {
            blocked_date: today,
            ..Default::default()
        };
    };
    let Some(obj) = val.as_object() else {
        return SocialLockConfig {
            blocked_date: today,
            ..Default::default()
        };
    };

    let link_pomodoro = obj
        .get("link_pomodoro")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let manual_lock = obj
        .get("manual_lock")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut domains: Vec<String> = obj
        .get("domains")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.trim().to_lowercase().trim_start_matches('.').to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if domains.is_empty() {
        domains = default_domains_vec();
    }
    let mut blocked_today = obj
        .get("blocked_today")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let mut blocked_date = obj
        .get("blocked_date")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| today.clone());

    let mut cfg = SocialLockConfig {
        link_pomodoro,
        manual_lock,
        domains,
        blocked_today,
        blocked_date: blocked_date.clone(),
    };
    if blocked_date != today {
        blocked_today = 0;
        blocked_date = today;
        cfg.blocked_today = blocked_today;
        cfg.blocked_date = blocked_date;
        save_lock_config(&cfg);
    }
    cfg
}

pub fn read_watcher_pid() -> Option<i32> {
    let raw = fs::read_to_string(lock_pid_file()).ok()?;
    let pid: i32 = raw.trim().parse().ok()?;
    if is_pid_alive(pid) {
        Some(pid)
    } else {
        None
    }
}

pub fn is_watcher_alive() -> bool {
    read_watcher_pid().is_some()
}

pub fn extract_host(url: &str) -> Option<String> {
    let raw = url.trim();
    if raw.is_empty() {
        return None;
    }
    let after_scheme = if let Some(idx) = raw.find("://") {
        &raw[idx + 3..]
    } else {
        raw
    };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .strip_prefix('[')
            .and_then(|s| s.split(']').next())
            .unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let clean = host.trim().to_lowercase();
    let clean = clean.trim_end_matches('.');
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

pub fn matched_domain(url: &str, domains: &[String]) -> Option<String> {
    let host = extract_host(url)?;
    for d in domains {
        let dom = d.trim().to_lowercase();
        let dom = dom.trim_start_matches('.');
        if dom.is_empty() {
            continue;
        }
        if host == dom || host.ends_with(&format!(".{}", dom)) {
            return Some(dom.to_string());
        }
    }
    None
}

pub fn compute_status() -> SocialLockStatus {
    let cfg = load_lock_config();
    let p = pomo::load_state();
    let pomo_active = cfg.link_pomodoro && p.running && p.state == "work";
    let manual_lock = cfg.manual_lock;
    let active = manual_lock || pomo_active;
    let reason = if manual_lock {
        "manual"
    } else if pomo_active {
        "pomodoro"
    } else {
        "off"
    };
    SocialLockStatus {
        active,
        manual_lock,
        link_pomodoro: cfg.link_pomodoro,
        pomo_active,
        reason: reason.to_string(),
        domains: cfg.domains,
        blocked_today: cfg.blocked_today,
        watcher_running: is_watcher_alive(),
    }
}

fn is_chrome_running() -> bool {
    let mut cmd = Command::new("pgrep");
    cmd.args(["-x", "Google Chrome"]);
    run_command_timeout(&mut cmd, Duration::from_millis(1500))
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn enforce_chrome_once(domains: &[String]) -> Vec<String> {
    if !is_chrome_running() {
        return Vec::new();
    }

    let list_script = r#"tell application "Google Chrome"
set out to ""
set wCount to count of windows
repeat with w from 1 to wCount
  try
    set tCount to count of tabs of window w
    repeat with t from 1 to tCount
      try
        set u to URL of tab t of window w
        set out to out & w & (ASCII character 9) & t & (ASCII character 9) & u & linefeed
      end try
    end repeat
  end try
end repeat
return out
end tell"#;

    let mut list_cmd = Command::new("osascript");
    list_cmd.args(["-e", list_script]);
    let Ok(proc) = run_command_timeout(&mut list_cmd, Duration::from_secs(3)) else {
        return Vec::new();
    };
    if !proc.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&proc.stdout);
    let mut hits: Vec<(i32, i32, String)> = Vec::new();
    for line in stdout.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(ws), Some(ts), Some(url)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(w_idx), Ok(t_idx)) = (ws.trim().parse::<i32>(), ts.trim().parse::<i32>()) else {
            continue;
        };
        if let Some(dom) = matched_domain(url, domains) {
            hits.push((w_idx, t_idx, dom));
        }
    }

    if hits.is_empty() {
        return Vec::new();
    }

    // Close descending tab index per window so indices never shift
    hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let mut close_lines = vec!["tell application \"Google Chrome\"".to_string()];
    for (w_idx, t_idx, _) in &hits {
        close_lines.push(format!(
            "  try\n    close tab {} of window {}\n  end try",
            t_idx, w_idx
        ));
    }
    close_lines.push("end tell".to_string());

    let close_script = close_lines.join("\n");
    let mut close_cmd = Command::new("osascript");
    close_cmd.args(["-e", &close_script]);
    let ok = run_command_timeout(&mut close_cmd, Duration::from_secs(3))
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        return Vec::new();
    }

    let blocked_doms: Vec<String> = hits.into_iter().map(|(_, _, d)| d).collect();
    let mut cfg = load_lock_config();
    cfg.blocked_today += blocked_doms.len() as i64;
    save_lock_config(&cfg);

    let mut seen = HashSet::new();
    let unique: Vec<&str> = blocked_doms
        .iter()
        .filter(|d| seen.insert((*d).as_str()))
        .map(|d| d.as_str())
        .collect();
    notify_macos(
        "Modo Lock",
        &format!("Bloqueado en Chrome: {} (Modo Enfoque)", unique.join(", ")),
    );
    blocked_doms
}

pub fn stop_watcher() {
    if let Some(pid) = read_watcher_pid() {
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
        for _ in 0..10 {
            if !is_pid_alive(pid) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = fs::remove_file(lock_pid_file());
}

pub fn start_watcher() {
    if is_watcher_alive() {
        return;
    }
    let _ = fs::create_dir_all(cache_dir());

    let self_bin = std::env::current_exe().ok();
    let rust_bin = scripts_bin_dir().join("sequoia-lock");
    let target = if rust_bin.is_file() {
        Some(rust_bin)
    } else if self_bin
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n == "sequoia-lock")
        .unwrap_or(false)
    {
        self_bin
    } else {
        None
    };

    if let Some(bin) = target {
        let mut cmd = Command::new(bin);
        cmd.arg("watch")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let _ = cmd.spawn();
    } else {
        let py = scripts_dir().join("social_lock.py");
        if py.is_file() {
            let mut cmd = Command::new("python3");
            cmd.arg(py)
                .arg("watch")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            unsafe {
                cmd.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
            let _ = cmd.spawn();
        }
    }

    for _ in 0..12 {
        if is_watcher_alive() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn sync() -> SocialLockStatus {
    let st = compute_status();
    if st.active {
        enforce_chrome_once(&st.domains);
        start_watcher();
    } else {
        stop_watcher();
    }
    compute_status()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_matched_domain() {
        let doms = default_domains_vec();
        assert_eq!(
            matched_domain("https://www.instagram.com/reels/123", &doms),
            Some("instagram.com".to_string())
        );
        assert_eq!(
            matched_domain("https://m.facebook.com/?ref=1", &doms),
            Some("facebook.com".to_string())
        );
        assert_eq!(
            matched_domain("https://notfacebook.com/foo", &doms),
            None
        );
        assert_eq!(
            matched_domain("tiktok.com/@user", &doms),
            Some("tiktok.com".to_string())
        );
        assert_eq!(matched_domain("", &doms), None);
    }
}
