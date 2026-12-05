#!/bin/bash
# Richtet die Entwicklungsumgebung für Labelstudio ein (Ubuntu/Debian).
#
#  1. Systempakete über apt (braucht sudo):
#       build-essential, pkg-config, curl   – Werkzeuge zum Bauen
#       libfontconfig1-dev, libxkbcommon-dev – für die Oberfläche (Slint)
#       libdbus-1-dev, libudev-dev, libusb-1.0-0-dev – für Bluetooth/USB in späteren Schritten
#  2. Rust über rustup, das offizielle Installationsprogramm von https://rustup.rs
#     (ohne sudo, landet in ~/.rustup und ~/.cargo, etwa 300 MB).
#
# Aufruf: bash einrichten.sh
set -euo pipefail

echo "== 1/2 Systempakete (sudo) =="
sudo apt-get update
sudo apt-get install -y build-essential pkg-config curl \
    libfontconfig1-dev libxkbcommon-dev \
    libdbus-1-dev libudev-dev libusb-1.0-0-dev

echo
echo "== 2/2 Rust über rustup (ohne sudo) =="
RUSTUP="$HOME/.cargo/bin/rustup"
if [ -x "$RUSTUP" ]; then
    echo "rustup ist schon da – aktualisiere die stabile Version."
    "$RUSTUP" update stable
else
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain stable
fi
"$RUSTUP" component add clippy rustfmt

echo
"$HOME/.cargo/bin/cargo" --version
"$HOME/.cargo/bin/rustc" --version
echo
echo "Fertig. Neue Terminals finden cargo automatisch; im aktuellen Terminal einmal:"
echo "  source \"\$HOME/.cargo/env\""
