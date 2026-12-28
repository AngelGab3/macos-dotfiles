mod fft;
mod yt;

use fft::{BandAnalyzer, CHANNELS, CHUNK_BYTES, CHUNK_DURATION, NUM_BANDS, SAMPLE_RATE};
use sequoia_core::config::{cache_dir, config_dir};
use sequoia_core::macos::{enriched_path, notify_macos};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use yt::{
    audio_cache_dir, curated_radio_stations, download_track_to_music, extract_cache_key,
    fetch_metadata, find_downloaded_file_for_id, is_local_audio_path, is_youtube_playlist_url,
    is_youtube_url, mpv_sock_for_play, normalize_url, prune_audio_cache, scan_music_library,
    search_radio_stations, send_mpv_ipc, terminate_child, youtube_thumbnail, RadioStation,
    ResolvedStream, TrackItem, YtWorker, MAX_CACHE_BYTES,
};

const STREAM_CACHE_TTL: Duration = Duration::from_secs(20 * 60);
const STREAM_CACHE_MAX_ENTRIES: usize = 64;
const WORKER_IDLE_REAP: Duration = Duration::from_secs(10 * 60);

type StreamCacheKey = (String, String);
type InflightResolve = Arc<(Mutex<Option<Result<ResolvedStream, String>>>, Condvar)>;

fn make_http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(15))
        .build()
}

fn spawn_cached_stream_pipeline(
    mut reader: Box<dyn Read + Send>,
    expected_len: Option<u64>,
    ff_stdin: ChildStdin,
    part_path: PathBuf,
    cache_file: PathBuf,
    ctrl: Arc<PlayControl>,
) {
    struct DlState {
        bytes: usize,
        done: bool,
        overflow: bool,
        ok: bool,
        drained: bool,
    }
    let dl_pair = Arc::new((
        Mutex::new(DlState {
            bytes: 0,
            done: false,
            overflow: false,
            ok: false,
            drained: false,
        }),
        Condvar::new(),
    ));
    let ff_in_arc = Arc::new(Mutex::new(Some(ff_stdin)));

    // Downloader thread: reader -> .part file (up to MAX_CACHE_BYTES), overflow directly to ffmpeg stdin
    let dl_pair_w = Arc::clone(&dl_pair);
    let ff_in_w = Arc::clone(&ff_in_arc);
    let ctrl_w = Arc::clone(&ctrl);
    let part_w = part_path.clone();
    let cache_w = cache_file.clone();
    thread::spawn(move || {
        let mut total = 0usize;
        let mut w_fp = File::create(&part_w).ok();
        let mut buf = [0u8; 32768];
        let mut overflowed = false;
        let mut clean_eof = false;
        while !ctrl_w.is_stopped() {
            let n = match reader.read(&mut buf) {
                Ok(0) => {
                    clean_eof = true;
                    break;
                }
                Ok(n) => n,
                Err(_) => break,
            };
            if !overflowed && total + n <= MAX_CACHE_BYTES {
                if let Some(ref mut fp) = w_fp {
                    if fp.write_all(&buf[..n]).is_ok() {
                        let _ = fp.flush();
                        total += n;
                        let (lock, cv) = &*dl_pair_w;
                        lock.lock().unwrap().bytes = total;
                        cv.notify_all();
                        continue;
                    }
                }
            }
            if !overflowed {
                overflowed = true;
                let (lock, cv) = &*dl_pair_w;
                let mut ds = lock.lock().unwrap();
                ds.overflow = true;
                cv.notify_all();
                while !ctrl_w.is_stopped() && !ds.drained {
                    let (g, _) = cv.wait_timeout(ds, Duration::from_millis(250)).unwrap();
                    ds = g;
                }
                drop(w_fp.take());
                let _ = fs::remove_file(&part_w);
            }
            let mut fg = ff_in_w.lock().unwrap();
            if let Some(ref mut stdin) = *fg {
                if stdin.write_all(&buf[..n]).is_err() {
                    break;
                }
            } else {
                break;
            }
        }
        drop(w_fp.take());
        let len_ok = expected_len.map(|el| total as u64 >= el).unwrap_or(true);
        let should_commit =
            !ctrl_w.is_stopped() && !overflowed && clean_eof && total > 0 && len_ok && part_w.exists();
        if should_commit {
            if fs::rename(&part_w, &cache_w).is_ok() {
                prune_audio_cache();
            } else {
                let _ = fs::remove_file(&part_w);
            }
        } else {
            let _ = fs::remove_file(&part_w);
        }
        if overflowed {
            ff_in_w.lock().unwrap().take();
        }
        let (lock, cv) = &*dl_pair_w;
        let mut ds = lock.lock().unwrap();
        ds.ok = should_commit;
        ds.done = true;
        cv.notify_all();
    });

    // Feeder thread: .part/.audio file -> ffmpeg stdin
    let dl_pair_r = Arc::clone(&dl_pair);
    let ff_in_r = Arc::clone(&ff_in_arc);
    let ctrl_r = Arc::clone(&ctrl);
    thread::spawn(move || {
        let mut offset = 0usize;
        let mut r_fp: Option<(PathBuf, File)> = None;
        let mut buf = [0u8; 32768];
        while !ctrl_r.is_stopped() {
            let (avail, done, overflow, committed) = {
                let (lock, cv) = &*dl_pair_r;
                let mut ds = lock.lock().unwrap();
                while !ctrl_r.is_stopped() && !ds.done && !ds.overflow && ds.bytes <= offset {
                    let (g, _) = cv.wait_timeout(ds, Duration::from_millis(250)).unwrap();
                    ds = g;
                }
                (ds.bytes, ds.done, ds.overflow, ds.ok)
            };
            if ctrl_r.is_stopped() {
                break;
            }
            if offset < avail {
                let src_path = if done && committed && cache_file.exists() {
                    &cache_file
                } else {
                    &part_path
                };
                let need_open = r_fp.as_ref().map(|(p, _)| p != src_path).unwrap_or(true);
                if need_open {
                    r_fp = File::open(src_path).ok().map(|f| (src_path.clone(), f));
                    if r_fp.is_none() {
                        if done {
                            break;
                        }
                        continue;
                    }
                }
                if let Some((_, ref mut fp)) = r_fp {
                    if fp.seek(SeekFrom::Start(offset as u64)).is_err() {
                        break;
                    }
                    let want = (avail - offset).min(buf.len());
                    match fp.read(&mut buf[..want]) {
                        Ok(0) => {
                            if done {
                                break;
                            }
                        }
                        Ok(n) => {
                            let mut fg = ff_in_r.lock().unwrap();
                            if let Some(ref mut stdin) = *fg {
                                if stdin.write_all(&buf[..n]).is_err() {
                                    break;
                                }
                            } else {
                                break;
                            }
                            offset += n;
                        }
                        Err(_) => break,
                    }
                }
            } else if overflow {
                let (lock, cv) = &*dl_pair_r;
                lock.lock().unwrap().drained = true;
                cv.notify_all();
                return;
            } else if done {
                break;
            }
        }
        let (lock, cv) = &*dl_pair_r;
        let mut ds = lock.lock().unwrap();
        ds.drained = true;
        let ov = ds.overflow;
        cv.notify_all();
        drop(ds);
        if !ov {
            ff_in_r.lock().unwrap().take();
        }
    });
}

fn spawn_ytdlp_cli_stream(
    url: &str,
    quality: &str,
    path_env: &str,
) -> std::io::Result<Child> {
    let mut yt_cmd = Command::new("yt-dlp");
    yt_cmd
        .env("PATH", path_env)
        .args(["-q", "--no-warnings", "--no-playlist"]);
    if quality == "fast" {
        yt_cmd.args(["-f", "bestaudio[abr<=128]/bestaudio/best"]);
    } else {
        yt_cmd.args([
            "-f",
            "bestaudio[acodec=opus]/bestaudio[ext=webm]/bestaudio[ext=m4a]/bestaudio/best",
        ]);
    }
    yt_cmd
        .args(["-o", "-", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

fn spawn_ffmpeg_pipe(start_pos: f64, is_live: bool, path_env: &str) -> std::io::Result<Child> {
    let mut ff_args = vec![
        "-hide_banner".to_string(),
        "-loglevel".into(),
        "error".into(),
        "-probesize".into(),
        "32768".into(),
        "-analyzeduration".into(),
        "150000".into(),
        "-i".into(),
        "pipe:0".into(),
    ];
    if start_pos > 0.0 && !is_live {
        ff_args.push("-ss".into());
        ff_args.push(format!("{:.2}", start_pos));
    }
    ff_args.extend([
        "-vn".into(),
        "-f".into(),
        "s16le".into(),
        "-ac".into(),
        CHANNELS.to_string(),
        "-ar".into(),
        SAMPLE_RATE.to_string(),
        "pipe:1".into(),
    ]);
    Command::new("ffmpeg")
        .env("PATH", path_env)
        .args(&ff_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

fn send_sigterm(child: &mut Option<Child>) {
    if let Some(ref mut p) = child {
        if p.try_wait().ok().flatten().is_none() {
            unsafe {
                libc::kill(p.id() as i32, libc::SIGTERM);
            }
        }
    }
}

fn terminate_children_parallel(
    mut yt: Option<Child>,
    mut ff: Option<Child>,
    mut mv: Option<Child>,
    sock: String,
) {
    send_sigterm(&mut yt);
    send_sigterm(&mut ff);
    send_sigterm(&mut mv);
    let start = Instant::now();
    loop {
        let mut alive = false;
        for c in [&mut yt, &mut ff, &mut mv] {
            if let Some(ref mut p) = c {
                if p.try_wait().ok().flatten().is_none() {
                    alive = true;
                }
            }
        }
        if !alive || start.elapsed() >= Duration::from_millis(500) {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    for mut c in [yt, ff, mv] {
        if let Some(ref mut p) = c {
            if p.try_wait().ok().flatten().is_none() {
                let _ = p.kill();
                let _ = p.wait();
            }
        }
    }
    if !sock.is_empty() {
        let _ = fs::remove_file(&sock);
    }
}

fn json_i64(v: Option<&Value>) -> Option<i64> {
    let val = v?;
    val.as_i64()
        .or_else(|| val.as_f64().map(|f| f.round() as i64))
}

/// Continuously drains a child stderr pipe in a background thread so long streams
/// can never deadlock on a full OS pipe buffer, keeping the last ~8 KB for diagnostics.
fn spawn_stderr_drainer(stderr: Option<std::process::ChildStderr>) -> Arc<Mutex<String>> {
    let tail = Arc::new(Mutex::new(String::new()));
    if let Some(mut pipe) = stderr {
        let tail_c = Arc::clone(&tail);
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut collected: Vec<u8> = Vec::new();
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                collected.extend_from_slice(&buf[..n]);
                if collected.len() > 8192 {
                    let drop_n = collected.len() - 8192;
                    collected.drain(..drop_n);
                }
            }
            let text = String::from_utf8_lossy(&collected).into_owned();
            *tail_c.lock().unwrap() = text;
        });
    }
    tail
}

fn wait_exit_brief(child: &mut Option<Child>, max_wait: Duration) -> Option<std::process::ExitStatus> {
    let p = child.as_mut()?;
    let start = Instant::now();
    loop {
        if let Ok(Some(st)) = p.try_wait() {
            return Some(st);
        }
        if start.elapsed() >= max_wait {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

const HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 8767;

fn pid_file() -> PathBuf {
    std::env::var_os("SEQUOIA_YT_PID_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_dir().join("yt_daemon.pid"))
}

fn playlist_file() -> PathBuf {
    std::env::var_os("SEQUOIA_YT_PLAYLIST_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| config_dir().join("yt_playlist.json"))
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

// ── SSE Hub ─────────────────────────────────────────────────────────────────
struct SseClient {
    queue: Mutex<VecDeque<(String, String)>>,
    cv: Condvar,
}

impl SseClient {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(VecDeque::with_capacity(64)),
            cv: Condvar::new(),
        })
    }

    fn push(&self, event: String, data: String) {
        let mut q = self.queue.lock().unwrap();
        if q.len() >= 64 {
            q.pop_front();
        }
        q.push_back((event, data));
        self.cv.notify_one();
    }

    fn pop_timeout(&self, timeout: Duration) -> Option<(String, String)> {
        let mut q = self.queue.lock().unwrap();
        if let Some(item) = q.pop_front() {
            return Some(item);
        }
        let (mut q, _) = self.cv.wait_timeout(q, timeout).unwrap();
        q.pop_front()
    }
}

struct EventHub {
    clients: Mutex<Vec<Arc<SseClient>>>,
}

impl EventHub {
    fn new() -> Self {
        Self {
            clients: Mutex::new(Vec::new()),
        }
    }

    fn subscribe(&self) -> Arc<SseClient> {
        let c = SseClient::new();
        self.clients.lock().unwrap().push(Arc::clone(&c));
        c
    }

    fn unsubscribe(&self, client: &Arc<SseClient>) {
        let mut list = self.clients.lock().unwrap();
        list.retain(|c| !Arc::ptr_eq(c, client));
    }

    fn broadcast(&self, event: &str, payload: &Value) {
        let data = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
        let clients = self.clients.lock().unwrap().clone();
        for c in clients {
            c.push(event.to_string(), data.clone());
        }
    }
}

// ── Play control signals ────────────────────────────────────────────────────
struct PlayControl {
    stop: AtomicBool,
    paused: Mutex<bool>,
    pause_cv: Condvar,
}

impl PlayControl {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            paused: Mutex::new(false),
            pause_cv: Condvar::new(),
        })
    }

    fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let mut p = self.paused.lock().unwrap();
        *p = false;
        self.pause_cv.notify_all();
    }

    fn set_paused(&self, val: bool) {
        let mut p = self.paused.lock().unwrap();
        *p = val;
        self.pause_cv.notify_all();
    }

    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn wait_if_paused(&self) -> bool {
        let mut p = self.paused.lock().unwrap();
        if !*p {
            return false;
        }
        while *p && !self.is_stopped() {
            let (guard, _) = self
                .pause_cv
                .wait_timeout(p, Duration::from_millis(250))
                .unwrap();
            p = guard;
        }
        true
    }
}

// ── Daemon State ────────────────────────────────────────────────────────────
struct DaemonState {
    status: String,
    searching: bool,
    track: Option<TrackItem>,
    position: f64,
    duration: f64,
    is_live: bool,
    volume: i32,
    quality: String, // "hifi" | "fast"
    results: Vec<TrackItem>,
    playlist: Vec<TrackItem>,
    playlist_index: i64,
    loop_mode: bool,
    shuffle: bool,
    radio_stations: Vec<RadioStation>,
    radio_favorites: Vec<RadioStation>,
    radio_searching: bool,
    radio_query: String,
    downloads: HashMap<String, Value>,
    library: Vec<TrackItem>,
    prefetching: HashSet<String>,
    error: Option<String>,
    search_seq: u64,
    radio_seq: u64,
    bands: [f64; NUM_BANDS],
    bass: f64,
    mid: f64,
    treble: f64,
    energy: f64,
    play_id: u64,
    control: Arc<PlayControl>,
    active_mpv_sock: String,
    next_shuffle_index: Option<usize>,
    ytdlp_proc: Option<Child>,
    ffmpeg_proc: Option<Child>,
    mpv_proc: Option<Child>,
}

impl DaemonState {
    fn zero_viz(&mut self) {
        self.bands = [0.0; NUM_BANDS];
        self.bass = 0.0;
        self.mid = 0.0;
        self.treble = 0.0;
        self.energy = 0.0;
    }

    fn snapshot_json(&self) -> Value {
        json!({
            "status": self.status,
            "searching": self.searching,
            "track": self.track,
            "position": round2(self.position),
            "duration": round2(self.duration),
            "is_live": self.is_live,
            "volume": self.volume,
            "quality": self.quality,
            "results": self.results,
            "playlist": self.playlist,
            "playlist_index": self.playlist_index,
            "loop": self.loop_mode,
            "shuffle": self.shuffle,
            "radio_stations": self.radio_stations,
            "radio_favorites": self.radio_favorites,
            "radio_searching": self.radio_searching,
            "radio_query": self.radio_query,
            "downloads": self.downloads,
            "library": self.library,
            "error": self.error,
            "bands": self.bands,
            "bass": self.bass,
            "mid": self.mid,
            "treble": self.treble,
            "energy": self.energy,
            "search_seq": self.search_seq,
            "radio_seq": self.radio_seq,
        })
    }

    fn save_playlist(&self) {
        let path = playlist_file();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let payload = json!({
            "items": self.playlist,
            "index": self.playlist_index,
            "loop": self.loop_mode,
            "shuffle": self.shuffle,
            "quality": self.quality,
            "radio_favorites": self.radio_favorites,
        });
        if let Ok(pretty) = serde_json::to_string_pretty(&payload) {
            let tmp = path.with_extension("tmp");
            if fs::write(&tmp, format!("{}\n", pretty)).is_ok() {
                let _ = fs::rename(&tmp, &path);
            }
        }
    }
}

struct YouTubeAudioDaemon {
    state: Mutex<DaemonState>,
    hub: EventHub,
    rng_seed: AtomicU64,
    yt_worker: Arc<YtWorker>,
    stream_cache: Mutex<HashMap<StreamCacheKey, ResolvedStream>>,
    inflight_resolves: Mutex<HashMap<StreamCacheKey, InflightResolve>>,
}

impl YouTubeAudioDaemon {
    fn new() -> Arc<Self> {
        let mut st = DaemonState {
            status: "idle".to_string(),
            searching: false,
            track: None,
            position: 0.0,
            duration: 0.0,
            is_live: false,
            volume: 80,
            quality: "hifi".to_string(),
            results: Vec::new(),
            playlist: Vec::new(),
            playlist_index: -1,
            loop_mode: false,
            shuffle: false,
            radio_stations: curated_radio_stations(),
            radio_favorites: Vec::new(),
            radio_searching: false,
            radio_query: String::new(),
            downloads: HashMap::new(),
            library: scan_music_library(),
            prefetching: HashSet::new(),
            error: None,
            search_seq: 0,
            radio_seq: 0,
            bands: [0.0; NUM_BANDS],
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            energy: 0.0,
            play_id: 0,
            control: PlayControl::new(),
            active_mpv_sock: String::new(),
            next_shuffle_index: None,
            ytdlp_proc: None,
            ffmpeg_proc: None,
            mpv_proc: None,
        };
        Self::load_playlist_into(&mut st);
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(42);
        let daemon = Arc::new(Self {
            state: Mutex::new(st),
            hub: EventHub::new(),
            rng_seed: AtomicU64::new(seed),
            yt_worker: Arc::new(YtWorker::new()),
            stream_cache: Mutex::new(HashMap::new()),
            inflight_resolves: Mutex::new(HashMap::new()),
        });

        // Pre-warm the single persistent Python worker asynchronously so the first play/search is fast.
        let worker_warm = Arc::clone(&daemon.yt_worker);
        thread::spawn(move || worker_warm.warm());

        // Reap the worker if completely idle for 10 minutes to keep memory light on 8 GB M1.
        let daemon_reap = Arc::downgrade(&daemon);
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(60));
            let Some(d) = daemon_reap.upgrade() else {
                break;
            };
            let is_idle = {
                let st = d.state.lock().unwrap();
                st.status == "idle" && !st.searching
            };
            if is_idle {
                d.yt_worker.reap_if_idle(WORKER_IDLE_REAP);
            }
        });

        daemon
    }

    fn sanitize_item(v: &Value) -> Option<TrackItem> {
        let raw_url = v.get("url").and_then(|x| x.as_str()).unwrap_or("");
        let url = normalize_url(raw_url);
        if url.is_empty() {
            return None;
        }
        let id = v
            .get("id")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| extract_cache_key(&url));
        let duration = v
            .get("duration")
            .and_then(|x| x.as_f64())
            .unwrap_or(0.0)
            .max(0.0);
        let source = v
            .get("source")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if Path::new(&url).is_file() {
                    "local".to_string()
                } else {
                    "youtube".to_string()
                }
            });
        let thumbnail = v
            .get("thumbnail")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .or_else(|| {
                if source == "youtube" {
                    youtube_thumbnail(&id)
                } else {
                    None
                }
            });
        let bitrate = v
            .get("bitrate")
            .and_then(|x| x.as_u64())
            .map(|b| b as u32);
        let codec = v
            .get("codec")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        Some(TrackItem {
            id,
            title: v
                .get("title")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Sin título")
                .to_string(),
            channel: v
                .get("channel")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("YouTube")
                .to_string(),
            duration,
            url,
            thumbnail,
            source,
            bitrate,
            codec,
        })
    }

    fn load_playlist_into(st: &mut DaemonState) {
        let path = playlist_file();
        let Ok(raw) = fs::read_to_string(&path) else {
            return;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        if let Some(arr) = val.get("items").and_then(|v| v.as_array()) {
            for r in arr {
                if let Some(san) = Self::sanitize_item(r) {
                    if seen.insert(san.id.clone()) {
                        items.push(san);
                    }
                }
            }
        }
        let idx = val.get("index").and_then(|v| v.as_i64()).unwrap_or(-1);
        st.playlist_index = if idx >= 0 && (idx as usize) < items.len() {
            idx
        } else {
            -1
        };
        st.playlist = items;
        st.loop_mode = val.get("loop").and_then(|v| v.as_bool()).unwrap_or(false);
        st.shuffle = val.get("shuffle").and_then(|v| v.as_bool()).unwrap_or(false);
        if let Some(q) = val.get("quality").and_then(|v| v.as_str()) {
            if q == "fast" || q == "hifi" {
                st.quality = q.to_string();
            }
        }
        if let Some(rf) = val.get("radio_favorites") {
            if let Ok(favs) = serde_json::from_value::<Vec<RadioStation>>(rf.clone()) {
                st.radio_favorites = favs;
            }
        }
    }

    fn snapshot(&self) -> Value {
        self.state.lock().unwrap().snapshot_json()
    }

    fn broadcast_state(&self) {
        let snap = self.snapshot();
        self.hub.broadcast("state", &snap);
    }

    fn take_procs(&self) -> (Option<Child>, Option<Child>, Option<Child>, String) {
        let mut st = self.state.lock().unwrap();
        let yt = st.ytdlp_proc.take();
        let ff = st.ffmpeg_proc.take();
        let mv = st.mpv_proc.take();
        let sock = std::mem::take(&mut st.active_mpv_sock);
        (yt, ff, mv, sock)
    }

    fn kill_procs_async(&self) {
        let (mut yt, mut ff, mut mv, sock) = self.take_procs();
        if yt.is_none() && ff.is_none() && mv.is_none() && sock.is_empty() {
            return;
        }
        send_sigterm(&mut yt);
        send_sigterm(&mut ff);
        send_sigterm(&mut mv);
        thread::spawn(move || {
            terminate_children_parallel(yt, ff, mv, sock);
        });
    }

    fn kill_procs_sync(&self) {
        let (yt, ff, mv, sock) = self.take_procs();
        terminate_children_parallel(yt, ff, mv, sock);
    }

    fn shutdown(&self) {
        {
            let mut st = self.state.lock().unwrap();
            st.play_id += 1;
            st.control.request_stop();
        }
        self.kill_procs_sync();
        self.yt_worker.shutdown();
    }

    fn resolve_stream_cached(&self, url: &str, quality: &str) -> Result<ResolvedStream, String> {
        let q = if quality == "fast" { "fast" } else { "hifi" };
        let key: StreamCacheKey = (extract_cache_key(url), q.to_string());

        {
            let mut cache = self.stream_cache.lock().unwrap();
            cache.retain(|_, v| v.resolved_at.elapsed() < STREAM_CACHE_TTL);
            if let Some(hit) = cache.get(&key) {
                return Ok(hit.clone());
            }
        }

        let (waiter, is_leader) = {
            let mut inflight = self.inflight_resolves.lock().unwrap();
            if let Some(existing) = inflight.get(&key) {
                (Arc::clone(existing), false)
            } else {
                let w: InflightResolve = Arc::new((Mutex::new(None), Condvar::new()));
                inflight.insert(key.clone(), Arc::clone(&w));
                (w, true)
            }
        };

        if !is_leader {
            let (lock, cv) = &*waiter;
            let deadline = Instant::now() + Duration::from_secs(12);
            let mut guard = lock.lock().unwrap();
            while guard.is_none() {
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    return Err("Timeout esperando resolución en curso".to_string());
                }
                let (g, _) = cv.wait_timeout(guard, rem).unwrap();
                guard = g;
            }
            return guard
                .clone()
                .unwrap_or_else(|| Err("Resolución en curso fallida".to_string()));
        }

        let result = self.yt_worker.resolve(url, q);
        if let Ok(ref rs) = result {
            let mut cache = self.stream_cache.lock().unwrap();
            cache.retain(|_, v| v.resolved_at.elapsed() < STREAM_CACHE_TTL);
            if cache.len() >= STREAM_CACHE_MAX_ENTRIES {
                if let Some(oldest_key) = cache
                    .iter()
                    .min_by_key(|(_, v)| v.resolved_at)
                    .map(|(k, _)| k.clone())
                {
                    cache.remove(&oldest_key);
                }
            }
            cache.insert(key.clone(), rs.clone());
        }

        {
            let mut inflight = self.inflight_resolves.lock().unwrap();
            inflight.remove(&key);
        }
        {
            let (lock, cv) = &*waiter;
            *lock.lock().unwrap() = Some(result.clone());
            cv.notify_all();
        }
        result
    }

    fn invalidate_stream_cache(&self, url: &str, quality: &str) {
        let q = if quality == "fast" { "fast" } else { "hifi" };
        let key: StreamCacheKey = (extract_cache_key(url), q.to_string());
        self.stream_cache.lock().unwrap().remove(&key);
    }

    fn pre_resolve_results(self: &Arc<Self>, results: Vec<TrackItem>, quality: String, seq: u64) {
        let daemon = Arc::clone(self);
        thread::spawn(move || {
            for item in results.into_iter().take(2) {
                if daemon.state.lock().unwrap().search_seq != seq {
                    break;
                }
                if item.source != "youtube" {
                    continue;
                }
                let key = extract_cache_key(&item.url);
                if find_downloaded_file_for_id(&key).is_some() {
                    continue;
                }
                let cached = audio_cache_dir().join(format!("{}.audio", key));
                if cached.is_file() && fs::metadata(&cached).map(|m| m.len() > 0).unwrap_or(false) {
                    continue;
                }
                let _ = daemon.resolve_stream_cached(&item.url, &quality);
            }
        });
    }

    fn next_rand(&self, bound: usize) -> usize {
        let mut x = self.rng_seed.load(Ordering::Relaxed);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_seed.store(x, Ordering::Relaxed);
        (x as usize) % bound.max(1)
    }

    fn search(self: &Arc<Self>, query: &str) -> Value {
        let q = query.trim();
        if q.is_empty() {
            return json!({"mode": "empty", "state": self.snapshot()});
        }
        let q_low = q.to_lowercase();
        if q_low.starts_with("radio:") {
            let rq = q[6..].trim();
            return self.search_radio(rq, None);
        }

        if is_youtube_playlist_url(q) {
            let url = normalize_url(q);
            {
                let mut st = self.state.lock().unwrap();
                st.searching = true;
                st.error = None;
            }
            self.broadcast_state();

            return match self.yt_worker.fetch_playlist(&url, 25) {
                Ok(items) if !items.is_empty() => {
                    let count = items.len();
                    let (first_track, first_idx) = {
                        let mut st = self.state.lock().unwrap();
                        st.searching = false;
                        let mut existing: HashSet<String> =
                            st.playlist.iter().map(|p| p.id.clone()).collect();
                        let mut first_new: Option<usize> = None;
                        for item in items {
                            if existing.insert(item.id.clone()) {
                                if first_new.is_none() {
                                    first_new = Some(st.playlist.len());
                                }
                                st.playlist.push(item);
                            }
                        }
                        let idx = first_new.unwrap_or(0);
                        st.playlist_index = idx as i64;
                        st.save_playlist();
                        st.search_seq += 1;
                        st.error = None;
                        (st.playlist[idx].clone(), idx)
                    };
                    self.play_full(
                        &first_track.url,
                        Some(&first_track.title),
                        Some(&first_track.channel),
                        Some(first_track.duration),
                        0.0,
                        false,
                        Some(&first_track.id),
                        Some(first_idx),
                        Some(&first_track.source),
                        first_track.thumbnail.as_deref(),
                        first_track.bitrate,
                        first_track.codec.as_deref(),
                        false,
                    );
                    json!({"mode": "playlist", "count": count, "state": self.snapshot()})
                }
                Ok(_) => {
                    let msg = "La playlist está vacía o no se pudo leer";
                    {
                        let mut st = self.state.lock().unwrap();
                        st.searching = false;
                        st.error = Some(msg.to_string());
                    }
                    self.broadcast_state();
                    json!({"mode": "error", "error": msg, "state": self.snapshot()})
                }
                Err(e) => {
                    let msg: String = e.chars().take(140).collect();
                    {
                        let mut st = self.state.lock().unwrap();
                        st.searching = false;
                        st.error = Some(msg.clone());
                    }
                    self.broadcast_state();
                    json!({"mode": "error", "error": msg, "state": self.snapshot()})
                }
            };
        }

        if is_youtube_url(q) {
            let url = normalize_url(q);
            self.play(&url, None, None, None, 0.0, false, None, None);
            return json!({"mode": "play", "state": self.snapshot()});
        }

        {
            let mut st = self.state.lock().unwrap();
            st.searching = true;
            st.error = None;
        }
        self.broadcast_state();

        match self.yt_worker.search(q, 6) {
            Ok(results) => {
                let (seq, quality) = {
                    let mut st = self.state.lock().unwrap();
                    st.searching = false;
                    st.results = results.clone();
                    st.search_seq += 1;
                    st.error = if results.is_empty() {
                        Some("Sin resultados para esa búsqueda".to_string())
                    } else {
                        None
                    };
                    (st.search_seq, st.quality.clone())
                };
                self.broadcast_state();
                if !results.is_empty() {
                    self.pre_resolve_results(results.clone(), quality, seq);
                }
                json!({"mode": "results", "results": results, "state": self.snapshot()})
            }
            Err(e) => {
                let msg: String = e.chars().take(140).collect();
                {
                    let mut st = self.state.lock().unwrap();
                    st.searching = false;
                    st.error = Some(msg.clone());
                }
                self.broadcast_state();
                json!({"mode": "error", "error": msg, "state": self.snapshot()})
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn play(
        self: &Arc<Self>,
        url: &str,
        title: Option<&str>,
        channel: Option<&str>,
        duration: Option<f64>,
        start_pos: f64,
        reuse_stream: bool,
        track_id: Option<&str>,
        playlist_index: Option<usize>,
    ) -> Value {
        self.play_full(
            url,
            title,
            channel,
            duration,
            start_pos,
            reuse_stream,
            track_id,
            playlist_index,
            None,
            None,
            None,
            None,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn play_full(
        self: &Arc<Self>,
        url: &str,
        title: Option<&str>,
        channel: Option<&str>,
        duration: Option<f64>,
        start_pos: f64,
        reuse_stream: bool,
        track_id: Option<&str>,
        playlist_index: Option<usize>,
        source_opt: Option<&str>,
        thumb_opt: Option<&str>,
        bitrate_opt: Option<u32>,
        codec_opt: Option<&str>,
        force_live: bool,
    ) -> Value {
        let url = normalize_url(url);
        let key_id = track_id
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| extract_cache_key(&url));

        let inferred_source = source_opt
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if Path::new(&url).is_file() {
                    "local".to_string()
                } else {
                    "youtube".to_string()
                }
            });

        let play_id = {
            let mut st = self.state.lock().unwrap();
            st.play_id += 1;
            let pid = st.play_id;
            st.control.request_stop();
            st.status = "loading".to_string();
            st.error = None;
            st.position = start_pos.max(0.0);
            st.zero_viz();

            if let Some(pidx) = playlist_index {
                if pidx < st.playlist.len() {
                    st.playlist_index = pidx as i64;
                    st.save_playlist();
                }
            } else if inferred_source != "radio" {
                if let Some(matched) = st
                    .playlist
                    .iter()
                    .position(|p| p.id == key_id || p.url == url)
                {
                    if matched as i64 != st.playlist_index {
                        st.playlist_index = matched as i64;
                        st.save_playlist();
                    }
                }
            }

            if !reuse_stream {
                st.is_live = force_live || inferred_source == "radio";
                st.duration = if st.is_live {
                    0.0
                } else {
                    duration.unwrap_or(0.0).max(0.0)
                };
                let url_changed = st
                    .track
                    .as_ref()
                    .map(|t| t.url != url)
                    .unwrap_or(true);
                if title.is_some() || url_changed {
                    let thumb = thumb_opt
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .or_else(|| {
                            if inferred_source == "youtube" {
                                youtube_thumbnail(&key_id)
                            } else {
                                None
                            }
                        });
                    st.track = Some(TrackItem {
                        id: key_id,
                        title: title
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Cargando…")
                            .to_string(),
                        channel: channel
                            .filter(|s| !s.is_empty())
                            .unwrap_or(if inferred_source == "radio" {
                                "Radio en vivo"
                            } else if inferred_source == "local" {
                                "Local"
                            } else {
                                "YouTube"
                            })
                            .to_string(),
                        duration: st.duration,
                        url: url.clone(),
                        thumbnail: thumb,
                        source: inferred_source,
                        bitrate: bitrate_opt,
                        codec: codec_opt.map(|s| s.to_string()),
                    });
                }
            }
            pid
        };
        self.broadcast_state();
        self.kill_procs_async();

        let ctrl = {
            let mut st = self.state.lock().unwrap();
            if play_id != st.play_id {
                return st.snapshot_json();
            }
            let c = PlayControl::new();
            st.control = Arc::clone(&c);
            c
        };

        let daemon = Arc::clone(self);
        thread::spawn(move || {
            daemon.playback_worker(play_id, url, start_pos.max(0.0), ctrl);
        });
        self.snapshot()
    }

    fn spawn_metadata_fetch(self: &Arc<Self>, play_id: u64, url: String, ctrl: Arc<PlayControl>) {
        let daemon = Arc::clone(self);
        thread::spawn(move || {
            if let Ok(info) = fetch_metadata(&url) {
                if ctrl.is_stopped() {
                    return;
                }
                let updated = {
                    let mut st = daemon.state.lock().unwrap();
                    if st.play_id != play_id || ctrl.is_stopped() {
                        false
                    } else {
                        st.is_live = info.is_live;
                        if info.duration > 0.0 || info.is_live {
                            st.duration = info.duration;
                        }
                        st.track = Some(TrackItem {
                            id: info.id,
                            title: info.title,
                            channel: info.channel,
                            duration: st.duration,
                            url: info.webpage_url,
                            thumbnail: info.thumbnail,
                            source: "youtube".to_string(),
                            bitrate: None,
                            codec: None,
                        });
                        true
                    }
                };
                if updated {
                    daemon.broadcast_state();
                }
            }
        });
    }

    fn maybe_prefetch_next(self: &Arc<Self>, play_id: u64) {
        let (next_item, quality) = {
            let mut st = self.state.lock().unwrap();
            if st.play_id != play_id || st.playlist.is_empty() {
                return;
            }
            let nxt = if st.shuffle {
                let n = st.playlist.len();
                if n <= 1 {
                    return;
                }
                let chosen = match st.next_shuffle_index {
                    Some(i) if i < n && i as i64 != st.playlist_index => i,
                    _ => {
                        let choices: Vec<usize> = (0..n)
                            .filter(|&i| i as i64 != st.playlist_index)
                            .collect();
                        let pick = choices[self.next_rand(choices.len())];
                        st.next_shuffle_index = Some(pick);
                        pick
                    }
                };
                st.playlist[chosen].clone()
            } else {
                let nxt_idx = st.playlist_index + 1;
                if nxt_idx >= 0 && (nxt_idx as usize) < st.playlist.len() {
                    st.playlist[nxt_idx as usize].clone()
                } else if st.loop_mode && !st.playlist.is_empty() && st.playlist_index >= 0 {
                    st.playlist[0].clone()
                } else {
                    return;
                }
            };
            if nxt.source != "youtube" {
                return;
            }
            let key = extract_cache_key(&nxt.url);
            if find_downloaded_file_for_id(&key).is_some() {
                return;
            }
            let cached = audio_cache_dir().join(format!("{}.audio", key));
            if cached.is_file() && fs::metadata(&cached).map(|m| m.len() > 0).unwrap_or(false) {
                return;
            }
            if !st.prefetching.insert(key) {
                return;
            }
            (nxt, st.quality.clone())
        };

        let daemon = Arc::clone(self);
        thread::spawn(move || {
            let dir = audio_cache_dir();
            let _ = fs::create_dir_all(&dir);
            let key = extract_cache_key(&next_item.url);
            let part = dir.join(format!("{}.pre.part", key));
            let final_path = dir.join(format!("{}.audio", key));

            // Fast path: resolve via warm YtWorker and download directly with ureq.
            let mut fast_ok = false;
            if let Ok(resolved) = daemon.resolve_stream_cached(&next_item.url, &quality) {
                if !resolved.is_live {
                    let agent = make_http_agent();
                    let mut req = agent.get(&resolved.stream_url);
                    for (k, v) in &resolved.headers {
                        req = req.set(k, v);
                    }
                    if let Ok(resp) = req.call() {
                        if resp.status() == 200 || resp.status() == 206 {
                            let expected_len = resp
                                .header("content-length")
                                .and_then(|s| s.parse::<u64>().ok())
                                .or(resolved.content_length);
                            let within_limit = expected_len
                                .map(|el| el <= MAX_CACHE_BYTES as u64)
                                .unwrap_or(true);
                            if within_limit {
                                let mut reader = resp.into_reader();
                                let mut total = 0usize;
                                let mut overflow = false;
                                let mut clean_eof = false;
                                if let Ok(mut fp) = File::create(&part) {
                                    let mut buf = [0u8; 32768];
                                    loop {
                                        match reader.read(&mut buf) {
                                            Ok(0) => {
                                                clean_eof = true;
                                                break;
                                            }
                                            Ok(n) => {
                                                if total + n > MAX_CACHE_BYTES {
                                                    overflow = true;
                                                    break;
                                                }
                                                if fp.write_all(&buf[..n]).is_err() {
                                                    break;
                                                }
                                                total += n;
                                            }
                                            Err(_) => break,
                                        }
                                    }
                                    let _ = fp.flush();
                                }
                                let len_ok =
                                    expected_len.map(|el| total as u64 >= el).unwrap_or(true);
                                if clean_eof && !overflow && total > 0 && len_ok {
                                    if fs::rename(&part, &final_path).is_ok() {
                                        prune_audio_cache();
                                        fast_ok = true;
                                    } else {
                                        let _ = fs::remove_file(&part);
                                    }
                                } else {
                                    let _ = fs::remove_file(&part);
                                }
                            }
                        } else if matches!(resp.status(), 403 | 410) {
                            daemon.invalidate_stream_cache(&next_item.url, &quality);
                        }
                    } else {
                        daemon.invalidate_stream_cache(&next_item.url, &quality);
                    }
                }
            }

            if !fast_ok {
                let mut cmd = Command::new("yt-dlp");
                cmd.env("PATH", enriched_path())
                    .args(["-q", "--no-warnings", "--no-playlist"]);
                if quality == "fast" {
                    cmd.args(["-f", "bestaudio[abr<=128]/bestaudio/best"]);
                } else {
                    cmd.args([
                        "-f",
                        "bestaudio[acodec=opus]/bestaudio[ext=webm]/bestaudio[ext=m4a]/bestaudio/best",
                    ]);
                }
                cmd.args(["-o", &part.to_string_lossy(), &next_item.url]);
                let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
                if ok
                    && part.is_file()
                    && fs::metadata(&part)
                        .map(|m| m.len() > 0 && m.len() <= MAX_CACHE_BYTES as u64)
                        .unwrap_or(false)
                {
                    if fs::rename(&part, &final_path).is_ok() {
                        prune_audio_cache();
                    } else {
                        let _ = fs::remove_file(&part);
                    }
                } else {
                    let _ = fs::remove_file(&part);
                }
            }

            daemon.state.lock().unwrap().prefetching.remove(&key);
        });
    }

    fn playback_worker(self: &Arc<Self>, play_id: u64, url: String, start_pos: f64, ctrl: Arc<PlayControl>) {
        let mut cache_part: Option<PathBuf> = None;
        let mut should_auto_advance = false;
        let path_env = enriched_path();

        let cache_dir_path = audio_cache_dir();
        let _ = fs::create_dir_all(&cache_dir_path);

        let (is_live, mut need_meta, source, quality, track_id) = {
            let st = self.state.lock().unwrap();
            let title = st.track.as_ref().map(|t| t.title.as_str()).unwrap_or("");
            let src = st
                .track
                .as_ref()
                .map(|t| t.source.clone())
                .unwrap_or_else(|| "youtube".to_string());
            let tid = st
                .track
                .as_ref()
                .map(|t| t.id.clone())
                .unwrap_or_else(|| extract_cache_key(&url));
            (
                st.is_live,
                src == "youtube" && (title.is_empty() || title == "Cargando…"),
                src,
                st.quality.clone(),
                tid,
            )
        };

        let cache_key = extract_cache_key(&url);
        let cache_file = cache_dir_path.join(format!("{}.audio", cache_key));
        let local_override = if source == "local" || Path::new(&url).is_file() {
            Some(PathBuf::from(&url))
        } else if source == "youtube" {
            find_downloaded_file_for_id(&track_id).or_else(|| find_downloaded_file_for_id(&cache_key))
        } else {
            None
        };
        let is_radio = source == "radio";
        let use_cache = !is_radio
            && local_override.is_none()
            && cache_file.is_file()
            && fs::metadata(&cache_file).map(|m| m.len() > 0).unwrap_or(false);

        if need_meta && (use_cache || local_override.is_some() || is_live) {
            self.spawn_metadata_fetch(play_id, url.clone(), Arc::clone(&ctrl));
            need_meta = false;
        }

        if ctrl.is_stopped() || self.state.lock().unwrap().play_id != play_id {
            return;
        }
        let sock_path = mpv_sock_for_play(play_id);
        let _ = fs::remove_file(&sock_path);

        let mut ytdlp_child: Option<Child> = None;
        let mut ffmpeg_child: Option<Child>;
        let mut yt_stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let mut ff_stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));

        if let Some(ref local_path) = local_override {
            // Instant local playback (~/Music downloaded file)
            let mut ff_args = vec!["-hide_banner".to_string(), "-loglevel".into(), "error".into()];
            if start_pos > 0.0 && !is_live {
                ff_args.push("-ss".into());
                ff_args.push(format!("{:.2}", start_pos));
            }
            ff_args.extend([
                "-i".into(),
                local_path.to_string_lossy().into_owned(),
                "-vn".into(),
                "-f".into(),
                "s16le".into(),
                "-ac".into(),
                CHANNELS.to_string(),
                "-ar".into(),
                SAMPLE_RATE.to_string(),
                "pipe:1".into(),
            ]);
            ffmpeg_child = Command::new("ffmpeg")
                .env("PATH", &path_env)
                .args(&ff_args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .ok();
            if let Some(ref mut fp) = ffmpeg_child {
                ff_stderr_tail = spawn_stderr_drainer(fp.stderr.take());
            }
        } else if is_radio {
            // Direct low-latency live radio stream (bypasses yt-dlp completely)
            let ff_args = vec![
                "-hide_banner".to_string(),
                "-loglevel".into(),
                "error".into(),
                "-reconnect".into(),
                "1".into(),
                "-reconnect_streamed".into(),
                "1".into(),
                "-reconnect_delay_max".into(),
                "3".into(),
                "-probesize".into(),
                "32768".into(),
                "-analyzeduration".into(),
                "250000".into(),
                "-user_agent".into(),
                "SequoiaRadio/1.0".into(),
                "-i".into(),
                url.clone(),
                "-vn".into(),
                "-f".into(),
                "s16le".into(),
                "-ac".into(),
                CHANNELS.to_string(),
                "-ar".into(),
                SAMPLE_RATE.to_string(),
                "pipe:1".into(),
            ];
            ffmpeg_child = Command::new("ffmpeg")
                .env("PATH", &path_env)
                .args(&ff_args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .ok();
            if let Some(ref mut fp) = ffmpeg_child {
                ff_stderr_tail = spawn_stderr_drainer(fp.stderr.take());
            }
        } else if use_cache {
            let mut ff_args = vec!["-hide_banner".to_string(), "-loglevel".into(), "error".into()];
            if start_pos > 0.0 && !is_live {
                ff_args.push("-ss".into());
                ff_args.push(format!("{:.2}", start_pos));
            }
            ff_args.extend([
                "-i".into(),
                cache_file.to_string_lossy().into_owned(),
                "-vn".into(),
                "-f".into(),
                "s16le".into(),
                "-ac".into(),
                CHANNELS.to_string(),
                "-ar".into(),
                SAMPLE_RATE.to_string(),
                "pipe:1".into(),
            ]);
            ffmpeg_child = Command::new("ffmpeg")
                .env("PATH", &path_env)
                .args(&ff_args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .ok();
            if let Some(ref mut fp) = ffmpeg_child {
                ff_stderr_tail = spawn_stderr_drainer(fp.stderr.take());
            }
        } else {
            // Fast path: warm YtWorker (visionos, no ad-sleep, no deno JS) + direct ureq HTTP stream.
            let mut fast_ff: Option<Child> = None;
            if !is_live {
                if let Ok(resolved) = self.resolve_stream_cached(&url, &quality) {
                    if need_meta {
                        let updated = {
                            let mut st = self.state.lock().unwrap();
                            if st.play_id == play_id && !ctrl.is_stopped() {
                                st.is_live = resolved.is_live;
                                if resolved.duration > 0.0 || resolved.is_live {
                                    st.duration = resolved.duration;
                                }
                                st.track = Some(TrackItem {
                                    id: resolved.id.clone(),
                                    title: resolved.title.clone(),
                                    channel: resolved.channel.clone(),
                                    duration: st.duration,
                                    url: resolved.webpage_url.clone(),
                                    thumbnail: resolved.thumbnail.clone(),
                                    source: "youtube".to_string(),
                                    bitrate: None,
                                    codec: None,
                                });
                                true
                            } else {
                                false
                            }
                        };
                        if updated {
                            self.broadcast_state();
                        }
                        need_meta = false;
                    }

                    if ctrl.is_stopped() || self.state.lock().unwrap().play_id != play_id {
                        return;
                    }

                    if !resolved.is_live {
                        let agent = make_http_agent();
                        let mut req = agent.get(&resolved.stream_url);
                        for (k, v) in &resolved.headers {
                            req = req.set(k, v);
                        }
                        match req.call() {
                            Ok(resp) if resp.status() == 200 || resp.status() == 206 => {
                                let expected_len = resp
                                    .header("content-length")
                                    .and_then(|s| s.parse::<u64>().ok())
                                    .or(resolved.content_length);
                                let ff = spawn_ffmpeg_pipe(start_pos, false, &path_env);
                                if let Ok(mut ff_p) = ff {
                                    let ff_stdin = ff_p.stdin.take().unwrap();
                                    ff_stderr_tail = spawn_stderr_drainer(ff_p.stderr.take());
                                    let part =
                                        cache_dir_path.join(format!("{}.{}.part", cache_key, play_id));
                                    cache_part = Some(part.clone());
                                    spawn_cached_stream_pipeline(
                                        Box::new(resp.into_reader()),
                                        expected_len,
                                        ff_stdin,
                                        part,
                                        cache_file.clone(),
                                        Arc::clone(&ctrl),
                                    );
                                    fast_ff = Some(ff_p);
                                }
                            }
                            Ok(resp) => {
                                if matches!(resp.status(), 403 | 410) {
                                    self.invalidate_stream_cache(&url, &quality);
                                }
                            }
                            Err(_) => {
                                self.invalidate_stream_cache(&url, &quality);
                            }
                        }
                    }
                }
            }

            if let Some(ff_p) = fast_ff {
                ffmpeg_child = Some(ff_p);
            } else {
                // Fallback path: CLI yt-dlp -o - (handles live streams and any visionos fallback).
                if need_meta {
                    self.spawn_metadata_fetch(play_id, url.clone(), Arc::clone(&ctrl));
                }

                if ctrl.is_stopped() || self.state.lock().unwrap().play_id != play_id {
                    return;
                }

                let yt = spawn_ytdlp_cli_stream(&url, &quality, &path_env);
                let ff = spawn_ffmpeg_pipe(start_pos, is_live, &path_env);

                let (Ok(mut yt_p), Ok(mut ff_p)) = (yt, ff) else {
                    let mut st = self.state.lock().unwrap();
                    if st.play_id == play_id && !ctrl.is_stopped() {
                        st.status = "error".to_string();
                        st.error = Some("No se pudo iniciar yt-dlp o ffmpeg".to_string());
                        st.zero_viz();
                    }
                    drop(st);
                    self.broadcast_state();
                    return;
                };

                let yt_stdout = yt_p.stdout.take().unwrap();
                yt_stderr_tail = spawn_stderr_drainer(yt_p.stderr.take());
                let ff_stdin = ff_p.stdin.take().unwrap();
                ff_stderr_tail = spawn_stderr_drainer(ff_p.stderr.take());

                if !is_live {
                    let part = cache_dir_path.join(format!("{}.{}.part", cache_key, play_id));
                    cache_part = Some(part.clone());
                    spawn_cached_stream_pipeline(
                        Box::new(yt_stdout),
                        None,
                        ff_stdin,
                        part,
                        cache_file.clone(),
                        Arc::clone(&ctrl),
                    );
                } else {
                    // Live stream: direct tee
                    let ctrl_l = Arc::clone(&ctrl);
                    thread::spawn(move || {
                        let mut reader = yt_stdout;
                        let mut writer = ff_stdin;
                        let mut buf = [0u8; 32768];
                        while !ctrl_l.is_stopped() {
                            match reader.read(&mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    if writer.write_all(&buf[..n]).is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                    });
                }

                ytdlp_child = Some(yt_p);
                ffmpeg_child = Some(ff_p);
            }
        }

        let Some(mut ff_proc) = ffmpeg_child.take() else {
            let mut st = self.state.lock().unwrap();
            if st.play_id == play_id && !ctrl.is_stopped() {
                st.status = "error".to_string();
                st.error = Some("No se pudo iniciar ffmpeg".to_string());
                st.zero_viz();
            }
            drop(st);
            self.broadcast_state();
            return;
        };

        let mpv_spawn = Command::new("mpv")
            .env("PATH", &path_env)
            .args([
                "--no-video",
                "--no-terminal",
                "--really-quiet",
                "--cache=no",
                "--audio-buffer=0.06",
                "--demuxer=rawaudio",
                &format!("--demuxer-rawaudio-rate={}", SAMPLE_RATE),
                &format!("--demuxer-rawaudio-channels={}", CHANNELS),
                "--demuxer-rawaudio-format=s16le",
                &format!("--input-ipc-server={}", sock_path),
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        let Ok(mut mpv_proc) = mpv_spawn else {
            terminate_child(&mut ytdlp_child);
            let mut f_opt = Some(ff_proc);
            terminate_child(&mut f_opt);
            let mut st = self.state.lock().unwrap();
            if st.play_id == play_id && !ctrl.is_stopped() {
                st.status = "error".to_string();
                st.error = Some("No se pudo iniciar mpv".to_string());
                st.zero_viz();
            }
            drop(st);
            self.broadcast_state();
            return;
        };

        let mut ff_stdout = ff_proc.stdout.take().unwrap();
        let mut mpv_stdin = mpv_proc.stdin.take().unwrap();

        {
            let mut st = self.state.lock().unwrap();
            if ctrl.is_stopped() || st.play_id != play_id {
                drop(st);
                drop(mpv_stdin);
                terminate_child(&mut ytdlp_child);
                let mut f_opt = Some(ff_proc);
                terminate_child(&mut f_opt);
                let mut m_opt = Some(mpv_proc);
                terminate_child(&mut m_opt);
                return;
            }
            st.active_mpv_sock = sock_path.clone();
            st.ytdlp_proc = ytdlp_child;
            st.ffmpeg_proc = Some(ff_proc);
            st.mpv_proc = Some(mpv_proc);
        }

        let mut analyzer = BandAnalyzer::new();
        let mut chunks_sent = 0usize;
        let prefill = 2usize;
        let mut next_tick = Instant::now();
        let mut started_playing = false;
        let mut raw_buf = vec![0u8; CHUNK_BYTES];

        while !ctrl.is_stopped() {
            if self.state.lock().unwrap().play_id != play_id {
                break;
            }
            if ctrl.wait_if_paused() {
                next_tick = Instant::now();
                continue;
            }

            let mut filled = 0usize;
            while filled < CHUNK_BYTES {
                match ff_stdout.read(&mut raw_buf[filled..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => filled += n,
                }
            }
            if filled == 0 {
                break;
            }
            if filled < CHUNK_BYTES {
                raw_buf[filled..].fill(0);
            }
            if ctrl.is_stopped() || self.state.lock().unwrap().play_id != play_id {
                break;
            }

            if !started_playing {
                started_playing = true;
                next_tick = Instant::now();
                {
                    let mut st = self.state.lock().unwrap();
                    if st.play_id == play_id && !ctrl.is_stopped() {
                        st.status = "playing".to_string();
                        st.error = None;
                    }
                }
                self.broadcast_state();
                if !is_radio {
                    self.maybe_prefetch_next(play_id);
                }
            }

            let vol = self.state.lock().unwrap().volume;
            let (scaled, bands, bass, mid, treble, energy) =
                analyzer.analyze_and_scale(&raw_buf, vol);

            if mpv_stdin.write_all(&scaled).is_err() || mpv_stdin.flush().is_err() {
                break;
            }

            chunks_sent += 1;
            let pos = start_pos + (chunks_sent as f64) * CHUNK_DURATION;

            let is_playing = {
                let mut st = self.state.lock().unwrap();
                if st.play_id != play_id || ctrl.is_stopped() {
                    break;
                }
                if st.status == "playing" {
                    st.position = pos;
                    st.bands = bands;
                    st.bass = bass;
                    st.mid = mid;
                    st.treble = treble;
                    st.energy = energy;
                    true
                } else {
                    false
                }
            };

            if is_playing {
                self.hub.broadcast(
                    "viz",
                    &json!({
                        "b": bands,
                        "ba": bass,
                        "mi": mid,
                        "tr": treble,
                        "e": energy,
                        "p": round2(pos),
                    }),
                );
            }

            if chunks_sent > prefill {
                next_tick += Duration::from_secs_f64(CHUNK_DURATION);
                let now = Instant::now();
                if next_tick > now {
                    let sleep_d = next_tick - now;
                    thread::sleep(sleep_d.min(Duration::from_millis(50)));
                } else if now.duration_since(next_tick) > Duration::from_millis(200) {
                    next_tick = now;
                }
            }
        }

        drop(mpv_stdin);
        drop(ff_stdout);

        let (mut yt_done, mut ff_done, mut mpv_done) = {
            let mut st = self.state.lock().unwrap();
            if st.play_id == play_id {
                (
                    st.ytdlp_proc.take(),
                    st.ffmpeg_proc.take(),
                    st.mpv_proc.take(),
                )
            } else {
                (None, None, None)
            }
        };

        if !ctrl.is_stopped() && self.state.lock().unwrap().play_id == play_id {
            let yt_failed = if chunks_sent == 0 {
                wait_exit_brief(&mut yt_done, Duration::from_millis(600))
            } else {
                yt_done.as_mut().and_then(|p| p.try_wait().ok().flatten())
            }
            .map(|s| !s.success())
            .unwrap_or(false);
            let ff_failed = if chunks_sent == 0 {
                wait_exit_brief(&mut ff_done, Duration::from_millis(600))
            } else {
                ff_done.as_mut().and_then(|p| p.try_wait().ok().flatten())
            }
            .map(|s| !s.success())
            .unwrap_or(false);

            if chunks_sent == 0 && (yt_failed || ff_failed) {
                // Give drainer threads a brief moment to flush final stderr bytes
                thread::sleep(Duration::from_millis(30));
                let mut err_msg = String::new();
                if yt_failed {
                    let s = yt_stderr_tail.lock().unwrap().clone();
                    if let Some(last) = s.trim().lines().last() {
                        err_msg = last.to_string();
                    }
                }
                if err_msg.is_empty() {
                    let s = ff_stderr_tail.lock().unwrap().clone();
                    if let Some(last) = s.trim().lines().last() {
                        err_msg = last.to_string();
                    }
                }
                if err_msg.is_empty() {
                    err_msg = "Error decodificando el stream".to_string();
                }
                {
                    let mut st = self.state.lock().unwrap();
                    st.status = "error".to_string();
                    st.error = Some(err_msg.chars().take(140).collect());
                    st.zero_viz();
                }
                self.broadcast_state();
            } else {
                if let Some(ref mut m) = mpv_done {
                    let _ = m.try_wait();
                }
                {
                    let mut st = self.state.lock().unwrap();
                    st.status = "idle".to_string();
                    st.zero_viz();
                    if st.duration > 0.0 && st.position >= st.duration - 2.0 {
                        st.position = 0.0;
                    }
                    if chunks_sent > 0 && !st.playlist.is_empty() {
                        should_auto_advance = true;
                    }
                }
                self.broadcast_state();
            }
        }

        terminate_child(&mut yt_done);
        terminate_child(&mut ff_done);
        terminate_child(&mut mpv_done);
        if let Some(part) = cache_part {
            let _ = fs::remove_file(part);
        }
        if self.state.lock().unwrap().play_id == play_id {
            let _ = fs::remove_file(&sock_path);
        }

        if should_auto_advance && !ctrl.is_stopped() && self.state.lock().unwrap().play_id == play_id
        {
            let d = Arc::clone(self);
            thread::spawn(move || {
                d.next_track(true);
            });
        }
    }

    fn toggle(self: &Arc<Self>) -> Value {
        let (status, track, pos, alive, sock) = {
            let mut st = self.state.lock().unwrap();
            let ff_alive = st
                .ffmpeg_proc
                .as_mut()
                .map(|p| p.try_wait().ok().flatten().is_none())
                .unwrap_or(false);
            let mv_alive = st
                .mpv_proc
                .as_mut()
                .map(|p| p.try_wait().ok().flatten().is_none())
                .unwrap_or(false);
            (
                st.status.clone(),
                st.track.clone(),
                st.position,
                ff_alive && mv_alive,
                st.active_mpv_sock.clone(),
            )
        };

        if status == "playing" {
            send_mpv_ipc(&sock, json!(["set_property", "pause", true]));
            {
                let mut st = self.state.lock().unwrap();
                st.status = "paused".to_string();
                st.control.set_paused(true);
                st.zero_viz();
            }
            self.broadcast_state();
            return self.snapshot();
        }

        if status == "paused" {
            if alive {
                send_mpv_ipc(&sock, json!(["set_property", "pause", false]));
                {
                    let mut st = self.state.lock().unwrap();
                    st.status = "playing".to_string();
                    st.control.set_paused(false);
                }
                self.broadcast_state();
                return self.snapshot();
            } else if let Some(t) = track {
                return self.play(
                    &t.url,
                    Some(&t.title),
                    Some(&t.channel),
                    Some(t.duration),
                    pos,
                    true,
                    Some(&t.id),
                    None,
                );
            }
        }

        if matches!(status.as_str(), "idle" | "error") {
            if let Some(t) = track {
                return self.play(
                    &t.url,
                    Some(&t.title),
                    Some(&t.channel),
                    Some(t.duration),
                    0.0,
                    false,
                    Some(&t.id),
                    None,
                );
            }
        }

        self.snapshot()
    }

    fn stop(&self) -> Value {
        {
            let mut st = self.state.lock().unwrap();
            st.play_id += 1;
            st.control.request_stop();
            st.status = "idle".to_string();
            st.position = 0.0;
            st.error = None;
            st.zero_viz();
        }
        self.kill_procs_async();
        self.broadcast_state();
        self.snapshot()
    }

    fn seek(self: &Arc<Self>, position: Option<f64>, delta: Option<f64>) -> Value {
        let (track, is_live, dur, cur, status) = {
            let st = self.state.lock().unwrap();
            (
                st.track.clone(),
                st.is_live,
                st.duration,
                st.position,
                st.status.clone(),
            )
        };
        let Some(t) = track else {
            return self.snapshot();
        };
        if is_live || !matches!(status.as_str(), "playing" | "paused" | "loading") {
            return self.snapshot();
        }
        let mut target = if let Some(d) = delta {
            cur + d
        } else if let Some(p) = position {
            p
        } else {
            return self.snapshot();
        };
        if dur > 0.0 {
            target = target.clamp(0.0, (dur - 0.5).max(0.0));
        } else {
            target = target.max(0.0);
        }
        self.play(
            &t.url,
            Some(&t.title),
            Some(&t.channel),
            Some(dur),
            target,
            true,
            Some(&t.id),
            None,
        )
    }

    fn set_volume(&self, volume: Option<i64>, delta: Option<i64>) -> Value {
        {
            let mut st = self.state.lock().unwrap();
            let new_vol = if let Some(d) = delta {
                st.volume as i64 + d
            } else if let Some(v) = volume {
                v
            } else {
                return st.snapshot_json();
            };
            st.volume = new_vol.clamp(0, 100) as i32;
            if st.volume == 0 {
                st.zero_viz();
            }
        }
        self.broadcast_state();
        self.snapshot()
    }

    fn playlist_add(self: &Arc<Self>, body: &Value, play_if_idle: bool) -> Value {
        let Some(san) = Self::sanitize_item(body) else {
            return self.snapshot();
        };
        let (should_play, idx) = {
            let mut st = self.state.lock().unwrap();
            let idx = if let Some(ex) = st
                .playlist
                .iter()
                .position(|p| p.id == san.id || p.url == san.url)
            {
                ex
            } else {
                st.playlist.push(san.clone());
                st.save_playlist();
                st.playlist.len() - 1
            };
            let sp = play_if_idle && st.status == "idle" && st.track.is_none();
            (sp, idx)
        };
        if should_play {
            return self.play(
                &san.url,
                Some(&san.title),
                Some(&san.channel),
                Some(san.duration),
                0.0,
                false,
                Some(&san.id),
                Some(idx),
            );
        }
        self.broadcast_state();
        self.snapshot()
    }

    fn playlist_remove(&self, index: i64) -> Value {
        {
            let mut st = self.state.lock().unwrap();
            if index < 0 || (index as usize) >= st.playlist.len() {
                return st.snapshot_json();
            }
            st.playlist.remove(index as usize);
            st.next_shuffle_index = None;
            if index == st.playlist_index {
                st.playlist_index = -1;
            } else if index < st.playlist_index {
                st.playlist_index -= 1;
            }
            st.save_playlist();
        }
        self.broadcast_state();
        self.snapshot()
    }

    fn playlist_move(&self, src: i64, dst: i64) -> Value {
        {
            let mut st = self.state.lock().unwrap();
            let n = st.playlist.len() as i64;
            if src < 0 || dst < 0 || src >= n || dst >= n || src == dst {
                return st.snapshot_json();
            }
            let item = st.playlist.remove(src as usize);
            st.playlist.insert(dst as usize, item);
            st.next_shuffle_index = None;
            let cur = st.playlist_index;
            if cur == src {
                st.playlist_index = dst;
            } else if src < cur && cur <= dst {
                st.playlist_index -= 1;
            } else if dst <= cur && cur < src {
                st.playlist_index += 1;
            }
            st.save_playlist();
        }
        self.broadcast_state();
        self.snapshot()
    }

    fn playlist_clear(&self) -> Value {
        {
            let mut st = self.state.lock().unwrap();
            st.playlist.clear();
            st.playlist_index = -1;
            st.next_shuffle_index = None;
            st.save_playlist();
        }
        self.broadcast_state();
        self.snapshot()
    }

    fn playlist_set_mode(&self, loop_mode: Option<bool>, shuffle: Option<bool>) -> Value {
        {
            let mut st = self.state.lock().unwrap();
            if let Some(l) = loop_mode {
                st.loop_mode = l;
            }
            if let Some(sh) = shuffle {
                st.shuffle = sh;
                st.next_shuffle_index = None;
            }
            st.save_playlist();
        }
        self.broadcast_state();
        self.snapshot()
    }

    fn playlist_play_index(self: &Arc<Self>, index: i64) -> Value {
        let item = {
            let mut st = self.state.lock().unwrap();
            if index < 0 || (index as usize) >= st.playlist.len() {
                return st.snapshot_json();
            }
            st.playlist_index = index;
            st.save_playlist();
            st.playlist[index as usize].clone()
        };
        self.play_full(
            &item.url,
            Some(&item.title),
            Some(&item.channel),
            Some(item.duration),
            0.0,
            false,
            Some(&item.id),
            Some(index as usize),
            Some(&item.source),
            item.thumbnail.as_deref(),
            item.bitrate,
            item.codec.as_deref(),
            false,
        )
    }

    fn next_track(self: &Arc<Self>, auto: bool) -> Value {
        let (item, nxt) = {
            let mut st = self.state.lock().unwrap();
            let n = st.playlist.len();
            if n == 0 {
                return st.snapshot_json();
            }
            let nxt = if st.shuffle {
                if n == 1 {
                    st.next_shuffle_index = None;
                    0
                } else {
                    match st.next_shuffle_index.take() {
                        Some(i) if i < n && i as i64 != st.playlist_index => i,
                        _ => {
                            let choices: Vec<usize> = (0..n)
                                .filter(|&i| i as i64 != st.playlist_index)
                                .collect();
                            choices[self.next_rand(choices.len())]
                        }
                    }
                }
            } else {
                st.next_shuffle_index = None;
                let c = st.playlist_index + 1;
                if c < 0 || (c as usize) >= n {
                    if st.loop_mode || !auto {
                        0
                    } else {
                        return st.snapshot_json();
                    }
                } else {
                    c as usize
                }
            };
            st.playlist_index = nxt as i64;
            st.save_playlist();
            (st.playlist[nxt].clone(), nxt)
        };
        self.play_full(
            &item.url,
            Some(&item.title),
            Some(&item.channel),
            Some(item.duration),
            0.0,
            false,
            Some(&item.id),
            Some(nxt),
            Some(&item.source),
            item.thumbnail.as_deref(),
            item.bitrate,
            item.codec.as_deref(),
            false,
        )
    }

    fn search_radio(self: &Arc<Self>, query: &str, mode: Option<&str>) -> Value {
        {
            let mut st = self.state.lock().unwrap();
            st.radio_searching = true;
            st.radio_query = query.to_string();
            st.error = None;
        }
        self.broadcast_state();

        match search_radio_stations(query, mode) {
            Ok(stations) => {
                {
                    let mut st = self.state.lock().unwrap();
                    st.radio_searching = false;
                    st.radio_stations = stations.clone();
                    st.radio_seq += 1;
                    st.error = None;
                }
                self.broadcast_state();
                json!({"mode": "radio", "stations": stations, "state": self.snapshot()})
            }
            Err(e) => {
                let msg: String = e.chars().take(140).collect();
                {
                    let mut st = self.state.lock().unwrap();
                    st.radio_searching = false;
                    st.error = Some(msg.clone());
                }
                self.broadcast_state();
                json!({"mode": "error", "error": msg, "state": self.snapshot()})
            }
        }
    }

    fn play_radio(self: &Arc<Self>, body: &Value) -> Value {
        let url = body
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if url.is_empty() {
            return self.snapshot();
        }
        let name = body
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Radio en vivo");
        let id = body
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| extract_cache_key(url));
        let country = body.get("country").and_then(|v| v.as_str()).unwrap_or("");
        let tags = body.get("tags").and_then(|v| v.as_str()).unwrap_or("");
        let channel = match (country.is_empty(), tags.is_empty()) {
            (false, false) => format!("{} · {}", country, tags),
            (false, true) => country.to_string(),
            (true, false) => tags.to_string(),
            _ => "Radio en vivo".to_string(),
        };
        let bitrate = body.get("bitrate").and_then(|v| v.as_u64()).map(|b| b as u32);
        let codec = body.get("codec").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        let favicon = body
            .get("favicon")
            .and_then(|v| v.as_str())
            .filter(|s| s.starts_with("http"));

        self.play_full(
            url,
            Some(name),
            Some(&channel),
            Some(0.0),
            0.0,
            false,
            Some(&id),
            None,
            Some("radio"),
            favicon,
            bitrate,
            codec,
            true,
        )
    }

    fn toggle_radio_favorite(&self, body: &Value) -> Value {
        let Ok(station) = serde_json::from_value::<RadioStation>(body.clone()) else {
            return self.snapshot();
        };
        if station.url.trim().is_empty() {
            return self.snapshot();
        }
        {
            let mut st = self.state.lock().unwrap();
            if let Some(pos) = st
                .radio_favorites
                .iter()
                .position(|s| s.id == station.id || s.url == station.url)
            {
                st.radio_favorites.remove(pos);
            } else {
                st.radio_favorites.push(station);
            }
            st.save_playlist();
        }
        self.broadcast_state();
        self.snapshot()
    }

    fn start_download(self: &Arc<Self>, body: &Value) -> Value {
        let url = body
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if url.is_empty() || !url.starts_with("http") {
            return json!({"ok": false, "error": "URL inválida", "state": self.snapshot()});
        }
        let id = body
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| extract_cache_key(&url));
        let title = body
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Pista")
            .to_string();

        {
            let mut st = self.state.lock().unwrap();
            if let Some(existing) = st.downloads.get(&id) {
                if existing.get("status").and_then(|v| v.as_str()) == Some("downloading") {
                    return json!({"ok": true, "status": "downloading", "state": st.snapshot_json()});
                }
            }
            st.downloads.insert(
                id.clone(),
                json!({"status": "downloading", "title": title}),
            );
        }
        self.broadcast_state();

        let daemon = Arc::clone(self);
        thread::spawn(move || {
            match download_track_to_music(&url, &id) {
                Ok(path) => {
                    let lib = scan_music_library();
                    {
                        let mut st = daemon.state.lock().unwrap();
                        st.downloads.insert(
                            id.clone(),
                            json!({
                                "status": "done",
                                "title": title,
                                "path": path.to_string_lossy(),
                            }),
                        );
                        st.library = lib;
                    }
                    notify_macos("Sequoia Music", &format!("Descargada en ~/Music: {}", title));
                    daemon.broadcast_state();
                }
                Err(e) => {
                    let msg: String = e.chars().take(140).collect();
                    {
                        let mut st = daemon.state.lock().unwrap();
                        st.downloads.insert(
                            id.clone(),
                            json!({
                                "status": "error",
                                "title": title,
                                "error": msg,
                            }),
                        );
                    }
                    daemon.broadcast_state();
                }
            }
        });

        json!({"ok": true, "status": "downloading", "state": self.snapshot()})
    }

    fn refresh_library(&self) -> Value {
        let lib = scan_music_library();
        {
            let mut st = self.state.lock().unwrap();
            st.library = lib.clone();
        }
        self.broadcast_state();
        json!({
            "music_dir": yt::music_dir().to_string_lossy(),
            "library": lib,
        })
    }

    fn play_local(self: &Arc<Self>, path_str: &str, title_opt: Option<&str>) -> Value {
        let p = Path::new(path_str);
        if !p.is_file() || !is_local_audio_path(p) {
            return json!({"ok": false, "error": "Archivo de audio no válido", "state": self.snapshot()});
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Audio local");
        let title = title_opt
            .filter(|s| !s.is_empty())
            .unwrap_or(stem);
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_uppercase())
            .unwrap_or_else(|| "LOCAL".into());
        let id = extract_cache_key(path_str);
        self.play_full(
            path_str,
            Some(title),
            Some("~/Music"),
            Some(0.0),
            0.0,
            false,
            Some(&id),
            None,
            Some("local"),
            None,
            None,
            Some(&ext),
            false,
        )
    }

    fn update_settings(&self, body: &Value) -> Value {
        if let Some(q) = body.get("quality").and_then(|v| v.as_str()) {
            if q == "hifi" || q == "fast" {
                let mut st = self.state.lock().unwrap();
                st.quality = q.to_string();
                st.save_playlist();
            }
        }
        self.broadcast_state();
        self.snapshot()
    }

    fn prev_track(self: &Arc<Self>) -> Value {
        let (pos, status, is_live, n, cur) = {
            let st = self.state.lock().unwrap();
            (
                st.position,
                st.status.clone(),
                st.is_live,
                st.playlist.len(),
                st.playlist_index,
            )
        };
        if pos > 4.0 && matches!(status.as_str(), "playing" | "paused") && !is_live {
            return self.seek(Some(0.0), None);
        }
        if n == 0 {
            return self.snapshot();
        }
        let prv = if cur >= 0 {
            (cur - 1).rem_euclid(n as i64)
        } else {
            0
        };
        self.playlist_play_index(prv)
    }
}

// ── Minimal HTTP/1.1 + SSE server ───────────────────────────────────────────
fn write_json(stream: &mut TcpStream, code: u16, status_text: &str, payload: &Value) {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let header = format!(
        "HTTP/1.1 {} {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        code,
        status_text,
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

fn handle_client(mut stream: TcpStream, daemon: Arc<YouTubeAudioDaemon>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(cloned) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = req_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let path = parts[1].split('?').next().unwrap_or(parts[1]);

    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }

    if method == "OPTIONS" {
        let resp = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes());
        return;
    }

    if method == "GET" {
        match path {
            "/health" => {
                write_json(
                    &mut stream,
                    200,
                    "OK",
                    &json!({"ok": true, "numpy": true, "engine": "rust"}),
                );
            }
            "/api/state" => {
                write_json(&mut stream, 200, "OK", &daemon.snapshot());
            }
            "/api/radio/stations" => {
                let (stations, favorites) = {
                    let st = daemon.state.lock().unwrap();
                    (st.radio_stations.clone(), st.radio_favorites.clone())
                };
                write_json(
                    &mut stream,
                    200,
                    "OK",
                    &json!({
                        "curated": curated_radio_stations(),
                        "stations": stations,
                        "favorites": favorites,
                    }),
                );
            }
            "/api/library" => {
                write_json(&mut stream, 200, "OK", &daemon.refresh_library());
            }
            "/api/events" => {
                let _ = stream.set_read_timeout(None);
                let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                let client = daemon.hub.subscribe();
                let header = "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n\r\n";
                if stream.write_all(header.as_bytes()).is_ok() {
                    let init_data =
                        serde_json::to_string(&daemon.snapshot()).unwrap_or_else(|_| "{}".into());
                    let init_msg = format!("event: state\ndata: {}\n\n", init_data);
                    if stream.write_all(init_msg.as_bytes()).is_ok() && stream.flush().is_ok() {
                        loop {
                            let msg = match client.pop_timeout(Duration::from_secs(15)) {
                                Some((ev, data)) => format!("event: {}\ndata: {}\n\n", ev, data),
                                None => ": keepalive\n\n".to_string(),
                            };
                            if stream.write_all(msg.as_bytes()).is_err() || stream.flush().is_err()
                            {
                                break;
                            }
                        }
                    }
                }
                daemon.hub.unsubscribe(&client);
            }
            _ => {
                write_json(&mut stream, 404, "Not Found", &json!({"error": "Not found"}));
            }
        }
        return;
    }

    if method == "POST" {
        let mut body_bytes = vec![0u8; content_length.min(1024 * 1024)];
        if content_length > 0 {
            let _ = reader.read_exact(&mut body_bytes);
        }
        let body: Value = serde_json::from_slice(&body_bytes).unwrap_or_else(|_| json!({}));

        match path {
            "/api/search" => {
                let q = body.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let res = daemon.search(q);
                write_json(&mut stream, 200, "OK", &res);
            }
            "/api/play" => {
                let url = body
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if url.is_empty() {
                    write_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        &json!({"error": "Missing url"}),
                    );
                    return;
                }
                let state = daemon.play_full(
                    url,
                    body.get("title").and_then(|v| v.as_str()),
                    body.get("channel").and_then(|v| v.as_str()),
                    body.get("duration").and_then(|v| v.as_f64()),
                    0.0,
                    false,
                    body.get("id").and_then(|v| v.as_str()),
                    None,
                    body.get("source").and_then(|v| v.as_str()),
                    body.get("thumbnail").and_then(|v| v.as_str()),
                    body.get("bitrate").and_then(|v| v.as_u64()).map(|b| b as u32),
                    body.get("codec").and_then(|v| v.as_str()),
                    false,
                );
                write_json(&mut stream, 200, "OK", &state);
            }
            "/api/toggle" => write_json(&mut stream, 200, "OK", &daemon.toggle()),
            "/api/stop" => write_json(&mut stream, 200, "OK", &daemon.stop()),
            "/api/seek" => {
                let res = daemon.seek(
                    body.get("position").and_then(|v| v.as_f64()),
                    body.get("delta").and_then(|v| v.as_f64()),
                );
                write_json(&mut stream, 200, "OK", &res);
            }
            "/api/volume" => {
                let res = daemon.set_volume(
                    json_i64(body.get("volume")),
                    json_i64(body.get("delta")),
                );
                write_json(&mut stream, 200, "OK", &res);
            }
            "/api/playlist/add" => {
                let play_if_idle = body
                    .get("play_if_idle")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                write_json(
                    &mut stream,
                    200,
                    "OK",
                    &daemon.playlist_add(&body, play_if_idle),
                );
            }
            "/api/playlist/remove" => {
                let idx = json_i64(body.get("index")).unwrap_or(-1);
                write_json(&mut stream, 200, "OK", &daemon.playlist_remove(idx));
            }
            "/api/playlist/play" => {
                let idx = json_i64(body.get("index")).unwrap_or(-1);
                write_json(&mut stream, 200, "OK", &daemon.playlist_play_index(idx));
            }
            "/api/playlist/move" => {
                let src = json_i64(body.get("from")).unwrap_or(-1);
                let dst = json_i64(body.get("to")).unwrap_or(-1);
                write_json(&mut stream, 200, "OK", &daemon.playlist_move(src, dst));
            }
            "/api/playlist/clear" => write_json(&mut stream, 200, "OK", &daemon.playlist_clear()),
            "/api/playlist/mode" => {
                let res = daemon.playlist_set_mode(
                    body.get("loop").and_then(|v| v.as_bool()),
                    body.get("shuffle").and_then(|v| v.as_bool()),
                );
                write_json(&mut stream, 200, "OK", &res);
            }
            "/api/next" => write_json(&mut stream, 200, "OK", &daemon.next_track(false)),
            "/api/prev" => write_json(&mut stream, 200, "OK", &daemon.prev_track()),
            "/api/radio/search" => {
                let q = body.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let mode = body.get("mode").and_then(|v| v.as_str());
                write_json(&mut stream, 200, "OK", &daemon.search_radio(q, mode));
            }
            "/api/radio/play" => write_json(&mut stream, 200, "OK", &daemon.play_radio(&body)),
            "/api/radio/favorite" => {
                write_json(&mut stream, 200, "OK", &daemon.toggle_radio_favorite(&body))
            }
            "/api/download" => write_json(&mut stream, 200, "OK", &daemon.start_download(&body)),
            "/api/play-local" => {
                let p = body
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let title = body.get("title").and_then(|v| v.as_str());
                write_json(&mut stream, 200, "OK", &daemon.play_local(p, title));
            }
            "/api/settings" => write_json(&mut stream, 200, "OK", &daemon.update_settings(&body)),
            _ => write_json(&mut stream, 404, "Not Found", &json!({"error": "Not found"})),
        }
        return;
    }

    write_json(&mut stream, 404, "Not Found", &json!({"error": "Not found"}));
}

fn spawn_dj_udp_bridge(
    daemon: Arc<YouTubeAudioDaemon>,
    udp_port: u16,
    stop_flag: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let Ok(sock) = UdpSocket::bind((HOST, udp_port)) else {
            return;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
        let mut buf = [0u8; 4096];
        let mut dj_active = false;
        let mut last_pkt = Instant::now();
        let mut last_title = String::new();

        while !stop_flag.load(Ordering::Relaxed) {
            match sock.recv_from(&mut buf) {
                Ok((n, _)) => {
                    let Ok(val) = serde_json::from_slice::<Value>(&buf[..n]) else {
                        continue;
                    };
                    let msg_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if msg_type == "stop" {
                        if dj_active {
                            dj_active = false;
                            let mut st = daemon.state.lock().unwrap();
                            if st.track.as_ref().map(|t| t.source.as_str()) == Some("dj") {
                                st.status = "idle".to_string();
                                st.track = None;
                                st.is_live = false;
                                st.zero_viz();
                                let snap = st.snapshot_json();
                                drop(st);
                                daemon.hub.broadcast("state", &snap);
                            }
                        }
                        continue;
                    }
                    if msg_type != "viz" {
                        continue;
                    }
                    last_pkt = Instant::now();
                    let title = val
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Sequoia DJ Mix")
                        .to_string();
                    let bpm = val.get("bpm").and_then(|v| v.as_f64()).unwrap_or(120.0);
                    let mut bands = [0.0_f64; NUM_BANDS];
                    if let Some(arr) = val.get("b").and_then(|v| v.as_array()) {
                        for (i, v) in arr.iter().take(NUM_BANDS).enumerate() {
                            bands[i] = v.as_f64().unwrap_or(0.0);
                        }
                    }
                    let bass = val.get("ba").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let mid = val.get("mi").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let treble = val.get("tr").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let energy = val.get("e").and_then(|v| v.as_f64()).unwrap_or(0.0);

                    let mut emit_state: Option<Value> = None;
                    let mut emit_viz = false;
                    {
                        let mut st = daemon.state.lock().unwrap();
                        let cur_is_dj =
                            st.track.as_ref().map(|t| t.source.as_str()) == Some("dj");
                        if st.status != "playing" || cur_is_dj {
                            let need_state = !dj_active || !cur_is_dj || last_title != title;
                            st.status = "playing".to_string();
                            st.is_live = true;
                            st.position = 0.0;
                            st.duration = 0.0;
                            st.bands = bands;
                            st.bass = bass;
                            st.mid = mid;
                            st.treble = treble;
                            st.energy = energy;
                            st.track = Some(TrackItem {
                                id: "sequoia-dj-live".to_string(),
                                title: title.clone(),
                                channel: format!("DJ MIX · {:.1} BPM", bpm),
                                duration: 0.0,
                                url: "dj://live".to_string(),
                                thumbnail: None,
                                source: "dj".to_string(),
                                bitrate: None,
                                codec: Some("PCM 48k".to_string()),
                            });
                            dj_active = true;
                            last_title = title;
                            if need_state {
                                emit_state = Some(st.snapshot_json());
                            }
                            emit_viz = true;
                        }
                    }
                    if let Some(snap) = emit_state {
                        daemon.hub.broadcast("state", &snap);
                    }
                    if emit_viz {
                        daemon.hub.broadcast(
                            "viz",
                            &json!({
                                "b": bands,
                                "ba": bass,
                                "mi": mid,
                                "tr": treble,
                                "e": energy,
                                "p": 0.0,
                            }),
                        );
                    }
                }
                Err(ref e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    if dj_active && last_pkt.elapsed() > Duration::from_millis(800) {
                        dj_active = false;
                        let mut st = daemon.state.lock().unwrap();
                        if st.track.as_ref().map(|t| t.source.as_str()) == Some("dj") {
                            st.status = "idle".to_string();
                            st.track = None;
                            st.is_live = false;
                            st.zero_viz();
                            let snap = st.snapshot_json();
                            drop(st);
                            daemon.hub.broadcast("state", &snap);
                        }
                    }
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    });
}

fn main() {
    let _ = fs::create_dir_all(cache_dir());
    let my_pid = std::process::id().to_string();
    let pfile = pid_file();
    let _ = fs::write(&pfile, &my_pid);

    let port: u16 = std::env::var("SEQUOIA_YT_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_PORT);

    let listener = match TcpListener::bind((HOST, port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Failed to bind {}:{}: {}", HOST, port, e);
            std::process::exit(1);
        }
    };
    let _ = listener.set_nonblocking(true);

    let daemon = YouTubeAudioDaemon::new();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&stop_flag));
    let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::clone(&stop_flag));

    spawn_dj_udp_bridge(Arc::clone(&daemon), port.saturating_add(1), Arc::clone(&stop_flag));

    while !stop_flag.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let d = Arc::clone(&daemon);
                thread::spawn(move || handle_client(stream, d));
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(50));
            }
        }
    }

    daemon.shutdown();
    if let Ok(raw) = fs::read_to_string(&pfile) {
        if raw.trim() == my_pid {
            let _ = fs::remove_file(&pfile);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_json_i64_accepts_int_and_float() {
        assert_eq!(json_i64(Some(&json!(55))), Some(55));
        assert_eq!(json_i64(Some(&json!(55.0))), Some(55));
        assert_eq!(json_i64(Some(&json!(-10.4))), Some(-10));
        assert_eq!(json_i64(Some(&json!(55.6))), Some(56));
        assert_eq!(json_i64(Some(&json!("55"))), None);
        assert_eq!(json_i64(None), None);
    }
}
