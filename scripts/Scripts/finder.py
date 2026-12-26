#!/usr/bin/env python3
"""Sequoia Finder launcher — aesthetic TUI file manager for Kitty / macOS."""
from __future__ import annotations

import os
import sys
from pathlib import Path


def _setup_env() -> None:
    home = str(Path.home())
    extra_paths = [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/Library/TeX/texbin",
        "/usr/local/bin",
        os.path.join(home, ".local", "bin"),
        os.path.join(home, "Scripts"),
    ]
    cur = os.environ.get("PATH", "").split(":") if os.environ.get("PATH") else []
    merged: list[str] = []
    for p in extra_paths + cur:
        if p and p not in merged:
            merged.append(p)
    os.environ["PATH"] = ":".join(merged)
    os.environ.setdefault("LANG", "es_MX.UTF-8")


def main() -> None:
    _setup_env()
    script_dir = str(Path(__file__).resolve().parent)
    if script_dir not in sys.path:
        sys.path.insert(0, script_dir)

    args = sys.argv[1:]
    cwd_file: Path | None = None
    start_path = Path.cwd()

    i = 0
    while i < len(args):
        if args[i] == "--cwd-file" and i + 1 < len(args):
            cwd_file = Path(args[i + 1]).expanduser()
            i += 2
        elif args[i].startswith("--cwd-file="):
            cwd_file = Path(args[i].split("=", 1)[1]).expanduser()
            i += 1
        elif args[i] in ("-h", "--help"):
            print("Uso: finder.py [ruta] [--cwd-file archivo]")
            return
        else:
            start_path = Path(args[i]).expanduser()
            i += 1

    if not start_path.exists() or not start_path.is_dir():
        start_path = Path.home()

    from sfinder.app import run_finder

    run_finder(start_path.resolve(), cwd_file=cwd_file)


if __name__ == "__main__":
    main()
