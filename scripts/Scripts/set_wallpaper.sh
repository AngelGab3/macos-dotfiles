#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

# --- CONFIGURATION ---
WALLPAPER_DIR="$HOME/Pictures/wallpapers"
STATE_FILE="$HOME/.last_wallpaper"

# 1. Selection Logic (macOS bash 3.2 compatible: no mapfile)
WALLPAPER=""
if [ $# -eq 0 ]; then
    LAST_WALLPAPER=$(cat "$STATE_FILE" 2>/dev/null || true)
    WALLPAPERS=()
    while IFS= read -r file; do
        [ -n "$file" ] && WALLPAPERS+=("$file")
    done < <(find "$WALLPAPER_DIR" -type f \( -iname "*.jpg" -o -iname "*.png" -o -iname "*.jpeg" \) | sort)

    if [ "${#WALLPAPERS[@]}" -eq 0 ]; then
        echo "Error: No wallpapers found in $WALLPAPER_DIR" >&2
        exit 1
    fi

    CURRENT_INDEX=-1
    for i in "${!WALLPAPERS[@]}"; do
        if [ "${WALLPAPERS[$i]}" = "$LAST_WALLPAPER" ]; then
            CURRENT_INDEX=$i
            break
        fi
    done

    NEXT_INDEX=$(( (CURRENT_INDEX + 1) % ${#WALLPAPERS[@]} ))
    WALLPAPER="${WALLPAPERS[$NEXT_INDEX]}"
elif [ "$1" = "--current" ]; then
    if [ -f "$STATE_FILE" ]; then
        WALLPAPER=$(cat "$STATE_FILE")
    fi
    if [ -z "$WALLPAPER" ] || [ ! -f "$WALLPAPER" ]; then
        exec "$0"
    fi
else
    WALLPAPER="$1"
fi

if [ ! -f "$WALLPAPER" ]; then
    echo "Error: File not found: $WALLPAPER" >&2
    exit 1
fi

ABSOLUTE_WALLPAPER=$(cd "$(dirname "$WALLPAPER")" && pwd)/$(basename "$WALLPAPER")
echo "$ABSOLUTE_WALLPAPER" > "$STATE_FILE"

# 2. Apply Wallpaper across all macOS desktops/monitors
osascript -e "tell application \"System Events\" to tell every desktop to set picture to POSIX file \"$ABSOLUTE_WALLPAPER\"" >/dev/null 2>&1 || true

# 3. Color Generation (Pywal16)
wal -i "$ABSOLUTE_WALLPAPER" -n -q

# 4. Update btop theme
mkdir -p "$HOME/.config/btop/themes"
if [ -f "$HOME/.cache/wal/colors-btop.theme" ]; then
    cp -f "$HOME/.cache/wal/colors-btop.theme" "$HOME/.config/btop/themes/pywal.theme"
fi

# 5. Reload Kitty colors instantly
killall -SIGUSR1 kitty 2>/dev/null || true

# 6. Reload JankyBorders live (only if borders daemon is already running)
if [ -f "$HOME/.cache/wal/colors-borders.sh" ] && pgrep -x borders >/dev/null 2>&1; then
    # shellcheck disable=SC1091
    source "$HOME/.cache/wal/colors-borders.sh"
    if command -v borders >/dev/null 2>&1; then
        borders active_color="$ACTIVE_COLOR" inactive_color="$INACTIVE_COLOR" width=3.0 2>/dev/null || true
    fi
fi

# 7. Reload SketchyBar
if command -v sketchybar >/dev/null 2>&1; then
    sketchybar --reload 2>/dev/null || true
fi

# 8. Signal open Neovim instances to refresh Pywal colors
pkill -USR1 nvim 2>/dev/null || true

# 9. macOS Notification
WALLPAPER_NAME=$(basename "$ABSOLUTE_WALLPAPER")
osascript -e "display notification \"Wallpaper: $WALLPAPER_NAME\" with title \"Aesthetics Updated\"" >/dev/null 2>&1 || true
