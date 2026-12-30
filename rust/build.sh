#!/bin/bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
ROOT_DIR="$(cd "$(dirname "$0")" && pwd)"
BIN_DIR="$ROOT_DIR/../scripts/Scripts/bin"

mkdir -p "$BIN_DIR"
cd "$ROOT_DIR"

cargo build --release --workspace

for bin in sequoia-fetch sequoia-finder sequoia-comandos sequoia-pomo sequoia-lock sequoia-yt sequoia-dj sequoia-ada sequoia-live sequoia-notebook sequoia-doctor; do
    rm -f "$BIN_DIR/$bin"
    cp "$ROOT_DIR/target/release/$bin" "$BIN_DIR/$bin"
    chmod +x "$BIN_DIR/$bin"
done

echo "✓ Installed Sequoia Rust binaries into $BIN_DIR:"
ls -lh "$BIN_DIR"
