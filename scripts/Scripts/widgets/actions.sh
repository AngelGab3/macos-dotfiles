#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH"

CMD="${1:-}"
shift || true

refresh_ubersicht() {
    osascript -e 'tell application id "tracesOf.Uebersicht" to refresh' >/dev/null 2>&1 || true
}

ensure_kandly_server() {
    if curl -sf --max-time 0.5 "http://127.0.0.1:8765/health" >/dev/null 2>&1; then
        return 0
    fi
    launchctl kickstart -k "gui/$(id -u)/com.kandly.server" >/dev/null 2>&1 \
        || bash "$HOME/Documents/My_notes/studio_worker/scripts/install_server_autostart.sh" install 8765 >/dev/null 2>&1 \
        || true
    local i=0
    while [ "$i" -lt 10 ]; do
        if curl -sf --max-time 0.5 "http://127.0.0.1:8765/health" >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.3
        i=$((i + 1))
    done
    return 1
}

pick_numpy_python() {
    if [ -x "/opt/miniconda3/bin/python3" ]; then
        echo "/opt/miniconda3/bin/python3"
    elif [ -x "/usr/bin/python3" ]; then
        echo "/usr/bin/python3"
    else
        command -v python3
    fi
}

ensure_yt_daemon() {
    if curl -sf --max-time 0.4 "http://127.0.0.1:8767/health" >/dev/null 2>&1; then
        return 0
    fi
    local py
    py="$(pick_numpy_python)"
    PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" \
        nohup "$py" "$HOME/Scripts/widgets/yt_daemon.py" >/dev/null 2>&1 &
    local i=0
    while [ "$i" -lt 25 ]; do
        if curl -sf --max-time 0.3 "http://127.0.0.1:8767/health" >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.1
        i=$((i + 1))
    done
    return 1
}

yt_prompt_query() {
    osascript <<'EOF' 2>/dev/null
try
    tell application "System Events" to activate
    set dlg to display dialog "Buscar en YouTube o pegar link:" default answer "" with title "YouTube Audio" buttons {"Cancelar", "Buscar"} default button "Buscar"
    if button returned of dlg is "Buscar" then
        return text returned of dlg
    end if
on error
    return ""
end try
EOF
}

case "$CMD" in
    pomo-toggle)
        python3 "$HOME/Scripts/pomodoro.py" toggle >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    pomo-skip)
        python3 "$HOME/Scripts/pomodoro.py" skip >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    pomo-reset)
        python3 "$HOME/Scripts/pomodoro.py" reset >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    toggle-reading)
        /bin/bash "$HOME/Scripts/toggle_reading_mode.sh" >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    lock-toggle)
        python3 "$HOME/Scripts/social_lock.py" toggle >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    lock-link-toggle)
        python3 "$HOME/Scripts/social_lock.py" toggle-link >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    open-notion-cal)
        open -a "Notion Calendar" >/dev/null 2>&1 || open -a "Calendar"
        ;;
    open-agy|open-gemini)
        open -na /Applications/kitty.app --args /bin/zsh -ilc "agy"
        ;;
    open-piano)
        open -na /Applications/kitty.app --args /bin/zsh -ilc "cd '$HOME/Documents/piano-studio' && uv run piano-studio"
        ;;
    open-repo)
        REPO_PATH="${1:-}"
        if [ -n "$REPO_PATH" ] && [ -d "$REPO_PATH" ]; then
            open -na /Applications/kitty.app --args --directory "$REPO_PATH" /bin/zsh -ilc "lazygit"
        fi
        ;;
    open-geometry-nvim)
        GEOM="$HOME/Documents/Geometry_and_Physics "
        [ -d "$GEOM" ] || GEOM="$HOME/Documents/Geometry_and_Physics"
        if [ -d "$GEOM" ]; then
            open -na /Applications/kitty.app --args --directory "$GEOM" /bin/zsh -ilc "nvim ROADMAP_MAESTRO.md"
        fi
        ;;
    open-daily-note)
        DIR="$HOME/Notes/diario"
        mkdir -p "$DIR"
        TODAY=$(date +%Y-%m-%d)
        FILE="$DIR/$TODAY.md"
        if [ ! -f "$FILE" ]; then
            cat > "$FILE" <<EOF
# $TODAY

## Tareas
- [ ] 

## Notas rápidas
- 
EOF
        fi
        open -na /Applications/kitty.app --args /bin/zsh -ilc "nvim '$FILE'"
        ;;
    copy-text)
        TEXT="${1:-}"
        if [ -n "$TEXT" ]; then
            printf '%s' "$TEXT" | pbcopy
            osascript -e "display notification \"IP copiada: $TEXT\" with title \"Sequoia\"" >/dev/null 2>&1 || true
        fi
        ;;
    open-folder)
        DIR_PATH="${1:-}"
        if [ -n "$DIR_PATH" ] && [ -d "$DIR_PATH" ]; then
            open "$DIR_PATH"
        fi
        ;;
    open-folder-kitty)
        DIR_PATH="${1:-}"
        if [ -n "$DIR_PATH" ] && [ -d "$DIR_PATH" ]; then
            open -na /Applications/kitty.app --args --directory "$DIR_PATH"
        fi
        ;;
    force-refresh)
        ARG1="${1:-all}"
        ARG2="${2:-}"
        if [ -n "$ARG2" ]; then
            MOD="$ARG2"
        else
            MOD="$ARG1"
        fi
        if [ "$MOD" = "folders" ]; then
            python3 "$HOME/Scripts/widgets/fetch_folders.py" --force >/dev/null 2>&1 || true
        elif [ "$MOD" = "flashcards" ]; then
            python3 "$HOME/Scripts/widgets/fetch_flashcards.py" --force >/dev/null 2>&1 || true
        elif [ "$MOD" = "audio" ]; then
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
        else
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force "$MOD" >/dev/null 2>&1 || true
        fi
        refresh_ubersicht
        ;;
    open-url)
        URL="${1:-}"
        if [ -n "$URL" ]; then
            open "$URL"
        fi
        ;;
    kandly-open-pdf)
        PDF_PATH="${1:-}"
        if [ -n "$PDF_PATH" ] && [ -f "$PDF_PATH" ]; then
            open -a "Skim" "$PDF_PATH" >/dev/null 2>&1 || open "$PDF_PATH"
        fi
        ;;
    kandly-open-md)
        MD_PATH="${1:-}"
        if [ -n "$MD_PATH" ] && [ -f "$MD_PATH" ]; then
            open -na /Applications/kitty.app --args /bin/zsh -ilc "nvim '${MD_PATH//\'/\'\\\'\'}'"
        fi
        ;;
    kandly-unload-models)
        curl -sf -X POST "http://127.0.0.1:8765/api/local-models/unload" \
            -H "Content-Type: application/json" \
            -d '{"slot":"all"}' >/dev/null 2>&1 || true
        osascript -e 'display notification "Micro-modelos locales descargados de RAM" with title "Kandly"' >/dev/null 2>&1 || true
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force kandly >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    kandly-start-server)
        bash "$HOME/Documents/My_notes/studio_worker/scripts/install_server_autostart.sh" install 8765 >/dev/null 2>&1 || true
        sleep 1
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force kandly >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    kandly-snip)
        if [ -x "$HOME/.local/bin/kandly-snip" ]; then
            "$HOME/.local/bin/kandly-snip" >/dev/null 2>&1 &
        fi
        ;;
    kandly-open-web)
        WAS_OFFLINE=0
        if ! curl -sf --max-time 0.5 "http://127.0.0.1:8765/health" >/dev/null 2>&1; then
            WAS_OFFLINE=1
        fi
        ensure_kandly_server || true
        open "http://127.0.0.1:8765/"
        if [ "$WAS_OFFLINE" -eq 1 ]; then
            (python3 "$HOME/Scripts/widgets/fetch_dock.py" --force kandly >/dev/null 2>&1 || true; refresh_ubersicht) &
        fi
        ;;
    kandly-show-qr)
        if ensure_kandly_server; then
            open "http://127.0.0.1:8765/api/desktop/qr"
        else
            open -na /Applications/kitty.app --args /bin/zsh -ilc "'$HOME/Documents/My_notes/Conectar_Kandly_Mac.command'"
        fi
        ;;
    kandly-open-session)
        ensure_kandly_server || true
        open "http://127.0.0.1:8765/#/session"
        ;;
    kandly-open-notebooks)
        ensure_kandly_server || true
        open "http://127.0.0.1:8765/#/notebooks"
        ;;
    yt-ensure)
        ensure_yt_daemon || true
        ;;
    yt-search-inline)
        X="${1:-0}"
        Y="${2:-0}"
        W="${3:-268}"
        H="${4:-31}"
        BG="${5:-#edeef2}"
        FG="${6:-#282930}"
        ensure_yt_daemon || true
        pkill -f "yt_search_overlay" >/dev/null 2>&1 || true
        if [ -x "$HOME/Scripts/widgets/yt_search_overlay" ]; then
            "$HOME/Scripts/widgets/yt_search_overlay" --inline "$X" "$Y" "$W" "$H" "$BG" "$FG" >/dev/null 2>&1 &
        fi
        ;;
    yt-search|yt-search-pick)
        ensure_yt_daemon || true
        pkill -f "yt_search_overlay" >/dev/null 2>&1 || true
        COLORS="$(python3 - <<'PY'
import json
from pathlib import Path
p = Path.home() / ".cache" / "wal" / "colors-ubersicht.json"
bg, fg = "#edeef2", "#282930"
if p.exists():
    try:
        d = json.loads(p.read_text(encoding="utf-8"))
        bg = d.get("background") or bg
        fg = d.get("foreground") or fg
    except Exception:
        pass
print(bg)
print(fg)
PY
)"
        BG="$(printf '%s\n' "$COLORS" | sed -n '1p')"
        FG="$(printf '%s\n' "$COLORS" | sed -n '2p')"
        if [ -x "$HOME/Scripts/widgets/yt_search_overlay" ]; then
            "$HOME/Scripts/widgets/yt_search_overlay" --spotlight "${BG:-#edeef2}" "${FG:-#282930}" >/dev/null 2>&1 &
        fi
        ;;
    yt-toggle)
        ensure_yt_daemon || true
        curl -sf -X POST "http://127.0.0.1:8767/api/toggle" \
            -H "Content-Type: application/json" -d '{}' >/dev/null 2>&1 || true
        ;;
    yt-stop)
        curl -sf -X POST "http://127.0.0.1:8767/api/stop" \
            -H "Content-Type: application/json" -d '{}' >/dev/null 2>&1 || true
        ;;
    yt-next)
        ensure_yt_daemon || true
        curl -sf -X POST "http://127.0.0.1:8767/api/next" \
            -H "Content-Type: application/json" -d '{}' >/dev/null 2>&1 || true
        ;;
    yt-prev)
        ensure_yt_daemon || true
        curl -sf -X POST "http://127.0.0.1:8767/api/prev" \
            -H "Content-Type: application/json" -d '{}' >/dev/null 2>&1 || true
        ;;
    net-speedtest)
        SHOULD_RUN="$(python3 - <<'PY'
import json, time
from pathlib import Path

cache_dir = Path.home() / ".cache" / "sequoia-widgets"
cache_dir.mkdir(parents=True, exist_ok=True)
st_file = cache_dir / "speedtest.json"
now = time.time()
data = {}
if st_file.exists():
    try:
        raw = json.loads(st_file.read_text(encoding="utf-8"))
        if isinstance(raw, dict):
            data = raw
    except Exception:
        data = {}

if data.get("running") and (now - float(data.get("started_at", 0))) < 45:
    print("0")
    raise SystemExit(0)

out = {
    "running": True,
    "started_at": now,
}
for k in ("dl_mbps", "ul_mbps", "rtt_ms", "updated_at"):
    if k in data:
        out[k] = data[k]
st_file.write_text(json.dumps(out, ensure_ascii=False), encoding="utf-8")
print("1")
PY
)"
        if [ "$SHOULD_RUN" != "1" ]; then
            exit 0
        fi
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force hardware >/dev/null 2>&1 || true
        refresh_ubersicht
        (
            python3 - <<'PY' >/dev/null 2>&1 || true
import datetime as dt, json, subprocess, time
from pathlib import Path

cache_dir = Path.home() / ".cache" / "sequoia-widgets"
cache_dir.mkdir(parents=True, exist_ok=True)
st_file = cache_dir / "speedtest.json"

prev = {}
if st_file.exists():
    try:
        raw = json.loads(st_file.read_text(encoding="utf-8"))
        if isinstance(raw, dict):
            prev = raw
    except Exception:
        prev = {}

try:
    proc = subprocess.run(
        ["/usr/bin/networkQuality", "-c", "-M", "8"],
        capture_output=True, text=True, timeout=20, check=False,
    )
    if proc.returncode != 0 or not proc.stdout.strip():
        raise RuntimeError((proc.stderr or "networkQuality failed").strip()[:120])
    res = json.loads(proc.stdout)
    out = {
        "running": False,
        "dl_mbps": round(float(res.get("dl_throughput", 0)) / 1e6, 1),
        "ul_mbps": round(float(res.get("ul_throughput", 0)) / 1e6, 1),
        "rtt_ms": int(round(float(res.get("base_rtt", 0)))),
        "updated_at": dt.datetime.now().strftime("%H:%M"),
        "error": "",
    }
except Exception as exc:
    out = dict(prev)
    out["running"] = False
    out["error"] = str(exc)[:120]
    out["updated_at"] = dt.datetime.now().strftime("%H:%M")

st_file.write_text(json.dumps(out, ensure_ascii=False), encoding="utf-8")
PY
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force hardware >/dev/null 2>&1 || true
            osascript -e 'tell application id "tracesOf.Uebersicht" to refresh' >/dev/null 2>&1 || true
        ) >/dev/null 2>&1 &
        ;;
    audio-bt-connect)
        MAC="${1:-}"
        NAME="${2:-}"
        if [ -n "$MAC" ]; then
            /opt/homebrew/bin/blueutil --connect "$MAC" >/dev/null 2>&1 || true
            i=0
            while [ "$i" -lt 10 ]; do
                if [ "$(/opt/homebrew/bin/blueutil --is-connected "$MAC" 2>/dev/null || echo 0)" = "1" ]; then
                    break
                fi
                sleep 0.25
                i=$((i + 1))
            done
            if [ -n "$NAME" ]; then
                TARGET_NAME="$NAME" python3 - <<'PY' >/dev/null 2>&1 || true
import json, os, subprocess
from pathlib import Path

name = os.environ["TARGET_NAME"]
cfg_file = Path.home() / ".config" / "sequoia-widgets" / "audio_eq.json"
pid_file = Path.home() / ".cache" / "sequoia-widgets" / "audio_eq.pid"
running = False
if pid_file.exists():
    try:
        os.kill(int(pid_file.read_text().strip()), 0)
        running = True
    except Exception:
        running = False

if cfg_file.exists():
    try:
        cfg = json.loads(cfg_file.read_text(encoding="utf-8"))
        cfg["target_output"] = name
        cfg_file.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    except Exception:
        pass

if not running:
    subprocess.run(["/opt/homebrew/bin/SwitchAudioSource", "-s", name, "-t", "output"], check=False)
PY
            fi
            rm -f "$HOME/.cache/sequoia-widgets/bt_devices.json" "$HOME/.cache/sequoia-widgets/audio.json"
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
            refresh_ubersicht
        fi
        ;;
    audio-bt-disconnect)
        MAC="${1:-}"
        if [ -n "$MAC" ]; then
            /opt/homebrew/bin/blueutil --disconnect "$MAC" >/dev/null 2>&1 || true
            sleep 0.4
            rm -f "$HOME/.cache/sequoia-widgets/bt_devices.json" "$HOME/.cache/sequoia-widgets/audio.json"
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
            refresh_ubersicht
        fi
        ;;
    audio-set-output)
        NAME="${1:-}"
        if [ -n "$NAME" ]; then
            TARGET_NAME="$NAME" python3 - <<'PY' >/dev/null 2>&1 || true
import json, os, subprocess
from pathlib import Path

name = os.environ["TARGET_NAME"]
cfg_file = Path.home() / ".config" / "sequoia-widgets" / "audio_eq.json"
pid_file = Path.home() / ".cache" / "sequoia-widgets" / "audio_eq.pid"
running = False
if pid_file.exists():
    try:
        os.kill(int(pid_file.read_text().strip()), 0)
        running = True
    except Exception:
        running = False

cfg_file.parent.mkdir(parents=True, exist_ok=True)
cfg = {}
if cfg_file.exists():
    try:
        cfg = json.loads(cfg_file.read_text(encoding="utf-8"))
    except Exception:
        cfg = {}
cfg["target_output"] = name
cfg_file.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

if not running:
    subprocess.run(["/opt/homebrew/bin/SwitchAudioSource", "-s", name, "-t", "output"], check=False)
PY
            rm -f "$HOME/.cache/sequoia-widgets/audio.json"
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
            refresh_ubersicht
        fi
        ;;
    audio-toggle-mic)
        python3 - <<'PY' >/dev/null 2>&1 || true
import subprocess

sas = "/opt/homebrew/bin/SwitchAudioSource"
cur = subprocess.run([sas, "-c", "-t", "input"], capture_output=True, text=True).stdout.strip()
all_in = [ln.strip() for ln in subprocess.run([sas, "-a", "-t", "input"], capture_output=True, text=True).stdout.splitlines() if ln.strip()]
cur_is_mb = ("macbook" in cur.lower()) or ("built-in" in cur.lower())

target = ""
if cur_is_mb:
    for dev in all_in:
        low = dev.lower()
        if "macbook" not in low and "built-in" not in low and "teams" not in low and "zoom" not in low and "blackhole" not in low and "parrot" not in low:
            target = dev
            break
else:
    for dev in all_in:
        if "macbook" in dev.lower() or "built-in" in dev.lower():
            target = dev
            break

if target:
    subprocess.run([sas, "-s", target, "-t", "input"], check=False)
PY
        rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    audio-eq-preset)
        PRESET="${1:-Standard}"
        EQ_PRESET="$PRESET" python3 - <<'PY' >/dev/null 2>&1 || true
import json, os, sys
from pathlib import Path
sys.path.insert(0, str(Path.home() / "Scripts" / "widgets"))
import fetch_audio

cfg = fetch_audio.load_eq_config()
preset = os.environ["EQ_PRESET"]
if preset == "Custom 1":
    bands = list(cfg["custom1"])
elif preset == "Custom 2":
    bands = list(cfg["custom2"])
elif preset in fetch_audio.EQ_PRESETS:
    bands = list(fetch_audio.EQ_PRESETS[preset])
else:
    bands = list(fetch_audio.EQ_PRESETS["Standard"])
    preset = "Standard"

cfg["preset"] = preset
cfg["bands"] = bands
fetch_audio.EQ_CONFIG_FILE.parent.mkdir(parents=True, exist_ok=True)
fetch_audio.EQ_CONFIG_FILE.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
PY
        rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    audio-eq-bands)
        PRESET="${1:-Custom 1}"
        CSV="${2:-}"
        if [ -n "$CSV" ]; then
            EQ_PRESET="$PRESET" EQ_CSV="$CSV" python3 - <<'PY' >/dev/null 2>&1 || true
import json, os, sys
from pathlib import Path
sys.path.insert(0, str(Path.home() / "Scripts" / "widgets"))
import fetch_audio

cfg = fetch_audio.load_eq_config()
preset = os.environ["EQ_PRESET"]
if preset not in ("Custom 1", "Custom 2"):
    preset = "Custom 1"
raw_vals = [x.strip() for x in os.environ["EQ_CSV"].split(",")]
bands = fetch_audio._sanitize_bands(raw_vals, cfg["bands"])
cfg["preset"] = preset
cfg["bands"] = bands
if preset == "Custom 1":
    cfg["custom1"] = list(bands)
else:
    cfg["custom2"] = list(bands)
fetch_audio.EQ_CONFIG_FILE.parent.mkdir(parents=True, exist_ok=True)
fetch_audio.EQ_CONFIG_FILE.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
PY
            rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        fi
        ;;
    audio-eq-toggle)
        EQ_APP="$HOME/Scripts/widgets/SequoiaEQ.app"
        mkdir -p "$HOME/.cache/sequoia-widgets"
        STATE="$(python3 - <<'PY'
import json, os, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, str(Path.home() / "Scripts" / "widgets"))
import fetch_audio

cfg = fetch_audio.load_eq_config()
io = fetch_audio._fetch_coreaudio_io()
running = fetch_audio._is_eq_running()
pid_file = fetch_audio.EQ_PID_FILE

if running or cfg.get("enabled"):
    cfg["enabled"] = False
    fetch_audio.EQ_CONFIG_FILE.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if pid_file.exists():
        try:
            pid = int(pid_file.read_text().strip())
            os.kill(pid, 15)
            for _ in range(10):
                try:
                    os.kill(pid, 0)
                    time.sleep(0.05)
                except OSError:
                    break
        except Exception:
            pass
    subprocess.run(["pkill", "-TERM", "-f", "SequoiaEQ.app/Contents/MacOS/audio_eq_engine"], check=False)
    time.sleep(0.2)
    io_after = fetch_audio._fetch_coreaudio_io()
    if io_after.get("current_output") == "BlackHole 2ch":
        phys = io_after.get("outputs") or []
        target = cfg.get("target_output") or ""
        restore = target if (target and target in phys) else (phys[0] if phys else "")
        if restore:
            subprocess.run(["/opt/homebrew/bin/SwitchAudioSource", "-s", restore, "-t", "output"], check=False)
    print("OFF")
else:
    if not io.get("blackhole_installed"):
        print("NO_BH")
        raise SystemExit(0)
    cur_out = io.get("current_output") or ""
    if cur_out and cur_out != "BlackHole 2ch":
        cfg["target_output"] = cur_out
    elif io.get("outputs"):
        cfg["target_output"] = io["outputs"][0]
    cfg["enabled"] = True
    fetch_audio.EQ_CONFIG_FILE.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print("ON")
PY
)"
        if [ "$STATE" = "ON" ] && [ -d "$EQ_APP" ]; then
            open -g -a "$EQ_APP"
            sleep 0.8
        fi
        rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    audio-install-blackhole)
        open -na /Applications/kitty.app --args /bin/zsh -ilc 'brew install --cask blackhole-2ch && sudo killall coreaudiod; echo ""; echo "BlackHole 2ch listo! Presiona Enter para cerrar."; read'
        ;;
    audio-find-buds)
        MODE="${1:-both}"
        FIND_PID_FILE="/tmp/yt-find-buds.pid"
        FIND_WAV="/tmp/yt-find-buds.wav"
        if [ -f "$FIND_PID_FILE" ]; then
            OLD_PID="$(head -n 1 "$FIND_PID_FILE" 2>/dev/null || true)"
            if [ -n "$OLD_PID" ]; then
                kill "$OLD_PID" >/dev/null 2>&1 || true
            fi
        fi
        pkill -f "afplay $FIND_WAV" >/dev/null 2>&1 || true
        rm -f "$FIND_PID_FILE"
        if [ "$MODE" = "stop" ]; then
            rm -f "$HOME/.cache/sequoia-widgets/audio.json"
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
            refresh_ubersicht
            exit 0
        fi
        case "$MODE" in
            left)  PAN_EXPR="pan=stereo|c0=c0|c1=0*c0" ;;
            right) PAN_EXPR="pan=stereo|c0=0*c0|c1=c0" ;;
            *)     MODE="both"; PAN_EXPR="pan=stereo|c0=c0|c1=c0" ;;
        esac
        ffmpeg -y -hide_banner -loglevel error \
            -f lavfi -i "aevalsrc=0.42*(0.65*sin(2*PI*3000*t)+0.35*sin(2*PI*3800*t))*gt(mod(t\,0.45)\,0.22):s=44100:d=6" \
            -af "$PAN_EXPR" \
            "$FIND_WAV" >/dev/null 2>&1 || exit 1
        (
            afplay "$FIND_WAV" >/dev/null 2>&1
            rm -f "$FIND_PID_FILE"
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
            refresh_ubersicht
        ) >/dev/null 2>&1 &
        SUB_PID=$!
        sleep 0.1
        AF_PID="$(pgrep -P "$SUB_PID" afplay 2>/dev/null || echo "$SUB_PID")"
        printf '%s\n%s\n' "$AF_PID" "$MODE" > "$FIND_PID_FILE"
        rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force audio >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    *)
        echo "Unknown action: $CMD" >&2
        exit 1
        ;;
esac
