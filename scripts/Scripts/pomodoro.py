#!/usr/bin/env python3
import json
import os
import subprocess
import sys
import time

STATE_FILE = "/tmp/pomodoro_state.json"

DEFAULT_STATE = {
    "state": "work",
    "remaining": 25 * 60,
    "running": False,
    "last_tick": None,
    "cycles": 0,
    "work": 25 * 60,
    "short_break": 5 * 60,
    "long_break": 15 * 60,
    "cycles_interval": 4,
}


def notify(message: str) -> None:
    try:
        subprocess.run(
            [
                "osascript",
                "-e",
                f'display notification "{message}" with title "Pomodoro"',
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
    except Exception:
        pass


def sync_social_lock() -> None:
    try:
        script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "social_lock.py")
        if os.path.exists(script):
            subprocess.Popen(
                [sys.executable, script, "sync"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
    except Exception:
        pass


def load_state() -> dict:
    if os.path.exists(STATE_FILE):
        try:
            with open(STATE_FILE, "r", encoding="utf-8") as f:
                data = json.load(f)
            merged = dict(DEFAULT_STATE)
            merged.update(data)
            return merged
        except Exception:
            pass
    return dict(DEFAULT_STATE)


def save_state(data: dict) -> None:
    with open(STATE_FILE, "w", encoding="utf-8") as f:
        json.dump(data, f)


def next_phase(data: dict, announce: bool = True) -> None:
    if data["state"] == "work":
        data["cycles"] = int(data.get("cycles", 0)) + 1
        if data["cycles"] % int(data.get("cycles_interval", 4)) == 0:
            data["state"] = "long_break"
            data["remaining"] = int(data["long_break"])
            if announce:
                notify("Long break started! Take a breather.")
        else:
            data["state"] = "short_break"
            data["remaining"] = int(data["short_break"])
            if announce:
                notify("Short break started!")
    else:
        data["state"] = "work"
        data["remaining"] = int(data["work"])
        if announce:
            notify("Back to work!")


def advance(data: dict) -> None:
    now = time.time()
    if not data["running"]:
        data["last_tick"] = None
        return

    if data["last_tick"] is None:
        data["last_tick"] = now
        return

    elapsed = int(now - float(data["last_tick"]))
    if elapsed <= 0:
        return

    data["last_tick"] = float(data["last_tick"]) + elapsed
    data["remaining"] = int(data["remaining"]) - elapsed

    while data["remaining"] <= 0:
        overflow = -int(data["remaining"])
        next_phase(data, announce=True)
        data["remaining"] = int(data["remaining"]) - overflow


def format_output(data: dict) -> str:
    remaining = max(0, int(data["remaining"]))
    minutes, seconds = divmod(remaining, 60)
    if not data["running"]:
        icon = "⏸"
    elif data["state"] == "work":
        icon = "🍅"
    else:
        icon = "☕"
    return f"{icon} {minutes:02d}:{seconds:02d}"


def main() -> None:
    cmd = sys.argv[1] if len(sys.argv) > 1 else "status"
    data = load_state()

    if cmd == "status":
        prev_state = data["state"]
        advance(data)
        save_state(data)
        if data["state"] != prev_state:
            sync_social_lock()
        print(format_output(data))
    elif cmd == "toggle":
        advance(data)
        data["running"] = not bool(data["running"])
        data["last_tick"] = time.time() if data["running"] else None
        save_state(data)
        sync_social_lock()
        print(format_output(data))
    elif cmd == "reset":
        data = dict(DEFAULT_STATE)
        save_state(data)
        sync_social_lock()
        print(format_output(data))
    elif cmd == "skip":
        next_phase(data, announce=True)
        data["last_tick"] = time.time() if data["running"] else None
        save_state(data)
        sync_social_lock()
        print(format_output(data))
    else:
        print(f"Usage: {sys.argv[0]} [status|toggle|reset|skip]", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
