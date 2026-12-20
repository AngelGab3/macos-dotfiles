#!/usr/bin/env python3
"""Backend for the right-side top 5 most used folders widget."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path
from typing import Any

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

from common import cached_call, expand_path, load_config, load_theme  # noqa: E402

HOME = Path.home()
SKIP_NAMES = {".git", "__pycache__", "node_modules", ".cache", ".Trash", ".venv"}


def _parent_label(path: Path) -> str:
    parent = path.parent
    try:
        rel = parent.relative_to(HOME)
        return "~" if str(rel) == "." else f"~/{rel}"
    except ValueError:
        return str(parent)


def _is_valid_dir(path: Path) -> bool:
    if not path.exists() or not path.is_dir():
        return False
    if path in (HOME, Path("/"), Path("/tmp")):
        return False
    name = path.name.strip()
    if not name or name.startswith(".") or name in SKIP_NAMES:
        return False
    return True


def _add_entry(
    items: list[dict[str, str]],
    seen: set[str],
    path: Path,
    source: str,
) -> None:
    if not _is_valid_dir(path):
        return
    try:
        key = str(path.resolve())
    except OSError:
        key = str(path)
    if key in seen:
        return
    seen.add(key)
    items.append({
        "name": path.name.strip(),
        "path": str(path),
        "parent": _parent_label(path),
        "source": source,
    })


def fetch_folders(cfg: dict[str, Any]) -> list[dict[str, str]]:
    items: list[dict[str, str]] = []
    seen: set[str] = set()

    # 1. Optional pinned folders from config.json
    for raw in cfg.get("pinned_folders") or []:
        _add_entry(items, seen, expand_path(str(raw)), "fijada")
        if len(items) >= 5:
            return items[:5]

    # 2. zoxide frecency ranking
    zoxide_bin = "/opt/homebrew/bin/zoxide" if Path("/opt/homebrew/bin/zoxide").exists() else "zoxide"
    try:
        proc = subprocess.run(
            [zoxide_bin, "query", "-l", "-s"],
            capture_output=True, text=True, timeout=3, check=False,
        )
        if proc.returncode == 0:
            for line in proc.stdout.splitlines():
                parts = line.strip().split(None, 1)
                if len(parts) != 2:
                    continue
                _add_entry(items, seen, Path(parts[1]), "frecuente")
                if len(items) >= 5:
                    return items[:5]
    except Exception:
        pass

    # 3. Fallback: most recently modified folders in ~/Documents and ~/Notes
    candidates: list[tuple[float, Path]] = []
    for base in (HOME / "Documents", HOME / "Notes"):
        if not base.exists() or not base.is_dir():
            continue
        try:
            for entry in os.scandir(base):
                if not entry.is_dir(follow_symlinks=False):
                    continue
                p = Path(entry.path)
                if not _is_valid_dir(p):
                    continue
                try:
                    mtime = entry.stat().st_mtime
                except OSError:
                    continue
                candidates.append((mtime, p))
        except OSError:
            continue

    candidates.sort(key=lambda pair: pair[0], reverse=True)
    for _, p in candidates:
        _add_entry(items, seen, p, "reciente")
        if len(items) >= 5:
            break

    return items[:5]


def main() -> None:
    force = "--force" in sys.argv[1:]
    cfg = load_config()
    folders = cached_call("folders", 60, lambda: fetch_folders(cfg), force=force)
    print(json.dumps({"theme": load_theme(), "folders": folders}, ensure_ascii=False))


if __name__ == "__main__":
    main()
