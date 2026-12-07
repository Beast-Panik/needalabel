#!/usr/bin/env python3
"""Symbolbibliothek für needalabel bauen: kern/assets/symbole.bin

Fasst freie Schwarz-Weiß-Symbole zu einer zlib-komprimierten Textdatei zusammen, die der Kern
einbindet (kern/src/symbole.rs). Je Zeile ein Symbol, Felder durch Tabulatoren getrennt:

    Bereich  Kennung  Name  Suchwörter  SVG  SVG-Umriss

„Suchwörter“ sind schon vereinheitlicht (klein, ä → ae …, nur Buchstaben und Ziffern), deutsch
und englisch. Der Name ist deutsch. „SVG-Umriss“ ist leer, wenn es keine Umriss-Fassung gibt.

Quellen (Lizenzen in THIRD_PARTY_NOTICES.md):
  Kennzeichnung  eigene Zeichnungen, Erudus Icons (MIT), Wikimedia Commons (gemeinfrei)
  Allgemein      Material Symbols, Google (Apache-2.0)
  Dinge          Material Design Icons, Pictogrammers (Apache-2.0)
  Medizin        Health Icons, Resolve to Save Lives (CC0)
  Emoji          OpenMoji schwarz-weiß (CC BY-SA 4.0), deutsche Namen aus Unicode CLDR (Unicode-Lizenz)

Aufruf:  python3 symbole/bauen.py --laden      (Quellen in den Zwischenspeicher laden, dann bauen)
         python3 symbole/bauen.py              (nur bauen)
"""

import argparse
import io
import json
import os
import re
import sys
import unicodedata
import urllib.request
import zipfile
import zlib

HIER = os.path.dirname(os.path.abspath(__file__))
ZIEL = os.path.join(HIER, "..", "kern", "assets", "symbole.bin")

# Feste Stände der Quellen, damit der Bau wiederholbar ist
ICONIFY = "https://raw.githubusercontent.com/iconify/icon-sets/57cb0e3173ca6bde52b55d3cc97cf1473fda374e/json/"
QUELLEN = {
    "iconify-material-symbols.json": ICONIFY + "material-symbols.json",
    "iconify-mdi.json": ICONIFY + "mdi.json",
    "iconify-healthicons.json": ICONIFY + "healthicons.json",
    "material-meta.json": "https://fonts.google.com/metadata/icons?key=material_symbols&incomplete=true",
    "mdi-meta.json": "https://raw.githubusercontent.com/Templarian/MaterialDesign/2424e748e0cc63ab7b9c095a099b9fe239b737c0/meta.json",
    "healthicons-meta.json": "https://raw.githubusercontent.com/resolvetosavelives/healthicons/df98bb14d121d5584aa8ea325785fe5fd3f213d9/public/icons/meta-data.json",
    "openmoji.json": "https://raw.githubusercontent.com/hfg-gmuend/openmoji/17.0.0/data/openmoji.json",
    "openmoji-svg-black.zip": "https://github.com/hfg-gmuend/openmoji/releases/download/17.0.0/openmoji-svg-black.zip",
    "cldr-de.json": "https://raw.githubusercontent.com/unicode-org/cldr-json/7d2b9cb11cec08f4d333ad73209deb3df0711c3b/cldr-json/cldr-annotations-full/annotations/de/annotations.json",
    "cldr-de-abgeleitet.json": "https://raw.githubusercontent.com/unicode-org/cldr-json/7d2b9cb11cec08f4d333ad73209deb3df0711c3b/cldr-json/cldr-annotations-derived-full/annotationsDerived/de/annotations.json",
}

# Bereiche in der Reihenfolge der Auswahl
KENNZEICHNUNG, ALLGEMEIN, DINGE, MEDIZIN, EMOJI = range(5)

# OpenMoji-Zusatzsymbole mit Marken oder echten Personen bleiben draußen (stehen nicht in openmoji-extras.tsv)


def laden(ordner):
    os.makedirs(ordner, exist_ok=True)
    for name, url in QUELLEN.items():
        pfad = os.path.join(ordner, name)
        if os.path.exists(pfad):
            continue
        print("lade", name)
        req = urllib.request.Request(url, headers={"User-Agent": "needalabel-symbolbau/1.0"})
        daten = urllib.request.urlopen(req, timeout=120).read()
        open(pfad, "wb").write(daten)


def norm(s):
    s = s.lower().replace("ä", "ae").replace("ö", "oe").replace("ü", "ue").replace("ß", "ss")
    s = unicodedata.normalize("NFKD", s)
    s = "".join(c for c in s if not unicodedata.combining(c))
    return re.sub(r"[^a-z0-9]+", " ", s).strip()


def woerter_en(s):
    return re.findall(r"[a-z0-9]+", s.lower().replace("_", " ").replace("-", " "))


def woerterbuch_laden():
    wb = {}
    for zeile in open(os.path.join(HIER, "woerterbuch.tsv"), encoding="utf-8"):
        if zeile.startswith("#") or "\t" not in zeile:
            continue
        en, de = zeile.rstrip("\n").split("\t")
        wb[en] = [d.strip() for d in de.split(",") if d.strip()]
    return wb


WB = woerterbuch_laden()


def deutsch(woerter):
    """Alle deutschen Wörter zu englischen Wörtern"""
    aus = []
    for w in woerter:
        aus += WB.get(w, [])
    return aus


def titel_aus(woerter):
    """Anzeigename aus englischen Namenswörtern: je Wort die erste Übersetzung"""
    teile = []
    for w in woerter:
        d = WB.get(w)
        teile.append(d[0] if d else w)
    t = " ".join(teile)
    return t[:1].upper() + t[1:]


def suchtext(*listen):
    gesehen, aus = set(), []
    for liste in listen:
        for w in liste:
            for t in norm(w).split():
                if t and t not in gesehen:
                    gesehen.add(t)
                    aus.append(t)
    return " ".join(aus)


def einzeilig(svg):
    svg = re.sub(r"<\?xml[^>]*\?>", "", svg)
    svg = re.sub(r"<!DOCTYPE[^>]*>", "", svg)
    svg = re.sub(r"<!--.*?-->", "", svg, flags=re.S)
    svg = re.sub(r"<metadata.*?</metadata>", "", svg, flags=re.S)
    svg = re.sub(r"<title>.*?</title>", "", svg, flags=re.S)
    svg = re.sub(r"\s+", " ", svg).strip()
    return svg


def iconify_svg(d, name):
    i = d["icons"][name]
    w, h = i.get("width", d.get("width", 16)), i.get("height", d.get("height", 16))
    l, t = i.get("left", 0), i.get("top", 0)
    body = i["body"].replace("currentColor", "#000")
    return einzeilig(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{l} {t} {w} {h}">{body}</svg>')


def umriss_name(d, name):
    """Name der Umriss-Fassung (eigenes Symbol oder Alias ohne Drehung), sonst None"""
    n = name + "-outline"
    if n in d["icons"]:
        return n
    a = d.get("aliases", {}).get(n)
    if a and not any(k in a for k in ("rotate", "hFlip", "vFlip")) and a["parent"] != name and a["parent"] in d["icons"]:
        return a["parent"]
    return None


def nach_kategorien(d, namen):
    """Namen nach den Kategorien des Satzes ordnen, Rest hinten"""
    rang = {}
    for k, liste in d.get("categories", {}).items():
        for n in liste:
            rang.setdefault(n, (len(rang), k))
    return sorted(namen, key=lambda n: rang.get(n, (10 ** 6, ""))[0])


ENDUNG = re.compile(r"-(outline|rounded|sharp|outline-rounded|outline-sharp|filled|negative)$")


def material(q):
    d = json.load(open(os.path.join(q, "iconify-material-symbols.json")))
    roh = open(os.path.join(q, "material-meta.json"), encoding="utf-8").read()
    meta = {i["name"].replace("_", "-"): i for i in json.loads(roh[4:] if roh.startswith(")]}'") else roh)["icons"]}
    namen = [n for n in d["icons"] if not ENDUNG.search(n)]
    for n in nach_kategorien(d, namen):
        m = meta.get(n, {})
        en = woerter_en(n)
        tags = [w for t in m.get("tags", []) for w in woerter_en(t)]
        kat = [w for c in m.get("categories", []) for w in woerter_en(c)]
        u = umriss_name(d, n)
        yield (ALLGEMEIN, "ms:" + n, titel_aus(en), suchtext(deutsch(en), en, deutsch(tags), tags, deutsch(kat)),
               iconify_svg(d, n), iconify_svg(d, u) if u else "")


def mdi(q):
    d = json.load(open(os.path.join(q, "iconify-mdi.json")))
    meta = {m["name"]: m for m in json.load(open(os.path.join(q, "mdi-meta.json")))}
    raus = set(d.get("categories", {}).get("Brand / Logo", []))

    def gut(n):
        m = meta.get(n, {})
        return n not in raus and not m.get("deprecated") and "Brand / Logo" not in m.get("tags", [])

    alle = set(d["icons"])
    namen = []
    for n in d["icons"]:
        if not gut(n):
            continue
        if n.endswith("-outline") and n[: -len("-outline")] in alle and gut(n[: -len("-outline")]):
            continue  # gehört als Umriss zum Grundsymbol
        if ENDUNG.search(n) and not n.endswith("-outline"):
            continue
        namen.append(n)
    for n in nach_kategorien(d, namen):
        m = meta.get(n, {})
        en = woerter_en(n)
        zusatz = [w for a in m.get("aliases", []) for w in woerter_en(a)]
        gruppen = [w for t in m.get("tags", []) for w in woerter_en(t)]
        u = n + "-outline" if not n.endswith("-outline") and n + "-outline" in alle and gut(n + "-outline") else None
        yield (DINGE, "mdi:" + n, titel_aus(en), suchtext(deutsch(en), en, deutsch(zusatz), zusatz, deutsch(gruppen)),
               iconify_svg(d, n), iconify_svg(d, u) if u else "")


def gesundheit(q):
    d = json.load(open(os.path.join(q, "iconify-healthicons.json")))
    meta = {}
    for m in json.load(open(os.path.join(q, "healthicons-meta.json"))):
        meta[m["id"]] = m
        meta[m["path"].split("/")[-1]] = m
    # „-24px“ sind dieselben Motive für kleine Größen
    namen = [n for n in d["icons"] if not ENDUNG.search(n) and "-24px" not in n]
    for n in nach_kategorien(d, namen):
        m = meta.get(n, {})
        en = woerter_en(m.get("title") or n)
        tags = [w for t in m.get("tags", []) if not t.startswith("dhis2") for w in woerter_en(t)]
        u = umriss_name(d, n)
        yield (MEDIZIN, "hi:" + n, titel_aus(en), suchtext(deutsch(en), en, woerter_en(n), deutsch(tags), tags),
               iconify_svg(d, n), iconify_svg(d, u) if u else "")


def emoji(q):
    om = json.load(open(os.path.join(q, "openmoji.json")))
    cldr = json.load(open(os.path.join(q, "cldr-de.json")))["annotations"]["annotations"]
    cldr.update(json.load(open(os.path.join(q, "cldr-de-abgeleitet.json")))["annotationsDerived"]["annotations"])
    extras = {}
    for zeile in open(os.path.join(HIER, "openmoji-extras.tsv"), encoding="utf-8"):
        if "\t" in zeile and not zeile.startswith("#"):
            k, v = zeile.rstrip("\n").split("\t")
            extras[k] = v
    z = zipfile.ZipFile(os.path.join(q, "openmoji-svg-black.zip"))
    dateien = {os.path.basename(n): n for n in z.namelist() if n.endswith(".svg")}
    for e in om:
        if e.get("skintone") or e["group"] == "component":
            continue
        if e["group"] == "flags" and e.get("subgroups") != "flag":
            continue
        datei = dateien.get(e["hexcode"] + ".svg")
        if not datei:
            continue
        en = woerter_en(e.get("annotation", "")) + [w for t in (e.get("tags", "") + "," + e.get("openmoji_tags", "")).split(",") for w in woerter_en(t)]
        if e["group"] in ("extras-openmoji", "extras-unicode") and e["hexcode"] in extras:
            name = extras[e["hexcode"]]
            de = [name]
        else:
            a = cldr.get(e["emoji"]) or cldr.get(e["emoji"].replace("️", ""))
            if not a:
                continue
            name = a["tts"][0]
            de = [name] + a.get("default", [])
        svg = einzeilig(z.read(datei).decode("utf-8"))
        yield (EMOJI, "om:" + e["hexcode"], name[:1].upper() + name[1:], suchtext(de, en), svg, "")


def frei_von(svg):
    """Symbol verkleinert in einen Kreis setzen und durchstreichen"""
    m = re.search(r'viewBox="([\d.\s-]+)"', svg)
    x, y, w, h = [float(v) for v in m.group(1).split()] if m else (0, 0, 64, 64)
    innen = re.sub(r"^<svg[^>]*>|</svg>$", "", svg)
    s = 36.0 / max(w, h)
    tx, ty = 32 - (x + w / 2) * s, 32 - (y + h / 2) * s
    return einzeilig(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">'
        f'<g transform="translate({tx:.3f} {ty:.3f}) scale({s:.4f})">{innen}</g>'
        '<circle cx="32" cy="32" r="29" fill="none" stroke="#000" stroke-width="4"/>'
        '<path d="M11.5 11.5L52.5 52.5" stroke="#fff" stroke-width="9"/>'
        '<path d="M11.5 11.5L52.5 52.5" stroke="#000" stroke-width="4"/></svg>')


def kennzeichnung():
    ordner = os.path.join(HIER, "kennzeichnung")
    for zeile in open(os.path.join(HIER, "kennzeichnung.tsv"), encoding="utf-8"):
        if zeile.startswith("#") or "\t" not in zeile:
            continue
        datei, name, woerter, gruppe = zeile.rstrip("\n").split("\t")
        durch = datei.startswith("frei-von:")
        pfad = os.path.join(ordner, datei.removeprefix("frei-von:"))
        if not os.path.exists(pfad):
            print("fehlt:", datei, file=sys.stderr)
            continue
        svg = einzeilig(open(pfad, encoding="utf-8").read())
        if durch:
            svg = frei_von(svg)
        kennung = "kz:" + ("frei-von-" if durch else "") + os.path.splitext(os.path.basename(pfad))[0]
        yield (KENNZEICHNUNG, kennung, name, suchtext([name, woerter, gruppe]), svg, "")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--quellen", default=os.path.expanduser("~/.cache/needalabel-symbole"))
    ap.add_argument("--laden", action="store_true")
    a = ap.parse_args()
    if a.laden:
        laden(a.quellen)
    zeilen, zahl = [], [0] * 5
    for quelle in (kennzeichnung(), material(a.quellen), mdi(a.quellen), gesundheit(a.quellen), emoji(a.quellen)):
        for eintrag in quelle:
            felder = [str(eintrag[0])] + list(eintrag[1:])
            assert all("\t" not in f and "\n" not in f for f in felder), eintrag[1]
            zeilen.append("\t".join(felder))
            zahl[eintrag[0]] += 1
    text = "needalabel-symbole 1\n" + "\n".join(zeilen) + "\n"
    roh = text.encode("utf-8")
    gepackt = zlib.compress(roh, 9)
    os.makedirs(os.path.dirname(ZIEL), exist_ok=True)
    open(ZIEL, "wb").write(gepackt)
    print(f"{len(zeilen)} Symbole {zahl}, {len(roh) / 1e6:.1f} MB, gepackt {len(gepackt) / 1e6:.2f} MB → {os.path.relpath(ZIEL)}")


if __name__ == "__main__":
    main()
