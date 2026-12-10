"""Geladene Commons-Piktogramme prüfen, aufräumen und nach symbole/kennzeichnung kopieren.

Aufruf: python3 -I symbole/commons-einordnen.py ~/.cache/needalabel-symbole/commons symbole/kennzeichnung
(danach python3 -I symbole/bauen.py)

- GHS: Rot (Rahmen) wird schwarz.
- Entfernt Inkscape-/Sodipodi-Ballast, Metadaten und Kommentare.
- Bricht ab bei eingebetteten Rasterbildern, Skripten oder Verweisen nach außen.
"""
import os
import xml.etree.ElementTree as ET
import re
import sys

ROT = re.compile(r"#(?:ff0000|f00|e60000|e3000f|ee0000|ff0101|fe0000|e00)\b|\bred\b", re.I)


def aufraeumen(svg):
    svg = re.sub(r"<\?xml[^>]*\?>", "", svg)
    svg = re.sub(r"<!DOCTYPE[^>\[]*(?:\[.*?\])?\s*>", "", svg, flags=re.S)
    svg = re.sub(r"<!--.*?-->", "", svg, flags=re.S)
    svg = re.sub(r"<metadata.*?</metadata>", "", svg, flags=re.S)
    svg = re.sub(r"<sodipodi:namedview[^>]*/>", "", svg, flags=re.S)
    svg = re.sub(r"<sodipodi:namedview.*?</sodipodi:namedview>", "", svg, flags=re.S)
    svg = re.sub(r'\s(?:inkscape|sodipodi):[\w-]+="[^"]*"', "", svg)
    svg = re.sub(r"\n\s*\n", "\n", svg)
    return svg.strip() + "\n"


def main():
    quelle, ziel = sys.argv[1], sys.argv[2]
    probleme = 0
    for datei in sorted(os.listdir(quelle)):
        if not datei.endswith(".svg"):
            continue
        svg = open(os.path.join(quelle, datei), encoding="utf-8").read()
        for muster, grund in ((r"<image\b", "Rasterbild"), (r"<script\b", "Skript"),
                              (r'href="(?!#)', "Verweis nach außen"), (r"<foreignObject", "fremdes Objekt")):
            if re.search(muster, svg, re.I):
                print(f"PROBLEM {datei}: {grund}")
                probleme += 1
        svg = aufraeumen(svg)
        try:
            ET.fromstring(svg)
        except ET.ParseError as e:
            print(f"PROBLEM {datei}: kein gültiges XML nach dem Aufräumen ({e})")
            probleme += 1
            continue
        rot = len(ROT.findall(svg))
        if datei.startswith("ghs-"):
            svg = ROT.sub("#000000", svg)
        farben = sorted(set(m.lower() for m in re.findall(r"#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b", svg)))
        text = "Text!" if "<text" in svg else ""
        open(os.path.join(ziel, datei), "w", encoding="utf-8").write(svg)
        print(f"{datei}: {len(svg)} B, rot {rot}, Farben {' '.join(farben)} {text}")
    print(f"Probleme: {probleme}")
    return 1 if probleme else 0


if __name__ == "__main__":
    sys.exit(main())
