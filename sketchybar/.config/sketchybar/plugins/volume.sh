#!/bin/bash
export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

VOLUME="${INFO:-}"
MUTED=$(osascript -e 'output muted of (get volume settings)' 2>/dev/null || echo "false")

if [ -z "$VOLUME" ]; then
    VOLUME=$(osascript -e 'output volume of (get volume settings)' 2>/dev/null || echo "0")
fi

if [ "$MUTED" = "true" ] || [ "$VOLUME" = "missing value" ]; then
    ICON="󰖁"
    LABEL="mute"
else
    case "$VOLUME" in
        [6-9][0-9]|100) ICON="󰕾" ;;
        [3-5][0-9])     ICON="󰖀" ;;
        [1-9]|[1-2][0-9]) ICON="󰕿" ;;
        *)              ICON="󰖁" ;;
    esac
    LABEL="${VOLUME}%"
fi

sketchybar --set "$NAME" icon="$ICON" label="$LABEL"
