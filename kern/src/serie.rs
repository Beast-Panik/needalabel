//! Seriendruck: Platzhalter `{Spalte}` in Etikettobjekten, gefüllt aus den Zeilen einer Tabelle.
//!
//! Platzhalter gehen in jedem Textwert: Text, Barcode-Inhalt, jedes Feld eines QR-Codes und der
//! Dateiname eines Bildes. Zellen für QR-Felder mit festen Werten werden vereinheitlicht, etwa
//! „WPA2“ → „WPA“, „ja“ → „1“, „7.10.26 18:00“ → „07.10.2026 18:00“.
//!
//! Jede gefüllte Zeile wird wie im Editor geprüft ([`zeichnen::pruefen`]): Inhalte, die nicht ins
//! Feld passen, werden je Zeile gemeldet, statt unbemerkt abgeschnitten gedruckt zu werden.
//!
//! Aufbau nach dem Seriendruck von niimdesk (`render/merge.py`, MIT).

use std::collections::HashMap;
use std::path::Path;

use crate::etikett::{Etikett, Objekt};
use crate::qrdaten::{self, Feld, Feldart};
use crate::zeichnen::{self, Stufe};

/// Optionale Tabellenspalte: wie oft eine Zeile gedruckt wird (0 = überspringen)
pub const ANZAHL: &str = "Anzahl";
pub const MAX_ANZAHL: u32 = 999;
pub const DATUM_HINWEIS: &str = "TT.MM.JJJJ HH:MM";

const WAHR: [&str; 9] = ["1", "ja", "j", "x", "true", "wahr", "yes", "y", "on"];
const FALSCH: [&str; 8] = ["", "0", "nein", "n", "false", "falsch", "no", "off"];

// ------------------------------------------------------------------ Platzhalter

/// Platzhalter in `text`: (Bytebereich von „{“ bis „}“, Spaltenname ohne Rand).
fn fundstellen(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut aus = Vec::new();
    let mut ab = 0;
    while let Some(auf) = text[ab..].find('{').map(|i| ab + i) {
        let rest = &text[auf + 1..];
        match rest.find(['{', '}', '\n']) {
            Some(i) if rest.as_bytes()[i] == b'}' => {
                let name = rest[..i].trim();
                if !name.is_empty() {
                    aus.push((auf..auf + i + 2, name));
                }
                ab = auf + i + 2;
            }
            Some(i) => ab = auf + 1 + i,
            None => break,
        }
    }
    aus
}

/// Spaltennamen, die in `text` vorkommen
pub fn platzhalter(text: &str) -> Vec<String> {
    fundstellen(text).into_iter().map(|(_, n)| n.to_string()).collect()
}

pub fn hat_platzhalter(text: &str) -> bool {
    !fundstellen(text).is_empty()
}

/// Der ganze Wert ist genau ein Platzhalter (nötig für Auswahl-, Ja/Nein- und Datumsfelder)
pub fn ganz_platzhalter(text: &str) -> bool {
    let t = text.trim();
    matches!(fundstellen(t).as_slice(), [(r, _)] if r.start == 0 && r.end == t.len())
}

/// Vergleichbare Form eines Spaltennamens: Groß-/Kleinschreibung und Leerraum egal
pub fn schluessel(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Platzhalter ersetzen; `werte` nach [`schluessel`]. Unbekannte Spalten bleiben stehen
/// und landen in `fehlend`.
pub fn text_fuellen(text: &str, werte: &HashMap<String, String>, fehlend: &mut Vec<String>) -> String {
    let mut aus = String::with_capacity(text.len());
    let mut ab = 0;
    for (bereich, name) in fundstellen(text) {
        aus.push_str(&text[ab..bereich.start]);
        match werte.get(&schluessel(name)) {
            Some(w) => aus.push_str(w),
            None => {
                fehlend.push(name.to_string());
                aus.push_str(&text[bereich.clone()]);
            }
        }
        ab = bereich.end;
    }
    aus.push_str(&text[ab..]);
    aus
}

// ------------------------------------------------------------------ Stellen

/// Ein Textwert eines Objekts, der Platzhalter enthalten darf.
pub struct Stelle<'a> {
    pub wert: &'a mut String,
    /// QR-Feld mit seiner Art (Auswahl, Haken, Zeitpunkt …)
    pub feld: Option<&'static Feld>,
    /// „Text“, „Code 128“, „QR-Code Kontakt (vCard): Vorname“ …
    pub verwendung: String,
    /// Dateiname eines Bildes (relativ zur Tabelle möglich)
    pub bild: bool,
}

/// Alle Stellen eines Objekts. Bei QR-Codes werden fehlende Felder mit ihrem Standardwert
/// angelegt, damit jede Stelle einen Wert hat.
pub fn stellen(o: &mut Objekt) -> Vec<Stelle<'_>> {
    let stelle = |wert, feld, verwendung: String, bild| Stelle { wert, feld, verwendung, bild };
    match o {
        Objekt::Text(t) => vec![stelle(&mut t.inhalt, None, "Text".into(), false)],
        Objekt::Barcode(b) => vec![stelle(&mut b.inhalt, None, b.code.name().into(), false)],
        Objekt::Bild(b) => vec![stelle(&mut b.datei, None, "Bild (Datei)".into(), true)],
        Objekt::QrCode(q) => {
            let Some(t) = qrdaten::typ(&q.typ) else { return Vec::new() };
            if t.schluessel == "text" {
                let feld = t.felder.first();
                return match q.felder.get_mut("text") {
                    Some(w) => vec![stelle(w, feld, "QR-Code (Text)".into(), false)],
                    None => vec![stelle(&mut q.inhalt, feld, "QR-Code (Text)".into(), false)],
                };
            }
            for f in t.felder {
                q.felder.entry(f.schluessel.to_string()).or_insert_with(|| f.standard.to_string());
            }
            let mut v: Vec<(usize, Stelle)> = q
                .felder
                .iter_mut()
                .filter_map(|(k, w)| {
                    let i = t.felder.iter().position(|f| f.schluessel == k)?;
                    let f = &t.felder[i];
                    Some((i, stelle(w, Some(f), format!("QR-Code {}: {}", t.titel, f.beschriftung), false)))
                })
                .collect();
            v.sort_by_key(|(i, _)| *i);
            v.into_iter().map(|(_, s)| s).collect()
        }
        Objekt::Rahmen(_) | Objekt::Flaeche(_) => Vec::new(),
    }
}

pub fn etikett_hat_platzhalter(e: &Etikett) -> bool {
    e.objekte.iter().filter(|o| !o.ausgeblendet()).any(|o| stellen(&mut o.clone()).iter().any(|s| hat_platzhalter(s.wert)))
}

// ------------------------------------------------------------------ Spalten

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spaltenart {
    Zeile,
    /// (Anzeige, gespeicherter Wert)
    Auswahl(&'static [(&'static str, &'static str)]),
    Haken,
    Zeitpunkt,
    Bild,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spalte {
    pub name: String,
    pub art: Spaltenart,
    pub verwendung: Vec<String>,
}

impl Spalte {
    /// Erlaubte Werte für die Auswahlliste der Tabelle
    pub fn erlaubt(&self) -> Vec<String> {
        match self.art {
            Spaltenart::Auswahl(liste) => liste.iter().map(|(a, _)| a.to_string()).collect(),
            Spaltenart::Haken => vec!["ja".into(), "nein".into()],
            _ => Vec::new(),
        }
    }

    /// Hinweis für Kommentar und Hinweisblatt
    pub fn hinweis(&self) -> String {
        let mut z = vec![format!("Verwendet in: {}", self.verwendung.join(", "))];
        match self.art {
            Spaltenart::Auswahl(_) | Spaltenart::Haken => z.push(format!("Erlaubt: {}", self.erlaubt().join(", "))),
            Spaltenart::Zeitpunkt => z.push(format!("Datum und Uhrzeit: {DATUM_HINWEIS}")),
            Spaltenart::Bild => z.push("Pfad zur Bild- oder PDF-Datei, absolut oder relativ zum Ordner der Tabelle".into()),
            Spaltenart::Zeile => {}
        }
        z.join("\n")
    }
}

fn spaltenart(s: &Stelle) -> Spaltenart {
    if !ganz_platzhalter(s.wert) {
        return Spaltenart::Zeile;
    }
    if s.bild {
        return Spaltenart::Bild;
    }
    match s.feld.map(|f| f.art) {
        Some(Feldart::Auswahl(liste)) => Spaltenart::Auswahl(liste),
        Some(Feldart::Haken) => Spaltenart::Haken,
        Some(Feldart::Zeitpunkt) => Spaltenart::Zeitpunkt,
        _ => Spaltenart::Zeile,
    }
}

/// Alle Tabellenspalten des Etiketts in der Reihenfolge ihres Auftretens
pub fn spalten(e: &Etikett) -> Vec<Spalte> {
    let mut aus: Vec<Spalte> = Vec::new();
    // ausgeblendete Objekte werden nicht gedruckt und brauchen keine Spalte
    for o in e.objekte.iter().filter(|o| !o.ausgeblendet()) {
        let mut o = o.clone();
        for s in stellen(&mut o) {
            for name in platzhalter(s.wert) {
                let k = schluessel(&name);
                let i = match aus.iter().position(|c| schluessel(&c.name) == k) {
                    Some(i) => i,
                    None => {
                        aus.push(Spalte { name, art: spaltenart(&s), verwendung: Vec::new() });
                        aus.len() - 1
                    }
                };
                if !aus[i].verwendung.contains(&s.verwendung) {
                    aus[i].verwendung.push(s.verwendung.clone());
                }
            }
        }
    }
    aus
}

/// `basis`, oder „basis 2“, „basis 3“ …, falls das Etikett die Spalte schon nutzt
pub fn freie_spalte(e: &Etikett, basis: &str) -> String {
    let belegt: Vec<String> = spalten(e).iter().map(|c| schluessel(&c.name)).collect();
    let mut name = basis.to_string();
    let mut n = 2;
    while belegt.contains(&schluessel(&name)) {
        name = format!("{basis} {n}");
        n += 1;
    }
    name
}

/// Spalten des Etiketts, die in den Überschriften fehlen
pub fn fehlende_spalten(e: &Etikett, ueberschriften: &[String]) -> Vec<String> {
    let da: Vec<String> = ueberschriften.iter().map(|h| schluessel(h)).collect();
    spalten(e).into_iter().map(|c| c.name).filter(|n| !da.contains(&schluessel(n))).collect()
}

/// Beispielwerte nicht mehr benutzter Spalten entfernen
pub fn beispiele_aufraeumen(e: &mut Etikett) {
    let belegt: Vec<String> = spalten(e).iter().map(|c| schluessel(&c.name)).collect();
    e.beispielwerte.retain(|k, _| belegt.contains(&schluessel(k)));
}

/// Beispielzeile für eine neue Tabelle: (Spalte, Wert in Tabellenform)
pub fn beispielzeile(e: &Etikett) -> Vec<(Spalte, String)> {
    let werte: HashMap<String, &String> = e.beispielwerte.iter().map(|(k, v)| (schluessel(k), v)).collect();
    spalten(e)
        .into_iter()
        .map(|c| {
            let w = werte.get(&schluessel(&c.name)).map(|v| v.to_string()).unwrap_or_default();
            (c, w)
        })
        .collect()
}

// ------------------------------------------------------------------ Zellwerte

/// Feldwert so, wie er in eine Tabellenzelle geschrieben wird (Auswahltext, ja/nein, Datum)
pub fn als_zellwert(feld: Option<&Feld>, wert: &str) -> String {
    match feld.map(|f| f.art) {
        Some(Feldart::Auswahl(liste)) => {
            liste.iter().find(|(_, w)| *w == wert).map(|(a, _)| a.to_string()).unwrap_or_else(|| wert.into())
        }
        Some(Feldart::Haken) => if wert == "1" { "ja" } else { "nein" }.into(),
        Some(Feldart::Zeitpunkt) => datum_normal(wert).unwrap_or_else(|| wert.into()),
        _ => wert.into(),
    }
}

/// „7.10.26 18:00“, „2026-10-07T18:00“ … → „07.10.2026 18:00“ (ohne Uhrzeit: nur Datum)
pub fn datum_normal(wert: &str) -> Option<String> {
    let wert = wert.trim();
    let (datum, zeit) = match wert.split_once(['T', ' ']) {
        Some((d, z)) => (d.trim(), z.trim()),
        None => (wert, ""),
    };
    // zweistellige Jahre: 26 → 2026
    let datum = match datum.split('.').collect::<Vec<_>>().as_slice() {
        [t, m, j] if j.len() == 2 && j.chars().all(|c| c.is_ascii_digit()) => format!("{t}.{m}.20{j}"),
        _ => datum.to_string(),
    };
    let voll = if zeit.is_empty() { datum } else { format!("{datum} {zeit}") };
    let (j, mo, t, h, mi, _) = qrdaten::zeitpunkt(&voll)?;
    Some(if zeit.is_empty() { format!("{t:02}.{mo:02}.{j:04}") } else { format!("{t:02}.{mo:02}.{j:04} {h:02}:{mi:02}") })
}

/// Feldwert aus einer Zelle, tolerant gegenüber der Schreibweise
pub fn aus_zellwert(feld: &Feld, wert: &str) -> Result<String, String> {
    let text = wert.trim();
    let klein = text.to_lowercase();
    match feld.art {
        Feldart::Auswahl(liste) => {
            if text.is_empty() && !feld.standard.is_empty() {
                return Ok(feld.standard.into());
            }
            for (anzeige, w) in liste {
                let erstes = anzeige.split_whitespace().next().unwrap_or(anzeige).trim_matches([',', ';', '(', ')']);
                if [w.to_lowercase(), anzeige.to_lowercase(), erstes.to_lowercase()].contains(&klein) {
                    return Ok(w.to_string());
                }
            }
            if let Some((_, w)) = liste.iter().find(|(_, w)| !w.is_empty() && klein.starts_with(&w.to_lowercase())) {
                return Ok(w.to_string());
            }
            let erlaubt: Vec<&str> = liste.iter().map(|(a, _)| *a).collect();
            Err(format!("{}: „{text}“ ist nicht erlaubt (möglich: {})", feld.beschriftung, erlaubt.join(", ")))
        }
        Feldart::Haken if WAHR.contains(&klein.as_str()) => Ok("1".into()),
        Feldart::Haken if FALSCH.contains(&klein.as_str()) || klein == "-" => Ok("0".into()),
        Feldart::Haken => Err(format!("{}: „{text}“ bitte als ja oder nein angeben", feld.beschriftung)),
        Feldart::Zeitpunkt if text.is_empty() => Ok(String::new()),
        Feldart::Zeitpunkt => datum_normal(text)
            .ok_or_else(|| format!("{}: „{text}“ ist kein Datum ({DATUM_HINWEIS})", feld.beschriftung)),
        _ => Ok(wert.into()),
    }
}

// ------------------------------------------------------------------ Füllen

/// Ergebnis einer Tabellenzeile
#[derive(Clone, Debug)]
pub struct Gefuellt {
    pub etikett: Etikett,
    /// verhindern den Druck (fehlende Spalte, ungültiger Code, Bild fehlt …)
    pub fehler: Vec<String>,
    /// Druck möglich, aber nicht wie gedacht (Text passt nicht und wird abgeschnitten …)
    pub warnungen: Vec<String>,
    /// zur Kenntnis (Text verkleinert …)
    pub hinweise: Vec<String>,
}

/// Kopie des Etiketts mit den Werten eines Datensatzes (`werte` nach [`schluessel`]).
/// Relative Bildpfade gelten ab `ordner` (dem Ordner der Tabelle).
pub fn fuellen(e: &Etikett, werte: &HashMap<String, String>, ordner: Option<&Path>) -> Gefuellt {
    let mut aus = e.clone();
    let mut g = Gefuellt { etikett: Etikett::leer(0.0, 0.0, 0.0), fehler: Vec::new(), warnungen: Vec::new(), hinweise: Vec::new() };
    for o in aus.objekte.iter_mut().filter(|o| !o.ausgeblendet()) {
        let mut fehler_hier = false;
        for s in stellen(o) {
            if !hat_platzhalter(s.wert) {
                continue;
            }
            let mut fehlend = Vec::new();
            let mut neu = text_fuellen(s.wert, werte, &mut fehlend);
            if !fehlend.is_empty() {
                g.fehler.extend(fehlend.iter().map(|n| format!("Spalte „{n}“ fehlt in der Tabelle")));
                fehler_hier = true;
                continue; // Vorschau zeigt weiter den Platzhalter
            }
            if let Some(f) = s.feld.filter(|f| matches!(f.art, Feldart::Auswahl(_) | Feldart::Haken | Feldart::Zeitpunkt)) {
                match aus_zellwert(f, &neu) {
                    Ok(w) => neu = w,
                    Err(e) => {
                        g.fehler.push(e);
                        fehler_hier = true;
                    }
                }
            }
            if s.bild && crate::bild::data_url_daten(&neu).is_some() {
                // Bild als Data-URL (z. B. aus einem ioBroker-Datenpunkt): keine Datei, geprüft wird beim Zeichnen
                neu = neu.trim().to_string();
            } else if s.bild {
                let wert = neu.trim().to_string();
                neu = match ordner.filter(|_| !wert.is_empty() && Path::new(&wert).is_relative()) {
                    Some(ordner) => ordner.join(&wert).to_string_lossy().into_owned(),
                    None => wert.clone(),
                };
                if wert.is_empty() {
                    g.fehler.push("Bild: kein Dateiname in der Tabelle".into());
                    fehler_hier = true;
                } else if !Path::new(&neu).is_file() {
                    g.fehler.push(format!("Bild „{wert}“ nicht gefunden"));
                    fehler_hier = true;
                }
            }
            *s.wert = neu;
        }
        if fehler_hier {
            continue;
        }
        for m in zeichnen::pruefen(o) {
            match m.stufe {
                Stufe::Fehler => g.fehler.push(m.text),
                Stufe::Warnung => g.warnungen.push(m.text),
                Stufe::Hinweis => g.hinweise.push(m.text),
            }
        }
    }
    for liste in [&mut g.fehler, &mut g.warnungen, &mut g.hinweise] {
        let mut gesehen = Vec::new();
        liste.retain(|t| if gesehen.contains(t) { false } else { gesehen.push(t.clone()); true });
    }
    g.etikett = aus;
    g
}

/// Etikett für Editor und Vorschau: Platzhalter mit den Beispielwerten gefüllt,
/// Spalten ohne Beispiel bleiben als `{Name}` stehen.
pub fn mit_beispielen(e: &Etikett) -> Etikett {
    if e.beispielwerte.is_empty() {
        return e.clone();
    }
    let werte = e.beispielwerte.iter().map(|(k, v)| (schluessel(k), v.clone())).collect();
    let mut fehlend = Vec::new();
    let mut aus = e.clone();
    for o in &mut aus.objekte {
        for s in stellen(o) {
            if !hat_platzhalter(s.wert) {
                continue;
            }
            let neu = text_fuellen(s.wert, &werte, &mut fehlend);
            *s.wert = match s.feld {
                Some(f) if matches!(f.art, Feldart::Auswahl(_) | Feldart::Haken | Feldart::Zeitpunkt) => {
                    aus_zellwert(f, &neu).unwrap_or(neu)
                }
                _ => neu,
            };
        }
    }
    aus
}

/// Anzahl einer Zeile aus der optionalen Spalte „Anzahl“; 0 = Zeile überspringen
pub fn anzahl_von(werte: &HashMap<String, String>, standard: u32) -> Result<u32, String> {
    let roh = werte.get(&schluessel(ANZAHL)).map(|s| s.trim()).unwrap_or("");
    if roh.is_empty() {
        return Ok(standard);
    }
    match roh.replace(',', ".").parse::<f64>() {
        Ok(n) if n >= 0.0 && n.fract() == 0.0 && n <= MAX_ANZAHL as f64 => Ok(n as u32),
        Ok(n) if n > MAX_ANZAHL as f64 => Err(format!("{ANZAHL}: höchstens {MAX_ANZAHL}")),
        _ => Err(format!("{ANZAHL}: „{roh}“ ist keine ganze Zahl")),
    }
}

/// Eine Tabellenzeile, fertig für den Seriendruck
#[derive(Clone, Debug)]
pub struct Datensatz {
    /// Position in den Tabellenzeilen
    pub index: usize,
    /// Zeilennummer in der Tabellendatei (für Meldungen)
    pub zeile: usize,
    pub gefuellt: Gefuellt,
    pub anzahl: u32,
    /// unveränderte Beispielzeile einer von needalabel erzeugten Tabelle
    pub beispiel: bool,
}

impl Datensatz {
    pub fn druckbar(&self) -> bool {
        self.gefuellt.fehler.is_empty() && self.anzahl > 0 && !self.beispiel
    }
}

/// Ein Etikett je Tabellenzeile. `beispiel`: Beispielzeile (nach [`schluessel`]), die
/// unverändert nicht gedruckt wird.
pub fn zusammenfuehren(
    e: &Etikett,
    tabelle: &crate::tabelle::Tabelle,
    standard_anzahl: u32,
    beispiel: Option<&HashMap<String, String>>,
) -> Vec<Datensatz> {
    let ordner = tabelle.pfad.as_deref().and_then(Path::parent);
    (0..tabelle.zeilen.len())
        .map(|index| {
            let werte = tabelle.datensatz(index);
            let mut gefuellt = fuellen(e, &werte, ordner);
            let anzahl = match anzahl_von(&werte, standard_anzahl) {
                Ok(n) => n,
                Err(f) => {
                    gefuellt.fehler.push(f);
                    0
                }
            };
            let ist_beispiel = beispiel.is_some_and(|b| {
                b.values().any(|v| !v.trim().is_empty())
                    && b.iter().all(|(k, v)| werte.get(k).map(|w| w.trim()).unwrap_or("") == v.trim())
            });
            Datensatz { index, zeile: tabelle.zeilennummern[index], gefuellt, anzahl, beispiel: ist_beispiel }
        })
        .collect()
}

/// Beispielzeile nach [`schluessel`], zum Erkennen in einer eingelesenen Tabelle
pub fn beispiel_schluessel(e: &Etikett) -> HashMap<String, String> {
    beispielzeile(e).into_iter().map(|(c, w)| (schluessel(&c.name), w)).collect()
}

/// QR-Felder als Tabellenspalten: jedes Feld bekommt `{Beschriftung}` (eindeutig gemacht),
/// die bisherigen Werte werden zu Beispielwerten.
pub fn qr_felder_als_spalten(e: &mut Etikett, index: usize) {
    let Some(Objekt::QrCode(q)) = e.objekte.get(index).cloned() else { return };
    let Some(t) = qrdaten::typ(&q.typ) else { return };
    let mut neu = q.clone();
    let alt = t.werte(&q.felder);
    for f in t.felder {
        let wert = if t.schluessel == "text" && !q.felder.contains_key("text") { q.inhalt.clone() } else { alt.get(f.schluessel).cloned().unwrap_or_default() };
        if ganz_platzhalter(&wert) {
            continue;
        }
        let mut probe = e.clone();
        probe.objekte[index] = Objekt::QrCode(neu.clone());
        let name = freie_spalte(&probe, f.beschriftung);
        e.beispielwerte.insert(name.clone(), als_zellwert(Some(f), &wert));
        neu.felder.insert(f.schluessel.to_string(), format!("{{{name}}}"));
    }
    e.objekte[index] = Objekt::QrCode(neu);
}

/// Textwert (Text, Barcode, Bilddatei) als Tabellenspalte `{name}`; der bisherige Wert wird Beispiel.
pub fn als_spalte(e: &mut Etikett, index: usize, basis: &str) -> Option<String> {
    let mut o = e.objekte.get(index)?.clone();
    let name = freie_spalte(e, basis);
    {
        let mut st = stellen(&mut o);
        let s = st.first_mut()?;
        if hat_platzhalter(s.wert) {
            return None;
        }
        let alt = std::mem::replace(s.wert, format!("{{{name}}}"));
        if !alt.trim().is_empty() {
            e.beispielwerte.insert(name.clone(), alt);
        }
    }
    e.objekte[index] = o;
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::etikett::{QrObjekt, TextObjekt};

    fn werte(paare: &[(&str, &str)]) -> HashMap<String, String> {
        paare.iter().map(|(k, v)| (schluessel(k), v.to_string())).collect()
    }

    #[test]
    fn bild_aus_data_url() {
        use crate::etikett::BildObjekt;
        use base64::Engine;
        // 40 × 20 Pixel, schwarz, als PNG in einer Data-URL (so liefern es z. B. ioBroker-Datenpunkte)
        let roh = image::DynamicImage::ImageLuma8(image::GrayImage::new(40, 20));
        let mut png = std::io::Cursor::new(Vec::new());
        roh.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let url = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png.get_ref()));
        assert_eq!(crate::bild::data_url_daten(&url).map(str::len), Some(url.len() - 22));
        assert_eq!(crate::bild::data_url_daten("DATA:image/jpeg;BASE64,AAAA"), Some("AAAA"));
        assert_eq!(crate::bild::data_url_daten("data:text/plain,hallo"), None);
        assert_eq!(crate::bild::data_url_daten("/tmp/bild.png"), None);

        let mut e = Etikett::leer(30.0, 20.0, 3.0);
        e.objekte.push(Objekt::Bild(BildObjekt { datei: "{Foto}".into(), ..BildObjekt::neu(2.0, 2.0, 20.0, 10.0) }));
        let g = fuellen(&e, &werte(&[("Foto", &format!("  {url}\n"))]), None);
        assert!(g.fehler.is_empty(), "{:?}", g.fehler);
        let Objekt::Bild(b) = &g.etikett.objekte[0] else { panic!() };
        assert_eq!(b.datei, url);
        let schwarz = crate::zeichnen::zeichnen(&g.etikett).rastern(crate::raster::Kennlinie::d530_pro());
        assert!((0..schwarz.hoehe).any(|y| (0..schwarz.breite).any(|x| schwarz.ist_schwarz(x, y))));

        // kaputte Daten: Fehler beim Prüfen, kein Absturz
        let g = fuellen(&e, &werte(&[("Foto", "data:image/png;base64,kein-bild")]), None);
        assert!(!g.fehler.is_empty());
        // leerer Wert bleibt ein Fehler
        let g = fuellen(&e, &werte(&[("Foto", "")]), None);
        assert!(!g.fehler.is_empty());
    }

    #[test]
    fn platzhalter_finden_und_ersetzen() {
        assert_eq!(platzhalter("Hallo {Vor Name}, {Ort}!"), ["Vor Name", "Ort"]);
        assert_eq!(platzhalter("{ } {a{b} {c\n} {d}"), ["b", "d"]);
        assert!(ganz_platzhalter(" {Datum} ") && !ganz_platzhalter("am {Datum}"));
        let mut fehlend = Vec::new();
        let t = text_fuellen("{vor  NAME} aus {Ort} {Rest}", &werte(&[("Vor Name", "Anna"), ("ort", "Köln")]), &mut fehlend);
        assert_eq!(t, "Anna aus Köln {Rest}");
        assert_eq!(fehlend, ["Rest"]);
    }

    #[test]
    fn zellwerte_werden_vereinheitlicht() {
        let wlan = qrdaten::typ("wlan").unwrap();
        let sicherheit = wlan.felder.iter().find(|f| f.schluessel == "sicherheit").unwrap();
        let versteckt = wlan.felder.iter().find(|f| f.schluessel == "versteckt").unwrap();
        assert_eq!(aus_zellwert(sicherheit, "WPA2").unwrap(), "WPA");
        assert_eq!(aus_zellwert(sicherheit, "wep").unwrap(), "WEP");
        assert!(aus_zellwert(sicherheit, "geheim").is_err());
        assert_eq!(aus_zellwert(versteckt, "Ja").unwrap(), "1");
        assert_eq!(aus_zellwert(versteckt, "").unwrap(), "0");
        assert!(aus_zellwert(versteckt, "vielleicht").is_err());
        assert_eq!(als_zellwert(Some(versteckt), "1"), "ja");
        assert_eq!(datum_normal("7.10.26 18:00").unwrap(), "07.10.2026 18:00");
        assert_eq!(datum_normal("2026-10-07T18:00:00").unwrap(), "07.10.2026 18:00");
        assert_eq!(datum_normal("24.12.2026").unwrap(), "24.12.2026");
        assert!(datum_normal("31.02.2026").is_none());
    }

    fn vorlage() -> Etikett {
        let mut e = Etikett::leer(60.0, 40.0, 3.0);
        e.objekte.push(Objekt::Text(TextObjekt {
            inhalt: "{Name}".into(),
            feld_breite_mm: Some(40.0),
            feld_hoehe_mm: Some(8.0),
            ..TextObjekt::default()
        }));
        let mut q = QrObjekt::text(0.0, 0.0, "", 25.0, crate::etikett::Fehlerkorrektur::M);
        q.typ = "wlan".into();
        q.felder.insert("ssid".into(), "{Netz}".into());
        q.felder.insert("passwort".into(), "{Passwort}".into());
        q.felder.insert("sicherheit".into(), "{Sicherheit}".into());
        q.groesse_mm = 25.0;
        e.objekte.push(Objekt::QrCode(q));
        e
    }

    #[test]
    fn spalten_mit_arten() {
        let s = spalten(&vorlage());
        let namen: Vec<&str> = s.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(namen, ["Name", "Netz", "Passwort", "Sicherheit"]);
        assert_eq!(s[0].art, Spaltenart::Zeile);
        assert!(matches!(s[3].art, Spaltenart::Auswahl(_)));
        assert!(s[3].erlaubt().len() >= 3);
        assert_eq!(freie_spalte(&vorlage(), "name"), "name 2");
        assert_eq!(fehlende_spalten(&vorlage(), &["NAME".into(), "netz".into()]), ["Passwort", "Sicherheit"]);
    }

    #[test]
    fn zeile_fuellen_mit_pruefung() {
        let e = vorlage();
        let ok = fuellen(&e, &werte(&[("Name", "Gast"), ("Netz", "Büro"), ("Passwort", "geheim123"), ("Sicherheit", "WPA2")]), None);
        assert!(ok.fehler.is_empty() && ok.warnungen.is_empty(), "{ok:?}");
        let Objekt::QrCode(q) = &ok.etikett.objekte[1] else { panic!() };
        assert_eq!(q.felder["sicherheit"], "WPA");

        // fehlende Spalte, unerlaubter Wert
        let f = fuellen(&e, &werte(&[("Name", "Gast"), ("Netz", "Büro"), ("Sicherheit", "irgendwas")]), None);
        assert!(f.fehler.iter().any(|t| t.contains("„Passwort“ fehlt")), "{f:?}");
        assert!(f.fehler.iter().any(|t| t.contains("nicht erlaubt")), "{f:?}");

        // zu langer Name: verkleinert (Hinweis) oder abgeschnitten (Warnung), nie still
        let lang = "Ein wirklich sehr langer Name, der niemals in vierzig Millimeter Breite und acht Millimeter Höhe passt, egal wie klein";
        let l = fuellen(&e, &werte(&[("Name", lang), ("Netz", "Büro"), ("Passwort", "geheim123"), ("Sicherheit", "WPA")]), None);
        assert!(l.fehler.is_empty());
        assert!(!l.warnungen.is_empty() || !l.hinweise.is_empty(), "{l:?}");
    }

    #[test]
    fn anzahl_spalte() {
        assert_eq!(anzahl_von(&werte(&[]), 2), Ok(2));
        assert_eq!(anzahl_von(&werte(&[("anzahl", "3")]), 1), Ok(3));
        assert_eq!(anzahl_von(&werte(&[("Anzahl", "0")]), 1), Ok(0));
        assert!(anzahl_von(&werte(&[("Anzahl", "1,5")]), 1).is_err());
        assert!(anzahl_von(&werte(&[("Anzahl", "5000")]), 1).is_err());
    }

    #[test]
    fn felder_werden_spalten_und_beispiele() {
        let mut e = Etikett::leer(60.0, 40.0, 3.0);
        e.objekte.push(Objekt::Text(TextObjekt { inhalt: "Schraube M4".into(), ..TextObjekt::default() }));
        let mut q = QrObjekt::text(0.0, 0.0, "", 25.0, crate::etikett::Fehlerkorrektur::M);
        q.typ = "wlan".into();
        q.felder.insert("ssid".into(), "Gast".into());
        q.felder.insert("sicherheit".into(), "WPA".into());
        q.felder.insert("passwort".into(), "geheim123".into());
        e.objekte.push(Objekt::QrCode(q));
        assert_eq!(als_spalte(&mut e, 0, "Artikel").as_deref(), Some("Artikel"));
        qr_felder_als_spalten(&mut e, 1);
        let s = spalten(&e);
        assert_eq!(s[0].name, "Artikel");
        assert!(s.iter().any(|c| matches!(c.art, Spaltenart::Auswahl(_))));
        assert_eq!(e.beispielwerte["Artikel"], "Schraube M4");
        let vorschau = mit_beispielen(&e);
        let Objekt::Text(t) = &vorschau.objekte[0] else { panic!() };
        assert_eq!(t.inhalt, "Schraube M4");
        let Objekt::QrCode(q) = &vorschau.objekte[1] else { panic!() };
        assert_eq!(q.felder["sicherheit"], "WPA");
        assert!(zeichnen::pruefen(&vorschau.objekte[1]).iter().all(|m| m.stufe != Stufe::Fehler));
    }
}
