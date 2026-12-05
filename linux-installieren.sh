#!/bin/bash
# Installiert Labelstudio für den eigenen Nutzer, ohne sudo:
#   ~/.local/bin/labelstudio, Programmsymbol und Eintrag im Anwendungsmenü.
# Erneut aufrufen, um eine neue Fassung zu installieren.
#
# Aufruf:   bash linux-installieren.sh
# Entfernen: bash linux-installieren.sh --entfernen   (Einstellungen in ~/Labelstudio bleiben)
set -euo pipefail
cd "$(dirname "$0")"
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"

BIN="$HOME/.local/bin"
APPS="$HOME/.local/share/applications"
SYMBOLE="$HOME/.local/share/icons/hicolor"

if [ "${1:-}" = "--entfernen" ]; then
    rm -f "$BIN/labelstudio" "$APPS/labelstudio.desktop" \
        "$SYMBOLE/scalable/apps/labelstudio.svg" "$SYMBOLE/256x256/apps/labelstudio.png"
    update-desktop-database "$APPS" 2>/dev/null || true
    echo "Labelstudio entfernt (Einstellungen in ~/Labelstudio bleiben)."
    exit 0
fi

cargo build --release -p labelstudio
install -Dm755 target/release/labelstudio "$BIN/labelstudio"
install -Dm644 app/symbol/labelstudio.svg "$SYMBOLE/scalable/apps/labelstudio.svg"
install -Dm644 app/symbol/labelstudio.png "$SYMBOLE/256x256/apps/labelstudio.png"
mkdir -p "$APPS"
cat > "$APPS/labelstudio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Labelstudio
GenericName=Etikettendruck
Comment=Etiketten gestalten und direkt drucken
Exec=$BIN/labelstudio
Icon=labelstudio
Terminal=false
Categories=Office;
Keywords=Etikett;Etiketten;Label;Drucker;Barcode;QR;
StartupWMClass=labelstudio
EOF
update-desktop-database "$APPS" 2>/dev/null || true
gtk-update-icon-cache -q -t "$SYMBOLE" 2>/dev/null || true
echo "Installiert: $BIN/labelstudio – im Anwendungsmenü unter „Labelstudio“."
