#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH"

CMD="${1:-}"
shift || true

refresh_ubersicht() {
    [ "${SEQUOIA_NO_REFRESH:-0}" = "1" ] && return 0
    local target="${1:-sequoia-dock}"
    osascript \
        -e 'tell application id "tracesOf.Uebersicht"' \
        -e 'set wids to id of every widget' \
        -e 'repeat with wid in wids' \
        -e 'set s to wid as text' \
        -e "if s contains \"$target\" then refresh widget id s" \
        -e 'end repeat' \
        -e 'end tell' >/dev/null 2>&1 || true
}

ensure_kandly_server() {
    if curl -sf --max-time 0.5 "http://127.0.0.1:8765/health" >/dev/null 2>&1; then
        return 0
    fi
    launchctl kickstart -k "gui/$(id -u)/com.kandly.server" >/dev/null 2>&1 \
        || bash "$HOME/Documents/My_notes/studio_worker/scripts/install_server_autostart.sh" install 8765 >/dev/null 2>&1 \
        || true
    local i=0
    while [ "$i" -lt 10 ]; do
        if curl -sf --max-time 0.5 "http://127.0.0.1:8765/health" >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.3
        i=$((i + 1))
    done
    return 1
}

BIN_DIR="$HOME/Scripts/bin"
FETCH_BIN="$BIN_DIR/sequoia-fetch"
POMO_BIN="$BIN_DIR/sequoia-pomo"
LOCK_BIN="$BIN_DIR/sequoia-lock"
YT_BIN="$BIN_DIR/sequoia-yt"

ensure_yt_daemon() {
    if curl -sf --max-time 0.4 "http://127.0.0.1:8767/health" >/dev/null 2>&1; then
        return 0
    fi
    PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" \
        nohup "$YT_BIN" >/dev/null 2>&1 &
    local i=0
    while [ "$i" -lt 25 ]; do
        if curl -sf --max-time 0.3 "http://127.0.0.1:8767/health" >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.1
        i=$((i + 1))
    done
    return 1
}

yt_prompt_query() {
    osascript <<'EOF' 2>/dev/null
try
    tell application "System Events" to activate
    set dlg to display dialog "Buscar en YouTube o pegar link:" default answer "" with title "YouTube Audio" buttons {"Cancelar", "Buscar"} default button "Buscar"
    if button returned of dlg is "Buscar" then
        return text returned of dlg
    end if
on error
    return ""
end try
EOF
}

case "$CMD" in
    pomo-toggle)
        "$POMO_BIN" toggle >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    pomo-skip)
        "$POMO_BIN" skip >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    pomo-reset)
        "$POMO_BIN" reset >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    toggle-reading)
        /bin/bash "$HOME/Scripts/toggle_reading_mode.sh" >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    lock-toggle)
        "$LOCK_BIN" toggle >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    lock-link-toggle)
        "$LOCK_BIN" toggle-link >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    open-notion-cal)
        open -a "Notion Calendar" >/dev/null 2>&1 || open -a "Calendar"
        ;;
    open-agy|open-gemini)
        "$HOME/Scripts/kitty_win.sh" /bin/zsh -ilc "agy"
        ;;
    open-piano)
        "$HOME/Scripts/kitty_win.sh" /bin/zsh -ilc "cd '$HOME/Documents/piano-studio' && uv run piano-studio"
        ;;
    open-repo)
        REPO_PATH="${1:-}"
        if [ -n "$REPO_PATH" ] && [ -d "$REPO_PATH" ]; then
            "$HOME/Scripts/kitty_win.sh" --directory "$REPO_PATH" /bin/zsh -ilc "lazygit"
        fi
        ;;
    open-geometry-nvim)
        GEOM="$HOME/Documents/Geometry_and_Physics "
        [ -d "$GEOM" ] || GEOM="$HOME/Documents/Geometry_and_Physics"
        if [ -d "$GEOM" ]; then
            "$HOME/Scripts/kitty_win.sh" --directory "$GEOM" /bin/zsh -ilc "nvim ROADMAP_MAESTRO.md"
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
        "$HOME/Scripts/kitty_win.sh" /bin/zsh -ilc "nvim '$FILE'"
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
            "$HOME/Scripts/kitty_win.sh" --directory "$DIR_PATH"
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
            "$FETCH_BIN" folders --force >/dev/null 2>&1 || true
            refresh_ubersicht quick-folders
        elif [ "$MOD" = "flashcards" ]; then
            "$FETCH_BIN" flashcards --force >/dev/null 2>&1 || true
            refresh_ubersicht flashcards
        elif [ "$MOD" = "audio" ]; then
            "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
        else
            "$FETCH_BIN" dock --force "$MOD" >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
        fi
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
            "$HOME/Scripts/kitty_win.sh" /bin/zsh -ilc "nvim '${MD_PATH//\'/\'\\\'\'}'"
        fi
        ;;
    kandly-unload-models)
        curl -sf -X POST "http://127.0.0.1:8765/api/local-models/unload" \
            -H "Content-Type: application/json" \
            -d '{"slot":"all"}' >/dev/null 2>&1 || true
        osascript -e 'display notification "Micro-modelos locales descargados de RAM" with title "Kandly"' >/dev/null 2>&1 || true
        "$FETCH_BIN" dock --force kandly >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        refresh_ubersicht flashcards
        ;;
    kandly-start-server)
        bash "$HOME/Documents/My_notes/studio_worker/scripts/install_server_autostart.sh" install 8765 >/dev/null 2>&1 || true
        sleep 1
        "$FETCH_BIN" dock --force kandly >/dev/null 2>&1 || true
        "$FETCH_BIN" flashcards --force >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        refresh_ubersicht flashcards
        ;;
    kandly-snip)
        if [ -x "$HOME/.local/bin/kandly-snip" ]; then
            "$HOME/.local/bin/kandly-snip" >/dev/null 2>&1 &
        fi
        ;;
    kandly-open-web)
        WAS_OFFLINE=0
        if ! curl -sf --max-time 0.5 "http://127.0.0.1:8765/health" >/dev/null 2>&1; then
            WAS_OFFLINE=1
        fi
        ensure_kandly_server || true
        open "http://127.0.0.1:8765/"
        if [ "$WAS_OFFLINE" -eq 1 ]; then
            ("$FETCH_BIN" dock --force kandly >/dev/null 2>&1 || true; refresh_ubersicht sequoia-dock; refresh_ubersicht flashcards) &
        fi
        ;;
    kandly-show-qr)
        if ensure_kandly_server; then
            open "http://127.0.0.1:8765/api/desktop/qr"
        else
            "$HOME/Scripts/kitty_win.sh" /bin/zsh -ilc "'$HOME/Documents/My_notes/Conectar_Kandly_Mac.command'"
        fi
        ;;
    kandly-open-session)
        ensure_kandly_server || true
        open "http://127.0.0.1:8765/#/session"
        ;;
    kandly-open-notebooks)
        ensure_kandly_server || true
        open "http://127.0.0.1:8765/#/notebooks"
        ;;
    yt-ensure)
        ensure_yt_daemon || true
        ;;
    yt-search-inline)
        X="${1:-0}"
        Y="${2:-0}"
        W="${3:-268}"
        H="${4:-31}"
        BG="${5:-#edeef2}"
        FG="${6:-#282930}"
        ensure_yt_daemon || true
        pkill -f "yt_search_overlay" >/dev/null 2>&1 || true
        if [ -x "$HOME/Scripts/widgets/yt_search_overlay" ]; then
            "$HOME/Scripts/widgets/yt_search_overlay" --inline "$X" "$Y" "$W" "$H" "$BG" "$FG" >/dev/null 2>&1 &
        fi
        ;;
    yt-radio-search-inline)
        X="${1:-0}"
        Y="${2:-0}"
        W="${3:-268}"
        H="${4:-31}"
        BG="${5:-#edeef2}"
        FG="${6:-#282930}"
        ensure_yt_daemon || true
        pkill -f "yt_search_overlay" >/dev/null 2>&1 || true
        if [ -x "$HOME/Scripts/widgets/yt_search_overlay" ]; then
            "$HOME/Scripts/widgets/yt_search_overlay" --inline "$X" "$Y" "$W" "$H" "$BG" "$FG" --radio >/dev/null 2>&1 &
        fi
        ;;
    yt-search|yt-search-pick)
        ensure_yt_daemon || true
        pkill -f "yt_search_overlay" >/dev/null 2>&1 || true
        COLORS="$("$FETCH_BIN" theme-colors 2>/dev/null || printf '#edeef2\n#282930\n')"
        BG="$(printf '%s\n' "$COLORS" | sed -n '1p')"
        FG="$(printf '%s\n' "$COLORS" | sed -n '2p')"
        if [ -x "$HOME/Scripts/widgets/yt_search_overlay" ]; then
            "$HOME/Scripts/widgets/yt_search_overlay" --spotlight "${BG:-#edeef2}" "${FG:-#282930}" >/dev/null 2>&1 &
        fi
        ;;
    yt-toggle)
        ensure_yt_daemon || true
        curl -sf -X POST "http://127.0.0.1:8767/api/toggle" \
            -H "Content-Type: application/json" -d '{}' >/dev/null 2>&1 || true
        ;;
    yt-stop)
        curl -sf -X POST "http://127.0.0.1:8767/api/stop" \
            -H "Content-Type: application/json" -d '{}' >/dev/null 2>&1 || true
        ;;
    yt-next)
        ensure_yt_daemon || true
        curl -sf -X POST "http://127.0.0.1:8767/api/next" \
            -H "Content-Type: application/json" -d '{}' >/dev/null 2>&1 || true
        ;;
    yt-prev)
        ensure_yt_daemon || true
        curl -sf -X POST "http://127.0.0.1:8767/api/prev" \
            -H "Content-Type: application/json" -d '{}' >/dev/null 2>&1 || true
        ;;
    net-speedtest)
        SHOULD_RUN="$("$FETCH_BIN" speedtest-start 2>/dev/null || echo 0)"
        if [ "$SHOULD_RUN" != "1" ]; then
            exit 0
        fi
        "$FETCH_BIN" dock --force hardware >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        (
            "$FETCH_BIN" speedtest-run >/dev/null 2>&1 || true
            "$FETCH_BIN" dock --force hardware >/dev/null 2>&1 || true
            SEQUOIA_NO_REFRESH=0 refresh_ubersicht sequoia-dock
        ) >/dev/null 2>&1 &
        ;;
    audio-bt-connect)
        MAC="${1:-}"
        NAME="${2:-}"
        if [ -n "$MAC" ]; then
            /opt/homebrew/bin/blueutil --connect "$MAC" >/dev/null 2>&1 || true
            i=0
            while [ "$i" -lt 10 ]; do
                if [ "$(/opt/homebrew/bin/blueutil --is-connected "$MAC" 2>/dev/null || echo 0)" = "1" ]; then
                    break
                fi
                sleep 0.25
                i=$((i + 1))
            done
            if [ -n "$NAME" ]; then
                "$FETCH_BIN" audio-set-target "$NAME" --if-exists >/dev/null 2>&1 || true
            fi
            rm -f "$HOME/.cache/sequoia-widgets/bt_devices.json" "$HOME/.cache/sequoia-widgets/audio.json"
            "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
        fi
        ;;
    audio-bt-disconnect)
        MAC="${1:-}"
        if [ -n "$MAC" ]; then
            /opt/homebrew/bin/blueutil --disconnect "$MAC" >/dev/null 2>&1 || true
            sleep 0.4
            rm -f "$HOME/.cache/sequoia-widgets/bt_devices.json" "$HOME/.cache/sequoia-widgets/audio.json"
            "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
        fi
        ;;
    audio-set-output)
        NAME="${1:-}"
        if [ -n "$NAME" ]; then
            "$FETCH_BIN" audio-set-target "$NAME" >/dev/null 2>&1 || true
            rm -f "$HOME/.cache/sequoia-widgets/audio.json"
            "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
        fi
        ;;
    audio-toggle-mic)
        "$FETCH_BIN" audio-toggle-mic >/dev/null 2>&1 || true
        rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    audio-eq-preset)
        PRESET="${1:-Standard}"
        "$FETCH_BIN" audio-eq-preset "$PRESET" >/dev/null 2>&1 || true
        rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    audio-eq-bands)
        PRESET="${1:-Custom 1}"
        CSV="${2:-}"
        if [ -n "$CSV" ]; then
            "$FETCH_BIN" audio-eq-bands "$PRESET" "$CSV" >/dev/null 2>&1 || true
            rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        fi
        ;;
    audio-eq-toggle)
        EQ_APP="$HOME/Scripts/widgets/SequoiaEQ.app"
        mkdir -p "$HOME/.cache/sequoia-widgets"
        STATE="$("$FETCH_BIN" audio-eq-toggle 2>/dev/null || echo OFF)"
        if [ "$STATE" = "ON" ] && [ -d "$EQ_APP" ]; then
            open -g -a "$EQ_APP"
            sleep 0.8
        fi
        rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    audio-install-blackhole)
        "$HOME/Scripts/kitty_win.sh" /bin/zsh -ilc 'brew install --cask blackhole-2ch && sudo killall coreaudiod; echo ""; echo "BlackHole 2ch listo! Presiona Enter para cerrar."; read'
        ;;
    audio-find-buds)
        MODE="${1:-both}"
        FIND_PID_FILE="/tmp/yt-find-buds.pid"
        FIND_WAV="/tmp/yt-find-buds.wav"
        if [ -f "$FIND_PID_FILE" ]; then
            OLD_PID="$(head -n 1 "$FIND_PID_FILE" 2>/dev/null || true)"
            if [ -n "$OLD_PID" ]; then
                kill "$OLD_PID" >/dev/null 2>&1 || true
            fi
        fi
        pkill -f "afplay $FIND_WAV" >/dev/null 2>&1 || true
        rm -f "$FIND_PID_FILE"
        if [ "$MODE" = "stop" ]; then
            rm -f "$HOME/.cache/sequoia-widgets/audio.json"
            "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
            exit 0
        fi
        case "$MODE" in
            left)  PAN_EXPR="pan=stereo|c0=c0|c1=0*c0" ;;
            right) PAN_EXPR="pan=stereo|c0=0*c0|c1=c0" ;;
            *)     MODE="both"; PAN_EXPR="pan=stereo|c0=c0|c1=c0" ;;
        esac
        ffmpeg -y -hide_banner -loglevel error \
            -f lavfi -i "aevalsrc=0.42*(0.65*sin(2*PI*3000*t)+0.35*sin(2*PI*3800*t))*gt(mod(t\,0.45)\,0.22):s=44100:d=6" \
            -af "$PAN_EXPR" \
            "$FIND_WAV" >/dev/null 2>&1 || exit 1
        (
            afplay "$FIND_WAV" >/dev/null 2>&1
            rm -f "$FIND_PID_FILE"
            "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
            SEQUOIA_NO_REFRESH=0 refresh_ubersicht sequoia-dock
        ) >/dev/null 2>&1 &
        SUB_PID=$!
        sleep 0.1
        AF_PID="$(pgrep -P "$SUB_PID" afplay 2>/dev/null || echo "$SUB_PID")"
        printf '%s\n%s\n' "$AF_PID" "$MODE" > "$FIND_PID_FILE"
        rm -f "$HOME/.cache/sequoia-widgets/audio.json"
        "$FETCH_BIN" dock --force audio >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    wa-open-chat)
        JID="${1:-}"
        if [[ "$JID" =~ ^[0-9]+@s\.whatsapp\.net$ ]]; then
            PHONE="${JID%%@s.whatsapp.net}"
            open "whatsapp://send?phone=$PHONE" >/dev/null 2>&1 || open -a WhatsApp >/dev/null 2>&1 || true
        else
            open -a WhatsApp >/dev/null 2>&1 || true
        fi
        ;;
    wa-fav-toggle)
        NAME="${1:-}"
        if [ -n "$NAME" ]; then
            "$FETCH_BIN" whatsapp --fav-toggle "$NAME" >/dev/null 2>&1 || true
            refresh_ubersicht whatsapp
        fi
        ;;
    wa-refresh)
        rm -f "$HOME/.cache/sequoia-widgets/whatsapp.json"
        refresh_ubersicht whatsapp
        ;;
    ada-toggle|ada-voice)
        "$HOME/Scripts/ada/ada_ctl.sh" toggle
        ;;
    ada-mic)
        "$HOME/Scripts/ada/ada_ctl.sh" mic
        ;;
    ada-text)
        "$HOME/Scripts/ada/ada_ctl.sh" text
        ;;
    ada-wake-toggle)
        "$HOME/Scripts/ada/ada_ctl.sh" wake-toggle
        ;;
    ada-stop)
        "$HOME/Scripts/ada/ada_ctl.sh" stop
        ;;
    ada-reset)
        "$HOME/Scripts/ada/ada_ctl.sh" reset
        ;;
    *)
        echo "Unknown action: $CMD" >&2
        exit 1
        ;;
esac
