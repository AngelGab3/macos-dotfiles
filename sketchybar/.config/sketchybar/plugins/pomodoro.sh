#!/bin/bash
export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

POMO="$HOME/Scripts/pomodoro.py"
PYTHON_BIN="/usr/bin/python3"
[ ! -x "$PYTHON_BIN" ] && PYTHON_BIN=$(command -v python3)

if [ "${SENDER:-}" = "mouse.clicked" ]; then
    if [ "${BUTTON:-left}" = "right" ]; then
        LABEL=$("$PYTHON_BIN" "$POMO" reset)
    else
        LABEL=$("$PYTHON_BIN" "$POMO" toggle)
    fi
else
    LABEL=$("$PYTHON_BIN" "$POMO" status)
fi

sketchybar --set "$NAME" label="$LABEL"
