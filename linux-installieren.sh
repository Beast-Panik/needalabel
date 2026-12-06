#!/bin/bash
# Installiert needalabel für den eigenen Nutzer, ohne sudo:
#   ~/.local/bin/needalabel, Programmsymbol und Eintrag im Anwendungsmenü.
# Erneut aufrufen, um eine neue Fassung zu installieren.
#
# Aufruf:   bash linux-installieren.sh
# Entfernen: bash linux-installieren.sh --entfernen   (Einstellungen in ~/needalabel bleiben)
set -euo pipefail
cd "$(dirname "$0")"
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"

BIN="$HOME/.local/bin"
APPS="$HOME/.local/share/applications"
SYMBOLE="$HOME/.local/share/icons/hicolor"

if [ "${1:-}" = "--entfernen" ]; then
    rm -f "$BIN/needalabel" "$APPS/needalabel.desktop" \
        "$SYMBOLE/scalable/apps/needalabel.svg" "$SYMBOLE/256x256/apps/needalabel.png"
    update-desktop-database "$APPS" 2>/dev/null || true
    echo "needalabel entfernt (Einstellungen in ~/needalabel bleiben)."
    exit 0
fi

cargo build --release -p needalabel
# frühere Fassung unter dem Namen Labelstudio (Einstellungen in ~/Labelstudio bleiben)
rm -f "$BIN/labelstudio" "$APPS/labelstudio.desktop" \
    "$SYMBOLE/scalable/apps/labelstudio.svg" "$SYMBOLE/256x256/apps/labelstudio.png"
install -Dm755 target/release/needalabel "$BIN/needalabel"
install -Dm644 app/symbol/needalabel.svg "$SYMBOLE/scalable/apps/needalabel.svg"
install -Dm644 app/symbol/needalabel.png "$SYMBOLE/256x256/apps/needalabel.png"
mkdir -p "$APPS"
cat > "$APPS/needalabel.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=needalabel
GenericName=Etikettendruck
Comment=Etiketten gestalten und direkt drucken
Exec=$BIN/needalabel
Icon=needalabel
Terminal=false
Categories=Office;
Keywords=Etikett;Etiketten;Label;Drucker;Barcode;QR;
StartupWMClass=needalabel
EOF
update-desktop-database "$APPS" 2>/dev/null || true
gtk-update-icon-cache -q -t "$SYMBOLE" 2>/dev/null || true
echo "Installiert: $BIN/needalabel – im Anwendungsmenü unter „needalabel“."
