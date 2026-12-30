#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:$HOME/.local/bin:$PATH"

# --- CONFIGURATION ---
WALLPAPER_DIR="$HOME/Pictures/wallpapers"
STATE_FILE="$HOME/.last_wallpaper"
SCHEMES_DIR="$HOME/.config/wal/colorschemes"
FETCH_BIN="$HOME/Scripts/bin/sequoia-fetch"
SOUND_KIT="$HOME/Scripts/widgets/sound_kit.sh"
TINT_OUT="$HOME/.cache/sequoia-widgets/tinted_wallpaper.png"

PRESET=""
USE_CURRENT=0
TINT_MODE=0
CYCLE_THEME=0
CUSTOM_WALL=""

while [ $# -gt 0 ]; do
    case "$1" in
        --dynamic)
            PRESET="dynamic"
            shift
            ;;
        --preset)
            PRESET="${2:-sequoia-monochrome-light}"
            shift 2 || shift
            ;;
        --current)
            USE_CURRENT=1
            shift
            ;;
        --tint)
            TINT_MODE=1
            shift
            ;;
        --cycle-theme)
            CYCLE_THEME=1
            USE_CURRENT=1
            shift
            ;;
        *)
            CUSTOM_WALL="$1"
            shift
            ;;
    esac
done

# Cycle curated theme presets if requested
if [ "$CYCLE_THEME" -eq 1 ]; then
    CUR_THEME="sequoia-monochrome-light"
    if [ -f "$HOME/.config/sequoia-widgets/features.json" ]; then
        CUR_THEME="$(/usr/bin/python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("active_theme","sequoia-monochrome-light"))' "$HOME/.config/sequoia-widgets/features.json" 2>/dev/null || echo "sequoia-monochrome-light")"
    fi
    case "$CUR_THEME" in
        sequoia-monochrome-light) PRESET="bohr-noir" ;;
        bohr-noir)                PRESET="nordic-chalk" ;;
        nordic-chalk)             PRESET="everforest-slate" ;;
        everforest-slate)         PRESET="sequoia-monochrome-light" ;;
        *)                        PRESET="sequoia-monochrome-light" ;;
    esac
fi

# 1. Selection Logic (macOS bash 3.2 compatible: no mapfile; skip archive/)
WALLPAPER=""
if [ -n "$CUSTOM_WALL" ]; then
    WALLPAPER="$CUSTOM_WALL"
elif [ "$USE_CURRENT" -eq 1 ] && [ -f "$STATE_FILE" ]; then
    WALLPAPER=$(cat "$STATE_FILE" 2>/dev/null || true)
fi

if [ -z "$WALLPAPER" ] || [ ! -f "$WALLPAPER" ]; then
    LAST_WALLPAPER=$(cat "$STATE_FILE" 2>/dev/null || true)
    WALLPAPERS=()
    while IFS= read -r file; do
        [ -n "$file" ] && WALLPAPERS+=("$file")
    done < <(find "$WALLPAPER_DIR" -maxdepth 1 -type f \( -iname "*.jpg" -o -iname "*.png" -o -iname "*.jpeg" -o -iname "*.webp" \) | sort)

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
fi

if [ ! -f "$WALLPAPER" ]; then
    echo "Error: File not found: $WALLPAPER" >&2
    exit 1
fi

ABSOLUTE_WALLPAPER=$(cd "$(dirname "$WALLPAPER")" && pwd)/$(basename "$WALLPAPER")
echo "$ABSOLUTE_WALLPAPER" > "$STATE_FILE"

# Resolve preset if not explicitly passed (keep user's active_theme from features.json)
if [ -z "$PRESET" ]; then
    if [ -f "$HOME/.config/sequoia-widgets/features.json" ]; then
        PRESET="$(/usr/bin/python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("active_theme","sequoia-monochrome-light"))' "$HOME/.config/sequoia-widgets/features.json" 2>/dev/null || echo "sequoia-monochrome-light")"
    else
        PRESET="sequoia-monochrome-light"
    fi
fi

# Optional non-destructive wallpaper tint (inspired by OkShell CLUT)
APPLY_WALL="$ABSOLUTE_WALLPAPER"
if [ "$TINT_MODE" -eq 1 ] && command -v ffmpeg >/dev/null 2>&1; then
    mkdir -p "$(dirname "$TINT_OUT")"
    case "$PRESET" in
        bohr-noir)        VF="eq=brightness=-0.12:saturation=0.55,colorbalance=bs=0.05:bm=0.03" ;;
        everforest-slate) VF="eq=brightness=-0.08:saturation=0.72,colorbalance=gs=0.04:rs=0.02" ;;
        nordic-chalk)     VF="eq=brightness=0.05:saturation=0.68,colorbalance=gm=0.03:bm=0.02" ;;
        *)                VF="eq=saturation=0.18:contrast=1.02" ;;
    esac
    if ffmpeg -y -hide_banner -loglevel error -i "$ABSOLUTE_WALLPAPER" -vf "$VF" -frames:v 1 "$TINT_OUT" >/dev/null 2>&1; then
        APPLY_WALL="$TINT_OUT"
    fi
fi

# 2. Apply Wallpaper across all macOS desktops/monitors
osascript -e "tell application \"System Events\" to tell every desktop to set picture to POSIX file \"$APPLY_WALL\"" >/dev/null 2>&1 || true

# 3. Color Generation (Pywal16)
apply_scheme() {
    local scheme_path="$1"
    local is_light="$2"
    if [ "$is_light" = "1" ]; then
        wal --theme "$scheme_path" -l -n -q
    else
        wal --theme "$scheme_path" -n -q
    fi
}

case "$PRESET" in
    bohr-noir)
        if [ -f "$SCHEMES_DIR/dark/bohr-noir.json" ]; then
            apply_scheme "$SCHEMES_DIR/dark/bohr-noir.json" 0
        else
            wal -i "$ABSOLUTE_WALLPAPER" -n -q
        fi
        ;;
    nordic-chalk)
        if [ -f "$SCHEMES_DIR/light/nordic-chalk.json" ]; then
            apply_scheme "$SCHEMES_DIR/light/nordic-chalk.json" 1
        else
            wal -i "$ABSOLUTE_WALLPAPER" -l -n -q
        fi
        ;;
    everforest-slate)
        if [ -f "$SCHEMES_DIR/dark/everforest-slate.json" ]; then
            apply_scheme "$SCHEMES_DIR/dark/everforest-slate.json" 0
        else
            wal -i "$ABSOLUTE_WALLPAPER" -n -q
        fi
        ;;
    dynamic)
        wal -i "$ABSOLUTE_WALLPAPER" -n -q
        ;;
    *)
        PRESET="sequoia-monochrome-light"
        if [ -f "$SCHEMES_DIR/light/sequoia-monochrome-light.json" ]; then
            apply_scheme "$SCHEMES_DIR/light/sequoia-monochrome-light.json" 1
        else
            wal -i "$ABSOLUTE_WALLPAPER" -l -n -q
        fi
        ;;
esac

# Persist active theme preset
if [ -x "$FETCH_BIN" ]; then
    "$FETCH_BIN" feature-set active_theme "$PRESET" >/dev/null 2>&1 || true
fi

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
        borders active_color="$ACTIVE_COLOR" inactive_color="$INACTIVE_COLOR" width=3.0 blacklist="Calendario,Calendar,Übersicht,Uebersicht" 2>/dev/null || true
    fi
fi

# 7. Signal open Neovim instances to refresh Pywal colors
pkill -USR1 nvim 2>/dev/null || true

# 8. Refresh Übersicht desktop widgets if running (matches both NFC/NFD process names)
if pgrep -fi "bersicht\.app" >/dev/null 2>&1; then
    osascript -e 'tell application id "tracesOf.Uebersicht" to refresh' >/dev/null 2>&1 || true
fi

# 8b. Reload Pywal16 palette in Ada overlay if running
if pgrep -f "Ada\.app/Contents/MacOS/Ada" >/dev/null 2>&1 && [ -x "$HOME/Scripts/ada/ada_ctl.sh" ]; then
    "$HOME/Scripts/ada/ada_ctl.sh" theme-reload >/dev/null 2>&1 || true
fi

# 8c. Subtle tactile feedback
if [ -x "$SOUND_KIT" ]; then
    "$SOUND_KIT" tick >/dev/null 2>&1 || true
fi

# 9. macOS Notification
WALLPAPER_NAME=$(basename "$ABSOLUTE_WALLPAPER")
osascript -e "display notification \"Tema: $PRESET · $WALLPAPER_NAME\" with title \"Aesthetics Updated\"" >/dev/null 2>&1 || true
