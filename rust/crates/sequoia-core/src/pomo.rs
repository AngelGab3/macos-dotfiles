use crate::cache::now_unix_secs;
use crate::config::{scripts_bin_dir, scripts_dir};
use crate::macos::notify_macos;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const POMO_STATE_FILE: &str = "/tmp/pomodoro_state.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PomodoroState {
    #[serde(default = "default_state_name")]
    pub state: String,
    #[serde(default = "default_work")]
    pub remaining: i64,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub last_tick: Option<f64>,
    #[serde(default)]
    pub cycles: i64,
    #[serde(default = "default_work")]
    pub work: i64,
    #[serde(default = "default_short_break")]
    pub short_break: i64,
    #[serde(default = "default_long_break")]
    pub long_break: i64,
    #[serde(default = "default_cycles_interval")]
    pub cycles_interval: i64,
}

fn default_state_name() -> String {
    "work".to_string()
}
fn default_work() -> i64 {
    25 * 60
}
fn default_short_break() -> i64 {
    5 * 60
}
fn default_long_break() -> i64 {
    15 * 60
}
fn default_cycles_interval() -> i64 {
    4
}

impl Default for PomodoroState {
    fn default() -> Self {
        Self {
            state: "work".to_string(),
            remaining: 25 * 60,
            running: false,
            last_tick: None,
            cycles: 0,
            work: 25 * 60,
            short_break: 5 * 60,
            long_break: 15 * 60,
            cycles_interval: 4,
        }
    }
}

pub fn state_file_path() -> PathBuf {
    std::env::var_os("SEQUOIA_POMO_STATE_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(POMO_STATE_FILE))
}

pub fn load_state() -> PomodoroState {
    let path = state_file_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(st) = serde_json::from_str::<PomodoroState>(&raw) {
            return st;
        }
    }
    PomodoroState::default()
}

pub fn save_state(data: &PomodoroState) {
    let path = state_file_path();
    if let Ok(encoded) = serde_json::to_string(data) {
        let _ = fs::write(path, encoded);
    }
}

pub fn next_phase(data: &mut PomodoroState, announce: bool) {
    if data.state == "work" {
        data.cycles += 1;
        let interval = data.cycles_interval.max(1);
        if data.cycles % interval == 0 {
            data.state = "long_break".to_string();
            data.remaining = data.long_break;
            if announce {
                notify_macos("Pomodoro", "Long break started! Take a breather.");
            }
        } else {
            data.state = "short_break".to_string();
            data.remaining = data.short_break;
            if announce {
                notify_macos("Pomodoro", "Short break started!");
            }
        }
    } else {
        data.state = "work".to_string();
        data.remaining = data.work;
        if announce {
            notify_macos("Pomodoro", "Back to work!");
        }
    }
}

pub fn advance(data: &mut PomodoroState, announce: bool) {
    advance_at(data, now_unix_secs(), announce);
}

pub fn advance_at(data: &mut PomodoroState, now: f64, announce: bool) {
    if !data.running {
        data.last_tick = None;
        return;
    }

    let Some(last_tick) = data.last_tick else {
        data.last_tick = Some(now);
        return;
    };

    let elapsed = (now - last_tick) as i64;
    if elapsed <= 0 {
        return;
    }

    data.last_tick = Some(last_tick + elapsed as f64);
    data.remaining -= elapsed;

    while data.remaining <= 0 {
        let overflow = -data.remaining;
        next_phase(data, announce);
        data.remaining -= overflow;
    }
}

pub fn format_output(data: &PomodoroState) -> String {
    let remaining = data.remaining.max(0);
    let minutes = remaining / 60;
    let seconds = remaining % 60;
    let icon = if !data.running {
        "⏸"
    } else if data.state == "work" {
        "🍅"
    } else {
        "☕"
    };
    format!("{} {:02}:{:02}", icon, minutes, seconds)
}

pub fn spawn_social_lock_sync() {
    let rust_bin = scripts_bin_dir().join("sequoia-lock");
    if rust_bin.is_file() {
        let mut cmd = Command::new(rust_bin);
        cmd.arg("sync")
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
        return;
    }

    let py_script = scripts_dir().join("social_lock.py");
    if py_script.is_file() {
        let mut cmd = Command::new("python3");
        cmd.arg(py_script)
            .arg("sync")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_advance_work_to_short_break() {
        let mut st = PomodoroState {
            running: true,
            remaining: 10,
            last_tick: Some(1000.0),
            ..Default::default()
        };
        advance_at(&mut st, 1015.0, false);
        assert_eq!(st.state, "short_break");
        assert_eq!(st.cycles, 1);
        assert_eq!(st.remaining, 5 * 60 - 5);
        assert_eq!(format_output(&st), "☕ 04:55");
    }

    #[test]
    fn test_advance_to_long_break_on_4th_cycle() {
        let mut st = PomodoroState {
            running: true,
            remaining: 5,
            cycles: 3,
            last_tick: Some(2000.0),
            ..Default::default()
        };
        advance_at(&mut st, 2005.0, false);
        assert_eq!(st.state, "long_break");
        assert_eq!(st.cycles, 4);
        assert_eq!(st.remaining, 15 * 60);
    }

    #[test]
    fn test_paused_format() {
        let st = PomodoroState::default();
        assert_eq!(format_output(&st), "⏸ 25:00");
    }
}
