mod fft;
mod yt;

use fft::{BandAnalyzer, CHANNELS, CHUNK_BYTES, CHUNK_DURATION, NUM_BANDS, SAMPLE_RATE};
use sequoia_core::config::{cache_dir, config_dir};
use sequoia_core::macos::enriched_path;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use yt::{
    extract_cache_key, fetch_metadata, fetch_youtube_playlist, is_youtube_playlist_url,
    is_youtube_url, mpv_sock, normalize_url, prune_audio_cache, search_youtube, send_mpv_ipc,
    terminate_child, TrackItem, AUDIO_CACHE_DIR, MAX_CACHE_BYTES,
};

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
    results: Vec<TrackItem>,
    playlist: Vec<TrackItem>,
    playlist_index: i64,
    loop_mode: bool,
    shuffle: bool,
    error: Option<String>,
    search_seq: u64,
    bands: [f64; NUM_BANDS],
    bass: f64,
    mid: f64,
    treble: f64,
    energy: f64,
    play_id: u64,
    control: Arc<PlayControl>,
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
            "results": self.results,
            "playlist": self.playlist,
            "playlist_index": self.playlist_index,
            "loop": self.loop_mode,
            "shuffle": self.shuffle,
            "error": self.error,
            "bands": self.bands,
            "bass": self.bass,
            "mid": self.mid,
            "treble": self.treble,
            "energy": self.energy,
            "search_seq": self.search_seq,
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
            results: Vec::new(),
            playlist: Vec::new(),
            playlist_index: -1,
            loop_mode: false,
            shuffle: false,
            error: None,
            search_seq: 0,
            bands: [0.0; NUM_BANDS],
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            energy: 0.0,
            play_id: 0,
            control: PlayControl::new(),
            ytdlp_proc: None,
            ffmpeg_proc: None,
            mpv_proc: None,
        };
        Self::load_playlist_into(&mut st);
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(42);
        Arc::new(Self {
            state: Mutex::new(st),
            hub: EventHub::new(),
            rng_seed: AtomicU64::new(seed),
        })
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
    }

    fn snapshot(&self) -> Value {
        self.state.lock().unwrap().snapshot_json()
    }

    fn broadcast_state(&self) {
        let snap = self.snapshot();
        self.hub.broadcast("state", &snap);
    }

    fn kill_procs(&self) {
        let (mut yt, mut ff, mut mv) = {
            let mut st = self.state.lock().unwrap();
            (
                st.ytdlp_proc.take(),
                st.ffmpeg_proc.take(),
                st.mpv_proc.take(),
            )
        };
        terminate_child(&mut yt);
        terminate_child(&mut ff);
        terminate_child(&mut mv);
        let _ = fs::remove_file(mpv_sock());
    }

    fn shutdown(&self) {
        {
            let mut st = self.state.lock().unwrap();
            st.play_id += 1;
            st.control.request_stop();
        }
        self.kill_procs();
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

        if is_youtube_playlist_url(q) {
            let url = normalize_url(q);
            {
                let mut st = self.state.lock().unwrap();
                st.searching = true;
                st.error = None;
            }
            self.broadcast_state();

            return match fetch_youtube_playlist(&url, 25) {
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
                    self.play(
                        &first_track.url,
                        Some(&first_track.title),
                        Some(&first_track.channel),
                        Some(first_track.duration),
                        0.0,
                        false,
                        Some(&first_track.id),
                        Some(first_idx),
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

        match search_youtube(q) {
            Ok(results) => {
                {
                    let mut st = self.state.lock().unwrap();
                    st.searching = false;
                    st.results = results.clone();
                    st.search_seq += 1;
                    st.error = if results.is_empty() {
                        Some("Sin resultados para esa búsqueda".to_string())
                    } else {
                        None
                    };
                }
                self.broadcast_state();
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
        let url = normalize_url(url);
        let key_id = track_id
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| extract_cache_key(&url));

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
            } else if let Some(matched) = st
                .playlist
                .iter()
                .position(|p| p.id == key_id || p.url == url)
            {
                if matched as i64 != st.playlist_index {
                    st.playlist_index = matched as i64;
                    st.save_playlist();
                }
            }

            if !reuse_stream {
                st.is_live = false;
                st.duration = duration.unwrap_or(0.0).max(0.0);
                let url_changed = st
                    .track
                    .as_ref()
                    .map(|t| t.url != url)
                    .unwrap_or(true);
                if title.is_some() || url_changed {
                    st.track = Some(TrackItem {
                        id: key_id,
                        title: title
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Cargando…")
                            .to_string(),
                        channel: channel
                            .filter(|s| !s.is_empty())
                            .unwrap_or("YouTube")
                            .to_string(),
                        duration: st.duration,
                        url: url.clone(),
                    });
                }
            }
            pid
        };
        self.broadcast_state();
        self.kill_procs();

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

    fn playback_worker(self: &Arc<Self>, play_id: u64, url: String, start_pos: f64, ctrl: Arc<PlayControl>) {
        let mut cache_part: Option<PathBuf> = None;
        let mut should_auto_advance = false;
        let path_env = enriched_path();

        let _ = fs::create_dir_all(AUDIO_CACHE_DIR);
        let cache_key = extract_cache_key(&url);
        let cache_file = PathBuf::from(AUDIO_CACHE_DIR).join(format!("{}.audio", cache_key));
        let use_cache = cache_file.is_file()
            && fs::metadata(&cache_file).map(|m| m.len() > 0).unwrap_or(false);

        let (is_live, need_meta) = {
            let st = self.state.lock().unwrap();
            let title = st.track.as_ref().map(|t| t.title.as_str()).unwrap_or("");
            (st.is_live, title.is_empty() || title == "Cargando…")
        };

        if need_meta {
            self.spawn_metadata_fetch(play_id, url.clone(), Arc::clone(&ctrl));
        }

        if ctrl.is_stopped() || self.state.lock().unwrap().play_id != play_id {
            return;
        }
        let sock_path = mpv_sock();
        let _ = fs::remove_file(&sock_path);

        let mut ytdlp_child: Option<Child> = None;
        let mut ffmpeg_child: Option<Child>;
        let mut yt_stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let mut ff_stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));

        if use_cache {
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
            let yt = Command::new("yt-dlp")
                .env("PATH", &path_env)
                .args([
                    "-q",
                    "--no-warnings",
                    "--no-playlist",
                    "-f",
                    "bestaudio[ext=m4a]/bestaudio[ext=webm]/bestaudio/best",
                    "-o",
                    "-",
                    &url,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();

            let mut ff_args = vec![
                "-hide_banner".to_string(),
                "-loglevel".into(),
                "error".into(),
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
            let ff = Command::new("ffmpeg")
                .env("PATH", &path_env)
                .args(&ff_args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();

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
                let part = PathBuf::from(AUDIO_CACHE_DIR)
                    .join(format!("{}.{}.part", cache_key, play_id));
                cache_part = Some(part.clone());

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

                // Downloader thread: yt-dlp stdout -> .part file (up to 40MiB), overflow directly to ffmpeg stdin
                let dl_pair_w = Arc::clone(&dl_pair);
                let ff_in_w = Arc::clone(&ff_in_arc);
                let ctrl_w = Arc::clone(&ctrl);
                let part_w = part.clone();
                let cache_w = cache_file.clone();
                thread::spawn(move || {
                    let mut reader = yt_stdout;
                    let mut total = 0usize;
                    let mut w_fp = File::create(&part_w).ok();
                    let mut buf = [0u8; 32768];
                    let mut overflowed = false;
                    while !ctrl_w.is_stopped() {
                        let n = match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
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
                                let (g, _) = cv
                                    .wait_timeout(ds, Duration::from_millis(250))
                                    .unwrap();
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
                    let should_commit = !ctrl_w.is_stopped()
                        && !overflowed
                        && total > 0
                        && part_w.exists();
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
                let part_r = part;
                let cache_r = cache_file.clone();
                thread::spawn(move || {
                    let mut offset = 0usize;
                    let mut r_fp: Option<(PathBuf, File)> = None;
                    let mut buf = [0u8; 32768];
                    while !ctrl_r.is_stopped() {
                        let (avail, done, overflow, committed) = {
                            let (lock, cv) = &*dl_pair_r;
                            let mut ds = lock.lock().unwrap();
                            while !ctrl_r.is_stopped()
                                && !ds.done
                                && !ds.overflow
                                && ds.bytes <= offset
                            {
                                let (g, _) = cv
                                    .wait_timeout(ds, Duration::from_millis(250))
                                    .unwrap();
                                ds = g;
                            }
                            (ds.bytes, ds.done, ds.overflow, ds.ok)
                        };
                        if ctrl_r.is_stopped() {
                            break;
                        }
                        if offset < avail {
                            let src_path = if done && committed && cache_r.exists() {
                                &cache_r
                            } else {
                                &part_r
                            };
                            let need_open = r_fp
                                .as_ref()
                                .map(|(p, _)| p != src_path)
                                .unwrap_or(true);
                            if need_open {
                                r_fp = File::open(src_path)
                                    .ok()
                                    .map(|f| (src_path.clone(), f));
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
        let (status, track, pos, alive) = {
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
            )
        };

        if status == "playing" {
            send_mpv_ipc(json!(["set_property", "pause", true]));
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
                send_mpv_ipc(json!(["set_property", "pause", false]));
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
        self.kill_procs();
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
        self.play(
            &item.url,
            Some(&item.title),
            Some(&item.channel),
            Some(item.duration),
            0.0,
            false,
            Some(&item.id),
            Some(index as usize),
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
                    0
                } else {
                    let choices: Vec<usize> = (0..n)
                        .filter(|&i| i as i64 != st.playlist_index)
                        .collect();
                    choices[self.next_rand(choices.len())]
                }
            } else {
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
        self.play(
            &item.url,
            Some(&item.title),
            Some(&item.channel),
            Some(item.duration),
            0.0,
            false,
            Some(&item.id),
            Some(nxt),
        )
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
                let state = daemon.play(
                    url,
                    body.get("title").and_then(|v| v.as_str()),
                    body.get("channel").and_then(|v| v.as_str()),
                    body.get("duration").and_then(|v| v.as_f64()),
                    0.0,
                    false,
                    body.get("id").and_then(|v| v.as_str()),
                    None,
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
            _ => write_json(&mut stream, 404, "Not Found", &json!({"error": "Not found"})),
        }
        return;
    }

    write_json(&mut stream, 404, "Not Found", &json!({"error": "Not found"}));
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
