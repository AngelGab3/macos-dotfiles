#!/usr/bin/env python3
"""Bluetooth Audio, Battery, Output/Mic, Find My Earbuds & Global EQ backend."""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

from common import CACHE_DIR, cached_call, ensure_dirs  # noqa: E402

HOME = Path.home()
EQ_CONFIG_FILE = HOME / ".config" / "sequoia-widgets" / "audio_eq.json"
EQ_PID_FILE = CACHE_DIR / "audio_eq.pid"
EQ_STATUS_FILE = CACHE_DIR / "audio_eq_status.json"
FIND_PID_FILE = Path("/tmp/yt-find-buds.pid")

EQ_FREQS = [64, 125, 250, 500, 1000, 2000, 4000, 8000]

EQ_PRESETS: dict[str, list[float]] = {
    "Standard": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    "Bass Boost": [5.5, 4.5, 2.5, 0.0, -0.5, 0.5, 1.5, 1.0],
    "Clear Voice": [-2.0, -1.0, 0.5, 3.0, 4.5, 3.5, 1.5, 0.0],
    "Immersive": [3.5, 2.0, 0.5, -1.5, 0.5, 2.5, 4.0, 3.5],
    "Custom 1": [3.0, 2.0, 2.0, -2.5, -1.0, 0.5, 4.5, 3.0],
    "Custom 2": [1.5, 1.0, 0.0, 1.0, 2.0, 1.5, 2.5, 2.0],
}

DEFAULT_EQ_CONFIG: dict[str, Any] = {
    "enabled": False,
    "preset": "Standard",
    "bands": list(EQ_PRESETS["Standard"]),
    "custom1": list(EQ_PRESETS["Custom 1"]),
    "custom2": list(EQ_PRESETS["Custom 2"]),
    "target_output": "",
}

VIRTUAL_OUTPUT_NEEDLES = (
    "Microsoft Teams Audio",
    "ZoomAudioDevice",
    "ParrotAudioPlugin",
    "BlackHole 2ch",
)

AUDIO_MINOR_TYPES = {"headset", "headphones", "speaker", "audio", "portable audio", "car audio", "hifi"}


def _sanitize_bands(raw: Any, fallback: list[float]) -> list[float]:
    if not isinstance(raw, list) or len(raw) != 8:
        return list(fallback)
    out: list[float] = []
    for i, val in enumerate(raw):
        try:
            f = float(val)
        except (TypeError, ValueError):
            f = fallback[i]
        out.append(round(max(-12.0, min(12.0, f)), 1))
    return out


def load_eq_config() -> dict[str, Any]:
    EQ_CONFIG_FILE.parent.mkdir(parents=True, exist_ok=True)
    if not EQ_CONFIG_FILE.exists():
        try:
            EQ_CONFIG_FILE.write_text(
                json.dumps(DEFAULT_EQ_CONFIG, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )
        except OSError:
            pass
        return dict(DEFAULT_EQ_CONFIG)
    try:
        raw = json.loads(EQ_CONFIG_FILE.read_text(encoding="utf-8"))
        if not isinstance(raw, dict):
            return dict(DEFAULT_EQ_CONFIG)
        c1 = _sanitize_bands(raw.get("custom1"), EQ_PRESETS["Custom 1"])
        c2 = _sanitize_bands(raw.get("custom2"), EQ_PRESETS["Custom 2"])
        preset = str(raw.get("preset") or "Standard")
        bands = _sanitize_bands(raw.get("bands"), EQ_PRESETS.get(preset, EQ_PRESETS["Standard"]))
        return {
            "enabled": bool(raw.get("enabled", False)),
            "preset": preset,
            "bands": bands,
            "custom1": c1,
            "custom2": c2,
            "target_output": str(raw.get("target_output") or ""),
        }
    except Exception:
        return dict(DEFAULT_EQ_CONFIG)


def _is_eq_running() -> bool:
    if not EQ_PID_FILE.exists():
        return False
    try:
        pid = int(EQ_PID_FILE.read_text(encoding="utf-8").strip())
        if pid <= 0:
            return False
        os.kill(pid, 0)
        return True
    except Exception:
        return False


def _read_eq_status() -> dict[str, Any]:
    if not EQ_STATUS_FILE.exists():
        return {"mic_denied": False, "error": ""}
    try:
        raw = json.loads(EQ_STATUS_FILE.read_text(encoding="utf-8"))
        if isinstance(raw, dict):
            return {
                "mic_denied": bool(raw.get("mic_denied", False)),
                "error": str(raw.get("error") or ""),
            }
    except Exception:
        pass
    return {"mic_denied": False, "error": ""}


def _get_finding_mode() -> str:
    if not FIND_PID_FILE.exists():
        return ""
    try:
        lines = FIND_PID_FILE.read_text(encoding="utf-8").strip().splitlines()
        if len(lines) < 2:
            return ""
        pid = int(lines[0].strip())
        mode = lines[1].strip()
        os.kill(pid, 0)
        return mode if mode in ("left", "right", "both") else ""
    except Exception:
        return ""


def _parse_bt_entry(entry: dict[str, Any], connected: bool) -> dict[str, Any] | None:
    if not isinstance(entry, dict) or not entry:
        return None
    name, info = next(iter(entry.items()))
    if not isinstance(info, dict):
        return None
    minor = str(info.get("device_minorType") or "")
    services = str(info.get("device_services") or "")
    is_audio = minor.lower() in AUDIO_MINOR_TYPES or "A2DP" in services.upper()
    if not is_audio:
        return None
    addr = str(info.get("device_address") or "").strip()
    if not addr:
        return None
    return {
        "name": str(name).strip(),
        "address": addr,
        "minor_type": minor or "Audio",
        "connected": connected,
        "battery": None,
    }


def _fetch_bt_devices() -> list[dict[str, Any]]:
    try:
        proc = subprocess.run(
            ["system_profiler", "-json", "SPBluetoothDataType"],
            capture_output=True, text=True, timeout=8, check=False,
        )
        if proc.returncode != 0 or not proc.stdout.strip():
            return []
        payload = json.loads(proc.stdout)
        blocks = payload.get("SPBluetoothDataType") or []
        if not blocks:
            return []
        bt = blocks[0]
        devices: list[dict[str, Any]] = []
        seen_addrs: set[str] = set()

        for key, conn in (("device_connected", True), ("device_not_connected", False)):
            raw_list = bt.get(key) or []
            if not isinstance(raw_list, list):
                continue
            for item in raw_list:
                parsed = _parse_bt_entry(item, connected=conn)
                if parsed and parsed["address"] not in seen_addrs:
                    seen_addrs.add(parsed["address"])
                    devices.append(parsed)

        devices.sort(key=lambda d: (0 if d["connected"] else 1, d["name"].lower()))
        return devices
    except Exception:
        return []


def _fetch_bt_batteries() -> dict[str, int]:
    batteries: dict[str, int] = {}
    try:
        proc = subprocess.run(
            ["pmset", "-g", "accps"],
            capture_output=True, text=True, timeout=2, check=False,
        )
        if proc.returncode != 0:
            return batteries
        for line in proc.stdout.splitlines():
            if "InternalBattery" in line:
                continue
            m = re.match(r"^\s*-(.+?)\s+\(id=\d+\)\s+(\d+)%", line)
            if m:
                name = m.group(1).strip()
                pct = max(0, min(100, int(m.group(2))))
                batteries[name.lower()] = pct
    except Exception:
        pass
    return batteries


def _switch_audio_bin() -> str:
    hb = Path("/opt/homebrew/bin/SwitchAudioSource")
    if hb.exists():
        return str(hb)
    return "SwitchAudioSource"


def _fetch_coreaudio_io() -> dict[str, Any]:
    sas = _switch_audio_bin()
    all_outputs: list[str] = []
    cur_output = ""
    cur_input = ""
    try:
        p = subprocess.run([sas, "-a", "-t", "output"], capture_output=True, text=True, timeout=2, check=False)
        if p.returncode == 0:
            all_outputs = [ln.strip() for ln in p.stdout.splitlines() if ln.strip()]
    except Exception:
        pass
    try:
        p = subprocess.run([sas, "-c", "-t", "output"], capture_output=True, text=True, timeout=2, check=False)
        if p.returncode == 0:
            cur_output = p.stdout.strip()
    except Exception:
        pass
    try:
        p = subprocess.run([sas, "-c", "-t", "input"], capture_output=True, text=True, timeout=2, check=False)
        if p.returncode == 0:
            cur_input = p.stdout.strip()
    except Exception:
        pass

    blackhole_installed = any(o == "BlackHole 2ch" for o in all_outputs)
    physical_outputs = [
        o for o in all_outputs
        if not any(v in o for v in VIRTUAL_OUTPUT_NEEDLES)
    ]
    mic_locked = ("macbook" in cur_input.lower()) or ("built-in" in cur_input.lower())
    return {
        "outputs": physical_outputs,
        "current_output": cur_output,
        "current_input": cur_input,
        "mic_locked": mic_locked,
        "blackhole_installed": blackhole_installed,
    }


def fetch_audio(force_bt: bool = False) -> dict[str, Any]:
    ensure_dirs()
    bt_devices = cached_call("bt_devices", 15, _fetch_bt_devices, force=force_bt)
    batteries = _fetch_bt_batteries()
    io = _fetch_coreaudio_io()
    eq = load_eq_config()
    eq_running = _is_eq_running()
    eq_status = _read_eq_status()

    # Attach live battery percentages to matching BT devices
    enriched: list[dict[str, Any]] = []
    for d in bt_devices:
        item = dict(d)
        pct = batteries.get(item["name"].lower())
        if pct is None:
            # Fuzzy fallback: substring match
            dlow = item["name"].lower()
            for bname, bpct in batteries.items():
                if dlow in bname or bname in dlow:
                    pct = bpct
                    break
        item["battery"] = pct
        enriched.append(item)

    # Determine active output device name & battery
    raw_cur_out = io["current_output"]
    if raw_cur_out == "BlackHole 2ch" and eq["target_output"]:
        effective_output = eq["target_output"]
    elif raw_cur_out == "BlackHole 2ch" and io["outputs"]:
        effective_output = io["outputs"][0]
    else:
        effective_output = raw_cur_out or (io["outputs"][0] if io["outputs"] else "Sin salida")

    active_battery: int | None = None
    active_bt = next((d for d in enriched if d["connected"] and d["name"].lower() == effective_output.lower()), None)
    if active_bt is None:
        active_bt = next((d for d in enriched if d["connected"] and d["battery"] is not None), None)
    if active_bt is not None:
        active_battery = active_bt["battery"]

    return {
        "active_device": effective_output,
        "active_battery": active_battery,
        "bt_devices": enriched,
        "outputs": io["outputs"],
        "current_output": effective_output,
        "current_input": io["current_input"],
        "mic_locked": io["mic_locked"],
        "blackhole_installed": io["blackhole_installed"],
        "eq": {
            "enabled": eq["enabled"],
            "running": eq_running,
            "preset": eq["preset"],
            "bands": eq["bands"],
            "custom1": eq["custom1"],
            "custom2": eq["custom2"],
            "target_output": eq["target_output"] or effective_output,
            "mic_denied": eq_status["mic_denied"],
            "error": eq_status["error"],
        },
        "finding": _get_finding_mode(),
    }


def main() -> None:
    force = "--force" in sys.argv[1:]
    print(json.dumps(fetch_audio(force_bt=force), ensure_ascii=False))


if __name__ == "__main__":
    main()
