use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub type ThemeMap = BTreeMap<String, String>;

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn cache_dir() -> PathBuf {
    home_dir().join(".cache").join("sequoia-widgets")
}

pub fn config_dir() -> PathBuf {
    home_dir().join(".config").join("sequoia-widgets")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

pub fn theme_file() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("wal")
        .join("colors-ubersicht.json")
}

pub fn scripts_dir() -> PathBuf {
    home_dir().join("Scripts")
}

pub fn scripts_bin_dir() -> PathBuf {
    scripts_dir().join("bin")
}

pub fn ensure_dirs() {
    let _ = fs::create_dir_all(cache_dir());
    let _ = fs::create_dir_all(config_dir());
}

pub fn expand_path(raw: &str) -> PathBuf {
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(raw)
}

pub fn shorten_home(path: &Path) -> String {
    let home = home_dir();
    if let Ok(rel) = path.strip_prefix(&home) {
        let s = rel.to_string_lossy();
        if s.is_empty() || s == "." {
            "~".to_string()
        } else {
            format!("~/{}", s)
        }
    } else {
        path.to_string_lossy().into_owned()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub ics_urls: Vec<String>,
    pub notion_token: String,
    pub notion_database_id: String,
    pub arxiv_categories: Vec<String>,
    pub github_user: String,
    pub geometry_repo: String,
    pub local_repos: Vec<String>,
    pub notes_dir: String,
    pub notes_root: String,
    pub excluded_calendars: Vec<String>,
    #[serde(default)]
    pub pinned_folders: Vec<String>,
    #[serde(default)]
    pub weather_lat: Option<f64>,
    #[serde(default)]
    pub weather_lon: Option<f64>,
    #[serde(default)]
    pub weather_city: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let home = home_dir();
        let h = |parts: &[&str]| -> String {
            let mut p = home.clone();
            for part in parts {
                p.push(part);
            }
            p.to_string_lossy().into_owned()
        };
        Self {
            ics_urls: vec![],
            notion_token: String::new(),
            notion_database_id: String::new(),
            arxiv_categories: vec![
                "quant-ph".into(),
                "math.DG".into(),
                "physics.optics".into(),
                "astro-ph.GA".into(),
                "cs.LG".into(),
            ],
            github_user: "AngelGab3".into(),
            geometry_repo: h(&["Documents", "Geometry_and_Physics "]),
            local_repos: vec![
                h(&["Documents", "Geometry_and_Physics "]),
                h(&["Documents", "Quantum_Computing"]),
                h(&["Documents", "DESOM"]),
                h(&["Documents", "piano-studio"]),
                h(&["Documents", "My_notes"]),
                h(&["Documents", "Linux"]),
            ],
            notes_dir: h(&["Notes", "diario"]),
            notes_root: h(&["Notes"]),
            excluded_calendars: vec![
                "Días feriados en México".into(),
                "Festivos en México".into(),
                "Días festivos (México)".into(),
                "Cumpleaños".into(),
                "Sugerencias de Siri".into(),
            ],
            pinned_folders: vec![],
            weather_lat: None,
            weather_lon: None,
            weather_city: String::new(),
        }
    }
}

pub fn load_config() -> AppConfig {
    ensure_dirs();
    let path = config_file();
    let default = AppConfig::default();

    if !path.exists() {
        if let Ok(mut val) = serde_json::to_value(&default) {
            if let Some(obj) = val.as_object_mut() {
                obj.remove("pinned_folders");
            }
            if let Ok(text) = serde_json::to_string_pretty(&val) {
                let _ = fs::write(&path, format!("{}\n", text));
            }
        }
        return default;
    }

    let Ok(raw) = fs::read_to_string(&path) else {
        return default;
    };
    let Ok(Value::Object(user_map)) = serde_json::from_str::<Value>(&raw) else {
        return default;
    };
    let Ok(Value::Object(mut merged)) = serde_json::to_value(&default) else {
        return default;
    };
    for (k, v) in user_map {
        merged.insert(k, v);
    }
    serde_json::from_value(Value::Object(merged)).unwrap_or(default)
}

pub fn fallback_theme() -> ThemeMap {
    let pairs = [
        ("background", "#edeef2"),
        ("foreground", "#282930"),
        ("cursor", "#5f6370"),
        ("color0", "#d4d5dc"),
        ("color1", "#525666"),
        ("color2", "#2e3038"),
        ("color3", "#50535e"),
        ("color4", "#5f6370"),
        ("color5", "#25262d"),
        ("color6", "#454752"),
        ("color7", "#282930"),
        ("color8", "#42434e"),
    ];
    pairs
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

pub fn load_theme() -> ThemeMap {
    let mut theme = fallback_theme();
    let path = theme_file();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
            for (k, v) in map {
                if let Some(s) = v.as_str() {
                    if s.starts_with('#') {
                        theme.insert(k, s.to_string());
                    }
                }
            }
        }
    }
    theme
}

pub fn merge_json_object(base: &mut Map<String, Value>, extra: Map<String, Value>) {
    for (k, v) in extra {
        base.insert(k, v);
    }
}
