#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WIDGETS_DIR="$(cd "$SCRIPT_DIR/../widgets" && pwd)"
APP_DIR="$WIDGETS_DIR/Ada.app"
MACOS_DIR="$APP_DIR/Contents/MacOS"
SRC="$SCRIPT_DIR/ada_overlay.swift"
BIN="$MACOS_DIR/Ada"

mkdir -p "$MACOS_DIR"

cat > "$APP_DIR/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>com.sequoia.ada-overlay</string>
    <key>CFBundleName</key>
    <string>Ada</string>
    <key>CFBundleDisplayName</key>
    <string>Ada</string>
    <key>CFBundleExecutable</key>
    <string>Ada</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleVersion</key>
    <string>1.0</string>
    <key>CFBundleShortVersionString</key>
    <string>1.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>Ada necesita acceso al micrófono para escuchar la palabra de activación "Ada" y tus comandos de voz.</string>
    <key>NSSpeechRecognitionUsageDescription</key>
    <string>Ada utiliza el reconocimiento de voz local (es-MX) de macOS para entender tus comandos sin enviar audio a la nube.</string>
    <key>NSAppleEventsUsageDescription</key>
    <string>Ada necesita permiso de automatización ocasional para interactuar con aplicaciones de macOS como WhatsApp.</string>
</dict>
</plist>
PLIST

echo "[Ada] Compilando $SRC -> $BIN ..."
swiftc -O \
    -framework AppKit \
    -framework AVFoundation \
    -framework Speech \
    -framework UserNotifications \
    "$SRC" -o "$BIN"

chmod +x "$BIN"

SIGN_ID="$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/^[[:space:]]*[0-9]*) [0-9A-F]* "\(.*\)"/\1/p' | head -n 1 || true)"
if [ -z "$SIGN_ID" ]; then
    SIGN_ID="-"
fi
echo "[Ada] Firmando $APP_DIR con identidad: $SIGN_ID ..."
if ! codesign --force --deep --sign "$SIGN_ID" "$APP_DIR" >/dev/null 2>&1; then
    echo "[Ada] Aviso: falló firma con '$SIGN_ID', usando firma ad-hoc..."
    codesign --force --deep --sign - "$APP_DIR" >/dev/null 2>&1 || true
fi

ln -sfn "Ada.app/Contents/MacOS/Ada" "$WIDGETS_DIR/ada_overlay"

echo "[Ada] Verificando binario..."
"$BIN" --check
echo "[Ada] Listo: $APP_DIR"
