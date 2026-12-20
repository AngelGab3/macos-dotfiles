#!/bin/bash
export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

sketchybar --set "$NAME" label="$(date '+%H:%M')"
