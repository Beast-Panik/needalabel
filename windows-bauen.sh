#!/bin/bash
# Baut die Windows-Fassung von needalabel unter Linux (Querbau mit MinGW):
# eine einzelne Programmdatei dist/needalabel.exe ohne Installation, für Windows 10/11 (64 Bit).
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

source ./bau-pfade.sh
pfade_umschreiben "$(pwd)"
cargo build --release --target "$ZIEL" -p needalabel
pfade_pruefen "target/$ZIEL/release/needalabel.exe" "$(pwd)"
mkdir -p dist
cp "target/$ZIEL/release/needalabel.exe" dist/needalabel.exe
echo "Fertig: dist/needalabel.exe ($(du -h dist/needalabel.exe | cut -f1))"
