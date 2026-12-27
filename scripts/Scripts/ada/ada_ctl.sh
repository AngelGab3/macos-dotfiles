#!/bin/bash
set -u

export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH"

CMD="${1:-toggle_voice}"
APP_DIR="$HOME/Scripts/widgets/Ada.app"
BIN="$APP_DIR/Contents/MacOS/Ada"

if [ ! -x "$BIN" ]; then
    echo "Ada.app no está compilada. Ejecuta: $HOME/Scripts/ada/build_ada.sh" >&2
    exit 1
fi

case "$CMD" in
    toggle|toggle_voice)
        ACTION="toggle_voice"
        ;;
    voice)
        ACTION="voice"
        ;;
    mic)
        ACTION="mic"
        ;;
    text)
        ACTION="text"
        ;;
    wake-toggle|toggle_wake)
        ACTION="toggle_wake"
        ;;
    wake-on|wake_on)
        ACTION="wake_on"
        ;;
    wake-off|wake_off)
        ACTION="wake_off"
        ;;
    stop)
        ACTION="stop"
        ;;
    reset)
        ACTION="reset"
        ;;
    deep)
        ACTION="deep"
        ;;
    theme-reload|theme_reload)
        ACTION="theme_reload"
        ;;
    background|start)
        if ! pgrep -f "Ada\.app/Contents/MacOS/Ada" >/dev/null 2>&1; then
            open -g -a "$APP_DIR" --args --background
        fi
        exit 0
        ;;
    status)
        if pgrep -f "Ada\.app/Contents/MacOS/Ada" >/dev/null 2>&1; then
            echo "Ada.app: running"
        else
            echo "Ada.app: stopped"
        fi
        if [ -x "$HOME/Scripts/bin/sequoia-ada" ]; then
            "$HOME/Scripts/bin/sequoia-ada" --status
        else
            /usr/bin/python3 "$HOME/Scripts/ada/ada_router.py" --status
        fi
        exit 0
        ;;
    *)
        echo "Uso: ada_ctl.sh [toggle|voice|text|wake-toggle|wake-on|wake-off|stop|reset|deep|start|status]" >&2
        exit 1
        ;;
esac

if pgrep -f "Ada\.app/Contents/MacOS/Ada" >/dev/null 2>&1; then
    # Instant IPC via single-instance check in Ada binary (~15ms)
    "$BIN" --action "$ACTION" >/dev/null 2>&1 &
else
    open -a "$APP_DIR" --args --action "$ACTION" >/dev/null 2>&1 &
fi
