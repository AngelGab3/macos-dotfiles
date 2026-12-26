"""Kitty Graphics Protocol, PDF/image rendering, live LaTeX compiler, and text/dir previews."""
from __future__ import annotations

import base64
import hashlib
import os
import re
import shutil
import struct
import subprocess
import tempfile
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import List, Optional, Tuple

from .git_ops import GitInfo
from .theme import (
    ACCENT_AHEAD,
    ACCENT_CLEAN,
    ACCENT_DIRTY,
    ACCENT_ERR,
    FG_FAINT,
    FG_MUTED,
    FG_PRIMARY,
    FG_SECONDARY,
    BOLD,
    RESET,
    fg,
    format_size,
    icon_for_entry,
)

CACHE_DIR = Path("/tmp/sfinder_cache")
TEX_EXTS = {".tex", ".ltx"}
PDF_EXTS = {".pdf"}
IMG_EXTS = {".png", ".jpg", ".jpeg", ".webp", ".heic", ".gif", ".bmp", ".tiff", ".svg"}
CODE_EXTS = {
    ".py", ".lua", ".js", ".mjs", ".cjs", ".jsx", ".ts", ".tsx", ".sh", ".bash", ".zsh",
    ".fish", ".c", ".h", ".cpp", ".hpp", ".rs", ".go", ".swift", ".html", ".css", ".scss",
    ".sql", ".typ", ".bib", ".cls", ".sty",
}
TEXT_EXTS = TEX_EXTS | CODE_EXTS | {
    ".md", ".markdown", ".txt", ".json", ".toml", ".yaml", ".yml", ".ini", ".conf", ".cfg",
    ".log", ".csv", ".tsv", ".xml", ".env", ".gitignore", ".editorconfig",
}

_GS_BIN = "/usr/local/bin/gs" if Path("/usr/local/bin/gs").exists() else (shutil.which("gs") or "gs")
_SIPS_BIN = "/usr/bin/sips" if Path("/usr/bin/sips").exists() else (shutil.which("sips") or "sips")
_QL_BIN = "/usr/bin/qlmanage" if Path("/usr/bin/qlmanage").exists() else (shutil.which("qlmanage") or "qlmanage")

_PAGE_COUNT_LOCK = threading.Lock()
_PAGE_COUNT_CACHE: dict[Tuple[str, int], int] = {}
_PDF_CACHE_INDEX: dict[str, set[Path]] = {}


def _tool_env() -> dict[str, str]:
    env = os.environ.copy()
    extra = ["/Library/TeX/texbin", "/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
    cur = env.get("PATH", "").split(":") if env.get("PATH") else []
    merged: List[str] = []
    for p in extra + cur:
        if p and p not in merged:
            merged.append(p)
    env["PATH"] = ":".join(merged)
    return env


def ensure_cache_dir() -> Path:
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    return CACHE_DIR


# ── Kitty Graphics Protocol ─────────────────────────────────────────────────
def in_kitty() -> bool:
    return os.environ.get("TERM") == "xterm-kitty" or bool(os.environ.get("KITTY_WINDOW_ID"))


def png_dimensions(png_path: Path) -> Optional[Tuple[int, int]]:
    try:
        with png_path.open("rb") as fh:
            hdr = fh.read(24)
        if len(hdr) < 24 or hdr[:8] != b"\x89PNG\r\n\x1a\n" or hdr[12:16] != b"IHDR":
            return None
        w, h = struct.unpack(">II", hdr[16:24])
        if w > 0 and h > 0:
            return (w, h)
    except OSError:
        return None
    return None


def kitty_clear_seq() -> str:
    """Delete all visible Kitty graphics images without generating responses."""
    return "\x1b_Ga=d,d=A,q=2\x1b\\"


def kitty_place_seq(
    png_path: Path,
    row: int,
    col: int,
    box_cols: int,
    box_rows: int,
    cell_w: float,
    cell_h: float,
    img_id: int = 1,
) -> str:
    """Return escape sequence to draw `png_path` centered inside the given cell box."""
    if box_cols <= 1 or box_rows <= 1 or not png_path.is_file():
        return ""
    dims = png_dimensions(png_path)
    fit_cols = box_cols
    fit_rows = box_rows
    if dims is not None and cell_w > 0 and cell_h > 0:
        img_w, img_h = dims
        box_px_w = box_cols * cell_w
        box_px_h = box_rows * cell_h
        scale = min(box_px_w / img_w, box_px_h / img_h)
        draw_px_w = img_w * scale
        draw_px_h = img_h * scale
        fit_cols = max(1, min(box_cols, int(round(draw_px_w / cell_w))))
        fit_rows = max(1, min(box_rows, int(round(draw_px_h / cell_h))))

    target_row = row + max(0, (box_rows - fit_rows) // 2)
    target_col = col + max(0, (box_cols - fit_cols) // 2)
    b64_path = base64.b64encode(str(png_path).encode("utf-8")).decode("ascii")
    return (
        f"\x1b[{target_row};{target_col}H"
        f"\x1b_Ga=T,f=100,t=f,q=2,i={img_id},C=1,c={fit_cols},r={fit_rows};{b64_path}\x1b\\"
    )


# ── PDF & Image rendering ───────────────────────────────────────────────────
def get_pdf_page_count(pdf_path: Path) -> int:
    try:
        st = pdf_path.stat()
    except OSError:
        return 1
    key = (str(pdf_path), st.st_mtime_ns)
    with _PAGE_COUNT_LOCK:
        cached = _PAGE_COUNT_CACHE.get(key)
        if cached is not None:
            return cached

    count = 1
    escaped = str(pdf_path).replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
    ps_cmd = f"({escaped}) (r) file runpdfbegin pdfpagecount = quit"
    try:
        proc = subprocess.run(
            [_GS_BIN, "-q", "-dNODISPLAY", "-dNOSAFER", "-c", ps_cmd],
            capture_output=True, text=True, timeout=4.0, env=_tool_env(), check=False,
        )
        if proc.returncode == 0:
            for tok in proc.stdout.strip().splitlines():
                tok = tok.strip()
                if tok.isdigit():
                    count = max(1, int(tok))
                    break
    except (OSError, subprocess.SubprocessError):
        count = 1

    with _PAGE_COUNT_LOCK:
        _PAGE_COUNT_CACHE[key] = count
    return count


def invalidate_pdf_cache(pdf_path: Path) -> None:
    p_str = str(pdf_path)
    with _PAGE_COUNT_LOCK:
        for k in list(_PAGE_COUNT_CACHE.keys()):
            if k[0] == p_str:
                del _PAGE_COUNT_CACHE[k]
        cached_files = _PDF_CACHE_INDEX.pop(p_str, set())
    for fp in cached_files:
        try:
            fp.unlink(missing_ok=True)
        except OSError:
            pass


def render_pdf_page(pdf_path: Path, page: int = 1) -> Optional[Path]:
    try:
        st = pdf_path.stat()
    except OSError:
        return None
    ensure_cache_dir()
    digest = hashlib.sha1(f"{pdf_path}|{st.st_mtime_ns}|{page}".encode("utf-8")).hexdigest()[:16]
    out_png = CACHE_DIR / f"pdf_{digest}.png"
    if out_png.is_file() and out_png.stat().st_size > 0:
        return out_png

    # Primary: Ghostscript (supports arbitrary pages cleanly)
    try:
        proc = subprocess.run(
            [
                _GS_BIN,
                "-q",
                "-dNOPAUSE",
                "-dBATCH",
                "-sDEVICE=png16m",
                "-r130",
                f"-dFirstPage={page}",
                f"-dLastPage={page}",
                f"-sOutputFile={out_png}",
                str(pdf_path),
            ],
            capture_output=True, text=True, timeout=8.0, env=_tool_env(), check=False,
        )
        if proc.returncode == 0 and out_png.is_file() and out_png.stat().st_size > 0:
            with _PAGE_COUNT_LOCK:
                _PDF_CACHE_INDEX.setdefault(str(pdf_path), set()).add(out_png)
            return out_png
    except (OSError, subprocess.SubprocessError):
        pass

    # Fallback: Quick Look thumbnail for page 1
    if page == 1:
        try:
            with tempfile.TemporaryDirectory(prefix="sfinder_ql_") as td:
                subprocess.run(
                    [_QL_BIN, "-t", "-s", "900", "-o", td, str(pdf_path)],
                    capture_output=True, timeout=6.0, env=_tool_env(), check=False,
                )
                candidates = list(Path(td).glob("*.png"))
                if candidates:
                    shutil.move(str(candidates[0]), str(out_png))
                    with _PAGE_COUNT_LOCK:
                        _PDF_CACHE_INDEX.setdefault(str(pdf_path), set()).add(out_png)
                    return out_png
        except (OSError, subprocess.SubprocessError):
            pass
    return None


def render_image_png(img_path: Path) -> Optional[Path]:
    try:
        st = img_path.stat()
    except OSError:
        return None
    ext = img_path.suffix.lower()
    if ext == ".png":
        return img_path

    ensure_cache_dir()
    digest = hashlib.sha1(f"{img_path}|{st.st_mtime_ns}".encode("utf-8")).hexdigest()[:16]
    out_png = CACHE_DIR / f"img_{digest}.png"
    if out_png.is_file() and out_png.stat().st_size > 0:
        return out_png

    if ext in (".jpg", ".jpeg", ".gif", ".bmp", ".tiff", ".heic"):
        try:
            proc = subprocess.run(
                [_SIPS_BIN, "-s", "format", "png", str(img_path), "--out", str(out_png)],
                capture_output=True, timeout=6.0, env=_tool_env(), check=False,
            )
            if proc.returncode == 0 and out_png.is_file() and out_png.stat().st_size > 0:
                return out_png
        except (OSError, subprocess.SubprocessError):
            pass

    # Fallback for .svg, .webp, or sips failure
    try:
        with tempfile.TemporaryDirectory(prefix="sfinder_ql_") as td:
            subprocess.run(
                [_QL_BIN, "-t", "-s", "900", "-o", td, str(img_path)],
                capture_output=True, timeout=6.0, env=_tool_env(), check=False,
            )
            candidates = list(Path(td).glob("*.png"))
            if candidates:
                shutil.move(str(candidates[0]), str(out_png))
                return out_png
    except (OSError, subprocess.SubprocessError):
        pass
    return None


# ── Live LaTeX compiler ─────────────────────────────────────────────────────
def sibling_pdf(tex_path: Path) -> Path:
    return tex_path.with_suffix(".pdf")


def is_pdf_stale(tex_path: Path) -> bool:
    pdf = sibling_pdf(tex_path)
    try:
        if not pdf.is_file():
            return True
        return tex_path.stat().st_mtime > pdf.stat().st_mtime
    except OSError:
        return True


@dataclass
class LatexResult:
    ok: bool
    pdf_path: Optional[Path]
    elapsed: float
    errors: List[str] = field(default_factory=list)
    log_tail: List[str] = field(default_factory=list)


def compile_latex(tex_path: Path) -> LatexResult:
    """Compile a .tex file with latexmk (or pdflatex fallback) and parse errors."""
    env = _tool_env()
    t0 = time.monotonic()
    latexmk = shutil.which("latexmk", path=env["PATH"])
    pdflatex = shutil.which("pdflatex", path=env["PATH"])

    if latexmk:
        cmd = [
            latexmk,
            "-pdf",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
            tex_path.name,
        ]
    elif pdflatex:
        cmd = [
            pdflatex,
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
            tex_path.name,
        ]
    else:
        return LatexResult(
            ok=False,
            pdf_path=None,
            elapsed=0.0,
            errors=["No se encontró latexmk ni pdflatex en PATH"],
        )

    try:
        proc = subprocess.run(
            cmd,
            cwd=str(tex_path.parent),
            capture_output=True,
            text=True,
            timeout=45.0,
            env=env,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return LatexResult(
            ok=False,
            pdf_path=None,
            elapsed=time.monotonic() - t0,
            errors=["Compilación excedió el límite de 45 segundos"],
        )
    except OSError as exc:
        return LatexResult(
            ok=False,
            pdf_path=None,
            elapsed=time.monotonic() - t0,
            errors=[f"Error ejecutando LaTeX: {exc}"],
        )

    elapsed = time.monotonic() - t0
    combined = ((proc.stdout or "") + "\n" + (proc.stderr or "")).splitlines()
    errors: List[str] = []
    for ln in combined:
        s = ln.strip()
        if not s:
            continue
        if (
            s.startswith("!")
            or re.search(r":\d+:\s", s)
            or s.startswith("l.")
            or "LaTeX Error:" in s
            or "Undefined control sequence" in s
            or "Emergency stop" in s
        ):
            errors.append(s)

    pdf = sibling_pdf(tex_path)
    ok = proc.returncode == 0 and pdf.is_file()
    if ok:
        invalidate_pdf_cache(pdf)
    tail = [ln.rstrip() for ln in combined[-14:] if ln.strip()]
    return LatexResult(
        ok=ok,
        pdf_path=pdf if pdf.is_file() else None,
        elapsed=elapsed,
        errors=errors[:18],
        log_tail=tail,
    )


# ── Text / Code & Directory previews ────────────────────────────────────────
_PY_KW = {
    "def", "class", "return", "import", "from", "as", "if", "elif", "else", "for", "while",
    "in", "not", "and", "or", "try", "except", "finally", "with", "True", "False", "None",
    "async", "await", "lambda", "yield", "pass", "break", "continue", "function", "local",
    "const", "let", "var", "export", "fn", "pub", "struct", "end",
}
_TEX_CMD_RE = re.compile(r"(\\[A-Za-z@]+)")
_IDENT_RE = re.compile(r"\b([A-Za-z_][A-Za-z0-9_]*)\b")


def _tint_code_line(line: str, ext: str) -> str:
    stripped = line.lstrip()
    if ext in TEX_EXTS:
        if stripped.startswith("%"):
            return f"{fg(FG_FAINT)}{line}{RESET}"
        return _TEX_CMD_RE.sub(lambda m: f"{fg(ACCENT_AHEAD)}{m.group(1)}{RESET}", line)
    if ext == ".py" and stripped.startswith("#"):
        return f"{fg(FG_FAINT)}{line}{RESET}"
    if ext in (".sh", ".bash", ".zsh", ".toml", ".yaml", ".yml", ".conf") and stripped.startswith("#"):
        return f"{fg(FG_FAINT)}{line}{RESET}"
    if ext in (".js", ".jsx", ".ts", ".tsx", ".c", ".cpp", ".h", ".rs", ".go", ".swift") and stripped.startswith("//"):
        return f"{fg(FG_FAINT)}{line}{RESET}"
    if ext == ".lua" and stripped.startswith("--"):
        return f"{fg(FG_FAINT)}{line}{RESET}"
    if ext in (".md", ".markdown") and stripped.startswith("#"):
        return f"{BOLD}{fg(FG_PRIMARY)}{line}{RESET}"
    if ext in CODE_EXTS:
        return _IDENT_RE.sub(
            lambda m: f"{fg(ACCENT_AHEAD)}{m.group(1)}{RESET}" if m.group(1) in _PY_KW else m.group(1),
            line,
        )
    return f"{fg(FG_PRIMARY)}{line}{RESET}"


def read_text_preview(path: Path, max_lines: int = 120) -> Tuple[List[str], bool]:
    """Read UTF-8 text preview with lightweight Sequoia syntax tinting.

    Returns (lines, is_binary).
    """
    try:
        with path.open("rb") as fh:
            raw = fh.read(65536)
    except OSError as exc:
        return ([f"{fg(ACCENT_ERR)}No se pudo leer: {exc}{RESET}"], False)

    if b"\x00" in raw[:2048]:
        return ([], True)

    text = raw.decode("utf-8", errors="replace").replace("\t", "    ")
    ext = path.suffix.lower()
    raw_lines = text.splitlines()[:max_lines]
    out: List[str] = []
    for idx, ln in enumerate(raw_lines, start=1):
        ln_clean = ln.replace("\r", "")
        tinted = _tint_code_line(ln_clean, ext)
        out.append(f"{fg(FG_FAINT)}{idx:3d} {RESET}{tinted}")
    if not out:
        out.append(f"{fg(FG_MUTED)}(Archivo vacío){RESET}")
    return (out, False)


def build_dir_preview(path: Path, git_info: Optional[GitInfo], show_hidden: bool) -> List[str]:
    """Build a crisp directory summary + Git status + top entries."""
    lines: List[str] = []
    dirs_count = 0
    files_count = 0
    tex_count = 0
    pdf_count = 0
    entries: List[Tuple[bool, str, Path, int]] = []

    try:
        with os.scandir(path) as it:
            for de in it:
                name = de.name
                if not show_hidden and name.startswith("."):
                    continue
                p = Path(de.path)
                try:
                    is_d = de.is_dir(follow_symlinks=True)
                    sz = 0 if is_d else de.stat(follow_symlinks=True).st_size
                except OSError:
                    is_d = False
                    sz = 0
                if is_d:
                    dirs_count += 1
                else:
                    files_count += 1
                    low = p.suffix.lower()
                    if low in TEX_EXTS:
                        tex_count += 1
                    elif low in PDF_EXTS:
                        pdf_count += 1
                entries.append((is_d, name, p, sz))
    except PermissionError:
        return [f"{fg(ACCENT_ERR)}Sin permisos para leer esta carpeta{RESET}"]
    except OSError as exc:
        return [f"{fg(ACCENT_ERR)}Error: {exc}{RESET}"]

    summary = f"{dirs_count} carpetas · {files_count} archivos"
    if tex_count or pdf_count:
        extra = []
        if tex_count:
            extra.append(f"{tex_count} .tex")
        if pdf_count:
            extra.append(f"{pdf_count} .pdf")
        summary += f" · {', '.join(extra)}"
    lines.append(f"{fg(FG_MUTED)}{summary}{RESET}")

    if git_info is not None and git_info.is_repo:
        lines.append("")
        status_col = git_info.badge_color()
        rem = f" → {git_info.remote}" if git_info.remote else ""
        lines.append(f"{BOLD}{fg(FG_PRIMARY)}\uf1d3 Git{RESET}  {fg(status_col)}{git_info.branch}{rem}{RESET}")
        if git_info.dirty > 0:
            lines.append(
                f"{fg(ACCENT_DIRTY)}● {git_info.dirty} cambio(s)"
                + (f" · ↑{git_info.ahead}" if git_info.ahead else "")
                + (f" · ↓{git_info.behind}" if git_info.behind else "")
                + f"{RESET}  {fg(FG_FAINT)}(P: push · g: lazygit){RESET}"
            )
            for st_ln in git_info.short_status[:6]:
                lines.append(f"  {fg(ACCENT_DIRTY)}{st_ln}{RESET}")
            if len(git_info.short_status) > 6:
                lines.append(f"  {fg(FG_FAINT)}… y {len(git_info.short_status) - 6} más{RESET}")
        else:
            up_note = f" · ↑{git_info.ahead} sin subir" if git_info.ahead else ""
            lines.append(f"{fg(ACCENT_CLEAN)}✓ Árbol limpio{RESET}{fg(ACCENT_AHEAD)}{up_note}{RESET}")
        if git_info.recent_commits:
            lines.append(f"{fg(FG_MUTED)}Últimos commits:{RESET}")
            for cm in git_info.recent_commits[:3]:
                lines.append(f"  {fg(FG_SECONDARY)}{cm}{RESET}")

    lines.append("")
    lines.append(f"{BOLD}{fg(FG_SECONDARY)}Contenido{RESET}")
    entries.sort(key=lambda t: (not t[0], t[1].lower()))
    for is_d, name, p, sz in entries[:18]:
        is_g = is_d and (p / ".git").exists()
        glyph, col = icon_for_entry(p, is_d, is_git=is_g)
        meta = "" if is_d else f"  {fg(FG_FAINT)}{format_size(sz)}{RESET}"
        lines.append(f"  {fg(col)}{glyph}{RESET} {fg(FG_PRIMARY if is_d else FG_SECONDARY)}{name}{RESET}{meta}")
    if len(entries) > 18:
        lines.append(f"  {fg(FG_FAINT)}… y {len(entries) - 18} elementos más{RESET}")
    if not entries:
        lines.append(f"  {fg(FG_FAINT)}(Carpeta vacía){RESET}")
    return lines
