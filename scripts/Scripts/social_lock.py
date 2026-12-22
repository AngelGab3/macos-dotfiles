#!/usr/bin/env python3
"""Chrome-only Modo Lock (Facebook, Instagram, LinkedIn, TikTok) linked to Pomodoro."""
from __future__ import annotations

import datetime as dt
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

HOME = Path.home()
CONFIG_FILE = HOME / ".config" / "sequoia-widgets" / "social_lock.json"
CACHE_DIR = HOME / ".cache" / "sequoia-widgets"
PID_FILE = CACHE_DIR / "social_lock.pid"
POMO_STATE_FILE = Path("/tmp/pomodoro_state.json")

DEFAULT_DOMAINS = [
    "facebook.com",
    "fb.com",
    "fb.watch",
    "instagram.com",
    "linkedin.com",
    "tiktok.com",
]

DEFAULT_CONFIG: dict[str, Any] = {
    "link_pomodoro": True,
    "manual_lock": False,
    "domains": list(DEFAULT_DOMAINS),
    "blocked_today": 0,
    "blocked_date": dt.date.today().isoformat(),
}


def notify(message: str) -> None:
    try:
        safe = message.replace("\\", "\\\\").replace('"', "'")
        subprocess.run(
            ["osascript", "-e", f'display notification "{safe}" with title "Modo Lock"'],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=2,
            check=False,
        )
    except Exception:
        pass


def load_config() -> dict[str, Any]:
    CONFIG_FILE.parent.mkdir(parents=True, exist_ok=True)
    today = dt.date.today().isoformat()
    if not CONFIG_FILE.exists():
        cfg = dict(DEFAULT_CONFIG)
        cfg["blocked_date"] = today
        save_config(cfg)
        return cfg
    try:
        raw = json.loads(CONFIG_FILE.read_text(encoding="utf-8"))
        if not isinstance(raw, dict):
            raise ValueError("invalid config")
        cfg = {
            "link_pomodoro": bool(raw.get("link_pomodoro", True)),
            "manual_lock": bool(raw.get("manual_lock", False)),
            "domains": [
                str(d).strip().lower().lstrip(".")
                for d in (raw.get("domains") or DEFAULT_DOMAINS)
                if str(d).strip()
            ],
            "blocked_today": int(raw.get("blocked_today", 0)),
            "blocked_date": str(raw.get("blocked_date") or today),
        }
        if not cfg["domains"]:
            cfg["domains"] = list(DEFAULT_DOMAINS)
        if cfg["blocked_date"] != today:
            cfg["blocked_today"] = 0
            cfg["blocked_date"] = today
            save_config(cfg)
        return cfg
    except Exception:
        cfg = dict(DEFAULT_CONFIG)
        cfg["blocked_date"] = today
        return cfg


def save_config(cfg: dict[str, Any]) -> None:
    CONFIG_FILE.parent.mkdir(parents=True, exist_ok=True)
    CONFIG_FILE.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def _read_pomodoro() -> dict[str, Any]:
    data: dict[str, Any] = {"state": "work", "running": False}
    if not POMO_STATE_FILE.exists():
        return data
    try:
        loaded = json.loads(POMO_STATE_FILE.read_text(encoding="utf-8"))
        if isinstance(loaded, dict):
            data.update(loaded)
    except Exception:
        pass
    return data


def _read_watcher_pid() -> int | None:
    if not PID_FILE.exists():
        return None
    try:
        pid = int(PID_FILE.read_text(encoding="utf-8").strip())
        if pid <= 0:
            return None
        os.kill(pid, 0)
        return pid
    except Exception:
        return None


def is_watcher_alive() -> bool:
    return _read_watcher_pid() is not None


def matched_domain(url: str, domains: list[str] | None = None) -> str | None:
    raw = (url or "").strip()
    if not raw:
        return None
    if "://" not in raw:
        raw = f"http://{raw}"
    try:
        host = (urlparse(raw).hostname or "").lower().rstrip(".")
    except Exception:
        return None
    if not host:
        return None
    for d in (domains if domains is not None else DEFAULT_DOMAINS):
        dom = d.strip().lower().lstrip(".")
        if not dom:
            continue
        if host == dom or host.endswith("." + dom):
            return dom
    return None


def compute_status() -> dict[str, Any]:
    cfg = load_config()
    pomo = _read_pomodoro()
    pomo_active = bool(cfg["link_pomodoro"] and pomo.get("running") and pomo.get("state") == "work")
    manual_lock = bool(cfg["manual_lock"])
    active = bool(manual_lock or pomo_active)
    reason = "manual" if manual_lock else ("pomodoro" if pomo_active else "off")
    return {
        "active": active,
        "manual_lock": manual_lock,
        "link_pomodoro": bool(cfg["link_pomodoro"]),
        "pomo_active": pomo_active,
        "reason": reason,
        "domains": list(cfg["domains"]),
        "blocked_today": int(cfg["blocked_today"]),
        "watcher_running": is_watcher_alive(),
    }


def _is_chrome_running() -> bool:
    try:
        proc = subprocess.run(
            ["pgrep", "-x", "Google Chrome"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=1.5,
            check=False,
        )
        return proc.returncode == 0
    except Exception:
        return False


def enforce_chrome_once(domains: list[str]) -> list[str]:
    if not _is_chrome_running():
        return []

    list_script = (
        'tell application "Google Chrome"\n'
        'set out to ""\n'
        'set wCount to count of windows\n'
        'repeat with w from 1 to wCount\n'
        '  try\n'
        '    set tCount to count of tabs of window w\n'
        '    repeat with t from 1 to tCount\n'
        '      try\n'
        '        set u to URL of tab t of window w\n'
        '        set out to out & w & (ASCII character 9) & t & (ASCII character 9) & u & linefeed\n'
        '      end try\n'
        '    end repeat\n'
        '  end try\n'
        'end repeat\n'
        'return out\n'
        'end tell'
    )
    try:
        proc = subprocess.run(
            ["osascript", "-e", list_script],
            capture_output=True,
            text=True,
            timeout=3,
            check=False,
        )
        if proc.returncode != 0:
            return []
    except Exception:
        return []

    hits: list[tuple[int, int, str]] = []
    for line in proc.stdout.splitlines():
        parts = line.split("\t", 2)
        if len(parts) != 3:
            continue
        try:
            w_idx = int(parts[0])
            t_idx = int(parts[1])
        except ValueError:
            continue
        dom = matched_domain(parts[2], domains)
        if dom:
            hits.append((w_idx, t_idx, dom))

    if not hits:
        return []

    # Close descending tab index per window so indices never shift
    hits.sort(key=lambda item: (item[0], -item[1]))
    close_lines = ['tell application "Google Chrome"']
    for w_idx, t_idx, _ in hits:
        close_lines.append(f"  try\n    close tab {t_idx} of window {w_idx}\n  end try")
    close_lines.append("end tell")

    try:
        subprocess.run(
            ["osascript", "-e", "\n".join(close_lines)],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=3,
            check=False,
        )
    except Exception:
        return []

    blocked_doms = [d for _, _, d in hits]
    cfg = load_config()
    cfg["blocked_today"] = int(cfg.get("blocked_today", 0)) + len(blocked_doms)
    save_config(cfg)

    unique = ", ".join(dict.fromkeys(blocked_doms))
    notify(f"Bloqueado en Chrome: {unique} (Modo Enfoque)")
    return blocked_doms


def _stop_watcher() -> None:
    pid = _read_watcher_pid()
    if pid is not None:
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
        for _ in range(10):
            try:
                os.kill(pid, 0)
                time.sleep(0.05)
            except OSError:
                break
    try:
        if PID_FILE.exists():
            PID_FILE.unlink()
    except OSError:
        pass


def _start_watcher() -> None:
    if is_watcher_alive():
        return
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    subprocess.Popen(
        [sys.executable, str(Path(__file__).resolve()), "watch"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    for _ in range(12):
        if is_watcher_alive():
            break
        time.sleep(0.05)


def sync() -> dict[str, Any]:
    st = compute_status()
    if st["active"]:
        enforce_chrome_once(st["domains"])
        _start_watcher()
    else:
        _stop_watcher()
    return compute_status()


def watch() -> None:
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    existing = _read_watcher_pid()
    if existing is not None and existing != os.getpid():
        return

    try:
        PID_FILE.write_text(str(os.getpid()), encoding="utf-8")
    except OSError:
        pass

    running = True

    def _handle_stop(signum: int, frame: Any) -> None:
        nonlocal running
        running = False

    signal.signal(signal.SIGTERM, _handle_stop)
    signal.signal(signal.SIGINT, _handle_stop)

    try:
        while running:
            st = compute_status()
            if not st["active"]:
                break
            enforce_chrome_once(st["domains"])
            # Sleep in small chunks for responsive SIGTERM
            for _ in range(15):
                if not running:
                    break
                time.sleep(0.1)
    finally:
        try:
            if PID_FILE.exists() and PID_FILE.read_text(encoding="utf-8").strip() == str(os.getpid()):
                PID_FILE.unlink()
        except OSError:
            pass


def main() -> None:
    cmd = sys.argv[1] if len(sys.argv) > 1 else "status"
    if cmd == "status":
        print(json.dumps(compute_status(), ensure_ascii=False))
    elif cmd == "sync":
        print(json.dumps(sync(), ensure_ascii=False))
    elif cmd == "toggle":
        cfg = load_config()
        cfg["manual_lock"] = not bool(cfg["manual_lock"])
        save_config(cfg)
        st = sync()
        if st["manual_lock"]:
            notify("Modo Lock activado (Chrome)")
        elif st["pomo_active"]:
            notify("Lock manual desactivado (sigue activo por Pomodoro)")
        else:
            notify("Modo Lock desactivado")
        print(json.dumps(st, ensure_ascii=False))
    elif cmd == "toggle-link":
        cfg = load_config()
        cfg["link_pomodoro"] = not bool(cfg["link_pomodoro"])
        save_config(cfg)
        st = sync()
        print(json.dumps(st, ensure_ascii=False))
    elif cmd == "watch":
        watch()
    else:
        print(f"Usage: {sys.argv[0]} [status|sync|toggle|toggle-link|watch]", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
