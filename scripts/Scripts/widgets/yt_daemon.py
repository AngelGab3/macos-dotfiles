#!/usr/bin/env python3
"""Local audio-only YouTube player & real-time 12-band FFT daemon for Übersicht."""
from __future__ import annotations

import atexit
import hashlib
import json
import math
import os
import queue
import random
import re
import signal
import socket
import struct
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, urlparse

try:
    import numpy as np  # type: ignore

    HAS_NUMPY = True
except ImportError:
    np = None  # type: ignore
    HAS_NUMPY = False

HOST = "127.0.0.1"
PORT = 8767
SAMPLE_RATE = 44100
CHANNELS = 2
CHUNK_FRAMES = 1470  # 33.33ms -> 30 Hz
CHUNK_BYTES = CHUNK_FRAMES * CHANNELS * 2  # s16le stereo = 5880 bytes
CHUNK_DURATION = CHUNK_FRAMES / float(SAMPLE_RATE)
NUM_BANDS = 12

# Log-spaced FFT bin ranges covering ~30 Hz .. 10.8 kHz (30 Hz/bin at 1470 frames @ 44.1 kHz)
BAND_BINS: list[tuple[int, int]] = [
    (1, 2),
    (2, 3),
    (3, 5),
    (5, 8),
    (8, 12),
    (12, 18),
    (18, 27),
    (27, 42),
    (42, 68),
    (68, 115),
    (115, 200),
    (200, 360),
]

BAND_CENTER_HZ: list[float] = [
    ((lo + hi) * 0.5) * (SAMPLE_RATE / float(CHUNK_FRAMES)) for lo, hi in BAND_BINS
]

CACHE_DIR = Path.home() / ".cache" / "sequoia-widgets"
PID_FILE = CACHE_DIR / "yt_daemon.pid"
PLAYLIST_FILE = Path.home() / ".config" / "sequoia-widgets" / "yt_playlist.json"
MPV_SOCK = "/tmp/yt-orb-mpv.sock"
AUDIO_CACHE_DIR = Path("/tmp/yt-orb-cache")
MAX_CACHE_FILES = 10
MAX_CACHE_BYTES = 40 * 1024 * 1024  # 40 MiB per track

EXTRA_PATH = f"/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:{Path.home() / '.local' / 'bin'}"
if EXTRA_PATH not in os.environ.get("PATH", ""):
    os.environ["PATH"] = f"{EXTRA_PATH}:{os.environ.get('PATH', '')}"

if HAS_NUMPY:
    HANN_WINDOW = np.hanning(CHUNK_FRAMES).astype(np.float32)
    WINDOW_SCALE = 2.0 / float(np.sum(HANN_WINDOW))
else:
    HANN_WINDOW = [0.5 * (1.0 - math.cos(2.0 * math.pi * i / (CHUNK_FRAMES - 1))) for i in range(CHUNK_FRAMES)]
    WINDOW_SCALE = 2.0 / float(sum(HANN_WINDOW))


def is_youtube_url(text: str) -> bool:
    s = (text or "").strip().lower()
    if not s:
        return False
    if s.startswith(("http://", "https://")):
        try:
            host = (urlparse(s).hostname or "").lower()
            return any(
                d in host
                for d in ("youtube.com", "youtu.be", "music.youtube.com", "youtube-nocookie.com")
            )
        except Exception:
            return False
    return any(
        d in s for d in ("youtube.com/", "youtu.be/", "music.youtube.com/")
    )


def is_youtube_playlist_url(text: str) -> bool:
    s = (text or "").strip()
    if not s:
        return False
    if "://" not in s:
        s = f"https://{s}"
    try:
        parsed = urlparse(s)
        host = (parsed.hostname or "").lower()
        if not any(d in host for d in ("youtube.com", "music.youtube.com")):
            return False
        qs = parse_qs(parsed.query)
        return "/playlist" in (parsed.path or "") and bool(qs.get("list"))
    except Exception:
        return False


def fetch_youtube_playlist(url: str, limit: int = 25) -> list[dict[str, Any]]:
    cmd = [
        "yt-dlp",
        "--flat-playlist",
        "--dump-json",
        "--no-warnings",
        "--no-check-certificates",
        "--playlist-end",
        str(limit),
        url,
    ]
    res = subprocess.run(cmd, capture_output=True, text=True, timeout=25)
    if res.returncode != 0 and not res.stdout.strip():
        err_msg = (res.stderr or "").strip().splitlines()
        raise RuntimeError(err_msg[-1] if err_msg else "Error cargando playlist de YouTube")

    items: list[dict[str, Any]] = []
    for line in res.stdout.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            raw = json.loads(line)
        except json.JSONDecodeError:
            continue
        vid = str(raw.get("id") or "")
        item_url = str(raw.get("webpage_url") or raw.get("url") or "")
        if vid and (not item_url or not item_url.startswith("http")):
            item_url = f"https://www.youtube.com/watch?v={vid}"
        elif not item_url.startswith("http"):
            continue
        duration_raw = raw.get("duration")
        try:
            duration = float(duration_raw) if duration_raw is not None else 0.0
        except (TypeError, ValueError):
            duration = 0.0
        title = str(raw.get("title") or "Sin título")
        if title in ("[Deleted video]", "[Private video]"):
            continue
        items.append(
            {
                "id": vid or extract_cache_key(item_url),
                "title": title,
                "channel": str(raw.get("channel") or raw.get("uploader") or "YouTube"),
                "duration": duration,
                "url": item_url,
            }
        )
        if len(items) >= limit:
            break
    return items


def normalize_url(text: str) -> str:
    s = (text or "").strip()
    if s and not s.startswith(("http://", "https://")):
        return f"https://{s}"
    return s


def extract_cache_key(url: str) -> str:
    s = (url or "").strip()
    try:
        parsed = urlparse(s)
        host = (parsed.hostname or "").lower()
        path = parsed.path or ""
        if "youtu.be" in host:
            vid = path.strip("/").split("/")[0]
            if re.match(r"^[A-Za-z0-9_-]{6,20}$", vid):
                return vid
        if "youtube" in host:
            qs = parse_qs(parsed.query)
            if "v" in qs and qs["v"]:
                vid = qs["v"][0]
                if re.match(r"^[A-Za-z0-9_-]{6,20}$", vid):
                    return vid
            m = re.search(r"/(?:shorts|live|embed)/([A-Za-z0-9_-]{6,20})", path)
            if m:
                return m.group(1)
    except Exception:
        pass
    return hashlib.sha1(s.encode("utf-8", errors="ignore")).hexdigest()[:12]


def prune_audio_cache() -> None:
    try:
        files = [p for p in AUDIO_CACHE_DIR.glob("*.audio") if p.is_file()]
        if len(files) <= MAX_CACHE_FILES:
            return
        files.sort(key=lambda p: p.stat().st_mtime)
        for old in files[: len(files) - MAX_CACHE_FILES]:
            try:
                old.unlink()
            except OSError:
                pass
    except OSError:
        pass


def fetch_metadata(url: str) -> dict[str, Any]:
    cmd = [
        "yt-dlp",
        "--skip-download",
        "--no-playlist",
        "--dump-single-json",
        "--no-warnings",
        url,
    ]
    res = subprocess.run(cmd, capture_output=True, text=True, timeout=20)
    if res.returncode != 0:
        err_msg = (res.stderr or "").strip().splitlines()
        raise RuntimeError(err_msg[-1] if err_msg else "No se pudo obtener metadata")
    info = json.loads(res.stdout)
    is_live = bool(info.get("is_live"))
    duration_raw = info.get("duration")
    try:
        duration = 0.0 if is_live else (float(duration_raw) if duration_raw is not None else 0.0)
    except (TypeError, ValueError):
        duration = 0.0
    vid = str(info.get("id") or "")
    webpage = str(info.get("webpage_url") or url)
    if vid and not webpage.startswith("http"):
        webpage = f"https://www.youtube.com/watch?v={vid}"
    return {
        "id": vid or webpage,
        "title": str(info.get("title") or "Sin título"),
        "channel": str(info.get("channel") or info.get("uploader") or "YouTube"),
        "duration": duration,
        "is_live": is_live,
        "webpage_url": webpage,
    }


def read_exact(stream: Any, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = stream.read(n - len(buf))
        if not chunk:
            break
        buf.extend(chunk)
    return bytes(buf)


def send_mpv_ipc(command: list[Any]) -> bool:
    if not os.path.exists(MPV_SOCK):
        return False
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.settimeout(0.35)
            sock.connect(MPV_SOCK)
            payload = (json.dumps({"command": command}) + "\n").encode("utf-8")
            sock.sendall(payload)
        return True
    except OSError:
        return False


def terminate_proc(proc: subprocess.Popen[Any] | None, timeout: float = 0.8) -> None:
    if proc is None:
        return
    try:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=0.5)
    except Exception:
        pass


def search_youtube(query: str) -> list[dict[str, Any]]:
    cmd = [
        "yt-dlp",
        "--flat-playlist",
        "--dump-json",
        "--no-warnings",
        "--no-check-certificates",
        f"ytsearch3:{query}",
    ]
    res = subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        timeout=18,
    )
    if res.returncode != 0 and not res.stdout.strip():
        err_msg = (res.stderr or "").strip().splitlines()
        raise RuntimeError(err_msg[-1] if err_msg else "Error buscando en YouTube")

    items: list[dict[str, Any]] = []
    for line in res.stdout.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            raw = json.loads(line)
        except json.JSONDecodeError:
            continue
        vid = str(raw.get("id") or "")
        url = str(raw.get("webpage_url") or raw.get("url") or "")
        if vid and (not url or not url.startswith("http")):
            url = f"https://www.youtube.com/watch?v={vid}"
        elif not url.startswith("http"):
            continue
        duration_raw = raw.get("duration")
        try:
            duration = float(duration_raw) if duration_raw is not None else 0.0
        except (TypeError, ValueError):
            duration = 0.0
        items.append(
            {
                "id": vid or url,
                "title": str(raw.get("title") or "Sin título"),
                "channel": str(raw.get("channel") or raw.get("uploader") or "YouTube"),
                "duration": duration,
                "url": url,
            }
        )
        if len(items) >= 3:
            break
    return items


def resolve_audio(url: str) -> dict[str, Any]:
    cmd = [
        "yt-dlp",
        "-f",
        "bestaudio[ext=m4a]/bestaudio/best",
        "--no-playlist",
        "--dump-single-json",
        "--no-warnings",
        url,
    ]
    res = subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        timeout=25,
    )
    if res.returncode != 0:
        err_msg = (res.stderr or "").strip().splitlines()
        raise RuntimeError(err_msg[-1] if err_msg else "No se pudo obtener el audio")

    info = json.loads(res.stdout)
    stream_url = info.get("url")
    http_headers = info.get("http_headers") or {}
    if not stream_url:
        # Fallback: inspect requested_formats or formats
        req = info.get("requested_formats") or []
        for fmt in req:
            if fmt.get("acodec") not in (None, "none") and fmt.get("url"):
                stream_url = fmt["url"]
                http_headers = fmt.get("http_headers") or http_headers
                break
    if not stream_url:
        raise RuntimeError("No se encontró un stream de audio válido")

    is_live = bool(info.get("is_live"))
    duration_raw = info.get("duration")
    try:
        duration = 0.0 if is_live else (float(duration_raw) if duration_raw is not None else 0.0)
    except (TypeError, ValueError):
        duration = 0.0

    vid = str(info.get("id") or "")
    webpage = str(info.get("webpage_url") or url)
    if vid and not webpage.startswith("http"):
        webpage = f"https://www.youtube.com/watch?v={vid}"

    return {
        "stream_url": str(stream_url),
        "http_headers": http_headers if isinstance(http_headers, dict) else {},
        "id": vid or webpage,
        "title": str(info.get("title") or "Sin título"),
        "channel": str(info.get("channel") or info.get("uploader") or "YouTube"),
        "duration": duration,
        "is_live": is_live,
        "webpage_url": webpage,
    }


class BandAnalyzer:
    """Computes 12 log-spaced FFT bands with EMA peak normalization."""

    def __init__(self) -> None:
        self.peaks = [0.08] * NUM_BANDS
        self._downsample = 4
        self._ds_rate = SAMPLE_RATE / float(self._downsample)
        self._ds_len = CHUNK_FRAMES // self._downsample
        if not HAS_NUMPY:
            self._coeffs = [
                2.0 * math.cos(2.0 * math.pi * (min(hz, self._ds_rate * 0.45) / self._ds_rate))
                for hz in BAND_CENTER_HZ
            ]

    def reset(self) -> None:
        self.peaks = [0.08] * NUM_BANDS

    def analyze_and_scale(self, raw_bytes: bytes, volume: int) -> tuple[bytes, list[float], float, float, float, float]:
        gain = (max(0, min(100, volume)) / 100.0) ** 1.6
        viz_scale = 0.0 if volume <= 0 else (0.45 + 0.55 * (volume / 100.0))

        if HAS_NUMPY:
            samples = np.frombuffer(raw_bytes, dtype=np.int16)
            n_frames = len(samples) // CHANNELS
            if n_frames == 0:
                return raw_bytes, [0.0] * NUM_BANDS, 0.0, 0.0, 0.0, 0.0
            stereo = samples[: n_frames * CHANNELS].reshape(-1, CHANNELS).astype(np.float32)
            mono = (stereo[:, 0] + stereo[:, 1]) * (0.5 / 32768.0)

            rms = float(np.sqrt(np.mean(mono * mono)))
            if n_frames == CHUNK_FRAMES:
                windowed = mono * HANN_WINDOW
            else:
                padded = np.zeros(CHUNK_FRAMES, dtype=np.float32)
                padded[:n_frames] = mono
                windowed = padded * HANN_WINDOW

            if rms < 1e-4 or volume <= 0:
                bands = [0.0] * NUM_BANDS
                bass = mid = treble = energy = 0.0
                for i in range(NUM_BANDS):
                    self.peaks[i] = max(self.peaks[i] * 0.992, 0.08)
            else:
                mag = np.abs(np.fft.rfft(windowed)) * WINDOW_SCALE
                bands = []
                for i, (lo, hi) in enumerate(BAND_BINS):
                    raw_val = float(np.mean(mag[lo:hi])) if hi > lo else float(mag[lo])
                    # Slightly boost high frequencies so trebles animate visibly
                    tilt = 1.0 + (i / float(NUM_BANDS - 1)) * 1.45
                    raw_val *= tilt
                    peak = max(self.peaks[i] * 0.992, raw_val, 0.08)
                    self.peaks[i] = peak
                    norm = min(1.0, max(0.0, raw_val / peak))
                    val = (norm ** 0.78) * viz_scale
                    bands.append(round(val, 3))

                bass = round(sum(bands[0:3]) / 3.0, 3)
                mid = round(sum(bands[3:8]) / 5.0, 3)
                treble = round(sum(bands[8:12]) / 4.0, 3)
                rms_norm = min(1.0, rms * 3.8) * viz_scale
                energy = round(min(1.0, 0.45 * bass + 0.25 * mid + 0.1 * treble + 0.2 * rms_norm), 3)

            if abs(gain - 1.0) < 1e-3:
                scaled_bytes = raw_bytes
            elif gain <= 0.0:
                scaled_bytes = bytes(len(raw_bytes))
            else:
                scaled = np.clip(samples.astype(np.float32) * gain, -32768.0, 32767.0).astype(np.int16)
                scaled_bytes = scaled.tobytes()

            return scaled_bytes, bands, bass, mid, treble, energy

        # Pure-Python fallback (downsampled mono Goertzel)
        total_i16 = len(raw_bytes) // 2
        unpacked = struct.unpack(f"<{total_i16}h", raw_bytes)
        n_frames = total_i16 // CHANNELS
        ds_mono: list[float] = []
        step = self._downsample
        sq_sum = 0.0
        for i in range(0, n_frames, step):
            idx = i * CHANNELS
            s = (unpacked[idx] + unpacked[idx + 1]) * (0.5 / 32768.0)
            ds_mono.append(s)
            sq_sum += s * s
        rms = math.sqrt(sq_sum / max(1, len(ds_mono)))

        if rms < 1e-4 or volume <= 0:
            bands = [0.0] * NUM_BANDS
            bass = mid = treble = energy = 0.0
        else:
            bands = []
            dn = float(max(1, len(ds_mono)))
            for i, coeff in enumerate(self._coeffs):
                s_prev = 0.0
                s_prev2 = 0.0
                for sample in ds_mono:
                    s_cur = sample + coeff * s_prev - s_prev2
                    s_prev2 = s_prev
                    s_prev = s_cur
                power = s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2
                raw_val = math.sqrt(max(0.0, power)) / (dn * 0.5)
                raw_val *= 1.0 + (i / float(NUM_BANDS - 1)) * 1.45
                peak = max(self.peaks[i] * 0.992, raw_val, 0.08)
                self.peaks[i] = peak
                norm = min(1.0, max(0.0, raw_val / peak))
                bands.append(round((norm ** 0.78) * viz_scale, 3))
            bass = round(sum(bands[0:3]) / 3.0, 3)
            mid = round(sum(bands[3:8]) / 5.0, 3)
            treble = round(sum(bands[8:12]) / 4.0, 3)
            rms_norm = min(1.0, rms * 3.8) * viz_scale
            energy = round(min(1.0, 0.45 * bass + 0.25 * mid + 0.1 * treble + 0.2 * rms_norm), 3)

        if abs(gain - 1.0) < 1e-3:
            scaled_bytes = raw_bytes
        elif gain <= 0.0:
            scaled_bytes = bytes(len(raw_bytes))
        else:
            scaled_vals = [max(-32768, min(32767, int(v * gain))) for v in unpacked]
            scaled_bytes = struct.pack(f"<{total_i16}h", *scaled_vals)

        return scaled_bytes, bands, bass, mid, treble, energy


class EventHub:
    """Thread-safe SSE broadcaster."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._clients: list[queue.Queue[tuple[str, str]]] = []

    def subscribe(self) -> queue.Queue[tuple[str, str]]:
        q: queue.Queue[tuple[str, str]] = queue.Queue(maxsize=64)
        with self._lock:
            self._clients.append(q)
        return q

    def unsubscribe(self, q: queue.Queue[tuple[str, str]]) -> None:
        with self._lock:
            if q in self._clients:
                self._clients.remove(q)

    def broadcast(self, event: str, payload: dict[str, Any]) -> None:
        data = json.dumps(payload, ensure_ascii=False, separators=(",", ":"))
        with self._lock:
            clients = list(self._clients)
        for q in clients:
            try:
                q.put_nowait((event, data))
            except queue.Full:
                # Drop oldest viz frame so slow clients stay real-time
                try:
                    q.get_nowait()
                except queue.Empty:
                    pass
                try:
                    q.put_nowait((event, data))
                except queue.Full:
                    pass


class YouTubeAudioDaemon:
    def __init__(self) -> None:
        self._lock = threading.RLock()
        self._hub = EventHub()
        self._analyzer = BandAnalyzer()

        self.status: str = "idle"  # idle | loading | playing | paused | error
        self.searching: bool = False
        self.track: dict[str, Any] | None = None
        self.stream_url: str | None = None
        self.http_headers: dict[str, str] = {}
        self.position: float = 0.0
        self.duration: float = 0.0
        self.is_live: bool = False
        self.volume: int = 80
        self.results: list[dict[str, Any]] = []
        self.playlist: list[dict[str, Any]] = []
        self.playlist_index: int = -1
        self.loop: bool = False
        self.shuffle: bool = False
        self.error: str | None = None
        self.search_seq: int = 0
        self._load_playlist()

        self.bands: list[float] = [0.0] * NUM_BANDS
        self.bass: float = 0.0
        self.mid: float = 0.0
        self.treble: float = 0.0
        self.energy: float = 0.0

        self._play_id: int = 0
        self._stop_event = threading.Event()
        self._pause_event = threading.Event()
        self._pause_event.set()
        self._ytdlp_proc: subprocess.Popen[bytes] | None = None
        self._ffmpeg_proc: subprocess.Popen[bytes] | None = None
        self._mpv_proc: subprocess.Popen[bytes] | None = None
        self._worker_thread: threading.Thread | None = None

    def _sanitize_item(self, item: dict[str, Any]) -> dict[str, Any] | None:
        url = normalize_url(str(item.get("url") or ""))
        if not url:
            return None
        vid = str(item.get("id") or extract_cache_key(url))
        try:
            dur = float(item.get("duration") or 0.0)
        except (TypeError, ValueError):
            dur = 0.0
        return {
            "id": vid,
            "title": str(item.get("title") or "Sin título"),
            "channel": str(item.get("channel") or "YouTube"),
            "duration": max(0.0, dur),
            "url": url,
        }

    def _load_playlist(self) -> None:
        if not PLAYLIST_FILE.exists():
            return
        try:
            raw = json.loads(PLAYLIST_FILE.read_text(encoding="utf-8"))
            if not isinstance(raw, dict):
                return
            items: list[dict[str, Any]] = []
            seen: set[str] = set()
            for r in (raw.get("items") or []):
                if not isinstance(r, dict):
                    continue
                san = self._sanitize_item(r)
                if san and san["id"] not in seen:
                    seen.add(san["id"])
                    items.append(san)
            self.playlist = items
            idx = int(raw.get("index", -1))
            self.playlist_index = idx if 0 <= idx < len(items) else -1
            self.loop = bool(raw.get("loop", False))
            self.shuffle = bool(raw.get("shuffle", False))
        except Exception:
            pass

    def _save_playlist(self) -> None:
        try:
            PLAYLIST_FILE.parent.mkdir(parents=True, exist_ok=True)
            payload = {
                "items": [dict(x) for x in self.playlist],
                "index": self.playlist_index,
                "loop": self.loop,
                "shuffle": self.shuffle,
            }
            tmp = PLAYLIST_FILE.with_suffix(".tmp")
            tmp.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
            os.replace(tmp, PLAYLIST_FILE)
        except OSError:
            pass

    def snapshot(self) -> dict[str, Any]:
        with self._lock:
            return {
                "status": self.status,
                "searching": self.searching,
                "track": dict(self.track) if self.track else None,
                "position": round(self.position, 2),
                "duration": round(self.duration, 2),
                "is_live": self.is_live,
                "volume": self.volume,
                "results": [dict(r) for r in self.results],
                "playlist": [dict(p) for p in self.playlist],
                "playlist_index": self.playlist_index,
                "loop": self.loop,
                "shuffle": self.shuffle,
                "error": self.error,
                "bands": list(self.bands),
                "bass": self.bass,
                "mid": self.mid,
                "treble": self.treble,
                "energy": self.energy,
                "search_seq": self.search_seq,
            }

    def _broadcast_state(self) -> None:
        self._hub.broadcast("state", self.snapshot())

    def _zero_viz(self) -> None:
        self.bands = [0.0] * NUM_BANDS
        self.bass = 0.0
        self.mid = 0.0
        self.treble = 0.0
        self.energy = 0.0

    def _kill_procs(self) -> None:
        with self._lock:
            yt = self._ytdlp_proc
            ff = self._ffmpeg_proc
            mv = self._mpv_proc
            self._ytdlp_proc = None
            self._ffmpeg_proc = None
            self._mpv_proc = None
        terminate_proc(yt, timeout=0.6)
        terminate_proc(ff, timeout=0.6)
        terminate_proc(mv, timeout=0.6)
        try:
            if os.path.exists(MPV_SOCK):
                os.remove(MPV_SOCK)
        except OSError:
            pass

    def shutdown(self) -> None:
        with self._lock:
            self._play_id += 1
            self._stop_event.set()
            self._pause_event.set()
        self._kill_procs()

    def subscribe(self) -> queue.Queue[tuple[str, str]]:
        return self._hub.subscribe()

    def unsubscribe(self, q: queue.Queue[tuple[str, str]]) -> None:
        self._hub.unsubscribe(q)

    def search(self, query: str) -> dict[str, Any]:
        q = (query or "").strip()
        if not q:
            return {"mode": "empty", "state": self.snapshot()}

        if is_youtube_playlist_url(q):
            url = normalize_url(q)
            with self._lock:
                self.searching = True
                self.error = None
            self._broadcast_state()
            try:
                items = fetch_youtube_playlist(url, limit=25)
                if not items:
                    raise RuntimeError("La playlist está vacía o no se pudo leer")
                with self._lock:
                    self.searching = False
                    existing_ids = {p["id"] for p in self.playlist}
                    first_new_idx = -1
                    for item in items:
                        if item["id"] not in existing_ids:
                            if first_new_idx < 0:
                                first_new_idx = len(self.playlist)
                            self.playlist.append(item)
                            existing_ids.add(item["id"])
                    if first_new_idx < 0:
                        first_new_idx = 0
                    self.playlist_index = first_new_idx
                    self._save_playlist()
                    self.search_seq += 1
                    self.error = None
                    first_track = dict(self.playlist[first_new_idx])
                self.play(
                    url=first_track["url"],
                    title=first_track["title"],
                    channel=first_track["channel"],
                    duration=first_track["duration"],
                    track_id=first_track["id"],
                    playlist_index=first_new_idx,
                )
                return {"mode": "playlist", "count": len(items), "state": self.snapshot()}
            except Exception as exc:
                with self._lock:
                    self.searching = False
                    self.error = str(exc)[:140]
                self._broadcast_state()
                return {"mode": "error", "error": str(exc)[:140], "state": self.snapshot()}

        if is_youtube_url(q):
            url = normalize_url(q)
            self.play(url=url)
            return {"mode": "play", "state": self.snapshot()}

        with self._lock:
            self.searching = True
            self.error = None
        self._broadcast_state()

        try:
            results = search_youtube(q)
            with self._lock:
                self.searching = False
                self.results = results
                self.search_seq += 1
                self.error = None if results else "Sin resultados para esa búsqueda"
            self._broadcast_state()
            return {"mode": "results", "results": results, "state": self.snapshot()}
        except Exception as exc:
            with self._lock:
                self.searching = False
                self.error = str(exc)[:140]
            self._broadcast_state()
            return {"mode": "error", "error": str(exc)[:140], "state": self.snapshot()}

    def play(
        self,
        url: str,
        title: str | None = None,
        channel: str | None = None,
        duration: float | None = None,
        start_pos: float = 0.0,
        reuse_stream: bool = False,
        track_id: str | None = None,
        playlist_index: int | None = None,
    ) -> dict[str, Any]:
        url = normalize_url(url)
        key_id = str(track_id or extract_cache_key(url))
        with self._lock:
            self._play_id += 1
            play_id = self._play_id
            self._stop_event.set()
            self._pause_event.set()
            self.status = "loading"
            self.error = None
            self.position = max(0.0, float(start_pos))
            self._zero_viz()
            if playlist_index is not None and 0 <= playlist_index < len(self.playlist):
                self.playlist_index = playlist_index
                self._save_playlist()
            else:
                matched = next(
                    (i for i, p in enumerate(self.playlist) if p.get("id") == key_id or p.get("url") == url),
                    None,
                )
                if matched is not None and matched != self.playlist_index:
                    self.playlist_index = matched
                    self._save_playlist()
            if not reuse_stream:
                self.stream_url = None
                self.http_headers = {}
                self.is_live = False
                self.duration = float(duration) if duration else 0.0
                if title or not self.track or self.track.get("url") != url:
                    self.track = {
                        "id": key_id,
                        "title": title or "Cargando…",
                        "channel": channel or "YouTube",
                        "duration": self.duration,
                        "url": url,
                    }
        self._broadcast_state()
        self._kill_procs()

        with self._lock:
            if play_id != self._play_id:
                return self.snapshot()
            self._stop_event = threading.Event()
            self._pause_event = threading.Event()
            self._pause_event.set()
            stop_ev = self._stop_event
            pause_ev = self._pause_event

        t = threading.Thread(
            target=self._playback_worker,
            args=(play_id, url, max(0.0, float(start_pos)), reuse_stream, stop_ev, pause_ev),
            daemon=True,
        )
        self._worker_thread = t
        t.start()
        return self.snapshot()

    def _spawn_metadata_fetch(self, play_id: int, url: str, stop_ev: threading.Event) -> None:
        def _run() -> None:
            try:
                info = fetch_metadata(url)
                if stop_ev.is_set() or play_id != self._play_id:
                    return
                with self._lock:
                    if play_id != self._play_id or stop_ev.is_set():
                        return
                    self.is_live = info["is_live"]
                    if info["duration"] > 0 or info["is_live"]:
                        self.duration = info["duration"]
                    self.track = {
                        "id": info["id"],
                        "title": info["title"],
                        "channel": info["channel"],
                        "duration": self.duration,
                        "url": info["webpage_url"],
                    }
                self._broadcast_state()
            except Exception:
                pass

        threading.Thread(target=_run, daemon=True).start()

    def _playback_worker(
        self,
        play_id: int,
        url: str,
        start_pos: float,
        reuse_stream: bool,
        stop_ev: threading.Event,
        pause_ev: threading.Event,
    ) -> None:
        ytdlp_proc: subprocess.Popen[bytes] | None = None
        ffmpeg_proc: subprocess.Popen[bytes] | None = None
        mpv_proc: subprocess.Popen[bytes] | None = None
        cache_part: Path | None = None
        dl_cond = threading.Condition()
        dl_state = {"bytes": 0, "done": False, "overflow": False, "ok": False, "drained": False}
        direct_pipe_lock = threading.Lock()
        should_auto_advance = False

        try:
            AUDIO_CACHE_DIR.mkdir(parents=True, exist_ok=True)
            cache_key = extract_cache_key(url)
            cache_file = AUDIO_CACHE_DIR / f"{cache_key}.audio"
            use_cache = cache_file.is_file() and cache_file.stat().st_size > 0

            with self._lock:
                is_live = self.is_live
                cur_title = str((self.track or {}).get("title") or "")

            if not cur_title or cur_title == "Cargando…":
                self._spawn_metadata_fetch(play_id, url, stop_ev)

            if stop_ev.is_set() or play_id != self._play_id:
                return

            try:
                if os.path.exists(MPV_SOCK):
                    os.remove(MPV_SOCK)
            except OSError:
                pass

            if use_cache:
                try:
                    os.utime(cache_file, None)
                except OSError:
                    pass
                ff_cmd: list[str] = ["ffmpeg", "-hide_banner", "-loglevel", "error"]
                if start_pos > 0.0 and not is_live:
                    ff_cmd += ["-ss", f"{start_pos:.2f}"]
                ff_cmd += [
                    "-i",
                    str(cache_file),
                    "-vn",
                    "-f",
                    "s16le",
                    "-ac",
                    str(CHANNELS),
                    "-ar",
                    str(SAMPLE_RATE),
                    "pipe:1",
                ]
                ffmpeg_proc = subprocess.Popen(
                    ff_cmd,
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    bufsize=CHUNK_BYTES * 4,
                )
            else:
                yt_cmd: list[str] = [
                    "yt-dlp",
                    "-q",
                    "--no-warnings",
                    "--no-playlist",
                    "-f",
                    "bestaudio[ext=m4a]/bestaudio[ext=webm]/bestaudio/best",
                    "-o",
                    "-",
                    url,
                ]
                ff_cmd = [
                    "ffmpeg",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-i",
                    "pipe:0",
                ]
                if start_pos > 0.0 and not is_live:
                    ff_cmd += ["-ss", f"{start_pos:.2f}"]
                ff_cmd += [
                    "-vn",
                    "-f",
                    "s16le",
                    "-ac",
                    str(CHANNELS),
                    "-ar",
                    str(SAMPLE_RATE),
                    "pipe:1",
                ]
                ytdlp_proc = subprocess.Popen(
                    yt_cmd,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    bufsize=65536,
                )
                ffmpeg_proc = subprocess.Popen(
                    ff_cmd,
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    bufsize=CHUNK_BYTES * 4,
                )

                if not is_live:
                    cache_part = AUDIO_CACHE_DIR / f"{cache_key}.{play_id}.part"
                    part_path = cache_part
                    yt_ref = ytdlp_proc
                    ff_ref = ffmpeg_proc

                    def _downloader() -> None:
                        total = 0
                        w_fp = None
                        try:
                            assert yt_ref.stdout is not None
                            w_fp = open(part_path, "wb")
                            while not stop_ev.is_set():
                                chunk = yt_ref.stdout.read(32768)
                                if not chunk:
                                    break
                                if not dl_state["overflow"] and (total + len(chunk)) <= MAX_CACHE_BYTES:
                                    w_fp.write(chunk)
                                    w_fp.flush()
                                    total += len(chunk)
                                    with dl_cond:
                                        dl_state["bytes"] = total
                                        dl_cond.notify_all()
                                else:
                                    if not dl_state["overflow"]:
                                        with dl_cond:
                                            dl_state["overflow"] = True
                                            dl_cond.notify_all()
                                            # Wait until _feeder finishes draining [0..total) so byte order is exact
                                            while not stop_ev.is_set() and not dl_state["drained"]:
                                                dl_cond.wait(timeout=0.25)
                                        try:
                                            w_fp.close()
                                        except Exception:
                                            pass
                                        w_fp = None
                                        try:
                                            part_path.unlink()
                                        except OSError:
                                            pass
                                    with direct_pipe_lock:
                                        if ff_ref.stdin and not ff_ref.stdin.closed:
                                            try:
                                                ff_ref.stdin.write(chunk)
                                                ff_ref.stdin.flush()
                                            except (BrokenPipeError, OSError):
                                                break
                                        else:
                                            break
                        except Exception:
                            pass
                        finally:
                            if w_fp is not None:
                                try:
                                    w_fp.close()
                                except Exception:
                                    pass
                            yt_rc = -1
                            if not stop_ev.is_set():
                                try:
                                    yt_rc = yt_ref.wait(timeout=2)
                                except Exception:
                                    yt_rc = -1
                            should_commit = (
                                not stop_ev.is_set()
                                and not dl_state["overflow"]
                                and yt_rc == 0
                                and total > 0
                                and part_path.exists()
                            )
                            if should_commit:
                                try:
                                    os.replace(part_path, cache_file)
                                    prune_audio_cache()
                                except OSError:
                                    try:
                                        part_path.unlink()
                                    except OSError:
                                        pass
                            else:
                                try:
                                    if part_path.exists():
                                        part_path.unlink()
                                except OSError:
                                    pass
                            with dl_cond:
                                dl_state["ok"] = should_commit
                                dl_state["done"] = True
                                dl_cond.notify_all()

                    def _feeder() -> None:
                        offset = 0
                        r_fp = None
                        try:
                            assert ff_ref.stdin is not None
                            while not stop_ev.is_set():
                                with dl_cond:
                                    while (
                                        not stop_ev.is_set()
                                        and not dl_state["done"]
                                        and not dl_state["overflow"]
                                        and dl_state["bytes"] <= offset
                                    ):
                                        dl_cond.wait(timeout=0.25)
                                    if stop_ev.is_set():
                                        break
                                    avail = dl_state["bytes"]
                                    done = dl_state["done"]
                                    overflow = dl_state["overflow"]
                                    committed = dl_state["ok"]

                                if offset < avail:
                                    src_path = cache_file if (done and committed and cache_file.exists()) else part_path
                                    if r_fp is None or r_fp.name != str(src_path):
                                        if r_fp is not None:
                                            try:
                                                r_fp.close()
                                            except Exception:
                                                pass
                                        if not src_path.exists():
                                            if done:
                                                break
                                            continue
                                        r_fp = open(src_path, "rb")
                                    r_fp.seek(offset)
                                    data = r_fp.read(min(32768, avail - offset))
                                    if data:
                                        with direct_pipe_lock:
                                            try:
                                                ff_ref.stdin.write(data)
                                                ff_ref.stdin.flush()
                                            except (BrokenPipeError, OSError):
                                                break
                                        offset += len(data)
                                    elif done:
                                        break
                                elif overflow:
                                    with dl_cond:
                                        dl_state["drained"] = True
                                        dl_cond.notify_all()
                                    return
                                elif done:
                                    break
                        except Exception:
                            pass
                        finally:
                            with dl_cond:
                                dl_state["drained"] = True
                                dl_cond.notify_all()
                            if r_fp is not None:
                                try:
                                    r_fp.close()
                                except Exception:
                                    pass
                            if not dl_state["overflow"]:
                                try:
                                    if ff_ref.stdin and not ff_ref.stdin.closed:
                                        ff_ref.stdin.close()
                                except Exception:
                                    pass

                    threading.Thread(target=_downloader, daemon=True).start()
                    threading.Thread(target=_feeder, daemon=True).start()
                else:
                    # Live stream: simple direct tee without caching
                    yt_ref = ytdlp_proc
                    ff_ref = ffmpeg_proc

                    def _live_pipe() -> None:
                        try:
                            assert yt_ref.stdout is not None
                            assert ff_ref.stdin is not None
                            while not stop_ev.is_set():
                                chunk = yt_ref.stdout.read(32768)
                                if not chunk:
                                    break
                                ff_ref.stdin.write(chunk)
                                ff_ref.stdin.flush()
                        except Exception:
                            pass
                        finally:
                            try:
                                if ff_ref.stdin and not ff_ref.stdin.closed:
                                    ff_ref.stdin.close()
                            except Exception:
                                pass

                    threading.Thread(target=_live_pipe, daemon=True).start()

            mpv_cmd: list[str] = [
                "mpv",
                "--no-video",
                "--no-terminal",
                "--really-quiet",
                "--cache=no",
                "--audio-buffer=0.06",
                "--demuxer=rawaudio",
                f"--demuxer-rawaudio-rate={SAMPLE_RATE}",
                f"--demuxer-rawaudio-channels={CHANNELS}",
                "--demuxer-rawaudio-format=s16le",
                f"--input-ipc-server={MPV_SOCK}",
                "-",
            ]

            mpv_proc = subprocess.Popen(
                mpv_cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                bufsize=CHUNK_BYTES * 2,
            )

            with self._lock:
                if stop_ev.is_set() or play_id != self._play_id:
                    terminate_proc(ytdlp_proc, 0.4)
                    terminate_proc(ffmpeg_proc, 0.4)
                    terminate_proc(mpv_proc, 0.4)
                    return
                self._ytdlp_proc = ytdlp_proc
                self._ffmpeg_proc = ffmpeg_proc
                self._mpv_proc = mpv_proc
                self._analyzer.reset()

            assert ffmpeg_proc.stdout is not None
            assert mpv_proc.stdin is not None

            chunks_sent = 0
            prefill = 2
            next_tick = time.monotonic()
            was_paused = False
            started_playing = False

            while not stop_ev.is_set() and play_id == self._play_id:
                if not pause_ev.is_set():
                    was_paused = True
                    pause_ev.wait(timeout=0.25)
                    continue

                if was_paused:
                    was_paused = False
                    next_tick = time.monotonic()

                raw = read_exact(ffmpeg_proc.stdout, CHUNK_BYTES)
                if not raw:
                    break
                if len(raw) < CHUNK_BYTES:
                    raw = raw + bytes(CHUNK_BYTES - len(raw))

                if stop_ev.is_set() or play_id != self._play_id:
                    break

                if not started_playing:
                    started_playing = True
                    next_tick = time.monotonic()
                    with self._lock:
                        if play_id == self._play_id and not stop_ev.is_set():
                            self.status = "playing"
                            self.error = None
                    self._broadcast_state()

                with self._lock:
                    vol = self.volume

                scaled_bytes, bands, bass, mid, treble, energy = self._analyzer.analyze_and_scale(raw, vol)

                try:
                    mpv_proc.stdin.write(scaled_bytes)
                    mpv_proc.stdin.flush()
                except (BrokenPipeError, OSError):
                    break

                chunks_sent += 1
                pos = start_pos + chunks_sent * CHUNK_DURATION

                with self._lock:
                    if play_id != self._play_id or stop_ev.is_set():
                        break
                    if self.status == "playing":
                        self.position = pos
                        self.bands = bands
                        self.bass = bass
                        self.mid = mid
                        self.treble = treble
                        self.energy = energy

                if self.status == "playing":
                    self._hub.broadcast(
                        "viz",
                        {
                            "b": bands,
                            "ba": bass,
                            "mi": mid,
                            "tr": treble,
                            "e": energy,
                            "p": round(pos, 2),
                        },
                    )

                if chunks_sent > prefill:
                    next_tick += CHUNK_DURATION
                    now = time.monotonic()
                    delay = next_tick - now
                    if delay > 0:
                        stop_ev.wait(timeout=delay)
                    elif delay < -0.2:
                        next_tick = now

            # Cleanly close pipes
            try:
                if mpv_proc.stdin:
                    mpv_proc.stdin.close()
            except Exception:
                pass

            if not stop_ev.is_set() and play_id == self._play_id:
                yt_err = ""
                ff_err = ""
                yt_rc = ytdlp_proc.poll() if ytdlp_proc is not None else 0
                ff_rc = ffmpeg_proc.poll()
                try:
                    if ytdlp_proc is not None and ytdlp_proc.stderr:
                        yt_err = ytdlp_proc.stderr.read().decode("utf-8", errors="ignore").strip()
                except Exception:
                    pass
                try:
                    if ffmpeg_proc.stderr:
                        ff_err = ffmpeg_proc.stderr.read().decode("utf-8", errors="ignore").strip()
                except Exception:
                    pass
                if chunks_sent == 0 and (
                    (ytdlp_proc is not None and yt_rc not in (None, 0))
                    or ff_rc not in (None, 0)
                ):
                    if ytdlp_proc is not None and yt_rc not in (None, 0) and yt_err:
                        msg = yt_err.splitlines()[-1]
                    elif ff_err:
                        msg = ff_err.splitlines()[-1]
                    else:
                        msg = "Error decodificando el stream"
                    with self._lock:
                        self.status = "error"
                        self.error = msg[:140]
                        self._zero_viz()
                    self._broadcast_state()
                else:
                    try:
                        mpv_proc.wait(timeout=0.5)
                    except Exception:
                        pass
                    with self._lock:
                        self.status = "idle"
                        self._zero_viz()
                        if self.duration > 0 and self.position >= self.duration - 2.0:
                            self.position = 0.0
                        if chunks_sent > 0 and self.playlist:
                            should_auto_advance = True
                    self._broadcast_state()

        except Exception as exc:
            if not stop_ev.is_set() and play_id == self._play_id:
                with self._lock:
                    self.status = "error"
                    self.error = str(exc)[:140]
                    self._zero_viz()
                self._broadcast_state()
        finally:
            terminate_proc(ytdlp_proc, 0.4)
            terminate_proc(ffmpeg_proc, 0.4)
            terminate_proc(mpv_proc, 0.4)
            if cache_part is not None:
                try:
                    if cache_part.exists():
                        cache_part.unlink()
                except OSError:
                    pass
            with self._lock:
                if self._ytdlp_proc is ytdlp_proc:
                    self._ytdlp_proc = None
                if self._ffmpeg_proc is ffmpeg_proc:
                    self._ffmpeg_proc = None
                if self._mpv_proc is mpv_proc:
                    self._mpv_proc = None
            try:
                if play_id == self._play_id and os.path.exists(MPV_SOCK):
                    os.remove(MPV_SOCK)
            except OSError:
                pass

        if should_auto_advance and not stop_ev.is_set() and play_id == self._play_id:
            threading.Thread(target=self.next_track, kwargs={"auto": True}, daemon=True).start()

    def toggle(self) -> dict[str, Any]:
        with self._lock:
            st = self.status
            track = dict(self.track) if self.track else None
            pos = self.position
            ff = self._ffmpeg_proc
            mv = self._mpv_proc

        if st == "playing":
            send_mpv_ipc(["set_property", "pause", True])
            with self._lock:
                self.status = "paused"
                self._pause_event.clear()
                self._zero_viz()
            self._broadcast_state()
            return self.snapshot()

        if st == "paused":
            alive = (
                ff is not None
                and ff.poll() is None
                and mv is not None
                and mv.poll() is None
            )
            if alive:
                send_mpv_ipc(["set_property", "pause", False])
                with self._lock:
                    self.status = "playing"
                    self._pause_event.set()
                self._broadcast_state()
                return self.snapshot()
            elif track and track.get("url"):
                return self.play(
                    url=track["url"],
                    title=track.get("title"),
                    channel=track.get("channel"),
                    duration=track.get("duration"),
                    start_pos=pos,
                    reuse_stream=True,
                )

        if st in ("idle", "error") and track and track.get("url"):
            return self.play(
                url=track["url"],
                title=track.get("title"),
                channel=track.get("channel"),
                duration=track.get("duration"),
                start_pos=0.0,
                reuse_stream=False,
            )

        return self.snapshot()

    def stop(self) -> dict[str, Any]:
        with self._lock:
            self._play_id += 1
            self._stop_event.set()
            self._pause_event.set()
            self.status = "idle"
            self.position = 0.0
            self.error = None
            self._zero_viz()
        self._kill_procs()
        self._broadcast_state()
        return self.snapshot()

    def seek(self, position: float | None = None, delta: float | None = None) -> dict[str, Any]:
        with self._lock:
            track = dict(self.track) if self.track else None
            is_live = self.is_live
            dur = self.duration
            cur = self.position
            st = self.status
        if not track or is_live or st not in ("playing", "paused", "loading"):
            return self.snapshot()

        if delta is not None:
            target = cur + float(delta)
        elif position is not None:
            target = float(position)
        else:
            return self.snapshot()

        if dur > 0:
            target = max(0.0, min(dur - 0.5, target))
        else:
            target = max(0.0, target)

        return self.play(
            url=track["url"],
            title=track.get("title"),
            channel=track.get("channel"),
            duration=dur,
            start_pos=target,
            reuse_stream=True,
        )

    def set_volume(self, volume: int | None = None, delta: int | None = None) -> dict[str, Any]:
        with self._lock:
            if delta is not None:
                new_vol = self.volume + int(delta)
            elif volume is not None:
                new_vol = int(volume)
            else:
                return self.snapshot()
            self.volume = max(0, min(100, new_vol))
            if self.volume == 0:
                self._zero_viz()
        self._broadcast_state()
        return self.snapshot()

    def playlist_add(self, item: dict[str, Any], play_if_idle: bool = False) -> dict[str, Any]:
        san = self._sanitize_item(item)
        if not san:
            return self.snapshot()
        should_play = False
        idx = -1
        with self._lock:
            existing = next(
                (i for i, p in enumerate(self.playlist) if p["id"] == san["id"] or p["url"] == san["url"]),
                None,
            )
            if existing is None:
                self.playlist.append(san)
                idx = len(self.playlist) - 1
                self._save_playlist()
            else:
                idx = existing
            if play_if_idle and self.status == "idle" and self.track is None:
                should_play = True
        if should_play:
            return self.play(
                url=san["url"],
                title=san["title"],
                channel=san["channel"],
                duration=san["duration"],
                track_id=san["id"],
                playlist_index=idx,
            )
        self._broadcast_state()
        return self.snapshot()

    def playlist_remove(self, index: int) -> dict[str, Any]:
        with self._lock:
            if not (0 <= index < len(self.playlist)):
                return self.snapshot()
            self.playlist.pop(index)
            if index == self.playlist_index:
                self.playlist_index = -1
            elif index < self.playlist_index:
                self.playlist_index -= 1
            self._save_playlist()
        self._broadcast_state()
        return self.snapshot()

    def playlist_move(self, src: int, dst: int) -> dict[str, Any]:
        with self._lock:
            n = len(self.playlist)
            if not (0 <= src < n and 0 <= dst < n) or src == dst:
                return self.snapshot()
            item = self.playlist.pop(src)
            self.playlist.insert(dst, item)
            cur = self.playlist_index
            if cur == src:
                self.playlist_index = dst
            elif src < cur <= dst:
                self.playlist_index -= 1
            elif dst <= cur < src:
                self.playlist_index += 1
            self._save_playlist()
        self._broadcast_state()
        return self.snapshot()

    def playlist_clear(self) -> dict[str, Any]:
        with self._lock:
            self.playlist = []
            self.playlist_index = -1
            self._save_playlist()
        self._broadcast_state()
        return self.snapshot()

    def playlist_set_mode(self, loop: bool | None = None, shuffle: bool | None = None) -> dict[str, Any]:
        with self._lock:
            if loop is not None:
                self.loop = bool(loop)
            if shuffle is not None:
                self.shuffle = bool(shuffle)
            self._save_playlist()
        self._broadcast_state()
        return self.snapshot()

    def playlist_play_index(self, index: int) -> dict[str, Any]:
        with self._lock:
            if not (0 <= index < len(self.playlist)):
                return self.snapshot()
            item = dict(self.playlist[index])
            self.playlist_index = index
            self._save_playlist()
        return self.play(
            url=item["url"],
            title=item["title"],
            channel=item["channel"],
            duration=item["duration"],
            track_id=item["id"],
            playlist_index=index,
        )

    def next_track(self, auto: bool = False) -> dict[str, Any]:
        with self._lock:
            n = len(self.playlist)
            if n == 0:
                return self.snapshot()
            if self.shuffle:
                if n == 1:
                    nxt = 0
                else:
                    choices = [i for i in range(n) if i != self.playlist_index]
                    nxt = random.choice(choices)
            else:
                nxt = self.playlist_index + 1
                if nxt >= n:
                    if self.loop or not auto:
                        nxt = 0
                    else:
                        return self.snapshot()
            item = dict(self.playlist[nxt])
            self.playlist_index = nxt
            self._save_playlist()
        return self.play(
            url=item["url"],
            title=item["title"],
            channel=item["channel"],
            duration=item["duration"],
            track_id=item["id"],
            playlist_index=nxt,
        )

    def prev_track(self) -> dict[str, Any]:
        with self._lock:
            pos = self.position
            st = self.status
            is_live = self.is_live
            n = len(self.playlist)
            cur = self.playlist_index
        if pos > 4.0 and st in ("playing", "paused") and not is_live:
            return self.seek(position=0.0)
        if n == 0:
            return self.snapshot()
        prv = (cur - 1) % n if cur >= 0 else 0
        return self.playlist_play_index(prv)


DAEMON = YouTubeAudioDaemon()


class ReusableThreadingHTTPServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True


class RequestHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt: str, *args: Any) -> None:
        return  # Keep daemon quiet

    def _add_cors(self) -> None:
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")

    def _send_json(self, code: int, payload: dict[str, Any]) -> None:
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        try:
            self.send_response(code)
            self._add_cors()
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass

    def _read_json(self) -> dict[str, Any]:
        length = int(self.headers.get("Content-Length") or "0")
        if length <= 0:
            return {}
        raw = self.rfile.read(length)
        if not raw:
            return {}
        try:
            data = json.loads(raw.decode("utf-8"))
            return data if isinstance(data, dict) else {}
        except Exception:
            return {}

    def do_OPTIONS(self) -> None:
        self.send_response(204)
        self._add_cors()
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self) -> None:
        path = urlparse(self.path).path
        if path == "/health":
            self._send_json(200, {"ok": True, "numpy": HAS_NUMPY})
            return
        if path == "/api/state":
            self._send_json(200, DAEMON.snapshot())
            return
        if path == "/api/events":
            self._handle_sse()
            return
        self._send_json(404, {"error": "Not found"})

    def _handle_sse(self) -> None:
        q = DAEMON.subscribe()
        try:
            self.send_response(200)
            self._add_cors()
            self.send_header("Content-Type", "text/event-stream; charset=utf-8")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "keep-alive")
            self.send_header("X-Accel-Buffering", "no")
            self.end_headers()

            init_data = json.dumps(DAEMON.snapshot(), ensure_ascii=False, separators=(",", ":"))
            self.wfile.write(f"event: state\ndata: {init_data}\n\n".encode("utf-8"))
            self.wfile.flush()

            while True:
                try:
                    event, data = q.get(timeout=15.0)
                    msg = f"event: {event}\ndata: {data}\n\n".encode("utf-8")
                except queue.Empty:
                    msg = b": keepalive\n\n"
                self.wfile.write(msg)
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass
        finally:
            DAEMON.unsubscribe(q)

    def do_POST(self) -> None:
        path = urlparse(self.path).path
        body = self._read_json()

        if path == "/api/search":
            res = DAEMON.search(str(body.get("query") or ""))
            self._send_json(200, res)
            return
        if path == "/api/play":
            url = str(body.get("url") or "").strip()
            if not url:
                self._send_json(400, {"error": "Missing url"})
                return
            state = DAEMON.play(
                url=url,
                title=body.get("title"),
                channel=body.get("channel"),
                duration=body.get("duration"),
                track_id=body.get("id"),
            )
            self._send_json(200, state)
            return
        if path == "/api/toggle":
            self._send_json(200, DAEMON.toggle())
            return
        if path == "/api/stop":
            self._send_json(200, DAEMON.stop())
            return
        if path == "/api/seek":
            self._send_json(
                200,
                DAEMON.seek(position=body.get("position"), delta=body.get("delta")),
            )
            return
        if path == "/api/volume":
            self._send_json(
                200,
                DAEMON.set_volume(volume=body.get("volume"), delta=body.get("delta")),
            )
            return
        if path == "/api/playlist/add":
            self._send_json(
                200,
                DAEMON.playlist_add(body, play_if_idle=bool(body.get("play_if_idle", False))),
            )
            return
        if path == "/api/playlist/remove":
            self._send_json(200, DAEMON.playlist_remove(int(body.get("index", -1))))
            return
        if path == "/api/playlist/play":
            self._send_json(200, DAEMON.playlist_play_index(int(body.get("index", -1))))
            return
        if path == "/api/playlist/move":
            self._send_json(
                200,
                DAEMON.playlist_move(int(body.get("from", -1)), int(body.get("to", -1))),
            )
            return
        if path == "/api/playlist/clear":
            self._send_json(200, DAEMON.playlist_clear())
            return
        if path == "/api/playlist/mode":
            self._send_json(
                200,
                DAEMON.playlist_set_mode(loop=body.get("loop"), shuffle=body.get("shuffle")),
            )
            return
        if path == "/api/next":
            self._send_json(200, DAEMON.next_track(auto=False))
            return
        if path == "/api/prev":
            self._send_json(200, DAEMON.prev_track())
            return
        self._send_json(404, {"error": "Not found"})


def _cleanup_pid() -> None:
    try:
        if PID_FILE.exists() and PID_FILE.read_text(encoding="utf-8").strip() == str(os.getpid()):
            PID_FILE.unlink()
    except OSError:
        pass


def main() -> None:
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    try:
        PID_FILE.write_text(str(os.getpid()), encoding="utf-8")
    except OSError:
        pass
    atexit.register(_cleanup_pid)

    server = ReusableThreadingHTTPServer((HOST, PORT), RequestHandler)

    def handle_signal(signum: int, frame: Any) -> None:
        DAEMON.shutdown()
        threading.Thread(target=server.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, handle_signal)
    signal.signal(signal.SIGINT, handle_signal)

    try:
        server.serve_forever()
    finally:
        DAEMON.shutdown()
        _cleanup_pid()


if __name__ == "__main__":
    main()
