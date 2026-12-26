#!/usr/bin/env python3
"""Left rail backend: Pomodoro, Notion Calendar, Tasks, Hardware/MIDI/Compute."""
from __future__ import annotations

import datetime as dt
import glob
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path
from typing import Any

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

from common import CACHE_DIR, cached_call, ensure_dirs, expand_path, load_config, load_theme  # noqa: E402

SPANISH_DAYS = ["Lun", "Mar", "Mié", "Jue", "Vie", "Sáb", "Dom"]
SPANISH_MONTHS = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"]


def get_reading_mode() -> bool:
    try:
        import Quartz  # type: ignore
        return bool(Quartz.CGDisplayUsesForceToGray())
    except Exception:
        return False


def get_pomodoro() -> dict[str, Any]:
    state_file = Path("/tmp/pomodoro_state.json")
    data = {
        "state": "work",
        "remaining": 25 * 60,
        "running": False,
        "cycles": 0,
    }
    if state_file.exists():
        try:
            loaded = json.loads(state_file.read_text(encoding="utf-8"))
            if isinstance(loaded, dict):
                data.update(loaded)
        except Exception:
            pass

    if data.get("running"):
        try:
            subprocess.run(
                ["python3", str(Path.home() / "Scripts" / "pomodoro.py"), "status"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=2,
                check=False,
            )
            loaded = json.loads(state_file.read_text(encoding="utf-8"))
            if isinstance(loaded, dict):
                data.update(loaded)
        except Exception:
            pass

    remaining = max(0, int(data.get("remaining", 0)))
    mins, secs = divmod(remaining, 60)

    lock_status: dict[str, Any] = {
        "active": False,
        "manual_lock": False,
        "link_pomodoro": True,
        "pomo_active": False,
        "reason": "off",
        "blocked_today": 0,
        "watcher_running": False,
    }
    try:
        scripts_root = str(Path.home() / "Scripts")
        if scripts_root not in sys.path:
            sys.path.insert(0, scripts_root)
        import social_lock  # type: ignore

        lock_status = social_lock.compute_status()
        if bool(lock_status.get("active")) != bool(lock_status.get("watcher_running")):
            subprocess.Popen(
                [sys.executable, str(Path.home() / "Scripts" / "social_lock.py"), "sync"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
    except Exception:
        pass

    return {
        "state": str(data.get("state", "work")),
        "running": bool(data.get("running", False)),
        "remaining": remaining,
        "remaining_fmt": f"{mins:02d}:{secs:02d}",
        "cycles": int(data.get("cycles", 0)),
        "cycles_interval": int(data.get("cycles_interval", 4)),
        "reading_mode": get_reading_mode(),
        "social_lock": lock_status,
    }


def _day_label(d: dt.date, today: dt.date) -> str:
    delta = (d - today).days
    if delta == 0:
        return "Hoy"
    if delta == 1:
        return "Mañana"
    return f"{SPANISH_DAYS[d.weekday()]} {d.day} {SPANISH_MONTHS[d.month - 1]}"


def _parse_ics_dt(raw: str) -> tuple[dt.datetime, bool] | None:
    raw = raw.strip()
    if re.fullmatch(r"\d{8}", raw):
        return dt.datetime.strptime(raw, "%Y%m%d"), True
    if re.fullmatch(r"\d{8}T\d{6}Z", raw):
        parsed = dt.datetime.strptime(raw, "%Y%m%dT%H%M%SZ").replace(tzinfo=dt.timezone.utc)
        return parsed.astimezone().replace(tzinfo=None), False
    if re.fullmatch(r"\d{8}T\d{6}", raw):
        return dt.datetime.strptime(raw, "%Y%m%dT%H%M%S"), False
    return None


def _fetch_ics_events(urls: list[str], start: dt.datetime, end: dt.datetime) -> list[dict[str, Any]]:
    events: list[dict[str, Any]] = []
    today = start.date()
    for url in urls:
        if not url or not isinstance(url, str):
            continue
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "SequoiaWidgets/1.0"})
            with urllib.request.urlopen(req, timeout=8) as resp:
                text = resp.read().decode("utf-8", errors="replace")
        except Exception:
            continue
        unfolded = re.sub(r"\r?\n[ \t]", "", text)
        for block in unfolded.split("BEGIN:VEVENT")[1:]:
            body = block.split("END:VEVENT", 1)[0]
            summary = ""
            dtstart_raw = ""
            dtend_raw = ""
            for line in body.splitlines():
                if line.startswith("SUMMARY:"):
                    summary = line.split(":", 1)[1].replace("\\,", ",").replace("\\;", ";").strip()
                elif line.startswith("DTSTART"):
                    dtstart_raw = line.split(":", 1)[1].strip()
                elif line.startswith("DTEND"):
                    dtend_raw = line.split(":", 1)[1].strip()
            parsed = _parse_ics_dt(dtstart_raw)
            if not summary or not parsed:
                continue
            ev_start, all_day = parsed
            if not (start <= ev_start <= end):
                continue
            ev_end = None
            if dtend_raw:
                pe = _parse_ics_dt(dtend_raw)
                if pe:
                    ev_end = pe[0]
            events.append({
                "title": summary,
                "start": ev_start.isoformat(),
                "end": ev_end.isoformat() if ev_end else "",
                "day_label": _day_label(ev_start.date(), today),
                "time_label": "Todo el día" if all_day else ev_start.strftime("%H:%M"),
                "calendar": "ICS",
                "all_day": all_day,
            })
    return events


def _fetch_notion_db_events(token: str, db_id: str, start: dt.datetime, end: dt.datetime) -> list[dict[str, Any]]:
    if not token or not db_id:
        return []
    url = f"https://api.notion.com/v1/databases/{db_id}/query"
    payload = json.dumps({"page_size": 25}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=payload,
        method="POST",
        headers={
            "Authorization": f"Bearer {token}",
            "Notion-Version": "2022-06-28",
            "Content-Type": "application/json",
        },
    )
    events: list[dict[str, Any]] = []
    today = start.date()
    try:
        with urllib.request.urlopen(req, timeout=8) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        for page in data.get("results", []):
            props = page.get("properties", {})
            title = ""
            date_str = ""
            for pval in props.values():
                ptype = pval.get("type")
                if ptype == "title" and not title:
                    title = "".join(t.get("plain_text", "") for t in pval.get("title", []))
                elif ptype == "date" and pval.get("date") and not date_str:
                    date_str = pval["date"].get("start", "")
            if not title or not date_str:
                continue
            try:
                all_day = len(date_str) == 10
                if all_day:
                    ev_start = dt.datetime.strptime(date_str, "%Y-%m-%d")
                else:
                    ev_start = dt.datetime.fromisoformat(date_str.replace("Z", "+00:00")).astimezone().replace(tzinfo=None)
            except Exception:
                continue
            if start <= ev_start <= end:
                events.append({
                    "title": title,
                    "start": ev_start.isoformat(),
                    "end": "",
                    "day_label": _day_label(ev_start.date(), today),
                    "time_label": "Todo el día" if all_day else ev_start.strftime("%H:%M"),
                    "calendar": "Notion",
                    "all_day": all_day,
                })
    except Exception:
        pass
    return events


def _fetch_macos_calendar(excluded: list[str], days_ahead: int = 5) -> list[dict[str, Any]]:
    excl_items = ", ".join(f'"{name}"' for name in excluded)
    script = f'''
set nowDate to (current date)
set startDate to nowDate - (time of nowDate)
set endDate to startDate + ({days_ahead} * days)
set outList to {{}}
set excludedCals to {{{excl_items}}}
tell application "Calendar"
    repeat with c in calendars
        set calName to name of c
        if calName is not in excludedCals then
            try
                set evs to (every event of c whose start date ≥ startDate and start date ≤ endDate)
                repeat with e in evs
                    set end of outList to (calName & "||" & (summary of e) & "||" & ((start date of e) as «class isot» as string) & "||" & ((end date of e) as «class isot» as string))
                end repeat
            end try
        end if
    end repeat
end tell
set AppleScript's text item delimiters to linefeed
return outList as text
'''
    events: list[dict[str, Any]] = []
    today = dt.date.today()
    try:
        proc = subprocess.run(
            ["osascript", "-e", script],
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        if proc.returncode != 0:
            return []
        for line in proc.stdout.splitlines():
            parts = line.split("||")
            if len(parts) < 4:
                continue
            cal_name, summary, start_raw, end_raw = (p.strip() for p in parts[:4])
            if not summary:
                continue
            try:
                ev_start = dt.datetime.fromisoformat(start_raw)
                ev_end = dt.datetime.fromisoformat(end_raw) if end_raw else None
            except Exception:
                continue
            all_day = ev_start.hour == 0 and ev_start.minute == 0 and (
                ev_end is not None and (ev_end - ev_start).total_seconds() >= 86390
            )
            events.append({
                "title": summary,
                "start": ev_start.isoformat(),
                "end": ev_end.isoformat() if ev_end else "",
                "day_label": _day_label(ev_start.date(), today),
                "time_label": "Todo el día" if all_day else ev_start.strftime("%H:%M"),
                "calendar": cal_name,
                "all_day": all_day,
            })
    except Exception:
        return []
    return events


def fetch_calendar(cfg: dict[str, Any]) -> dict[str, Any]:
    now = dt.datetime.now()
    start = now.replace(hour=0, minute=0, second=0, microsecond=0)
    end = start + dt.timedelta(days=5)
    events: list[dict[str, Any]] = []
    sources: list[str] = []

    ics_urls = cfg.get("ics_urls") or []
    if ics_urls:
        ics_evs = _fetch_ics_events(ics_urls, start, end)
        events.extend(ics_evs)
        sources.append("ICS")

    token = str(cfg.get("notion_token") or "")
    db_id = str(cfg.get("notion_database_id") or "")
    if token and db_id:
        n_evs = _fetch_notion_db_events(token, db_id, start, end)
        events.extend(n_evs)
        sources.append("Notion API")

    mac_evs = _fetch_macos_calendar(cfg.get("excluded_calendars") or [], days_ahead=5)
    events.extend(mac_evs)
    sources.append("Calendar")

    seen: set[tuple[str, str]] = set()
    unique: list[dict[str, Any]] = []
    for ev in sorted(events, key=lambda x: x["start"]):
        key = (ev["title"].lower(), ev["start"][:16])
        if key in seen:
            continue
        seen.add(key)
        unique.append(ev)

    return {
        "events": unique[:5],
        "total_events": len(unique),
        "source_label": " · ".join(sources),
        "notion_configured": bool(ics_urls or (token and db_id)),
        "updated_at": now.strftime("%H:%M"),
    }


def fetch_tasks(cfg: dict[str, Any]) -> dict[str, Any]:
    notes_dir = expand_path(cfg.get("notes_dir", "~/Notes/diario"))
    notes_root = expand_path(cfg.get("notes_root", "~/Notes"))
    open_tasks: list[dict[str, str]] = []
    done_count = 0
    active_file = str(notes_dir / f"{dt.date.today().isoformat()}.md")

    candidates: list[Path] = []
    if notes_dir.exists():
        md_files = sorted(notes_dir.glob("*.md"), key=lambda p: p.stat().st_mtime, reverse=True)
        if md_files:
            active_file = str(md_files[0])
            candidates.extend(md_files[:3])
    if notes_root.exists():
        root_mds = sorted(notes_root.glob("*.md"), key=lambda p: p.stat().st_mtime, reverse=True)
        candidates.extend(root_mds[:3])

    todo_re = re.compile(r"^\s*[-*]\s+\[\s\]\s+(.+)$")
    done_re = re.compile(r"^\s*[-*]\s+\[[xX]\]\s+(.+)$")

    for path in candidates:
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        for line in text.splitlines():
            m_todo = todo_re.match(line)
            if m_todo:
                open_tasks.append({"text": m_todo.group(1).strip(), "file": path.name})
            elif done_re.match(line):
                done_count += 1

    return {
        "open": open_tasks[:5],
        "open_total": len(open_tasks),
        "done_count": done_count,
        "active_file": active_file,
    }


def get_midi_devices() -> list[str]:
    midi_bin = SCRIPT_DIR / "midi_devices"
    if midi_bin.exists() and os.access(midi_bin, os.X_OK):
        try:
            proc = subprocess.run([str(midi_bin)], capture_output=True, text=True, timeout=2, check=False)
            if proc.returncode == 0:
                data = json.loads(proc.stdout.strip() or "[]")
                if isinstance(data, list):
                    return [str(x) for x in data]
        except Exception:
            pass
    return []


def get_serial_ports() -> list[str]:
    patterns = ["/dev/cu.usb*", "/dev/cu.SLAB*", "/dev/cu.wchusbserial*"]
    ports: list[str] = []
    for pat in patterns:
        for path in sorted(glob.glob(pat)):
            name = Path(path).name.replace("cu.", "")
            if name not in ports:
                ports.append(name)
    return ports


def get_network_ip() -> dict[str, str]:
    for iface, label in [("en0", "Wi-Fi"), ("en1", "LAN"), ("en2", "LAN"), ("en3", "LAN"), ("en4", "LAN"), ("en5", "LAN")]:
        try:
            proc = subprocess.run(
                ["ipconfig", "getifaddr", iface],
                capture_output=True, text=True, timeout=1.5, check=False,
            )
            ip = proc.stdout.strip()
            if proc.returncode == 0 and re.fullmatch(r"\d{1,3}(?:\.\d{1,3}){3}", ip):
                return {"ip": ip, "iface": label, "dev": iface}
        except Exception:
            continue
    try:
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.settimeout(0.5)
        sock.connect(("1.1.1.1", 80))
        ip = sock.getsockname()[0]
        sock.close()
        if ip and not ip.startswith("127."):
            dev = ""
            try:
                rt = subprocess.run(
                    ["route", "-n", "get", "default"],
                    capture_output=True, text=True, timeout=1.5, check=False,
                )
                if rt.returncode == 0:
                    m = re.search(r"interface:\s+(\S+)", rt.stdout)
                    if m:
                        dev = m.group(1).strip()
            except Exception:
                pass
            return {"ip": ip, "iface": "Red", "dev": dev}
    except Exception:
        pass
    return {"ip": "", "iface": "Sin red", "dev": ""}


def _fmt_rate(bps: float) -> str:
    if bps < 1024:
        return f"{int(round(bps))} B/s"
    if bps < 1024 * 10:
        return f"{bps / 1024:.1f} KB/s"
    if bps < 1024 * 1024:
        return f"{bps / 1024:.0f} KB/s"
    return f"{bps / (1024 * 1024):.1f} MB/s"


def get_network_speed(dev: str) -> dict[str, Any]:
    ensure_dirs()
    rx_bps = 0.0
    tx_bps = 0.0
    now = time.time()

    if dev:
        try:
            proc = subprocess.run(
                ["netstat", "-ibn", "-I", dev],
                capture_output=True, text=True, timeout=1.5, check=False,
            )
            if proc.returncode == 0:
                ibytes = None
                obytes = None
                for line in proc.stdout.splitlines()[1:]:
                    parts = line.split()
                    if len(parts) >= 10 and parts[2].startswith("<Link#"):
                        ibytes = int(parts[-5])
                        obytes = int(parts[-2])
                        break
                if ibytes is not None and obytes is not None:
                    rate_file = CACHE_DIR / "net_rate.json"
                    if rate_file.exists():
                        try:
                            prev = json.loads(rate_file.read_text(encoding="utf-8"))
                            if isinstance(prev, dict) and prev.get("dev") == dev:
                                dt_sec = now - float(prev.get("ts", 0))
                                prev_rx = int(prev.get("rx", 0))
                                prev_tx = int(prev.get("tx", 0))
                                if 0.5 <= dt_sec <= 120 and ibytes >= prev_rx and obytes >= prev_tx:
                                    rx_bps = (ibytes - prev_rx) / dt_sec
                                    tx_bps = (obytes - prev_tx) / dt_sec
                        except Exception:
                            pass
                    try:
                        rate_file.write_text(
                            json.dumps({"ts": now, "dev": dev, "rx": ibytes, "tx": obytes}),
                            encoding="utf-8",
                        )
                    except OSError:
                        pass
        except Exception:
            pass

    speedtest_data: dict[str, Any] = {}
    st_file = CACHE_DIR / "speedtest.json"
    if st_file.exists():
        try:
            raw_st = json.loads(st_file.read_text(encoding="utf-8"))
            if isinstance(raw_st, dict):
                speedtest_data = raw_st
                if speedtest_data.get("running") and (now - float(speedtest_data.get("started_at", 0))) > 45:
                    speedtest_data["running"] = False
        except Exception:
            speedtest_data = {}

    return {
        "rx_bps": round(rx_bps, 1),
        "tx_bps": round(tx_bps, 1),
        "rx_text": _fmt_rate(rx_bps),
        "tx_text": _fmt_rate(tx_bps),
        "speedtest": speedtest_data,
    }


def get_disk() -> dict[str, Any]:
    try:
        usage = shutil.disk_usage("/")
        total_gb = usage.total / (1024 ** 3)
        used_gb = usage.used / (1024 ** 3)
        free_gb = usage.free / (1024 ** 3)
        pct = int(round((usage.used / usage.total) * 100)) if usage.total else 0
        return {
            "used_gb": round(used_gb, 1),
            "total_gb": round(total_gb, 0),
            "free_gb": round(free_gb, 1),
            "pct": pct,
        }
    except Exception:
        return {"used_gb": 0.0, "total_gb": 0.0, "free_gb": 0.0, "pct": 0}


def _update_metrics_history(cpu_pct: float, mem_pct: int) -> tuple[list[float], list[int]]:
    ensure_dirs()
    hist_file = CACHE_DIR / "metrics_history.json"
    cpu_hist: list[float] = []
    mem_hist: list[int] = []
    if hist_file.exists():
        try:
            data = json.loads(hist_file.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                cpu_hist = [float(x) for x in data.get("cpu", [])]
                mem_hist = [int(x) for x in data.get("mem", [])]
        except Exception:
            pass
    if not cpu_hist:
        cpu_hist = [cpu_pct] * 6
    if not mem_hist:
        mem_hist = [mem_pct] * 6
    cpu_hist.append(cpu_pct)
    mem_hist.append(mem_pct)
    cpu_hist = cpu_hist[-24:]
    mem_hist = mem_hist[-24:]
    try:
        hist_file.write_text(json.dumps({"cpu": cpu_hist, "mem": mem_hist}), encoding="utf-8")
    except OSError:
        pass
    return cpu_hist, mem_hist


def get_compute() -> dict[str, Any]:
    cpu_pct = 0.0
    ncpu = os.cpu_count() or 8
    try:
        load1 = os.getloadavg()[0]
        cpu_pct = min(100.0, round((load1 / ncpu) * 100.0, 1))
    except Exception:
        pass

    mem_total_gb = 16.0
    mem_used_gb = 0.0
    try:
        tot_bytes = int(subprocess.check_output(["sysctl", "-n", "hw.memsize"], text=True, timeout=2).strip())
        mem_total_gb = tot_bytes / (1024 ** 3)
        vm = subprocess.check_output(["vm_stat"], text=True, timeout=2)
        page_size = 16384
        m_ps = re.search(r"page size of (\d+) bytes", vm)
        if m_ps:
            page_size = int(m_ps.group(1))
        stats: dict[str, int] = {}
        for line in vm.splitlines():
            m = re.match(r"(.+?):\s+(\d+)\.", line)
            if m:
                stats[m.group(1).strip()] = int(m.group(2))
        used_pages = (
            stats.get("Pages active", 0)
            + stats.get("Pages wired down", 0)
            + stats.get("Pages occupied by compressor", 0)
        )
        mem_used_gb = (used_pages * page_size) / (1024 ** 3)
    except Exception:
        pass

    mem_pct = min(100, int(round((mem_used_gb / mem_total_gb) * 100))) if mem_total_gb else 0

    swap_total_mb = 0.0
    swap_used_mb = 0.0
    try:
        sw = subprocess.check_output(["sysctl", "-n", "vm.swapusage"], text=True, timeout=2)
        m_tot = re.search(r"total\s*=\s*([0-9.]+)([MG])", sw)
        m_used = re.search(r"used\s*=\s*([0-9.]+)([MG])", sw)
        if m_tot:
            val = float(m_tot.group(1))
            swap_total_mb = val * 1024.0 if m_tot.group(2) == "G" else val
        if m_used:
            val = float(m_used.group(1))
            swap_used_mb = val * 1024.0 if m_used.group(2) == "G" else val
    except Exception:
        pass
    swap_pct = min(100, int(round((swap_used_mb / swap_total_mb) * 100))) if swap_total_mb > 0 else 0

    uptime_str = "--"
    try:
        bt = subprocess.check_output(["sysctl", "-n", "kern.boottime"], text=True, timeout=2)
        m_sec = re.search(r"sec\s*=\s*(\d+)", bt)
        if m_sec:
            elapsed = max(0, int(time.time()) - int(m_sec.group(1)))
            days, rem = divmod(elapsed, 86400)
            hours, rem = divmod(rem, 3600)
            mins = rem // 60
            if days > 0:
                uptime_str = f"{days}d {hours}h"
            elif hours > 0:
                uptime_str = f"{hours}h {mins}m"
            else:
                uptime_str = f"{mins}m"
    except Exception:
        pass

    targets = [
        ("pdflatex", "LaTeX"),
        ("xelatex", "XeLaTeX"),
        ("lualatex", "LuaLaTeX"),
        ("typst", "Typst"),
        ("tinymist", "Tinymist"),
        ("nvim", "Neovim"),
        ("flutter", "Flutter"),
        ("piano-studio", "Piano"),
        ("jupyter", "Jupyter"),
    ]
    active_tools: list[str] = []
    heavy_python = False
    try:
        ps = subprocess.run(
            ["ps", "-A", "-o", "%cpu,comm,args"],
            capture_output=True, text=True, timeout=2, check=False,
        )
        if ps.returncode == 0:
            for line in ps.stdout.splitlines()[1:]:
                low = line.lower()
                parts = line.split(None, 2)
                if len(parts) < 2:
                    continue
                try:
                    pcpu = float(parts[0])
                except ValueError:
                    pcpu = 0.0
                if "python" in low and pcpu >= 15.0 and "fetch_" not in low:
                    heavy_python = True
                for needle, label in targets:
                    if needle in low and label not in active_tools:
                        active_tools.append(label)
    except Exception:
        pass
    if heavy_python and "Python CPU" not in active_tools:
        active_tools.insert(0, "Python CPU")

    cpu_history, mem_history = _update_metrics_history(cpu_pct, mem_pct)
    return {
        "cpu_pct": cpu_pct,
        "mem_used_gb": round(mem_used_gb, 1),
        "mem_total_gb": round(mem_total_gb, 0),
        "mem_pct": mem_pct,
        "swap_used_mb": round(swap_used_mb, 0),
        "swap_total_mb": round(swap_total_mb, 0),
        "swap_pct": swap_pct,
        "uptime": uptime_str,
        "cpu_history": cpu_history,
        "mem_history": mem_history,
        "active_tools": active_tools[:5],
    }


def fetch_hardware() -> dict[str, Any]:
    net = get_network_ip()
    return {
        "serial": get_serial_ports(),
        "midi": get_midi_devices(),
        "network": net,
        "net_speed": get_network_speed(net.get("dev", "")),
        "disk": get_disk(),
        "compute": get_compute(),
    }


def main() -> None:
    args = sys.argv[1:]
    force_mod = ""
    if "--force" in args:
        i = args.index("--force")
        if i + 1 < len(args):
            force_mod = args[i + 1]

    cfg = load_config()
    now = dt.datetime.now()
    out = {
        "theme": load_theme(),
        "clock": {
            "time": now.strftime("%H:%M"),
            "date": f"{SPANISH_DAYS[now.weekday()]} {now.day} {SPANISH_MONTHS[now.month - 1]}",
        },
        "pomodoro": get_pomodoro(),
        "calendar": cached_call(
            "calendar",
            300,
            lambda: fetch_calendar(cfg),
            force=(force_mod in ("calendar", "all")),
        ),
        "tasks": cached_call(
            "tasks",
            30,
            lambda: fetch_tasks(cfg),
            force=(force_mod in ("tasks", "all")),
        ),
        "hardware": cached_call(
            "hardware",
            4,
            fetch_hardware,
            force=(force_mod in ("hardware", "all")),
        ),
    }
    print(json.dumps(out, ensure_ascii=False))


if __name__ == "__main__":
    main()
