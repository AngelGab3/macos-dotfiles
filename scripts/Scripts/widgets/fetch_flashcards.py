#!/usr/bin/env python3
"""Backend for the fixed right-side Flashcards daily widget."""
from __future__ import annotations

import json
import sys
import urllib.request
from pathlib import Path
from typing import Any

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

from common import cached_call, load_theme  # noqa: E402


def fetch_flashcards() -> dict[str, Any]:
    req = urllib.request.Request(
        "http://127.0.0.1:8765/api/desktop/flashcards?limit=5",
        headers={"Accept": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=0.5) as resp:
        if resp.status == 200:
            payload = json.loads(resp.read().decode("utf-8"))
            if isinstance(payload, dict):
                payload["online"] = True
                return payload
    raise RuntimeError("Kandly server returned unexpected response")


def main() -> None:
    force = "--force" in sys.argv[1:]
    try:
        data = cached_call("flashcards", 15, fetch_flashcards, force=force)
        if not isinstance(data, dict):
            data = {"online": False}
    except Exception:
        data = {"online": False}

    out = {"theme": load_theme(), **data}
    print(json.dumps(out, ensure_ascii=False))


if __name__ == "__main__":
    main()
