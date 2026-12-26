"""Native macOS Finder operations for Sequoia Finder (Tags, AirDrop, Share, Open With, Zip, Info, Clipboard)."""
from __future__ import annotations

import ctypes
import datetime
import json
import os
import plistlib
import shutil
import stat
import subprocess
import tempfile
from pathlib import Path
from typing import Dict, List, Optional, Tuple

from .theme import FINDER_TAGS

_BRIDGE_BIN = Path(__file__).resolve().parent / "macos_bridge"
_TAGS_XATTR = b"com.apple.metadata:_kMDItemUserTags"
_NAME_TO_TAG_COLOR = {name.lower(): code for name, code, _ in FINDER_TAGS}
_NAME_TO_TAG_COLOR.update({
    "red": 6,
    "orange": 7,
    "yellow": 5,
    "green": 2,
    "blue": 4,
    "purple": 3,
    "gray": 1,
    "grey": 1,
})

# ── Fast native xattr bindings via libSystem ────────────────────────────────
try:
    _LIBC = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
    _LIBC.getxattr.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int]
    _LIBC.getxattr.restype = ctypes.c_ssize_t
    _LIBC.setxattr.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int]
    _LIBC.setxattr.restype = ctypes.c_int
    _LIBC.removexattr.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_int]
    _LIBC.removexattr.restype = ctypes.c_int
except OSError:
    _LIBC = None


def read_finder_tags(path: Path) -> List[Tuple[str, int]]:
    """Read native macOS Finder tags as [(name, color_index), ...]."""
    if _LIBC is None:
        return []
    try:
        p_bytes = os.fsencode(str(path))
        size = _LIBC.getxattr(p_bytes, _TAGS_XATTR, None, 0, 0, 0)
        if size <= 0 or size > 65536:
            return []
        buf = ctypes.create_string_buffer(size)
        got = _LIBC.getxattr(p_bytes, _TAGS_XATTR, buf, size, 0, 0)
        if got <= 0:
            return []
        raw_list = plistlib.loads(buf.raw[:got])
        if not isinstance(raw_list, list):
            return []
        out: List[Tuple[str, int]] = []
        for item in raw_list:
            if not isinstance(item, str):
                continue
            if "\n" in item:
                nm, code_s = item.split("\n", 1)
                try:
                    code = int(code_s.strip())
                except ValueError:
                    code = _NAME_TO_TAG_COLOR.get(nm.strip().lower(), 0)
                out.append((nm.strip(), code))
            else:
                nm = item.strip()
                if nm:
                    out.append((nm, _NAME_TO_TAG_COLOR.get(nm.lower(), 0)))
        return out
    except Exception:
        return []


def write_finder_tags(path: Path, tags: List[Tuple[str, int]]) -> Tuple[bool, str]:
    """Write native macOS Finder tags onto `path`."""
    if _LIBC is None:
        return False, "libSystem no disponible"
    try:
        p_bytes = os.fsencode(str(path))
        if not tags:
            _LIBC.removexattr(p_bytes, _TAGS_XATTR, 0)
            return True, "Etiquetas eliminadas"
        encoded = [f"{nm}\n{code}" for nm, code in tags if nm]
        payload = plistlib.dumps(encoded, fmt=plistlib.FMT_BINARY)
        rc = _LIBC.setxattr(p_bytes, _TAGS_XATTR, payload, len(payload), 0, 0)
        if rc != 0:
            return False, "No se pudieron guardar las etiquetas"
        return True, "Etiquetas actualizadas"
    except Exception as exc:
        return False, f"Error de etiquetas: {exc}"


def toggle_finder_tag(path: Path, name: str, color_idx: int) -> Tuple[bool, bool, List[Tuple[str, int]]]:
    """Toggle a Finder tag on `path`. Returns (ok, added, new_tags)."""
    cur = read_finder_tags(path)
    match_idx = -1
    for i, (nm, code) in enumerate(cur):
        if nm.lower() == name.lower() or (color_idx > 0 and code == color_idx):
            match_idx = i
            break
    if match_idx >= 0:
        cur.pop(match_idx)
        added = False
    else:
        cur.append((name, color_idx))
        added = True
    ok, _ = write_finder_tags(path, cur)
    return ok, added, cur


# ── Native Swift bridge wrappers ────────────────────────────────────────────
def _has_bridge() -> bool:
    return _BRIDGE_BIN.is_file() and os.access(_BRIDGE_BIN, os.X_OK)


def share_airdrop(paths: List[Path]) -> Tuple[bool, str]:
    valid = [str(p) for p in paths if p.exists()]
    if not valid:
        return False, "No hay archivos válidos"
    if not _has_bridge():
        return False, "Falta compilar macos_bridge"
    try:
        subprocess.Popen(
            [str(_BRIDGE_BIN), "airdrop", *valid],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        label = paths[0].name if len(valid) == 1 else f"{len(valid)} elementos"
        return True, f"Abriendo AirDrop: {label}"
    except OSError as exc:
        return False, f"AirDrop falló: {exc}"


def share_menu(paths: List[Path]) -> Tuple[bool, str]:
    valid = [str(p) for p in paths if p.exists()]
    if not valid:
        return False, "No hay archivos válidos"
    if not _has_bridge():
        return False, "Falta compilar macos_bridge"
    try:
        subprocess.Popen(
            [str(_BRIDGE_BIN), "share", *valid],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        return True, "Abriendo menú Compartir…"
    except OSError as exc:
        return False, f"Compartir falló: {exc}"


def list_open_with_apps(path: Path) -> List[Dict[str, object]]:
    if not _has_bridge() or not path.exists():
        return []
    try:
        proc = subprocess.run(
            [str(_BRIDGE_BIN), "apps", str(path)],
            capture_output=True, text=True, timeout=2.5, check=False,
        )
        if proc.returncode != 0 or not proc.stdout.strip():
            return []
        data = json.loads(proc.stdout)
        if isinstance(data, list):
            return [d for d in data if isinstance(d, dict) and d.get("name") and d.get("path")]
    except (OSError, subprocess.SubprocessError, json.JSONDecodeError):
        pass
    return []


def open_with_app(path: Path, app_path: str) -> None:
    subprocess.Popen(
        ["open", "-a", app_path, str(path)],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


def copy_files_to_macos_clipboard(paths: List[Path]) -> Tuple[bool, str]:
    valid = [str(p) for p in paths if p.exists()]
    if not valid:
        return False, "No hay archivos válidos"
    if not _has_bridge():
        return False, "Falta compilar macos_bridge"
    try:
        proc = subprocess.run(
            [str(_BRIDGE_BIN), "copy-files", *valid],
            capture_output=True, text=True, timeout=3.0, check=False,
        )
        if proc.returncode != 0:
            return False, "No se pudo copiar al portapapeles"
        label = paths[0].name if len(valid) == 1 else f"{len(valid)} archivos"
        return True, f"✓ Copiado para Cmd+V: {label}"
    except (OSError, subprocess.SubprocessError) as exc:
        return False, f"Error de portapapeles: {exc}"


# ── Archive / Duplicate / Alias / Info ──────────────────────────────────────
def _unique_duplicate_path(src: Path) -> Path:
    is_dir = src.is_dir() and not src.is_symlink()
    stem = src.name if is_dir else src.stem
    suffix = "" if is_dir else src.suffix
    cand = src.parent / f"{stem} copia{suffix}"
    if not cand.exists() and not cand.is_symlink():
        return cand
    for i in range(2, 200):
        cand = src.parent / f"{stem} copia {i}{suffix}"
        if not cand.exists() and not cand.is_symlink():
            return cand
    return src.parent / f"{stem}_copia{suffix}"


def duplicate_items(paths: List[Path]) -> Tuple[bool, str, Optional[Path]]:
    valid = [p for p in paths if p.exists() or p.is_symlink()]
    if not valid:
        return False, "No hay elementos para duplicar", None
    done = 0
    last: Optional[Path] = None
    for src in valid:
        dest = _unique_duplicate_path(src)
        try:
            if src.is_symlink():
                dest.symlink_to(os.readlink(src))
            elif src.is_dir():
                shutil.copytree(str(src), str(dest), symlinks=True)
            else:
                shutil.copy2(str(src), str(dest))
            done += 1
            last = dest
        except OSError:
            pass
    if done == 0:
        return False, "No se pudo duplicar", None
    msg = f"✓ Duplicado: {last.name}" if done == 1 and last else f"✓ Duplicados: {done}"
    return True, msg, last


_TAR_SUFFIXES = (".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tbz2", ".tar")


def is_archive(path: Path) -> bool:
    low = path.name.lower()
    return low.endswith(".zip") or any(low.endswith(s) for s in _TAR_SUFFIXES)


def compress_or_extract(paths: List[Path], cwd: Path) -> Tuple[bool, str, Optional[Path]]:
    valid = [p for p in paths if p.exists()]
    if not valid:
        return False, "No hay elementos válidos", None

    # Extract when a single archive is selected
    if len(valid) == 1 and valid[0].is_file() and is_archive(valid[0]):
        arc = valid[0]
        low = arc.name.lower()
        stem = arc.name
        for suf in (".zip", *_TAR_SUFFIXES):
            if low.endswith(suf):
                stem = arc.name[: -len(suf)]
                break
        dest_dir = cwd / stem
        idx = 2
        while dest_dir.exists():
            dest_dir = cwd / f"{stem} {idx}"
            idx += 1
        try:
            dest_dir.mkdir(parents=True, exist_ok=True)
            if low.endswith(".zip"):
                proc = subprocess.run(
                    ["/usr/bin/ditto", "-x", "-k", str(arc), str(dest_dir)],
                    capture_output=True, text=True, timeout=60, check=False,
                )
            else:
                proc = subprocess.run(
                    ["/usr/bin/tar", "-xf", str(arc), "-C", str(dest_dir)],
                    capture_output=True, text=True, timeout=60, check=False,
                )
            if proc.returncode != 0:
                shutil.rmtree(dest_dir, ignore_errors=True)
                err = (proc.stderr or proc.stdout or "error").strip().splitlines()[-1]
                return False, f"Error al descomprimir: {err[:60]}", None
            return True, f"✓ Descomprimido en {dest_dir.name}/", dest_dir
        except (OSError, subprocess.SubprocessError) as exc:
            return False, f"Error al descomprimir: {exc}", None

    # Compress single item or multi-select into .zip
    if len(valid) == 1:
        src = valid[0]
        base = src.name if src.is_dir() else src.stem
        out_zip = cwd / f"{base}.zip"
        i = 2
        while out_zip.exists():
            out_zip = cwd / f"{base} {i}.zip"
            i += 1
        try:
            proc = subprocess.run(
                ["/usr/bin/ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", str(src), str(out_zip)],
                capture_output=True, text=True, timeout=60, check=False,
            )
            if proc.returncode != 0:
                err = (proc.stderr or "error").strip().splitlines()[-1]
                return False, f"Error al comprimir: {err[:60]}", None
            return True, f"✓ Comprimido: {out_zip.name}", out_zip
        except (OSError, subprocess.SubprocessError) as exc:
            return False, f"Error al comprimir: {exc}", None

    # Multi-select zip
    out_zip = cwd / "Archivo.zip"
    i = 2
    while out_zip.exists():
        out_zip = cwd / f"Archivo {i}.zip"
        i += 1
    try:
        with tempfile.TemporaryDirectory(prefix="sfinder_zip_") as td:
            stage = Path(td)
            for p in valid:
                (stage / p.name).symlink_to(p)
            # Use zip -ry so symlinks to files are dereferenced cleanly or fall back to zip -r from cwd
            rel_names: List[str] = []
            same_parent = all(p.parent == cwd for p in valid)
            if same_parent:
                rel_names = [p.name for p in valid]
                proc = subprocess.run(
                    ["/usr/bin/zip", "-r", "-q", str(out_zip), *rel_names],
                    cwd=str(cwd), capture_output=True, text=True, timeout=60, check=False,
                )
            else:
                proc = subprocess.run(
                    ["/usr/bin/zip", "-r", "-q", str(out_zip), *[str(p) for p in valid]],
                    capture_output=True, text=True, timeout=60, check=False,
                )
        if proc.returncode != 0:
            return False, "Error al comprimir selección", None
        return True, f"✓ Comprimido: {out_zip.name}", out_zip
    except (OSError, subprocess.SubprocessError) as exc:
        return False, f"Error al comprimir: {exc}", None


def create_symlink(target: Path, link_name: Optional[str] = None) -> Tuple[bool, str, Optional[Path]]:
    if not target.exists() and not target.is_symlink():
        return False, "El origen no existe", None
    base = link_name.strip() if link_name else f"{target.name} alias"
    dest = target.parent / base
    i = 2
    while dest.exists() or dest.is_symlink():
        dest = target.parent / f"{base} {i}"
        i += 1
    try:
        dest.symlink_to(target.resolve())
        return True, f"✓ Alias creado: {dest.name}", dest
    except OSError as exc:
        return False, f"Error al crear alias: {exc}", None


def _fmt_dt(ts: float) -> str:
    try:
        return datetime.datetime.fromtimestamp(ts).strftime("%d/%m/%Y %H:%M:%S")
    except (OSError, OverflowError, ValueError):
        return "—"


def _dir_size_du(path: Path) -> str:
    try:
        proc = subprocess.run(
            ["/usr/bin/du", "-sh", str(path)],
            capture_output=True, text=True, timeout=3.0, check=False,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            return proc.stdout.strip().split()[0]
    except (OSError, subprocess.SubprocessError):
        pass
    return "—"


def get_item_info(path: Path, compute_dir_size: bool = False) -> List[Tuple[str, str]]:
    """Return structured Spanish metadata pairs for Obtener Información."""
    rows: List[Tuple[str, str]] = [("Nombre", path.name)]
    try:
        lst = path.lstat()
        is_sym = stat.S_ISLNK(lst.st_mode)
        st = path.stat() if is_sym else lst
        is_dir = stat.S_ISDIR(st.st_mode)
    except OSError as exc:
        rows.append(("Error", str(exc)))
        return rows

    if is_dir:
        rows.append(("Tipo", "Carpeta"))
        if compute_dir_size:
            rows.append(("Tamaño", _dir_size_du(path)))
        else:
            rows.append(("Tamaño", "calculando…"))
    else:
        ext = path.suffix.upper().lstrip(".") or "Sin extensión"
        rows.append(("Tipo", f"Archivo ({ext})"))
        sz = st.st_size
        if sz >= 1024 * 1024:
            human = f"{sz / (1024 * 1024):.2f} MB ({sz:,} bytes)"
        elif sz >= 1024:
            human = f"{sz / 1024:.1f} KB ({sz:,} bytes)"
        else:
            human = f"{sz:,} bytes"
        rows.append(("Tamaño", human))

    rows.append(("Ruta", str(path)))
    if is_sym:
        try:
            rows.append(("Enlace a", os.readlink(path)))
        except OSError:
            pass

    mode = stat.S_IMODE(st.st_mode)
    perms = stat.filemode(st.st_mode)
    rows.append(("Permisos", f"{perms} ({oct(mode)[2:]})"))
    btime = getattr(st, "st_birthtime", None)
    if btime is not None:
        rows.append(("Creado", _fmt_dt(btime)))
    rows.append(("Modificado", _fmt_dt(st.st_mtime)))

    tags = read_finder_tags(path)
    if tags:
        rows.append(("Etiquetas", ", ".join(nm for nm, _ in tags)))
    else:
        rows.append(("Etiquetas", "Ninguna"))
    return rows
