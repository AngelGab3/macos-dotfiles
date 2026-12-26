"""Sequoia Monochrome Light palette, ANSI helpers, Nerd Font icons, and width utils."""
from __future__ import annotations

import datetime
import re
import unicodedata
from pathlib import Path
from typing import Tuple

# ── ANSI SGR constants ──────────────────────────────────────────────────────
RESET = "\x1b[0m"
BOLD = "\x1b[1m"
DIM = "\x1b[2m"
ITALIC = "\x1b[3m"
UNDERLINE = "\x1b[4m"
DEFAULT_BG = "\x1b[49m"
DEFAULT_FG = "\x1b[39m"

# ── Sequoia Monochrome Light palette (matched to kitty/current-theme.conf) ──
BG_BASE = "#edeef2"
BG_CARD = "#f5f6fa"
BG_CARD_ALT = "#e4e6ed"
BG_SELECTED = "#d5d5df"
BG_MODAL = "#f7f8fb"
BG_HEADER = "#e6e7ee"

FG_PRIMARY = "#282930"
FG_SECONDARY = "#454752"
FG_MUTED = "#5f6370"
FG_FAINT = "#8b8f9c"

BORDER_SUBTLE = "#c9cbd6"
BORDER_ACTIVE = "#282930"

# Subtle Sequoia-toned semantic accents (high contrast on #edeef2 / #f5f6fa)
ACCENT_CLEAN = "#1e6f49"
ACCENT_DIRTY = "#9a5b13"
ACCENT_AHEAD = "#2b5b84"
ACCENT_ERR = "#b42318"

# Native macOS Finder tag colors (com.apple.metadata:_kMDItemUserTags)
FINDER_TAGS = [
    ("Rojo", 6, "#dc2626"),
    ("Naranja", 7, "#ea580c"),
    ("Amarillo", 5, "#ca8a04"),
    ("Verde", 2, "#1e8e4e"),
    ("Azul", 4, "#2563eb"),
    ("Morado", 3, "#7c3aed"),
    ("Gris", 1, "#8b8f9c"),
]
TAG_COLOR_BY_INDEX = {code: hex_c for _, code, hex_c in FINDER_TAGS}

_RGB_CACHE: dict[Tuple[str, bool], str] = {}
_ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]|\x1b_G.*?\x1b\\")


def _parse_hex(color: str) -> Tuple[int, int, int]:
    h = color.lstrip("#")
    if len(h) != 6:
        return (40, 41, 48)
    return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16))


def fg(color: str) -> str:
    """24-bit foreground ANSI escape sequence."""
    key = (color, False)
    seq = _RGB_CACHE.get(key)
    if seq is None:
        r, g, b = _parse_hex(color)
        seq = f"\x1b[38;2;{r};{g};{b}m"
        _RGB_CACHE[key] = seq
    return seq


def bg(color: str) -> str:
    """24-bit background ANSI escape sequence."""
    key = (color, True)
    seq = _RGB_CACHE.get(key)
    if seq is None:
        r, g, b = _parse_hex(color)
        seq = f"\x1b[48;2;{r};{g};{b}m"
        _RGB_CACHE[key] = seq
    return seq


def style(text: str, fg_color: str = "", bg_color: str = "", bold: bool = False, italic: bool = False, dim: bool = False) -> str:
    parts = []
    if bold:
        parts.append(BOLD)
    if italic:
        parts.append(ITALIC)
    if dim:
        parts.append(DIM)
    if fg_color:
        parts.append(fg(fg_color))
    if bg_color:
        parts.append(bg(bg_color))
    if not parts:
        return text
    return "".join(parts) + text + RESET


# ── Unicode / ANSI-aware width utilities ────────────────────────────────────
def strip_ansi(text: str) -> str:
    return _ANSI_RE.sub("", text)


def char_width(ch: str) -> int:
    if not ch:
        return 0
    cp = ord(ch)
    if cp < 32 or (0x7F <= cp < 0xA0):
        return 0
    cat = unicodedata.category(ch)
    if cat in ("Mn", "Me", "Cf"):
        return 0
    # Nerd Font Private Use Areas render as single-cell icons in JetBrainsMono Nerd Font
    if (0xE000 <= cp <= 0xF8FF) or (0xF0000 <= cp <= 0xFFFFD) or (0x100000 <= cp <= 0x10FFFD):
        return 1
    eaw = unicodedata.east_asian_width(ch)
    if eaw in ("W", "F"):
        return 2
    return 1


def display_width(text: str) -> int:
    clean = strip_ansi(text)
    return sum(char_width(ch) for ch in clean)


def truncate_vis(text: str, width: int, ellipsis: str = "…") -> str:
    """Truncate plain or ANSI-styled text to at most `width` display columns."""
    if width <= 0:
        return ""
    if display_width(text) <= width:
        return text

    ew = char_width(ellipsis) if ellipsis else 0
    target = max(0, width - ew)
    out: list[str] = []
    cur = 0
    i = 0
    n = len(text)
    had_ansi = False

    while i < n:
        if text[i] == "\x1b":
            m = _ANSI_RE.match(text, i)
            if m:
                out.append(m.group(0))
                had_ansi = True
                i = m.end()
                continue
        ch = text[i]
        cw = char_width(ch)
        if cur + cw > target:
            break
        out.append(ch)
        cur += cw
        i += 1

    if ellipsis and width >= ew:
        out.append(ellipsis)
    if had_ansi:
        out.append(RESET)
    return "".join(out)


def pad_vis(text: str, width: int, align: str = "left", fill: str = " ") -> str:
    """Truncate and pad text (ANSI-safe) to exact display width."""
    if width <= 0:
        return ""
    clipped = truncate_vis(text, width)
    dw = display_width(clipped)
    pad = max(0, width - dw)
    if align == "right":
        return (fill * pad) + clipped
    if align == "center":
        left = pad // 2
        right = pad - left
        return (fill * left) + clipped + (fill * right)
    return clipped + (fill * pad)


# ── Nerd Font icons (JetBrainsMono Nerd Font) ───────────────────────────────
_SPECIAL_DIRS = {
    "desktop": ("\uf108", FG_SECONDARY),
    "documents": ("\uf07c", FG_SECONDARY),
    "downloads": ("\uf019", ACCENT_AHEAD),
    "pictures": ("\uf03e", FG_SECONDARY),
    "music": ("\uf001", FG_SECONDARY),
    "movies": ("\uf03d", FG_SECONDARY),
    "notes": ("\uf249", FG_SECONDARY),
    "my_notes": ("\uf249", FG_SECONDARY),
    "scripts": ("\uf120", FG_SECONDARY),
    ".config": ("\ue5fc", FG_SECONDARY),
    "config": ("\ue5fc", FG_SECONDARY),
    "library": ("\uf02d", FG_MUTED),
    "applications": ("\uf179", FG_SECONDARY),
    "piano-studio": ("\uf001", FG_SECONDARY),
    "3d_modeling": ("\uf1b2", FG_SECONDARY),
    "geometry_and_physics": ("\uf1ec", ACCENT_AHEAD),
    "study_app": ("\uf19d", ACCENT_AHEAD),
    "linux": ("\uf17c", FG_PRIMARY),
}

_EXT_ICONS = {
    ".tex": ("\ue69b", ACCENT_AHEAD),
    ".ltx": ("\ue69b", ACCENT_AHEAD),
    ".bib": ("\uf02d", ACCENT_AHEAD),
    ".cls": ("\ue69b", FG_SECONDARY),
    ".sty": ("\ue69b", FG_SECONDARY),
    ".pdf": ("\uf1c1", ACCENT_ERR),
    ".py": ("\ue73c", FG_PRIMARY),
    ".lua": ("\ue620", ACCENT_AHEAD),
    ".js": ("\ue74e", ACCENT_DIRTY),
    ".mjs": ("\ue74e", ACCENT_DIRTY),
    ".cjs": ("\ue74e", ACCENT_DIRTY),
    ".jsx": ("\ue7ba", ACCENT_AHEAD),
    ".ts": ("\ue628", ACCENT_AHEAD),
    ".tsx": ("\ue7ba", ACCENT_AHEAD),
    ".md": ("\uf48a", FG_PRIMARY),
    ".markdown": ("\uf48a", FG_PRIMARY),
    ".txt": ("\uf15c", FG_MUTED),
    ".json": ("\ue60b", FG_SECONDARY),
    ".toml": ("\ue615", FG_SECONDARY),
    ".yaml": ("\ue615", FG_SECONDARY),
    ".yml": ("\ue615", FG_SECONDARY),
    ".ini": ("\ue615", FG_MUTED),
    ".conf": ("\ue615", FG_MUTED),
    ".sh": ("\ue795", ACCENT_CLEAN),
    ".bash": ("\ue795", ACCENT_CLEAN),
    ".zsh": ("\ue795", ACCENT_CLEAN),
    ".fish": ("\ue795", ACCENT_CLEAN),
    ".c": ("\ue61e", ACCENT_AHEAD),
    ".h": ("\ue61e", FG_MUTED),
    ".cpp": ("\ue61d", ACCENT_AHEAD),
    ".hpp": ("\ue61d", FG_MUTED),
    ".rs": ("\ue7a8", ACCENT_DIRTY),
    ".go": ("\ue626", ACCENT_AHEAD),
    ".swift": ("\ue755", ACCENT_DIRTY),
    ".html": ("\ue736", ACCENT_DIRTY),
    ".css": ("\ue749", ACCENT_AHEAD),
    ".scss": ("\ue749", ACCENT_AHEAD),
    ".sql": ("\uf1c0", FG_SECONDARY),
    ".csv": ("\uf1c3", ACCENT_CLEAN),
    ".xlsx": ("\uf1c3", ACCENT_CLEAN),
    ".docx": ("\uf1c2", ACCENT_AHEAD),
    ".pptx": ("\uf1c4", ACCENT_DIRTY),
    ".typ": ("\uf15c", ACCENT_AHEAD),
    ".png": ("\uf1c5", FG_SECONDARY),
    ".jpg": ("\uf1c5", FG_SECONDARY),
    ".jpeg": ("\uf1c5", FG_SECONDARY),
    ".webp": ("\uf1c5", FG_SECONDARY),
    ".heic": ("\uf1c5", FG_SECONDARY),
    ".gif": ("\uf1c5", FG_SECONDARY),
    ".svg": ("\uf1c5", ACCENT_AHEAD),
    ".bmp": ("\uf1c5", FG_SECONDARY),
    ".tiff": ("\uf1c5", FG_SECONDARY),
    ".mp3": ("\uf1c7", FG_SECONDARY),
    ".wav": ("\uf1c7", FG_SECONDARY),
    ".m4a": ("\uf1c7", FG_SECONDARY),
    ".flac": ("\uf1c7", FG_SECONDARY),
    ".mp4": ("\uf1c8", FG_SECONDARY),
    ".mov": ("\uf1c8", FG_SECONDARY),
    ".mkv": ("\uf1c8", FG_SECONDARY),
    ".webm": ("\uf1c8", FG_SECONDARY),
    ".zip": ("\uf1c6", ACCENT_DIRTY),
    ".tar": ("\uf1c6", ACCENT_DIRTY),
    ".gz": ("\uf1c6", ACCENT_DIRTY),
    ".xz": ("\uf1c6", ACCENT_DIRTY),
    ".7z": ("\uf1c6", ACCENT_DIRTY),
    ".dmg": ("\uf0a0", FG_SECONDARY),
}


def icon_for_entry(
    path: Path,
    is_dir: bool,
    is_git: bool = False,
    has_tex: bool = False,
) -> Tuple[str, str]:
    name_low = path.name.lower()
    if is_dir:
        if is_git:
            return ("\ue5fb", FG_PRIMARY)
        if has_tex:
            return ("\ue69b", ACCENT_AHEAD)
        if name_low in _SPECIAL_DIRS:
            return _SPECIAL_DIRS[name_low]
        return ("\uf07b", FG_SECONDARY)

    if name_low in ("makefile", "cmakelists.txt"):
        return ("\ue615", FG_SECONDARY)
    if name_low in ("dockerfile", ".dockerignore"):
        return ("\uf308", ACCENT_AHEAD)
    if name_low.startswith(".git"):
        return ("\uf1d3", ACCENT_DIRTY)
    if name_low in ("license", "license.md", "license.txt"):
        return ("\uf0e3", FG_MUTED)
    if name_low == "readme.md":
        return ("\uf48a", FG_PRIMARY)

    ext = path.suffix.lower()
    if ext in _EXT_ICONS:
        return _EXT_ICONS[ext]
    return ("\uf15b", FG_MUTED)


# ── Formatting helpers ──────────────────────────────────────────────────────
def format_size(num_bytes: int) -> str:
    if num_bytes < 0:
        return "—"
    if num_bytes < 1024:
        return f"{num_bytes} B"
    val = float(num_bytes)
    for unit in ("KB", "MB", "GB", "TB"):
        val /= 1024.0
        if val < 100.0 or unit == "TB":
            if val >= 10:
                return f"{val:.0f} {unit}"
            return f"{val:.1f} {unit}"
    return f"{val:.1f} TB"


def format_mtime(ts: float) -> str:
    try:
        dt = datetime.datetime.fromtimestamp(ts)
    except (OSError, OverflowError, ValueError):
        return "—"
    now = datetime.datetime.now()
    if dt.date() == now.date():
        return dt.strftime("Hoy %H:%M")
    if dt.date() == (now.date() - datetime.timedelta(days=1)):
        return dt.strftime("Ayer %H:%M")
    if dt.year == now.year:
        return dt.strftime("%d/%m %H:%M")
    return dt.strftime("%d/%m/%Y")


def shorten_home(path: Path) -> str:
    home = Path.home()
    try:
        rel = path.relative_to(home)
        return "~" if str(rel) == "." else f"~/{rel}"
    except ValueError:
        return str(path)
