use regex::Regex;
use sequoia_core::macos::{enriched_path, run_command_timeout};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_MPV_SOCK: &str = "/tmp/yt-orb-mpv.sock";
pub const AUDIO_CACHE_DIR: &str = "/tmp/yt-orb-cache";
pub const MAX_CACHE_FILES: usize = 10;
pub const MAX_CACHE_BYTES: usize = 40 * 1024 * 1024;

pub fn mpv_sock() -> String {
    std::env::var("SEQUOIA_YT_MPV_SOCK")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_MPV_SOCK.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackItem {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: f64,
    pub url: String,
}

pub fn normalize_url(text: &str) -> String {
    let s = text.trim();
    if !s.is_empty() && !s.starts_with("http://") && !s.starts_with("https://") {
        format!("https://{}", s)
    } else {
        s.to_string()
    }
}

pub fn is_youtube_url(text: &str) -> bool {
    let s = text.trim().to_lowercase();
    if s.is_empty() {
        return false;
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        let host = s
            .split("://")
            .nth(1)
            .unwrap_or("")
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("");
        return ["youtube.com", "youtu.be", "music.youtube.com", "youtube-nocookie.com"]
            .iter()
            .any(|d| host.contains(d));
    }
    ["youtube.com/", "youtu.be/", "music.youtube.com/"]
        .iter()
        .any(|d| s.contains(d))
}

pub fn is_youtube_playlist_url(text: &str) -> bool {
    let s = normalize_url(text);
    if s.is_empty() {
        return false;
    }
    let rest = s.split("://").nth(1).unwrap_or("");
    let (host, path_q) = rest.split_once('/').unwrap_or((rest, ""));
    let host_low = host.to_lowercase();
    if !host_low.contains("youtube.com") && !host_low.contains("music.youtube.com") {
        return false;
    }
    let (path, query) = path_q.split_once('?').unwrap_or((path_q, ""));
    let has_playlist_path = format!("/{}", path).contains("/playlist");
    let has_list = query
        .split('&')
        .any(|kv| kv.starts_with("list=") && kv.len() > 5);
    has_playlist_path && has_list
}

pub fn extract_cache_key(url: &str) -> String {
    let s = url.trim();
    let vid_re = Regex::new(r"^[A-Za-z0-9_-]{6,20}$").unwrap();
    if let Some(rest) = s.split("://").nth(1) {
        let (host, path_q) = rest.split_once('/').unwrap_or((rest, ""));
        let host_low = host.to_lowercase();
        let (path, query) = path_q.split_once('?').unwrap_or((path_q, ""));
        if host_low.contains("youtu.be") {
            let vid = path.trim_matches('/').split('/').next().unwrap_or("");
            if vid_re.is_match(vid) {
                return vid.to_string();
            }
        }
        if host_low.contains("youtube") {
            for kv in query.split('&') {
                if let Some(v) = kv.strip_prefix("v=") {
                    if vid_re.is_match(v) {
                        return v.to_string();
                    }
                }
            }
            let seg_re = Regex::new(r"(?:^|/)(?:shorts|live|embed)/([A-Za-z0-9_-]{6,20})").unwrap();
            if let Some(c) = seg_re.captures(path) {
                return c[1].to_string();
            }
        }
    }
    let mut h = Sha1::new();
    h.update(s.as_bytes());
    let digest = h.finalize();
    digest[..6].iter().map(|b| format!("{:02x}", b)).collect()
}

pub fn prune_audio_cache() {
    let dir = Path::new(AUDIO_CACHE_DIR);
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, std::path::PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("audio") {
                let mt = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(UNIX_EPOCH);
                Some((mt, p))
            } else {
                None
            }
        })
        .collect();
    if files.len() <= MAX_CACHE_FILES {
        return;
    }
    files.sort_by_key(|(mt, _)| *mt);
    let remove_n = files.len() - MAX_CACHE_FILES;
    for (_, old) in files.into_iter().take(remove_n) {
        let _ = fs::remove_file(old);
    }
}

pub fn send_mpv_ipc(command: Value) -> bool {
    let sock = mpv_sock();
    if !Path::new(&sock).exists() {
        return false;
    }
    let Ok(mut stream) = UnixStream::connect(&sock) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(350)));
    let payload = format!("{}\n", serde_json::json!({"command": command}));
    stream.write_all(payload.as_bytes()).is_ok()
}

pub fn terminate_child(child: &mut Option<Child>) {
    let Some(mut proc) = child.take() else {
        return;
    };
    let pid = proc.id() as i32;
    if proc.try_wait().ok().flatten().is_none() {
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
        for _ in 0..12 {
            if proc.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = proc.kill();
        let _ = proc.wait();
    }
}

pub fn search_youtube(query: &str) -> Result<Vec<TrackItem>, String> {
    let mut cmd = Command::new("yt-dlp");
    cmd.env("PATH", enriched_path()).args([
        "--flat-playlist",
        "--dump-json",
        "--no-warnings",
        "--no-check-certificates",
        &format!("ytsearch3:{}", query),
    ]);
    let res = run_command_timeout(&mut cmd, Duration::from_secs(20))
        .map_err(|e| format!("Error ejecutando yt-dlp: {}", e))?;

    let stdout = String::from_utf8_lossy(&res.stdout);
    if !res.status.success() && stdout.trim().is_empty() {
        let err = String::from_utf8_lossy(&res.stderr);
        let msg = err
            .trim()
            .lines()
            .last()
            .unwrap_or("Error buscando en YouTube");
        return Err(msg.to_string());
    }

    let mut items = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let vid = raw
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut url = raw
            .get("webpage_url")
            .or_else(|| raw.get("url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !vid.is_empty() && !url.starts_with("http") {
            url = format!("https://www.youtube.com/watch?v={}", vid);
        } else if !url.starts_with("http") {
            continue;
        }
        let duration = raw
            .get("duration")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .max(0.0);
        let title = raw
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Sin título")
            .to_string();
        let channel = raw
            .get("channel")
            .or_else(|| raw.get("uploader"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("YouTube")
            .to_string();
        items.push(TrackItem {
            id: if vid.is_empty() { url.clone() } else { vid },
            title,
            channel,
            duration,
            url,
        });
        if items.len() >= 3 {
            break;
        }
    }
    Ok(items)
}

pub fn fetch_youtube_playlist(url: &str, limit: usize) -> Result<Vec<TrackItem>, String> {
    let mut cmd = Command::new("yt-dlp");
    cmd.env("PATH", enriched_path()).args([
        "--flat-playlist",
        "--dump-json",
        "--no-warnings",
        "--no-check-certificates",
        "--playlist-end",
        &limit.to_string(),
        url,
    ]);
    let res = run_command_timeout(&mut cmd, Duration::from_secs(25))
        .map_err(|e| format!("Error ejecutando yt-dlp: {}", e))?;

    let stdout = String::from_utf8_lossy(&res.stdout);
    if !res.status.success() && stdout.trim().is_empty() {
        let err = String::from_utf8_lossy(&res.stderr);
        let msg = err
            .trim()
            .lines()
            .last()
            .unwrap_or("Error cargando playlist de YouTube");
        return Err(msg.to_string());
    }

    let mut items = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let vid = raw
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut item_url = raw
            .get("webpage_url")
            .or_else(|| raw.get("url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !vid.is_empty() && !item_url.starts_with("http") {
            item_url = format!("https://www.youtube.com/watch?v={}", vid);
        } else if !item_url.starts_with("http") {
            continue;
        }
        let title = raw
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Sin título")
            .to_string();
        if title == "[Deleted video]" || title == "[Private video]" {
            continue;
        }
        let duration = raw
            .get("duration")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .max(0.0);
        let channel = raw
            .get("channel")
            .or_else(|| raw.get("uploader"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("YouTube")
            .to_string();
        items.push(TrackItem {
            id: if vid.is_empty() {
                extract_cache_key(&item_url)
            } else {
                vid
            },
            title,
            channel,
            duration,
            url: item_url,
        });
        if items.len() >= limit {
            break;
        }
    }
    Ok(items)
}

pub struct VideoMeta {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: f64,
    pub is_live: bool,
    pub webpage_url: String,
}

pub fn fetch_metadata(url: &str) -> Result<VideoMeta, String> {
    let mut cmd = Command::new("yt-dlp");
    cmd.env("PATH", enriched_path()).args([
        "--skip-download",
        "--no-playlist",
        "--dump-single-json",
        "--no-warnings",
        url,
    ]);
    let res = run_command_timeout(&mut cmd, Duration::from_secs(15)).map_err(|e| e.to_string())?;
    if !res.status.success() {
        let err = String::from_utf8_lossy(&res.stderr);
        return Err(err
            .trim()
            .lines()
            .last()
            .unwrap_or("No se pudo obtener metadata")
            .to_string());
    }
    let info: Value = serde_json::from_slice(&res.stdout).map_err(|e| e.to_string())?;
    let is_live = info.get("is_live").and_then(|v| v.as_bool()).unwrap_or(false);
    let duration = if is_live {
        0.0
    } else {
        info.get("duration")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .max(0.0)
    };
    let vid = info
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut webpage = info
        .get("webpage_url")
        .and_then(|v| v.as_str())
        .unwrap_or(url)
        .to_string();
    if !vid.is_empty() && !webpage.starts_with("http") {
        webpage = format!("https://www.youtube.com/watch?v={}", vid);
    }
    Ok(VideoMeta {
        id: if vid.is_empty() { webpage.clone() } else { vid },
        title: info
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Sin título")
            .to_string(),
        channel: info
            .get("channel")
            .or_else(|| info.get("uploader"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("YouTube")
            .to_string(),
        duration,
        is_live,
        webpage_url: webpage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_url_helpers() {
        assert!(is_youtube_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(is_youtube_url("https://youtu.be/dQw4w9WgXcQ"));
        assert!(!is_youtube_url("lofi hip hop beats"));
        assert!(is_youtube_playlist_url(
            "https://www.youtube.com/playlist?list=PL12345"
        ));
        assert!(!is_youtube_playlist_url(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL12345"
        ));
        assert_eq!(
            extract_cache_key("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=3"),
            "dQw4w9WgXcQ"
        );
        assert_eq!(
            extract_cache_key("https://youtu.be/dQw4w9WgXcQ?si=abc"),
            "dQw4w9WgXcQ"
        );
    }
}
