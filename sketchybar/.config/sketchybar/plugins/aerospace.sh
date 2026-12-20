#!/bin/bash
export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

WAL_BG="0xff1a1b26"
WAL_FG="0xffc0caf5"
WAL_COLOR1="0xfff7768e"
if [ -f "$HOME/.cache/wal/colors-sketchybar.sh" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cache/wal/colors-sketchybar.sh"
fi

SID="$1"
CURRENT="${FOCUSED_WORKSPACE:-}"
if [ -z "$CURRENT" ] && command -v aerospace >/dev/null 2>&1; then
    CURRENT=$(aerospace list-workspaces --focused 2>/dev/null || echo "1")
fi
[ -z "$CURRENT" ] && CURRENT="1"

if [ "$SID" = "$CURRENT" ]; then
    sketchybar --set "$NAME" \
        background.drawing=on \
        background.color="$WAL_COLOR1" \
        label.color="$WAL_BG"
else
    sketchybar --set "$NAME" \
        background.drawing=off \
        label.color="$WAL_FG"
fi
