#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH"

SOUND="${1:-tick}"
FEATURES_FILE="$HOME/.config/sequoia-widgets/features.json"
SOUND_DIR="$HOME/.cache/sequoia-widgets/sounds"

# Respect ui_sounds and quiet_mode flags (fail-open only if file is absent)
if [ -f "$FEATURES_FILE" ]; then
    ALLOW="$(/usr/bin/python3 -c '
import json, sys
try:
    d = json.load(open(sys.argv[1]))
    ok = bool(d.get("ui_sounds", True)) and not bool(d.get("quiet_mode", False))
    print("1" if ok else "0")
except Exception:
    print("1")
' "$FEATURES_FILE" 2>/dev/null || echo "1")"
    [ "$ALLOW" = "1" ] || exit 0
fi

mkdir -p "$SOUND_DIR"
WAV="$SOUND_DIR/${SOUND}.wav"

if [ ! -f "$WAV" ]; then
    command -v ffmpeg >/dev/null 2>&1 || exit 0
    case "$SOUND" in
        tick)
            EXPR="0.22*sin(2*PI*980*t)*exp(-48*t)"
            DUR="0.09"
            ;;
        note_saved)
            EXPR="0.20*(sin(2*PI*660*t)*exp(-14*t)+0.8*sin(2*PI*990*(t-0.06))*gt(t\,0.06)*exp(-12*(t-0.06)))"
            DUR="0.28"
            ;;
        focus_start)
            EXPR="0.22*(sin(2*PI*440*t)*exp(-8*t)+0.7*sin(2*PI*659.25*(t-0.09))*gt(t\,0.09)*exp(-6*(t-0.09)))"
            DUR="0.45"
            ;;
        focus_end)
            EXPR="0.24*(sin(2*PI*587.33*t)*exp(-5*t)+0.75*sin(2*PI*880*(t-0.14))*gt(t\,0.14)*exp(-4.5*(t-0.14))+0.65*sin(2*PI*1174.66*(t-0.28))*gt(t\,0.28)*exp(-4*(t-0.28)))"
            DUR="0.72"
            ;;
        alert)
            EXPR="0.20*(sin(2*PI*740*t)*exp(-12*t)+0.85*sin(2*PI*554.37*(t-0.11))*gt(t\,0.11)*exp(-10*(t-0.11)))"
            DUR="0.34"
            ;;
        *)
            exit 0
            ;;
    esac
    ffmpeg -y -hide_banner -loglevel error \
        -f lavfi -i "aevalsrc=${EXPR}:s=44100:d=${DUR}" \
        "$WAV" >/dev/null 2>&1 || exit 0
fi

[ -f "$WAV" ] && afplay -v 0.30 "$WAV" >/dev/null 2>&1 &
exit 0
