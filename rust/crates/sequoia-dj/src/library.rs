use crate::analysis::{decode_and_analyze, TrackBuffer};
use sequoia_core::config::{cache_dir, home_dir};
use sequoia_core::macos::enriched_path;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const AUDIO_EXTS: &[&str] = &["m4a", "mp3", "wav", "flac", "ogg", "opus", "aac", "aiff"];
const YT_DAEMON_URL: &str = "http://127.0.0.1:8767";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserTab {
    Local,
    YouTube,
    Queue,
}

#[derive(Debug, Clone)]
pub struct LibraryItem {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration: f64,
    pub source: String, // "local" | "youtube"
    pub path: Option<PathBuf>,
    pub url: Option<String>,
}

pub struct LoadResult {
    pub deck_idx: usize,
    pub result: Result<Arc<TrackBuffer>, String>,
}

fn music_dir() -> PathBuf {
    home_dir().join("Music")
}

fn yt_cache_dir() -> PathBuf {
    cache_dir().join("yt-audio-cache")
}

fn strip_yt_id_suffix(stem: &str) -> (String, String) {
    // Pattern: "Artist - Title [VIDEOID]" -> ("Artist - Title", "VIDEOID")
    if let Some(open) = stem.rfind(" [") {
        if stem.ends_with(']') && open + 2 < stem.len() - 1 {
            let id = stem[open + 2..stem.len() - 1].trim().to_string();
            let clean = stem[..open].trim().to_string();
            if !id.is_empty() && !id.contains(' ') && !clean.is_empty() {
                return (clean, id);
            }
        }
    }
    (stem.to_string(), stem.to_string())
}

fn split_artist_title(clean_name: &str) -> (String, String) {
    if let Some((artist, title)) = clean_name.split_once(" - ") {
        let a = artist.trim();
        let t = title.trim();
        if !a.is_empty() && !t.is_empty() {
            return (t.to_string(), a.to_string());
        }
    }
    (clean_name.to_string(), "Local".to_string())
}

pub fn scan_local_music() -> Vec<LibraryItem> {
    let root = music_dir();
    let mut items = Vec::new();
    let Ok(entries) = fs::read_dir(&root) else {
        return items;
    };

    let mut candidate_paths = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            candidate_paths.push(p);
        } else if p.is_dir() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with('.') || name == "Audio Music Apps" || name == "GarageBand" {
                continue;
            }
            if let Ok(sub) = fs::read_dir(&p) {
                for s_entry in sub.flatten() {
                    let sp = s_entry.path();
                    if sp.is_file() {
                        candidate_paths.push(sp);
                    }
                }
            }
        }
    }

    for p in candidate_paths {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !AUDIO_EXTS.contains(&ext.as_str()) {
            continue;
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Sin título");
        let (clean, id) = strip_yt_id_suffix(stem);
        let (title, artist) = split_artist_title(&clean);
        items.push(LibraryItem {
            id,
            title,
            artist,
            duration: 0.0,
            source: "local".to_string(),
            path: Some(p),
            url: None,
        });
    }

    items.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    items
}

fn parse_yt_item(v: &Value) -> Option<LibraryItem> {
    let url = v.get("url").and_then(|x| x.as_str())?.trim().to_string();
    if url.is_empty() {
        return None;
    }
    let source = v
        .get("source")
        .and_then(|x| x.as_str())
        .unwrap_or("youtube")
        .to_string();
    if source == "radio" || source == "dj" {
        return None;
    }
    let id = v
        .get("id")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let title = v
        .get("title")
        .and_then(|x| x.as_str())
        .unwrap_or("Sin título")
        .to_string();
    let artist = v
        .get("channel")
        .and_then(|x| x.as_str())
        .unwrap_or("YouTube")
        .to_string();
    let duration = v.get("duration").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let path = if source == "local" && Path::new(&url).is_file() {
        Some(PathBuf::from(&url))
    } else {
        None
    };

    Some(LibraryItem {
        id,
        title,
        artist,
        duration,
        source,
        path,
        url: Some(url),
    })
}

pub fn fetch_yt_queue() -> (Vec<LibraryItem>, Vec<LibraryItem>) {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(800))
        .timeout_read(Duration::from_millis(1500))
        .build();
    let Ok(resp) = agent.get(&format!("{}/api/state", YT_DAEMON_URL)).call() else {
        return (Vec::new(), Vec::new());
    };
    let Ok(val) = resp.into_json::<Value>() else {
        return (Vec::new(), Vec::new());
    };

    let mut queue = Vec::new();
    if let Some(arr) = val.get("playlist").and_then(|x| x.as_array()) {
        for r in arr {
            if let Some(item) = parse_yt_item(r) {
                queue.push(item);
            }
        }
    }
    let mut results = Vec::new();
    if let Some(arr) = val.get("results").and_then(|x| x.as_array()) {
        for r in arr {
            if let Some(item) = parse_yt_item(r) {
                results.push(item);
            }
        }
    }
    (queue, results)
}

pub fn search_youtube(query: &str) -> Result<Vec<LibraryItem>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }

    // Try sequoia-yt daemon first for fast cached worker search
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(800))
        .timeout_read(Duration::from_secs(12))
        .build();
    if let Ok(resp) = agent
        .post(&format!("{}/api/search", YT_DAEMON_URL))
        .send_json(json!({ "query": q }))
    {
        if let Ok(val) = resp.into_json::<Value>() {
            if let Some(arr) = val.get("results").and_then(|x| x.as_array()) {
                let items: Vec<LibraryItem> = arr.iter().filter_map(parse_yt_item).collect();
                if !items.is_empty() {
                    return Ok(items);
                }
            }
        }
        // Fallback: poll /api/state briefly if search ran asynchronously
        for _ in 0..8 {
            thread::sleep(Duration::from_millis(350));
            if let Ok(sresp) = agent.get(&format!("{}/api/state", YT_DAEMON_URL)).call() {
                if let Ok(sval) = sresp.into_json::<Value>() {
                    let searching = sval
                        .get("searching")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if !searching {
                        if let Some(arr) = sval.get("results").and_then(|x| x.as_array()) {
                            let items: Vec<LibraryItem> =
                                arr.iter().filter_map(parse_yt_item).collect();
                            if !items.is_empty() {
                                return Ok(items);
                            }
                        }
                        break;
                    }
                }
            }
        }
    }

    // Direct yt-dlp fallback
    let out = Command::new("yt-dlp")
        .env("PATH", enriched_path())
        .args([
            "-q",
            "--no-warnings",
            "--flat-playlist",
            "--dump-single-json",
            &format!("ytsearch8:{}", q),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Error ejecutando yt-dlp: {}", e))?;

    if !out.status.success() {
        return Err("La búsqueda de YouTube falló".to_string());
    }
    let val: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("JSON inválido de yt-dlp: {}", e))?;
    let mut items = Vec::new();
    if let Some(entries) = val.get("entries").and_then(|x| x.as_array()) {
        for e in entries {
            let id = e
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let title = e
                .get("title")
                .and_then(|x| x.as_str())
                .unwrap_or("Sin título")
                .to_string();
            let artist = e
                .get("channel")
                .or_else(|| e.get("uploader"))
                .and_then(|x| x.as_str())
                .unwrap_or("YouTube")
                .to_string();
            let duration = e.get("duration").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let url = e
                .get("webpage_url")
                .or_else(|| e.get("url"))
                .and_then(|x| x.as_str())
                .map(|s| {
                    if s.starts_with("http") {
                        s.to_string()
                    } else {
                        format!("https://www.youtube.com/watch?v={}", s)
                    }
                })
                .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={}", id));
            if !id.is_empty() {
                items.push(LibraryItem {
                    id,
                    title,
                    artist,
                    duration,
                    source: "youtube".to_string(),
                    path: None,
                    url: Some(url),
                });
            }
        }
    }
    Ok(items)
}

fn find_cached_or_downloaded(id: &str) -> Option<PathBuf> {
    if id.is_empty() {
        return None;
    }
    // Check ~/Music/*[<id>]*
    let needle = format!("[{}]", id);
    if let Ok(entries) = fs::read_dir(music_dir()) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name.contains(&needle) {
                    return Some(p);
                }
            }
        }
    }
    // Check sequoia-yt audio cache
    let cpath = yt_cache_dir().join(format!("{}.audio", id));
    if cpath.is_file() {
        return Some(cpath);
    }
    None
}

fn download_yt_to_cache(id: &str, url: &str) -> Result<PathBuf, String> {
    let dir = yt_cache_dir();
    let _ = fs::create_dir_all(&dir);
    let out_path = dir.join(format!("{}.audio", id));
    let status = Command::new("yt-dlp")
        .env("PATH", enriched_path())
        .args([
            "-q",
            "--no-warnings",
            "--no-playlist",
            "-f",
            "bestaudio[acodec=opus]/bestaudio[ext=webm]/bestaudio[ext=m4a]/bestaudio/best",
            "-o",
        ])
        .arg(&out_path)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status()
        .map_err(|e| format!("No se pudo lanzar yt-dlp: {}", e))?;
    if !status.success() || !out_path.is_file() {
        let _ = fs::remove_file(&out_path);
        return Err("Descarga desde YouTube falló".to_string());
    }
    Ok(out_path)
}

pub fn load_item_async(deck_idx: usize, item: LibraryItem, tx: Sender<LoadResult>) {
    thread::spawn(move || {
        let res = (|| {
            let path = if let Some(ref p) = item.path {
                if p.is_file() {
                    p.clone()
                } else {
                    return Err(format!("Archivo no existe: {}", p.display()));
                }
            } else if let Some(found) = find_cached_or_downloaded(&item.id) {
                found
            } else if let Some(ref url) = item.url {
                download_yt_to_cache(&item.id, url)?
            } else {
                return Err("El elemento no tiene ruta ni URL".to_string());
            };
            decode_and_analyze(&path, &item.title, &item.artist, &item.id, &item.source)
                .map(Arc::new)
        })();
        let _ = tx.send(LoadResult {
            deck_idx,
            result: res,
        });
    });
}

pub fn load_path_async(deck_idx: usize, path: PathBuf, tx: Sender<LoadResult>) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Track")
        .to_string();
    let (clean, id) = strip_yt_id_suffix(&stem);
    let (title, artist) = split_artist_title(&clean);
    let item = LibraryItem {
        id,
        title,
        artist,
        duration: 0.0,
        source: "local".to_string(),
        path: Some(path),
        url: None,
    };
    load_item_async(deck_idx, item, tx);
}
