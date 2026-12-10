//! Etikett in Druckerpunkten zeichnen (Auflösung je Faden, Standard 300 dpi) und zum 1-Bit-Bild rastern.
//!
//! Zwei Ebenen: **Strich** (Text, Rahmen; Deckung 0..1, ab 0,5 schwarz, also gestochen scharf)
//! und **Grau** (Flächen; gewünschte Schwärzung, gedruckt mit Punktraster und Kennlinie).
//! Strich liegt immer über Grau.

use std::cell::Cell;
use std::sync::OnceLock;

use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};

use crate::codes;
use crate::bild;
use crate::etikett::{
    Anpassung, Ausrichtung, BarcodeObjekt, BildObjekt, Bilddarstellung, Etikett, Objekt, QrObjekt, RahmenObjekt, TextObjekt,
};
use crate::raster::{punktraster_schwarz, schwaerzung_soll, Bild1Bit, Kennlinie};

/// Auflösung, wenn niemand etwas anderes einstellt (Phomemo D530 Pro)
pub const DPI_STANDARD: f32 = 300.0;

thread_local! {
    /// Auflösung des Fadens: die Oberfläche stellt sie auf den gewählten Drucker,
    /// der Druckerdienst je Auftrag auf das Geräteprofil.
    static AUFLOESUNG: Cell<f32> = const { Cell::new(DPI_STANDARD) };
}

/// Aktuelle Auflösung dieses Fadens in Punkten je Zoll
pub fn dpi() -> f32 {
    AUFLOESUNG.with(|a| a.get())
}

/// Aktuelle Auflösung dieses Fadens in Punkten je mm
pub fn punkte_je_mm() -> f32 {
    dpi() / 25.4
}

/// Auflösung dieses Fadens dauerhaft umstellen (Oberfläche: gewählter Drucker)
pub fn dpi_setzen(dpi: f32) {
    AUFLOESUNG.with(|a| a.set(dpi.max(1.0)));
}

/// `f` mit einer anderen Auflösung ausführen, danach gilt wieder die alte.
pub fn mit_dpi<R>(dpi: f32, f: impl FnOnce() -> R) -> R {
    struct Zurueck(f32);
    impl Drop for Zurueck {
        fn drop(&mut self) {
            dpi_setzen(self.0);
        }
    }
    let _zurueck = Zurueck(self::dpi());
    dpi_setzen(dpi);
    f()
}

pub fn mm_zu_punkt(mm: f32) -> f32 {
    mm * punkte_je_mm()
}

/// Bildgröße in Punkten: Breite auf ganze Bytes aufgerundet, Höhe gerundet.
pub fn bildgroesse(breite_mm: f32, hoehe_mm: f32) -> (usize, usize) {
    let b = (mm_zu_punkt(breite_mm) / 8.0).ceil() as usize * 8;
    let h = mm_zu_punkt(hoehe_mm).round() as usize;
    (b.max(8), h.max(1))
}

struct Schriften {
    normal: FontRef<'static>,
    fett: FontRef<'static>,
}

/// Eingebaute Schriften (auch für Text in SVG-Grafiken, siehe [`crate::bild`])
pub(crate) const DEJAVU: &[u8] = include_bytes!("../assets/schriften/DejaVuSans.ttf");
pub(crate) const DEJAVU_FETT: &[u8] = include_bytes!("../assets/schriften/DejaVuSans-Bold.ttf");

fn schriften() -> &'static Schriften {
    static S: OnceLock<Schriften> = OnceLock::new();
    S.get_or_init(|| Schriften {
        normal: FontRef::try_from_slice(DEJAVU).expect("eingebaute Schrift DejaVu Sans"),
        fett: FontRef::try_from_slice(DEJAVU_FETT).expect("eingebaute Schrift DejaVu Sans Bold"),
    })
}

fn schrift(fett: bool) -> &'static FontRef<'static> {
    if fett {
        &schriften().fett
    } else {
        &schriften().normal
    }
}

/// Skalierung so, dass `groesse_pt` die Geviertgröße ist (wie bei PIL/üblichen Programmen).
fn skalierung(font: &FontRef<'static>, groesse_pt: f32) -> PxScale {
    let geviert_px = groesse_pt / 72.0 * dpi();
    let upem = font.units_per_em().unwrap_or(2048.0);
    PxScale::from(geviert_px * font.height_unscaled() / upem)
}

/// Breite einer Zeile in Punkten (mit Unterschneidung).
fn zeilenbreite(font: &FontRef<'static>, scale: PxScale, zeile: &str) -> f32 {
    let sf = font.as_scaled(scale);
    let mut breite = 0.0;
    let mut vorher = None;
    for c in zeile.chars() {
        let id = sf.glyph_id(c);
        if let Some(v) = vorher {
            breite += sf.kern(v, id);
        }
        breite += sf.h_advance(id);
        vorher = Some(id);
    }
    breite
}

/// Rechteck eines Objekts in mm: (x, y, Breite, Höhe).
pub fn umriss(objekt: &Objekt) -> (f32, f32, f32, f32) {
    let (x, y, b, h) = umriss_ungedreht(objekt);
    // um den Ankerpunkt (Position) im Uhrzeigersinn gedreht
    let (px, py) = objekt.position();
    match objekt.drehung() {
        90 => (px - (y + h - py), py + (x - px), h, b),
        180 => (2.0 * px - (x + b), 2.0 * py - (y + h), b, h),
        270 => (px + (y - py), py - (x + b - px), h, b),
        _ => (x, y, b, h),
    }
}

/// Umriss ohne Drehung (Text, Barcode, QR-Code werden um ihren Ankerpunkt gedreht gezeichnet)
pub fn umriss_ungedreht(objekt: &Objekt) -> (f32, f32, f32, f32) {
    match objekt {
        Objekt::Text(t) => text_umriss(t),
        Objekt::Rahmen(r) => (r.x_mm, r.y_mm, r.breite_mm, r.hoehe_mm),
        Objekt::Flaeche(f) => (f.x_mm, f.y_mm, f.breite_mm, f.hoehe_mm),
        Objekt::Barcode(b) => barcode_umriss(b),
        Objekt::QrCode(q) => match codes::qr(q) {
            Ok(c) => {
                let kante = c.kante_punkte() as f32 / punkte_je_mm();
                (q.x_mm, q.y_mm, kante, kante)
            }
            Err(_) => (q.x_mm, q.y_mm, q.groesse_mm, q.groesse_mm),
        },
        Objekt::Bild(b) => (b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm),
    }
}

/// Rohdaten eines Bild-Objekts: Datei (ohne offenen Platzhalter), sonst eingebettetes Bild.
pub fn bild_rohdaten(b: &BildObjekt) -> Result<bild::Rohdaten, String> {
    let datei = b.datei.trim();
    if let Some(daten) = bild::data_url_daten(datei) {
        return bild::rohdaten_eingebettet(daten);
    }
    if !datei.is_empty() && !datei.contains('{') {
        return bild::rohdaten_datei(datei);
    }
    if !b.daten.is_empty() {
        return bild::rohdaten_eingebettet(&b.daten);
    }
    Err(if datei.is_empty() { "kein Bild gewählt".into() } else { format!("Bild aus Spalte {datei}") })
}

/// Quelle eines Bild-Objekts als Graubild (gedreht), mindestens `ziel_px` groß (bei PDFs)
pub fn bildquelle(b: &BildObjekt, ziel_px: (f32, f32)) -> Result<bild::Graubild, String> {
    bild::graubild(&bild_rohdaten(b)?, b.seite, b.drehung, ziel_px)
}

/// Lässt sich das Bild lesen? Zeichnet PDFs nicht (schnell genug für den Seriendruck).
pub fn bild_pruefen(b: &BildObjekt) -> Result<(), String> {
    bild::pruefen(&bild_rohdaten(b)?, b.seite)
}

/// Originalgröße in mm, falls bekannt (PDF-Seite, gedreht wie angezeigt)
pub fn bild_originalgroesse(b: &BildObjekt) -> Option<(f32, f32)> {
    bild::originalgroesse(&bild_rohdaten(b).ok()?, b.seite, b.drehung)
}

/// Seitenzahl, falls die Quelle ein PDF ist
pub fn bild_pdf_seiten(b: &BildObjekt) -> Option<usize> {
    let r = bild_rohdaten(b).ok()?;
    bild::ist_pdf(&r.bytes).then(|| bild::pdf_seiten(&r).ok().map(|s| s.len())).flatten()
}

/// Seitenverhältnis Breite/Höhe der (gedrehten) Quelle
pub fn bild_seitenverhaeltnis(b: &BildObjekt) -> Option<f32> {
    bild::seitenverhaeltnis(&bild_rohdaten(b).ok()?, b.seite, b.drehung)
}

/// Abstand zwischen Strichen und Klartext
const KLARTEXT_ABSTAND_MM: f32 = 0.6;

/// Klartext unter dem Strichcode: 8 pt, bei schmalen Codes kleiner (mindestens 4 pt).
fn klartext_objekt(b: &BarcodeObjekt, s: &codes::Strichcode) -> TextObjekt {
    let breite = s.breite_punkte() as f32;
    let font = schrift(false);
    let bei_8 = zeilenbreite(font, skalierung(font, 8.0), &s.text);
    let groesse_pt = if bei_8 > breite { (8.0 * breite / bei_8).max(4.0) } else { 8.0 };
    TextObjekt {
        x_mm: b.x_mm + breite / punkte_je_mm() / 2.0,
        y_mm: b.y_mm + b.hoehe_mm + KLARTEXT_ABSTAND_MM,
        inhalt: s.text.clone(),
        groesse_pt,
        fett: false,
        ausrichtung: Ausrichtung::Mitte,
        ..TextObjekt::default()
    }
}

fn barcode_umriss(b: &BarcodeObjekt) -> (f32, f32, f32, f32) {
    match codes::strichcode(b) {
        Ok(s) => {
            let breite = s.breite_punkte() as f32 / punkte_je_mm();
            let mut hoehe = b.hoehe_mm;
            if b.klartext && !s.text.is_empty() {
                let (_, ty, _, th) = text_umriss(&klartext_objekt(b, &s));
                hoehe = ty + th - b.y_mm;
            }
            (b.x_mm, b.y_mm, breite, hoehe)
        }
        Err(_) => (b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm),
    }
}

/// Gesetzter Text: Zeilen und Schriftgröße nach Umbruch und Verkleinern.
#[derive(Clone, Debug, PartialEq)]
pub struct Satz {
    pub zeilen: Vec<String>,
    pub groesse_pt: f32,
    /// alles passt ins Feld (ohne Feld immer wahr)
    pub passt: bool,
    /// breiteste Zeile und Gesamthöhe in Punkten
    pub breite: f32,
    pub hoehe: f32,
}

/// Zeilen an Wortgrenzen auf `breite` Punkte umbrechen; zu lange Wörter zeichenweise.
fn umbrechen(font: &FontRef<'static>, scale: PxScale, text: &str, breite: f32) -> Vec<String> {
    let passt = |s: &str| zeilenbreite(font, scale, s) <= breite + 0.01;
    let mut zeilen = Vec::new();
    for absatz in text.split('\n') {
        let mut zeile = String::new();
        for wort in absatz.split(' ') {
            let kandidat = if zeile.is_empty() { wort.to_string() } else { format!("{zeile} {wort}") };
            if passt(&kandidat) {
                zeile = kandidat;
                continue;
            }
            if !zeile.is_empty() {
                zeilen.push(std::mem::take(&mut zeile));
            }
            // Wort allein: passt es nicht, zeichenweise trennen
            for c in wort.chars() {
                let mut neu = zeile.clone();
                neu.push(c);
                if !zeile.is_empty() && !passt(&neu) {
                    zeilen.push(std::mem::take(&mut zeile));
                    zeile.push(c);
                } else {
                    zeile = neu;
                }
            }
        }
        zeilen.push(zeile);
    }
    zeilen
}

fn zeilenmass(font: &FontRef<'static>, scale: PxScale, zeilen: &[String]) -> (f32, f32) {
    let sf = font.as_scaled(scale);
    let breite = zeilen.iter().map(|z| zeilenbreite(font, scale, z)).fold(0.0, f32::max);
    let zeilenhoehe = sf.ascent() - sf.descent() + sf.line_gap();
    let hoehe = zeilenhoehe * (zeilen.len().max(1) as f32 - 1.0) + sf.ascent() - sf.descent();
    (breite, hoehe)
}

/// Zeile mit „…“ so weit kürzen, dass sie in `breite` passt.
fn mit_auslassung(font: &FontRef<'static>, scale: PxScale, zeile: &str, breite: f32) -> String {
    let mut z: Vec<char> = zeile.trim_end().chars().collect();
    loop {
        let s: String = z.iter().collect::<String>() + "…";
        if z.is_empty() || zeilenbreite(font, scale, &s) <= breite + 0.01 {
            return s;
        }
        z.pop();
        while z.last() == Some(&' ') {
            z.pop();
        }
    }
}

/// Nicht passenden Text auf das Feld kürzen: so viele Zeilen wie in die Höhe passen, die
/// letzte sichtbare und jede zu breite Zeile enden mit „…“.
fn kuerzen(font: &FontRef<'static>, scale: PxScale, mut zeilen: Vec<String>, breite: f32, hoehe: Option<f32>) -> Vec<String> {
    let sf = font.as_scaled(scale);
    let erste = sf.ascent() - sf.descent();
    let weitere = erste + sf.line_gap();
    let platz = hoehe.map_or(zeilen.len(), |h| ((h + 0.5 - erste) / weitere).floor().max(0.0) as usize + 1);
    if zeilen.len() > platz {
        zeilen.truncate(platz);
        if let Some(letzte) = zeilen.pop() {
            zeilen.push(mit_auslassung(font, scale, &letzte, breite));
        }
    }
    for z in &mut zeilen {
        if zeilenbreite(font, scale, z) > breite + 0.5 {
            *z = mit_auslassung(font, scale, z, breite);
        }
    }
    zeilen
}

/// Text setzen: ohne Feld wie eingegeben; mit Feld je nach [`Anpassung`] umbrechen und
/// in Schritten von 0,5 pt bis zur Mindestgröße verkleinern.
pub fn text_satz(t: &TextObjekt) -> Satz {
    let font = schrift(t.fett);
    let feld_b = t.feld_breite_mm.filter(|b| *b > 0.0).map(mm_zu_punkt);
    let feld_h = t.feld_hoehe_mm.filter(|h| *h > 0.0).map(mm_zu_punkt);
    let mindest = t.min_groesse_pt.clamp(2.0, t.groesse_pt.max(2.0));
    let mut pt = t.groesse_pt.max(2.0);
    loop {
        let scale = skalierung(font, pt);
        let zeilen: Vec<String> = match feld_b {
            Some(b) if t.anpassen.umbrechen() => umbrechen(font, scale, &t.inhalt, b),
            _ => t.inhalt.split('\n').map(String::from).collect(),
        };
        let (breite, hoehe) = zeilenmass(font, scale, &zeilen);
        let passt = feld_b.is_none_or(|b| breite <= b + 0.5) && feld_h.is_none_or(|h| hoehe <= h + 0.5);
        if passt || !t.anpassen.verkleinern() || feld_b.is_none() || pt <= mindest {
            let zeilen = match feld_b {
                Some(b) if !passt && t.anpassen != Anpassung::Abschneiden => kuerzen(font, scale, zeilen, b, feld_h),
                _ => zeilen,
            };
            let (breite, hoehe) = zeilenmass(font, scale, &zeilen);
            return Satz { zeilen, groesse_pt: pt, passt, breite, hoehe };
        }
        pt = (pt - 0.5).max(mindest);
    }
}

fn text_umriss(t: &TextObjekt) -> (f32, f32, f32, f32) {
    let satz = text_satz(t);
    let b = satz.breite / punkte_je_mm();
    let h = satz.hoehe / punkte_je_mm();
    if let Some(fb) = t.feld_breite_mm.filter(|b| *b > 0.0) {
        return (t.x_mm, t.y_mm, fb, t.feld_hoehe_mm.filter(|h| *h > 0.0).unwrap_or(h));
    }
    let x = match t.ausrichtung {
        Ausrichtung::Links => t.x_mm,
        Ausrichtung::Mitte => t.x_mm - b / 2.0,
        Ausrichtung::Rechts => t.x_mm - b,
    };
    (x, t.y_mm, b, h)
}

/// Schwere einer Meldung zu einem Objekt
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stufe {
    Hinweis,
    Warnung,
    Fehler,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Meldung {
    pub stufe: Stufe,
    pub text: String,
}

fn meldung(stufe: Stufe, text: String) -> Meldung {
    Meldung { stufe, text }
}

fn anfang(s: &str) -> String {
    let erste: String = s.lines().next().unwrap_or("").chars().take(20).collect();
    if erste.chars().count() < s.chars().count() { format!("{erste}…") } else { erste }
}

/// Passt das Objekt in sein Feld, ist es lesbar? (für Editor und jede Zeile im Seriendruck)
pub fn pruefen(o: &Objekt) -> Vec<Meldung> {
    let mut m = Vec::new();
    match o {
        Objekt::Text(t) => {
            let satz = text_satz(t);
            let name = format!("Text „{}“", anfang(&t.inhalt));
            if !satz.passt {
                m.push(meldung(
                    Stufe::Warnung,
                    format!(
                        "{name} passt nicht ins Feld (auch mit {} pt) und wird {}",
                        zahl(satz.groesse_pt),
                        if t.anpassen == Anpassung::Abschneiden { "abgeschnitten" } else { "mit „…“ gekürzt" }
                    ),
                ));
            } else if satz.groesse_pt < t.groesse_pt {
                m.push(meldung(Stufe::Hinweis, format!("{name} auf {} pt verkleinert", zahl(satz.groesse_pt))));
            }
        }
        Objekt::Barcode(b) => {
            let name = if b.inhalt.trim().is_empty() {
                b.code.name().to_string()
            } else {
                format!("{} „{}“", b.code.name(), anfang(&b.inhalt))
            };
            match codes::strichcode(b) {
                Err(e) => m.push(meldung(Stufe::Fehler, format!("{name}: {e}"))),
                Ok(s) if s.breite_punkte() as f32 > mm_zu_punkt(b.breite_mm) + 0.5 => {
                    m.push(meldung(Stufe::Fehler, format!("{name} ist zu lang für {} mm Breite", zahl(b.breite_mm))))
                }
                Ok(s) if s.modul_punkte < 2 => {
                    m.push(meldung(Stufe::Warnung, format!("{name}: Striche nur 1 Punkt breit, schwer lesbar")))
                }
                Ok(_) => {}
            }
        }
        Objekt::QrCode(q) => match codes::qr(q) {
            Err(e) => m.push(meldung(Stufe::Fehler, format!("QR-Code: {e}"))),
            Ok(c) if c.kante_punkte() as f32 > mm_zu_punkt(q.groesse_mm) + 0.5 || c.modul_punkte < 2 => m.push(
                meldung(Stufe::Fehler, format!("QR-Code: zu viel Inhalt für {} mm", zahl(q.groesse_mm))),
            ),
            Ok(c) if c.modul_punkte < 3 => {
                m.push(meldung(Stufe::Warnung, "QR-Code: Module sehr klein, schwer lesbar".into()))
            }
            Ok(_) => {}
        },
        Objekt::Bild(b) => {
            let datei = b.datei.trim();
            match bild_pruefen(b) {
                Ok(_) => {}
                Err(e) if datei.contains('{') => m.push(meldung(Stufe::Hinweis, e)),
                Err(e) if datei.is_empty() => m.push(meldung(Stufe::Warnung, format!("Bild: {e}"))),
                Err(e) => m.push(meldung(Stufe::Fehler, e)),
            }
        }
        Objekt::Rahmen(_) | Objekt::Flaeche(_) => {}
    }
    m
}

/// Alle Meldungen eines Etiketts (ausgeblendete Objekte werden nicht gedruckt und nicht geprüft)
pub fn etikett_pruefen(e: &Etikett) -> Vec<Meldung> {
    e.objekte.iter().filter(|o| !o.ausgeblendet()).flat_map(pruefen).collect()
}

fn zahl(v: f32) -> String {
    format!("{}", (v * 10.0).round() / 10.0).replace('.', ",")
}

/// Oberstes Objekt an der Stelle (mm). Rahmen nur in der Nähe ihrer Linie (±1,5 mm),
/// damit man Objekte innerhalb eines Rahmens anklicken kann. Ausgeblendete und gesperrte
/// Objekte lässt der Klick durch (sie sind nur über die Objektliste wählbar).
pub fn objekt_an(etikett: &Etikett, x: f32, y: f32) -> Option<usize> {
    for (i, o) in etikett.objekte.iter().enumerate().rev() {
        if o.ausgeblendet() || o.gesperrt() {
            continue;
        }
        let (ox, oy, ob, oh) = umriss(o);
        let innen = x >= ox && x <= ox + ob && y >= oy && y <= oy + oh;
        let treffer = match o {
            Objekt::Rahmen(r) => {
                let toleranz = 1.5 + r.staerke_mm;
                let aussen = x >= ox - 1.5 && x <= ox + ob + 1.5 && y >= oy - 1.5 && y <= oy + oh + 1.5;
                let tief_innen = x > ox + toleranz
                    && x < ox + ob - toleranz
                    && y > oy + toleranz
                    && y < oy + oh - toleranz;
                aussen && !tief_innen
            }
            _ => innen,
        };
        if treffer {
            return Some(i);
        }
    }
    None
}

/// Zeichenfläche mit Strich- und Grauebene.
pub struct Leinwand {
    pub breite: usize,
    pub hoehe: usize,
    strich: Vec<f32>,
    grau: Vec<f32>,
}

/// Große Puffer werden wiederverwendet: Frisch angeforderter Speicher dieser Größe kostet beim
/// ersten Beschreiben viel Zeit (auf dem Handy rund 50 ms für 100 × 150 mm bei 300 dpi, also
/// mehr als das eigentliche Zeichnen). Je Faden bleiben höchstens [`VORRAT_ANZAHL`] Puffer liegen.
const VORRAT_AB: usize = 256 * 1024;
const VORRAT_ANZAHL: usize = 4;

thread_local! {
    static VORRAT: std::cell::RefCell<Vec<Vec<f32>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Mit Nullen gefüllter Puffer der Länge `n`, wenn möglich aus dem Vorrat
fn puffer(n: usize) -> Vec<f32> {
    if n < VORRAT_AB {
        return vec![0.0; n];
    }
    let alt = VORRAT.with(|v| {
        let mut v = v.borrow_mut();
        // den kleinsten, der reicht; sonst den größten (wächst dann einmal)
        let i = v.iter().enumerate().filter(|(_, p)| p.capacity() >= n).min_by_key(|(_, p)| p.capacity()).map(|(i, _)| i);
        let i = i.or_else(|| v.iter().enumerate().max_by_key(|(_, p)| p.capacity()).map(|(i, _)| i));
        i.map(|i| v.swap_remove(i))
    });
    match alt {
        Some(mut p) => {
            p.clear();
            p.resize(n, 0.0);
            p
        }
        None => vec![0.0; n],
    }
}

fn zurueckgeben(p: Vec<f32>) {
    if p.capacity() < VORRAT_AB {
        return;
    }
    VORRAT.with(|v| {
        let mut v = v.borrow_mut();
        if v.len() < VORRAT_ANZAHL {
            v.push(p);
        }
    });
}

/// `arbeit(zeilennummer, strich, grau)` für jede Zeile der beiden Ebenen (Länge je ein
/// Vielfaches von `breite`). Große Flächen werden in Blöcken auf mehrere Fäden verteilt; jede
/// Zeile wird genau einmal und unabhängig von den anderen bearbeitet, das Ergebnis ist also
/// dasselbe wie nacheinander. `breite_genutzt` schätzt die Arbeit je Zeile.
fn zeilenweise(strich: &mut [f32], grau: &mut [f32], breite: usize, breite_genutzt: usize, arbeit: impl Fn(usize, &mut [f32], &mut [f32]) + Sync) {
    const BLOCK: usize = 32;
    let zeilen = strich.len() / breite.max(1);
    let faeden = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    if faeden < 2 || zeilen * breite_genutzt < 100_000 {
        for (r, (s, g)) in strich.chunks_mut(breite).zip(grau.chunks_mut(breite)).enumerate() {
            arbeit(r, s, g);
        }
        return;
    }
    let bloecke: std::sync::Mutex<Vec<(usize, &mut [f32], &mut [f32])>> = std::sync::Mutex::new(
        strich.chunks_mut(breite * BLOCK).zip(grau.chunks_mut(breite * BLOCK)).enumerate().map(|(k, (s, g))| (k * BLOCK, s, g)).collect(),
    );
    std::thread::scope(|bereich| {
        for _ in 0..faeden {
            bereich.spawn(|| loop {
                let Some((r0, s, g)) = bloecke.lock().ok().and_then(|mut b| b.pop()) else { break };
                for (r, (sz, gz)) in s.chunks_mut(breite).zip(g.chunks_mut(breite)).enumerate() {
                    arbeit(r0 + r, sz, gz);
                }
            });
        }
    });
}

impl Drop for Leinwand {
    fn drop(&mut self) {
        zurueckgeben(std::mem::take(&mut self.strich));
        zurueckgeben(std::mem::take(&mut self.grau));
    }
}

impl Leinwand {
    pub fn neu(breite: usize, hoehe: usize) -> Self {
        Leinwand { breite, hoehe, strich: puffer(breite * hoehe), grau: puffer(breite * hoehe) }
    }

    fn objekt(&mut self, o: &Objekt) {
        match o {
            Objekt::Text(t) => self.text(t),
            Objekt::Rahmen(r) => self.rahmen(r),
            Objekt::Flaeche(f) => self.flaeche(f.x_mm, f.y_mm, f.breite_mm, f.hoehe_mm, f.grau_prozent),
            Objekt::Barcode(b) => self.barcode(b),
            Objekt::QrCode(q) => self.qr(q),
            Objekt::Bild(b) => self.bild(b),
        }
    }

    /// Objekt um `drehung` Grad (90, 180, 270) im Uhrzeigersinn um seinen Ankerpunkt gedreht
    /// zeichnen: erst gerade auf eine eigene kleine Leinwand, dann Punkt für Punkt gedreht
    /// übertragen (bei Vierteldrehungen verlustfrei, jeder Punkt trifft genau einen).
    fn gedreht(&mut self, o: &Objekt, drehung: u16) {
        // Rand für Überhänge (Schrift ragt mitunter etwas über den berechneten Umriss)
        const RAND_MM: f32 = 2.0;
        let (ux, uy, ub, uh) = umriss_ungedreht(o);
        let mut gerade = o.clone();
        gerade.drehung_setzen(0);
        gerade.verschieben(RAND_MM - ux, RAND_MM - uy);
        let sb = mm_zu_punkt(ub + 2.0 * RAND_MM).ceil().max(1.0) as usize;
        let sh = mm_zu_punkt(uh + 2.0 * RAND_MM).ceil().max(1.0) as usize;
        let mut klein = Leinwand::neu(sb, sh);
        klein.objekt(&gerade);
        let (ox, oy) = (mm_zu_punkt(ux - RAND_MM), mm_zu_punkt(uy - RAND_MM));
        let (px, py) = o.position();
        let (cx, cy) = (mm_zu_punkt(px), mm_zu_punkt(py));
        for j in 0..sh {
            for i in 0..sb {
                let k = j * sb + i;
                let (strich, grau) = (klein.strich[k], klein.grau[k]);
                if strich == 0.0 && grau == 0.0 {
                    continue;
                }
                // Punktmitte relativ zur Drehmitte, im Uhrzeigersinn gedreht (y zeigt nach unten)
                let (px, py) = (ox + i as f32 + 0.5 - cx, oy + j as f32 + 0.5 - cy);
                let (qx, qy) = match drehung {
                    90 => (-py, px),
                    180 => (-px, -py),
                    _ => (py, -px),
                };
                let (tx, ty) = ((cx + qx).floor(), (cy + qy).floor());
                if tx < 0.0 || ty < 0.0 || tx >= self.breite as f32 || ty >= self.hoehe as f32 {
                    continue;
                }
                let t = ty as usize * self.breite + tx as usize;
                self.strich[t] = self.strich[t].max(strich);
                self.grau[t] = self.grau[t].max(grau);
            }
        }
    }

    fn strich_max(&mut self, x: i32, y: i32, deckung: f32) {
        if x >= 0 && y >= 0 && (x as usize) < self.breite && (y as usize) < self.hoehe {
            let i = y as usize * self.breite + x as usize;
            if deckung > self.strich[i] {
                self.strich[i] = deckung;
            }
        }
    }

    /// Bereich in Punkten [x0, x1) × [y0, y1), auf die Leinwand beschnitten.
    fn bereich(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> (usize, usize, usize, usize) {
        let k = |v: f32, max: usize| (v.round().max(0.0) as usize).min(max);
        (k(x0, self.breite), k(y0, self.hoehe), k(x1, self.breite), k(y1, self.hoehe))
    }

    fn rahmen(&mut self, r: &RahmenObjekt) {
        let (x0, y0, x1, y1) = self.bereich(
            mm_zu_punkt(r.x_mm),
            mm_zu_punkt(r.y_mm),
            mm_zu_punkt(r.x_mm + r.breite_mm),
            mm_zu_punkt(r.y_mm + r.hoehe_mm),
        );
        let s = mm_zu_punkt(r.staerke_mm).round().max(1.0) as usize;
        for y in y0..y1 {
            for x in x0..x1 {
                if x < x0 + s || x + s >= x1 || y < y0 + s || y + s >= y1 {
                    self.strich[y * self.breite + x] = 1.0;
                }
            }
        }
    }

    /// Rechteck in ganzen Punkten [x0, x0+b) × [y0, y0+h) tiefschwarz (Strichebene).
    fn fuellen(&mut self, x0: i64, y0: i64, b: usize, h: usize) {
        let xa = x0.clamp(0, self.breite as i64) as usize;
        let xe = (x0 + b as i64).clamp(0, self.breite as i64) as usize;
        let ya = y0.clamp(0, self.hoehe as i64) as usize;
        let ye = (y0 + h as i64).clamp(0, self.hoehe as i64) as usize;
        for y in ya..ye {
            self.strich[y * self.breite + xa..y * self.breite + xe].fill(1.0);
        }
    }

    /// Durchgestrichenes Rechteck für Codes mit ungültigem Inhalt.
    fn platzhalter(&mut self, x_mm: f32, y_mm: f32, b_mm: f32, h_mm: f32) {
        self.rahmen(&RahmenObjekt { x_mm, y_mm, breite_mm: b_mm, hoehe_mm: h_mm, staerke_mm: 0.17, merkmale: Default::default() });
        let (x0, y0) = (mm_zu_punkt(x_mm), mm_zu_punkt(y_mm));
        let (b, h) = (mm_zu_punkt(b_mm), mm_zu_punkt(h_mm));
        let schritte = b.max(h).ceil() as usize;
        for i in 0..=schritte {
            let t = i as f32 / schritte.max(1) as f32;
            let x = (x0 + t * b).round() as i64;
            self.fuellen(x - 1, (y0 + t * h).round() as i64 - 1, 2, 2);
            self.fuellen(x - 1, (y0 + h - t * h).round() as i64 - 1, 2, 2);
        }
    }

    fn barcode(&mut self, b: &BarcodeObjekt) {
        let Ok(s) = codes::strichcode(b) else {
            return self.platzhalter(b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm);
        };
        let x0 = mm_zu_punkt(b.x_mm).round() as i64;
        let y0 = mm_zu_punkt(b.y_mm).round() as i64;
        let h = mm_zu_punkt(b.hoehe_mm).round().max(1.0) as usize;
        for (i, strich) in s.module.iter().enumerate() {
            if *strich {
                self.fuellen(x0 + (i * s.modul_punkte) as i64, y0, s.modul_punkte, h);
            }
        }
        if b.klartext && !s.text.is_empty() {
            self.text(&klartext_objekt(b, &s));
        }
    }

    fn bild(&mut self, b: &BildObjekt) {
        let (fb, fh) = (mm_zu_punkt(b.breite_mm), mm_zu_punkt(b.hoehe_mm));
        let Ok(g) = bildquelle(b, (fb, fh)) else {
            return self.platzhalter(b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm);
        };
        let (iw, ih) = (g.width() as f32, g.height() as f32);
        let (zb, zh, ox, oy) = if b.seitenverhaeltnis {
            let f = (fb / iw).min(fh / ih);
            (iw * f, ih * f, (fb - iw * f) / 2.0, (fh - ih * f) / 2.0)
        } else {
            (fb, fh, 0.0, 0.0)
        };
        let x0 = (mm_zu_punkt(b.x_mm) + ox).round() as i64;
        let y0 = (mm_zu_punkt(b.y_mm) + oy).round() as i64;
        let (sx, sy) = (iw / zb, ih / zh);
        // nur den Teil auf dem Etikett abtasten (Bilder dürfen weit über den Rand ragen)
        let (py_von, py_bis) = ((-y0).max(0), (zh.round() as i64).min(self.hoehe as i64 - y0));
        let (px_von, px_bis) = ((-x0).max(0), (zb.round() as i64).min(self.breite as i64 - x0));
        if py_bis <= py_von || px_bis <= px_von {
            return;
        }
        let darstellung = b.darstellung;
        // eine Zielzeile: `strich` und `grau` sind die Zeile der Leinwand
        let zeile = |py: i64, strich: &mut [f32], grau: &mut [f32]| {
            for px in px_von..px_bis {
                let x = (x0 + px) as usize;
                let hell = bild::helligkeit(&g, px as f32 * sx, py as f32 * sy, (px + 1) as f32 * sx, (py + 1) as f32 * sy);
                match darstellung {
                    Bilddarstellung::Strich if hell < 0.5 => strich[x] = 1.0,
                    Bilddarstellung::Graustufen if hell < 0.995 => grau[x] = schwaerzung_soll(1.0 - hell),
                    _ => {}
                }
            }
        };
        let breite = self.breite;
        let (ya, ye) = ((y0 + py_von) as usize * breite, (y0 + py_bis) as usize * breite);
        zeilenweise(&mut self.strich[ya..ye], &mut self.grau[ya..ye], breite, (px_bis - px_von) as usize, |r, s, gr| {
            zeile(py_von + r as i64, s, gr)
        });
    }

    fn qr(&mut self, q: &QrObjekt) {
        let Ok(c) = codes::qr(q) else {
            return self.platzhalter(q.x_mm, q.y_mm, q.groesse_mm, q.groesse_mm);
        };
        let x0 = mm_zu_punkt(q.x_mm).round() as i64;
        let y0 = mm_zu_punkt(q.y_mm).round() as i64;
        let m = c.modul_punkte;
        for y in 0..c.seite {
            for x in 0..c.seite {
                if c.dunkel(x, y) {
                    self.fuellen(x0 + (x * m) as i64, y0 + (y * m) as i64, m, m);
                }
            }
        }
    }

    fn flaeche(&mut self, x_mm: f32, y_mm: f32, b_mm: f32, h_mm: f32, grau_prozent: f32) {
        let soll = schwaerzung_soll(grau_prozent / 100.0);
        let (x0, y0, x1, y1) = self.bereich(
            mm_zu_punkt(x_mm),
            mm_zu_punkt(y_mm),
            mm_zu_punkt(x_mm + b_mm),
            mm_zu_punkt(y_mm + h_mm),
        );
        for y in y0..y1 {
            self.grau[y * self.breite + x0..y * self.breite + x1].fill(soll);
        }
    }

    fn text(&mut self, t: &TextObjekt) {
        let satz = text_satz(t);
        let font = schrift(t.fett);
        let scale = skalierung(font, satz.groesse_pt);
        let sf = font.as_scaled(scale);
        let zeilenhoehe = sf.ascent() - sf.descent() + sf.line_gap();
        let feld = t.feld_breite_mm.filter(|b| *b > 0.0).map(|b| {
            let x0 = mm_zu_punkt(t.x_mm);
            let y0 = mm_zu_punkt(t.y_mm);
            let h = t.feld_hoehe_mm.filter(|h| *h > 0.0).map(mm_zu_punkt).unwrap_or(f32::MAX / 4.0);
            (x0, y0, x0 + mm_zu_punkt(b), y0 + h)
        });
        let mut grundlinie = mm_zu_punkt(t.y_mm) + sf.ascent();
        for zeile in &satz.zeilen {
            let breite = zeilenbreite(font, scale, zeile);
            // Ankerpunkt: ohne Feld x selbst, mit Feld je nach Ausrichtung im Feld
            let anker = match feld {
                None => mm_zu_punkt(t.x_mm),
                Some((x0, _, x1, _)) => match t.ausrichtung {
                    Ausrichtung::Links => x0,
                    Ausrichtung::Mitte => (x0 + x1) / 2.0,
                    Ausrichtung::Rechts => x1,
                },
            };
            let mut x = anker
                - match t.ausrichtung {
                    Ausrichtung::Links => 0.0,
                    Ausrichtung::Mitte => breite / 2.0,
                    Ausrichtung::Rechts => breite,
                };
            let mut vorher = None;
            for c in zeile.chars() {
                let id = sf.glyph_id(c);
                if let Some(v) = vorher {
                    x += sf.kern(v, id);
                }
                let glyph = id.with_scale_and_position(scale, point(x, grundlinie));
                if let Some(umriss) = font.outline_glyph(glyph) {
                    let grenzen = umriss.px_bounds();
                    let (gx, gy) = (grenzen.min.x as i32, grenzen.min.y as i32);
                    umriss.draw(|px, py, deckung| {
                        let (ax, ay) = (gx + px as i32, gy + py as i32);
                        let innen = feld.is_none_or(|(x0, y0, x1, y1)| {
                            ax as f32 >= x0.floor() && (ax as f32) < x1.ceil() && ay as f32 >= y0.floor() && (ay as f32) < y1.ceil()
                        });
                        if innen {
                            self.strich_max(ax, ay, deckung);
                        }
                    });
                }
                x += sf.h_advance(id);
                vorher = Some(id);
            }
            grundlinie += zeilenhoehe;
        }
    }

    /// Zu 1-Bit rastern: Strich ab 0,5 schwarz, sonst Grau über Kennlinie und Punktraster.
    pub fn rastern(&self, kennlinie: &Kennlinie) -> Bild1Bit {
        // Tabelle Schwärzung → Deckung (4096 Stufen), damit nicht jedes Pixel interpoliert
        let tabelle: Vec<f32> =
            (0..4096).map(|i| kennlinie.deckung_fuer(i as f32 / 4095.0)).collect();
        let mut bild = Bild1Bit::weiss(self.breite, self.hoehe);
        for y in 0..self.hoehe {
            for x in 0..self.breite {
                let i = y * self.breite + x;
                let schwarz = if self.strich[i] >= 0.5 {
                    true
                } else if self.grau[i] > 0.0 {
                    let stufe = (self.grau[i].min(1.0) * 4095.0).round() as usize;
                    let deckung = if self.grau[i] >= 1.0 { 1.0 } else { tabelle[stufe] };
                    punktraster_schwarz(deckung, x, y)
                } else {
                    false
                };
                if schwarz {
                    bild.schwarz_setzen(x, y);
                }
            }
        }
        bild
    }
}

/// Alle sichtbaren Objekte in Reihenfolge auf eine Leinwand in Etikettengröße zeichnen.
pub fn zeichnen(etikett: &Etikett) -> Leinwand {
    let (b, h) = bildgroesse(etikett.breite_mm, etikett.hoehe_mm);
    // quer: Gestaltungsfläche gedreht, Breite für das 1-Bit-Bild auf volle Bytes
    let (b, h) = if etikett.lage.ist_hoch() { (b, h) } else { (h.div_ceil(8) * 8, b) };
    let mut l = Leinwand::neu(b, h);
    for o in etikett.objekte.iter().filter(|o| !o.ausgeblendet()) {
        match o.drehung() {
            0 => l.objekt(o),
            d => l.gedreht(o, d),
        }
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::etikett::FlaechenObjekt;

    #[test]
    fn ausgeblendet_nicht_gezeichnet_gesperrt_nicht_anklickbar() {
        let mut e = Etikett::leer(20.0, 20.0, 3.0);
        let flaeche = |x: f32| {
            Objekt::Flaeche(FlaechenObjekt {
                x_mm: x,
                y_mm: 0.0,
                breite_mm: 10.0,
                hoehe_mm: 10.0,
                grau_prozent: 100.0,
                merkmale: Default::default(),
            })
        };
        e.objekte.push(flaeche(0.0));
        e.objekte.push(flaeche(0.0));
        let schwarz = |e: &Etikett| {
            let b = zeichnen(e).rastern(Kennlinie::linear());
            (0..b.hoehe).flat_map(|y| (0..b.breite).map(move |x| (x, y))).filter(|&(x, y)| b.ist_schwarz(x, y)).count()
        };
        let voll = schwarz(&e);
        assert!(voll > 0);
        assert_eq!(objekt_an(&e, 5.0, 5.0), Some(1));
        // oberes gesperrt: Klick geht zum unteren durch, gezeichnet wird weiter
        e.objekte[1].merkmale_mut().gesperrt = true;
        assert_eq!(objekt_an(&e, 5.0, 5.0), Some(0));
        assert_eq!(schwarz(&e), voll);
        // unteres ausgeblendet: weder anklickbar noch gezeichnet (das obere deckt dieselbe Stelle)
        e.objekte[0].merkmale_mut().ausgeblendet = true;
        assert_eq!(objekt_an(&e, 5.0, 5.0), None);
        assert_eq!(schwarz(&e), voll);
        e.objekte[1].merkmale_mut().ausgeblendet = true;
        assert_eq!(schwarz(&e), 0);
        // gespeichert wird nur, was vom Normalfall abweicht
        let json = e.als_json();
        assert!(json.contains("\"ausgeblendet\": true") && !json.contains("\"name\""), "{json}");
        let mut zurueck = Etikett::aus_json(&json).unwrap();
        assert_eq!(zurueck, e);
        zurueck.objekte[0].merkmale_mut().ausgeblendet = false;
        assert_eq!(zurueck.als_json().matches("merkmale").count(), 1);
    }

    #[test]
    fn groessen_wie_python() {
        assert_eq!(bildgroesse(100.0, 150.0), (1184, 1772));
        assert_eq!(bildgroesse(58.0, 60.0), (688, 709));
    }

    #[test]
    fn graue_flaeche_wie_python() {
        // Fläche Grauwert 50 %: Anteil schwarzer Punkte = Deckung 0,472 (Punktraster linear)
        // Leinwand 128 × 64 Punkte
        let mut e = Etikett::leer(127.9 / punkte_je_mm(), 63.9 / punkte_je_mm(), 3.0);
        e.objekte.push(Objekt::Flaeche(FlaechenObjekt {
            x_mm: 0.0,
            y_mm: 0.0,
            breite_mm: 100.0,
            hoehe_mm: 100.0,
            grau_prozent: 50.0,
            merkmale: Default::default(),
        }));
        let bild = zeichnen(&e).rastern(Kennlinie::d530_pro());
        let schwarz = (0..bild.hoehe)
            .flat_map(|y| (0..bild.breite).map(move |x| (x, y)))
            .filter(|&(x, y)| bild.ist_schwarz(x, y))
            .count() as f32
            / (bild.breite * bild.hoehe) as f32;
        assert!((schwarz - 30.0 / 64.0).abs() < 0.02, "{schwarz}");
    }

    fn feldtext(inhalt: &str, anpassen: crate::etikett::Anpassung, b: f32, h: Option<f32>) -> TextObjekt {
        TextObjekt {
            inhalt: inhalt.into(),
            groesse_pt: 12.0,
            feld_breite_mm: Some(b),
            feld_hoehe_mm: h,
            anpassen,
            min_groesse_pt: 6.0,
            ..TextObjekt::default()
        }
    }

    #[test]
    fn langer_text_wird_umgebrochen_und_verkleinert() {
        use crate::etikett::Anpassung;
        let kurz = text_satz(&feldtext("Kurz", Anpassung::UmbrechenUndVerkleinern, 40.0, Some(10.0)));
        assert!(kurz.passt && kurz.groesse_pt == 12.0 && kurz.zeilen.len() == 1);

        let lang = "Sehr langer Produktname mit vielen Wörtern, der nie und nimmer in eine Zeile passt";
        let s = text_satz(&feldtext(lang, Anpassung::UmbrechenUndVerkleinern, 40.0, Some(12.0)));
        assert!(s.passt, "{s:?}");
        assert!(s.zeilen.len() > 1 && s.groesse_pt < 12.0);
        assert!(s.breite <= mm_zu_punkt(40.0) + 0.5 && s.hoehe <= mm_zu_punkt(12.0) + 0.5);

        let s = text_satz(&feldtext(lang, Anpassung::Verkleinern, 40.0, None));
        assert_eq!(s.zeilen.len(), 1);
        assert!(!s.passt && s.groesse_pt == 6.0, "{s:?}");

        let s = text_satz(&feldtext(lang, Anpassung::Abschneiden, 40.0, Some(8.0)));
        assert!(!s.passt && s.groesse_pt == 12.0);
        assert_eq!(pruefen(&Objekt::Text(feldtext(lang, Anpassung::Abschneiden, 40.0, Some(8.0))))[0].stufe, Stufe::Warnung);

        // zu wenig Platz: letzte sichtbare Zeile mit „…“, nichts über den Rand
        let s = text_satz(&feldtext(&lang.repeat(3), Anpassung::UmbrechenUndVerkleinern, 30.0, Some(6.0)));
        assert!(!s.passt && s.zeilen.last().unwrap().ends_with('…'), "{s:?}");
        assert!(s.hoehe <= mm_zu_punkt(6.0) + 0.5 && s.breite <= mm_zu_punkt(30.0) + 0.5, "{s:?}");

        // Wort länger als das Feld: zeichenweise getrennt, nichts über den Rand
        let s = text_satz(&feldtext("Donaudampfschifffahrtsgesellschaft", Anpassung::Umbrechen, 20.0, None));
        assert!(s.zeilen.len() > 1 && s.breite <= mm_zu_punkt(20.0) + 0.5, "{s:?}");
    }

    #[test]
    fn feldtext_bleibt_im_feld() {
        use crate::etikett::Anpassung;
        let mut e = Etikett::leer(60.0, 30.0, 3.0);
        let mut t = feldtext("Viel zu langer Text ohne Chance", Anpassung::Abschneiden, 20.0, Some(5.0));
        t.x_mm = 10.0;
        t.y_mm = 10.0;
        e.objekte.push(Objekt::Text(t));
        let bild = zeichnen(&e).rastern(Kennlinie::d530_pro());
        let (x0, y0) = (mm_zu_punkt(10.0).floor() as usize, mm_zu_punkt(10.0).floor() as usize);
        let (x1, y1) = (mm_zu_punkt(30.0).ceil() as usize, mm_zu_punkt(15.0).ceil() as usize);
        let mut innen = 0;
        for y in 0..bild.hoehe {
            for x in 0..bild.breite {
                if bild.ist_schwarz(x, y) {
                    assert!(x >= x0 && x < x1 && y >= y0 && y < y1, "Punkt außerhalb des Felds: {x},{y}");
                    innen += 1;
                }
            }
        }
        assert!(innen > 100);
    }

    #[test]
    fn bild_im_feld_mit_seitenverhaeltnis() {
        use crate::etikett::{BildObjekt, Bilddarstellung};
        // 200 × 100 Pixel, ganz schwarz → im Feld 20 × 20 mm nur 20 × 10 mm, mittig
        let roh = image::DynamicImage::ImageLuma8(image::GrayImage::new(200, 100));
        let mut png = std::io::Cursor::new(Vec::new());
        roh.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let (daten, ..) = crate::bild::einbetten(png.get_ref()).unwrap();
        let mut b = BildObjekt {
            x_mm: 5.0,
            y_mm: 5.0,
            breite_mm: 20.0,
            hoehe_mm: 20.0,
            daten,
            datei: String::new(),
            darstellung: Bilddarstellung::Strich,
            seitenverhaeltnis: true,
            seite: 0,
            drehung: 0,
            merkmale: Default::default(),
        };
        let mut e = Etikett::leer(30.0, 30.0, 3.0);
        e.objekte.push(Objekt::Bild(b.clone()));
        let bild = zeichnen(&e).rastern(Kennlinie::d530_pro());
        let schwarz: Vec<(usize, usize)> = (0..bild.hoehe)
            .flat_map(|y| (0..bild.breite).map(move |x| (x, y)))
            .filter(|&(x, y)| bild.ist_schwarz(x, y))
            .collect();
        let (ymin, ymax) = (schwarz.iter().map(|p| p.1).min().unwrap(), schwarz.iter().map(|p| p.1).max().unwrap());
        let (xmin, xmax) = (schwarz.iter().map(|p| p.0).min().unwrap(), schwarz.iter().map(|p| p.0).max().unwrap());
        let mm = |p: usize| p as f32 / punkte_je_mm();
        assert!((mm(xmin) - 5.0).abs() < 0.2 && (mm(xmax + 1) - 25.0).abs() < 0.2, "{xmin}..{xmax}");
        assert!((mm(ymin) - 10.0).abs() < 0.2 && (mm(ymax + 1) - 20.0).abs() < 0.2, "{ymin}..{ymax}");
        assert!(pruefen(&Objekt::Bild(b.clone())).is_empty());

        b.daten.clear();
        b.datei = "{Foto}".into();
        assert_eq!(pruefen(&Objekt::Bild(b.clone()))[0].stufe, Stufe::Hinweis);
        b.datei = "/gibt/es/nicht.png".into();
        assert_eq!(pruefen(&Objekt::Bild(b.clone()))[0].stufe, Stufe::Fehler);
        b.datei.clear();
        assert_eq!(pruefen(&Objekt::Bild(b))[0].stufe, Stufe::Warnung);
    }

    #[test]
    fn gedrehte_objekte() {
        use crate::etikett::{BarcodeObjekt, Codeart, Fehlerkorrektur, RahmenObjekt};
        let schwarze = |e: &Etikett| -> Vec<(usize, usize)> {
            let b = zeichnen(e).rastern(Kennlinie::d530_pro());
            (0..b.hoehe).flat_map(|y| (0..b.breite).map(move |x| (x, y))).filter(|&(x, y)| b.ist_schwarz(x, y)).collect()
        };
        // Ankerpunkte in der Mitte, damit jede Drehung auf dem Etikett bleibt
        let qr = Objekt::QrCode(QrObjekt::text(50.0, 55.0, "needalabel", 20.0, Fehlerkorrektur::M));
        let strich = Objekt::Barcode(BarcodeObjekt {
            x_mm: 50.0,
            y_mm: 55.0,
            inhalt: "LABEL123".into(),
            code: Codeart::Code128,
            breite_mm: 40.0,
            hoehe_mm: 10.0,
            klartext: false,
            drehung: 0,
            merkmale: Default::default(),
        });
        for o in [qr, strich] {
            let mut e = Etikett::leer(100.0, 110.0, 3.0);
            e.objekte.push(o.clone());
            let gerade = schwarze(&e).len();
            for d in [90, 180, 270] {
                let mut g = o.clone();
                g.drehung_setzen(d);
                e.objekte[0] = g.clone();
                assert_eq!(Etikett::aus_json(&e.als_json()).unwrap(), e, "Drehung geht beim Speichern verloren");
                let punkte = schwarze(&e);
                // Vierteldrehung verlustfrei: gleich viele schwarze Punkte, alle im gedrehten Umriss
                assert_eq!(punkte.len(), gerade, "{} {d}°", o.name());
                let (x, y, b, h) = umriss(&g);
                let mm = |p: usize| p as f32 / punkte_je_mm();
                assert!(punkte.iter().all(|&(px, py)| mm(px) >= x - 0.2
                    && mm(px + 1) <= x + b + 0.2
                    && mm(py) >= y - 0.2
                    && mm(py + 1) <= y + h + 0.2));
            }
        }
        // Text: 90° um den Ankerpunkt – Breite und Höhe getauscht, die Schrift läuft vom Anker
        // nach unten, längerer Text wächst nur nach unten; viermal gedreht ist wie vorher
        let t = Objekt::Text(TextObjekt { x_mm: 30.0, y_mm: 10.0, inhalt: "Hallo".into(), groesse_pt: 20.0, ..TextObjekt::default() });
        let (x, y, b, h) = umriss(&t);
        let mut g = t.clone();
        g.drehen(true);
        let (x2, y2, b2, h2) = umriss(&g);
        assert_eq!((b2, h2), (h, b));
        assert!((x2 + b2 - (30.0 - (y - 10.0))).abs() < 0.001 && (y2 - (10.0 + (x - 30.0))).abs() < 0.001);
        if let Objekt::Text(t) = &mut g {
            t.inhalt = "Hallo Welt".into();
        }
        let (x3, y3, _, h3) = umriss(&g);
        assert!((x3 - x2).abs() < 0.001 && (y3 - y2).abs() < 0.001 && h3 > h2);
        if let Objekt::Text(t) = &mut g {
            t.inhalt = "Hallo".into();
        }
        let mut e = Etikett::leer(60.0, 60.0, 3.0);
        e.objekte.push(g.clone());
        assert!(!schwarze(&e).is_empty());
        for _ in 0..3 {
            g.drehen(true);
        }
        assert_eq!(g, t);
        // Rahmen tauscht Breite und Höhe um die Mitte
        let mut r = Objekt::Rahmen(RahmenObjekt { x_mm: 10.0, y_mm: 10.0, breite_mm: 40.0, hoehe_mm: 20.0, staerke_mm: 0.5, merkmale: Default::default() });
        r.drehen(false);
        assert_eq!(umriss(&r), (20.0, 0.0, 20.0, 40.0));
    }

    #[test]
    fn pdf_ragt_ueber_den_rand() {
        use crate::etikett::BildObjekt;
        // A4-Seite, schwarzes Feld 20 × 20 mm oben links (in pt von unten gemessen)
        let mm = 72.0 / 25.4;
        let pdf = crate::bild::tests::test_pdf(210.0 * mm, 297.0 * mm, (10.0 * mm, 267.0 * mm, 20.0 * mm, 20.0 * mm), 1);
        let (daten, _) = crate::bild::pdf_einbetten(&pdf).unwrap();
        // Originalgröße, um 5 mm nach links oben verschoben: Feld liegt bei 5..25 mm
        let b = BildObjekt { daten, ..BildObjekt::neu(-5.0, -5.0, 210.0, 297.0) };
        let (ob, oh) = bild_originalgroesse(&b).unwrap();
        assert!((ob - 210.0).abs() < 0.01 && (oh - 297.0).abs() < 0.01, "{ob} × {oh}");
        let mut e = Etikett::leer(50.0, 40.0, 3.0);
        e.objekte.push(Objekt::Bild(b));
        assert!(etikett_pruefen(&e).is_empty());
        let bild = zeichnen(&e).rastern(Kennlinie::d530_pro());
        let p = |v: f32| (v * punkte_je_mm()) as usize;
        assert!(bild.ist_schwarz(p(15.0), p(15.0)));
        assert!(!bild.ist_schwarz(p(3.0), p(15.0)) && !bild.ist_schwarz(p(27.0), p(15.0)));
        assert!(!bild.ist_schwarz(p(15.0), p(3.0)) && !bild.ist_schwarz(p(15.0), p(27.0)));
    }

    #[test]
    fn klick_waehlt_text_im_rahmen() {
        let e = Etikett::beispiel();
        // Mitte des Etiketts liegt im Rahmen, aber weit weg von seiner Linie → kein Rahmen
        assert_ne!(objekt_an(&e, 50.0, 100.0), Some(0));
        // auf der Rahmenlinie → Rahmen
        assert_eq!(objekt_an(&e, 2.2, 100.0), Some(0));
        // Überschrift (zentriert um x = 50, y ab 8 mm)
        assert_eq!(objekt_an(&e, 50.0, 11.0), Some(1));
    }
}
