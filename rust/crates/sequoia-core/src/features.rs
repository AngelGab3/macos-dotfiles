use crate::config::{cache_dir, config_dir, ensure_dirs};
use crate::macos::is_pid_alive;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const VALID_THEMES: &[&str] = &[
    "sequoia-monochrome-light",
    "bohr-noir",
    "nordic-chalk",
    "everforest-slate",
    "dynamic",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeatureFlags {
    #[serde(default = "default_true")]
    pub solar_clock: bool,
    #[serde(default = "default_true")]
    pub audio_clock: bool,
    #[serde(default = "default_true")]
    pub dynamic_island: bool,
    #[serde(default = "default_true")]
    pub workspaces_pill: bool,
    #[serde(default = "default_true")]
    pub weather_widget: bool,
    #[serde(default = "default_true")]
    pub focus_unified: bool,
    #[serde(default)]
    pub focus_active: bool,
    #[serde(default)]
    pub idle_inhibit: bool,
    #[serde(default)]
    pub showcase_mode: bool,
    #[serde(default)]
    pub quiet_mode: bool,
    #[serde(default = "default_true")]
    pub ui_sounds: bool,
    #[serde(default = "default_theme")]
    pub active_theme: String,
}

fn default_true() -> bool {
    true
}

fn default_theme() -> String {
    "sequoia-monochrome-light".to_string()
}

impl Default for FeatureFlags {
    fn default() -> Self {
        Self {
            solar_clock: true,
            audio_clock: true,
            dynamic_island: true,
            workspaces_pill: true,
            weather_widget: true,
            focus_unified: true,
            focus_active: false,
            idle_inhibit: false,
            showcase_mode: false,
            quiet_mode: false,
            ui_sounds: true,
            active_theme: default_theme(),
        }
    }
}

pub fn features_file() -> PathBuf {
    if let Ok(ov) = std::env::var("SEQUOIA_FEATURES_FILE") {
        if !ov.is_empty() {
            return PathBuf::from(ov);
        }
    }
    config_dir().join("features.json")
}

pub fn caffeinate_pid_file() -> PathBuf {
    cache_dir().join("caffeinate.pid")
}

pub fn load_features() -> FeatureFlags {
    let path = features_file();
    let defaults = FeatureFlags::default();
    let Ok(raw) = fs::read_to_string(&path) else {
        return defaults;
    };
    let Ok(Value::Object(user_map)) = serde_json::from_str::<Value>(&raw) else {
        return defaults;
    };
    let Ok(Value::Object(mut merged)) = serde_json::to_value(&defaults) else {
        return defaults;
    };
    merge_object(&mut merged, user_map);
    serde_json::from_value(Value::Object(merged)).unwrap_or(defaults)
}

fn merge_object(base: &mut Map<String, Value>, extra: Map<String, Value>) {
    for (k, v) in extra {
        base.insert(k, v);
    }
}

pub fn save_features(flags: &FeatureFlags) {
    ensure_dirs();
    let path = features_file();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(pretty) = serde_json::to_string_pretty(flags) {
        let _ = fs::write(path, format!("{}\n", pretty));
    }
}

pub fn apply_toggle(flags: &mut FeatureFlags, key: &str) -> Result<bool, String> {
    let new_val = match key {
        "solar_clock" => {
            flags.solar_clock = !flags.solar_clock;
            flags.solar_clock
        }
        "audio_clock" => {
            flags.audio_clock = !flags.audio_clock;
            flags.audio_clock
        }
        "dynamic_island" => {
            flags.dynamic_island = !flags.dynamic_island;
            flags.dynamic_island
        }
        "workspaces_pill" => {
            flags.workspaces_pill = !flags.workspaces_pill;
            flags.workspaces_pill
        }
        "weather_widget" => {
            flags.weather_widget = !flags.weather_widget;
            flags.weather_widget
        }
        "focus_unified" => {
            flags.focus_unified = !flags.focus_unified;
            flags.focus_unified
        }
        "focus_active" => {
            flags.focus_active = !flags.focus_active;
            flags.focus_active
        }
        "idle_inhibit" => {
            flags.idle_inhibit = !flags.idle_inhibit;
            flags.idle_inhibit
        }
        "showcase_mode" => {
            flags.showcase_mode = !flags.showcase_mode;
            flags.showcase_mode
        }
        "quiet_mode" => {
            flags.quiet_mode = !flags.quiet_mode;
            flags.quiet_mode
        }
        "ui_sounds" => {
            flags.ui_sounds = !flags.ui_sounds;
            flags.ui_sounds
        }
        _ => return Err(format!("Unknown feature flag: {}", key)),
    };
    Ok(new_val)
}

pub fn toggle_feature(key: &str) -> Result<FeatureFlags, String> {
    let mut flags = load_features();
    let new_val = apply_toggle(&mut flags, key)?;
    if key == "idle_inhibit" {
        flags.idle_inhibit = set_caffeinate(new_val);
    }
    save_features(&flags);
    Ok(flags)
}

pub fn set_feature_value(key: &str, value: &str) -> Result<FeatureFlags, String> {
    let mut flags = load_features();
    if key == "active_theme" {
        flags.active_theme = sanitize_theme_name(value);
        save_features(&flags);
        return Ok(flags);
    }
    let b = matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "on" | "yes"
    );
    match key {
        "solar_clock" => flags.solar_clock = b,
        "audio_clock" => flags.audio_clock = b,
        "dynamic_island" => flags.dynamic_island = b,
        "workspaces_pill" => flags.workspaces_pill = b,
        "weather_widget" => flags.weather_widget = b,
        "focus_unified" => flags.focus_unified = b,
        "focus_active" => flags.focus_active = b,
        "idle_inhibit" => flags.idle_inhibit = set_caffeinate(b),
        "showcase_mode" => flags.showcase_mode = b,
        "quiet_mode" => flags.quiet_mode = b,
        "ui_sounds" => flags.ui_sounds = b,
        _ => return Err(format!("Unknown feature flag: {}", key)),
    }
    save_features(&flags);
    Ok(flags)
}

pub fn sanitize_theme_name(name: &str) -> String {
    let clean = name.trim();
    if VALID_THEMES.contains(&clean) {
        clean.to_string()
    } else {
        default_theme()
    }
}

pub fn set_active_theme(name: &str) -> FeatureFlags {
    let mut flags = load_features();
    flags.active_theme = sanitize_theme_name(name);
    save_features(&flags);
    flags
}

pub fn is_caffeinate_running() -> bool {
    let pid_file = caffeinate_pid_file();
    let Ok(raw) = fs::read_to_string(&pid_file) else {
        return false;
    };
    let Ok(pid) = raw.trim().parse::<i32>() else {
        return false;
    };
    if is_pid_alive(pid) {
        true
    } else {
        let _ = fs::remove_file(&pid_file);
        false
    }
}

pub fn set_caffeinate(enable: bool) -> bool {
    ensure_dirs();
    let pid_file = caffeinate_pid_file();
    if !enable {
        if let Ok(raw) = fs::read_to_string(&pid_file) {
            if let Ok(pid) = raw.trim().parse::<i32>() {
                if is_pid_alive(pid) {
                    // SAFETY: Terminating the caffeinate child previously spawned by us.
                    unsafe {
                        libc::kill(pid, libc::SIGTERM);
                    }
                }
            }
        }
        let _ = fs::remove_file(&pid_file);
        return false;
    }

    if is_caffeinate_running() {
        return true;
    }

    let mut cmd = Command::new("/usr/bin/caffeinate");
    cmd.arg("-d")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: Detach caffeinate into its own session so it survives the short-lived CLI call.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    match cmd.spawn() {
        Ok(child) => {
            let _ = fs::write(&pid_file, format!("{}\n", child.id()));
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn test_features_defaults_and_toggle() {
        let mut f = FeatureFlags::default();
        assert!(f.solar_clock);
        assert!(f.dynamic_island);
        assert!(!f.showcase_mode);
        assert!(!f.focus_active);
        assert_eq!(f.active_theme, "sequoia-monochrome-light");

        assert!(apply_toggle(&mut f, "showcase_mode").unwrap());
        assert!(f.showcase_mode);
        assert!(!apply_toggle(&mut f, "solar_clock").unwrap());
        assert!(!f.solar_clock);
        assert!(apply_toggle(&mut f, "nonexistent").is_err());
    }

    #[test]
    fn test_features_load_partial_and_corrupt() {
        let unique = format!(
            "sequoia-features-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::write(&path, r#"{"showcase_mode": true, "active_theme": "bohr-noir"}"#).unwrap();

        let defaults = FeatureFlags::default();
        let raw = fs::read_to_string(&path).unwrap();
        let Value::Object(user_map) = serde_json::from_str::<Value>(&raw).unwrap() else {
            panic!("object");
        };
        let Value::Object(mut merged) = serde_json::to_value(&defaults).unwrap() else {
            panic!("object");
        };
        merge_object(&mut merged, user_map);
        let loaded: FeatureFlags = serde_json::from_value(Value::Object(merged)).unwrap();
        assert!(loaded.showcase_mode);
        assert!(loaded.solar_clock);
        assert_eq!(loaded.active_theme, "bohr-noir");

        assert_eq!(sanitize_theme_name("everforest-slate"), "everforest-slate");
        assert_eq!(sanitize_theme_name("invalid-name"), "sequoia-monochrome-light");

        let _ = fs::remove_file(&path);
    }
}
