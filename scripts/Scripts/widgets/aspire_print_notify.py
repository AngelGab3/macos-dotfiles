#!/usr/bin/env python3
"""Notificador ligero de macOS para trabajos de impresión en la Acer Aspire (DCPT310)."""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ASPIRE_HOSTS = (
    "192.168.100.54:631",
    "100.126.202.25:631",
    "Aspire.local:631",
    "aspire:631",
)
QUEUE_NAME = "DCPT310"
STATE_FILE = Path.home() / ".cache" / "sequoia-widgets" / "aspire_print_notify.json"
JOB_LINE_RE = re.compile(r"^(DCPT310(?:_Rapida)?)-(\d+)\s+(\S+)\s+(\d+)\b")
JOB_NAME_RE = re.compile(r"job-name\s+\([^)]+\)\s*=\s*(.+)")
MAX_NOTIFICATIONS_PER_RUN = 3


def format_size(num_bytes: int) -> str:
    if num_bytes >= 1024 * 1024:
        return f"{num_bytes / (1024 * 1024):.1f} MB"
    if num_bytes >= 1024:
        return f"{round(num_bytes / 1024)} KB"
    return f"{num_bytes} B"


def queue_title(queue: str) -> str:
    if queue == "DCPT310_Rapida":
        return "Brother DCP-T310 Rápida · Aspire"
    return "Brother DCP-T310 · Aspire"


def parse_jobs(output: str) -> list[tuple[str, int, str, int]]:
    jobs: list[tuple[str, int, str, int]] = []
    for raw_line in output.splitlines():
        line = raw_line.strip()
        m = JOB_LINE_RE.match(line)
        if not m:
            continue
        queue = m.group(1)
        job_id = int(m.group(2))
        user = m.group(3)
        size_bytes = int(m.group(4))
        jobs.append((queue, job_id, user, size_bytes))
    jobs.sort(key=lambda item: item[1])
    return jobs


def fetch_aspire_jobs() -> tuple[str | None, list[tuple[str, int, str, int]] | None]:
    env = os.environ.copy()
    env["LC_ALL"] = "C"
    for host in ASPIRE_HOSTS:
        try:
            res = subprocess.run(
                ["/usr/bin/lpstat", "-h", host, "-W", "all", "-o"],
                env=env,
                capture_output=True,
                text=True,
                timeout=2.5,
                check=False,
            )
        except (subprocess.TimeoutExpired, OSError):
            continue
        if res.returncode == 0:
            return host, parse_jobs(res.stdout)
    return None, None


def fetch_job_name(host: str, job_id: int) -> str:
    env = os.environ.copy()
    env["LC_ALL"] = "C"
    try:
        res = subprocess.run(
            [
                "/usr/bin/ipptool",
                "-tv",
                f"ipp://{host}/jobs/{job_id}",
                "get-job-attributes.test",
            ],
            env=env,
            capture_output=True,
            text=True,
            timeout=2.0,
            check=False,
        )
    except (subprocess.TimeoutExpired, OSError):
        return ""
    if res.returncode != 0:
        return ""
    for line in res.stdout.splitlines():
        m = JOB_NAME_RE.search(line)
        if m:
            val = m.group(1).strip()
            if val and val.lower() not in {"withheld", "no-value", "unknown", "desconocido"}:
                return val
    return ""


def send_notification(title: str, subtitle: str, body: str, sound: str = "Glass") -> bool:
    script = (
        "on run argv\n"
        "  display notification (item 3 of argv) "
        "with title (item 1 of argv) "
        "subtitle (item 2 of argv) "
        "sound name (item 4 of argv)\n"
        "end run"
    )
    try:
        res = subprocess.run(
            ["/usr/bin/osascript", "-e", script, title, subtitle, body, sound],
            capture_output=True,
            text=True,
            timeout=4.0,
            check=False,
        )
        return res.returncode == 0
    except (subprocess.TimeoutExpired, OSError):
        return False


def load_state() -> int | None:
    if not STATE_FILE.is_file():
        return None
    try:
        data = json.loads(STATE_FILE.read_text(encoding="utf-8"))
        val = data.get("last_job_id")
        return int(val) if isinstance(val, int) or (isinstance(val, str) and val.isdigit()) else None
    except (OSError, json.JSONDecodeError, ValueError):
        return None


def save_state(last_job_id: int) -> None:
    STATE_FILE.parent.mkdir(parents=True, exist_ok=True)
    tmp = STATE_FILE.with_suffix(".tmp")
    tmp.write_text(json.dumps({"last_job_id": last_job_id}) + "\n", encoding="utf-8")
    tmp.replace(STATE_FILE)


def main() -> int:
    if "--test" in sys.argv[1:]:
        ok = send_notification(
            "Brother DCP-T310 · Aspire",
            "Notificador activo",
            "Notificaciones de impresión activas (DCPT310)",
            "Glass",
        )
        return 0 if ok else 1

    host, jobs = fetch_aspire_jobs()
    if host is None or jobs is None:
        return 0

    if not jobs:
        if load_state() is None:
            save_state(0)
        return 0

    max_job_id = jobs[-1][1]
    last_job_id = load_state()

    # Primera ejecución: sembrar el último ID sin notificar el historial antiguo
    if last_job_id is None:
        save_state(max_job_id)
        return 0

    # Si CUPS reinició la numeración de trabajos
    if max_job_id < last_job_id:
        save_state(max_job_id)
        return 0

    new_jobs = [job for job in jobs if job[1] > last_job_id]
    if not new_jobs:
        return 0

    for queue, job_id, user, size_bytes in new_jobs[-MAX_NOTIFICATIONS_PER_RUN:]:
        job_name = fetch_job_name(host, job_id)
        size_label = format_size(size_bytes)
        body = f"{job_name} ({size_label})" if job_name else f"Nuevo trabajo de impresión ({size_label})"
        send_notification(
            queue_title(queue),
            f"Trabajo #{job_id} · {user}",
            body,
            "Glass",
        )

    save_state(max_job_id)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
