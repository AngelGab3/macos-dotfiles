#!/bin/bash
export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

CPU=$(top -l 1 -n 0 | awk '/CPU usage:/ {gsub("%","",$3); gsub("%","",$5); printf "%.0f", $3 + $5}')
if [ -z "$CPU" ]; then
    CPU="0"
fi

sketchybar --set "$NAME" label="${CPU}%"
