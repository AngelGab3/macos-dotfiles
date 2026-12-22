#!/usr/bin/env python3
"""Unified backend for the Sequoia Liquid Glass bottom hover-dock."""
from __future__ import annotations

import datetime as dt
import sys
import json
import urllib.request
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

from common import cached_call, load_config, load_theme  # noqa: E402
import fetch_audio  # noqa: E402
import fetch_left  # noqa: E402
import fetch_right  # noqa: E402


def fetch_kandly() -> dict:
    try:
        req = urllib.request.Request(
            "http://127.0.0.1:8765/api/desktop/summary?recent_limit=4",
            headers={"Accept": "application/json"},
        )
        with urllib.request.urlopen(req, timeout=0.4) as resp:
            if resp.status == 200:
                payload = json.loads(resp.read().decode("utf-8"))
                if isinstance(payload, dict):
                    payload["online"] = True
                    return payload
    except Exception:
        pass
    return {"online": False}


def main() -> None:
    args = sys.argv[1:]
    force_mod = ""
    if "--force" in args:
        i = args.index("--force")
        if i + 1 < len(args):
            force_mod = args[i + 1]

    cfg = load_config()
    now = dt.datetime.now()

    geometry = cached_call(
        "geometry",
        120,
        lambda: fetch_right.fetch_geometry(cfg),
        force=(force_mod in ("geometry", "all")),
    )
    try:
        gh = cached_call(
            "github",
            1800,
            lambda: fetch_right.fetch_github_contributions(cfg),
            force=(force_mod in ("github", "all")),
        )
    except Exception:
        gh = {
            "user": cfg.get("github_user", "AngelGab3"),
            "total": 0,
            "streak": 0,
            "weeks": [],
            "updated_at": "--:--",
        }

    repos = cached_call(
        "local_repos",
        60,
        lambda: fetch_right.fetch_local_repos(cfg),
        force=(force_mod in ("github", "repos", "all")),
    )

    out = {
        "theme": load_theme(),
        "clock": {
            "time": now.strftime("%H:%M"),
            "date": f"{fetch_left.SPANISH_DAYS[now.weekday()]} {now.day} {fetch_left.SPANISH_MONTHS[now.month - 1]}",
        },
        "pomodoro": fetch_left.get_pomodoro(),
        "calendar": cached_call(
            "calendar",
            300,
            lambda: fetch_left.fetch_calendar(cfg),
            force=(force_mod in ("calendar", "all")),
        ),
        "tasks": cached_call(
            "tasks",
            30,
            lambda: fetch_left.fetch_tasks(cfg),
            force=(force_mod in ("tasks", "all")),
        ),
        "geometry": geometry,
        "kandly": cached_call(
            "kandly",
            15,
            fetch_kandly,
            force=(force_mod in ("kandly", "all")),
        ),
        "github": gh,
        "repos": repos,
        "hardware": cached_call(
            "hardware",
            4,
            fetch_left.fetch_hardware,
            force=(force_mod in ("hardware", "all")),
        ),
        "audio": cached_call(
            "audio",
            5,
            lambda: fetch_audio.fetch_audio(force_bt=(force_mod in ("audio", "bt_devices", "all"))),
            force=(force_mod in ("audio", "bt_devices", "all")),
        ),
    }
    print(json.dumps(out, ensure_ascii=False))


if __name__ == "__main__":
    main()
