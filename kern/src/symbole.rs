//! Symbolbibliothek: gut 12 000 schwarz-weiße Motive aus freien Sätzen (Herkunft und Lizenzen
//! in THIRD_PARTY_NOTICES.md), von `symbole/bauen.py` nach `assets/symbole.bin` gebaut.
//!
//! Ein Symbol kommt als eigenes Bild-Objekt aufs Etikett: die SVG-Grafik eingebettet, als Strich
//! dargestellt, mit festem Seitenverhältnis. Größe, Drehung und Druck laufen damit wie bei jedem
//! Bild; gezeichnet wird in [`crate::bild`].
//!
//! Die Datei ist zlib-gepackt: Kopfzeile `needalabel-symbole 1`, danach je Symbol eine Zeile
//! `Bereich ⇥ Kennung ⇥ Name ⇥ Suchwörter ⇥ SVG ⇥ SVG-Umriss` (Umriss leer, wenn es keinen gibt).
//! Die Suchwörter sind schon vereinheitlicht ([`vereinheitlichen`]), deutsch und englisch.

use std::collections::HashSet;
use std::io::Read;
use std::sync::OnceLock;

use crate::etikett::{BildObjekt, Bilddarstellung};

#[cfg(feature = "symbole-eingebaut")]
const DATEI: Option<&[u8]> = Some(include_bytes!("../assets/symbole.bin"));
#[cfg(not(feature = "symbole-eingebaut"))]
const DATEI: Option<&[u8]> = None;

/// Von außen gegebene Bibliothek (Browser-Editor ohne eingebaute)
static NACHGELADEN: OnceLock<Vec<u8>> = OnceLock::new();

/// Bibliothek (Inhalt von `assets/symbole.bin`) nachreichen, wenn sie nicht eingebaut ist.
/// Wirkt nur einmal; `false`, wenn schon eine gegeben war.
pub fn daten_setzen(bytes: Vec<u8>) -> bool {
    NACHGELADEN.set(bytes).is_ok()
}

/// Ist die Bibliothek da (eingebaut oder nachgereicht)?
pub fn verfuegbar() -> bool {
    DATEI.is_some() || NACHGELADEN.get().is_some()
}

/// Bereiche in der Reihenfolge der Bibliothek
pub const BEREICHE: [&str; 5] = ["Kennzeichnung", "Allgemein", "Dinge", "Medizin", "Emoji"];

/// Ein Motiv der Bibliothek
#[derive(Debug)]
pub struct Symbol {
    /// Nummer in [`BEREICHE`]
    pub bereich: u8,
    /// Herkunft und Name im Satz, z. B. `mdi:elevator`
    pub kennung: &'static str,
    /// Anzeigename (deutsch)
    pub name: &'static str,
    woerter: &'static str,
    titel: String,
    svg: &'static str,
    umriss: &'static str,
}

impl Symbol {
    /// Gibt es eine Umriss-Fassung (nur Linien statt gefüllt)?
    pub fn hat_umriss(&self) -> bool {
        !self.umriss.is_empty()
    }

    /// SVG-Grafik, auf Wunsch die Umriss-Fassung (falls es sie gibt)
    pub fn svg(&self, umriss: bool) -> &'static str {
        if umriss && self.hat_umriss() { self.umriss } else { self.svg }
    }
}

/// Text so vereinheitlichen wie die Suchwörter der Bibliothek: klein, Umlaute ausgeschrieben,
/// ohne Akzente, nur a–z und 0–9, Wörter durch ein Leerzeichen getrennt
pub fn vereinheitlichen(text: &str) -> String {
    let mut aus = String::with_capacity(text.len());
    let mut luecke = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        let ersatz: &str = match c {
            'ä' | 'æ' => "ae",
            'ö' | 'ø' | 'œ' => "oe",
            'ü' => "ue",
            'ß' => "ss",
            'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => "a",
            'ç' | 'ć' | 'č' => "c",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => "e",
            'ì' | 'í' | 'î' | 'ï' | 'ī' => "i",
            'ñ' | 'ń' | 'ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ō' | 'ő' => "o",
            'ù' | 'ú' | 'û' | 'ū' | 'ů' | 'ű' => "u",
            'ý' | 'ÿ' => "y",
            'ś' | 'š' => "s",
            'ź' | 'ż' | 'ž' => "z",
            'ł' => "l",
            'ř' => "r",
            'ť' => "t",
            'ď' => "d",
            c if c.is_ascii_alphanumeric() => {
                if luecke && !aus.is_empty() {
                    aus.push(' ');
                }
                luecke = false;
                aus.push(c);
                continue;
            }
            _ => {
                luecke = true;
                continue;
            }
        };
        if luecke && !aus.is_empty() {
            aus.push(' ');
        }
        luecke = false;
        aus.push_str(ersatz);
    }
    aus
}

fn laden() -> Result<Vec<Symbol>, String> {
    let datei = NACHGELADEN.get().map(Vec::as_slice).or(DATEI).ok_or("Symbolbibliothek nicht geladen")?;
    let mut text = String::new();
    flate2::read::ZlibDecoder::new(datei)
        .read_to_string(&mut text)
        .map_err(|e| format!("Symbolbibliothek beschädigt: {e}"))?;
    // einmal geladen bleibt die Bibliothek bis zum Ende im Speicher
    let text: &'static str = Box::leak(text.into_boxed_str());
    let mut zeilen = text.lines();
    if zeilen.next() != Some("needalabel-symbole 1") {
        return Err("Symbolbibliothek hat ein unbekanntes Format".into());
    }
    let mut alle = Vec::with_capacity(13_000);
    for z in zeilen.filter(|z| !z.is_empty()) {
        let f: Vec<&'static str> = z.split('\t').collect();
        let [bereich, kennung, name, woerter, svg, umriss] = f[..] else {
            return Err("Symbolbibliothek beschädigt (Zeile)".into());
        };
        let bereich = bereich.parse::<u8>().ok().filter(|&b| (b as usize) < BEREICHE.len());
        let bereich = bereich.ok_or("Symbolbibliothek beschädigt (Bereich)")?;
        alle.push(Symbol { bereich, kennung, name, woerter, titel: vereinheitlichen(name), svg, umriss });
    }
    Ok(alle)
}

/// Alle Symbole (beim ersten Aufruf entpackt, gut 13 MB)
pub fn alle() -> &'static [Symbol] {
    static S: OnceLock<Vec<Symbol>> = OnceLock::new();
    // noch nicht nachgereicht: nichts merken, sonst bliebe die Liste für immer leer
    if !verfuegbar() {
        return &[];
    }
    S.get_or_init(|| laden().unwrap_or_default())
}

/// Alle Wörter, die in Suchwörtern vorkommen (für das Zerlegen zusammengesetzter Wörter)
fn wortschatz() -> &'static HashSet<&'static str> {
    static S: OnceLock<HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| alle().iter().flat_map(|s| s.woerter.split(' ')).filter(|w| w.len() >= 3).collect())
}

/// Symbol nach Kennung
pub fn finden(kennung: &str) -> Option<&'static Symbol> {
    alle().iter().find(|s| s.kennung == kennung)
}

/// Wie gut passt ein Suchwort zu einem Wort? (kleiner ist besser)
fn passung(wort: &str, t: &str) -> Option<u8> {
    if wort == t {
        Some(0)
    } else if wort.starts_with(t) {
        Some(1)
    } else if t.len() >= 4 && wort.contains(t) {
        // Teil eines zusammengesetzten Worts („flasche“ in „wasserflasche“)
        Some(2)
    } else {
        None
    }
}

/// Stufe eines Symbols für die Suchwörter (kleiner ist besser), `None`: passt nicht
fn stufe(s: &Symbol, anfrage: &str, teile: &[&str]) -> Option<u8> {
    if s.titel == anfrage {
        return Some(0);
    }
    let mut schlechteste = 0;
    for t in teile {
        let im_titel = s.titel.split(' ').filter_map(|w| passung(w, t)).min();
        let st = match im_titel {
            Some(p) => 2 + p,
            None => 5 + s.woerter.split(' ').filter_map(|w| passung(w, t)).min()?,
        };
        schlechteste = schlechteste.max(st);
    }
    // Titel beginnt mit der Anfrage: gleich nach dem genauen Treffer
    if schlechteste <= 3 && s.titel.starts_with(anfrage) {
        return Some(1);
    }
    Some(schlechteste)
}

/// Zusammengesetztes Wort in bekannte Wörter zerlegen („kaffeetasse“ → kaffee, tasse),
/// Fugenlaute dazwischen erlaubt
fn zerlegen(wort: &str) -> Option<Vec<&str>> {
    let schatz = wortschatz();
    fn teilen<'a>(w: &'a str, schatz: &HashSet<&str>, tiefe: u8) -> Option<Vec<&'a str>> {
        if schatz.contains(w) {
            return Some(vec![w]);
        }
        if tiefe == 0 || w.len() < 6 {
            return None;
        }
        // längster bekannter Anfang zuerst
        for i in (3..=w.len() - 3).rev() {
            if !w.is_char_boundary(i) || !schatz.contains(&w[..i]) {
                continue;
            }
            for fuge in ["", "s", "n", "en", "e", "es", "er"] {
                let Some(rest) = w[i..].strip_prefix(fuge) else { continue };
                if rest.len() < 3 {
                    continue;
                }
                if let Some(mut weitere) = teilen(rest, schatz, tiefe - 1) {
                    weitere.insert(0, &w[..i]);
                    return Some(weitere);
                }
            }
        }
        None
    }
    teilen(wort, schatz, 3).filter(|t| t.len() > 1)
}

fn suchen_mit(anfrage: &str, teile: &[&str], bereich: Option<u8>) -> Vec<&'static Symbol> {
    // gleich gut: kurze Titel zuerst, sonst in Bibliotheksreihenfolge (Kennzeichnung vorn)
    let mut treffer: Vec<(u8, usize, usize, &'static Symbol)> = alle()
        .iter()
        .enumerate()
        .filter(|(_, s)| bereich.is_none_or(|b| s.bereich == b))
        .filter_map(|(i, s)| Some((stufe(s, anfrage, teile)?, s.titel.split(' ').count(), i, s)))
        .collect();
    treffer.sort_unstable_by_key(|&(st, n, i, _)| (st, n, i));
    treffer.into_iter().map(|(.., s)| s).collect()
}

/// Symbole zur Anfrage (deutsch oder englisch, alle Wörter müssen passen), die besten zuerst;
/// leere Anfrage: alle des Bereichs in Bibliotheksreihenfolge. `bereich`: nur dieser Bereich.
pub fn suchen(anfrage: &str, bereich: Option<u8>) -> Vec<&'static Symbol> {
    if alle().is_empty() {
        return Vec::new();
    }
    let anfrage = vereinheitlichen(anfrage);
    let teile: Vec<&str> = anfrage.split(' ').filter(|t| !t.is_empty()).collect();
    if teile.is_empty() {
        return alle().iter().filter(|s| bereich.is_none_or(|b| s.bereich == b)).collect();
    }
    let treffer = suchen_mit(&anfrage, &teile, bereich);
    if !treffer.is_empty() {
        return treffer;
    }
    // nichts gefunden: zusammengesetzte Wörter zerlegen und mit den Teilen suchen
    let zerlegt: Vec<&str> = teile.iter().flat_map(|t| zerlegen(t).unwrap_or_else(|| vec![t])).collect();
    if zerlegt.len() == teile.len() {
        return treffer;
    }
    suchen_mit(&anfrage, &zerlegt, bereich)
}

/// Vorschau für die Auswahl: schwarz auf transparent, Quadrat mit `kante` Pixeln (RGBA)
pub fn vorschau(s: &Symbol, umriss: bool, kante: u32) -> Option<image::RgbaImage> {
    crate::bild::svg_vorschau(s.svg(umriss).as_bytes(), kante).ok()
}

/// Bild-Objekt mit dem Symbol, längere Seite `kante_mm`, mittig um (`mitte_x_mm`, `mitte_y_mm`)
pub fn objekt(s: &Symbol, umriss: bool, mitte_x_mm: f32, mitte_y_mm: f32, kante_mm: f32) -> Result<BildObjekt, String> {
    let (daten, (b, h)) = crate::bild::svg_einbetten(s.svg(umriss).as_bytes())?;
    let f = kante_mm / b.max(h);
    let (breite, hoehe) = (b * f, h * f);
    let mut o = BildObjekt::neu(mitte_x_mm - breite / 2.0, mitte_y_mm - hoehe / 2.0, breite, hoehe);
    o.daten = daten;
    o.darstellung = Bilddarstellung::Strich;
    o.seitenverhaeltnis = true;
    o.merkmale.name = s.name.to_string();
    Ok(o)
}

/// Bild-Objekt mit dem Symbol mitten auf dem Etikett (Ansicht `b` × `h` mm), halb so groß wie
/// die kürzere Seite, zwischen 5 und 40 mm
pub fn objekt_mittig(s: &Symbol, umriss: bool, (b, h): (f32, f32)) -> Result<BildObjekt, String> {
    let kante = (b.min(h) * 0.5).clamp(5.0, 40.0).round();
    objekt(s, umriss, b / 2.0, h / 2.0, kante)
}

/// Zahl mit schmalem Leerzeichen als Tausendertrenner („12 542“)
pub fn tausender(n: usize) -> String {
    let z = n.to_string();
    let mut aus = String::new();
    for (i, c) in z.chars().enumerate() {
        if i > 0 && (z.len() - i) % 3 == 0 {
            aus.push('\u{202f}');
        }
        aus.push(c);
    }
    aus
}

/// Stand der Symbolauswahl in einer App: Anfrage, Bereich, Umriss und wie viele Treffer
/// gezeigt werden („Weitere anzeigen“ holt die nächste Seite)
#[derive(Debug, Default)]
pub struct Auswahl {
    pub anfrage: String,
    pub bereich: Option<u8>,
    pub umriss: bool,
    treffer: Vec<&'static Symbol>,
    gezeigt: usize,
    gesucht: bool,
}

impl Auswahl {
    /// Treffer je Seite
    pub const SEITE: usize = 60;

    /// Schon einmal gesucht? (Beim ersten Öffnen wird die Bibliothek entpackt.)
    pub fn gesucht(&self) -> bool {
        self.gesucht
    }

    /// Neu suchen (Anfrage oder Bereich geändert); zeigt wieder die erste Seite
    pub fn suchen(&mut self) {
        self.treffer = suchen(&self.anfrage, self.bereich);
        self.gezeigt = Self::SEITE;
        self.gesucht = true;
    }

    /// Nächste Seite dazunehmen
    pub fn mehr(&mut self) {
        self.gezeigt += Self::SEITE;
    }

    /// Die gezeigten Treffer
    pub fn sichtbar(&self) -> &[&'static Symbol] {
        &self.treffer[..self.gezeigt.min(self.treffer.len())]
    }

    /// Gibt es weitere Treffer?
    pub fn hat_mehr(&self) -> bool {
        self.treffer.len() > self.gezeigt
    }

    /// Hinweis über dem Raster
    pub fn info(&self, antippen: &str) -> String {
        let n = tausender(self.treffer.len());
        match (self.anfrage.trim().is_empty(), self.treffer.len(), self.bereich) {
            (_, 0, Some(_)) => "Keine Treffer in diesem Bereich – „Alle“ wählen oder anders suchen".into(),
            (_, 0, None) => "Keine Treffer – anders oder auf Englisch suchen".into(),
            (true, _, None) => format!("{n} Symbole · Suchen oder Bereich wählen, {antippen} fügt ein"),
            (true, _, Some(b)) => format!("{n} Symbole im Bereich {}", BEREICHE[b as usize]),
            (false, 1, _) => "1 Treffer".into(),
            (false, _, _) => format!("{n} Treffer"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auswahl_seitenweise_und_tausender() {
        assert_eq!(tausender(7), "7");
        assert_eq!(tausender(1012), "1\u{202f}012");
        assert_eq!(tausender(100000), "100\u{202f}000");
        let mut a = Auswahl::default();
        assert!(!a.gesucht());
        a.suchen();
        assert!(a.gesucht() && a.hat_mehr());
        assert_eq!(a.sichtbar().len(), Auswahl::SEITE);
        assert!(a.info("Antippen").contains("Antippen fügt ein"));
        a.mehr();
        assert_eq!(a.sichtbar().len(), 2 * Auswahl::SEITE);
        a.anfrage = "zerbrechlich".into();
        a.bereich = Some(0);
        a.suchen();
        assert_eq!((a.sichtbar().len(), a.hat_mehr()), (1, false));
        assert_eq!(a.info(""), "1 Treffer");
        a.anfrage = "xqzvw".into();
        a.suchen();
        assert!(a.info("").starts_with("Keine Treffer in diesem Bereich"));
        let o = objekt_mittig(finden("kz:versand-oben").unwrap(), false, (100.0, 30.0)).unwrap();
        assert!((o.hoehe_mm.max(o.breite_mm) - 15.0).abs() < 0.01);
    }

    #[test]
    fn bibliothek_vollstaendig_und_lesbar() {
        let alle = alle();
        assert!(alle.len() > 12_000, "{}", alle.len());
        for b in 0..BEREICHE.len() as u8 {
            assert!(alle.iter().filter(|s| s.bereich == b).count() >= 50, "Bereich {b}");
        }
        // Kennungen eindeutig
        let kennungen: HashSet<&str> = alle.iter().map(|s| s.kennung).collect();
        assert_eq!(kennungen.len(), alle.len());
        // Stichproben aus jedem Bereich lassen sich zeichnen
        for b in 0..BEREICHE.len() as u8 {
            for s in alle.iter().filter(|s| s.bereich == b).step_by(97).take(8) {
                for umriss in [false, true] {
                    let v = vorschau(s, umriss, 32).unwrap_or_else(|| panic!("{}", s.kennung));
                    assert!(v.pixels().any(|p| p[3] > 128), "{} ist leer", s.kennung);
                }
            }
        }
    }

    #[test]
    fn vereinheitlichen_wie_die_bibliothek() {
        assert_eq!(vereinheitlichen("  Größe: Ärger-Übung, Café! "), "groesse aerger uebung cafe");
        assert_eq!(vereinheitlichen("A4/B5"), "a4 b5");
        assert_eq!(vereinheitlichen("—"), "");
    }

    #[test]
    fn suche_deutsch_englisch_und_zusammengesetzt() {
        let namen = |a: &str, b: Option<u8>| suchen(a, b).iter().take(5).map(|s| s.kennung).collect::<Vec<_>>();
        // genauer Titel zuerst
        assert_eq!(suchen("Zerbrechlich", None)[0].kennung, "kz:versand-zerbrechlich");
        assert!(namen("aufzug", None).contains(&"mdi:elevator"), "{:?}", namen("aufzug", None));
        assert!(namen("elevator", None).contains(&"mdi:elevator"));
        // alle Wörter müssen passen
        for s in suchen("pfeil links", None).iter().take(20) {
            assert!(s.woerter.contains("pfeil") && s.woerter.contains("links"), "{}", s.kennung);
        }
        // Bereich einschränken
        assert!(suchen("herz", Some(4)).iter().all(|s| s.bereich == 4));
        assert!(!suchen("herz", Some(4)).is_empty());
        // zusammengesetzt: ohne eigenen Eintrag über die Teile gefunden
        assert!(zerlegen("kaffeetasse").is_some_and(|t| t == ["kaffee", "tasse"]), "{:?}", zerlegen("kaffeetasse"));
        assert!(!suchen("kaffeetasse", None).is_empty());
        assert!(suchen("xqzvw", None).is_empty());
        // leere Anfrage: alles des Bereichs
        assert_eq!(suchen(" ", Some(0)).len(), alle().iter().filter(|s| s.bereich == 0).count());
    }

    #[test]
    fn symbol_wird_bildobjekt() {
        let s = finden("kz:versand-zerbrechlich").unwrap();
        let o = objekt(s, false, 20.0, 15.0, 10.0).unwrap();
        assert!((o.breite_mm.max(o.hoehe_mm) - 10.0).abs() < 0.01);
        assert!((o.x_mm + o.breite_mm / 2.0 - 20.0).abs() < 0.01 && (o.y_mm + o.hoehe_mm / 2.0 - 15.0).abs() < 0.01);
        assert_eq!(o.darstellung, Bilddarstellung::Strich);
        assert!(o.seitenverhaeltnis);
        assert_eq!(o.merkmale.name, "Zerbrechlich");
        assert!(crate::zeichnen::bild_pruefen(&o).is_ok());
        assert_eq!(crate::zeichnen::bild_seitenverhaeltnis(&o), Some(1.0));
        // auf dem Etikett gedruckt: in der Mitte des Symbols ist etwas Schwarzes
        let mut e = crate::etikett::Etikett::leer(40.0, 30.0, 3.0);
        e.objekte.push(crate::etikett::Objekt::Bild(o));
        let bild = crate::vorschaubild(&e, crate::profil::Modell::D530Pro);
        let mm = crate::zeichnen::punkte_je_mm();
        let schwarz = (0..(10.0 * mm) as usize)
            .flat_map(|y| (0..(10.0 * mm) as usize).map(move |x| (x, y)))
            .filter(|&(x, y)| bild.ist_schwarz((15.0 * mm) as usize + x, (10.0 * mm) as usize + y))
            .count();
        assert!(schwarz > 100, "{schwarz}");
    }
}
