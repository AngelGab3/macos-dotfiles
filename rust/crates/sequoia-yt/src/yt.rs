use regex::Regex;
use sequoia_core::config::{cache_dir, home_dir};
use sequoia_core::macos::{enriched_path, run_command_timeout};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_MPV_SOCK: &str = "/tmp/yt-orb-mpv.sock";
pub const MAX_CACHE_FILES: usize = 25;
pub const MAX_CACHE_BYTES: usize = 45 * 1024 * 1024;

pub fn audio_cache_dir() -> PathBuf {
    cache_dir().join("yt-audio-cache")
}

pub fn music_dir() -> PathBuf {
    home_dir().join("Music")
}

pub fn mpv_sock() -> String {
    std::env::var("SEQUOIA_YT_MPV_SOCK")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_MPV_SOCK.to_string())
}

fn default_source() -> String {
    "youtube".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackItem {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: f64,
    pub url: String,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default = "default_source")]
    pub source: String, // "youtube" | "radio" | "local"
    #[serde(default)]
    pub bitrate: Option<u32>,
    #[serde(default)]
    pub codec: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RadioStation {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub tags: String,
    #[serde(default)]
    pub bitrate: u32,
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub favicon: Option<String>,
}

pub fn youtube_thumbnail(id: &str) -> Option<String> {
    if id.len() == 11
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Some(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", id))
    } else {
        None
    }
}

pub fn normalize_url(text: &str) -> String {
    let s = text.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with('/') || s.starts_with("file://") {
        return s.to_string();
    }
    if !s.starts_with("http://") && !s.starts_with("https://") {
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
        return [
            "youtube.com",
            "youtu.be",
            "music.youtube.com",
            "youtube-nocookie.com",
        ]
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
    let dir = audio_cache_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = rd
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
        &format!("ytsearch6:{}", query),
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
        let id = if vid.is_empty() { url.clone() } else { vid };
        let thumbnail = raw
            .get("thumbnails")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.last())
            .and_then(|t| t.get("url"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| youtube_thumbnail(&id));

        items.push(TrackItem {
            id,
            title,
            channel,
            duration,
            url,
            thumbnail,
            source: "youtube".to_string(),
            bitrate: None,
            codec: None,
        });
        if items.len() >= 6 {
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
        let id = if vid.is_empty() {
            extract_cache_key(&item_url)
        } else {
            vid
        };
        let thumbnail = youtube_thumbnail(&id);
        items.push(TrackItem {
            id,
            title,
            channel,
            duration,
            url: item_url,
            thumbnail,
            source: "youtube".to_string(),
            bitrate: None,
            codec: None,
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
    pub thumbnail: Option<String>,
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
    let is_live = info
        .get("is_live")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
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
    let id = if vid.is_empty() {
        webpage.clone()
    } else {
        vid
    };
    let thumbnail = info
        .get("thumbnail")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| youtube_thumbnail(&id));

    Ok(VideoMeta {
        id,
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
        thumbnail,
    })
}

// ── Radio Browser & Curated Stations ────────────────────────────────────────
pub fn curated_radio_stations() -> Vec<RadioStation> {
    vec![
        RadioStation {
            id: "cur-somafm-groove".into(),
            name: "SomaFM Groove Salad".into(),
            url: "https://ice2.somafm.com/groovesalad-256-mp3".into(),
            country: "USA".into(),
            tags: "ambient, chillout, electronic".into(),
            bitrate: 256,
            codec: "MP3".into(),
            favicon: Some("https://somafm.com/img3/groovesalad-400.jpg".into()),
        },
        RadioStation {
            id: "cur-somafm-drone".into(),
            name: "SomaFM Drone Zone".into(),
            url: "https://ice2.somafm.com/dronezone-256-mp3".into(),
            country: "USA".into(),
            tags: "ambient, focus, atmospheric".into(),
            bitrate: 256,
            codec: "MP3".into(),
            favicon: Some("https://somafm.com/img3/dronezone-400.jpg".into()),
        },
        RadioStation {
            id: "cur-radioparadise".into(),
            name: "Radio Paradise Main Mix".into(),
            url: "https://stream.radioparadise.com/aac-320".into(),
            country: "USA".into(),
            tags: "eclectic, rock, indie".into(),
            bitrate: 320,
            codec: "AAC".into(),
            favicon: None,
        },
        RadioStation {
            id: "cur-nightride".into(),
            name: "Nightride FM Synthwave".into(),
            url: "https://stream.nightride.fm/nightride.m4a".into(),
            country: "INT".into(),
            tags: "synthwave, retrowave, chill".into(),
            bitrate: 192,
            codec: "AAC".into(),
            favicon: None,
        },
        RadioStation {
            id: "cur-swiss-jazz".into(),
            name: "Radio Swiss Jazz".into(),
            url: "https://stream.srg-ssr.ch/m/rsj/mp3_128".into(),
            country: "CH".into(),
            tags: "jazz, soul, blues".into(),
            bitrate: 128,
            codec: "MP3".into(),
            favicon: None,
        },
        RadioStation {
            id: "cur-swiss-classic".into(),
            name: "Radio Swiss Classic".into(),
            url: "https://stream.srg-ssr.ch/m/rsc_de/mp3_128".into(),
            country: "CH".into(),
            tags: "classical, focus, piano".into(),
            bitrate: 128,
            codec: "MP3".into(),
            favicon: None,
        },
        RadioStation {
            id: "cur-classic-vinyl".into(),
            name: "Classic Vinyl HD".into(),
            url: "https://icecast.walmradio.com:8443/classic".into(),
            country: "USA".into(),
            tags: "classic, oldies, hi-fi".into(),
            bitrate: 320,
            codec: "MP3".into(),
            favicon: None,
        },
        RadioStation {
            id: "cur-los40-mx".into(),
            name: "Los 40 Principales México".into(),
            url: "http://27033.live.streamtheworld.com/LOS40_MEXICO_SC".into(),
            country: "MX".into(),
            tags: "pop, hits, mexico".into(),
            bitrate: 128,
            codec: "MP3".into(),
            favicon: None,
        },
        RadioStation {
            id: "cur-rock-es".into(),
            name: "Rock en Español".into(),
            url: "https://playerservices.streamtheworld.com/api/livestream-redirect/ACIR20_s01AAC.aac"
                .into(),
            country: "MX".into(),
            tags: "rock, español, mexico".into(),
            bitrate: 48,
            codec: "AAC+".into(),
            favicon: None,
        },
        RadioStation {
            id: "cur-mix-80s".into(),
            name: "Mix Ochentas".into(),
            url: "https://playerservices.streamtheworld.com/api/livestream-redirect/ACIR13_s01AAC.aac"
                .into(),
            country: "MX".into(),
            tags: "80s, new wave, rock".into(),
            bitrate: 48,
            codec: "AAC+".into(),
            favicon: None,
        },
    ]
}

fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn search_radio_stations(query: &str, mode: Option<&str>) -> Result<Vec<RadioStation>, String> {
    let q = query.trim();
    let suffix = match mode.unwrap_or("") {
        "mexico" => "bycountrycodeexact/MX?limit=15&order=clickcount&reverse=true&hidebroken=true"
            .to_string(),
        "top" => "topclick/15?hidebroken=true".to_string(),
        m if m.starts_with("tag:") => {
            let tag = m.strip_prefix("tag:").unwrap_or("").trim();
            format!(
                "bytag/{}?limit=15&order=clickcount&reverse=true&hidebroken=true",
                url_encode_component(tag)
            )
        }
        _ if !q.is_empty() => format!(
            "search?name={}&limit=15&order=clickcount&reverse=true&hidebroken=true",
            url_encode_component(q)
        ),
        _ => return Ok(curated_radio_stations()),
    };

    let hosts = [
        "https://de1.api.radio-browser.info/json/stations",
        "https://fi1.api.radio-browser.info/json/stations",
    ];
    let mut last_err = String::from("No se pudo conectar a Radio Browser");
    for base in hosts {
        let url = format!("{}/{}", base, suffix);
        let mut cmd = Command::new("curl");
        cmd.env("PATH", enriched_path()).args([
            "-sf",
            "--max-time",
            "6",
            "-A",
            "SequoiaRadio/1.0",
            &url,
        ]);
        match run_command_timeout(&mut cmd, Duration::from_secs(8)) {
            Ok(out) if out.status.success() && !out.stdout.is_empty() => {
                let parsed: Vec<Value> = serde_json::from_slice(&out.stdout)
                    .map_err(|e| format!("JSON inválido de radio: {}", e))?;
                let mut stations = Vec::new();
                for st in parsed {
                    let stream_url = st
                        .get("url_resolved")
                        .or_else(|| st.get("url"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if stream_url.is_empty() {
                        continue;
                    }
                    let id = st
                        .get("stationuuid")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| extract_cache_key(&stream_url));
                    let name = st
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Estación")
                        .trim()
                        .to_string();
                    if name.is_empty() {
                        continue;
                    }
                    let country = st
                        .get("countrycode")
                        .or_else(|| st.get("country"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let tags = st
                        .get("tags")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .split(',')
                        .map(|t| t.trim())
                        .filter(|t| !t.is_empty())
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(", ");
                    let bitrate = st
                        .get("bitrate")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32;
                    let codec = st
                        .get("codec")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_uppercase();
                    let favicon = st
                        .get("favicon")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim())
                        .filter(|s| s.starts_with("http"))
                        .map(|s| s.to_string());
                    stations.push(RadioStation {
                        id,
                        name,
                        url: stream_url,
                        country,
                        tags,
                        bitrate,
                        codec,
                        favicon,
                    });
                    if stations.len() >= 15 {
                        break;
                    }
                }
                return Ok(stations);
            }
            Ok(out) => {
                last_err = format!("Radio Browser HTTP error ({})", out.status);
            }
            Err(e) => {
                last_err = format!("Radio Browser error: {}", e);
            }
        }
    }
    Err(last_err)
}

// ── Local Music Library & Downloads (~/Music) ───────────────────────────────
pub fn is_local_audio_path(p: &Path) -> bool {
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "m4a" | "mp3" | "flac" | "wav" | "opus" | "ogg" | "aac"
    )
}

fn parse_filename_track_info(path: &Path) -> (String, String, Option<String>) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Sin título");
    let re = Regex::new(r"^(.*?)\s*\[([A-Za-z0-9_-]{11})\]$").unwrap();
    if let Some(cap) = re.captures(stem) {
        let title = cap[1].trim().to_string();
        let vid = cap[2].to_string();
        let display = if title.is_empty() {
            vid.clone()
        } else {
            title
        };
        return (vid.clone(), display, youtube_thumbnail(&vid));
    }
    let id = extract_cache_key(&path.to_string_lossy());
    (id, stem.to_string(), None)
}

fn collect_audio_files_in(dir: &Path, depth: u8, out: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for de in rd.flatten() {
        let name = de.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let p = de.path();
        if p.is_dir() {
            if depth == 0
                && !matches!(
                    name.as_str(),
                    "Audio Music Apps" | "GarageBand" | "Music.musiclibrary"
                )
                && !name.ends_with(".musiclibrary")
            {
                collect_audio_files_in(&p, 1, out);
            }
        } else if p.is_file() && is_local_audio_path(&p) {
            let mt = de
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            out.push((mt, p));
        }
    }
}

pub fn scan_music_library() -> Vec<TrackItem> {
    let root = music_dir();
    let mut found = Vec::new();
    collect_audio_files_in(&root, 0, &mut found);
    found.sort_by(|a, b| b.0.cmp(&a.0));

    found
        .into_iter()
        .take(200)
        .map(|(_, path)| {
            let (id, title, thumbnail) = parse_filename_track_info(&path);
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_uppercase())
                .unwrap_or_else(|| "AUDIO".into());
            let parent_label = path
                .parent()
                .filter(|par| *par != root.as_path())
                .and_then(|par| par.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("Local")
                .to_string();
            TrackItem {
                id,
                title,
                channel: parent_label,
                duration: 0.0,
                url: path.to_string_lossy().into_owned(),
                thumbnail,
                source: "local".to_string(),
                bitrate: None,
                codec: Some(ext),
            }
        })
        .collect()
}

pub fn find_downloaded_file_for_id(id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.len() < 6 {
        return None;
    }
    let needle = format!("[{}].", id);
    let root = music_dir();
    let mut found = Vec::new();
    collect_audio_files_in(&root, 0, &mut found);
    for (_, p) in found {
        if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
            if name.contains(&needle) {
                return Some(p);
            }
        }
    }
    None
}

pub fn download_track_to_music(url: &str, _id: &str) -> Result<PathBuf, String> {
    let dir = music_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("No se pudo crear ~/Music: {}", e))?;
    let template = dir
        .join("%(title).80B [%(id)s].%(ext)s")
        .to_string_lossy()
        .into_owned();

    let run_dl = |embed_thumb: bool| -> Result<PathBuf, String> {
        let mut cmd = Command::new("yt-dlp");
        cmd.env("PATH", enriched_path()).args([
            "--no-warnings",
            "--no-playlist",
            "--windows-filenames",
            "-f",
            "bestaudio[ext=m4a]/bestaudio[acodec=opus]/bestaudio/best",
            "--extract-audio",
            "--audio-format",
            "m4a",
            "--audio-quality",
            "0",
            "--add-metadata",
        ]);
        if embed_thumb {
            cmd.arg("--embed-thumbnail");
        }
        cmd.args(["-o", &template, "--print", "after_move:filepath", url]);
        let res = run_command_timeout(&mut cmd, Duration::from_secs(180))
            .map_err(|e| format!("Error descargando: {}", e))?;
        if !res.status.success() {
            let err = String::from_utf8_lossy(&res.stderr);
            let msg = err
                .trim()
                .lines()
                .last()
                .unwrap_or("Error descargando audio")
                .to_string();
            return Err(msg);
        }
        let stdout = String::from_utf8_lossy(&res.stdout);
        let fp = stdout
            .lines()
            .rev()
            .map(|l| l.trim())
            .find(|l| !l.is_empty())
            .ok_or_else(|| "yt-dlp no devolvió ruta del archivo".to_string())?;
        Ok(PathBuf::from(fp))
    };

    // Prefer embedded thumbnail; retry without it if artwork conversion fails
    match run_dl(true) {
        Ok(p) => Ok(p),
        Err(first_err) => {
            if first_err.to_lowercase().contains("thumb") {
                run_dl(false)
            } else {
                Err(first_err)
            }
        }
    }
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
        assert_eq!(
            youtube_thumbnail("dQw4w9WgXcQ").as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
        );
        let (id, title, thumb) = parse_filename_track_info(Path::new("/tmp/Daft Punk - Instant Crush [a5uQMwRMHcs].m4a"));
        assert_eq!(id, "a5uQMwRMHcs");
        assert_eq!(title, "Daft Punk - Instant Crush");
        assert!(thumb.is_some());
    }
}
