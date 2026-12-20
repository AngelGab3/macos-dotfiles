#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

PYTHON_BIN="/usr/bin/python3"
if [ ! -x "$PYTHON_BIN" ]; then
    PYTHON_BIN=$(command -v python3)
fi

NEW_STATE=$("$PYTHON_BIN" - <<'PY'
import ctypes
cg = ctypes.CDLL('/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics')
cg.CGDisplayUsesForceToGray.restype = ctypes.c_int
cg.CGDisplayForceToGray.argtypes = [ctypes.c_int]
current = cg.CGDisplayUsesForceToGray()
target = 0 if current else 1
cg.CGDisplayForceToGray(target)
print("ON" if target else "OFF")
PY
)

if command -v sketchybar >/dev/null 2>&1; then
    sketchybar --trigger reading_mode_change 2>/dev/null || true
fi

osascript -e "display notification \"Reading Mode: $NEW_STATE\" with title \"Display Mode\"" >/dev/null 2>&1 || true
