# Wird von den Bauskripten eingebunden (source): keine Pfade des Bau-Rechners in die Programme.
# Rust schreibt Quellpfade für Fehlermeldungen ins Programm, samt Benutzer- und Ordnernamen.

# Projektordner, Cargo- und Rustup-Verzeichnis beim Übersetzen umschreiben. Getrennt mit 0x1f,
# weil die Pfade Leerzeichen enthalten können. Achtung: ersetzt ein gesetztes RUSTFLAGS.
pfade_umschreiben() { # <projektordner>
    local t=$'\x1f'
    export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$1=/needalabel${t}--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo${t}--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup"
}

# Bricht ab, wenn im Programm noch ein Pfad des Rechners steht
pfade_pruefen() { # <datei> <projektordner>
    if strings -n 6 "$1" | grep -F -q -e "$HOME" -e "$2"; then
        echo "In $1 stehen noch Pfade des Bau-Rechners:" >&2
        strings -n 6 "$1" | grep -F -e "$HOME" -e "$2" | head -5 | sed 's/^/    /' >&2
        exit 1
    fi
}
