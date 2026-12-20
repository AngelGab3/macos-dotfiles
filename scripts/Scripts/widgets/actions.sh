#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH"

CMD="${1:-}"
shift || true

refresh_ubersicht() {
    osascript -e 'tell application id "tracesOf.Uebersicht" to refresh' >/dev/null 2>&1 || true
}

case "$CMD" in
    pomo-toggle)
        python3 "$HOME/Scripts/pomodoro.py" toggle >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    pomo-skip)
        python3 "$HOME/Scripts/pomodoro.py" skip >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    pomo-reset)
        python3 "$HOME/Scripts/pomodoro.py" reset >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    toggle-reading)
        /bin/bash "$HOME/Scripts/toggle_reading_mode.sh" >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    open-notion-cal)
        open -a "Notion Calendar" >/dev/null 2>&1 || open -a "Calendar"
        ;;
    open-agy|open-gemini)
        open -na /Applications/kitty.app --args /bin/zsh -ilc "agy"
        ;;
    open-piano)
        open -na /Applications/kitty.app --args /bin/zsh -ilc "cd '$HOME/Documents/piano-studio' && uv run piano-studio"
        ;;
    open-repo)
        REPO_PATH="${1:-}"
        if [ -n "$REPO_PATH" ] && [ -d "$REPO_PATH" ]; then
            open -na /Applications/kitty.app --args --directory "$REPO_PATH" /bin/zsh -ilc "lazygit"
        fi
        ;;
    open-geometry-nvim)
        GEOM="$HOME/Documents/Geometry_and_Physics "
        [ -d "$GEOM" ] || GEOM="$HOME/Documents/Geometry_and_Physics"
        if [ -d "$GEOM" ]; then
            open -na /Applications/kitty.app --args --directory "$GEOM" /bin/zsh -ilc "nvim ROADMAP_MAESTRO.md"
        fi
        ;;
    open-daily-note)
        DIR="$HOME/Notes/diario"
        mkdir -p "$DIR"
        TODAY=$(date +%Y-%m-%d)
        FILE="$DIR/$TODAY.md"
        if [ ! -f "$FILE" ]; then
            cat > "$FILE" <<EOF
# $TODAY

## Tareas
- [ ] 

## Notas rápidas
- 
EOF
        fi
        open -na /Applications/kitty.app --args /bin/zsh -ilc "nvim '$FILE'"
        ;;
    copy-text)
        TEXT="${1:-}"
        if [ -n "$TEXT" ]; then
            printf '%s' "$TEXT" | pbcopy
            osascript -e "display notification \"IP copiada: $TEXT\" with title \"Sequoia\"" >/dev/null 2>&1 || true
        fi
        ;;
    open-folder)
        DIR_PATH="${1:-}"
        if [ -n "$DIR_PATH" ] && [ -d "$DIR_PATH" ]; then
            open "$DIR_PATH"
        fi
        ;;
    open-folder-kitty)
        DIR_PATH="${1:-}"
        if [ -n "$DIR_PATH" ] && [ -d "$DIR_PATH" ]; then
            open -na /Applications/kitty.app --args --directory "$DIR_PATH"
        fi
        ;;
    force-refresh)
        ARG1="${1:-all}"
        ARG2="${2:-}"
        if [ -n "$ARG2" ]; then
            MOD="$ARG2"
        else
            MOD="$ARG1"
        fi
        if [ "$MOD" = "folders" ]; then
            python3 "$HOME/Scripts/widgets/fetch_folders.py" --force >/dev/null 2>&1 || true
        else
            python3 "$HOME/Scripts/widgets/fetch_dock.py" --force "$MOD" >/dev/null 2>&1 || true
        fi
        refresh_ubersicht
        ;;
    open-url)
        URL="${1:-}"
        if [ -n "$URL" ]; then
            open "$URL"
        fi
        ;;
    kandly-open-pdf)
        PDF_PATH="${1:-}"
        if [ -n "$PDF_PATH" ] && [ -f "$PDF_PATH" ]; then
            open -a "Skim" "$PDF_PATH" >/dev/null 2>&1 || open "$PDF_PATH"
        fi
        ;;
    kandly-open-md)
        MD_PATH="${1:-}"
        if [ -n "$MD_PATH" ] && [ -f "$MD_PATH" ]; then
            open -na /Applications/kitty.app --args /bin/zsh -ilc "nvim '${MD_PATH//\'/\'\\\'\'}'"
        fi
        ;;
    kandly-unload-models)
        curl -sf -X POST "http://127.0.0.1:8765/api/local-models/unload" \
            -H "Content-Type: application/json" \
            -d '{"slot":"all"}' >/dev/null 2>&1 || true
        osascript -e 'display notification "Micro-modelos locales descargados de RAM" with title "Kandly"' >/dev/null 2>&1 || true
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force kandly >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    kandly-start-server)
        bash "$HOME/Documents/My_notes/studio_worker/scripts/install_server_autostart.sh" install 8765 >/dev/null 2>&1 || true
        sleep 1
        python3 "$HOME/Scripts/widgets/fetch_dock.py" --force kandly >/dev/null 2>&1 || true
        refresh_ubersicht
        ;;
    kandly-snip)
        if [ -x "$HOME/.local/bin/kandly-snip" ]; then
            "$HOME/.local/bin/kandly-snip" >/dev/null 2>&1 &
        fi
        ;;
    *)
        echo "Unknown action: $CMD" >&2
        exit 1
        ;;
esac
