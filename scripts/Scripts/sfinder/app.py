"""Full-screen truecolor Sequoia Monochrome Light TUI Finder for Kitty."""
from __future__ import annotations

import errno
import fcntl
import os
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import termios
import threading
import time
import tty
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

from .git_ops import GitCache, GitInfo, commit_and_push, find_enclosing_repo, is_git_repo_dir, pull_repo
from .macos_ops import (
    compress_or_extract,
    copy_files_to_macos_clipboard,
    create_symlink,
    duplicate_items,
    get_item_info,
    is_archive,
    list_open_with_apps,
    open_with_app,
    read_finder_tags,
    share_airdrop,
    share_menu,
    toggle_finder_tag,
    write_finder_tags,
)
from .preview import (
    IMG_EXTS,
    PDF_EXTS,
    TEX_EXTS,
    LatexResult,
    build_dir_preview,
    compile_latex,
    get_pdf_page_count,
    in_kitty,
    is_pdf_stale,
    kitty_clear_seq,
    kitty_place_seq,
    read_text_preview,
    render_image_png,
    render_pdf_page,
    sibling_pdf,
)
from .theme import (
    ACCENT_AHEAD,
    ACCENT_CLEAN,
    ACCENT_DIRTY,
    ACCENT_ERR,
    BG_CARD,
    BG_CARD_ALT,
    BG_HEADER,
    BG_MODAL,
    BG_SELECTED,
    BOLD,
    BORDER_ACTIVE,
    BORDER_SUBTLE,
    DEFAULT_BG,
    FG_FAINT,
    FG_MUTED,
    FG_PRIMARY,
    FG_SECONDARY,
    FINDER_TAGS,
    RESET,
    TAG_COLOR_BY_INDEX,
    bg,
    display_width,
    fg,
    format_mtime,
    format_size,
    icon_for_entry,
    pad_vis,
    shorten_home,
    truncate_vis,
)

# ── Data structures ─────────────────────────────────────────────────────────
@dataclass
class DirEntry:
    path: Path
    name: str
    is_dir: bool
    size: int
    mtime: float
    is_symlink: bool = False
    is_git: bool = False
    has_tex: bool = False
    item_count: int = 0  # -1 if unknown / unreadable
    tags: List[Tuple[str, int]] = field(default_factory=list)

    @property
    def ext(self) -> str:
        return "" if self.is_dir else self.path.suffix.lower()


@dataclass
class SidebarItem:
    label: str
    path: Path
    section: str  # "Favoritos" | "Recientes"
    icon: str
    shortcut: int = 0


@dataclass
class ClickRegion:
    row: int  # 1-indexed screen row
    col_start: int  # 1-indexed inclusive
    col_end: int  # 1-indexed inclusive
    row_end: int  # 1-indexed inclusive
    kind: str  # "sidebar" | "entry" | "parent"
    index: int


@dataclass
class PreviewState:
    key: Tuple = ()
    lines: List[str] = field(default_factory=list)
    image_path: Optional[Path] = None
    pdf_page: int = 1
    pdf_pages: int = 1
    is_pdf: bool = False
    is_tex: bool = False
    is_binary: bool = False
    loading: bool = False


@dataclass
class ModalState:
    kind: str  # "git_push" | "new" | "rename" | "trash" | "help" | "actions" | "open_with" | "tags" | "info"
    title: str
    input_text: str = ""
    cursor: int = 0
    repo_path: Optional[Path] = None
    git_info: Optional[GitInfo] = None
    targets: List[Path] = field(default_factory=list)
    prompt_only: bool = False  # e.g. git_push when clean & ahead > 0
    menu_items: List[Tuple[str, str, str]] = field(default_factory=list)  # (key_hint, label, action_id)
    menu_idx: int = 0
    info_rows: List[Tuple[str, str]] = field(default_factory=list)
    loading: bool = False


# ── Helpers ─────────────────────────────────────────────────────────────────
_SORT_MODES = ("name", "mtime", "size", "type")
_SORT_LABELS = {"name": "Nombre", "mtime": "Fecha", "size": "Tamaño", "type": "Tipo"}

_SGR_MOUSE_RE = re.compile(rb"^\x1b\[<(\d+);(\d+);(\d+)([Mm])")
_CSI_KEY_MAP = {
    b"\x1b[A": "UP",
    b"\x1b[B": "DOWN",
    b"\x1b[C": "RIGHT",
    b"\x1b[D": "LEFT",
    b"\x1bOA": "UP",
    b"\x1bOB": "DOWN",
    b"\x1bOC": "RIGHT",
    b"\x1bOD": "LEFT",
    b"\x1b[H": "HOME",
    b"\x1b[F": "END",
    b"\x1b[1~": "HOME",
    b"\x1b[4~": "END",
    b"\x1b[5~": "PGUP",
    b"\x1b[6~": "PGDN",
    b"\x1b[3~": "DELETE",
    b"\x1b[Z": "SHIFT_TAB",
}


def _quick_scan_dir_meta(path: Path) -> Tuple[bool, bool, int]:
    """Quickly check (is_git, has_tex, visible_item_count) capped for speed."""
    is_git = is_git_repo_dir(path)
    has_tex = False
    count = 0
    try:
        with os.scandir(path) as it:
            for de in it:
                name = de.name
                if name.startswith("."):
                    continue
                count += 1
                if not has_tex and name.lower().endswith((".tex", ".ltx")):
                    has_tex = True
                if count >= 500:
                    break
    except OSError:
        return (is_git, False, -1)
    return (is_git, has_tex, count)


def _list_directory(path: Path, show_hidden: bool, sort_mode: str, filter_query: str = "") -> List[DirEntry]:
    entries: List[DirEntry] = []
    q = filter_query.strip().lower()
    try:
        with os.scandir(path) as it:
            for de in it:
                name = de.name
                if not show_hidden and name.startswith("."):
                    continue
                if q and q not in name.lower():
                    continue
                p = Path(de.path)
                try:
                    is_sym = de.is_symlink()
                    is_d = de.is_dir(follow_symlinks=True)
                    st = de.stat(follow_symlinks=True)
                    sz = 0 if is_d else st.st_size
                    mt = st.st_mtime
                except OSError:
                    is_sym = False
                    is_d = False
                    sz = 0
                    mt = 0.0
                if is_d:
                    is_g, has_t, cnt = _quick_scan_dir_meta(p)
                else:
                    is_g, has_t, cnt = False, False, 0
                entries.append(
                    DirEntry(
                        path=p,
                        name=name,
                        is_dir=is_d,
                        size=sz,
                        mtime=mt,
                        is_symlink=is_sym,
                        is_git=is_g,
                        has_tex=has_t,
                        item_count=cnt,
                        tags=read_finder_tags(p),
                    )
                )
    except OSError:
        return []

    if sort_mode == "mtime":
        entries.sort(key=lambda e: (not e.is_dir, -e.mtime, e.name.lower()))
    elif sort_mode == "size":
        entries.sort(key=lambda e: (not e.is_dir, -e.size, e.name.lower()))
    elif sort_mode == "type":
        entries.sort(key=lambda e: (not e.is_dir, e.ext, e.name.lower()))
    else:
        entries.sort(key=lambda e: (not e.is_dir, e.name.lower()))
    return entries


def _build_sidebar_items() -> List[SidebarItem]:
    home = Path.home()
    items: List[SidebarItem] = []
    seen: Set[str] = set()

    def add(label: str, path: Path, section: str, icon: str) -> None:
        try:
            if not path.is_dir():
                return
            key = str(path.resolve())
        except OSError:
            return
        if key in seen:
            return
        seen.add(key)
        items.append(SidebarItem(label=label, path=path, section=section, icon=icon))

    add("Inicio", home, "Favoritos", "\uf015")
    add("Desktop", home / "Desktop", "Favoritos", "\uf108")
    add("Documents", home / "Documents", "Favoritos", "\uf07c")
    add("Downloads", home / "Downloads", "Favoritos", "\uf019")
    add("Linux", home / "Documents" / "Linux", "Favoritos", "\uf17c")
    add("Geometry", home / "Documents" / "Geometry_and_Physics", "Favoritos", "\uf1ec")

    # Recent / frequent folders from zoxide (matches quick-folders.widget)
    zoxide = "/opt/homebrew/bin/zoxide" if Path("/opt/homebrew/bin/zoxide").exists() else shutil.which("zoxide")
    if zoxide:
        try:
            proc = subprocess.run(
                [zoxide, "query", "-l"],
                capture_output=True, text=True, timeout=1.5, check=False,
            )
            if proc.returncode == 0:
                added = 0
                for ln in proc.stdout.splitlines():
                    p = Path(ln.strip())
                    if not p.name or p.name.startswith("."):
                        continue
                    prev_len = len(items)
                    add(p.name, p, "Recientes", "\uf07b")
                    if len(items) > prev_len:
                        added += 1
                    if added >= 5:
                        break
        except (OSError, subprocess.SubprocessError):
            pass

    for idx, it in enumerate(items[:9], start=1):
        it.shortcut = idx
    return items


def _get_cell_pixel_size(cols: int, rows: int) -> Tuple[float, float]:
    """Query terminal pixel dimensions via TIOCGWINSZ to preserve image aspect ratio."""
    try:
        packed = fcntl.ioctl(sys.stdout.fileno(), termios.TIOCGWINSZ, b"\x00" * 8)
        ws_row, ws_col, ws_xpixel, ws_ypixel = struct.unpack("HHHH", packed)
        if ws_xpixel > 0 and ws_ypixel > 0 and ws_col > 0 and ws_row > 0:
            return (ws_xpixel / ws_col, ws_ypixel / ws_row)
    except (OSError, ValueError):
        pass
    # Sensible default for JetBrainsMono 15pt on Retina scaled
    return (18.0, 38.0)


def _unique_dest(dest: Path) -> Path:
    if not dest.exists():
        return dest
    stem = dest.stem if not dest.is_dir() else dest.name
    suffix = "" if dest.is_dir() else dest.suffix
    for i in range(1, 100):
        cand = dest.parent / f"{stem}_copia{'' if i == 1 else i}{suffix}"
        if not cand.exists():
            return cand
    return dest.parent / f"{stem}_{int(time.time())}{suffix}"


# ── Main Application ────────────────────────────────────────────────────────
class SequoiaFinder:
    def __init__(self, start_path: Path, cwd_file: Optional[Path] = None, headless: bool = False) -> None:
        self.cwd: Path = start_path
        self.cwd_file = cwd_file
        self.headless = headless

        self.view_mode: str = "cards"  # "cards" | "columns"
        self.show_sidebar: bool = True
        self.show_preview: bool = True
        self.show_hidden: bool = False
        self.sort_mode: str = "name"
        self.filter_query: str = ""
        self.filter_active: bool = False

        self.sidebar: List[SidebarItem] = _build_sidebar_items()
        self.entries: List[DirEntry] = []
        self.parent_entries: List[DirEntry] = []
        self.selected_idx: int = 0
        self.scroll_row: int = 0
        self.parent_scroll: int = 0
        self.selected_paths: Set[Path] = set()

        self.clipboard_paths: List[Path] = []
        self.clipboard_cut: bool = False

        self.pdf_page: int = 1
        self.tex_preview_mode: str = "pdf"  # "pdf" | "source"
        self.watch_tex_path: Optional[Path] = None
        self._watch_mtime_ns: int = 0
        self.last_latex_results: Dict[Path, LatexResult] = {}
        self._compiling_tex: Set[Path] = set()

        self.preview = PreviewState()
        self.modal: Optional[ModalState] = None
        self.status_msg: str = ""
        self.status_color: str = FG_MUTED
        self.status_until: float = 0.0
        self.busy_msg: str = ""

        self.running: bool = True
        self.dirty_render: bool = True
        self._kitty_has_image: bool = False
        self._last_image_box: Optional[Tuple[int, int, int, int, Path]] = None
        self._click_regions: List[ClickRegion] = []
        self._last_click: Tuple[float, str, int] = (0.0, "", -1)
        self._grid_cols: int = 1
        self._last_preview_key: Tuple = ()

        self._lock = threading.Lock()
        self._wake_r: int = -1
        self._wake_w: int = -1
        if not headless:
            self._wake_r, self._wake_w = os.pipe()
            os.set_blocking(self._wake_r, False)
            os.set_blocking(self._wake_w, False)

        self.git_cache = GitCache(on_update=self._request_redraw)
        self._pool = ThreadPoolExecutor(max_workers=3, thread_name_prefix="sfinder-work")

        self.reload_dir(keep_selection=None)

    # ── Notifications / wakeup ──────────────────────────────────────────────
    def _request_redraw(self) -> None:
        self.dirty_render = True
        if self._wake_w >= 0:
            try:
                os.write(self._wake_w, b"1")
            except OSError:
                pass

    def _set_status(self, msg: str, color: str = FG_PRIMARY, duration: float = 4.0) -> None:
        self.status_msg = msg
        self.status_color = color
        self.status_until = time.monotonic() + duration
        self._request_redraw()

    # ── Directory management ────────────────────────────────────────────────
    def reload_dir(self, keep_selection: Optional[Path] = None) -> None:
        self.entries = _list_directory(self.cwd, self.show_hidden, self.sort_mode, self.filter_query)
        parent = self.cwd.parent
        if parent != self.cwd:
            self.parent_entries = _list_directory(parent, self.show_hidden, "name", "")
        else:
            self.parent_entries = []

        if keep_selection is not None:
            for idx, e in enumerate(self.entries):
                if e.path == keep_selection:
                    self.selected_idx = idx
                    break
            else:
                self.selected_idx = min(self.selected_idx, max(0, len(self.entries) - 1))
        else:
            self.selected_idx = min(self.selected_idx, max(0, len(self.entries) - 1))

        self.pdf_page = 1
        self._last_preview_key = ()
        # Prime async Git cache for enclosing repo and visible Git subdirectories
        enc = find_enclosing_repo(self.cwd)
        if enc is not None:
            self.git_cache.get(enc, include_details=False)
        for e in self.entries[:40]:
            if e.is_dir and e.is_git:
                self.git_cache.get(e.path, include_details=False)
        self._schedule_preview()
        self.dirty_render = True

    def navigate_to(self, path: Path, select_path: Optional[Path] = None) -> None:
        try:
            target = path.resolve()
            if not target.is_dir():
                return
        except OSError:
            self._set_status(f"No se puede abrir: {path.name}", ACCENT_ERR)
            return
        self.cwd = target
        self.filter_query = ""
        self.filter_active = False
        self.selected_idx = 0
        self.scroll_row = 0
        self.reload_dir(keep_selection=select_path)

    def current_entry(self) -> Optional[DirEntry]:
        if 0 <= self.selected_idx < len(self.entries):
            return self.entries[self.selected_idx]
        return None

    def target_git_repo(self) -> Optional[Path]:
        entry = self.current_entry()
        if entry is not None and entry.is_dir and entry.is_git:
            return entry.path
        return find_enclosing_repo(self.cwd)

    # ── Async preview pipeline ──────────────────────────────────────────────
    def _preview_key_for(self, entry: Optional[DirEntry]) -> Tuple:
        if entry is None:
            return ("empty", self.cwd)
        try:
            mtime = entry.path.stat().st_mtime_ns
        except OSError:
            mtime = 0
        if entry.is_dir:
            g = self.git_cache.get(entry.path, include_details=True) if entry.is_git else None
            g_stamp = g.fetched_at if g else 0.0
            return ("dir", entry.path, mtime, g_stamp, self.show_hidden)
        if entry.ext in PDF_EXTS:
            return ("pdf", entry.path, mtime, self.pdf_page)
        if entry.ext in TEX_EXTS:
            sp = sibling_pdf(entry.path)
            sp_mtime = 0
            try:
                if sp.is_file():
                    sp_mtime = sp.stat().st_mtime_ns
            except OSError:
                pass
            lr = self.last_latex_results.get(entry.path)
            lr_tag = (lr.ok, lr.elapsed, len(lr.errors)) if lr else None
            return ("tex", entry.path, mtime, self.tex_preview_mode, self.pdf_page, sp_mtime, lr_tag)
        if entry.ext in IMG_EXTS:
            return ("img", entry.path, mtime)
        return ("text", entry.path, mtime)

    def _schedule_preview(self) -> None:
        if self.headless:
            return
        entry = self.current_entry()
        key = self._preview_key_for(entry)
        if key == self._last_preview_key:
            return
        self._last_preview_key = key

        if entry is None:
            self.preview = PreviewState(key=key, lines=[f"{fg(FG_MUTED)}(Carpeta vacía){RESET}"])
            return

        # Fast synchronous path for directories so switching folders feels instant
        if entry.is_dir:
            g = self.git_cache.get(entry.path, include_details=True) if entry.is_git else None
            lines = build_dir_preview(entry.path, g, self.show_hidden)
            self.preview = PreviewState(key=key, lines=lines)
            return

        self.preview = PreviewState(
            key=key,
            lines=[f"{fg(FG_FAINT)}Cargando vista previa…{RESET}"],
            is_pdf=entry.ext in PDF_EXTS,
            is_tex=entry.ext in TEX_EXTS,
            loading=True,
        )
        self._pool.submit(self._build_preview_worker, entry, key)

    def _build_preview_worker(self, entry: DirEntry, key: Tuple) -> None:
        state = PreviewState(key=key, is_pdf=entry.ext in PDF_EXTS, is_tex=entry.ext in TEX_EXTS)
        try:
            if entry.ext in PDF_EXTS:
                pages = get_pdf_page_count(entry.path)
                pg = max(1, min(self.pdf_page, pages))
                state.pdf_pages = pages
                state.pdf_page = pg
                if in_kitty():
                    state.image_path = render_pdf_page(entry.path, pg)
                if state.image_path is None:
                    state.lines = [
                        f"{fg(FG_SECONDARY)}PDF · {pages} página(s) · {format_size(entry.size)}{RESET}",
                        "",
                        f"{fg(FG_MUTED)}Abre en Skim con Enter o o{RESET}",
                        f"{fg(FG_MUTED)}Quick Look con Espacio{RESET}",
                    ]
            elif entry.ext in TEX_EXTS:
                lr = self.last_latex_results.get(entry.path)
                sp = sibling_pdf(entry.path)
                has_pdf = sp.is_file()
                if lr is not None and not lr.ok:
                    state.lines = [
                        f"{BOLD}{fg(ACCENT_ERR)}Error al compilar LaTeX ({lr.elapsed:.1f}s){RESET}",
                        "",
                    ]
                    for err in (lr.errors or lr.log_tail)[:24]:
                        state.lines.append(f"{fg(ACCENT_ERR if err.startswith('!') or ':' in err else FG_SECONDARY)}{err}{RESET}")
                    state.lines.append("")
                    state.lines.append(f"{fg(FG_FAINT)}e: editar en Neovim · l: recompilar · Tab: ver fuente{RESET}")
                elif self.tex_preview_mode == "pdf" and has_pdf:
                    pages = get_pdf_page_count(sp)
                    pg = max(1, min(self.pdf_page, pages))
                    state.pdf_pages = pages
                    state.pdf_page = pg
                    state.is_pdf = True
                    if in_kitty():
                        state.image_path = render_pdf_page(sp, pg)
                    if state.image_path is None:
                        state.lines = [
                            f"{fg(ACCENT_CLEAN)}PDF compilado · {pages} pág.{RESET}",
                            f"{fg(FG_MUTED)}Tab: ver código .tex · Enter: Neovim{RESET}",
                        ]
                else:
                    lines, is_bin = read_text_preview(entry.path, max_lines=140)
                    state.lines = lines
                    state.is_binary = is_bin
            elif entry.ext in IMG_EXTS:
                if in_kitty():
                    state.image_path = render_image_png(entry.path)
                if state.image_path is None:
                    state.lines = [
                        f"{fg(FG_SECONDARY)}Imagen · {format_size(entry.size)}{RESET}",
                        "",
                        f"{fg(FG_MUTED)}Vista previa gráfica disponible en Kitty.{RESET}",
                        f"{fg(FG_MUTED)}Espacio: Quick Look · Enter: abrir{RESET}",
                    ]
            else:
                lines, is_bin = read_text_preview(entry.path, max_lines=140)
                state.is_binary = is_bin
                if is_bin:
                    state.lines = [
                        f"{fg(FG_MUTED)}Archivo binario{RESET}",
                        "",
                        f"{fg(FG_SECONDARY)}Tamaño: {format_size(entry.size)}{RESET}",
                        f"{fg(FG_SECONDARY)}Modificado: {format_mtime(entry.mtime)}{RESET}",
                        "",
                        f"{fg(FG_FAINT)}Enter: abrir · Espacio: Quick Look{RESET}",
                    ]
                else:
                    state.lines = lines
        except Exception as exc:
            state.lines = [f"{fg(ACCENT_ERR)}Error en vista previa: {exc}{RESET}"]

        with self._lock:
            if key == self._last_preview_key:
                self.preview = state
                if state.is_pdf and state.pdf_page != self.pdf_page:
                    self.pdf_page = state.pdf_page
        self._request_redraw()

    # ── LaTeX Live Compile & Watch ──────────────────────────────────────────
    def trigger_latex_compile(self, tex_path: Optional[Path] = None) -> None:
        if tex_path is None:
            entry = self.current_entry()
            if entry is None or entry.ext not in TEX_EXTS:
                self._set_status("Selecciona un archivo .tex para compilar", ACCENT_DIRTY)
                return
            tex_path = entry.path
        if tex_path in self._compiling_tex:
            return
        self._compiling_tex.add(tex_path)
        self.busy_msg = f"Compilando {tex_path.name}…"
        self._request_redraw()

        def worker() -> None:
            res = compile_latex(tex_path)
            with self._lock:
                self._compiling_tex.discard(tex_path)
                self.last_latex_results[tex_path] = res
                self.busy_msg = ""
            if res.ok:
                self.tex_preview_mode = "pdf"
                self._set_status(f"✓ PDF compilado: {tex_path.stem}.pdf ({res.elapsed:.1f}s)", ACCENT_CLEAN, 5.0)
            else:
                first_err = res.errors[0] if res.errors else "revisa el panel derecho"
                self._set_status(f"✗ Error LaTeX: {first_err[:48]}", ACCENT_ERR, 6.0)
            self.reload_dir(keep_selection=tex_path)

        self._pool.submit(worker)

    def toggle_latex_watch(self) -> None:
        entry = self.current_entry()
        if self.watch_tex_path is not None and (entry is None or entry.path == self.watch_tex_path):
            name = self.watch_tex_path.name
            self.watch_tex_path = None
            self._set_status(f"Live Watch desactivado ({name})", FG_MUTED)
            return
        if entry is None or entry.ext not in TEX_EXTS:
            self._set_status("Selecciona un archivo .tex para Live Watch", ACCENT_DIRTY)
            return
        self.watch_tex_path = entry.path
        try:
            self._watch_mtime_ns = entry.path.stat().st_mtime_ns
        except OSError:
            self._watch_mtime_ns = 0
        self._set_status(f"⟳ Live Watch activo: {entry.name} (auto-compila al guardar)", ACCENT_AHEAD, 5.0)
        self.trigger_latex_compile(entry.path)

    def _poll_latex_watch(self) -> None:
        wp = self.watch_tex_path
        if wp is None or wp in self._compiling_tex:
            return
        try:
            mt = wp.stat().st_mtime_ns
        except OSError:
            return
        if mt > self._watch_mtime_ns:
            self._watch_mtime_ns = mt
            self.trigger_latex_compile(wp)

    # ── Git actions ─────────────────────────────────────────────────────────
    def open_git_push_modal(self) -> None:
        repo = self.target_git_repo()
        if repo is None:
            self._set_status("La carpeta seleccionada no es un repositorio Git", ACCENT_DIRTY)
            return
        self.busy_msg = f"Consultando Git en {repo.name}…"
        self._request_redraw()

        def worker() -> None:
            from .git_ops import inspect_repo

            info = inspect_repo(repo, include_details=True)
            self.busy_msg = ""
            if info is None:
                self._set_status("No se pudo leer el estado de Git", ACCENT_ERR)
                return
            if info.dirty == 0 and info.ahead == 0:
                self._set_status(f"✓ {repo.name} ({info.branch}) ya está al día", ACCENT_CLEAN)
                return
            if info.dirty == 0 and info.ahead > 0:
                self.modal = ModalState(
                    kind="git_push",
                    title=f"Git Push · {repo.name}",
                    repo_path=info.root,
                    git_info=info,
                    prompt_only=True,
                )
            else:
                self.modal = ModalState(
                    kind="git_push",
                    title=f"Git Commit & Push · {repo.name}",
                    repo_path=info.root,
                    git_info=info,
                    prompt_only=False,
                )
            self._request_redraw()

        self._pool.submit(worker)

    def _execute_git_push(self, repo_path: Path, message: str) -> None:
        self.modal = None
        self.busy_msg = f"Subiendo cambios en {repo_path.name}…"
        self._request_redraw()

        def worker() -> None:
            ok, msg = commit_and_push(repo_path, message, stage_all=True)
            self.busy_msg = ""
            self.git_cache.invalidate(repo_path)
            self._set_status(msg, ACCENT_CLEAN if ok else ACCENT_ERR, 5.5)
            self.reload_dir(keep_selection=self.current_entry().path if self.current_entry() else None)

        self._pool.submit(worker)

    def trigger_git_pull(self) -> None:
        repo = self.target_git_repo()
        if repo is None:
            self._set_status("No hay repositorio Git aquí", ACCENT_DIRTY)
            return
        self.busy_msg = f"Haciendo pull en {repo.name}…"
        self._request_redraw()

        def worker() -> None:
            ok, msg = pull_repo(repo)
            self.busy_msg = ""
            self.git_cache.invalidate(repo)
            self._set_status(msg, ACCENT_CLEAN if ok else ACCENT_ERR, 5.0)
            self.reload_dir(keep_selection=self.current_entry().path if self.current_entry() else None)

        self._pool.submit(worker)

    # ── External app / TUI handoff ──────────────────────────────────────────
    def _run_external_tui(self, cmd: List[str], cwd: Optional[Path] = None) -> None:
        if self.headless:
            return
        fd = sys.stdin.fileno()
        old_attrs = termios.tcgetattr(fd)
        try:
            sys.stdout.write(kitty_clear_seq() + "\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l")
            sys.stdout.flush()
            self._kitty_has_image = False
            termios.tcsetattr(fd, termios.TCSADRAIN, old_attrs)
            subprocess.run(cmd, cwd=str(cwd or self.cwd), check=False)
        finally:
            tty.setraw(fd)
            sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h")
            sys.stdout.flush()
            self.git_cache.invalidate()
            self._last_preview_key = ()
            self.dirty_render = True

    def _open_entry(self, entry: DirEntry) -> None:
        if entry.is_dir:
            self.navigate_to(entry.path)
            return
        if entry.ext in PDF_EXTS:
            subprocess.Popen(["open", "-a", "Skim", str(entry.path)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            self._set_status(f"Abriendo {entry.name} en Skim", FG_SECONDARY, 2.5)
            return
        if entry.ext in TEX_EXTS or entry.ext in (
            ".py", ".lua", ".js", ".mjs", ".cjs", ".jsx", ".ts", ".tsx", ".md", ".markdown",
            ".txt", ".json", ".toml", ".yaml", ".yml", ".ini", ".conf", ".cfg", ".sh", ".bash",
            ".zsh", ".c", ".h", ".cpp", ".hpp", ".rs", ".go", ".swift", ".html", ".css", ".scss",
            ".typ", ".bib", ".cls", ".sty", ".sql", ".xml", ".env",
        ) or entry.name.lower() in ("makefile", "dockerfile", "readme", "license"):
            nvim = shutil.which("nvim") or "/opt/homebrew/bin/nvim"
            self._run_external_tui([nvim, str(entry.path)], cwd=entry.path.parent)
            # If user edited a .tex file, check freshness / recompile if watch is on
            self.reload_dir(keep_selection=entry.path)
            if entry.ext in TEX_EXTS and self.watch_tex_path == entry.path:
                self._poll_latex_watch()
            return
        subprocess.Popen(["open", str(entry.path)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self._set_status(f"Abriendo {entry.name}", FG_SECONDARY, 2.5)

    def _open_in_nvim(self) -> None:
        entry = self.current_entry()
        target = entry.path if entry else self.cwd
        cwd = target if target.is_dir() else target.parent
        nvim = shutil.which("nvim") or "/opt/homebrew/bin/nvim"
        self._run_external_tui([nvim, str(target)], cwd=cwd)
        self.reload_dir(keep_selection=entry.path if entry else None)

    def _open_lazygit(self) -> None:
        repo = self.target_git_repo()
        if repo is None:
            self._set_status("No hay repositorio Git en esta carpeta", ACCENT_DIRTY)
            return
        lg = shutil.which("lazygit") or "/opt/homebrew/bin/lazygit"
        self._run_external_tui([lg, "-p", str(repo)], cwd=repo)
        self.git_cache.invalidate(repo)
        self.reload_dir(keep_selection=self.current_entry().path if self.current_entry() else None)

    def _fuzzy_find_file(self) -> None:
        fd_bin = shutil.which("fd")
        fzf_bin = shutil.which("fzf")
        if not fzf_bin:
            self._set_status("fzf no está instalado", ACCENT_ERR)
            return
        if fd_bin:
            list_cmd = f"{fd_bin} --color=never --max-depth 5 . {shlex_quote(str(self.cwd))}"
        else:
            list_cmd = f"find {shlex_quote(str(self.cwd))} -maxdepth 4 -not -path '*/.git/*'"
        cmd = ["/bin/zsh", "-lc", f"{list_cmd} | {fzf_bin} --height=100% --reverse --prompt='Buscar > '"]
        fd_in = sys.stdin.fileno()
        old_attrs = termios.tcgetattr(fd_in)
        picked = ""
        try:
            sys.stdout.write(kitty_clear_seq() + "\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l")
            sys.stdout.flush()
            self._kitty_has_image = False
            termios.tcsetattr(fd_in, termios.TCSADRAIN, old_attrs)
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            if proc.returncode == 0:
                picked = proc.stdout.strip()
        finally:
            tty.setraw(fd_in)
            sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h")
            sys.stdout.flush()
            self.dirty_render = True
        if picked:
            p = Path(picked)
            if p.is_dir():
                self.navigate_to(p)
            elif p.exists():
                self.navigate_to(p.parent, select_path=p)

    def _fuzzy_zoxide(self) -> None:
        zoxide = shutil.which("zoxide") or "/opt/homebrew/bin/zoxide"
        fzf_bin = shutil.which("fzf")
        if not Path(zoxide).exists() and not shutil.which("zoxide"):
            self._set_status("zoxide no está instalado", ACCENT_ERR)
            return
        if not fzf_bin:
            self._set_status("fzf no está instalado", ACCENT_ERR)
            return
        cmd = ["/bin/zsh", "-lc", f"{zoxide} query -l | {fzf_bin} --height=100% --reverse --prompt='Ir a > '"]
        fd_in = sys.stdin.fileno()
        old_attrs = termios.tcgetattr(fd_in)
        picked = ""
        try:
            sys.stdout.write(kitty_clear_seq() + "\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l")
            sys.stdout.flush()
            self._kitty_has_image = False
            termios.tcsetattr(fd_in, termios.TCSADRAIN, old_attrs)
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            if proc.returncode == 0:
                picked = proc.stdout.strip()
        finally:
            tty.setraw(fd_in)
            sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h")
            sys.stdout.flush()
            self.dirty_render = True
        if picked:
            p = Path(picked)
            if p.is_dir():
                self.navigate_to(p)

    # ── File CRUD operations ────────────────────────────────────────────────
    def _create_item(self, name: str) -> None:
        raw = name.strip()
        if not raw:
            return
        is_dir = raw.endswith("/")
        clean = raw.rstrip("/")
        if not clean:
            return
        target = self.cwd / clean
        try:
            if is_dir:
                target.mkdir(parents=True, exist_ok=True)
                self._set_status(f"✓ Carpeta creada: {clean}/", ACCENT_CLEAN)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                target.touch(exist_ok=True)
                self._set_status(f"✓ Archivo creado: {clean}", ACCENT_CLEAN)
            self.reload_dir(keep_selection=target)
        except OSError as exc:
            self._set_status(f"Error al crear: {exc}", ACCENT_ERR)

    def _rename_item(self, target: Path, new_name: str) -> None:
        clean = new_name.strip()
        if not clean or clean == target.name:
            return
        dest = target.parent / clean
        if dest.exists():
            self._set_status(f"Ya existe '{clean}'", ACCENT_DIRTY)
            return
        try:
            target.rename(dest)
            self._set_status(f"✓ Renombrado a {clean}", ACCENT_CLEAN)
            self.reload_dir(keep_selection=dest)
        except OSError as exc:
            self._set_status(f"Error al renombrar: {exc}", ACCENT_ERR)

    def _trash_items(self, targets: List[Path]) -> None:
        if not targets:
            return
        ok_count = 0
        for t in targets:
            try:
                proc = subprocess.run(["/usr/bin/trash", str(t)], capture_output=True, text=True, timeout=10, check=False)
                if proc.returncode == 0:
                    ok_count += 1
                    self.selected_paths.discard(t)
            except (OSError, subprocess.SubprocessError):
                pass
        if ok_count == len(targets):
            label = targets[0].name if ok_count == 1 else f"{ok_count} elementos"
            self._set_status(f"✓ Enviado a Papelera: {label}", ACCENT_CLEAN)
        else:
            self._set_status(f"Solo se movieron {ok_count}/{len(targets)} a Papelera", ACCENT_DIRTY)
        self.reload_dir()

    def _active_targets(self) -> List[Path]:
        if self.selected_paths:
            return sorted(self.selected_paths)
        entry = self.current_entry()
        return [entry.path] if entry is not None else []

    def _do_airdrop(self) -> None:
        targets = self._active_targets()
        if not targets:
            self._set_status("Nada seleccionado", FG_MUTED)
            return
        ok, msg = share_airdrop(targets)
        self._set_status(msg, ACCENT_AHEAD if ok else ACCENT_ERR, 4.0)

    def _do_share_menu(self) -> None:
        targets = self._active_targets()
        if not targets:
            self._set_status("Nada seleccionado", FG_MUTED)
            return
        ok, msg = share_menu(targets)
        self._set_status(msg, ACCENT_AHEAD if ok else ACCENT_ERR, 3.5)

    def _do_copy_macos_files(self) -> None:
        targets = self._active_targets()
        if not targets:
            self._set_status("Nada seleccionado", FG_MUTED)
            return
        ok, msg = copy_files_to_macos_clipboard(targets)
        self._set_status(msg, ACCENT_CLEAN if ok else ACCENT_ERR, 3.5)

    def _do_duplicate(self) -> None:
        targets = self._active_targets()
        if not targets:
            return
        ok, msg, last = duplicate_items(targets)
        self._set_status(msg, ACCENT_CLEAN if ok else ACCENT_ERR, 3.5)
        self.reload_dir(keep_selection=last)

    def _do_compress_or_extract(self) -> None:
        targets = self._active_targets()
        if not targets:
            return
        extracting = len(targets) == 1 and targets[0].is_file() and is_archive(targets[0])
        self.busy_msg = f"Descomprimiendo {targets[0].name}…" if extracting else "Comprimiendo en .zip…"
        self._request_redraw()

        def worker() -> None:
            ok, msg, result_path = compress_or_extract(targets, self.cwd)
            self.busy_msg = ""
            self._set_status(msg, ACCENT_CLEAN if ok else ACCENT_ERR, 4.5)
            self.reload_dir(keep_selection=result_path)

        self._pool.submit(worker)

    def _do_create_alias(self) -> None:
        entry = self.current_entry()
        if entry is None:
            return
        ok, msg, dest = create_symlink(entry.path)
        self._set_status(msg, ACCENT_CLEAN if ok else ACCENT_ERR, 3.5)
        self.reload_dir(keep_selection=dest)

    def open_open_with_modal(self) -> None:
        entry = self.current_entry()
        if entry is None:
            return
        self.modal = ModalState(
            kind="open_with",
            title=f"Abrir con · {truncate_vis(entry.name, 34)}",
            targets=[entry.path],
            menu_items=[("e", "Neovim (editor en terminal)", "__NVIM__")],
            loading=True,
        )
        self._request_redraw()

        def worker() -> None:
            apps = list_open_with_apps(entry.path)
            items: List[Tuple[str, str, str]] = [("e", "Neovim (terminal)", "__NVIM__")]
            for app_d in apps[:12]:
                nm = str(app_d.get("name", ""))
                ap = str(app_d.get("path", ""))
                if app_d.get("default"):
                    nm += " (predet.)"
                items.append((" ", nm, f"APP:{ap}"))
            items.append(("O", "Mostrar en Finder clásico", "__REVEAL__"))
            if self.modal is not None and self.modal.kind == "open_with" and self.modal.targets == [entry.path]:
                self.modal.menu_items = items
                self.modal.loading = False
                self._request_redraw()

        self._pool.submit(worker)

    def open_tags_modal(self) -> None:
        targets = self._active_targets()
        if not targets:
            return
        label = targets[0].name if len(targets) == 1 else f"{len(targets)} elementos"
        self.modal = ModalState(
            kind="tags",
            title=f"Etiquetas · {truncate_vis(label, 34)}",
            targets=targets,
            menu_idx=0,
        )
        self._request_redraw()

    def open_info_modal(self) -> None:
        entry = self.current_entry()
        if entry is None:
            return
        rows = get_item_info(entry.path, compute_dir_size=False)
        self.modal = ModalState(
            kind="info",
            title=f"Información · {truncate_vis(entry.name, 32)}",
            targets=[entry.path],
            info_rows=rows,
            loading=entry.is_dir,
        )
        self._request_redraw()
        if entry.is_dir:
            def worker() -> None:
                full_rows = get_item_info(entry.path, compute_dir_size=True)
                if self.modal is not None and self.modal.kind == "info" and self.modal.targets == [entry.path]:
                    self.modal.info_rows = full_rows
                    self.modal.loading = False
                    self._request_redraw()

            self._pool.submit(worker)

    def open_actions_menu(self) -> None:
        entry = self.current_entry()
        targets = self._active_targets()
        if not targets:
            return
        is_single_arc = len(targets) == 1 and targets[0].is_file() and is_archive(targets[0])
        zip_label = "Descomprimir aquí" if is_single_arc else "Comprimir en .zip"
        items: List[Tuple[str, str, str]] = [
            ("↵", "Abrir", "open"),
            ("w", "Abrir con…", "open_with"),
            ("e", "Abrir en Neovim", "nvim"),
            ("␣", "Vista rápida (Quick Look)", "ql"),
            ("A", "Compartir por AirDrop…", "airdrop"),
            ("S", "Compartir… (macOS)", "share"),
            ("i", "Obtener información", "info"),
            ("T", "Etiquetas de color…", "tags"),
            ("C", "Copiar archivo (Cmd+V macOS)", "copy_macos"),
            ("r", "Renombrar", "rename"),
            ("Z", zip_label, "zip"),
            ("D", "Duplicar", "duplicate"),
            ("K", "Crear alias (symlink)", "alias"),
            ("d", "Mover a la Papelera", "trash"),
            ("O", "Mostrar en Finder clásico", "reveal"),
        ]
        if self.target_git_repo() is not None:
            items.insert(6, ("P", "Git Commit & Push…", "git_push"))
        if entry is not None and entry.ext in TEX_EXTS:
            items.insert(3, ("l", "Compilar LaTeX ahora", "latex"))
        label = entry.name if len(targets) == 1 and entry is not None else f"{len(targets)} elementos"
        self.modal = ModalState(
            kind="actions",
            title=truncate_vis(label, 48),
            targets=targets,
            menu_items=items,
            menu_idx=0,
        )
        self._request_redraw()

    def _run_action_id(self, action_id: str) -> None:
        entry = self.current_entry()
        self.modal = None
        if action_id == "open" and entry is not None:
            self._open_entry(entry)
        elif action_id == "open_with":
            self.open_open_with_modal()
        elif action_id == "nvim":
            self._open_in_nvim()
        elif action_id == "ql" and entry is not None:
            subprocess.Popen(["/usr/bin/qlmanage", "-p", str(entry.path)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        elif action_id == "airdrop":
            self._do_airdrop()
        elif action_id == "share":
            self._do_share_menu()
        elif action_id == "info":
            self.open_info_modal()
        elif action_id == "tags":
            self.open_tags_modal()
        elif action_id == "copy_macos":
            self._do_copy_macos_files()
        elif action_id == "rename" and entry is not None:
            self.modal = ModalState(kind="rename", title="Renombrar elemento", input_text=entry.name, cursor=len(entry.name), targets=[entry.path])
            self._request_redraw()
        elif action_id == "zip":
            self._do_compress_or_extract()
        elif action_id == "duplicate":
            self._do_duplicate()
        elif action_id == "alias":
            self._do_create_alias()
        elif action_id == "trash":
            targets = self._active_targets()
            if targets:
                self.modal = ModalState(kind="trash", title="Mover a la Papelera", targets=targets)
                self._request_redraw()
        elif action_id == "reveal":
            target = entry.path if entry else self.cwd
            subprocess.Popen(["open", "-R", str(target)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        elif action_id == "git_push":
            self.open_git_push_modal()
        elif action_id == "latex" and entry is not None:
            self.trigger_latex_compile(entry.path)
        elif action_id == "__NVIM__":
            self._open_in_nvim()
        elif action_id == "__REVEAL__":
            target = entry.path if entry else self.cwd
            subprocess.Popen(["open", "-R", str(target)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        elif action_id.startswith("APP:") and entry is not None:
            open_with_app(entry.path, action_id[4:])
            self._set_status(f"Abriendo {entry.name}…", FG_SECONDARY, 2.5)

    def _paste_clipboard(self) -> None:
        if not self.clipboard_paths:
            self._set_status("Portapapeles vacío", FG_MUTED)
            return
        done = 0
        last_dest: Optional[Path] = None
        for src in self.clipboard_paths:
            if not src.exists():
                continue
            dest = self.cwd / src.name
            if self.clipboard_cut:
                if dest.exists():
                    dest = _unique_dest(dest)
                try:
                    shutil.move(str(src), str(dest))
                    done += 1
                    last_dest = dest
                except OSError:
                    pass
            else:
                dest = _unique_dest(dest)
                try:
                    if src.is_dir():
                        shutil.copytree(str(src), str(dest), symlinks=True)
                    else:
                        shutil.copy2(str(src), str(dest))
                    done += 1
                    last_dest = dest
                except OSError:
                    pass
        if self.clipboard_cut:
            self.clipboard_paths = []
            self.clipboard_cut = False
        self._set_status(f"✓ Pegado(s): {done}", ACCENT_CLEAN if done else ACCENT_ERR)
        self.reload_dir(keep_selection=last_dest)

    # ── Navigation & Input ──────────────────────────────────────────────────
    def _move_selection(self, delta: int) -> None:
        if not self.entries:
            return
        self.selected_idx = max(0, min(len(self.entries) - 1, self.selected_idx + delta))
        self.pdf_page = 1
        self._schedule_preview()
        self.dirty_render = True

    def _handle_key(self, key: str) -> None:
        # 1. Modal active
        if self.modal is not None:
            self._handle_modal_key(key)
            return

        # 2. Inline filter mode
        if self.filter_active:
            if key == "ESC":
                self.filter_active = False
                self.filter_query = ""
                self.reload_dir()
                return
            if key in ("ENTER", "DOWN"):
                self.filter_active = False
                self.dirty_render = True
                return
            if key == "BACKSPACE":
                self.filter_query = self.filter_query[:-1]
                self.reload_dir()
                return
            if len(key) == 1 and key >= " ":
                self.filter_query += key
                self.reload_dir()
                return
            return

        # 3. Normal keybindings
        if key in ("q", "CTRL_C"):
            self.running = False
            return
        if key == "ESC":
            if self.filter_query:
                self.filter_query = ""
                self.reload_dir()
            elif self.selected_paths:
                self.selected_paths.clear()
                self._set_status("Selección limpiada", FG_MUTED, 2.0)
            return
        if key in ("?",):
            self.modal = ModalState(kind="help", title="Atajos · Sequoia Finder")
            self._request_redraw()
            return
        if key in ("j", "DOWN"):
            self._move_selection(self._grid_cols if self.view_mode == "cards" else 1)
            return
        if key in ("k", "UP"):
            self._move_selection(-self._grid_cols if self.view_mode == "cards" else -1)
            return
        if key in ("l",):
            # In cards mode: move right. Note: 'l' also triggers LaTeX if on .tex!
            entry = self.current_entry()
            if entry is not None and entry.ext in TEX_EXTS:
                self.trigger_latex_compile(entry.path)
            elif self.view_mode == "cards":
                self._move_selection(1)
            elif entry is not None and entry.is_dir:
                self.navigate_to(entry.path)
            return
        if key == "RIGHT":
            if self.view_mode == "cards":
                self._move_selection(1)
            else:
                entry = self.current_entry()
                if entry is not None and entry.is_dir:
                    self.navigate_to(entry.path)
            return
        if key in ("h", "LEFT"):
            if self.view_mode == "cards":
                self._move_selection(-1)
            else:
                if self.cwd.parent != self.cwd:
                    self.navigate_to(self.cwd.parent, select_path=self.cwd)
            return
        if key in ("BACKSPACE", "-"):
            if self.cwd.parent != self.cwd:
                self.navigate_to(self.cwd.parent, select_path=self.cwd)
            return
        if key in ("ENTER",):
            entry = self.current_entry()
            if entry is not None:
                self._open_entry(entry)
            return
        if key == "g":
            self._open_lazygit()
            return
        if key == "G":
            if self.entries:
                self.selected_idx = len(self.entries) - 1
                self._schedule_preview()
                self.dirty_render = True
            return
        if key == "HOME":
            self.selected_idx = 0
            self._schedule_preview()
            self.dirty_render = True
            return
        if key == "END":
            self.selected_idx = max(0, len(self.entries) - 1)
            self._schedule_preview()
            self.dirty_render = True
            return
        if key == "PGDN":
            self._move_selection(self._grid_cols * 3 if self.view_mode == "cards" else 10)
            return
        if key == "PGUP":
            self._move_selection(-self._grid_cols * 3 if self.view_mode == "cards" else -10)
            return
        if key == "v":
            self.view_mode = "columns" if self.view_mode == "cards" else "cards"
            self.scroll_row = 0
            label = "Tarjetas" if self.view_mode == "cards" else "3 Columnas"
            self._set_status(f"Vista: {label}", FG_SECONDARY, 2.0)
            return
        if key == "b":
            self.show_sidebar = not self.show_sidebar
            self.dirty_render = True
            return
        if key == "p":
            self.show_preview = not self.show_preview
            self.dirty_render = True
            return
        if key == ".":
            self.show_hidden = not self.show_hidden
            self.reload_dir(keep_selection=self.current_entry().path if self.current_entry() else None)
            self._set_status("Ocultos: visibles" if self.show_hidden else "Ocultos: escondidos", FG_SECONDARY, 2.0)
            return
        if key == "s":
            idx = (_SORT_MODES.index(self.sort_mode) + 1) % len(_SORT_MODES)
            self.sort_mode = _SORT_MODES[idx]
            self.reload_dir(keep_selection=self.current_entry().path if self.current_entry() else None)
            self._set_status(f"Orden: {_SORT_LABELS[self.sort_mode]}", FG_SECONDARY, 2.0)
            return
        if key == "/":
            self.filter_active = True
            self.dirty_render = True
            return
        if key == "f":
            self._fuzzy_find_file()
            return
        if key == "z":
            self._fuzzy_zoxide()
            return
        if key == "e":
            self._open_in_nvim()
            return
        if key == "P":
            self.open_git_push_modal()
            return
        if key == "u":
            self.trigger_git_pull()
            return
        if key == "L":
            self.toggle_latex_watch()
            return
        if key in ("TAB",):
            entry = self.current_entry()
            if entry is not None and entry.ext in TEX_EXTS:
                self.tex_preview_mode = "source" if self.tex_preview_mode == "pdf" else "pdf"
                self._schedule_preview()
                self._set_status(
                    f"Preview LaTeX: {'PDF' if self.tex_preview_mode == 'pdf' else 'Código .tex'}",
                    ACCENT_AHEAD, 2.0,
                )
            return
        if key == "[":
            if self.pdf_page > 1:
                self.pdf_page -= 1
                self._schedule_preview()
                self.dirty_render = True
            return
        if key == "]":
            if self.pdf_page < max(1, self.preview.pdf_pages):
                self.pdf_page += 1
                self._schedule_preview()
                self.dirty_render = True
            return
        if key == "SPACE":
            entry = self.current_entry()
            if entry is not None:
                subprocess.Popen(
                    ["/usr/bin/qlmanage", "-p", str(entry.path)],
                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
                self._set_status(f"Quick Look: {entry.name}", FG_SECONDARY, 2.0)
            return
        if key == "o":
            entry = self.current_entry()
            if entry is not None:
                cmd = ["open", "-a", "Skim", str(entry.path)] if entry.ext in PDF_EXTS else ["open", str(entry.path)]
                subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                self._set_status(f"Abriendo {entry.name}", FG_SECONDARY, 2.0)
            return
        if key == "O":
            entry = self.current_entry()
            target = entry.path if entry else self.cwd
            subprocess.Popen(["open", "-R", str(target)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            self._set_status(f"Mostrando en Finder: {target.name}", FG_SECONDARY, 2.0)
            return
        if key == "Y":
            entry = self.current_entry()
            target = str(entry.path if entry else self.cwd)
            subprocess.run(["pbcopy"], input=target.encode("utf-8"), check=False)
            self._set_status("✓ Ruta copiada", ACCENT_CLEAN, 2.5)
            return
        if key == "a":
            self.open_actions_menu()
            return
        if key == "A":
            self._do_airdrop()
            return
        if key == "S":
            self._do_share_menu()
            return
        if key == "w":
            self.open_open_with_modal()
            return
        if key == "T":
            self.open_tags_modal()
            return
        if key == "i":
            self.open_info_modal()
            return
        if key == "D":
            self._do_duplicate()
            return
        if key == "Z":
            self._do_compress_or_extract()
            return
        if key == "C":
            self._do_copy_macos_files()
            return
        if key == "K":
            self._do_create_alias()
            return
        if key == "t":
            shell = os.environ.get("SHELL", "/bin/zsh")
            self._run_external_tui([shell], cwd=self.cwd)
            self.reload_dir()
            return
        if key == "n":
            self.modal = ModalState(kind="new", title="Nuevo archivo o carpeta (termina en / para carpeta)")
            self._request_redraw()
            return
        if key == "r":
            entry = self.current_entry()
            if entry is not None:
                self.modal = ModalState(
                    kind="rename",
                    title="Renombrar elemento",
                    input_text=entry.name,
                    cursor=len(entry.name),
                    targets=[entry.path],
                )
                self._request_redraw()
            return
        if key in ("d", "DELETE"):
            targets = sorted(self.selected_paths) if self.selected_paths else (
                [self.current_entry().path] if self.current_entry() else []
            )
            if targets:
                self.modal = ModalState(
                    kind="trash",
                    title="Mover a la Papelera",
                    targets=targets,
                )
                self._request_redraw()
            return
        if key == "m":
            entry = self.current_entry()
            if entry is not None:
                if entry.path in self.selected_paths:
                    self.selected_paths.remove(entry.path)
                else:
                    self.selected_paths.add(entry.path)
                self.dirty_render = True
            return
        if key == "y":
            targets = sorted(self.selected_paths) if self.selected_paths else (
                [self.current_entry().path] if self.current_entry() else []
            )
            if targets:
                self.clipboard_paths = targets
                self.clipboard_cut = False
                self._set_status(f"Copiado(s): {len(targets)}", FG_SECONDARY, 2.5)
            return
        if key == "x":
            targets = sorted(self.selected_paths) if self.selected_paths else (
                [self.current_entry().path] if self.current_entry() else []
            )
            if targets:
                self.clipboard_paths = targets
                self.clipboard_cut = True
                self._set_status(f"Cortado(s): {len(targets)}", ACCENT_DIRTY, 2.5)
            return
        if key == "c":
            self._paste_clipboard()
            return
        if key == "R":
            self.git_cache.invalidate()
            self.sidebar = _build_sidebar_items()
            self.reload_dir(keep_selection=self.current_entry().path if self.current_entry() else None)
            self._set_status("Actualizado", FG_SECONDARY, 1.5)
            return
        if key in "123456789":
            num = int(key)
            for it in self.sidebar:
                if it.shortcut == num:
                    self.navigate_to(it.path)
                    return

    def _handle_modal_key(self, key: str) -> None:
        m = self.modal
        if m is None:
            return
        if m.kind == "help":
            if key in ("ESC", "ENTER", "q", "?"):
                self.modal = None
                self._request_redraw()
            return
        if m.kind == "info":
            if key in ("ESC", "ENTER", "q", "i"):
                self.modal = None
                self._request_redraw()
            return
        if m.kind == "tags":
            if key in ("ESC", "ENTER", "q", "T"):
                self.modal = None
                self._request_redraw()
                return
            if key in ("j", "DOWN"):
                m.menu_idx = (m.menu_idx + 1) % len(FINDER_TAGS)
                self.dirty_render = True
                return
            if key in ("k", "UP"):
                m.menu_idx = (m.menu_idx - 1) % len(FINDER_TAGS)
                self.dirty_render = True
                return
            if key == "0":
                for t in m.targets:
                    write_finder_tags(t, [])
                self._set_status("Etiquetas eliminadas", FG_MUTED, 2.5)
                self.reload_dir(keep_selection=m.targets[0] if m.targets else None)
                return
            chosen = -1
            if key in "1234567":
                chosen = int(key) - 1
            elif key == "SPACE":
                chosen = m.menu_idx
            if 0 <= chosen < len(FINDER_TAGS):
                t_name, t_code, _ = FINDER_TAGS[chosen]
                added_any = False
                for t in m.targets:
                    _, added, _ = toggle_finder_tag(t, t_name, t_code)
                    added_any = added_any or added
                self._set_status(
                    f"Etiqueta '{t_name}' {'aplicada' if added_any else 'quitada'}",
                    TAG_COLOR_BY_INDEX.get(t_code, FG_PRIMARY),
                    2.5,
                )
                self.reload_dir(keep_selection=m.targets[0] if m.targets else None)
            return
        if m.kind in ("actions", "open_with"):
            if key in ("ESC", "q"):
                self.modal = None
                self._request_redraw()
                return
            if not m.menu_items:
                return
            if key in ("j", "DOWN"):
                m.menu_idx = (m.menu_idx + 1) % len(m.menu_items)
                self.dirty_render = True
                return
            if key in ("k", "UP"):
                m.menu_idx = (m.menu_idx - 1) % len(m.menu_items)
                self.dirty_render = True
                return
            if key == "ENTER":
                _, _, act_id = m.menu_items[m.menu_idx]
                self._run_action_id(act_id)
                return
            if m.kind == "actions":
                for k_hint, _, act_id in m.menu_items:
                    if key == k_hint:
                        self._run_action_id(act_id)
                        return
            return
        if key == "ESC":
            self.modal = None
            self._request_redraw()
            return
        if m.kind == "trash":
            if key in ("ENTER", "y", "Y"):
                targets = list(m.targets)
                self.modal = None
                self._trash_items(targets)
            elif key in ("n", "N"):
                self.modal = None
                self._request_redraw()
            return
        if m.kind == "git_push" and m.prompt_only:
            if key in ("ENTER", "y", "Y") and m.repo_path is not None:
                self._execute_git_push(m.repo_path, "")
            elif key in ("n", "N"):
                self.modal = None
                self._request_redraw()
            return

        # Text input modal (git_push message, new, rename)
        if key == "ENTER":
            text = m.input_text
            kind = m.kind
            repo_path = m.repo_path
            targets = list(m.targets)
            if kind == "git_push" and repo_path is not None:
                if not text.strip():
                    self._set_status("Escribe un mensaje de commit", ACCENT_DIRTY, 2.5)
                    return
                self._execute_git_push(repo_path, text)
            elif kind == "new":
                self.modal = None
                self._create_item(text)
            elif kind == "rename" and targets:
                self.modal = None
                self._rename_item(targets[0], text)
            return
        if key == "BACKSPACE":
            if m.cursor > 0:
                m.input_text = m.input_text[: m.cursor - 1] + m.input_text[m.cursor :]
                m.cursor -= 1
                self.dirty_render = True
            return
        if key == "DELETE":
            if m.cursor < len(m.input_text):
                m.input_text = m.input_text[: m.cursor] + m.input_text[m.cursor + 1 :]
                self.dirty_render = True
            return
        if key == "LEFT":
            m.cursor = max(0, m.cursor - 1)
            self.dirty_render = True
            return
        if key == "RIGHT":
            m.cursor = min(len(m.input_text), m.cursor + 1)
            self.dirty_render = True
            return
        if key == "HOME":
            m.cursor = 0
            self.dirty_render = True
            return
        if key == "END":
            m.cursor = len(m.input_text)
            self.dirty_render = True
            return
        if len(key) == 1 and key >= " ":
            m.input_text = m.input_text[: m.cursor] + key + m.input_text[m.cursor :]
            m.cursor += 1
            self.dirty_render = True

    def _handle_mouse(self, btn: int, col: int, row: int, kind: str) -> None:
        if self.modal is not None:
            return
        # Scroll wheel (64 = up, 65 = down)
        if kind == "M" and btn == 64:
            self._move_selection(-self._grid_cols if self.view_mode == "cards" else -3)
            return
        if kind == "M" and btn == 65:
            self._move_selection(self._grid_cols if self.view_mode == "cards" else 3)
            return
        if kind != "M" or btn not in (0, 2):
            return

        now = time.monotonic()
        for reg in self._click_regions:
            if reg.row <= row <= reg.row_end and reg.col_start <= col <= reg.col_end:
                if reg.kind == "sidebar":
                    if 0 <= reg.index < len(self.sidebar) and btn == 0:
                        self.navigate_to(self.sidebar[reg.index].path)
                    return
                if reg.kind == "parent":
                    if 0 <= reg.index < len(self.parent_entries) and btn == 0:
                        pe = self.parent_entries[reg.index]
                        if pe.is_dir:
                            self.navigate_to(pe.path)
                    return
                if reg.kind == "entry":
                    if 0 <= reg.index < len(self.entries):
                        self.selected_idx = reg.index
                        self.pdf_page = 1
                        self._schedule_preview()
                        self.dirty_render = True
                        if btn == 2:
                            self.open_actions_menu()
                            return
                        is_double = (
                            self._last_click[1] == "entry"
                            and self._last_click[2] == reg.index
                            and (now - self._last_click[0]) < 0.42
                        )
                        self._last_click = (now, "entry", reg.index)
                        if is_double:
                            self._open_entry(self.entries[reg.index])
                    return

    # ── Layout & Rendering ──────────────────────────────────────────────────
    def _pane_widths(self, total_w: int) -> Tuple[int, int, int]:
        sb_w = 22 if (self.show_sidebar and total_w >= 78) else 0
        pv_w = max(28, min(52, int(total_w * 0.34))) if (self.show_preview and total_w >= 64) else 0
        # Account for vertical separators
        sep_cols = (1 if sb_w else 0) + (1 if pv_w else 0)
        center_w = max(20, total_w - sb_w - pv_w - sep_cols)
        return sb_w, center_w, pv_w

    def _entry_subtitle(self, entry: DirEntry) -> Tuple[str, str]:
        if entry.is_dir:
            if entry.is_git:
                gi = self.git_cache.get(entry.path, include_details=False)
                if gi is not None:
                    return (gi.badge_text(), gi.badge_color())
                return ("git · …", FG_FAINT)
            if entry.has_tex:
                cnt = f" · {entry.item_count} elem." if entry.item_count >= 0 else ""
                return (f"TeX{cnt}", ACCENT_AHEAD)
            if entry.item_count == 0:
                return ("vacía", FG_FAINT)
            if entry.item_count > 0:
                return (f"{entry.item_count} elem.", FG_MUTED)
            return ("carpeta", FG_FAINT)

        if entry.ext in TEX_EXTS:
            if self.watch_tex_path == entry.path:
                return ("⟳ Watch", ACCENT_AHEAD)
            lr = self.last_latex_results.get(entry.path)
            if lr is not None and not lr.ok:
                return ("LaTeX · error", ACCENT_ERR)
            if not sibling_pdf(entry.path).is_file():
                return ("LaTeX · sin PDF", ACCENT_DIRTY)
            if is_pdf_stale(entry.path):
                return ("LaTeX · PDF viejo", ACCENT_DIRTY)
            return ("LaTeX · PDF ✓", ACCENT_CLEAN)

        if entry.ext in PDF_EXTS:
            return (f"PDF · {format_size(entry.size)}", ACCENT_ERR)

        ext_label = entry.ext[1:].upper() if entry.ext else "ARCH"
        return (f"{ext_label} · {format_size(entry.size)}", FG_MUTED)

    def _render_header(self, total_w: int) -> str:
        # Breadcrumb path
        crumb = shorten_home(self.cwd)
        mode_lbl = "Tarjetas" if self.view_mode == "cards" else "Columnas"
        pills = [f" {mode_lbl} "]
        enc = find_enclosing_repo(self.cwd)
        git_pill = ""
        if enc is not None:
            gi = self.git_cache.get(enc, include_details=False)
            if gi is not None:
                git_pill = f" {fg(gi.badge_color())}\uf1d3 {gi.badge_text()}{fg(FG_SECONDARY)} "
        if self.watch_tex_path is not None:
            pills.append(f"{fg(ACCENT_AHEAD)}⟳ {self.watch_tex_path.name}{fg(FG_SECONDARY)}")
        right_plain = " · ".join([p for p in pills if p])
        right_vis = display_width(right_plain) + (display_width(git_pill) + 3 if git_pill else 0)
        left_w = max(10, total_w - right_vis - 4)

        left = (
            f"{bg(BG_HEADER)}{BOLD}{fg(FG_PRIMARY)} \uf07c  {truncate_vis(crumb, left_w)}{RESET}"
            f"{bg(BG_HEADER)}"
        )
        right_parts = []
        if git_pill:
            right_parts.append(git_pill)
        right_parts.append(f"{fg(FG_MUTED)}{mode_lbl}{fg(FG_SECONDARY)}")
        if self.watch_tex_path is not None:
            right_parts.append(f"{fg(ACCENT_AHEAD)}⟳ {truncate_vis(self.watch_tex_path.name, 16)}")
        right_txt = f" {fg(FG_FAINT)}·{RESET}{bg(BG_HEADER)} ".join(right_parts) + " "
        gap = max(1, total_w - display_width(left) - display_width(right_txt))
        return f"{left}{' ' * gap}{right_txt}{RESET}"

    def _render_sidebar(self, width: int, height: int, start_row: int) -> List[str]:
        lines: List[str] = []
        last_section = ""
        row = start_row
        cwd_res = str(self.cwd.resolve()) if self.cwd.exists() else str(self.cwd)

        for idx, it in enumerate(self.sidebar):
            if len(lines) >= height:
                break
            if it.section != last_section:
                if lines:
                    lines.append(" " * width)
                    row += 1
                    if len(lines) >= height:
                        break
                hdr = f" {fg(FG_FAINT)}{it.section.upper()}{RESET}"
                lines.append(pad_vis(hdr, width))
                row += 1
                last_section = it.section
                if len(lines) >= height:
                    break

            try:
                active = str(it.path.resolve()) == cwd_res
            except OSError:
                active = False
            sc = f"{it.shortcut} " if it.shortcut else "  "
            name_w = max(4, width - 6)
            lbl = truncate_vis(it.label, name_w)
            if active:
                txt = f" {fg(FG_PRIMARY)}{BOLD}{it.icon} {lbl}{RESET}{bg(BG_SELECTED)}"
                line = f"{bg(BG_SELECTED)}{pad_vis(txt, width - 2)}{fg(FG_FAINT)}{sc}{RESET}"
            else:
                txt = f" {fg(FG_SECONDARY)}{it.icon} {fg(FG_PRIMARY)}{lbl}"
                line = f"{pad_vis(txt, width - 2)}{fg(FG_FAINT)}{sc}{RESET}"
            lines.append(line)
            self._click_regions.append(ClickRegion(row, 1, width, row, "sidebar", idx))
            row += 1

        while len(lines) < height:
            lines.append(" " * width)
        return lines[:height]

    def _render_cards_pane(self, width: int, height: int, start_row: int, start_col: int) -> List[str]:
        lines: List[str] = []
        if not self.entries:
            self._grid_cols = 1
            msg = "Sin coincidencias" if self.filter_query else "Carpeta vacía"
            pad_top = max(1, height // 2 - 1)
            for _ in range(pad_top):
                lines.append(" " * width)
            lines.append(pad_vis(f"{fg(FG_MUTED)}{msg}{RESET}", width, align="center"))
            while len(lines) < height:
                lines.append(" " * width)
            return lines[:height]

        # Compute responsive card grid geometry
        min_card_w = 22
        gap_x = 1
        usable_w = max(min_card_w, width - 2)
        cols = max(1, (usable_w + gap_x) // (min_card_w + gap_x))
        card_w = min(30, (usable_w - gap_x * (cols - 1)) // cols)
        card_h = 4
        row_stride = card_h + 1  # 1-row vertical gap
        self._grid_cols = cols

        total_rows = (len(self.entries) + cols - 1) // cols
        vis_rows = max(1, (height + 1) // row_stride)
        sel_row = self.selected_idx // cols
        if sel_row < self.scroll_row:
            self.scroll_row = sel_row
        elif sel_row >= self.scroll_row + vis_rows:
            self.scroll_row = sel_row - vis_rows + 1
        self.scroll_row = max(0, min(self.scroll_row, max(0, total_rows - vis_rows)))

        inner_w = max(6, card_w - 4)  # "│ " + content + " │"
        for gr in range(self.scroll_row, min(total_rows, self.scroll_row + vis_rows)):
            screen_row = start_row + len(lines)
            if len(lines) + card_h > height:
                break
            row_buf = [" ", " ", " ", " "]
            for gc in range(cols):
                idx = gr * cols + gc
                if gc > 0:
                    for r_i in range(4):
                        row_buf[r_i] += " " * gap_x
                if idx >= len(self.entries):
                    for r_i in range(4):
                        row_buf[r_i] += " " * card_w
                    continue

                entry = self.entries[idx]
                selected = idx == self.selected_idx
                marked = entry.path in self.selected_paths
                bcol = BORDER_ACTIVE if selected else BORDER_SUBTLE
                fill = bg(BG_SELECTED if selected else BG_CARD)
                t_fg = fg(FG_PRIMARY)
                glyph, gcol = icon_for_entry(entry.path, entry.is_dir, entry.is_git, entry.has_tex)
                sub_text, sub_col = self._entry_subtitle(entry)

                top_marks = ""
                top_marks_w = 0
                if entry.tags:
                    for _, t_code in entry.tags[:3]:
                        c_hex = TAG_COLOR_BY_INDEX.get(t_code, FG_FAINT)
                        top_marks += f"{fg(c_hex)}●"
                        top_marks_w += 1
                if marked:
                    top_marks += f"{fg(ACCENT_AHEAD)}◆"
                    top_marks_w += 1
                top_mid = "─" * max(0, card_w - 2 - top_marks_w)
                top = f"{fill}{fg(bcol)}╭{top_mid}{top_marks}{fg(bcol)}╮{RESET}"

                # Line 1: Nerd Font icon + space + name
                title_max = max(2, inner_w - 2)
                name_disp = truncate_vis(entry.name, title_max)
                title_raw = f"{glyph} {name_disp}"
                title_pad = max(0, inner_w - display_width(title_raw))
                l1_body = (
                    f"{fg(gcol)}{glyph}{RESET}{fill} "
                    f"{BOLD if selected else ''}{t_fg}{name_disp}{RESET}{fill}"
                    f"{' ' * title_pad}"
                )
                mid1 = f"{fill}{fg(bcol)}│{RESET}{fill} {l1_body} {fg(bcol)}│{RESET}"

                # Line 2: Git badge / TeX status / file size
                sub_disp = truncate_vis(sub_text, inner_w)
                sub_pad = max(0, inner_w - display_width(sub_disp))
                mid2 = f"{fill}{fg(bcol)}│{RESET}{fill} {fg(sub_col)}{sub_disp}{' ' * sub_pad} {fg(bcol)}│{RESET}"

                bot = f"{fill}{fg(bcol)}╰{'─' * max(0, card_w - 2)}╯{RESET}"

                row_buf[0] += top
                row_buf[1] += mid1
                row_buf[2] += mid2
                row_buf[3] += bot

                c_start = start_col + 1 + gc * (card_w + gap_x)
                self._click_regions.append(
                    ClickRegion(screen_row, c_start, c_start + card_w - 1, screen_row + 3, "entry", idx)
                )

            for r_line in row_buf:
                lines.append(pad_vis(r_line, width))
            if len(lines) < height and gr + 1 < min(total_rows, self.scroll_row + vis_rows):
                lines.append(" " * width)

        while len(lines) < height:
            lines.append(" " * width)
        return lines[:height]

    def _render_columns_pane(self, width: int, height: int, start_row: int, start_col: int) -> List[str]:
        self._grid_cols = 1
        p_w = max(14, min(26, int(width * 0.28))) if width >= 46 else 0
        sep = 1 if p_w else 0
        c_w = max(12, width - p_w - sep)

        # Parent column
        p_lines: List[str] = []
        if p_w:
            cur_idx = -1
            for i, pe in enumerate(self.parent_entries):
                if pe.path == self.cwd:
                    cur_idx = i
                    break
            if cur_idx >= 0:
                if cur_idx < self.parent_scroll:
                    self.parent_scroll = cur_idx
                elif cur_idx >= self.parent_scroll + height:
                    self.parent_scroll = cur_idx - height + 1
            self.parent_scroll = max(0, self.parent_scroll)
            for off in range(height):
                pi = self.parent_scroll + off
                if pi >= len(self.parent_entries):
                    p_lines.append(" " * p_w)
                    continue
                pe = self.parent_entries[pi]
                glyph, gcol = icon_for_entry(pe.path, pe.is_dir, pe.is_git, pe.has_tex)
                nm = truncate_vis(pe.name, max(2, p_w - 4))
                if pi == cur_idx:
                    ln = f"{bg(BG_CARD_ALT)} {fg(gcol)}{glyph}{RESET}{bg(BG_CARD_ALT)} {BOLD}{fg(FG_PRIMARY)}{nm}{RESET}{bg(BG_CARD_ALT)}"
                    p_lines.append(pad_vis(ln, p_w) + RESET)
                else:
                    ln = f" {fg(FG_FAINT)}{glyph} {fg(FG_MUTED)}{nm}{RESET}"
                    p_lines.append(pad_vis(ln, p_w))
                self._click_regions.append(ClickRegion(start_row + off, start_col, start_col + p_w - 1, start_row + off, "parent", pi))

        # Current column
        c_lines: List[str] = []
        if not self.entries:
            msg = "Sin coincidencias" if self.filter_query else "Carpeta vacía"
            c_lines.append(pad_vis(f" {fg(FG_MUTED)}{msg}{RESET}", c_w))
        else:
            if self.selected_idx < self.scroll_row:
                self.scroll_row = self.selected_idx
            elif self.selected_idx >= self.scroll_row + height:
                self.scroll_row = self.selected_idx - height + 1
            self.scroll_row = max(0, min(self.scroll_row, max(0, len(self.entries) - height)))
            c_start = start_col + p_w + sep
            for off in range(height):
                idx = self.scroll_row + off
                if idx >= len(self.entries):
                    c_lines.append(" " * c_w)
                    continue
                e = self.entries[idx]
                selected = idx == self.selected_idx
                marked = e.path in self.selected_paths
                glyph, gcol = icon_for_entry(e.path, e.is_dir, e.is_git, e.has_tex)
                sub_text, sub_col = self._entry_subtitle(e)
                badge_w = min(18, display_width(sub_text))
                name_w = max(4, c_w - badge_w - 6)
                nm = truncate_vis(e.name, name_w)
                badge_disp = truncate_vis(sub_text, badge_w)
                mk = "◆" if marked else " "
                tag_dots = ""
                if e.tags:
                    tag_dots = "".join(
                        f"{fg(TAG_COLOR_BY_INDEX.get(tc, FG_FAINT))}●" for _, tc in e.tags[:3]
                    ) + " "
                fill = bg(BG_SELECTED) if selected else ""
                left = f"{fill}{fg(ACCENT_AHEAD)}{mk}{RESET}{fill}{fg(gcol)}{glyph}{RESET}{fill} {BOLD if selected else ''}{fg(FG_PRIMARY)}{nm}{RESET}{fill}"
                right = f"{tag_dots}{fg(sub_col)}{badge_disp} {RESET}"
                gap = max(1, c_w - display_width(left) - display_width(right))
                c_lines.append(f"{left}{fill}{' ' * gap}{right}{RESET}")
                self._click_regions.append(
                    ClickRegion(start_row + off, c_start, c_start + c_w - 1, start_row + off, "entry", idx)
                )

        while len(c_lines) < height:
            c_lines.append(" " * c_w)

        if p_w:
            out: List[str] = []
            for i in range(height):
                out.append(f"{p_lines[i]}{fg(BORDER_SUBTLE)}│{RESET}{c_lines[i]}")
            return out
        return c_lines[:height]

    def _render_preview_pane(self, width: int, height: int, start_row: int, start_col: int) -> List[str]:
        self._last_image_box = None
        lines: List[str] = []
        entry = self.current_entry()
        inner_w = max(6, width - 2)

        if entry is None:
            lines.append(pad_vis(f" {fg(FG_MUTED)}Sin selección{RESET}", width))
            while len(lines) < height:
                lines.append(" " * width)
            return lines

        glyph, gcol = icon_for_entry(entry.path, entry.is_dir, entry.is_git, entry.has_tex)
        title = f" {fg(gcol)}{glyph}{RESET} {BOLD}{fg(FG_PRIMARY)}{truncate_vis(entry.name, max(4, inner_w - 3))}{RESET}"
        lines.append(pad_vis(title, width))

        meta_parts: List[str] = []
        if entry.is_dir:
            meta_parts.append("Carpeta Git" if entry.is_git else "Carpeta")
        else:
            meta_parts.append(format_size(entry.size))
            meta_parts.append(format_mtime(entry.mtime))
        if self.preview.is_pdf and self.preview.pdf_pages >= 1:
            meta_parts.append(f"Pág {self.preview.pdf_page}/{self.preview.pdf_pages}")
        if entry.ext in TEX_EXTS:
            mode = "PDF" if self.tex_preview_mode == "pdf" else "TeX"
            meta_parts.append(f"Vista: {mode}")
        if entry.tags:
            meta_parts.append(", ".join(nm for nm, _ in entry.tags[:3]))
        meta_line = f" {fg(FG_MUTED)}{truncate_vis(' · '.join(meta_parts), inner_w)}{RESET}"
        lines.append(pad_vis(meta_line, width))
        lines.append(f" {fg(BORDER_SUBTLE)}{'─' * max(1, width - 2)}{RESET}")

        body_rows = max(1, height - len(lines))
        if self.preview.image_path is not None and in_kitty() and self.modal is None and body_rows >= 4:
            # Reserve clean blank box for Kitty Graphics Protocol PNG
            box_row = start_row + len(lines)
            box_col = start_col + 1
            hint_rows = 1 if body_rows >= 6 else 0
            img_rows = body_rows - hint_rows
            self._last_image_box = (box_row, box_col, inner_w, img_rows, self.preview.image_path)
            for _ in range(img_rows):
                lines.append(" " * width)
            if hint_rows:
                hint = "[: Ant  ]: Sig  Tab: .tex  Enter: abrir" if entry.ext in TEX_EXTS else (
                    "[: Ant  ]: Sig  Enter: Skim" if self.preview.is_pdf else "Espacio: Quick Look  Enter: abrir"
                )
                lines.append(pad_vis(f"{fg(FG_FAINT)}{hint}{RESET}", width, align="center"))
        else:
            for ln in self.preview.lines[:body_rows]:
                lines.append(" " + pad_vis(ln, inner_w) + " ")

        while len(lines) < height:
            lines.append(" " * width)
        return lines[:height]

    def _render_status_bar(self, total_w: int) -> str:
        if self.filter_active:
            left = f" {fg(ACCENT_AHEAD)}{BOLD}Filtro:{RESET}{bg(BG_HEADER)} {fg(FG_PRIMARY)}{self.filter_query}▏{RESET}{bg(BG_HEADER)}"
            right = f"{fg(FG_MUTED)}Enter: aplicar · Esc: limpiar {RESET}"
            gap = max(1, total_w - display_width(left) - display_width(right))
            return f"{bg(BG_HEADER)}{left}{' ' * gap}{right}{RESET}"

        if self.busy_msg:
            left = f" {fg(ACCENT_AHEAD)}⟳ {truncate_vis(self.busy_msg, total_w - 4)}{RESET}"
            return f"{bg(BG_HEADER)}{pad_vis(left, total_w)}{RESET}"

        if self.status_msg and time.monotonic() < self.status_until:
            left = f" {fg(self.status_color)}{truncate_vis(self.status_msg, total_w - 18)}{RESET}{bg(BG_HEADER)}"
        else:
            self.status_msg = ""
            count_lbl = f"{len(self.entries)} elem."
            if self.selected_paths:
                count_lbl += f" · {len(self.selected_paths)} sel."
            if self.filter_query:
                count_lbl += f" · /{self.filter_query}"
            left = f" {fg(FG_MUTED)}{count_lbl}{RESET}{bg(BG_HEADER)}"

        hints = "a:acciones  A:AirDrop  e:nvim  P:push  l:LaTeX  ?:ayuda  q:salir"
        if total_w < 96:
            hints = "a:menú  A:AirDrop  P:push  l:tex  ?:ayuda  q:salir"
        if total_w < 68:
            hints = "a A P l ? q"
        right = f"{fg(FG_SECONDARY)}{hints} {RESET}"
        gap = max(1, total_w - display_width(left) - display_width(right))
        return f"{bg(BG_HEADER)}{left}{' ' * gap}{right}{RESET}"

    def _overlay_modal(self, grid_lines: List[str], total_w: int, total_h: int) -> List[str]:
        m = self.modal
        if m is None:
            return grid_lines

        box_w = min(total_w - 4, 68 if m.kind == "help" else 62)
        if box_w < 26:
            return grid_lines
        inner_w = box_w - 4
        body: List[str] = []

        if m.kind == "help":
            rows = [
                ("Navegación", "h/j/k/l · Flechas · 1-9 favoritos · Backspace subir"),
                ("Vistas", "v Tarjetas ↔ 3 Columnas · b barra · p preview · . ocultos"),
                ("Acciones", "a o Clic der. Menú · A AirDrop · S Compartir · w Abrir con"),
                ("macOS", "T Etiquetas · i Info · C Copiar Cmd+V · Z Zip · D Dup · K Alias"),
                ("Git", "P Commit & Push · u Pull · g LazyGit"),
                ("LaTeX / PDF", "l Compilar .tex · L Watch · Tab PDF/.tex · [/] página"),
                ("Archivos", "Enter abrir · e Neovim · Espacio QuickLook · O Finder"),
                ("Edición", "n nuevo · r renombrar · d papelera · y/x/c copiar/pegar"),
                ("Búsqueda", "/ filtro vivo · f buscar (fd+fzf) · z saltar (zoxide)"),
                ("Otros", "s ordenar · Y copiar ruta · t shell aquí · q salir"),
            ]
            for k, v in rows:
                body.append(f"{BOLD}{fg(ACCENT_AHEAD)}{pad_vis(k, 13)}{RESET}{bg(BG_MODAL)}{fg(FG_PRIMARY)}{v}")
            body.append("")
            body.append(f"{fg(FG_MUTED)}Esc / Enter / ? para cerrar{RESET}")
        elif m.kind in ("actions", "open_with"):
            if m.loading and len(m.menu_items) <= 1:
                body.append(f"{fg(FG_FAINT)}Buscando apps compatibles…{RESET}")
            for i, (k_hint, lbl, _) in enumerate(m.menu_items):
                sel = i == m.menu_idx
                fill_m = bg(BG_SELECTED) if sel else bg(BG_MODAL)
                row_txt = f"{fill_m} {fg(ACCENT_AHEAD)}{pad_vis(k_hint, 2)}{RESET}{fill_m} {BOLD if sel else ''}{fg(FG_PRIMARY)}{truncate_vis(lbl, inner_w - 6)}{RESET}{fill_m}"
                body.append(pad_vis(row_txt, inner_w) + RESET)
            body.append("")
            body.append(f"{fg(FG_MUTED)}j/k mover · Enter ejecutar · Esc cerrar{RESET}")
        elif m.kind == "tags":
            ref_tags = read_finder_tags(m.targets[0]) if m.targets else []
            active_codes = {code for _, code in ref_tags}
            active_names = {nm.lower() for nm, _ in ref_tags}
            for i, (t_name, t_code, t_hex) in enumerate(FINDER_TAGS):
                sel = i == m.menu_idx
                on = t_code in active_codes or t_name.lower() in active_names
                fill_m = bg(BG_SELECTED) if sel else bg(BG_MODAL)
                chk = "✓" if on else " "
                line_t = (
                    f"{fill_m} {fg(FG_MUTED)}{i + 1}{RESET}{fill_m}  "
                    f"{fg(t_hex)}●{RESET}{fill_m}  "
                    f"{BOLD if on or sel else ''}{fg(FG_PRIMARY)}{pad_vis(t_name, 14)}{RESET}{fill_m} "
                    f"{fg(ACCENT_CLEAN)}{chk}{RESET}{fill_m}"
                )
                body.append(pad_vis(line_t, inner_w) + RESET)
            body.append("")
            body.append(f"{fg(FG_MUTED)}1–7 o Espacio: alternar · 0: limpiar · Esc/Enter: listo{RESET}")
        elif m.kind == "info":
            for k, v in m.info_rows:
                val_col = FG_FAINT if v == "calculando…" else FG_PRIMARY
                line_i = f"{BOLD}{fg(FG_MUTED)}{pad_vis(k, 12)}{RESET}{bg(BG_MODAL)}{fg(val_col)}{truncate_vis(v, inner_w - 12)}"
                body.append(line_i)
            body.append("")
            body.append(f"{fg(FG_MUTED)}Esc / Enter / i para cerrar{RESET}")
        elif m.kind == "trash":
            count = len(m.targets)
            if count == 1:
                body.append(f"{fg(FG_PRIMARY)}¿Enviar a la Papelera de macOS?{RESET}")
                body.append(f"{BOLD}{fg(ACCENT_ERR)}{truncate_vis(m.targets[0].name, inner_w)}{RESET}")
            else:
                body.append(f"{fg(FG_PRIMARY)}¿Enviar {count} elementos a la Papelera?{RESET}")
                for t in m.targets[:4]:
                    body.append(f"{fg(FG_SECONDARY)}• {truncate_vis(t.name, inner_w - 2)}{RESET}")
            body.append("")
            body.append(f"{fg(FG_MUTED)}Enter / y: confirmar · Esc / n: cancelar{RESET}")
        elif m.kind == "git_push":
            gi = m.git_info
            if gi is not None:
                rem = f" → {gi.remote}" if gi.remote else ""
                body.append(f"{fg(ACCENT_AHEAD)}\uf1d3 {gi.branch}{rem}{RESET}")
                if gi.short_status:
                    body.append(f"{fg(FG_MUTED)}Cambios ({gi.dirty}):{RESET}")
                    for st_ln in gi.short_status[:6]:
                        body.append(f"{fg(ACCENT_DIRTY)}  {truncate_vis(st_ln, inner_w - 2)}{RESET}")
                    if len(gi.short_status) > 6:
                        body.append(f"{fg(FG_FAINT)}  … y {len(gi.short_status) - 6} más{RESET}")
                elif gi.ahead > 0:
                    body.append(f"{fg(ACCENT_CLEAN)}Árbol limpio · {gi.ahead} commit(s) listos para subir.{RESET}")
            body.append("")
            if m.prompt_only:
                body.append(f"{fg(FG_PRIMARY)}Enter / y: ejecutar git push · Esc: cancelar{RESET}")
            else:
                body.append(f"{fg(FG_SECONDARY)}Mensaje de commit:{RESET}")
                before = m.input_text[: m.cursor]
                after = m.input_text[m.cursor :]
                inp = f"{before}▏{after}"
                body.append(f"{bg(BG_SELECTED)} {fg(FG_PRIMARY)}{pad_vis(inp, inner_w - 2)} {RESET}{bg(BG_MODAL)}")
                body.append("")
                body.append(f"{fg(FG_MUTED)}Enter: git add -A + commit + push · Esc: cancelar{RESET}")
        else:
            lbl = "Nombre:" if m.kind == "new" else "Nuevo nombre:"
            body.append(f"{fg(FG_SECONDARY)}{lbl}{RESET}")
            before = m.input_text[: m.cursor]
            after = m.input_text[m.cursor :]
            inp = f"{before}▏{after}"
            body.append(f"{bg(BG_SELECTED)} {fg(FG_PRIMARY)}{pad_vis(inp, inner_w - 2)} {RESET}{bg(BG_MODAL)}")
            body.append("")
            body.append(f"{fg(FG_MUTED)}Enter: confirmar · Esc: cancelar{RESET}")

        # Build modal box
        box_lines: List[str] = []
        title_str = truncate_vis(m.title, inner_w)
        box_lines.append(f"{bg(BG_MODAL)}{fg(BORDER_ACTIVE)}╭{'─' * (box_w - 2)}╮{RESET}")
        box_lines.append(
            f"{bg(BG_MODAL)}{fg(BORDER_ACTIVE)}│{RESET}{bg(BG_MODAL)} {BOLD}{fg(FG_PRIMARY)}{pad_vis(title_str, inner_w)}{RESET}{bg(BG_MODAL)} {fg(BORDER_ACTIVE)}│{RESET}"
        )
        box_lines.append(f"{bg(BG_MODAL)}{fg(BORDER_SUBTLE)}├{'─' * (box_w - 2)}┤{RESET}")
        for b in body:
            box_lines.append(
                f"{bg(BG_MODAL)}{fg(BORDER_ACTIVE)}│{RESET}{bg(BG_MODAL)} {pad_vis(b, inner_w)}{RESET}{bg(BG_MODAL)} {fg(BORDER_ACTIVE)}│{RESET}"
            )
        box_lines.append(f"{bg(BG_MODAL)}{fg(BORDER_ACTIVE)}╰{'─' * (box_w - 2)}╯{RESET}")

        box_h = len(box_lines)
        top_r = max(1, (total_h - box_h) // 2)
        left_c = max(0, (total_w - box_w) // 2)
        out = list(grid_lines)
        for i, bl in enumerate(box_lines):
            r = top_r + i
            if 0 <= r < len(out):
                # Position cleanly over center using cursor positioning sequence
                out[r] = out[r] + f"\x1b[{r + 1};{left_c + 1}H{bl}"
        return out

    def render_frame_to_str(self, total_w: int, total_h: int) -> str:
        """Render the complete TUI frame into an ANSI string (also used by headless tests)."""
        self._click_regions = []
        body_h = max(4, total_h - 2)
        sb_w, center_w, pv_w = self._pane_widths(total_w)

        header = self._render_header(total_w)
        footer = self._render_status_bar(total_w)

        start_row = 2  # 1-indexed (row 1 = header)
        sb_lines = self._render_sidebar(sb_w, body_h, start_row) if sb_w else []
        center_start_col = sb_w + (2 if sb_w else 1)
        if self.view_mode == "cards":
            center_lines = self._render_cards_pane(center_w, body_h, start_row, center_start_col)
        else:
            center_lines = self._render_columns_pane(center_w, body_h, start_row, center_start_col)
        pv_start_col = center_start_col + center_w + (1 if pv_w else 0)
        pv_lines = self._render_preview_pane(pv_w, body_h, start_row, pv_start_col) if pv_w else []

        rows: List[str] = [header]
        vsep = f"{fg(BORDER_SUBTLE)}│{RESET}"
        for i in range(body_h):
            parts = []
            if sb_w:
                parts.append(sb_lines[i])
                parts.append(vsep)
            parts.append(center_lines[i])
            if pv_w:
                parts.append(vsep)
                parts.append(pv_lines[i])
            rows.append(DEFAULT_BG + "".join(parts) + RESET)
        rows.append(footer)

        if self.modal is not None:
            rows = self._overlay_modal(rows, total_w, total_h)

        buf = ["\x1b[?2026h\x1b[H"]
        if self._kitty_has_image:
            buf.append(kitty_clear_seq())
            self._kitty_has_image = False

        for r_idx, line in enumerate(rows, start=1):
            buf.append(f"\x1b[{r_idx};1H\x1b[2K{line}")

        if self._last_image_box is not None and self.modal is None and not self.headless:
            b_row, b_col, b_cols, b_rows, img_path = self._last_image_box
            cw, ch = _get_cell_pixel_size(total_w, total_h)
            seq = kitty_place_seq(img_path, b_row, b_col, b_cols, b_rows, cw, ch, img_id=1)
            if seq:
                buf.append(seq)
                self._kitty_has_image = True

        buf.append("\x1b[?2026l")
        return "".join(buf)

    # ── Event loop ──────────────────────────────────────────────────────────
    def _parse_input_events(self, data: bytes) -> List[Tuple[str, ...]]:
        events: List[Tuple[str, ...]] = []
        i = 0
        n = len(data)
        while i < n:
            b = data[i]
            if b == 0x1B:
                if i + 1 == n:
                    events.append(("KEY", "ESC"))
                    i += 1
                    continue
                # SGR Mouse
                m = _SGR_MOUSE_RE.match(data[i:])
                if m:
                    btn, col, row = int(m.group(1)), int(m.group(2)), int(m.group(3))
                    kind = m.group(4).decode("ascii")
                    events.append(("MOUSE", str(btn), str(col), str(row), kind))
                    i += m.end()
                    continue
                matched = False
                for seq, name in _CSI_KEY_MAP.items():
                    if data[i:].startswith(seq):
                        events.append(("KEY", name))
                        i += len(seq)
                        matched = True
                        break
                if matched:
                    continue
                if data[i + 1 : i + 2] in (b"[", b"O"):
                    # Skip unknown CSI sequence cleanly
                    j = i + 2
                    while j < n and not (0x40 <= data[j] <= 0x7E):
                        j += 1
                    i = min(n, j + 1)
                    continue
                events.append(("KEY", "ESC"))
                i += 1
                continue
            if b in (0x0D, 0x0A):
                events.append(("KEY", "ENTER"))
                i += 1
                continue
            if b in (0x7F, 0x08):
                events.append(("KEY", "BACKSPACE"))
                i += 1
                continue
            if b == 0x09:
                events.append(("KEY", "TAB"))
                i += 1
                continue
            if b == 0x03:
                events.append(("KEY", "CTRL_C"))
                i += 1
                continue
            if b == 0x20:
                events.append(("KEY", "SPACE"))
                i += 1
                continue
            if b < 0x80:
                events.append(("KEY", chr(b)))
                i += 1
                continue
            # Decode UTF-8 multi-byte character
            if (b & 0xE0) == 0xC0:
                ln = 2
            elif (b & 0xF0) == 0xE0:
                ln = 3
            elif (b & 0xF8) == 0xF0:
                ln = 4
            else:
                i += 1
                continue
            if i + ln <= n:
                try:
                    ch = data[i : i + ln].decode("utf-8")
                    events.append(("KEY", ch))
                except UnicodeDecodeError:
                    pass
                i += ln
            else:
                break
        return events

    def run(self) -> None:
        fd = sys.stdin.fileno()
        old_attrs = termios.tcgetattr(fd)
        prev_winch = signal.getsignal(signal.SIGWINCH)

        def on_winch(_sig: int, _frame: object) -> None:
            self._request_redraw()

        signal.signal(signal.SIGWINCH, on_winch)
        try:
            tty.setraw(fd)
            sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h")
            sys.stdout.flush()

            while self.running:
                self._poll_latex_watch()
                if self.status_msg and time.monotonic() >= self.status_until:
                    self.dirty_render = True

                if self.dirty_render:
                    sz = shutil.get_terminal_size((120, 34))
                    frame = self.render_frame_to_str(sz.columns, sz.lines)
                    sys.stdout.write(frame)
                    sys.stdout.flush()
                    self.dirty_render = False

                try:
                    rlist, _, _ = select.select([fd, self._wake_r], [], [], 0.15)
                except (OSError, select.error) as exc:
                    if isinstance(exc, OSError) and exc.errno == errno.EINTR:
                        continue
                    break

                if self._wake_r in rlist:
                    try:
                        os.read(self._wake_r, 4096)
                    except OSError:
                        pass

                if fd in rlist:
                    try:
                        chunk = os.read(fd, 4096)
                    except OSError:
                        break
                    if not chunk:
                        break
                    for ev in self._parse_input_events(chunk):
                        if ev[0] == "KEY":
                            self._handle_key(ev[1])
                        elif ev[0] == "MOUSE":
                            self._handle_mouse(int(ev[1]), int(ev[2]), int(ev[3]), ev[4])
                        if not self.running:
                            break
        finally:
            signal.signal(signal.SIGWINCH, prev_winch)
            try:
                sys.stdout.write(kitty_clear_seq() + "\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l")
                sys.stdout.flush()
            except OSError:
                pass
            termios.tcsetattr(fd, termios.TCSADRAIN, old_attrs)
            self.git_cache.shutdown()
            self._pool.shutdown(wait=False, cancel_futures=True)
            for pfd in (self._wake_r, self._wake_w):
                if pfd >= 0:
                    try:
                        os.close(pfd)
                    except OSError:
                        pass
            if self.cwd_file is not None:
                try:
                    self.cwd_file.parent.mkdir(parents=True, exist_ok=True)
                    self.cwd_file.write_text(str(self.cwd) + "\n", encoding="utf-8")
                except OSError:
                    pass


def shlex_quote(s: str) -> str:
    return "'" + s.replace("'", "'\\''") + "'"


def run_finder(start_path: Path, cwd_file: Optional[Path] = None) -> None:
    app = SequoiaFinder(start_path, cwd_file=cwd_file)
    app.run()
