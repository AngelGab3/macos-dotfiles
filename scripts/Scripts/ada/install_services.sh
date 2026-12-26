#!/bin/bash
set -euo pipefail

export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
PLUGIN_SRC="$REPO_ROOT/antigravity/sequoia-assistant"
LAUNCH_AGENTS_DIR="$HOME/Library/LaunchAgents"
LOG_DIR="$HOME/.cache/sequoia-ada"
CONFIG_DIR="$HOME/.config/sequoia-ada"
UID_NUM="$(id -u)"

AGY_BIN="$(command -v agy || echo /opt/homebrew/bin/agy)"
if [ ! -x "$AGY_BIN" ]; then
    echo "Error: no se encontró el binario 'agy' en PATH." >&2
    exit 1
fi

mkdir -p "$LAUNCH_AGENTS_DIR" "$LOG_DIR" "$CONFIG_DIR"

# 1. Default config (only created if absent so user overrides persist)
if [ ! -f "$CONFIG_DIR/config.json" ]; then
    cat > "$CONFIG_DIR/config.json" <<JSON
{
  "level1_model": "gemini-4-hydrogen-low",
  "level2_model": "gemini-pro-orchestrator-neon",
  "level2_fallback_model": "gemini-4-neon-high",
  "agent": "",
  "session_ttl_seconds": 900,
  "level1_timeout_seconds": 90,
  "level2_timeout_seconds": 240,
  "max_spoken_chars": 650,
  "yt_daemon_url": "http://127.0.0.1:8767",
  "agy_bin": "$AGY_BIN"
}
JSON
fi

# 2. Validate & install local Antigravity plugin (sequoia-assistant)
if [ -d "$PLUGIN_SRC" ]; then
    echo "[1/4] Validando e instalando plugin sequoia-assistant..."
    "$AGY_BIN" plugin validate --strict "$PLUGIN_SRC"
    "$AGY_BIN" plugin install "$PLUGIN_SRC"
fi

# 3. Compile & sign native Swift overlay Ada.app
echo "[2/4] Compilando Ada.app..."
/bin/bash "$SCRIPT_DIR/build_ada.sh"

# 4. Install persistent LaunchAgent for `agy server run`
AGY_PLIST="$LAUNCH_AGENTS_DIR/com.sequoia.agy-server.plist"
echo "[3/4] Instalando LaunchAgent $AGY_PLIST ..."
cat > "$AGY_PLIST" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.sequoia.agy-server</string>

  <key>ProgramArguments</key>
  <array>
    <string>$AGY_BIN</string>
    <string>server</string>
    <string>run</string>
  </array>

  <key>WorkingDirectory</key>
  <string>$HOME</string>

  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key>
    <string>$HOME</string>
    <key>PATH</key>
    <string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin</string>
  </dict>

  <key>RunAtLoad</key>
  <true/>

  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>

  <key>ThrottleInterval</key>
  <integer>5</integer>

  <key>StandardOutPath</key>
  <string>$LOG_DIR/agy-server.out.log</string>
  <key>StandardErrorPath</key>
  <string>$LOG_DIR/agy-server.err.log</string>
</dict>
</plist>
PLIST

reload_launch_agent() {
    local label="$1"
    local plist="$2"
    launchctl bootout "gui/$UID_NUM/$label" >/dev/null 2>&1 || true
    # Wait for launchd to finish unloading the previous registration (prevents EIO / code 5)
    for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
        if ! launchctl print "gui/$UID_NUM/$label" >/dev/null 2>&1; then
            break
        fi
        sleep 0.2
    done
    if ! launchctl bootstrap "gui/$UID_NUM" "$plist" 2>/dev/null; then
        sleep 0.6
        launchctl bootstrap "gui/$UID_NUM" "$plist"
    fi
}

# Stop any ad-hoc agy server before handing off to launchd
"$AGY_BIN" server stop >/dev/null 2>&1 || true
reload_launch_agent "com.sequoia.agy-server" "$AGY_PLIST"
launchctl kickstart -k "gui/$UID_NUM/com.sequoia.agy-server" >/dev/null 2>&1 || true

# Wait briefly for agy server to be ready
for _ in 1 2 3 4 5 6 7 8 9 10; do
    if "$AGY_BIN" server status 2>/dev/null | grep -q "Status: running"; then
        break
    fi
    sleep 0.5
done

# 5. Install LaunchAgent for Ada.app (--background) so wake-word "Ada" & Alt+V are ready on login
ADA_PLIST="$LAUNCH_AGENTS_DIR/com.sequoia.ada-overlay.plist"
WIDGETS_REAL="$(cd "$SCRIPT_DIR/../widgets" && pwd -P)"
ADA_BIN="$WIDGETS_REAL/Ada.app/Contents/MacOS/Ada"
echo "[4/4] Instalando LaunchAgent $ADA_PLIST ..."
cat > "$ADA_PLIST" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.sequoia.ada-overlay</string>

  <key>ProgramArguments</key>
  <array>
    <string>$ADA_BIN</string>
    <string>--background</string>
  </array>

  <key>WorkingDirectory</key>
  <string>$HOME</string>

  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key>
    <string>$HOME</string>
    <key>PATH</key>
    <string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin</string>
  </dict>

  <key>RunAtLoad</key>
  <true/>

  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>

  <key>ThrottleInterval</key>
  <integer>5</integer>

  <key>StandardOutPath</key>
  <string>$LOG_DIR/ada-overlay.out.log</string>
  <key>StandardErrorPath</key>
  <string>$LOG_DIR/ada-overlay.err.log</string>
</dict>
</plist>
PLIST

if [ "${1:-}" != "--no-launch-overlay" ]; then
    reload_launch_agent "com.sequoia.ada-overlay" "$ADA_PLIST"
fi

# 6. Persist hardware F5 (Dictation key 0xC000000CF -> standard F5 0x70000003E) via hidutil
F5_PLIST="$LAUNCH_AGENTS_DIR/com.sequoia.ada-f5-remap.plist"
echo "[5/5] Instalando LaunchAgent $F5_PLIST (remapeo F5 🎤 -> F5 estándar)..."
cat > "$F5_PLIST" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.sequoia.ada-f5-remap</string>

  <key>ProgramArguments</key>
  <array>
    <string>/usr/bin/hidutil</string>
    <string>property</string>
    <string>--set</string>
    <string>{"UserKeyMapping":[{"HIDKeyboardModifierMappingSrc":0xC000000CF,"HIDKeyboardModifierMappingDst":0x70000003E}]}</string>
  </array>

  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
PLIST
reload_launch_agent "com.sequoia.ada-f5-remap" "$F5_PLIST"

echo ""
echo "=== Estado final ==="
"$AGY_BIN" server status || true
echo "Plugin sequoia-assistant instalado, F5 remapeado y Ada.app lista."
