use sequoia_core::cache::cached_call;
use sequoia_core::config::{cache_dir, home_dir};
use sequoia_core::features::{is_caffeinate_running, load_features};
use sequoia_core::macos::{resolve_bin, run_command_timeout};
use serde_json::{json, Value};
use std::fs;
use std::process::Command;
use std::time::Duration;

pub fn fetch_workspaces() -> Value {
    cached_call("workspaces", 1.2, false, || {
        let bin = resolve_bin("aerospace", &["/opt/homebrew/bin/aerospace"]);
        let mut cmd_focus = Command::new(&bin);
        cmd_focus.args(["list-workspaces", "--focused"]);
        let Ok(out_f) = run_command_timeout(&mut cmd_focus, Duration::from_millis(600)) else {
            return Ok::<_, ()>(json!({
                "available": false,
                "focused": "1",
                "occupied": Vec::<String>::new(),
            }));
        };
        if !out_f.status.success() {
            return Ok(json!({
                "available": false,
                "focused": "1",
                "occupied": Vec::<String>::new(),
            }));
        }
        let focused = String::from_utf8_lossy(&out_f.stdout)
            .lines()
            .next()
            .unwrap_or("1")
            .trim()
            .to_string();

        let mut cmd_occ = Command::new(&bin);
        cmd_occ.args(["list-workspaces", "--monitor", "all", "--empty", "no"]);
        let mut occupied: Vec<String> = if let Ok(out_o) =
            run_command_timeout(&mut cmd_occ, Duration::from_millis(600))
        {
            String::from_utf8_lossy(&out_o.stdout)
                .lines()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            Vec::new()
        };
        if !focused.is_empty() && !occupied.contains(&focused) {
            occupied.push(focused.clone());
        }
        occupied.sort_by_key(|w| w.parse::<u32>().unwrap_or(99));

        Ok(json!({
            "available": true,
            "focused": focused,
            "occupied": occupied,
        }))
    })
    .unwrap()
}

pub fn parse_pmset_battery(stdout: &str) -> Value {
    let mut present = false;
    let mut pct: i64 = 100;
    let mut charging = false;
    for line in stdout.lines() {
        if line.contains('%') {
            present = true;
            if let Some(pos) = line.find('%') {
                let prefix = &line[..pos];
                let digits: String = prefix
                    .chars()
                    .rev()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                if let Ok(n) = digits.parse::<i64>() {
                    pct = n.clamp(0, 100);
                }
            }
            let lower = line.to_ascii_lowercase();
            charging = lower.contains("ac power")
                || lower.contains("charging")
                || lower.contains("charged");
            if lower.contains("discharging") {
                charging = false;
            }
            break;
        }
    }
    json!({
        "present": present,
        "pct": pct,
        "charging": charging,
    })
}

pub fn fetch_battery() -> Value {
    cached_call("battery", 15.0, false, || {
        let mut cmd = Command::new("/usr/bin/pmset");
        cmd.args(["-g", "batt"]);
        let Ok(out) = run_command_timeout(&mut cmd, Duration::from_millis(600)) else {
            return Ok::<_, ()>(json!({ "present": false, "pct": 100, "charging": true }));
        };
        Ok(parse_pmset_battery(&String::from_utf8_lossy(&out.stdout)))
    })
    .unwrap()
}

fn pgrep_any(pattern: &str) -> bool {
    let mut cmd = Command::new("/usr/bin/pgrep");
    cmd.args(["-f", pattern]);
    run_command_timeout(&mut cmd, Duration::from_millis(250))
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn fetch_privacy() -> Value {
    let ada_listening = fs::read_to_string(cache_dir().join("ada_state.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| {
            v.get("state")
                .and_then(|s| s.as_str())
                .map(|s| s == "listening" || s == "recording")
        })
        .unwrap_or(false);

    let screen = pgrep_any("screencapture") || pgrep_any("avfoundation");
    let call_active = pgrep_any("/zoom.us") || pgrep_any("FaceTime.app/Contents/MacOS/FaceTime");
    let mic = ada_listening || call_active;

    json!({
        "mic": mic,
        "screen": screen,
        "idle_inhibit": is_caffeinate_running(),
        "ada_listening": ada_listening,
    })
}

pub fn fetch_appearance_catalog() -> Value {
    let features = load_features();
    let wall_dir = home_dir().join("Pictures").join("wallpapers");
    let current_wall = fs::read_to_string(home_dir().join(".last_wallpaper"))
        .unwrap_or_default()
        .trim()
        .to_string();

    let mut wallpapers = Vec::new();
    if let Ok(rd) = fs::read_dir(&wall_dir) {
        let mut entries: Vec<_> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if !p.is_file() {
                    return None;
                }
                let ext = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                    return None;
                }
                let name = p.file_name()?.to_string_lossy().into_owned();
                let path = p.to_string_lossy().into_owned();
                Some((name, path))
            })
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, path) in entries.into_iter().take(8) {
            let active = path == current_wall;
            wallpapers.push(json!({
                "name": name,
                "path": path,
                "active": active,
            }));
        }
    }

    let presets = json!([
        {
            "id": "sequoia-monochrome-light",
            "label": "Sequoia Light",
            "bg": "#edeef2",
            "fg": "#282930",
            "accent": "#5f6370",
            "mode": "light"
        },
        {
            "id": "bohr-noir",
            "label": "Bohr Noir",
            "bg": "#0a0b10",
            "fg": "#eef0f6",
            "accent": "#8b92a8",
            "mode": "dark"
        },
        {
            "id": "nordic-chalk",
            "label": "Nordic Chalk",
            "bg": "#f3f4f0",
            "fg": "#1e2428",
            "accent": "#5c7a74",
            "mode": "light"
        },
        {
            "id": "everforest-slate",
            "label": "Everforest",
            "bg": "#1e2326",
            "fg": "#d3c6aa",
            "accent": "#a7c080",
            "mode": "dark"
        },
        {
            "id": "dynamic",
            "label": "Dinámico",
            "bg": "#2b2f3a",
            "fg": "#e2e6ef",
            "accent": "#a78bfa",
            "mode": "auto"
        }
    ]);

    json!({
        "active_theme": features.active_theme,
        "presets": presets,
        "current_wallpaper": current_wall,
        "wallpapers": wallpapers,
    })
}

pub fn probe_yt_now_playing() -> Option<Value> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(120))
        .build();
    let resp = agent.get("http://127.0.0.1:8767/api/state").call().ok()?;
    let val: Value = resp.into_json().ok()?;
    let status = val.get("status").and_then(|v| v.as_str()).unwrap_or("idle");
    if status != "playing" {
        return None;
    }
    let track = val.get("track")?;
    let title = track
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Audio")
        .to_string();
    let pos = val.get("position").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let dur = val.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let progress = if dur > 0.0 {
        (pos / dur).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some(json!({
        "title": title,
        "position": pos,
        "duration": dur,
        "progress": (progress * 1000.0).round() / 1000.0,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_pmset_battery() {
        let s1 = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=123)\t18%; discharging; 1:10 remaining\n";
        let b1 = parse_pmset_battery(s1);
        assert_eq!(b1["present"], true);
        assert_eq!(b1["pct"], 18);
        assert_eq!(b1["charging"], false);

        let s2 = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=123)\t82%; charging; 0:45 remaining\n";
        let b2 = parse_pmset_battery(s2);
        assert_eq!(b2["pct"], 82);
        assert_eq!(b2["charging"], true);
    }
}
