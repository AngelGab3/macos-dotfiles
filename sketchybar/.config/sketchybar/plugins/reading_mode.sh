#!/bin/bash
export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

WAL_BG="0xff1a1b26"
WAL_FG="0xffc0caf5"
WAL_COLOR1="0xfff7768e"
if [ -f "$HOME/.cache/wal/colors-sketchybar.sh" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cache/wal/colors-sketchybar.sh"
fi

PYTHON_BIN="/usr/bin/python3"
[ ! -x "$PYTHON_BIN" ] && PYTHON_BIN=$(command -v python3)

IS_GRAY=$("$PYTHON_BIN" - <<'PY'
import ctypes
cg = ctypes.CDLL('/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics')
cg.CGDisplayUsesForceToGray.restype = ctypes.c_int
print(cg.CGDisplayUsesForceToGray())
PY
)

if [ "$IS_GRAY" = "1" ]; then
    sketchybar --set "$NAME" \
        icon="󰂺" \
        icon.color="$WAL_BG" \
        background.color="$WAL_COLOR1" \
        background.drawing=on
else
    sketchybar --set "$NAME" \
        icon="󰌵" \
        icon.color="$WAL_FG" \
        background.drawing=off
fi
