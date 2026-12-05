#!/bin/bash
# Baut die Windows-Fassung von Labelstudio unter Linux (Querbau mit MinGW):
# eine einzelne Programmdatei dist/Labelstudio.exe ohne Installation, für Windows 10/11 (64 Bit).
#
# Einmalig vorher:
#   sudo apt install mingw-w64                 – Windows-Compiler und windres (Programmsymbol)
#   rustup target add x86_64-pc-windows-gnu    – Rust-Bibliothek für Windows
#
# Aufruf: bash windows-bauen.sh
set -euo pipefail
cd "$(dirname "$0")"
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"

ZIEL=x86_64-pc-windows-gnu
command -v x86_64-w64-mingw32-gcc >/dev/null || { echo "MinGW fehlt: sudo apt install mingw-w64"; exit 1; }
rustup target list --installed | grep -qx "$ZIEL" || rustup target add "$ZIEL"

cargo build --release --target "$ZIEL" -p labelstudio
mkdir -p dist
cp "target/$ZIEL/release/labelstudio.exe" dist/Labelstudio.exe
echo "Fertig: dist/Labelstudio.exe ($(du -h dist/Labelstudio.exe | cut -f1))"
