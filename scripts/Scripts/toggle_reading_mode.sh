#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

ACTION="${1:-toggle}"
PYTHON_BIN="/usr/bin/python3"
if [ ! -x "$PYTHON_BIN" ]; then
    PYTHON_BIN=$(command -v python3)
fi

NEW_STATE=$("$PYTHON_BIN" - "$ACTION" <<'PY'
import ctypes
import sys

action = sys.argv[1].lower() if len(sys.argv) > 1 else "toggle"

ma = ctypes.CDLL("/System/Library/Frameworks/MediaAccessibility.framework/MediaAccessibility")
ua = ctypes.CDLL("/System/Library/PrivateFrameworks/UniversalAccess.framework/UniversalAccess")
cg = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")

ua.UAGrayscaleIsEnabled.restype = ctypes.c_bool
ua.UAGrayscaleSetEnabled.argtypes = [ctypes.c_bool]

ma.MADisplayFilterPrefGetCategoryEnabled.argtypes = [ctypes.c_int]
ma.MADisplayFilterPrefGetCategoryEnabled.restype = ctypes.c_bool
ma.MADisplayFilterPrefSetCategoryEnabled.argtypes = [ctypes.c_int, ctypes.c_bool]
ma.MADisplayFilterPrefSetType.argtypes = [ctypes.c_int, ctypes.c_int]

cg.CGDisplayForceToGray.argtypes = [ctypes.c_int]

current = bool(ua.UAGrayscaleIsEnabled() or ma.MADisplayFilterPrefGetCategoryEnabled(1))

if action == "status":
    print("ON" if current else "OFF")
    sys.exit(0)
elif action == "on":
    target = True
elif action == "off":
    target = False
elif action == "toggle":
    target = not current
else:
    print(f"Usage: toggle_reading_mode.sh [toggle|on|off|status]", file=sys.stderr)
    sys.exit(1)

if target:
    # Category 1 = Color Filters, Type 1 = Grayscale
    ma.MADisplayFilterPrefSetType(1, 1)
    ma.MADisplayFilterPrefSetCategoryEnabled(1, True)
    ua.UAGrayscaleSetEnabled(True)
else:
    ua.UAGrayscaleSetEnabled(False)
    ma.MADisplayFilterPrefSetCategoryEnabled(1, False)
    cg.CGDisplayForceToGray(0)

actual = bool(ua.UAGrayscaleIsEnabled() or ma.MADisplayFilterPrefGetCategoryEnabled(1))
print("ON" if actual else "OFF")
PY
)
STATUS=$?
if [ "$STATUS" -ne 0 ]; then
    exit "$STATUS"
fi

echo "$NEW_STATE"

if [ "$ACTION" != "status" ]; then
    osascript -e "display notification \"Modo Blanco y Negro: $NEW_STATE\" with title \"Display Mode\"" >/dev/null 2>&1 || true
fi
