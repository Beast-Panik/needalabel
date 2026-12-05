#!/bin/bash
# Baut das Debian-Paket dist/labelstudio_<Version>_amd64.deb (Ubuntu, Debian, Linux Mint …):
# Programm nach /usr/bin, Symbol und Eintrag im Anwendungsmenü, Lizenzhinweise.
# Gebaut auf diesem Rechner, braucht es dieselbe oder eine neuere glibc (siehe Depends).
#
# Aufruf: bash deb-bauen.sh
# Installieren: sudo apt install ./dist/labelstudio_<Version>_amd64.deb
set -euo pipefail
umask 022
cd "$(dirname "$0")"
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"

VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
ARCH=$(dpkg --print-architecture)
cargo build --release -p labelstudio

ARBEIT=$(mktemp -d)
trap 'rm -rf "$ARBEIT"' EXIT
P="$ARBEIT/paket"
install -Dm755 target/release/labelstudio "$P/usr/bin/labelstudio"
install -Dm644 app/symbol/labelstudio.svg "$P/usr/share/icons/hicolor/scalable/apps/labelstudio.svg"
install -Dm644 app/symbol/labelstudio.png "$P/usr/share/icons/hicolor/256x256/apps/labelstudio.png"
install -Dm644 THIRD_PARTY_NOTICES.md "$P/usr/share/doc/labelstudio/THIRD_PARTY_NOTICES.md"
install -Dm644 kern/assets/schriften/LIZENZ-DejaVu.txt "$P/usr/share/doc/labelstudio/LIZENZ-DejaVu.txt"
mkdir -p "$P/usr/share/applications"
cat > "$P/usr/share/applications/labelstudio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Labelstudio
GenericName=Etikettendruck
Comment=Etiketten gestalten und direkt drucken
Exec=labelstudio
Icon=labelstudio
Terminal=false
Categories=Office;
Keywords=Etikett;Etiketten;Label;Drucker;Barcode;QR;
StartupWMClass=labelstudio
EOF

# Fest gebundene Bibliotheken ermittelt dpkg-shlibdeps; die Oberfläche lädt X11/Wayland,
# Tastatur und OpenGL erst zur Laufzeit nach – die stehen deshalb von Hand dabei.
mkdir -p "$ARBEIT/debian"
printf 'Source: labelstudio\n' > "$ARBEIT/debian/control"
FEST=$(cd "$ARBEIT" && dpkg-shlibdeps -O "$P/usr/bin/labelstudio" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
NACHGELADEN="libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libwayland-client0, libwayland-egl1, libegl1, libgl1"
GROESSE=$(du -sk "$P/usr" | cut -f1)

mkdir -p "$P/DEBIAN"
cat > "$P/DEBIAN/control" <<EOF
Package: labelstudio
Version: $VERSION
Architecture: $ARCH
Maintainer: Beast-Panik <55361239+Beast-Panik@users.noreply.github.com>
Installed-Size: $GROESSE
Depends: $FEST, $NACHGELADEN
Recommends: bluez, cups-client, xdg-utils
Section: graphics
Priority: optional
Homepage: https://github.com/Beast-Panik/LPS-Label-Print-Studio
Description: Etiketten gestalten und direkt drucken
 Phomemo D530 Pro, NIIMBOT B1, Brother PT-P300BT und Clabel S1
 über Bluetooth, USB oder Netzwerk.
EOF

mkdir -p dist
DEB="dist/labelstudio_${VERSION}_${ARCH}.deb"
dpkg-deb --root-owner-group --build "$P" "$DEB" >/dev/null
echo "Fertig: $DEB ($(du -h "$DEB" | cut -f1))"
