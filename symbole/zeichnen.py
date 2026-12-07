# Eigene Kennzeichnungssymbole zeichnen (Versand, Lebensmittelkontakt, Recyclingcodes).
# Aufruf: python3 symbole/zeichnen.py symbole/kennzeichnung <glyphpfad> kern/assets/schriften/DejaVuSans-Bold.ttf
# glyphpfad (Schrift → SVG-Pfad) bauen: cargo build --release --manifest-path symbole/glyphpfad/Cargo.toml
import math, os, subprocess, sys
ZIEL = sys.argv[1]
GLYPH = sys.argv[2]   # glyphpfad-Programm
SCHRIFT = sys.argv[3]  # DejaVuSans-Bold.ttf
os.makedirs(ZIEL, exist_ok=True)

def svg(name, w, h, inhalt):
    open(os.path.join(ZIEL, name + ".svg"), "w").write(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}">{inhalt}</svg>\n')

def text(t, groesse, mx, gy):
    return subprocess.run([GLYPH, SCHRIFT, t, str(groesse), str(mx), str(gy)], capture_output=True, text=True, check=True).stdout.strip()

S = 'fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round"'

# Versand nach Art von ISO 780 (eigene Zeichnungen)
svg("versand-zerbrechlich", 48, 48,
    '<path d="M13 4h22l-1.5 14a9.5 9.5 0 0 1-19 0z" fill="#000"/>'
    '<path d="M22 4l3 6-4 4 4 5" fill="none" stroke="#fff" stroke-width="2" stroke-linejoin="round"/>'
    f'<path d="M24 28v13M16 44h16" {S} stroke-width="3"/>')
svg("versand-oben", 48, 48,
    f'<path d="M15 40V14M33 40V14M8 44h32" {S} stroke-width="3.5"/>'
    '<path d="M8 17L15 5L22 17zM26 17L33 5L40 17z" fill="#000"/>')
svg("versand-naesse", 48, 48,
    '<path d="M5 24a19 15 0 0 1 38 0z" fill="#000"/>'
    f'<path d="M24 24v14a4 4 0 0 1-8 0M10 3l-2 5M19 1l-2 5M29 1l-2 5M38 3l-2 5" {S} stroke-width="3"/>')
strahlen = "".join(
    f'M{24 + 12 * math.cos(a):.2f} {24 + 12 * math.sin(a):.2f}L{24 + 20 * math.cos(a):.2f} {24 + 20 * math.sin(a):.2f}'
    for a in [i * math.pi / 4 for i in range(8)])
svg("versand-sonne", 48, 48, f'<circle cx="24" cy="24" r="8" fill="#000"/><path d="{strahlen}" {S} stroke-width="3"/>')
svg("versand-nicht-stapeln", 48, 48,
    '<rect x="8" y="28" width="32" height="16" fill="#000"/>'
    f'<rect x="14" y="7" width="20" height="14" {S} stroke-width="3"/>'
    f'<path d="M6 3L42 25M42 3L6 25" {S} stroke-width="3.5"/>')
svg("versand-temperatur", 48, 48,
    f'<path d="M20 30V9a4 4 0 0 1 8 0v21a8 8 0 1 1-8 0z" {S} stroke-width="3"/>'
    '<circle cx="24" cy="36" r="4.5" fill="#000"/><path d="M22.5 34V16h3v18z" fill="#000"/>'
    f'<path d="M33 8h8M33 30h8" {S} stroke-width="3"/>')
svg("versand-keine-haken", 48, 48,
    f'<path d="M24 4v20a8 8 0 1 1-12 7" {S} stroke-width="4"/>'
    f'<path d="M6 8L42 42M42 8L6 42" {S} stroke-width="3.5"/>')
svg("versand-schwerpunkt", 48, 48,
    f'<circle cx="24" cy="24" r="14" {S} stroke-width="3"/>'
    '<path d="M24 24V10a14 14 0 0 1 14 14zM24 24v14a14 14 0 0 1-14-14z" fill="#000"/>'
    f'<path d="M24 2v6M24 40v6" {S} stroke-width="3"/>')
svg("versand-vor-kaelte-schuetzen", 48, 48,
    f'<path d="M24 4v40M6.7 14l34.6 20M6.7 34l34.6-20" {S} stroke-width="3.5"/>'
    f'<path d="M18 7l6 5 6-5M18 41l6-5 6 5M5 21l8 3-2 8M43 27l-8-3 2-8M11 16l2 8-8 3M37 32l-2-8 8-3" {S} stroke-width="3"/>')

# Lebensmittelkontakt: Glas und Gabel (wie im Anhang II der Verordnung (EG) 1935/2004)
svg("lebensmittelkontakt", 48, 48,
    f'<path d="M8 6h14v10a7 7 0 0 1-14 0zM15 23v16M9 42h12" {S} stroke-width="3"/>'
    f'<path d="M30 6v9M35 6v9M40 6v9M30 15a5 5 0 0 0 10 0M35 20v22" {S} stroke-width="3"/>')

# Recyclingcodes nach Entscheidung 97/129/EG: Dreieck aus Pfeilen, Nummer, Kürzel
def pfeil(p0, p1, luecke=4.5, kopf=6.5):
    dx, dy = p1[0] - p0[0], p1[1] - p0[1]
    l = math.hypot(dx, dy); ux, uy = dx / l, dy / l
    a = (p0[0] + ux * luecke, p0[1] + uy * luecke)
    e = (p1[0] - ux * luecke, p1[1] - uy * luecke)
    s = (e[0] - ux * kopf, e[1] - uy * kopf)
    n = (-uy, ux)
    linie = f'M{a[0]:.2f} {a[1]:.2f}L{s[0]:.2f} {s[1]:.2f}'
    spitze = f'M{e[0]:.2f} {e[1]:.2f}L{s[0] + n[0] * 4:.2f} {s[1] + n[1] * 4:.2f}L{s[0] - n[0] * 4:.2f} {s[1] - n[1] * 4:.2f}Z'
    return linie, spitze
A, B, C = (24, 3), (45, 39), (3, 39)
teile = [pfeil(A, B), pfeil(B, C), pfeil(C, A)]
linien = "".join(t[0] for t in teile); spitzen = "".join(t[1] for t in teile)
codes = [("01", "PET"), ("02", "PE-HD"), ("03", "PVC"), ("04", "PE-LD"), ("05", "PP"), ("06", "PS"), ("07", "O"),
         ("20", "PAP"), ("21", "PAP"), ("22", "PAP"), ("40", "FE"), ("41", "ALU"), ("70", "GL"), ("71", "GL"), ("72", "GL"),
         ("81", "PAP/PE"), ("84", "C/PAP")]
for nr, kurz in codes:
    zahl = text(nr, 12, 24, 33)
    kuerzel = text(kurz, 11 if len(kurz) <= 4 else 9, 24, 55)
    svg(f"recycling-{nr}", 48, 58,
        f'<path d="{linien}" {S} stroke-width="3" stroke-linecap="butt"/><path d="{spitzen}" fill="#000"/>'
        f'<path d="{zahl}" fill="#000"/><path d="{kuerzel}" fill="#000"/>')
print(len(os.listdir(ZIEL)), "Dateien")
