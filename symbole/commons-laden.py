"""Wikimedia-Commons-Piktogramme für die Kennzeichnung laden.

Aufruf: python3 -I -u symbole/commons-laden.py symbole/kennzeichnung.tsv ~/.cache/needalabel-symbole/commons
danach: python3 -I symbole/commons-einordnen.py ~/.cache/needalabel-symbole/commons symbole/kennzeichnung

Lädt je fehlender ghs-*/aiga-*/weee-Datei der Liste das gemeinfreie Original von Commons.
Schreibt erst nach vollständigem Laden (über .teil-Datei), achtet auf Retry-After bei 429.
Commons bremst stark (HTTP 429 mit 10 Minuten Pause); fehlende Dateien lädt ein neuer Aufruf nach.
„Damen“ gibt es auf Commons nur unter CC BY; aiga-toilets-women ist darum die linke Figur aus
„Toilets unisex.svg“ (gemeinfrei).
"""
import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

UA = {"User-Agent": "needalabel-symbolbau/1.0"}
API = "https://commons.wikimedia.org/w/api.php?"


def commons_titel(ziel):
    n = ziel.removesuffix(".svg")
    if n.startswith("ghs-"):
        return "File:GHS-pictogram-" + n[4:] + ".svg"
    if n == "weee":
        return "File:WEEE symbol vectors.svg"
    # Ausnahmen laut Category:AIGA_symbol_signs
    sonder = {
        "aiga-information": "File:AIGA information.svg",
        "aiga-toilets": "File:Toilets unisex.svg",
        "aiga-toilets-men": "File:Aiga toiletsq men.svg",
        "aiga-toilets-women": None,  # abgeleitet, siehe damen()
        "aiga-smoking": "File:Smoking AIGA symbol.svg",
        "aiga-airtransportation": "File:20 airtransportation.svg",
    }
    if n in sonder:
        return sonder[n]
    if n.startswith("aiga-"):
        return "File:Aiga " + n[5:].replace("-", " ") + ".svg"
    return None


def damen(ordner):
    """aiga-toilets-women aus der linken Figur von aiga-toilets (Toilets unisex.svg) ableiten"""
    ziel = os.path.join(ordner, "aiga-toilets-women.svg")
    quelle = os.path.join(ordner, "aiga-toilets.svg")
    if os.path.exists(ziel) or not os.path.exists(quelle):
        return
    q = open(quelle, encoding="utf-8").read()
    kreis = re.findall(r"<circle[^>]*/>", q)[0]
    pfad = re.findall(r'<path\s+d="[^"]*"\s*/>', q)[0]
    open(ziel, "w", encoding="utf-8").write(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="-20 0 281 572">\n'
        '  <!-- linke Figur aus Commons „Toilets unisex.svg“ (gemeinfrei) -->\n'
        f"  {kreis}\n  {pfad}\n</svg>\n")
    print("ok aiga-toilets-women.svg ← linke Figur aus aiga-toilets.svg", flush=True)


def holen(url, versuche=8):
    for v in range(versuche):
        try:
            return urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=60).read()
        except urllib.error.HTTPError as e:
            if e.code not in (429, 503) or v == versuche - 1:
                raise
            warten = e.headers.get("Retry-After")
            warten = int(warten) if warten and warten.isdigit() else 30 * (v + 1)
            print(f"  {e.code}, warte {warten} s", flush=True)
            time.sleep(min(warten, 600))
        except (urllib.error.URLError, TimeoutError) as e:
            if v == versuche - 1:
                raise
            print(f"  Netzfehler {e}, neuer Versuch", flush=True)
            time.sleep(20)


def main():
    liste, ordner = sys.argv[1], sys.argv[2]
    os.makedirs(ordner, exist_ok=True)
    paare = []
    for zeile in open(liste, encoding="utf-8"):
        if zeile.startswith("#") or "\t" not in zeile:
            continue
        datei = zeile.split("\t")[0].removeprefix("frei-von:")
        t = commons_titel(datei)
        if t and (datei, t) not in paare:
            paare.append((datei, t))
    offen = [(d, t) for d, t in paare if not os.path.exists(os.path.join(ordner, d))]
    print(f"{len(paare)} Commons-Dateien, {len(offen)} fehlen", flush=True)

    info = {}
    for i in range(0, len(offen), 40):
        titel = "|".join(t for _, t in offen[i:i + 40])
        url = API + urllib.parse.urlencode({"action": "query", "titles": titel, "prop": "imageinfo",
                                            "iiprop": "url|extmetadata", "format": "json"})
        d = json.loads(holen(url))
        umbenannt = {n["to"]: n["from"] for n in d["query"].get("normalized", [])}
        for p in d["query"]["pages"].values():
            info[umbenannt.get(p["title"], p["title"])] = p

    fehler = 0
    for datei, t in offen:
        p = info.get(t)
        if not p or "imageinfo" not in p:
            print("FEHLT auf Commons:", t, flush=True)
            fehler += 1
            continue
        ii = p["imageinfo"][0]
        lizenz = ii.get("extmetadata", {}).get("LicenseShortName", {}).get("value", "?")
        if "public domain" not in lizenz.lower() and not lizenz.lower().startswith(("pd", "cc0")):
            print(f"NICHT GEMEINFREI: {t} ({lizenz})", flush=True)
            fehler += 1
            continue
        daten = holen(ii["url"])
        if not daten.lstrip().startswith((b"<?xml", b"<svg", b"<!--", b"<!DOCTYPE")):
            print("KEIN SVG:", t, flush=True)
            fehler += 1
            continue
        pfad = os.path.join(ordner, datei)
        with open(pfad + ".teil", "wb") as f:
            f.write(daten)
        os.replace(pfad + ".teil", pfad)
        print(f"ok {datei} ← {t} ({lizenz}, {len(daten)} B)", flush=True)
        time.sleep(6)
    damen(ordner)
    print(f"Fehler: {fehler}", flush=True)
    return 1 if fehler else 0


if __name__ == "__main__":
    sys.exit(main())
