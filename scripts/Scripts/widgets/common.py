#!/usr/bin/env python3
"""Shared config, theme, and caching helpers for Sequoia desktop widgets."""
from __future__ import annotations

import json
import os
import time
from pathlib import Path
from typing import Any, Callable

HOME = Path.home()
CACHE_DIR = HOME / ".cache" / "sequoia-widgets"
CONFIG_FILE = HOME / ".config" / "sequoia-widgets" / "config.json"
THEME_FILE = HOME / ".cache" / "wal" / "colors-ubersicht.json"

DEFAULT_CONFIG: dict[str, Any] = {
    "ics_urls": [],
    "notion_token": "",
    "notion_database_id": "",
    "arxiv_categories": [
        "quant-ph",
        "math.DG",
        "physics.optics",
        "astro-ph.GA",
        "cs.LG",
    ],
    "github_user": "AngelGab3",
    "geometry_repo": str(HOME / "Documents" / "Geometry_and_Physics "),
    "local_repos": [
        str(HOME / "Documents" / "Geometry_and_Physics "),
        str(HOME / "Documents" / "Quantum_Computing"),
        str(HOME / "Documents" / "DESOM"),
        str(HOME / "Documents" / "piano-studio"),
        str(HOME / "Documents" / "My_notes"),
        str(HOME / "Documents" / "Linux"),
    ],
    "notes_dir": str(HOME / "Notes" / "diario"),
    "notes_root": str(HOME / "Notes"),
    "excluded_calendars": [
        "Días feriados en México",
        "Festivos en México",
        "Días festivos (México)",
        "Cumpleaños",
        "Sugerencias de Siri",
    ],
}

FALLBACK_THEME: dict[str, str] = {
    "background": "#edeef2",
    "foreground": "#282930",
    "cursor": "#5f6370",
    "color0": "#d4d5dc",
    "color1": "#525666",
    "color2": "#2e3038",
    "color3": "#50535e",
    "color4": "#5f6370",
    "color5": "#25262d",
    "color6": "#454752",
    "color7": "#282930",
    "color8": "#42434e",
}


def ensure_dirs() -> None:
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    CONFIG_FILE.parent.mkdir(parents=True, exist_ok=True)


def load_config() -> dict[str, Any]:
    ensure_dirs()
    if not CONFIG_FILE.exists():
        try:
            CONFIG_FILE.write_text(
                json.dumps(DEFAULT_CONFIG, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )
        except OSError:
            pass
        return dict(DEFAULT_CONFIG)
    try:
        data = json.loads(CONFIG_FILE.read_text(encoding="utf-8"))
        merged = dict(DEFAULT_CONFIG)
        if isinstance(data, dict):
            merged.update(data)
        return merged
    except Exception:
        return dict(DEFAULT_CONFIG)


def load_theme() -> dict[str, str]:
    theme = dict(FALLBACK_THEME)
    if THEME_FILE.exists():
        try:
            data = json.loads(THEME_FILE.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                for k, v in data.items():
                    if isinstance(v, str) and v.startswith("#"):
                        theme[k] = v
        except Exception:
            pass
    return theme


def expand_path(raw: str) -> Path:
    return Path(os.path.expanduser(raw))


def cached_call(
    name: str,
    ttl_seconds: int,
    fn: Callable[[], Any],
    force: bool = False,
) -> Any:
    ensure_dirs()
    cache_path = CACHE_DIR / f"{name}.json"
    now = time.time()
    cached_data: Any = None
    has_cache = False

    if cache_path.exists():
        try:
            payload = json.loads(cache_path.read_text(encoding="utf-8"))
            cached_data = payload.get("data")
            ts = float(payload.get("ts", 0))
            has_cache = True
            if not force and (now - ts) < ttl_seconds:
                return cached_data
        except Exception:
            pass

    try:
        fresh = fn()
        cache_path.write_text(
            json.dumps({"ts": now, "data": fresh}, ensure_ascii=False),
            encoding="utf-8",
        )
        return fresh
    except Exception as exc:
        if has_cache:
            return cached_data
        raise exc
