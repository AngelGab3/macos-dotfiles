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
    open-dj)
        DJ_WIN_ID=$(aerospace list-windows --all --format '%{window-id}|%{window-title}' 2>/dev/null | awk -F'|' '$2 ~ /Sequoia DJ/ {print $1; exit}')
        if [ -n "${DJ_WIN_ID:-}" ] && pgrep -x sequoia-dj >/dev/null 2>&1; then
            aerospace focus --window-id "$DJ_WIN_ID" >/dev/null 2>&1 || open -a kitty
        else
            "$HOME/Scripts/kitty_win.sh" --title "Sequoia DJ" /bin/zsh -ilc "'$HOME/Scripts/bin/sequoia-dj'"
        fi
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
            TPL="$HOME/Notes/templates/diario.md"
            if [ -f "$TPL" ]; then
                sed "s/{{date}}/$TODAY/g" "$TPL" > "$FILE"
            else
                cat > "$FILE" <<EOF
# $TODAY

## Tareas
- [ ] 

## Notas rápidas
- 
EOF
            fi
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
        PHONE="${2:-}"
        RAW_P=""
        if [[ -n "$PHONE" ]]; then
            RAW_P="$(printf '%s' "$PHONE" | tr -cd '0-9')"
        elif [[ "$JID" =~ ^[0-9]+@s\.whatsapp\.net$ ]]; then
            RAW_P="${JID%%@s.whatsapp.net}"
        fi
        if [[ "$RAW_P" =~ ^521[0-9]{10}$ ]]; then
            RAW_P="52${RAW_P:3}"
        fi
        if [[ "$RAW_P" =~ ^[0-9]+$ ]]; then
            open "whatsapp://send?phone=$RAW_P" >/dev/null 2>&1 || open -a WhatsApp >/dev/null 2>&1 || true
        else
            open -a WhatsApp >/dev/null 2>&1 || true
        fi
        ;;
    call-phone)
        RAW_PHONE="${1:-}"
        CLEAN_PHONE="$(printf '%s' "$RAW_PHONE" | tr -cd '+0-9')"
        if [[ "$CLEAN_PHONE" =~ ^\+?521([0-9]{10})$ ]]; then
            CLEAN_PHONE="+52${BASH_REMATCH[1]}"
        fi
        if [ -z "$CLEAN_PHONE" ]; then
            echo "missing_phone" >&2
            exit 1
        fi
        open "tel://${CLEAN_PHONE}" >/dev/null 2>&1 || exit 1
        ;;
    call-facetime)
        TARGET="${1:-}"
        MODE="${2:-audio}"
        CLEAN_TARGET="$(printf '%s' "$TARGET" | tr -cd '+0-9a-zA-Z@._-')"
        if [[ "$CLEAN_TARGET" =~ ^\+?521([0-9]{10})$ ]]; then
            CLEAN_TARGET="+52${BASH_REMATCH[1]}"
        fi
        if [ -z "$CLEAN_TARGET" ]; then
            echo "missing_target" >&2
            exit 1
        fi
        if [ "$MODE" = "video" ]; then
            open "facetime://${CLEAN_TARGET}" >/dev/null 2>&1 || exit 1
        else
            open "facetime-audio://${CLEAN_TARGET}" >/dev/null 2>&1 || exit 1
        fi
        ;;
    call-whatsapp)
        PHONE="${1:-}"
        NAME="${2:-}"
        MODE="${3:-audio}"
        if [ -z "$PHONE" ] && [ -z "$NAME" ]; then
            echo "missing_args" >&2
            exit 1
        fi
        NORM_PHONE="$(printf '%s' "$PHONE" | tr -cd '0-9')"
        if [[ "$NORM_PHONE" =~ ^521[0-9]{10}$ ]]; then
            NORM_PHONE="52${NORM_PHONE:3}"
        fi
        ADA_BIN="$BIN_DIR/sequoia-ada"
        if [ ! -x "$ADA_BIN" ]; then
            exit 1
        fi
        CLIP_TMP="$(mktemp -t ada_clip.XXXXXX)"
        ERR_TMP="$(mktemp -t ada_wa_call_err.XXXXXX)"
        pbpaste > "$CLIP_TMP" 2>/dev/null || true
        restore_call_clip() {
            if [ -f "$CLIP_TMP" ]; then
                pbcopy < "$CLIP_TMP" 2>/dev/null || true
                rm -f "$CLIP_TMP"
            fi
            rm -f "$ERR_TMP"
        }
        trap restore_call_clip EXIT

        check_call_osa_err() {
            local rc="$1"
            if [ "$rc" -ne 0 ]; then
                if grep -qiE "1002|1719|assistive|not allowed to send keystrokes|accessibility|accesibilidad" "$ERR_TMP" 2>/dev/null; then
                    cat "$ERR_TMP" >&2
                    exit 2
                fi
                cat "$ERR_TMP" >&2
                exit "$rc"
            fi
        }

        # Check 1: if the target chat is already open in WhatsApp, call immediately (no URL needed)
        open -a WhatsApp >/dev/null 2>&1 || true
        sleep 0.25
        if [ -n "$NAME" ] && "$ADA_BIN" wa-ax-call "$MODE" --dry-run --expect "$NAME" >/dev/null 2>&1; then
            "$ADA_BIN" wa-ax-call "$MODE" --expect "$NAME" >/dev/null 2>&1
            exit $?
        fi

        # Check 2: try normalized whatsapp://send?phone=... then verify chat header via AXUIElement
        NEED_SEARCH=1
        if [[ "$NORM_PHONE" =~ ^[0-9]+$ ]]; then
            open "whatsapp://send?phone=$NORM_PHONE" >/dev/null 2>&1 || open -a WhatsApp >/dev/null 2>&1 || true
            sleep 0.9
            if [ -n "$NAME" ]; then
                if "$ADA_BIN" wa-ax-call "$MODE" --dry-run --expect "$NAME" >/dev/null 2>&1; then
                    "$ADA_BIN" wa-ax-call "$MODE" --expect "$NAME" >/dev/null 2>&1
                    exit $?
                fi
                # Dismiss any "Link no válido" alert before falling back to Cmd+F search (native CGEvent)
                "$ADA_BIN" wa-ax-send dismiss-esc >/dev/null 2>&1 || true
            else
                NEED_SEARCH=0
            fi
        fi

        # Check 3: Cmd+F search fallback for $NAME via native CGEvent (no System Events prompt)
        if [ "$NEED_SEARCH" -eq 1 ] && [ -n "$NAME" ]; then
            open -a WhatsApp >/dev/null 2>&1 || true
            sleep 0.45
            printf '%s' "$NAME" | pbcopy
            "$ADA_BIN" wa-ax-send search-select >/dev/null 2>"$ERR_TMP"
            rc="$?"
            if [ "$rc" -ne 0 ]; then
                cat "$ERR_TMP" >&2
                exit "$rc"
            fi
        fi

        # Safely locate and press the exact Voice/Video Call button via native macOS AXUIElement
        # (matches NavigationBar_CallButton / NavigationBar_VideoCallButton + localized labels;
        # exits 2 if Accessibility is missing, 3 if button cannot be reliably identified, never blind clicks).
        open -a WhatsApp >/dev/null 2>&1 || true
        sleep 0.35
        if [ -n "$NAME" ]; then
            "$ADA_BIN" wa-ax-call "$MODE" --expect "$NAME" >/dev/null 2>&1
        else
            "$ADA_BIN" wa-ax-call "$MODE" >/dev/null 2>&1
        fi
        exit $?
        ;;
    wa-send-message)
        PHONE="${1:-}"
        NAME="${2:-}"
        MSG="${3:-}"
        if [ -z "$MSG" ] || { [ -z "$PHONE" ] && [ -z "$NAME" ]; }; then
            echo "missing_args" >&2
            exit 1
        fi
        NORM_PHONE="$(printf '%s' "$PHONE" | tr -cd '0-9')"
        if [[ "$NORM_PHONE" =~ ^521[0-9]{10}$ ]]; then
            NORM_PHONE="52${NORM_PHONE:3}"
        fi
        ADA_BIN="$BIN_DIR/sequoia-ada"
        WA_LOG="$HOME/.cache/sequoia-ada/wa_action.log"
        mkdir -p "$(dirname "$WA_LOG")" 2>/dev/null || true
        CLIP_TMP="$(mktemp -t ada_clip.XXXXXX)"
        ERR_TMP="$(mktemp -t ada_wa_err.XXXXXX)"
        pbpaste > "$CLIP_TMP" 2>/dev/null || true
        restore_clip() {
            if [ -f "$CLIP_TMP" ]; then
                pbcopy < "$CLIP_TMP" 2>/dev/null || true
                rm -f "$CLIP_TMP"
            fi
            rm -f "$ERR_TMP"
        }
        trap restore_clip EXIT

        check_osascript_err() {
            local rc="$1"
            if [ "$rc" -ne 0 ]; then
                cat "$ERR_TMP" >> "$WA_LOG" 2>/dev/null || true
                if grep -qiE "1002|1719|assistive|not allowed to send keystrokes|accessibility|accesibilidad" "$ERR_TMP" 2>/dev/null; then
                    cat "$ERR_TMP" >&2
                    exit 2
                fi
                cat "$ERR_TMP" >&2
                exit 1
            fi
        }

        if [ -x "$ADA_BIN" ]; then
            if [[ "$NORM_PHONE" =~ ^[0-9]+$ ]]; then
                open "whatsapp://send?phone=$NORM_PHONE" >/dev/null 2>&1 || open -a WhatsApp >/dev/null 2>&1 || true
                sleep 0.75
                printf '%s' "$MSG" | pbcopy
                "$ADA_BIN" wa-ax-send paste-enter >/dev/null 2>"$ERR_TMP"
                rc="$?"
                if [ "$rc" -ne 0 ]; then
                    printf '[%s] wa-send-message paste-enter rc=%s name=%s\n' "$(date -Iseconds)" "$rc" "$NAME" >> "$WA_LOG" 2>/dev/null || true
                    cat "$ERR_TMP" >&2
                    exit "$rc"
                fi
            else
                open -a WhatsApp >/dev/null 2>&1 || true
                sleep 0.50
                printf '%s' "$NAME" | pbcopy
                "$ADA_BIN" wa-ax-send search-select >/dev/null 2>"$ERR_TMP"
                rc="$?"
                if [ "$rc" -ne 0 ]; then
                    printf '[%s] wa-send-message search-select rc=%s name=%s\n' "$(date -Iseconds)" "$rc" "$NAME" >> "$WA_LOG" 2>/dev/null || true
                    cat "$ERR_TMP" >&2
                    exit "$rc"
                fi
                printf '%s' "$MSG" | pbcopy
                sleep 0.15
                "$ADA_BIN" wa-ax-send paste-enter >/dev/null 2>"$ERR_TMP"
                rc="$?"
                if [ "$rc" -ne 0 ]; then
                    printf '[%s] wa-send-message paste-enter rc=%s name=%s\n' "$(date -Iseconds)" "$rc" "$NAME" >> "$WA_LOG" 2>/dev/null || true
                    cat "$ERR_TMP" >&2
                    exit "$rc"
                fi
            fi
        elif [[ "$NORM_PHONE" =~ ^[0-9]+$ ]]; then
            open "whatsapp://send?phone=$NORM_PHONE" >/dev/null 2>&1 || open -a WhatsApp >/dev/null 2>&1 || true
            printf '%s' "$MSG" | pbcopy
            osascript >/dev/null 2>"$ERR_TMP" <<'OSA'
tell application "WhatsApp" to activate
delay 0.75
tell application "System Events"
    tell process "WhatsApp"
        keystroke "v" using command down
        delay 0.25
        key code 36
    end tell
end tell
OSA
            check_osascript_err "$?"
        else
            printf '%s' "$NAME" | pbcopy
            osascript >/dev/null 2>"$ERR_TMP" <<'OSA'
tell application "WhatsApp" to activate
delay 0.55
tell application "System Events"
    tell process "WhatsApp"
        key code 53
        delay 0.15
        keystroke "f" using command down
        delay 0.30
        keystroke "a" using command down
        delay 0.10
        keystroke "v" using command down
        delay 0.65
        key code 125
        delay 0.15
        key code 36
        delay 0.45
    end tell
end tell
OSA
            check_osascript_err "$?"
            printf '%s' "$MSG" | pbcopy
            osascript >/dev/null 2>"$ERR_TMP" <<'OSA'
tell application "System Events"
    tell process "WhatsApp"
        keystroke "v" using command down
        delay 0.25
        key code 36
    end tell
end tell
OSA
            check_osascript_err "$?"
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
    focus-toggle)
        RES="$("$FETCH_BIN" focus-toggle 2>/dev/null || echo '{}')"
        IS_ON="$(/usr/bin/python3 -c 'import json,sys; print("1" if json.loads(sys.argv[1]).get("focus_active") else "0")' "$RES" 2>/dev/null || echo "0")"
        if [ "$IS_ON" = "1" ]; then
            [ -x "$HOME/Scripts/widgets/sound_kit.sh" ] && "$HOME/Scripts/widgets/sound_kit.sh" focus_start >/dev/null 2>&1 || true
            osascript -e 'display notification "Pomodoro + Lock + Caffeinate activos · animaciones en pausa" with title "Focus Mode ON"' >/dev/null 2>&1 || true
        else
            [ -x "$HOME/Scripts/widgets/sound_kit.sh" ] && "$HOME/Scripts/widgets/sound_kit.sh" tick >/dev/null 2>&1 || true
            osascript -e 'display notification "Entorno restaurado" with title "Focus Mode OFF"' >/dev/null 2>&1 || true
        fi
        refresh_ubersicht sequoia-dock
        refresh_ubersicht math-clock
        refresh_ubersicht youtube-orb
        ;;
    focus-on)
        "$FETCH_BIN" focus-on >/dev/null 2>&1 || true
        [ -x "$HOME/Scripts/widgets/sound_kit.sh" ] && "$HOME/Scripts/widgets/sound_kit.sh" focus_start >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        refresh_ubersicht math-clock
        refresh_ubersicht youtube-orb
        ;;
    focus-off)
        "$FETCH_BIN" focus-off >/dev/null 2>&1 || true
        [ -x "$HOME/Scripts/widgets/sound_kit.sh" ] && "$HOME/Scripts/widgets/sound_kit.sh" tick >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        refresh_ubersicht math-clock
        refresh_ubersicht youtube-orb
        ;;
    idle-toggle)
        "$FETCH_BIN" idle-toggle >/dev/null 2>&1 || true
        [ -x "$HOME/Scripts/widgets/sound_kit.sh" ] && "$HOME/Scripts/widgets/sound_kit.sh" tick >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    showcase-toggle)
        RES="$("$FETCH_BIN" feature-toggle showcase_mode 2>/dev/null || echo '{}')"
        IS_ON="$(/usr/bin/python3 -c 'import json,sys; print("1" if json.loads(sys.argv[1]).get("showcase_mode") else "0")' "$RES" 2>/dev/null || echo "0")"
        if [ "$IS_ON" = "1" ]; then
            osascript -e 'display notification "Datos sensibles ocultos en widgets" with title "Showcase Mode ON"' >/dev/null 2>&1 || true
        else
            osascript -e 'display notification "Vista real restaurada" with title "Showcase Mode OFF"' >/dev/null 2>&1 || true
        fi
        [ -x "$HOME/Scripts/widgets/sound_kit.sh" ] && "$HOME/Scripts/widgets/sound_kit.sh" tick >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        refresh_ubersicht whatsapp
        refresh_ubersicht quick-folders
        refresh_ubersicht flashcards
        ;;
    quiet-toggle)
        "$FETCH_BIN" feature-toggle quiet_mode >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    feature-toggle)
        KEY="${1:-}"
        if [ -n "$KEY" ]; then
            "$FETCH_BIN" feature-toggle "$KEY" >/dev/null 2>&1 || true
            [ -x "$HOME/Scripts/widgets/sound_kit.sh" ] && "$HOME/Scripts/widgets/sound_kit.sh" tick >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
            refresh_ubersicht math-clock
            refresh_ubersicht youtube-orb
            refresh_ubersicht whatsapp
            refresh_ubersicht quick-folders
        fi
        ;;
    theme-apply)
        PRESET="${1:-sequoia-monochrome-light}"
        TINT="${2:-}"
        if [ "$TINT" = "--tint" ]; then
            /bin/bash "$HOME/Scripts/set_wallpaper.sh" --preset "$PRESET" --current --tint >/dev/null 2>&1 || true
        else
            /bin/bash "$HOME/Scripts/set_wallpaper.sh" --preset "$PRESET" --current >/dev/null 2>&1 || true
        fi
        refresh_ubersicht sequoia-dock
        refresh_ubersicht math-clock
        refresh_ubersicht youtube-orb
        ;;
    theme-cycle)
        /bin/bash "$HOME/Scripts/set_wallpaper.sh" --cycle-theme >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        refresh_ubersicht math-clock
        refresh_ubersicht youtube-orb
        ;;
    wallpaper-set)
        WALL_PATH="${1:-}"
        if [ -n "$WALL_PATH" ] && [ -f "$WALL_PATH" ]; then
            /bin/bash "$HOME/Scripts/set_wallpaper.sh" "$WALL_PATH" >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
            refresh_ubersicht math-clock
        fi
        ;;
    workspace-go)
        WS_ID="${1:-}"
        if [ -n "$WS_ID" ]; then
            /opt/homebrew/bin/aerospace workspace "$WS_ID" >/dev/null 2>&1 || true
            refresh_ubersicht sequoia-dock
        fi
        ;;
    timer-set)
        SECS="${1:-600}"
        "$POMO_BIN" timer set "$SECS" >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    timer-toggle)
        "$POMO_BIN" timer toggle >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    timer-reset)
        "$POMO_BIN" timer reset >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    sw-toggle)
        "$POMO_BIN" stopwatch toggle >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    sw-reset)
        "$POMO_BIN" stopwatch reset >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    sw-lap)
        "$POMO_BIN" stopwatch lap >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    clock-tab)
        TAB="${1:-pomodoro}"
        "$POMO_BIN" tab "$TAB" >/dev/null 2>&1 || true
        refresh_ubersicht sequoia-dock
        ;;
    quick-note)
        pkill -f "quick_note_overlay" >/dev/null 2>&1 || true
        COLORS="$("$FETCH_BIN" theme-colors 2>/dev/null || printf '#0e0f14\n#f4f5f8\n')"
        BG="$(printf '%s\n' "$COLORS" | sed -n '1p')"
        FG="$(printf '%s\n' "$COLORS" | sed -n '2p')"
        if [ -x "$HOME/Scripts/widgets/quick_note_overlay" ]; then
            "$HOME/Scripts/widgets/quick_note_overlay" "${BG:-#0e0f14}" "${FG:-#f4f5f8}" >/dev/null 2>&1 &
        else
            "$HOME/Scripts/widgets/actions.sh" open-daily-note
        fi
        ;;
    clip-history)
        if [ -d "/Applications/Raycast.app" ]; then
            open "raycast://extensions/raycast/clipboard-history/clipboard-history" >/dev/null 2>&1 || true
        else
            osascript -e 'display notification "Instala Raycast para el historial de portapapeles" with title "Sequoia"' >/dev/null 2>&1 || true
        fi
        ;;
    aspire-ssh)
        "$HOME/Scripts/kitty_win.sh" --title "Aspire SSH" /bin/zsh -ilc '
            HOST=""
            for cand in 192.168.100.54 Aspire.local aspire 100.126.202.25; do
                if ssh -o ConnectTimeout=2 -o BatchMode=yes -o StrictHostKeyChecking=accept-new "tesla@${cand}" true 2>/dev/null; then
                    HOST="${cand}"
                    break
                fi
            done
            if [ -z "${HOST}" ]; then
                echo "No se pudo conectar a tesla@Aspire (LAN ni Tailscale)."
                echo ""
                read -k1 "?Presiona una tecla para cerrar..."
                exit 1
            fi
            echo "Conectando a tesla@${HOST}..."
            exec ssh -t "tesla@${HOST}"
        '
        ;;
    aspire-screen-toggle)
        ASPIRE_HOST=""
        ASPIRE_MODE=""
        for cand in 192.168.100.54 Aspire.local aspire 100.126.202.25; do
            if ssh -o ConnectTimeout=2 -o BatchMode=yes -o StrictHostKeyChecking=accept-new "tesla@${cand}" true 2>/dev/null; then
                ASPIRE_HOST="${cand}"
                case "${cand}" in
                    192.168.*|*.local) ASPIRE_MODE="lan" ;;
                    *) ASPIRE_MODE="tailscale" ;;
                esac
                break
            fi
        done
        if [ -z "${ASPIRE_HOST}" ]; then
            osascript -e 'display notification "No se pudo conectar a la Acer Aspire (LAN ni Tailscale)" with title "Sequoia · Aspire"' >/dev/null 2>&1 || true
            exit 1
        fi

        if ssh -o ConnectTimeout=3 -o BatchMode=yes "tesla@${ASPIRE_HOST}" 'pgrep -x moonlight >/dev/null 2>&1'; then
            ssh -o ConnectTimeout=3 -o BatchMode=yes "tesla@${ASPIRE_HOST}" 'pkill -x moonlight >/dev/null 2>&1 || true'
            osascript -e 'display notification "Monitor secundario en Aspire detenido" with title "Sequoia · Aspire"' >/dev/null 2>&1 || true
            exit 0
        fi

        # Asegurar pantalla virtual en BetterDisplay (1376x774 HiDPI @ 60Hz)
        BD_BIN="/Applications/BetterDisplay.app/Contents/MacOS/BetterDisplay"
        if [ -x "$BD_BIN" ]; then
            open -gja BetterDisplay >/dev/null 2>&1 || true
            "$BD_BIN" set -nameLike="Virtual" -resolution=1376x774 -hiDPI=on -refreshRate=60 >/dev/null 2>&1 || true
        fi

        # Asegurar que Sunshine capture la pantalla virtual (3) y esté escuchando
        SUN_CONF="$HOME/.config/sunshine/sunshine.conf"
        mkdir -p "$(dirname "$SUN_CONF")"
        if [ ! -f "$SUN_CONF" ] || ! grep -qE '^[[:space:]]*output_name[[:space:]]*=' "$SUN_CONF"; then
            printf 'output_name = 3\n' >> "$SUN_CONF"
        fi
        if ! lsof -nP -iTCP:47989 -sTCP:LISTEN >/dev/null 2>&1; then
            /opt/homebrew/bin/brew services start lizardbyte/homebrew/sunshine >/dev/null 2>&1 || true
            for _ in 1 2 3 4 5; do
                if lsof -nP -iTCP:47989 -sTCP:LISTEN >/dev/null 2>&1; then
                    break
                fi
                sleep 1
            done
        fi

        # Elegir IP de la Mac según si llegamos por LAN o por Tailscale
        if [ "$ASPIRE_MODE" = "lan" ]; then
            MAC_IP="$(ipconfig getifaddr en0 2>/dev/null || true)"
        else
            MAC_IP="$(/opt/homebrew/bin/tailscale ip -4 2>/dev/null | head -n1 || true)"
        fi
        if [ -z "${MAC_IP:-}" ]; then
            MAC_IP="$(/opt/homebrew/bin/tailscale ip -4 2>/dev/null | head -n1 || ipconfig getifaddr en0 2>/dev/null || true)"
        fi
        if [ -z "${MAC_IP:-}" ]; then
            osascript -e 'display notification "No se pudo detectar la IP local/Tailscale de tu Mac" with title "Sequoia · Aspire"' >/dev/null 2>&1 || true
            exit 1
        fi

        ssh -o ConnectTimeout=4 -o BatchMode=yes "tesla@${ASPIRE_HOST}" \
            "nohup ~/Scripts/mac-monitor.sh --display-mode fullscreen --fps 60 --resolution 1366x768 --video-decoder hardware --keep-awake stream '${MAC_IP}' 'Desktop' >/tmp/moonlight.log 2>&1 < /dev/null &"
        osascript -e "display notification \"Compartiendo pantalla con Acer Aspire (${ASPIRE_HOST})…\" with title \"Sequoia · Aspire\"" >/dev/null 2>&1 || true
        ;;
    run-doctor)
        "$HOME/Scripts/kitty_win.sh" --title "Sequoia Doctor" -o remember_window_size=no -o initial_window_width=102c -o initial_window_height=34c /bin/zsh -ilc "$HOME/Scripts/bin/sequoia-doctor; echo ''; read -k1 '?Presiona una tecla para cerrar...'"
        ;;
    *)
        echo "Unknown action: $CMD" >&2
        exit 1
        ;;
esac
