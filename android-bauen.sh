#!/usr/bin/env bash
# Baut needalabel fürs Handy als APK (arm64), ohne Gradle: Rust-Bibliothek mit dem NDK,
# Java-Brücke mit javac/d8, Ressourcen mit aapt2, signiert mit dem Debug-Schlüssel.
#
#   ./android-bauen.sh            → dist/needalabel.apk
#
# Braucht: Android-SDK (build-tools, eine Plattform), NDK, Rust-Ziel aarch64-linux-android,
# ein JDK (javac, keytool). Pfade lassen sich mit ANDROID_HOME / ANDROID_NDK_ROOT setzen.
set -euo pipefail

cd "$(dirname "$0")"
WURZEL=$(pwd)

# Das erste SDK mit build-tools nehmen, das auch ein NDK hat (oder dessen NDK vorgegeben ist)
SDK=
for k in "${ANDROID_HOME:-}" "${ANDROID_SDK_ROOT:-}" "$HOME/Android/Sdk" /opt/android-sdk; do
    [ -n "$k" ] && [ -d "$k/build-tools" ] || continue
    if [ -n "${ANDROID_NDK_ROOT:-}" ] || [ -d "$k/ndk" ]; then SDK=$k; break; fi
done
[ -n "$SDK" ] || { echo "kein Android-SDK mit NDK gefunden (ANDROID_HOME / ANDROID_NDK_ROOT setzen)" >&2; exit 1; }
ANDROID_HOME=$SDK
NDK=${ANDROID_NDK_ROOT:-$(ls -d "$ANDROID_HOME"/ndk/* 2>/dev/null | sort -V | tail -1)}
BT=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
PLATTFORM=$(ls -d "$ANDROID_HOME"/platforms/* | sort -V | tail -1)
ANDROID_JAR=$PLATTFORM/android.jar
TC=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin
API=26
ZIEL=aarch64-linux-android

for d in "$NDK" "$BT" "$ANDROID_JAR" "$TC/${ZIEL}${API}-clang"; do
    [ -e "$d" ] || { echo "fehlt: $d" >&2; exit 1; }
done

# Version der Handy-Fassung (handy/Cargo.toml), sonst die des Arbeitsbereichs
VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' handy/Cargo.toml | head -1)
[ -n "$VERSION" ] || VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
# Versionsnummer für Android: 1.2.3 → 10203
IFS=. read -r V1 V2 V3 <<<"${VERSION%%-*}"
VCODE=$(( ${V1:-0} * 10000 + ${V2:-0} * 100 + ${V3:-0} ))

echo "== Rust ($ZIEL, Version $VERSION)"
export ANDROID_HOME ANDROID_NDK_ROOT=$NDK ANDROID_NDK_HOME=$NDK
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$TC/${ZIEL}${API}-clang
export CC_aarch64_linux_android=$TC/${ZIEL}${API}-clang
export CXX_aarch64_linux_android=$TC/${ZIEL}${API}-clang++
export AR_aarch64_linux_android=$TC/llvm-ar
# Keine Pfade des Bau-Rechners ins Programm
source ./bau-pfade.sh
pfade_umschreiben "$WURZEL"
cargo build --release -p needalabel-handy --lib --target $ZIEL

SO=target/$ZIEL/release/libneedalabel_handy.so
pfade_pruefen "$SO" "$WURZEL"
# Offene C++-Symbole fallen sonst erst beim Start auf dem Handy auf (dlopen scheitert)
OFFEN=$("$TC/llvm-nm" -D --undefined-only "$SO" | grep -E ' _ZN?St6__ndk1' || true)
if [ -n "$OFFEN" ]; then
    echo "Der Bibliothek fehlen C++-Symbole:" >&2
    echo "$OFFEN" | sed 's/^/    /' >&2
    exit 1
fi
BAU=target/apk
rm -rf "$BAU"
mkdir -p "$BAU/klassen" "$BAU/dex" "$BAU/inhalt/lib/arm64-v8a" dist

echo "== Java-Brücke"
javac --release 11 -nowarn -encoding UTF-8 -classpath "$ANDROID_JAR" -d "$BAU/klassen" \
    $(find handy/java -name '*.java')
"$BT/d8" --release --min-api $API --lib "$ANDROID_JAR" --output "$BAU/dex" \
    $(find "$BAU/klassen" -name '*.class')

echo "== Ressourcen und Manifest"
"$BT/aapt2" compile --dir handy/android/res -o "$BAU/res.zip"
"$BT/aapt2" link -o "$BAU/basis.apk" -I "$ANDROID_JAR" \
    --manifest handy/android/AndroidManifest.xml \
    --min-sdk-version $API --target-sdk-version 34 \
    --version-code "$VCODE" --version-name "$VERSION" \
    "$BAU/res.zip"

echo "== Zusammenpacken"
cp "$SO" "$BAU/inhalt/lib/arm64-v8a/"
# Braucht die Bibliothek die C++-Laufzeit des NDK, kommt sie mit ins Paket
if "$TC/llvm-readelf" -d "$SO" | grep -q 'libc++_shared.so'; then
    cp "$NDK/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/$ZIEL/libc++_shared.so" "$BAU/inhalt/lib/arm64-v8a/"
fi
cp "$BAU/dex/classes.dex" "$BAU/inhalt/"
(
    cd "$BAU/inhalt"
    zip -q -X ../basis.apk classes.dex
    # unkomprimiert, damit Android die Bibliotheken direkt aus dem Paket laden kann
    zip -q -X -0 ../basis.apk lib/arm64-v8a/*.so
)
"$BT/zipalign" -f -P 16 4 "$BAU/basis.apk" "$BAU/ausgerichtet.apk"

echo "== Signieren"
SCHLUESSEL=${NEEDALABEL_KEYSTORE:-$HOME/.android/debug.keystore}
if [ ! -f "$SCHLUESSEL" ]; then
    mkdir -p "$(dirname "$SCHLUESSEL")"
    keytool -genkeypair -keystore "$SCHLUESSEL" -storepass android -alias androiddebugkey \
        -keypass android -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
fi
"$BT/apksigner" sign --ks "$SCHLUESSEL" --ks-pass pass:android --ks-key-alias androiddebugkey \
    --key-pass pass:android --out dist/needalabel.apk "$BAU/ausgerichtet.apk"
rm -f dist/needalabel.apk.idsig

ls -l dist/needalabel.apk
echo "Installieren: adb -s <gerät> install -r dist/needalabel.apk"
