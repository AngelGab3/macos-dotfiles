#!/usr/bin/env python3
"""Ada — 3-Level Model Router & Local Fast-Path Bridge for Antigravity CLI (agy).

Levels:
  - Level 0 (local): Deterministic sub-50ms execution for trivial Sequoia / macOS
    commands (Pomodoro, Reading Mode, Social Lock, Volume, YouTube Audio, Wallpaper,
    Audio/EQ/Find Buds, Time/Date, Battery, Session reset). Zero tokens.
  - Level 1 (fast): Persistent shared `agy server` on `gemini-4-hydrogen-low`
    with `--agent ada`, automatic session continuity (`--resume`), and concise
    voice-friendly Spanish responses.
  - Level 2 (deep): Explicit escalation via `--deep` or voice phrases ("modo profundo",
    "usa neon", "analiza a fondo") resuming the active conversation on
    `gemini-pro-orchestrator-neon` (with automatic fallback to `gemini-4-neon-high`).
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unicodedata
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable

HOME = Path.home()
SCRIPTS_DIR = HOME / "Scripts"
BIN_DIR = SCRIPTS_DIR / "bin"
ACTIONS_SH = SCRIPTS_DIR / "widgets" / "actions.sh"
CACHE_DIR = HOME / ".cache" / "sequoia-ada"
CONFIG_PATH = HOME / ".config" / "sequoia-ada" / "config.json"
SESSION_PATH = CACHE_DIR / "session.json"
MEMORY_PATH = HOME / "Notes" / "ada" / "memoria.md"
WA_PENDING_PATH = CACHE_DIR / "whatsapp_pending.json"
WA_PENDING_TTL_SECONDS = 60
MEMORY_TEMPLATE = "# Memoria de Ada\n\nPreferencias y datos que Ada debe recordar.\n\n## Notas\n"

DEFAULT_ROUTINES: dict[str, list[dict[str, Any]]] = {
    "estudio": [
        {"action": "reading_on", "params": {}},
        {"action": "lock_on", "params": {}},
        {"action": "pomo_start", "params": {}},
        {"action": "audio_eq_preset", "params": {"preset": "Studio"}},
        {"action": "yt_play_query", "params": {"query": "lofi hip hop para estudiar"}},
    ],
    "descanso": [
        {"action": "pomo_pause", "params": {}},
        {"action": "lock_off", "params": {}},
        {"action": "reading_off", "params": {}},
        {"action": "yt_stop", "params": {}},
        {"action": "audio_eq_preset", "params": {"preset": "Standard"}},
    ],
}

DEFAULT_CONFIG: dict[str, Any] = {
    "level1_model": "gemini-4-hydrogen-low",
    "level2_model": "gemini-pro-orchestrator-neon",
    "level2_fallback_model": "gemini-4-neon-high",
    "agent": "",
    "session_ttl_seconds": 900,
    "level1_timeout_seconds": 90,
    "level2_timeout_seconds": 240,
    "max_spoken_chars": 650,
    "yt_daemon_url": "http://127.0.0.1:8767",
    "agy_bin": "/opt/homebrew/bin/agy",
    "skip_permissions": True,
    "default_bt_device": "",
    "context_focused_window": True,
    "memory_path": str(MEMORY_PATH),
}

EXTRA_PATH = f"/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:{HOME / '.local' / 'bin'}"


def _build_env() -> dict[str, str]:
    env = os.environ.copy()
    cur = env.get("PATH", "")
    if EXTRA_PATH not in cur:
        env["PATH"] = f"{EXTRA_PATH}:{cur}" if cur else EXTRA_PATH
    return env


def load_config(path: Path = CONFIG_PATH) -> dict[str, Any]:
    cfg = dict(DEFAULT_CONFIG)
    if path.is_file():
        try:
            loaded = json.loads(path.read_text(encoding="utf-8"))
            if isinstance(loaded, dict):
                cfg.update(loaded)
        except Exception:
            pass
    return cfg


def load_session(path: Path = SESSION_PATH, ttl_seconds: int = 900) -> dict[str, Any]:
    if not path.is_file():
        return {}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        if not isinstance(data, dict):
            return {}
        updated = float(data.get("updated_at", 0))
        if ttl_seconds > 0 and updated > 0 and (time.time() - updated) > ttl_seconds:
            return {}
        return data
    except Exception:
        return {}


def save_session(data: dict[str, Any], path: Path = SESSION_PATH) -> None:
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        payload = dict(data)
        payload["updated_at"] = time.time()
        tmp = path.with_suffix(".tmp")
        tmp.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        tmp.replace(path)
    except Exception:
        pass


def clear_session(path: Path = SESSION_PATH) -> None:
    try:
        path.unlink(missing_ok=True)
    except Exception:
        pass


# MARK: - Text Normalization & Wake-Word Stripping


def fold_text(text: str) -> str:
    """Lowercase, strip Spanish accents, normalize whitespace."""
    nfkd = unicodedata.normalize("NFKD", text or "")
    stripped = "".join(ch for ch in nfkd if not unicodedata.combining(ch))
    return re.sub(r"\s+", " ", stripped.lower()).strip()


_WAKE_PREFIX_RE = re.compile(
    r"^(?:(?:oye|hola|hey|ey|ok|okay|eh|buenas)\s+)*h?ada(?:[\s,:;!\.\-?]+|$)",
    re.IGNORECASE,
)


def strip_wake_word(raw: str) -> str:
    """Remove leading wake word ('Ada', 'Oye Ada', 'Hola Hada', etc.) cleanly."""
    text = (raw or "").strip()
    if not text:
        return ""
    # Check against folded prefix while preserving original casing/accents in remainder.
    m = _WAKE_PREFIX_RE.match(fold_text(text))
    if not m:
        return text
    # Strip matching words from original string via accent-tolerant regex.
    orig_re = re.compile(
        r"^(?:(?:oye|hola|hey|ey|ok|okay|eh|buenas)\s+)*h?[aá]da(?:[\s,:;!\.\-?¿¡]+|$)",
        re.IGNORECASE,
    )
    cleaned = orig_re.sub("", text, count=1).strip()
    return cleaned


# MARK: - Speech Sanitizer (TTS-Safe Plain Spanish)


def sanitize_for_speech(text: str, max_chars: int = 650) -> str:
    """Strip Markdown, tables, code fences, and raw URLs for natural TTS output."""
    if not text:
        return ""
    s = text.strip()
    # Remove fenced code blocks completely (mentioning on-screen code instead)
    s = re.sub(r"```[\s\S]*?```", " Código en pantalla. ", s)
    # Convert markdown links [label](url) -> label
    s = re.sub(r"\[([^\]]+)\]\((?:https?://|file://)[^)]+\)", r"\1", s)
    # Remove raw URLs and file:// URIs / long absolute paths
    s = re.sub(r"https?://\S+", "el enlace en pantalla", s)
    s = re.sub(r"file://\S+", "el archivo en pantalla", s)
    s = re.sub(r"(?:^|(?<=\s))(?:/Users/\S+|~/\S+/\S+)", "el archivo en pantalla", s)
    # Remove markdown table separator lines
    s = re.sub(r"(?m)^\s*\|?[\s:\-]+\|[\s:\-|]*$", "", s)
    # Replace pipe delimiters in tables with commas
    s = re.sub(r"\s*\|\s*", ", ", s)
    # Remove markdown headings, blockquotes, list markers
    s = re.sub(r"(?m)^\s{0,3}#{1,6}\s+", "", s)
    s = re.sub(r"(?m)^\s*>\s?", "", s)
    s = re.sub(r"(?m)^\s*[-*•+]\s+", "", s)
    s = re.sub(r"(?m)^\s*\d+\.\s+", "", s)
    # Remove inline markdown formatting
    s = re.sub(r"`([^`]+)`", r"\1", s)
    s = re.sub(r"\*\*([^*]+)\*\*", r"\1", s)
    s = re.sub(r"__([^_]+)__", r"\1", s)
    s = re.sub(r"(?<!\w)\*([^*]+)\*(?!\w)", r"\1", s)
    s = re.sub(r"(?<!\w)_([^_]+)_(?!\w)", r"\1", s)
    s = re.sub(r"~~([^~]+)~~", r"\1", s)
    # Collapse newlines into natural spoken pauses
    s = re.sub(r"\n{2,}", ". ", s)
    s = re.sub(r"\n", ". ", s)
    s = re.sub(r"\.\s*\.", ".", s)
    s = re.sub(r",\s*,+", ",", s)
    s = re.sub(r"\s+", " ", s).strip()
    s = s.strip(" ,;")

    if max_chars > 40 and len(s) > max_chars:
        cut = s[: max_chars - 30]
        last_sep = max(cut.rfind(". "), cut.rfind("? "), cut.rfind("! "))
        if last_sep > max_chars // 2:
            cut = cut[: last_sep + 1]
        else:
            cut = cut.rsplit(" ", 1)[0].rstrip(",;:") + "."
        s = f"{cut} Te dejé el resto en pantalla."
    return s


# MARK: - Level 2 Escalation Detection

_DEEP_PATTERNS = [
    re.compile(r"\b(?:modo\s+profundo|deep\s+mode)\b"),
    re.compile(r"\b(?:piensa|razona|analiza|investiga)\s+(?:a\s+fondo|profundo|en\s+profundidad|bien\s+a\s+fondo)\b"),
    re.compile(r"\b(?:analisis|análisis)\s+profundo\b"),
    re.compile(r"\b(?:usa|con)\s+(?:neon|el\s+orquestador|orquestador|pro|nivel\s+2|nivel\s+dos)\b"),
    re.compile(r"\b(?:escala|sube)\s+(?:a\s+)?(?:nivel\s+2|nivel\s+dos|profundo|neon)\b"),
    re.compile(r"^\s*profundiza(?:\s+en\b|\s+sobre\b|\s*$)"),
]

_DEEP_LEADING_STRIP_RE = re.compile(
    r"^(?:en\s+)?(?:modo\s+profundo|deep\s+mode|usa\s+neon|con\s+neon|usa\s+el\s+orquestador|nivel\s+2)[\s,:;\-]+",
    re.IGNORECASE,
)


def detect_level2(text: str, force_deep: bool = False) -> tuple[bool, str]:
    """Return (is_level2, cleaned_prompt)."""
    cleaned = (text or "").strip()
    if force_deep:
        stripped = _DEEP_LEADING_STRIP_RE.sub("", cleaned).strip()
        return True, stripped or cleaned
    folded = fold_text(cleaned)
    for pat in _DEEP_PATTERNS:
        if pat.search(folded):
            stripped = _DEEP_LEADING_STRIP_RE.sub("", cleaned).strip()
            if fold_text(stripped) in ("", "profundiza", "piensa profundo", "modo profundo", "usa neon"):
                return True, "Profundiza en el tema anterior con mayor análisis y precisión."
            return True, stripped or cleaned
    return False, cleaned


# MARK: - Level 0 Local Fast-Path Classifier


@dataclass
class LocalIntent:
    action: str
    params: dict[str, Any]


# Guard words that indicate an agentic / multi-step question, NOT a Level 0 shortcut.
_AGENTIC_GUARD_RE = re.compile(
    r"\b("
    r"por\s+que|porque|como\s+funciona|explica|expl[ií]came|resumen|resume|"
    r"calendario|agenda|reunion|reuniones|evento|eventos|notion|drive|correo|email|"
    r"obsidian|documento|archivo|codigo|script|python|swift|rust|git|commit|"
    r"analiza|investiga|compara|traduce|escribe|redacta|calcula|demuestra|"
    r"modo\s+profundo|profundiza|neon|orquestador"
    r")\b"
)

# Informational / general-knowledge questions should go to Level 1, never mutate local state.
_INFO_QUESTION_RE = re.compile(
    r"^(?:que\s+es|que\s+son|quien\s+|quienes\s+|cual\s+es|cuales\s+son|"
    r"cuanto\s+(?:cuesta|vale|mide|pesa|dura)|donde\s+|cuando\s+|como\s+se\s+|"
    r"dime\s+sobre|cuentame\s+sobre|hablame\s+de|que\s+significa)\b"
)

# Action verbs indicating a compound second command after " y " inside a music query.
_COMPOUND_CMD_AFTER_Y_RE = re.compile(
    r"\s+y\s+(?:revisa|abre|pon|ponme|sube|baja|subele|bajale|dime|activa|desactiva|"
    r"cambia|manda|envia|crea|busca|silencia|apaga|enciende|deten|pausa|reinicia|salta)\b"
)

_SPANISH_NUM: dict[str, int] = {
    "uno": 1, "una": 1, "dos": 2, "tres": 3, "cuatro": 4, "cinco": 5,
    "seis": 6, "siete": 7, "ocho": 8, "nueve": 9, "diez": 10,
}

_EQ_PRESET_MAP: dict[str, str] = {
    "standard": "Standard",
    "estandar": "Standard",
    "bass boost": "Bass Boost",
    "bajos": "Bass Boost",
    "vocal": "Vocal",
    "voz": "Vocal",
    "acoustic": "Acoustic",
    "acustico": "Acoustic",
    "studio": "Studio",
    "estudio": "Studio",
    "night": "Night",
    "noche": "Night",
}

_MEMORY_ADD_RAW_RE = re.compile(
    r"^(?:recuerda\s+que|acu[eé]rdate\s+(?:de\s+)?que|"
    r"guarda\s+en\s+(?:tu\s+)?memoria(?:\s+que)?|"
    r"anota\s+en\s+(?:tu\s+)?memoria(?:\s+que)?)\s+(.+)$",
    re.IGNORECASE,
)

_BT_AUDIO_KW_RE = re.compile(r"(buds|airpods|audifonos|headphones|freebuds|galaxy)")

_WA_FAV_ADD_RAW_RE = re.compile(
    r"^(?:"
    r"(?:agrega|a[nñ]ade|pon)\s+a\s+(.+?)\s+a\s+(?:mis\s+)?favoritos\s+(?:de\s+|en\s+)?whatsapp|"
    r"av[ií]same\s+cuando\s+(?:me\s+)?escriba\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|"
    r"av[ií]same\s+de\s+(.+?)\s+(?:en|por)\s+whatsapp"
    r")$",
    re.IGNORECASE,
)

_WA_FAV_REMOVE_RAW_RE = re.compile(
    r"^(?:"
    r"(?:quita|elimina|saca)\s+a\s+(.+?)\s+de\s+(?:mis\s+)?favoritos\s+(?:de\s+|en\s+)?whatsapp|"
    r"(?:ya\s+no\s+me\s+avises|deja\s+de\s+avisarme)\s+de\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?"
    r")$",
    re.IGNORECASE,
)

_WA_OPEN_RAW_RE = re.compile(
    r"^(?:abre|abrir)\s+(?:whatsapp\s+(?:con|de)\s+|el\s+chat\s+(?:de|con)\s+)(.+)$",
    re.IGNORECASE,
)

_WA_LAST_FROM_RAW_RE = re.compile(
    r"^(?:"
    r"qu[eé]\s+me\s+escribi[oó]\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|"
    r"[uú]ltimo\s+mensaje\s+de\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|"
    r"l[eé]e(?:me)?\s+(?:el\s+mensaje|los\s+mensajes|lo\s+que\s+(?:me\s+)?escribi[oó])\s+de\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|"
    r"l[eé]eme\s+lo\s+que\s+(?:me\s+)?escribi[oó]\s+(.+?)(?:\s+(?:en|por)\s+whatsapp)?|"
    r"qu[eé]\s+dice\s+(?:el\s+mensaje\s+de\s+)?(.+?)\s+(?:en|por)\s+whatsapp|"
    r"qu[eé]\s+dijo\s+(.+?)\s+(?:en|por)\s+whatsapp"
    r")$",
    re.IGNORECASE,
)

_WA_SEND_RAW_RES = [
    re.compile(
        r"^(?:m[aá]ndale|manda|env[ií]ale|env[ií]a)\s+(?:un\s+)?(?:mensaje(?:\s+(?:de|por)\s+whatsapp)?|whatsapp)\s+a\s+(.+?)\s*(?:diciendo(?:\s+que)?|que\s+diga|:)\s*(.+)$",
        re.IGNORECASE,
    ),
    re.compile(
        r"^(?:dile|escr[ií]bele)\s+a\s+(.+?)\s+(?:por|en)\s+whatsapp\s+(?:que|diciendo(?:\s+que)?|:)\s*(.+)$",
        re.IGNORECASE,
    ),
    re.compile(
        r"^escr[ií]bele\s+a\s+(.+?)\s+(?:diciendo(?:\s+que)?|que\s+diga|:)\s*(.+)$",
        re.IGNORECASE,
    ),
    re.compile(
        r"^(?:resp[oó]ndele|cont[eé]stale)\s+a\s+(.+?)\s+(?:por\s+whatsapp\s+)?(?:que|diciendo(?:\s+que)?|:)\s*(.+)$",
        re.IGNORECASE,
    ),
]

_WA_REPLY_LAST_RAW_RE = re.compile(
    r"^(?:resp[oó]ndele|cont[eé]stale)\s+(?:por\s+whatsapp\s+)?(?:que|diciendo(?:\s+que)?|:)\s*(.+)$",
    re.IGNORECASE,
)


def _load_fetch_whatsapp() -> Any:
    widgets_dir = str(SCRIPTS_DIR / "widgets")
    if widgets_dir not in sys.path:
        sys.path.insert(0, widgets_dir)
    try:
        import fetch_whatsapp as fw  # type: ignore
        return fw
    except Exception:
        return None


def _resolve_wa_paths(cfg: dict[str, Any], fw: Any) -> tuple[Path | None, Path, Path | None]:
    raw_db = str(cfg.get("whatsapp_db_path") or "").strip()
    db_path = Path(raw_db).expanduser() if raw_db else None
    raw_fav = str(cfg.get("whatsapp_favorites_path") or "").strip()
    fav_path = Path(raw_fav).expanduser() if raw_fav else fw.FAVORITES_PATH
    if "whatsapp_cache_path" in cfg:
        raw_cache = str(cfg.get("whatsapp_cache_path") or "").strip()
        cache_path: Path | None = Path(raw_cache).expanduser() if raw_cache else None
    elif raw_fav or raw_db:
        cache_path = None
    else:
        cache_path = fw.CACHE_PATH
    return db_path, fav_path, cache_path


def _find_edge_tts_bin() -> str | None:
    candidates = [
        str(HOME / ".local" / "bin" / "edge-tts"),
        "/opt/homebrew/bin/edge-tts",
        "/usr/local/bin/edge-tts",
    ]
    for c in candidates:
        if os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    return shutil.which("edge-tts")


def _read_ada_tts_prefs(
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
) -> tuple[bool, str, float]:
    enabled = True
    voice_id = "edge:es-MX-DaliaNeural"
    speech_rate = 1.0
    try:
        res = _run_cmd(["defaults", "read", "com.sequoia.ada-overlay"], timeout=3.0, runner=runner)
        out = res.stdout or ""
        m_en = re.search(r'"?ada\.ttsEnabled"?\s*=\s*(\d+)', out)
        if m_en:
            enabled = int(m_en.group(1)) != 0
        m_v = re.search(r'"?ada\.voiceId"?\s*=\s*"?([^";\n]+)"?', out)
        if m_v:
            voice_id = m_v.group(1).strip()
        m_r = re.search(r'"?ada\.speechRate"?\s*=\s*"?([0-9.]+)"?', out)
        if m_r:
            speech_rate = max(0.80, min(1.60, float(m_r.group(1))))
    except Exception:
        pass
    return enabled, voice_id, speech_rate


def _speak_proactive(
    text: str,
    title: str = "Ada · WhatsApp",
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
) -> None:
    clean = (text or "").strip()
    if not clean:
        return

    # macOS notification banner
    esc_text = clean.replace("\\", "\\\\").replace('"', '\\"')
    esc_title = title.replace("\\", "\\\\").replace('"', '\\"')
    try:
        _run_cmd(
            ["osascript", "-e", f'display notification "{esc_text}" with title "{esc_title}"'],
            timeout=4.0,
            runner=runner,
        )
    except Exception:
        pass

    enabled, voice_id, speech_rate = _read_ada_tts_prefs(runner=runner)
    if not enabled:
        return

    edge_bin = _find_edge_tts_bin() if voice_id.startswith("edge:") else None
    if edge_bin:
        edge_voice = voice_id[5:]
        pct = max(-30, min(75, int(round((speech_rate - 1.0) * 100.0))))
        rate_arg = f"--rate=+{pct}%" if pct >= 0 else f"--rate={pct}%"
        tmp_path: str | None = None
        try:
            fd, tmp_path = tempfile.mkstemp(prefix="ada_wa_", suffix=".mp3")
            os.close(fd)
            res = _run_cmd(
                [edge_bin, "--voice", edge_voice, rate_arg, "--text", clean, "--write-media", tmp_path],
                timeout=6.0,
                runner=runner,
            )
            if res.returncode == 0 and os.path.isfile(tmp_path) and os.path.getsize(tmp_path) > 256:
                _run_cmd(["afplay", tmp_path], timeout=25.0, runner=runner)
                return
        except Exception:
            pass
        finally:
            if tmp_path:
                try:
                    os.unlink(tmp_path)
                except Exception:
                    pass

    try:
        _run_cmd(["/usr/bin/say", "-v", "Paulina", clean], timeout=20.0, runner=runner)
    except Exception:
        pass


def _format_wa_alert(
    alerts: list[dict[str, Any]],
    announce_preview: bool = False,
    ask_to_read: bool = True,
) -> str:
    if not alerts:
        return ""
    if len(alerts) == 1:
        name = str(alerts[0].get("name") or "un contacto favorito")
        msg = f"Te escribió {name} por WhatsApp."
        preview = str(alerts[0].get("preview") or "").strip()
        if announce_preview and preview:
            return msg + f" Dice: {preview}"
        if ask_to_read:
            return msg + " ¿Quieres que te lo lea?"
        return msg
    if len(alerts) == 2:
        n1 = str(alerts[0].get("name") or "un contacto")
        n2 = str(alerts[1].get("name") or "otro contacto")
        msg = f"Te escribieron {n1} y {n2} por WhatsApp."
        return msg + (" ¿Quieres que te los lea?" if (ask_to_read and not announce_preview) else "")
    n1 = str(alerts[0].get("name") or "un contacto")
    n2 = str(alerts[1].get("name") or "otro contacto")
    rest = len(alerts) - 2
    msg = f"Tienes mensajes nuevos en WhatsApp de {n1}, {n2} y otros {rest}."
    return msg + (" ¿Quieres que te los lea?" if (ask_to_read and not announce_preview) else "")


def _resolve_wa_pending_path(cfg: dict[str, Any]) -> Path:
    raw = str(cfg.get("whatsapp_pending_path") or "").strip()
    return Path(raw).expanduser() if raw else WA_PENDING_PATH


def save_pending_wa_alert(alerts: list[dict[str, Any]], path: Path = WA_PENDING_PATH) -> None:
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix(path.suffix + ".tmp")
        payload = {"created_at": time.time(), "alerts": list(alerts)}
        tmp.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        tmp.replace(path)
    except Exception:
        pass


def load_pending_wa_alert(
    path: Path = WA_PENDING_PATH,
    ttl_seconds: int = WA_PENDING_TTL_SECONDS,
) -> list[dict[str, Any]]:
    if not path.is_file():
        return []
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        if not isinstance(data, dict):
            return []
        created_at = float(data.get("created_at", 0))
        if ttl_seconds > 0 and (time.time() - created_at) > ttl_seconds:
            return []
        alerts = data.get("alerts")
        if isinstance(alerts, list):
            return [a for a in alerts if isinstance(a, dict)]
    except Exception:
        pass
    return []


def clear_pending_wa_alert(path: Path = WA_PENDING_PATH) -> None:
    try:
        path.unlink(missing_ok=True)
    except Exception:
        pass


_WA_YES_RE = re.compile(
    r"^(?:si|si\s+por\s+favor|por\s+favor|claro|dale|va|andale|ok|okay|bueno|"
    r"leelo|leelos|leemelo|leemelos|lee\s+(?:el\s+mensaje|los\s+mensajes)|"
    r"dime\s+que\s+dice(?:n)?|que\s+dice(?:n)?)$"
)

_WA_NO_RE = re.compile(
    r"^(?:no|no\s+gracias|gracias|luego|despues|mas\s+tarde|ahorita\s+no|"
    r"ahora\s+no|dejalo(?:\s+asi)?|ignoralo|no\s+hace\s+falta)$"
)


def match_pending_wa_reply(text: str, pending_alerts: list[dict[str, Any]]) -> LocalIntent | None:
    if not pending_alerts:
        return None
    f = fold_text(text)
    f_clean = re.sub(r"[¿?¡!.,;:]+", " ", f)
    f_clean = re.sub(r"\s+", " ", f_clean).strip()
    if not f_clean:
        return None
    if _WA_YES_RE.match(f_clean):
        return LocalIntent("wa_read_pending", {})
    if _WA_NO_RE.match(f_clean):
        return LocalIntent("wa_dismiss_pending", {})
    return None


def _whatsapp_watcher_loop(
    stop_event: threading.Event,
    busy_event: threading.Event,
    cfg: dict[str, Any],
) -> None:
    """Lightweight mtime-gated watcher for incoming WhatsApp favorite alerts.

    Intentionally does NOT silence alerts during Pomodoro or Social Lock.
    """
    last_mtime: float | None = None
    while not stop_event.is_set():
        poll_sec = 30
        try:
            fw = _load_fetch_whatsapp()
            if fw is None:
                stop_event.wait(60)
                continue
            db_override, fav_path, _ = _resolve_wa_paths(cfg, fw)
            fav_cfg = fw.load_favorites_config(fav_path)
            poll_sec = max(10, min(300, int(fav_cfg.get("poll_seconds", 30))))

            if fav_cfg.get("enabled", True) and fav_cfg.get("favorites"):
                resolved_db, status = fw.locate_db(db_override)
                if status == "ok" and resolved_db is not None:
                    try:
                        cur_mtime = fw.get_db_mtime(resolved_db)
                    except Exception:
                        cur_mtime = None
                    if cur_mtime is not None and cur_mtime != last_mtime:
                        last_mtime = cur_mtime
                        alerts = fw.check_new_favorite_messages(
                            db_path=db_override,
                            favorites_path=fav_path,
                            seen_path=fw.SEEN_PATH,
                        )
                        if alerts:
                            try:
                                _run_cmd(["/bin/bash", str(ACTIONS_SH), "wa-refresh"], timeout=5.0)
                            except Exception:
                                pass
                            waited = 0.0
                            while busy_event.is_set() and waited < 5.0 and not stop_event.is_set():
                                stop_event.wait(0.25)
                                waited += 0.25
                            if not stop_event.is_set():
                                announce_preview = bool(fav_cfg.get("announce_preview", False))
                                ask_to_read = bool(fav_cfg.get("conversational_read", True)) and not announce_preview
                                if ask_to_read:
                                    save_pending_wa_alert(alerts, path=_resolve_wa_pending_path(cfg))
                                spoken = _format_wa_alert(
                                    alerts,
                                    announce_preview=announce_preview,
                                    ask_to_read=ask_to_read,
                                )
                                _speak_proactive(spoken)
                                if ask_to_read and not stop_event.is_set() and not busy_event.is_set():
                                    stop_event.wait(0.25)
                                    if not stop_event.is_set() and not busy_event.is_set():
                                        try:
                                            _run_cmd(
                                                ["/bin/bash", str(SCRIPTS_DIR / "ada" / "ada_ctl.sh"), "voice"],
                                                timeout=4.0,
                                            )
                                        except Exception:
                                            pass
        except Exception:
            pass
        stop_event.wait(poll_sec)


def _parse_num(tok: str) -> int | None:
    t = fold_text(tok)
    if t.isdigit():
        val = int(t)
        return val if 1 <= val <= 10 else None
    return _SPANISH_NUM.get(t)


def _resolve_memory_path(cfg: dict[str, Any]) -> Path:
    raw = str(cfg.get("memory_path") or "").strip()
    return Path(raw).expanduser() if raw else MEMORY_PATH


def load_memory_snippet(cfg: dict[str, Any], max_chars: int = 1500) -> str:
    """Return the most recent non-header lines of Ada's persistent memory file."""
    path = _resolve_memory_path(cfg)
    if not path.is_file():
        return ""
    try:
        lines = [
            ln.strip()
            for ln in path.read_text(encoding="utf-8").splitlines()
            if ln.strip() and not ln.strip().startswith("#")
        ]
    except Exception:
        return ""
    if not lines:
        return ""
    selected: list[str] = []
    total = 0
    for ln in reversed(lines):
        add = len(ln) + (1 if selected else 0)
        if selected and total + add > max_chars:
            break
        selected.append(ln)
        total += add
    selected.reverse()
    snippet = "\n".join(selected)
    if len(snippet) > max_chars:
        snippet = snippet[-max_chars:]
    return snippet


def get_focused_window_context(
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
) -> str:
    """Return a concise summary of the currently focused AeroSpace window, or ''."""
    try:
        res = _run_cmd(
            ["aerospace", "list-windows", "--focused", "--format", "%{app-name}|%{window-title}|%{workspace}"],
            timeout=1.5,
            runner=runner,
        )
    except (subprocess.TimeoutExpired, OSError):
        return ""
    except Exception:
        return ""
    if res.returncode != 0:
        return ""
    line = (res.stdout or "").strip().splitlines()
    if not line:
        return ""
    parts = line[0].split("|")
    if len(parts) < 3:
        return ""
    app = parts[0].strip()
    ws = parts[-1].strip()
    title = "|".join(parts[1:-1]).strip()
    if not app or fold_text(app) == "ada":
        return ""
    if len(title) > 120:
        title = title[:120].rstrip()
    if title:
        return f"App enfocada: {app}; ventana: {title}; workspace: {ws}."
    return f"App enfocada: {app}; workspace: {ws}."


def build_context_prefix(
    cfg: dict[str, Any],
    include_memory: bool = True,
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
) -> str:
    """Build optional [Contexto: ...] and [Memoria de Ada ...] prefix for L1/L2 prompts."""
    chunks: list[str] = []
    if cfg.get("context_focused_window", True):
        focused = get_focused_window_context(runner=runner)
        if focused:
            chunks.append(f"[Contexto: {focused}]")
    if include_memory:
        mem = load_memory_snippet(cfg)
        if mem:
            chunks.append(f"[Memoria de Ada (preferencias del usuario): {mem}]")
    if not chunks:
        return ""
    return " ".join(chunks) + " "


def match_level0(text: str) -> LocalIntent | None:
    """Deterministically match trivial local macOS / Sequoia commands (0 tokens)."""
    raw = (text or "").strip()
    if not raw:
        return None
    f = fold_text(raw)
    f_clean = re.sub(r"[¿?¡!.,;:]+", " ", f)
    f_clean = re.sub(r"\s+", " ", f_clean).strip()
    if not f_clean:
        return None

    # 0a. Persistent memory ("recuerda que ...", preserving original accents; never "recuérdame")
    m_mem = _MEMORY_ADD_RAW_RE.match(raw.strip(" \t\r\n¿?¡!"))
    if m_mem:
        mem_text = m_mem.group(1).strip().rstrip(".").strip()
        if mem_text:
            return LocalIntent("memory_add", {"text": mem_text})

    # 0a2. WhatsApp favorites add / remove (preserve accents from raw)
    raw_trimmed = raw.strip(" \t\r\n¿?¡!.,;:")
    m_wa_add = _WA_FAV_ADD_RAW_RE.match(raw_trimmed)
    if m_wa_add:
        contact = next((g for g in m_wa_add.groups() if g), "").strip(" \t\r\n.,;:")
        if contact and len(contact.split()) <= 6:
            return LocalIntent("wa_fav_add", {"name": contact})
    m_wa_rem = _WA_FAV_REMOVE_RAW_RE.match(raw_trimmed)
    if m_wa_rem:
        contact = next((g for g in m_wa_rem.groups() if g), "").strip(" \t\r\n.,;:")
        if contact and len(contact.split()) <= 6:
            return LocalIntent("wa_fav_remove", {"name": contact})

    # 0a3. WhatsApp open chat / last message from contact (before 9-word / agentic guards)
    m_wa_open = _WA_OPEN_RAW_RE.match(raw_trimmed)
    if m_wa_open:
        contact = m_wa_open.group(1).strip(" \t\r\n.,;:")
        if contact and len(contact.split()) <= 6:
            return LocalIntent("wa_open", {"name": contact})
    m_wa_last = _WA_LAST_FROM_RAW_RE.match(raw_trimmed)
    if m_wa_last:
        contact = next((g for g in m_wa_last.groups() if g), "").strip(" \t\r\n.,;:")
        if contact and len(contact.split()) <= 6:
            return LocalIntent("wa_last_from", {"name": contact})

    for _sre in _WA_SEND_RAW_RES:
        m_ws = _sre.match(raw_trimmed)
        if m_ws:
            contact = m_ws.group(1).strip(" \t\r\n.,;:")
            msg = m_ws.group(2).strip()
            if contact and len(contact.split()) <= 6 and msg:
                return LocalIntent("wa_send_draft", {"name": contact, "message": msg})
    m_wrl = _WA_REPLY_LAST_RAW_RE.match(raw_trimmed)
    if m_wrl:
        msg = m_wrl.group(1).strip()
        if msg:
            return LocalIntent("wa_reply_last", {"message": msg})

    # 0b. One-phrase routines ("modo estudio", "modo descanso")
    if re.match(
        r"^(?:(?:activa|pon|inicia|entra\s+en|empieza)\s+)?(?:el\s+)?modo\s+(?:estudio|estudiar|foco|concentracion|enfoque)$",
        f_clean,
    ):
        return LocalIntent("routine", {"name": "estudio"})
    if re.match(
        r"^(?:(?:activa|pon|inicia|entra\s+en)\s+)?(?:el\s+)?modo\s+(?:descanso|relax|break)$",
        f_clean,
    ) or re.match(
        r"^(?:termina|sal\s+del|desactiva|apaga)\s+(?:el\s+)?modo\s+(?:estudio|foco|concentracion)$",
        f_clean,
    ):
        return LocalIntent("routine", {"name": "descanso"})

    # 0c. Quick app shortcut that may contain " y " ("abre geometría y física")
    if re.match(r"^(?:abre|abrir)\s+(?:geometria|geometry)(?:\s+(?:y|and)\s+fisica)?$", f_clean):
        return LocalIntent("open_geometry", {})
    if re.match(r"^(?:abre|abrir)\s+(?:el\s+)?piano$", f_clean):
        return LocalIntent("open_piano", {})

    # 1. Explicit music search/play allows longer song names (e.g., "pon música lofi hip hop beats")
    m_play = re.match(
        r"^(?:pon|reproduce|ponme|escuchar|busca)\s+(?:la\s+cancion\s+|musica\s+(?:de\s+)?|en\s+youtube\s+)(.+)$",
        f_clean,
    )
    if m_play:
        query_tail = m_play.group(1).strip()
        if query_tail and query_tail not in ("el pomodoro", "pomodoro", "modo lectura", "modo lock"):
            # Guard against "pon en el calendario...", agentic words, or compound commands ("... y súbele al volumen")
            if (
                not re.search(r"\b(calendario|agenda|notion|nota|alarma|recordatorio)\b", query_tail)
                and not _AGENTIC_GUARD_RE.search(query_tail)
                and not _COMPOUND_CMD_AFTER_Y_RE.search(query_tail)
            ):
                return LocalIntent("yt_play_query", {"query": query_tail})

    # 2. Guard against long or complex multi-part sentences
    words = f_clean.split()
    if len(words) > 9:
        return None
    # Reject compound "X y Y" unless it's "blanco y negro"
    if " y " in f_clean and "blanco y negro" not in f_clean:
        return None

    # Session reset (always allowed even if "nueva conversacion")
    if re.search(
        r"\b(nueva\s+conversacion|reinicia\s+(?:la\s+)?conversacion|olvida\s+(?:todo|esto|la\s+conversacion)|empieza\s+de\s+cero|limpia\s+(?:la\s+)?sesion)\b",
        f_clean,
    ):
        return LocalIntent("session_reset", {})

    # Quick apps (explicit "abre ..." before agentic guard so "abre el calendario" works!)
    if re.match(r"^(?:abre|abrir)\s+(?:mi\s+|la\s+)?nota\s+(?:diaria|de\s+hoy)$", f_clean):
        return LocalIntent("open_daily_note", {})
    if re.match(r"^(?:abre|abrir)\s+(?:el\s+)?(?:calendario|notion\s+calendar)$", f_clean):
        return LocalIntent("open_calendar", {})
    if re.match(r"^(?:abre|abrir)\s+kandly$", f_clean):
        return LocalIntent("open_kandly", {})
    if re.match(r"^(?:abre|abrir)\s+whatsapp$", f_clean):
        return LocalIntent("wa_open", {"name": ""})
    if re.match(
        r"^(?:(?:ver|dime|cuales\s+son|quienes\s+son)\s+)?(?:mis\s+|la\s+lista\s+de\s+|lista\s+de\s+)?favoritos\s+de\s+whatsapp$",
        f_clean,
    ) or re.match(r"^de\s+quien(?:es)?\s+me\s+avisas\s+en\s+whatsapp$", f_clean):
        return LocalIntent("wa_fav_list", {})
    if re.match(
        r"^(?:leelo|leelos|lee\s+(?:el\s+mensaje|los\s+mensajes)(?:\s+de\s+whatsapp)?|"
        r"leeme\s+(?:el\s+mensaje|los\s+mensajes)(?:\s+de\s+whatsapp)?)$",
        f_clean,
    ):
        return LocalIntent("wa_read_pending", {})
    if re.match(
        r"^(?:tengo\s+(?:mensajes\s+(?:nuevos\s+|sin\s+leer\s+)?(?:de|en)\s+)?whatsapp|"
        r"mensajes\s+(?:nuevos\s+|sin\s+leer\s+)?(?:de|en)\s+whatsapp|"
        r"revisa\s+(?:mi\s+|el\s+)?whatsapp|"
        r"quien\s+me\s+escribio(?:\s+(?:en|por)\s+whatsapp)?)$",
        f_clean,
    ):
        return LocalIntent("wa_unread", {})
    if re.search(r"\b(libera\s+(?:la\s+)?ram|descarga\s+(?:los\s+)?modelos)\b.*\bkandly\b", f_clean) or re.search(
        r"\bkandly\b.*\b(libera|descarga\s+modelos)\b", f_clean
    ):
        return LocalIntent("kandly_unload", {})

    # System health check (before agentic guard)
    if re.match(
        r"^(?:todo\s+bien|esta\s+todo\s+bien|revisa\s+(?:el\s+)?sistema|"
        r"estado\s+del\s+sistema|diagnostico(?:\s+del\s+sistema)?|"
        r"como\s+esta\s+(?:el\s+)?(?:sistema|mac))$",
        f_clean,
    ):
        return LocalIntent("health_check", {})

    # AeroSpace workspace switch (before agentic guard)
    m_ws = re.match(
        r"^(?:(?:ve|ir|cambia|cambiate|pasa|llevame)\s+)?(?:(?:al|a\s+el|a)\s+)?(?:workspace|escritorio|espacio)\s+(\S+)$",
        f_clean,
    )
    if m_ws:
        n = _parse_num(m_ws.group(1))
        if n is not None:
            return LocalIntent("aerospace_workspace", {"n": n})

    # Now apply agentic & informational-question guards
    if _AGENTIC_GUARD_RE.search(f_clean) or _INFO_QUESTION_RE.search(f_clean):
        return None

    # Time & Date
    if re.match(r"^(?:que\s+hora\s+es|dime\s+la\s+hora|la\s+hora|hora\s+actual)$", f_clean):
        return LocalIntent("time_now", {})
    if re.match(r"^(?:que\s+(?:dia|fecha)\s+es(?:\s+hoy)?|dime\s+la\s+fecha|fecha\s+de\s+hoy)$", f_clean):
        return LocalIntent("date_now", {})

    # Battery
    if re.search(r"\b(cuanta\s+bateria|nivel\s+de\s+bateria|estado\s+de\s+(?:la\s+)?bateria|como\s+esta\s+la\s+bateria)\b", f_clean) or f_clean == "bateria":
        return LocalIntent("battery_status", {})

    # Pomodoro (require action/status verb or bare "pomodoro"/"pomo")
    if "pomodoro" in f_clean or f_clean in ("pomo", "pomo status"):
        if re.search(r"\b(estado|como\s+va|cuanto\s+falta|tiempo|status)\b", f_clean):
            return LocalIntent("pomo_status", {})
        if re.search(r"\b(salta|saltar|siguiente|skip|brinca)\b", f_clean):
            return LocalIntent("pomo_skip", {})
        if re.search(r"\b(reinicia|reiniciar|resetea|reset|cero)\b", f_clean):
            return LocalIntent("pomo_reset", {})
        if f_clean in ("pomodoro", "pomo") or re.search(
            r"\b(pon|inicia|iniciar|empieza|empezar|comienza|arranca|activa|activar|pausa|pausar|deten|detener|para|parar|reanuda|reanudar|alterna|toggle|play|stop)\b",
            f_clean,
        ):
            return LocalIntent("pomo_toggle", {})
        return None

    # Reading Mode (Grayscale)
    if re.search(r"\b(modo\s+lectura|escala\s+de\s+grises|blanco\s+y\s+negro)\b", f_clean):
        if re.search(r"\b(estado|esta\s+activo|status)\b", f_clean):
            return LocalIntent("reading_status", {})
        if re.search(r"\b(activa|activar|enciende|encender|pon|habilita|prender|prende|on)\b", f_clean):
            return LocalIntent("reading_on", {})
        if re.search(r"\b(desactiva|desactivar|apaga|apagar|quita|quitar|deshabilita|off|color)\b", f_clean):
            return LocalIntent("reading_off", {})
        if f_clean in ("modo lectura", "escala de grises", "blanco y negro") or re.search(
            r"\b(cambia|alterna|toggle)\b", f_clean
        ):
            return LocalIntent("reading_toggle", {})
        return None
    if re.match(r"^(?:vuelve\s+a\s+color|pon\s+en\s+color|quita\s+el\s+blanco\s+y\s+negro)$", f_clean):
        return LocalIntent("reading_off", {})

    # Social Lock
    if re.search(r"\b(modo\s+lock|bloqueo\s+(?:social|de\s+redes)|redes\s+sociales|social\s+lock)\b", f_clean):
        if re.search(r"\b(estado|esta\s+activo|status)\b", f_clean):
            return LocalIntent("lock_status", {})
        if re.search(r"\b(desbloquea|desactiva|desactivar|quita|quitar|apaga|off)\b", f_clean):
            return LocalIntent("lock_off", {})
        if re.search(r"\b(bloquea|activa|activar|enciende|pon|on)\b", f_clean):
            return LocalIntent("lock_on", {})
        if f_clean in ("modo lock", "social lock", "bloqueo social", "bloqueo de redes") or re.search(
            r"\b(cambia|alterna|toggle)\b", f_clean
        ):
            return LocalIntent("lock_toggle", {})
        return None

    # System Volume
    # 1) Relative delta: "sube el volumen 20 (por ciento)" / "baja el volumen en 10" (NOT "al 80" / "a 80")
    m_vol_rel = re.search(
        r"\b(sube|subir|subele|aumenta|baja|bajar|bajale|reduce|disminuye)\s+(?:el\s+|al\s+)?volumen\s+(?:en\s+|un\s+|unos\s+)?(\d{1,3})(?:\s*(?:%|por\s+ciento))?$",
        f_clean,
    )
    if m_vol_rel:
        verb = m_vol_rel.group(1)
        delta = max(1, min(100, int(m_vol_rel.group(2))))
        if verb in ("sube", "subir", "subele", "aumenta"):
            return LocalIntent("volume_up", {"delta": delta})
        return LocalIntent("volume_down", {"delta": delta})

    # 2) Absolute target: "pon el volumen al 45", "sube el volumen al 80", "volumen 50", "ajusta volumen en 30"
    m_vol_abs = re.search(
        r"^(?:(?:pon|ponme|ajusta|deja|fija|establece|cambia|sube|subir|subele|baja|bajar|bajale)\s+(?:el\s+|al\s+)?volumen\s+(?:a|al|en)\s+|(?:pon|ponme|ajusta|deja|fija|establece)\s+(?:el\s+)?volumen\s+|volumen\s+(?:a|al|en)\s+|volumen\s+)(\d{1,3})(?:\s*(?:%|por\s+ciento))?$",
        f_clean,
    )
    if m_vol_abs:
        val = max(0, min(100, int(m_vol_abs.group(1))))
        return LocalIntent("volume_set", {"level": val})

    if re.search(r"\b(sube|subir|subele|mas|aumenta)\s+(?:el\s+|al\s+)?(?:volumen|sonido|audio)\b", f_clean) or f_clean in (
        "sube volumen", "mas volumen", "subele", "sube el volumen"
    ):
        return LocalIntent("volume_up", {"delta": 15})
    if re.search(r"\b(baja|bajar|bajale|menos|reduce|disminuye)\s+(?:el\s+|al\s+)?(?:volumen|sonido|audio)\b", f_clean) or f_clean in (
        "baja volumen", "menos volumen", "bajale", "baja el volumen"
    ):
        return LocalIntent("volume_down", {"delta": 15})
    if re.match(r"^(?:silencia(?:\s+el\s+(?:volumen|audio|sonido|mac))?|mute|pon\s+en\s+silencio|sin\s+sonido)$", f_clean):
        return LocalIntent("volume_mute", {})
    if re.match(r"^(?:quita\s+el\s+silencio|desmutear|unmute|reactiva\s+el\s+(?:sonido|audio|volumen))$", f_clean):
        return LocalIntent("volume_unmute", {})
    if re.search(r"\b(que\s+volumen|nivel\s+de\s+volumen|como\s+esta\s+el\s+volumen)\b", f_clean):
        return LocalIntent("volume_status", {})

    # Music / YouTube Audio controls
    if re.match(r"^(?:pausa|pausar|reanuda|reanudar|play|continua)(?:\s+(?:la\s+)?(?:musica|cancion|youtube|audio))?$", f_clean) or re.match(
        r"^(?:pon|reproduce)\s+(?:la\s+)?musica$", f_clean
    ):
        return LocalIntent("yt_toggle", {})
    if re.match(r"^(?:deten|para|apaga|stop)\s+(?:la\s+)?(?:musica|cancion|youtube)$", f_clean):
        return LocalIntent("yt_stop", {})
    if re.search(r"\b(siguiente\s+cancion|proxima\s+cancion|cambia\s+de\s+cancion|pasa\s+la\s+cancion|next\s+track)\b", f_clean):
        return LocalIntent("yt_next", {})
    if re.search(r"\b(cancion\s+anterior|regresa\s+(?:la\s+)?cancion|anterior\s+cancion|previous\s+track)\b", f_clean):
        return LocalIntent("yt_prev", {})

    # Wallpaper
    if re.search(r"\b(cambia|siguiente|rota|nuevo)\s+(?:el\s+)?(?:wallpaper|fondo(?:\s+de\s+pantalla)?)\b", f_clean):
        return LocalIntent("wallpaper_next", {})

    # Bluetooth connect / disconnect (does not collide with find-buds verbs)
    m_bt = re.match(
        r"^(conecta|conectar|desconecta|desconectar)\s+(?:mis\s+|los\s+|el\s+|la\s+)?(audifonos|auriculares|earbuds|bocina|buds)?\s*(.*)$",
        f_clean,
    )
    if m_bt:
        verb, dev_word, tail = m_bt.group(1), m_bt.group(2), m_bt.group(3).strip()
        if dev_word or tail:
            action = "bt_connect" if verb.startswith("conecta") else "bt_disconnect"
            return LocalIntent(action, {"name": tail})

    # Audio EQ preset (MUST precede audio_eq_toggle!)
    m_eqp = re.match(
        r"^(?:(?:pon|cambia|activa)\s+)?(?:el\s+)?(?:preset|ecualizador|eq)\s+(?:en\s+|a\s+|modo\s+)?(standard|estandar|bass boost|bajos|vocal|voz|acoustic|acustico|studio|estudio|night|noche)$",
        f_clean,
    )
    if m_eqp:
        preset = _EQ_PRESET_MAP[m_eqp.group(1)]
        return LocalIntent("audio_eq_preset", {"preset": preset})

    # Audio EQ / Mic lock / Find buds
    if f_clean in ("ecualizador", "eq") or re.search(
        r"\b(activa|activar|desactiva|desactivar|enciende|apaga|pon|quita|cambia|alterna|toggle)\s+(?:el\s+)?(?:ecualizador|eq)\b",
        f_clean,
    ):
        return LocalIntent("audio_eq_toggle", {})
    if re.search(r"\b(bloquea|desbloquea|alterna)\s+(?:el\s+)?microfono\b", f_clean):
        return LocalIntent("audio_mic_toggle", {})
    if re.search(
        r"\b(deten|detener|para|parar|apaga|quita|stop)\s+(?:el\s+sonido\s+(?:de\s+)?)?(?:mis\s+|los\s+)?(?:audifonos|auriculares|earbuds)\b",
        f_clean,
    ):
        return LocalIntent("audio_find_buds", {"side": "stop"})
    if re.search(r"\b(encuentra|busca|suena)\s+(?:mis\s+|los\s+)?(?:audifonos|auriculares|earbuds)\b", f_clean):
        side = "both"
        if "izquierd" in f_clean:
            side = "left"
        elif "derech" in f_clean:
            side = "right"
        elif re.search(r"\b(deten|para|stop)\b", f_clean):
            side = "stop"
        return LocalIntent("audio_find_buds", {"side": side})

    return None


# MARK: - Level 0 Executors

_CHILD_LOCK = threading.Lock()
_ACTIVE_CHILD_PGID: int | None = None


def _terminate_active_child() -> None:
    with _CHILD_LOCK:
        pgid = _ACTIVE_CHILD_PGID
    if pgid is not None:
        try:
            os.killpg(pgid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        except Exception:
            pass


def _handle_termination_signal(signum: int, _frame: Any) -> None:
    _terminate_active_child()
    raise SystemExit(128 + signum)


def _run_cmd(
    args: list[str],
    timeout: float = 12.0,
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
    cwd: str | None = None,
) -> subprocess.CompletedProcess[str]:
    if runner is not subprocess.run:
        kwargs: dict[str, Any] = {
            "capture_output": True,
            "text": True,
            "timeout": timeout,
            "env": _build_env(),
            "check": False,
        }
        if cwd is not None:
            kwargs["cwd"] = cwd
        return runner(args, **kwargs)

    global _ACTIVE_CHILD_PGID
    proc = subprocess.Popen(
        args,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        env=_build_env(),
        cwd=cwd,
        start_new_session=True,
    )
    with _CHILD_LOCK:
        _ACTIVE_CHILD_PGID = proc.pid
    try:
        stdout, stderr = proc.communicate(timeout=timeout)
        return subprocess.CompletedProcess(
            args=args,
            returncode=proc.returncode,
            stdout=stdout,
            stderr=stderr,
        )
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGTERM)
        except Exception:
            pass
        try:
            proc.communicate(timeout=2.0)
        except Exception:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except Exception:
                pass
        raise
    finally:
        with _CHILD_LOCK:
            if _ACTIVE_CHILD_PGID == proc.pid:
                _ACTIVE_CHILD_PGID = None


def _http_post_json(url: str, payload: dict[str, Any], timeout: float = 18.0) -> dict[str, Any] | None:
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except Exception:
        return None


def _get_volume(runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run) -> tuple[int, bool]:
    res = _run_cmd(
        ["osascript", "-e", "set v to get volume settings\nreturn (output volume of v as text) & \",\" & (output muted of v as text)"],
        timeout=5.0,
        runner=runner,
    )
    out = (res.stdout or "").strip()
    parts = [p.strip().lower() for p in out.split(",")]
    level = int(parts[0]) if parts and parts[0].isdigit() else 50
    muted = len(parts) > 1 and parts[1] == "true"
    return level, muted


def _port_open(port: int, timeout: float = 0.4) -> bool:
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=timeout):
            return True
    except Exception:
        return False


def execute_level0(
    intent: LocalIntent,
    cfg: dict[str, Any],
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
    http_post: Callable[[str, dict[str, Any], float], dict[str, Any] | None] = _http_post_json,
    session_path: Path = SESSION_PATH,
    port_open: Callable[[int], bool] = _port_open,
) -> str:
    action = intent.action
    p = intent.params

    if action == "session_reset":
        clear_session(session_path)
        return "Listo, empezamos una conversación nueva."

    if action == "time_now":
        now = datetime.datetime.now()
        hour12 = now.hour % 12 or 12
        period = "de la mañana" if now.hour < 12 else ("de la tarde" if now.hour < 19 else "de la noche")
        if now.minute == 0:
            return f"Son las {hour12} en punto {period}."
        return f"Son las {hour12} con {now.minute} minutos {period}."

    if action == "date_now":
        now = datetime.datetime.now()
        days = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"]
        months = [
            "enero", "febrero", "marzo", "abril", "mayo", "junio",
            "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre",
        ]
        return f"Hoy es {days[now.weekday()]} {now.day} de {months[now.month - 1]} de {now.year}."

    if action == "battery_status":
        res = _run_cmd(["pmset", "-g", "batt"], timeout=5.0, runner=runner)
        m = re.search(r"(\d+)%;\s*([^;]+);", res.stdout or "")
        if m:
            pct = m.group(1)
            state_raw = m.group(2).strip().lower()
            state_map = {
                "charging": "cargando",
                "discharging": "sin cargador",
                "charged": "cargada al máximo",
                "finishing charge": "terminando de cargar",
            }
            state = state_map.get(state_raw, state_raw)
            return f"Tienes {pct} por ciento de batería, {state}."
        return "No pude leer el estado de la batería."

    if action == "pomo_status":
        res = _run_cmd([str(BIN_DIR / "sequoia-pomo"), "status"], timeout=5.0, runner=runner)
        out = (res.stdout or "").strip()
        if not out:
            return "No pude leer el estado del Pomodoro."
        paused = "⏸" in out
        clean_time = re.sub(r"[^\d:]", "", out)
        state = "en pausa" if paused else "corriendo"
        return f"El Pomodoro está {state}, con {clean_time} restantes." if clean_time else f"Pomodoro: {out}."

    if action == "pomo_toggle":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "pomo-toggle"], timeout=8.0, runner=runner)
        res = _run_cmd([str(BIN_DIR / "sequoia-pomo"), "status"], timeout=5.0, runner=runner)
        out = (res.stdout or "").strip()
        if "⏸" in out:
            return "Pomodoro en pausa."
        return "Pomodoro en marcha."

    if action == "pomo_start":
        res = _run_cmd([str(BIN_DIR / "sequoia-pomo"), "status"], timeout=5.0, runner=runner)
        out = (res.stdout or "").strip()
        if not out or "⏸" in out:
            _run_cmd(["/bin/bash", str(ACTIONS_SH), "pomo-toggle"], timeout=8.0, runner=runner)
        return "Pomodoro en marcha."

    if action == "pomo_pause":
        res = _run_cmd([str(BIN_DIR / "sequoia-pomo"), "status"], timeout=5.0, runner=runner)
        out = (res.stdout or "").strip()
        if out and "⏸" not in out:
            _run_cmd(["/bin/bash", str(ACTIONS_SH), "pomo-toggle"], timeout=8.0, runner=runner)
        return "Pomodoro en pausa."

    if action == "pomo_skip":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "pomo-skip"], timeout=8.0, runner=runner)
        return "Salté a la siguiente fase del Pomodoro."

    if action == "pomo_reset":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "pomo-reset"], timeout=8.0, runner=runner)
        return "Pomodoro reiniciado."

    if action in ("reading_on", "reading_off", "reading_toggle", "reading_status"):
        sub = action.split("_", 1)[1]
        res = _run_cmd(["/bin/bash", str(SCRIPTS_DIR / "toggle_reading_mode.sh"), sub], timeout=8.0, runner=runner)
        state = (res.stdout or "").strip().splitlines()[-1].upper() if (res.stdout or "").strip() else ""
        if sub != "status":
            _run_cmd(["osascript", "-e", 'tell application id "tracesOf.Uebersicht" to refresh'], timeout=4.0, runner=runner)
        if state == "ON":
            return "Modo lectura activado." if sub != "status" else "El modo lectura está activado."
        if state == "OFF":
            return "Modo lectura desactivado." if sub != "status" else "El modo lectura está desactivado."
        return "Actualicé el modo lectura."

    if action in ("lock_on", "lock_off", "lock_toggle", "lock_status"):
        sub = action.split("_", 1)[1]
        if sub == "toggle":
            _run_cmd(["/bin/bash", str(ACTIONS_SH), "lock-toggle"], timeout=8.0, runner=runner)
        elif sub in ("on", "off"):
            _run_cmd([str(BIN_DIR / "sequoia-lock"), sub], timeout=8.0, runner=runner)
            _run_cmd(["osascript", "-e", 'tell application id "tracesOf.Uebersicht" to refresh'], timeout=4.0, runner=runner)
        res = _run_cmd([str(BIN_DIR / "sequoia-lock"), "status"], timeout=5.0, runner=runner)
        try:
            st = json.loads(res.stdout or "{}")
            active = bool(st.get("active", False))
            if sub == "status":
                return "El modo lock de redes está activo." if active else "El modo lock de redes está apagado."
            return "Modo lock activado, redes bloqueadas." if active else "Modo lock desactivado."
        except Exception:
            return "Actualicé el modo lock."

    if action == "volume_set":
        lvl = int(p["level"])
        _run_cmd(["osascript", "-e", f"set volume output volume {lvl}"], timeout=5.0, runner=runner)
        return f"Volumen al {lvl} por ciento."

    if action in ("volume_up", "volume_down"):
        cur, _ = _get_volume(runner=runner)
        delta = int(p.get("delta", 15))
        nxt = min(100, cur + delta) if action == "volume_up" else max(0, cur - delta)
        _run_cmd(["osascript", "-e", f"set volume without output muted\nset volume output volume {nxt}"], timeout=5.0, runner=runner)
        return f"Volumen al {nxt} por ciento."

    if action == "volume_mute":
        _run_cmd(["osascript", "-e", "set volume with output muted"], timeout=5.0, runner=runner)
        return "Audio silenciado."

    if action == "volume_unmute":
        _run_cmd(["osascript", "-e", "set volume without output muted"], timeout=5.0, runner=runner)
        return "Sonido reactivado."

    if action == "volume_status":
        cur, muted = _get_volume(runner=runner)
        if muted:
            return f"El audio está silenciado, con nivel en {cur} por ciento."
        return f"El volumen está al {cur} por ciento."

    if action == "yt_toggle":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "yt-toggle"], timeout=8.0, runner=runner)
        return "Listo con la reproducción."

    if action == "yt_stop":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "yt-stop"], timeout=8.0, runner=runner)
        return "Música detenida."

    if action == "yt_next":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "yt-next"], timeout=8.0, runner=runner)
        return "Siguiente canción."

    if action == "yt_prev":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "yt-prev"], timeout=8.0, runner=runner)
        return "Canción anterior."

    if action == "yt_play_query":
        query = p["query"]
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "yt-ensure"], timeout=10.0, runner=runner)
        base = cfg.get("yt_daemon_url", "http://127.0.0.1:8767").rstrip("/")
        payload = http_post(f"{base}/api/search", {"query": query}, 22.0)
        if not payload:
            return "No pude conectar con el reproductor de YouTube."
        mode = payload.get("mode", "")
        if mode in ("play", "playlist"):
            return f"Reproduciendo {query}."
        results = payload.get("results") or []
        if results and isinstance(results, list):
            top = results[0]
            play_body = {
                "id": top.get("id", ""),
                "url": top.get("url", ""),
                "title": top.get("title", ""),
                "channel": top.get("channel", ""),
                "duration": top.get("duration", 0),
            }
            play_resp = http_post(f"{base}/api/play", play_body, 10.0)
            if play_resp is None:
                return "Encontré la canción, pero no pude iniciar la reproducción en YouTube."
            title = top.get("title") or query
            return f"Reproduciendo {title}."
        return f"No encontré resultados en YouTube para {query}."

    if action == "wallpaper_next":
        _run_cmd(["/bin/bash", str(SCRIPTS_DIR / "set_wallpaper.sh")], timeout=15.0, runner=runner)
        return "Cambié el fondo y recargué la paleta de colores."

    if action == "audio_eq_toggle":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "audio-eq-toggle"], timeout=8.0, runner=runner)
        return "Cambié el estado del ecualizador."

    if action == "audio_eq_preset":
        preset = str(p.get("preset") or "Standard")
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "audio-eq-preset", preset], timeout=8.0, runner=runner)
        return f"Ecualizador en modo {preset}."

    if action == "aerospace_workspace":
        n = int(p["n"])
        _run_cmd(["aerospace", "workspace", str(n)], timeout=4.0, runner=runner)
        return f"Listo, workspace {n}."

    if action in ("bt_connect", "bt_disconnect"):
        res = _run_cmd(["/opt/homebrew/bin/blueutil", "--paired", "--format", "json"], timeout=6.0, runner=runner)
        try:
            paired = json.loads(res.stdout or "[]")
            if not isinstance(paired, list):
                paired = []
        except Exception:
            paired = []
        candidates = [d for d in paired if isinstance(d, dict) and d.get("address")]
        query_name = fold_text(str(p.get("name") or ""))
        target: dict[str, Any] | None = None
        if query_name:
            for d in candidates:
                if query_name in fold_text(str(d.get("name") or "")):
                    target = d
                    break
        else:
            default_name = fold_text(str(cfg.get("default_bt_device") or ""))
            if default_name:
                for d in candidates:
                    if default_name in fold_text(str(d.get("name") or "")):
                        target = d
                        break
            if target is None and action == "bt_disconnect":
                for d in candidates:
                    if d.get("connected") and _BT_AUDIO_KW_RE.search(fold_text(str(d.get("name") or ""))):
                        target = d
                        break
                if target is None:
                    for d in candidates:
                        if d.get("connected"):
                            target = d
                            break
            if target is None:
                for d in candidates:
                    if _BT_AUDIO_KW_RE.search(fold_text(str(d.get("name") or ""))):
                        target = d
                        break
        if target is None:
            return "No encontré esos audífonos entre tus dispositivos emparejados."
        addr = str(target["address"])
        dev_name = str(target.get("name") or addr)
        if action == "bt_connect":
            _run_cmd(["/bin/bash", str(ACTIONS_SH), "audio-bt-connect", addr, dev_name], timeout=12.0, runner=runner)
            return f"Conectando tus {dev_name}."
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "audio-bt-disconnect", addr], timeout=12.0, runner=runner)
        return f"Desconecté {dev_name}."

    if action == "open_geometry":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "open-geometry-nvim"], timeout=8.0, runner=runner)
        return "Abriendo Geometría y Física."

    if action == "open_piano":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "open-piano"], timeout=8.0, runner=runner)
        return "Abriendo Piano Studio."

    if action == "memory_add":
        mem_text = str(p.get("text") or "").strip()
        path = _resolve_memory_path(cfg)
        path.parent.mkdir(parents=True, exist_ok=True)
        if not path.is_file():
            path.write_text(MEMORY_TEMPLATE, encoding="utf-8")
        existing = path.read_text(encoding="utf-8")
        sep = "" if (not existing or existing.endswith("\n")) else "\n"
        today = datetime.date.today().isoformat()
        with path.open("a", encoding="utf-8") as fh:
            fh.write(f"{sep}- {mem_text} ({today})\n")
        return "Listo, lo guardé en mi memoria."

    if action == "routine":
        name = str(p.get("name") or "")
        cfg_routines = cfg.get("routines") if isinstance(cfg.get("routines"), dict) else None
        steps = (cfg_routines.get(name) if cfg_routines else None) or DEFAULT_ROUTINES.get(name, [])
        failures = 0
        for step in steps:
            if not isinstance(step, dict) or not step.get("action"):
                continue
            try:
                execute_level0(
                    LocalIntent(str(step["action"]), dict(step.get("params") or {})),
                    cfg,
                    runner=runner,
                    http_post=http_post,
                    session_path=session_path,
                    port_open=port_open,
                )
            except Exception:
                failures += 1
        try:
            _run_cmd(["osascript", "-e", 'tell application id "tracesOf.Uebersicht" to refresh'], timeout=4.0, runner=runner)
        except Exception:
            pass
        if name == "estudio":
            msg = "Modo estudio listo: lectura, bloqueo de redes, Pomodoro, ecualizador de estudio y música lofi."
        elif name == "descanso":
            msg = "Modo descanso: pausé el Pomodoro, quité el bloqueo y el modo lectura, y detuve la música."
        else:
            msg = f"Rutina {name} lista."
        if failures > 0:
            msg += " Algunos pasos fallaron."
        return msg

    if action == "health_check":
        issues: list[str] = []
        info_notes: list[str] = []
        try:
            kandly_ok = bool(port_open(8765))
        except Exception:
            kandly_ok = False
        try:
            yt_ok = bool(port_open(8767))
        except Exception:
            yt_ok = False
        if not kandly_ok and not yt_ok:
            info_notes.append("Kandly y el reproductor están apagados.")
        elif not kandly_ok:
            info_notes.append("Kandly está apagado.")
        elif not yt_ok:
            info_notes.append("El reproductor está apagado.")

        try:
            ub = _run_cmd(["pgrep", "-f", r"bersicht\.app/Contents/MacOS"], timeout=4.0, runner=runner)
            if ub.returncode != 0:
                issues.append("Übersicht no está corriendo")
        except Exception:
            issues.append("Übersicht no está corriendo")

        try:
            sa = _run_cmd(["SwitchAudioSource", "-a", "-t", "output"], timeout=4.0, runner=runner)
            if sa.returncode != 0 or "blackhole" not in (sa.stdout or "").lower():
                issues.append("no encuentro BlackHole")
        except Exception:
            issues.append("no encuentro BlackHole")

        try:
            agy_bin = str(cfg.get("agy_bin") or "agy")
            srv = _run_cmd([agy_bin, "server", "status"], timeout=6.0, runner=runner)
            if srv.returncode != 0 or "Status: running" not in (srv.stdout or ""):
                issues.append("el servidor de Antigravity está caído")
        except Exception:
            issues.append("el servidor de Antigravity está caído")

        mem_free: int | None = None
        try:
            mp = _run_cmd(["memory_pressure", "-Q"], timeout=4.0, runner=runner)
            m_mem = re.search(r"(\d+)%", mp.stdout or "")
            if m_mem:
                mem_free = int(m_mem.group(1))
                if mem_free < 20:
                    issues.append(f"memoria libre baja, {mem_free} por ciento")
        except Exception:
            pass

        if not issues:
            parts = ["Todo en orden."]
            if mem_free is not None:
                parts.append(f"Tienes {mem_free} por ciento de memoria libre.")
            parts.extend(info_notes)
            return " ".join(parts)

        parts = [f"Encontré detalles: {', '.join(issues)}."]
        if mem_free is not None and mem_free >= 20:
            parts.append(f"Memoria libre al {mem_free} por ciento.")
        parts.extend(info_notes)
        return " ".join(parts)

    if action == "audio_mic_toggle":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "audio-toggle-mic"], timeout=8.0, runner=runner)
        return "Cambié el bloqueo del micrófono."

    if action == "audio_find_buds":
        side = p.get("side", "both")
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "audio-find-buds", side], timeout=8.0, runner=runner)
        if side == "stop":
            return "Detuve el sonido de búsqueda de audífonos."
        return "Emitiendo sonido para encontrar tus audífonos."

    if action == "open_daily_note":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "open-daily-note"], timeout=8.0, runner=runner)
        return "Abriendo tu nota diaria de hoy."

    if action == "open_calendar":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "open-notion-cal"], timeout=8.0, runner=runner)
        return "Abriendo tu calendario."

    if action == "open_kandly":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "kandly-open-web"], timeout=8.0, runner=runner)
        return "Abriendo Kandly."

    if action == "wa_fav_add":
        fw = _load_fetch_whatsapp()
        if fw is None:
            return "No pude cargar el módulo de WhatsApp."
        _, fav_path, cache_path = _resolve_wa_paths(cfg, fw)
        name = str(p.get("name") or "").strip()
        fw.add_favorite(name, path=fav_path, cache_path=cache_path)
        try:
            _run_cmd(["/bin/bash", str(ACTIONS_SH), "wa-refresh"], timeout=5.0, runner=runner)
        except Exception:
            pass
        return f"Listo, agregué a {name} a tus favoritos de WhatsApp. Te avisaré cuando te escriba."

    if action == "wa_fav_remove":
        fw = _load_fetch_whatsapp()
        if fw is None:
            return "No pude cargar el módulo de WhatsApp."
        _, fav_path, cache_path = _resolve_wa_paths(cfg, fw)
        name = str(p.get("name") or "").strip()
        removed, _ = fw.remove_favorite(name, path=fav_path, cache_path=cache_path)
        if not removed:
            return f"No encontré a {name} en tus favoritos de WhatsApp."
        try:
            _run_cmd(["/bin/bash", str(ACTIONS_SH), "wa-refresh"], timeout=5.0, runner=runner)
        except Exception:
            pass
        return f"Listo, quité a {name} de tus favoritos de WhatsApp."

    if action == "wa_fav_list":
        fw = _load_fetch_whatsapp()
        if fw is None:
            return "No pude cargar el módulo de WhatsApp."
        _, fav_path, _ = _resolve_wa_paths(cfg, fw)
        favs = list(fw.load_favorites_config(fav_path).get("favorites") or [])
        if not favs:
            return "Todavía no tienes contactos favoritos en WhatsApp. Puedes decir: avísame cuando me escriba tal persona, o marcar la estrella en el widget."
        if len(favs) == 1:
            return f"Te aviso cuando te escriba {favs[0]} en WhatsApp."
        joined = ", ".join(favs[:-1]) + f" y {favs[-1]}"
        return f"Tus favoritos de WhatsApp son {joined}."

    if action == "wa_unread":
        fw = _load_fetch_whatsapp()
        if fw is None:
            return "No pude cargar el módulo de WhatsApp."
        db_override, fav_path, cache_path = _resolve_wa_paths(cfg, fw)
        data = fw.fetch_recent_chats(limit=15, db_path=db_override, favorites_path=fav_path, cache_path=cache_path, force=True)
        status = data.get("status")
        if status == "permission_denied":
            return "Todavía necesito permiso de acceso total al disco para Ada en Configuración del Sistema para leer WhatsApp."
        if status == "not_signed_in":
            return "Abre WhatsApp e inicia sesión para que pueda leer tus chats."
        if status != "ok":
            return "No pude leer tus mensajes de WhatsApp en este momento."
        chats = list(data.get("chats") or [])
        unread_chats = [c for c in chats if int(c.get("unread") or 0) > 0]
        if not unread_chats:
            if chats:
                top = chats[0]
                return f"No tienes mensajes sin leer en WhatsApp. El chat más reciente es de {top.get('name')}."
            return "No tienes mensajes sin leer en WhatsApp."
        if len(unread_chats) == 1:
            c = unread_chats[0]
            count = int(c.get("unread") or 1)
            plural = "mensaje sin leer" if count == 1 else f"{count} mensajes sin leer"
            preview = str(c.get("preview") or "").strip()
            msg = f"Tienes {plural} de {c.get('name')}."
            if preview:
                msg += f" Dice: {preview}"
            return msg
        names = [str(c.get("name") or "un chat") for c in unread_chats[:4]]
        total_u = int(data.get("unread_total") or sum(int(c.get("unread") or 0) for c in unread_chats))
        names_str = ", ".join(names[:-1]) + f" y {names[-1]}"
        return f"Tienes {total_u} mensajes sin leer en WhatsApp, de {names_str}."

    if action == "wa_last_from":
        fw = _load_fetch_whatsapp()
        if fw is None:
            return "No pude cargar el módulo de WhatsApp."
        db_override, fav_path, cache_path = _resolve_wa_paths(cfg, fw)
        name_q = str(p.get("name") or "").strip()
        data = fw.fetch_recent_chats(limit=40, db_path=db_override, favorites_path=fav_path, cache_path=cache_path, force=True)
        status = data.get("status")
        if status == "permission_denied":
            return "Todavía necesito permiso de acceso total al disco para Ada en Configuración del Sistema para leer WhatsApp."
        if status == "not_signed_in":
            return "Abre WhatsApp e inicia sesión para que pueda leer tus chats."
        target_f = fold_text(name_q)
        match_chat = None
        for c in data.get("chats") or []:
            cname_f = fold_text(str(c.get("name") or ""))
            if target_f and (target_f in cname_f or (len(cname_f) >= 2 and cname_f in target_f)):
                match_chat = c
                break
        if match_chat is None:
            return f"No encontré un chat reciente con {name_q} en WhatsApp."
        preview = str(match_chat.get("preview") or "").strip()
        tlabel = str(match_chat.get("time_label") or "").strip()
        who = "Tú enviaste" if match_chat.get("from_me") else f"{match_chat.get('name')} escribió"
        when = f" hace {tlabel}" if tlabel and tlabel not in ("ahora", "ayer") else (f" {tlabel}" if tlabel in ("ahora", "ayer") else "")
        return f"En el chat con {match_chat.get('name')}, {who}{when}: {preview}"

    if action == "wa_read_pending":
        pending_path = _resolve_wa_pending_path(cfg)
        alerts = load_pending_wa_alert(pending_path)
        clear_pending_wa_alert(pending_path)
        if not alerts:
            return "No tengo ningún mensaje reciente pendiente por leer."
        if len(alerts) == 1:
            name = str(alerts[0].get("name") or "Tu contacto")
            preview = str(alerts[0].get("preview") or "").strip()
            return f"{name} dice: {preview}"
        parts = [f"{a.get('name', 'Contacto')} dice: {a.get('preview', '')}" for a in alerts]
        return ". ".join(parts) + "."

    if action == "wa_dismiss_pending":
        clear_pending_wa_alert(_resolve_wa_pending_path(cfg))
        return "Entendido, no lo leo."

    if action == "wa_open":
        name_q = str(p.get("name") or "").strip()
        jid = ""
        if name_q:
            fw = _load_fetch_whatsapp()
            if fw is not None:
                db_override, fav_path, cache_path = _resolve_wa_paths(cfg, fw)
                data = fw.fetch_recent_chats(limit=40, db_path=db_override, favorites_path=fav_path, cache_path=cache_path)
                target_f = fold_text(name_q)
                for c in data.get("chats") or []:
                    cname_f = fold_text(str(c.get("name") or ""))
                    if target_f and (target_f in cname_f or (len(cname_f) >= 2 and cname_f in target_f)):
                        jid = str(c.get("jid") or "")
                        break
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "wa-open-chat", jid], timeout=8.0, runner=runner)
        if name_q:
            return f"Abriendo WhatsApp con {name_q}." if jid else f"Abriendo WhatsApp. No encontré el chat de {name_q} en recientes."
        return "Abriendo WhatsApp."

    if action == "kandly_unload":
        _run_cmd(["/bin/bash", str(ACTIONS_SH), "kandly-unload-models"], timeout=8.0, runner=runner)
        return "Listo, descargué los modelos locales de Kandly para liberar memoria."

    return "Listo."


# MARK: - Level 1 & Level 2 Antigravity Bridge


def ensure_agy_server(
    agy_bin: str,
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
) -> bool:
    """Ensure the shared local `agy server` is running so turns attach with warm cache."""
    try:
        st = _run_cmd([agy_bin, "server", "status"], timeout=6.0, runner=runner)
        if st.returncode == 0 and "Status: running" in (st.stdout or ""):
            return True
        started = _run_cmd([agy_bin, "server", "start"], timeout=15.0, runner=runner)
        return started.returncode == 0
    except Exception:
        return False


def parse_agy_json(stdout: str) -> dict[str, Any] | None:
    """Parse JSON result from `agy -p --output-format json`, ignoring stray log lines."""
    raw = (stdout or "").strip()
    if not raw:
        return None
    try:
        obj = json.loads(raw)
        if isinstance(obj, dict):
            return obj
    except Exception:
        pass
    for line in reversed(raw.splitlines()):
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            try:
                obj = json.loads(line)
                if isinstance(obj, dict):
                    return obj
            except Exception:
                continue
    return None


def invoke_agy(
    prompt: str,
    *,
    tier: int,
    model: str,
    cfg: dict[str, Any],
    conversation_id: str | None = None,
    use_agent: bool = True,
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
) -> tuple[bool, dict[str, Any] | None, str]:
    agy_bin = str(cfg.get("agy_bin") or "agy")
    timeout_sec = int(
        cfg.get("level2_timeout_seconds", 240) if tier == 2 else cfg.get("level1_timeout_seconds", 90)
    )
    ctx_prefix = build_context_prefix(cfg, include_memory=(conversation_id is None), runner=runner)
    voice_prompt = f"[ADA_VOICE] {ctx_prefix}{prompt}"
    cmd = [
        agy_bin,
        "-p",
        voice_prompt,
        "--model",
        model,
        "--dangerously-skip-permissions" if cfg.get("skip_permissions", True) else "--mode",
    ]
    if not cfg.get("skip_permissions", True):
        cmd.append("auto")
    cmd.extend([
        "--output-format",
        "json",
        "--print-timeout",
        f"{timeout_sec}s",
    ])
    agent_name = str(cfg.get("agent") or "").strip()
    if use_agent and agent_name:
        cmd.extend(["--agent", agent_name])
    if conversation_id:
        cmd.extend(["--resume", conversation_id])

    try:
        res = _run_cmd(cmd, timeout=float(timeout_sec) + 15.0, runner=runner, cwd=str(HOME))
    except subprocess.TimeoutExpired:
        return False, None, "Se agotó el tiempo esperando respuesta de Antigravity."
    except FileNotFoundError:
        return False, None, "No encontré el ejecutable de Antigravity en este Mac."
    except Exception as exc:
        return False, None, f"Error al ejecutar Antigravity: {exc}"

    parsed = parse_agy_json(res.stdout)
    if (
        res.returncode == 0
        and parsed
        and parsed.get("response") is not None
        and str(parsed.get("status") or "").upper() != "ERROR"
        and not parsed.get("error")
    ):
        return True, parsed, ""

    json_err = str(parsed.get("error") or "").strip() if isinstance(parsed, dict) else ""
    err = json_err or (res.stderr or res.stdout or "").strip()
    return False, parsed, err or f"agy terminó con código {res.returncode}"


def route_query(
    raw_query: str,
    *,
    force_deep: bool = False,
    force_tier: int | None = None,
    new_session: bool = False,
    escalate_last: bool = False,
    cfg: dict[str, Any] | None = None,
    session_path: Path = SESSION_PATH,
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
    http_post: Callable[[str, dict[str, Any], float], dict[str, Any] | None] = _http_post_json,
    port_open: Callable[[int], bool] = _port_open,
) -> dict[str, Any]:
    t0 = time.monotonic()
    cfg = cfg or load_config()
    ttl = int(cfg.get("session_ttl_seconds", 900))
    session = {} if new_session else load_session(session_path, ttl_seconds=ttl)

    if new_session:
        clear_session(session_path)

    cleaned = strip_wake_word(raw_query)

    if new_session and not cleaned and not escalate_last:
        return {
            "ok": True,
            "tier": 0,
            "model": "local",
            "action": "session_reset",
            "conversation_id": None,
            "display_text": "Conversación reiniciada.",
            "spoken_text": "Conversación reiniciada.",
            "elapsed_seconds": round(time.monotonic() - t0, 3),
        }

    if escalate_last:
        force_deep = True
        if not cleaned:
            last_p = str(session.get("last_prompt") or "").strip()
            cleaned = (
                f"Profundiza y verifica con máximo detalle mi petición anterior: {last_p}"
                if last_p
                else "Profundiza en nuestra conversación actual con mayor detalle."
            )

    if not cleaned:
        return {
            "ok": False,
            "tier": 0,
            "model": "local",
            "conversation_id": session.get("conversation_id"),
            "display_text": "No escuché ninguna instrucción.",
            "spoken_text": "No escuché ninguna instrucción.",
            "elapsed_seconds": round(time.monotonic() - t0, 3),
            "error": "empty_query",
        }

    # Check Level 2 escalation first (explicit deep request overrides Level 0)
    is_deep, deep_prompt = detect_level2(cleaned, force_deep=(force_deep or force_tier == 2))

    # Level 0 Fast-Path (unless forced to Level 1 or Level 2)
    if not is_deep and force_tier not in (1, 2):
        pending_alerts = load_pending_wa_alert(_resolve_wa_pending_path(cfg))
        local_intent = match_pending_wa_reply(cleaned, pending_alerts) or match_level0(cleaned)
        if local_intent is not None:
            try:
                reply = execute_level0(
                    local_intent,
                    cfg,
                    runner=runner,
                    http_post=http_post,
                    session_path=session_path,
                    port_open=port_open,
                )
            except subprocess.TimeoutExpired:
                return {
                    "ok": False,
                    "tier": 0,
                    "model": "local",
                    "action": local_intent.action,
                    "conversation_id": session.get("conversation_id"),
                    "display_text": "El comando local tardó demasiado en responder.",
                    "spoken_text": "El comando local tardó demasiado en responder.",
                    "elapsed_seconds": round(time.monotonic() - t0, 3),
                    "error": "local_timeout",
                }
            except OSError as exc:
                return {
                    "ok": False,
                    "tier": 0,
                    "model": "local",
                    "action": local_intent.action,
                    "conversation_id": session.get("conversation_id"),
                    "display_text": f"No pude ejecutar el comando local ({exc}).",
                    "spoken_text": "No pude ejecutar ese comando en el Mac.",
                    "elapsed_seconds": round(time.monotonic() - t0, 3),
                    "error": str(exc),
                }
            spoken = sanitize_for_speech(reply, max_chars=int(cfg.get("max_spoken_chars", 650)))
            return {
                "ok": True,
                "tier": 0,
                "model": "local",
                "action": local_intent.action,
                "conversation_id": None if local_intent.action == "session_reset" else session.get("conversation_id"),
                "display_text": reply,
                "spoken_text": spoken,
                "elapsed_seconds": round(time.monotonic() - t0, 3),
            }

    # Level 1 or Level 2 via agy (note: agy -p runs embedded and does not use agy server)
    tier = 2 if (is_deep or force_tier == 2) else 1
    prompt_to_send = deep_prompt if tier == 2 else cleaned
    primary_model = str(cfg["level2_model"] if tier == 2 else cfg["level1_model"])
    conv_id = None if new_session else session.get("conversation_id")
    use_agent = True

    ok, data, err = invoke_agy(
        prompt_to_send,
        tier=tier,
        model=primary_model,
        cfg=cfg,
        conversation_id=conv_id,
        use_agent=use_agent,
        runner=runner,
    )

    # If stale/deleted conversation_id caused --resume failure, clear session and retry fresh
    if not ok and conv_id and any(
        tok in err.lower() for tok in ("not found", "resume", "conversation")
    ):
        clear_session(session_path)
        conv_id = None
        ok, data, err = invoke_agy(
            prompt_to_send,
            tier=tier,
            model=primary_model,
            cfg=cfg,
            conversation_id=None,
            use_agent=use_agent,
            runner=runner,
        )

    # If custom agent wasn't recognized (e.g. plugin uninstalled), retry cleanly without --agent
    if not ok and "agent" in err.lower():
        use_agent = False
        ok, data, err = invoke_agy(
            prompt_to_send,
            tier=tier,
            model=primary_model,
            cfg=cfg,
            conversation_id=conv_id,
            use_agent=use_agent,
            runner=runner,
        )

    used_model = primary_model
    # Level 2 fallback to gemini-4-neon-high if orchestrator fails
    if not ok and tier == 2:
        fallback_model = str(cfg.get("level2_fallback_model") or "gemini-4-neon-high")
        if fallback_model and fallback_model != primary_model:
            ok, data, err = invoke_agy(
                prompt_to_send,
                tier=2,
                model=fallback_model,
                cfg=cfg,
                conversation_id=conv_id,
                use_agent=use_agent,
                runner=runner,
            )
            if ok:
                used_model = fallback_model

    if not ok or not data:
        friendly = "Hubo un problema al consultar a Antigravity. Revisa la conexión o el servidor local."
        return {
            "ok": False,
            "tier": tier,
            "model": used_model,
            "conversation_id": conv_id,
            "display_text": f"{friendly}\n({err[:240]})" if err else friendly,
            "spoken_text": friendly,
            "elapsed_seconds": round(time.monotonic() - t0, 3),
            "error": err,
        }

    raw_response = str(data.get("response") or "").strip()
    new_conv_id = data.get("conversation_id") or conv_id
    if new_conv_id:
        save_session(
            {
                "conversation_id": new_conv_id,
                "last_tier": tier,
                "last_model": used_model,
                "last_prompt": prompt_to_send,
            },
            path=session_path,
        )

    display_text = raw_response or "Listo."
    spoken_text = sanitize_for_speech(display_text, max_chars=int(cfg.get("max_spoken_chars", 650)))

    return {
        "ok": True,
        "tier": tier,
        "model": used_model,
        "conversation_id": new_conv_id,
        "display_text": display_text,
        "spoken_text": spoken_text,
        "elapsed_seconds": round(time.monotonic() - t0, 3),
        "agy_duration_seconds": data.get("duration_seconds"),
    }


# MARK: - Persistent Warm Streaming Worker (stream-json)


class WarmAgySession:
    """Keeps one warm `agy --input-format stream-json` process alive for low-latency Level 1."""

    def __init__(
        self,
        cfg: dict[str, Any],
        session_path: Path = SESSION_PATH,
        popen_fn: Callable[..., subprocess.Popen[str]] = subprocess.Popen,
        runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
    ) -> None:
        self.cfg = cfg
        self.session_path = session_path
        self.popen_fn = popen_fn
        self.runner = runner
        self._lock = threading.Lock()
        self._proc: subprocess.Popen[str] | None = None
        self._conversation_id: str | None = None
        self._started_at: float = 0.0
        self._use_agent: bool = True
        self._memory_sent: bool = False

    def _build_cmd(self, use_agent: bool) -> list[str]:
        agy_bin = str(self.cfg.get("agy_bin") or "agy")
        model = str(self.cfg.get("level1_model") or "gemini-4-hydrogen-low")
        cmd = [
            agy_bin,
            "--model",
            model,
        ]
        if self.cfg.get("skip_permissions", True):
            cmd.append("--dangerously-skip-permissions")
        else:
            cmd.extend(["--mode", "auto"])
        cmd.extend([
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "-p",
            "",
        ])
        agent_name = str(self.cfg.get("agent") or "").strip()
        if use_agent and agent_name:
            cmd.extend(["--agent", agent_name])
        return cmd

    def _kill_proc_locked(self) -> None:
        proc = self._proc
        self._proc = None
        self._conversation_id = None
        self._memory_sent = False
        if proc is None:
            return
        try:
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                except Exception:
                    proc.terminate()
                try:
                    proc.wait(timeout=1.5)
                except Exception:
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                    except Exception:
                        proc.kill()
        except Exception:
            pass
        for stream in (proc.stdin, proc.stdout, proc.stderr):
            try:
                if stream is not None:
                    stream.close()
            except Exception:
                pass

    def shutdown(self) -> None:
        with self._lock:
            self._kill_proc_locked()

    def _is_expired(self) -> bool:
        ttl = int(self.cfg.get("session_ttl_seconds", 900))
        if ttl <= 0 or self._started_at <= 0:
            return False
        return (time.time() - self._started_at) > ttl

    def ensure_started(self) -> bool:
        with self._lock:
            if self._proc is not None and self._proc.poll() is None and not self._is_expired():
                return True
            self._kill_proc_locked()
            return self._start_locked()

    def _start_locked(self) -> bool:
        for attempt_agent in (self._use_agent, False) if self._use_agent else (False,):
            cmd = self._build_cmd(use_agent=attempt_agent)
            try:
                proc = self.popen_fn(
                    cmd,
                    cwd=str(HOME),
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                    text=True,
                    bufsize=1,
                    env=_build_env(),
                    start_new_session=True,
                )
            except Exception:
                continue

            self._proc = proc
            self._started_at = time.time()
            try:
                init_line = proc.stdout.readline() if proc.stdout is not None else ""
                if not init_line:
                    self._kill_proc_locked()
                    continue
                ev = json.loads(init_line)
                if isinstance(ev, dict) and ev.get("event") == "init":
                    self._use_agent = attempt_agent
                    self._conversation_id = ev.get("conversation_id")
                    return True
            except Exception:
                pass
            self._kill_proc_locked()
        return False

    def reset(self) -> None:
        clear_session(self.session_path)
        self.shutdown()
        threading.Thread(target=self.ensure_started, daemon=True).start()

    def current_conversation_id(self) -> str | None:
        with self._lock:
            return self._conversation_id

    def ask(
        self,
        prompt: str,
        *,
        on_delta: Callable[[str], None] | None = None,
        on_status: Callable[[str], None] | None = None,
        timeout: float | None = None,
    ) -> tuple[bool, str, str | None, str]:
        if not self.ensure_started():
            return False, "", None, "No pude iniciar la sesión persistente de Antigravity."

        with self._lock:
            proc = self._proc
            if proc is None or proc.stdin is None or proc.stdout is None:
                return False, "", None, "La sesión de Antigravity no está disponible."

            timeout_sec = float(
                timeout if timeout is not None else self.cfg.get("level1_timeout_seconds", 90)
            )
            ctx_prefix = build_context_prefix(
                self.cfg,
                include_memory=not self._memory_sent,
                runner=self.runner,
            )
            payload = json.dumps(
                {"event": "user", "message": {"content": f"[ADA_VOICE] {ctx_prefix}{prompt}"}},
                ensure_ascii=False,
            )
            try:
                proc.stdin.write(payload + "\n")
                proc.stdin.flush()
                self._memory_sent = True
            except Exception as exc:
                self._kill_proc_locked()
                return False, "", None, f"Error escribiendo a Antigravity: {exc}"

            timer = threading.Timer(timeout_sec, lambda: self._timeout_kill(proc))
            timer.daemon = True
            timer.start()

            accumulated: list[str] = []
            conv_id = self._conversation_id
            try:
                while True:
                    line = proc.stdout.readline()
                    if not line:
                        self._kill_proc_locked()
                        return False, "", conv_id, "La sesión persistente se cerró inesperadamente."
                    line = line.strip()
                    if not line:
                        continue
                    try:
                        ev = json.loads(line)
                    except Exception:
                        continue
                    if not isinstance(ev, dict):
                        continue

                    et = ev.get("event")
                    if et == "step_update":
                        su = ev.get("step_update") or {}
                        st = str(su.get("step_type") or "")
                        state = str(su.get("state") or "")
                        if st == "agent_response":
                            delta = str(su.get("text_delta") or "")
                            if delta:
                                accumulated.append(delta)
                                if on_delta is not None:
                                    on_delta("".join(accumulated))
                        elif st and st != "user_input" and state == "ACTIVE" and on_status is not None:
                            on_status(f"Ejecutando {st}…")
                    elif et == "result":
                        res = ev.get("result") or {}
                        status = str(res.get("status") or "").upper()
                        conv_id = res.get("conversation_id") or conv_id
                        self._conversation_id = conv_id
                        self._started_at = time.time()
                        if status == "ERROR" or res.get("error"):
                            err = str(res.get("error") or "Error de Antigravity.")
                            return False, "", conv_id, err
                        resp_text = str(res.get("response") or "".join(accumulated)).strip()
                        if conv_id:
                            save_session(
                                {
                                    "conversation_id": conv_id,
                                    "last_tier": 1,
                                    "last_model": str(self.cfg.get("level1_model") or "gemini-4-hydrogen-low"),
                                    "last_prompt": prompt,
                                },
                                path=self.session_path,
                            )
                        return True, resp_text, conv_id, ""
            except Exception as exc:
                self._kill_proc_locked()
                return False, "", conv_id, str(exc)
            finally:
                timer.cancel()

    def _timeout_kill(self, proc: subprocess.Popen[str]) -> None:
        try:
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                except Exception:
                    proc.terminate()
        except Exception:
            pass


def run_worker_loop(cfg: dict[str, Any], session_path: Path = SESSION_PATH) -> int:
    """Persistent NDJSON worker loop used by Ada.app for sub-second streaming Level 1 replies."""
    warm = WarmAgySession(cfg, session_path=session_path)
    out_lock = threading.Lock()
    stop_watcher = threading.Event()
    busy_event = threading.Event()

    def emit(obj: dict[str, Any]) -> None:
        with out_lock:
            sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
            sys.stdout.flush()

    def _worker_sig(_signum: int, _frame: Any) -> None:
        stop_watcher.set()
        warm.shutdown()
        _terminate_active_children()
        raise SystemExit(143)

    signal.signal(signal.SIGTERM, _worker_sig)
    signal.signal(signal.SIGINT, _worker_sig)

    # Pre-warm agy immediately in background so the user doesn't pay startup latency.
    threading.Thread(target=warm.ensure_started, daemon=True).start()
    # Lightweight mtime-gated WhatsApp favorites watcher (no extra daemon process).
    threading.Thread(
        target=_whatsapp_watcher_loop,
        args=(stop_watcher, busy_event, cfg),
        daemon=True,
    ).start()
    emit({"event": "ready"})

    try:
        for raw_line in sys.stdin:
            line = raw_line.strip()
            if not line:
                continue
            try:
                req = json.loads(line)
            except Exception:
                continue
            if not isinstance(req, dict):
                continue

            req_id = req.get("id")
            ev_type = str(req.get("event") or "")
            if ev_type == "ping":
                emit({"id": req_id, "event": "pong", "conversation_id": warm.current_conversation_id()})
                continue
            if ev_type == "reset":
                warm.reset()
                emit({
                    "id": req_id,
                    "event": "result",
                    "ok": True,
                    "tier": 0,
                    "model": "local",
                    "action": "session_reset",
                    "conversation_id": None,
                    "display_text": "Conversación reiniciada.",
                    "spoken_text": "Conversación reiniciada.",
                    "elapsed_seconds": 0.0,
                })
                continue

            raw_query = str(req.get("query") or "")
            force_deep = bool(req.get("deep"))
            escalate_last = bool(req.get("escalate"))
            new_session = bool(req.get("new_session"))

            t0 = time.monotonic()
            cleaned = strip_wake_word(raw_query)

            if new_session and not cleaned and not escalate_last:
                warm.reset()
                emit({
                    "id": req_id,
                    "event": "result",
                    "ok": True,
                    "tier": 0,
                    "model": "local",
                    "action": "session_reset",
                    "conversation_id": None,
                    "display_text": "Conversación reiniciada.",
                    "spoken_text": "Conversación reiniciada.",
                    "elapsed_seconds": round(time.monotonic() - t0, 3),
                })
                continue

            if new_session:
                warm.reset()

            if escalate_last:
                force_deep = True
                if not cleaned:
                    sess = load_session(session_path, ttl_seconds=int(cfg.get("session_ttl_seconds", 900)))
                    last_p = str(sess.get("last_prompt") or "").strip()
                    cleaned = (
                        f"Profundiza y verifica con máximo detalle mi petición anterior: {last_p}"
                        if last_p
                        else "Profundiza en nuestra conversación actual con mayor detalle."
                    )

            if not cleaned:
                emit({
                    "id": req_id,
                    "event": "result",
                    "ok": False,
                    "tier": 0,
                    "model": "local",
                    "conversation_id": warm.current_conversation_id(),
                    "display_text": "No escuché ninguna instrucción.",
                    "spoken_text": "No escuché ninguna instrucción.",
                    "elapsed_seconds": round(time.monotonic() - t0, 3),
                })
                continue

            is_deep, _ = detect_level2(cleaned, force_deep=force_deep)
            busy_event.set()
            try:
                if not is_deep:
                    pending_alerts = load_pending_wa_alert(_resolve_wa_pending_path(cfg))
                    local_intent = match_pending_wa_reply(cleaned, pending_alerts) or match_level0(cleaned)
                    if local_intent is not None:
                        res = route_query(cleaned, force_deep=False, cfg=cfg, session_path=session_path)
                        res["id"] = req_id
                        res["event"] = "result"
                        emit(res)
                        continue

                    ok, resp_text, conv_id, err = warm.ask(
                        cleaned,
                        on_delta=lambda txt, rid=req_id: emit({"id": rid, "event": "delta", "text": txt}),
                        on_status=lambda msg, rid=req_id: emit({"id": rid, "event": "status", "text": msg}),
                    )
                    if ok:
                        display_text = resp_text or "Listo."
                        spoken_text = sanitize_for_speech(
                            display_text, max_chars=int(cfg.get("max_spoken_chars", 650))
                        )
                        emit({
                            "id": req_id,
                            "event": "result",
                            "ok": True,
                            "tier": 1,
                            "model": str(cfg.get("level1_model") or "gemini-4-hydrogen-low"),
                            "conversation_id": conv_id,
                            "display_text": display_text,
                            "spoken_text": spoken_text,
                            "elapsed_seconds": round(time.monotonic() - t0, 3),
                        })
                        continue

                    # Retry once via standard route_query fallback if warm stream fails
                    fallback_res = route_query(cleaned, force_tier=1, cfg=cfg, session_path=session_path)
                    if not fallback_res.get("ok") and err:
                        fallback_res["error"] = err
                    fallback_res["id"] = req_id
                    fallback_res["event"] = "result"
                    emit(fallback_res)
                    continue

                # Level 2 deep reasoning keeps the warm conversation_id via session.json (--resume)
                res = route_query(
                    cleaned,
                    force_deep=True,
                    escalate_last=escalate_last,
                    cfg=cfg,
                    session_path=session_path,
                )
                res["id"] = req_id
                res["event"] = "result"
                emit(res)
            finally:
                busy_event.clear()
    finally:
        stop_watcher.set()
        warm.shutdown()
    return 0


def main(argv: list[str] | None = None) -> int:
    signal.signal(signal.SIGTERM, _handle_termination_signal)
    signal.signal(signal.SIGINT, _handle_termination_signal)

    parser = argparse.ArgumentParser(description="Ada — 3-Level Model Router for Antigravity")
    parser.add_argument("query", nargs="*", help="Voice or text command for Ada")
    parser.add_argument("--deep", action="store_true", help="Force Level 2 deep model")
    parser.add_argument("--tier", type=int, choices=[0, 1, 2], default=None, help="Force specific tier")
    parser.add_argument("--new-session", "--reset", action="store_true", dest="new_session", help="Start a fresh conversation")
    parser.add_argument("--escalate", action="store_true", help="Escalate active/last turn to Level 2 via --resume")
    parser.add_argument("--json", action="store_true", dest="as_json", help="Print structured JSON output")
    parser.add_argument("--worker", action="store_true", help="Run persistent streaming NDJSON worker")
    parser.add_argument("--status", action="store_true", help="Print current Ada router & agy server status")
    parser.add_argument("--classify-only", action="store_true", help="Dry-run classification without executing")
    args = parser.parse_args(argv)

    cfg = load_config()

    if args.worker:
        return run_worker_loop(cfg, session_path=SESSION_PATH)

    if args.status:
        srv = _run_cmd([str(cfg.get("agy_bin", "agy")), "server", "status"], timeout=6.0)
        sess = load_session(SESSION_PATH, ttl_seconds=int(cfg.get("session_ttl_seconds", 900)))
        info = {
            "agy_server_running": srv.returncode == 0 and "Status: running" in (srv.stdout or ""),
            "session": sess,
            "models": {
                "level1": cfg["level1_model"],
                "level2": cfg["level2_model"],
                "level2_fallback": cfg["level2_fallback_model"],
            },
        }
        print(json.dumps(info, ensure_ascii=False, indent=2))
        return 0

    if args.new_session and not args.query and not args.escalate:
        clear_session(SESSION_PATH)
        out = {
            "ok": True,
            "tier": 0,
            "model": "local",
            "conversation_id": None,
            "display_text": "Conversación reiniciada.",
            "spoken_text": "Conversación reiniciada.",
            "elapsed_seconds": 0.0,
        }
        print(json.dumps(out, ensure_ascii=False) if args.as_json else out["display_text"])
        return 0

    query_str = " ".join(args.query).strip()
    if not query_str and not args.escalate and not sys.stdin.isatty():
        query_str = sys.stdin.read().strip()

    if args.classify_only:
        cleaned = strip_wake_word(query_str)
        is_deep, deep_p = detect_level2(cleaned, force_deep=(args.deep or args.tier == 2))
        l0 = None if (is_deep or args.tier in (1, 2)) else match_level0(cleaned)
        if l0 is not None:
            res = {"tier": 0, "action": l0.action, "params": l0.params, "cleaned": cleaned}
        elif is_deep or args.tier == 2:
            res = {"tier": 2, "model": cfg["level2_model"], "cleaned": deep_p}
        else:
            res = {"tier": 1, "model": cfg["level1_model"], "cleaned": cleaned}
        print(json.dumps(res, ensure_ascii=False))
        return 0

    result = route_query(
        query_str,
        force_deep=args.deep,
        force_tier=args.tier,
        new_session=args.new_session,
        escalate_last=args.escalate,
        cfg=cfg,
    )
    if args.as_json:
        print(json.dumps(result, ensure_ascii=False))
    else:
        print(result.get("display_text", ""))
    return 0 if result.get("ok") else 1


if __name__ == "__main__":
    _rust_bin = BIN_DIR / "sequoia-ada"
    if os.environ.get("ADA_USE_PYTHON") != "1" and _rust_bin.is_file() and os.access(str(_rust_bin), os.X_OK):
        os.execv(str(_rust_bin), [str(_rust_bin)] + sys.argv[1:])
    raise SystemExit(main())
