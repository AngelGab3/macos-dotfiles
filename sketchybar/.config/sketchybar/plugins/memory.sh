#!/bin/bash
export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

USED=$(memory_pressure | awk '/System-wide memory free percentage:/ {print 100 - int($5)}')
if [ -z "$USED" ]; then
    USED="?"
fi

sketchybar --set "$NAME" label="${USED}%"
