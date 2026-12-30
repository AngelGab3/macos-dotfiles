use sequoia_core::cache::cached_call;
use sequoia_core::config::{expand_path, home_dir, load_theme, AppConfig};
use sequoia_core::macos::{resolve_bin, run_command_timeout};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SKIP_NAMES: &[&str] = &[
    ".git",
    "__pycache__",
    "node_modules",
    ".cache",
    ".Trash",
    ".venv",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderEntry {
    pub name: String,
    pub path: String,
    pub parent: String,
    pub source: String,
}

fn parent_label(path: &Path) -> String {
    let home = home_dir();
    let Some(parent) = path.parent() else {
        return "/".to_string();
    };
    if let Ok(rel) = parent.strip_prefix(&home) {
        let s = rel.to_string_lossy();
        if s.is_empty() || s == "." {
            "~".to_string()
        } else {
            format!("~/{}", s)
        }
    } else {
        parent.to_string_lossy().into_owned()
    }
}

fn is_valid_dir(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let home = home_dir();
    if path == home || path == Path::new("/") || path == Path::new("/tmp") {
        return false;
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let name = name.trim();
    !(name.is_empty() || name.starts_with('.') || SKIP_NAMES.contains(&name))
}

fn add_entry(items: &mut Vec<FolderEntry>, seen: &mut HashSet<String>, path: PathBuf, source: &str) {
    if !is_valid_dir(&path) {
        return;
    }
    let key = fs::canonicalize(&path)
        .unwrap_or_else(|_| path.clone())
        .to_string_lossy()
        .into_owned();
    if !seen.insert(key) {
        return;
    }
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().trim().to_string())
        .unwrap_or_default();
    items.push(FolderEntry {
        name,
        parent: parent_label(&path),
        path: path.to_string_lossy().into_owned(),
        source: source.to_string(),
    });
}

pub fn fetch_folders(cfg: &AppConfig) -> Vec<FolderEntry> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    for raw in &cfg.pinned_folders {
        add_entry(&mut items, &mut seen, expand_path(raw), "fijada");
        if items.len() >= 5 {
            items.truncate(5);
            return items;
        }
    }

    let zoxide = resolve_bin("zoxide", &["/opt/homebrew/bin/zoxide"]);
    let mut zcmd = Command::new(zoxide);
    zcmd.args(["query", "-l", "-s"]);
    if let Ok(proc) = run_command_timeout(&mut zcmd, Duration::from_secs(2)) {
        if proc.status.success() {
            let txt = String::from_utf8_lossy(&proc.stdout);
            for line in txt.lines() {
                let trimmed = line.trim();
                let mut parts = trimmed.splitn(2, char::is_whitespace);
                let _score = parts.next();
                if let Some(raw_path) = parts.next() {
                    let p = PathBuf::from(raw_path.trim());
                    add_entry(&mut items, &mut seen, p, "frecuente");
                    if items.len() >= 5 {
                        items.truncate(5);
                        return items;
                    }
                }
            }
        }
    }

    let home = home_dir();
    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
    for base in [home.join("Documents"), home.join("Notes")] {
        let Ok(rd) = fs::read_dir(&base) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if !is_valid_dir(&p) {
                continue;
            }
            let mt = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            candidates.push((mt, p));
        }
    }
    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, p) in candidates {
        add_entry(&mut items, &mut seen, p, "reciente");
        if items.len() >= 5 {
            break;
        }
    }

    items.truncate(5);
    items
}

pub fn build_folders_payload(cfg: &AppConfig, force: bool) -> Value {
    if sequoia_core::features::load_features().showcase_mode {
        let home = home_dir();
        let demo = vec![
            FolderEntry {
                name: "Geometry_and_Physics".into(),
                path: home.join("Documents/Geometry_and_Physics").to_string_lossy().into_owned(),
                parent: "~/Documents".into(),
                source: "showcase".into(),
            },
            FolderEntry {
                name: "Linux".into(),
                path: home.join("Documents/Linux").to_string_lossy().into_owned(),
                parent: "~/Documents".into(),
                source: "showcase".into(),
            },
            FolderEntry {
                name: "Notes".into(),
                path: home.join("Notes").to_string_lossy().into_owned(),
                parent: "~".into(),
                source: "showcase".into(),
            },
            FolderEntry {
                name: "Documents".into(),
                path: home.join("Documents").to_string_lossy().into_owned(),
                parent: "~".into(),
                source: "showcase".into(),
            },
        ];
        return json!({
            "theme": load_theme(),
            "folders": demo,
            "showcase": true,
        });
    }
    let folders = cached_call("folders", 60.0, force, || Ok::<_, ()>(fetch_folders(cfg))).unwrap();
    json!({
        "theme": load_theme(),
        "folders": folders,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_valid_dir_rules() {
        assert!(!is_valid_dir(Path::new("/")));
        assert!(!is_valid_dir(Path::new("/tmp")));
        assert!(!is_valid_dir(&home_dir()));

        let unique = format!(
            "sequoia-fetch-folders-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let base = std::env::temp_dir().join(unique);
        let good = base.join("Proyecto");
        let hidden = base.join(".hidden");
        let skipped = base.join("node_modules");
        fs::create_dir_all(&good).unwrap();
        fs::create_dir_all(&hidden).unwrap();
        fs::create_dir_all(&skipped).unwrap();

        assert!(is_valid_dir(&good));
        assert!(!is_valid_dir(&hidden));
        assert!(!is_valid_dir(&skipped));
        assert!(!is_valid_dir(&base.join("nonexistent")));

        let _ = fs::remove_dir_all(&base);
    }
}
