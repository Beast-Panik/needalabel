//! needalabel – Oberfläche (Slint) über dem Druckkern.

// Unter Windows ohne zusätzliches Konsolenfenster starten
#![cfg_attr(windows, windows_subsystem = "windows")]

slint::include_modules!();

mod symbole;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use needalabel_kern::anschluss::{self, Anschlussart};
use needalabel_kern::dienst::{Befehl, Druckerdaten, Druckerdienst, Meldung, Serienteil, Stufe};
use needalabel_kern::etikett::{
    Anpassung, Ausrichtung, BarcodeObjekt, BildObjekt, Bilddarstellung, Codeart, Etikett, Fehlerkorrektur,
    FlaechenObjekt, Lage, Objekt, QrObjekt, RahmenObjekt, TextObjekt,
};
use needalabel_kern::profil::{Einstellungen, Etikettenart, Etikettformat, Modell};
use needalabel_kern::rollen;
use needalabel_kern::qrdaten::{self, Feldart};
use needalabel_kern::serie::{self, Datensatz};
use needalabel_kern::tabelle::{self, Tabelle};
use needalabel_kern::{bild, clabel, codes, testetikett, zeichnen};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

/// Eintrag in der Liste „Vorlagen und Formate“
enum Vorlage {
    /// eingebautes Etikettformat: ändert nur Größe und Lücke
    Format { breite_mm: f32, hoehe_mm: f32, luecke_mm: f32 },
    /// eigene Vorlage: komplettes Etikett mit Objekten
    Eigene { name: String, pfad: PathBuf, etikett: Etikett },
}

impl Vorlage {
    fn anzeige(&self) -> String {
        match self {
            // Bandetiketten (ohne Lücke, höchstens 12 mm breit): Band × Länge
            Vorlage::Format { breite_mm, hoehe_mm, luecke_mm } if *luecke_mm == 0.0 && *breite_mm <= 12.0 => {
                format!("Band {} mm · {} mm lang", kurz(*breite_mm), kurz(*hoehe_mm))
            }
            Vorlage::Format { breite_mm, hoehe_mm, .. } => {
                format!("Format {} × {} mm", kurz(*breite_mm), kurz(*hoehe_mm))
            }
            Vorlage::Eigene { name, etikett, .. } => {
                format!("Vorlage „{name}“ · {} × {} mm", kurz(etikett.breite_mm), kurz(etikett.hoehe_mm))
            }
        }
    }
}

struct Zustand {
    etikett: Etikett,
    /// Datei des Etiketts (nach Öffnen oder Speichern)
    datei: Option<PathBuf>,
    /// Stand beim letzten Öffnen oder Speichern – weicht das Etikett ab, ist es geändert
    gespeichert: Etikett,
    auswahl: Option<usize>,
    /// beim Ziehen: Startposition und Abstand der linken oberen Umrissecke davon
    zieh_start: Option<(f32, f32, f32, f32)>,
    einstellungen: Einstellungen,
    vorlagen: Vec<Vorlage>,
    /// CUPS-Warteschlangen in der Reihenfolge der Auswahlliste
    cups: Vec<String>,
    /// USB-Gerätepfade in der Reihenfolge der Auswahlliste
    usb: Vec<String>,
    dienst: Druckerdienst,
    /// im Bildschirmfoto-Modus nichts auf die Platte schreiben
    schreiben: bool,
    /// eingelesene Tabelle für den Seriendruck
    serie: Option<Serie>,
    /// Datensatz, der statt der Beispielwerte in der Vorschau steht (nur im Reiter „Seriendruck“)
    vorschau_zeile: Option<usize>,
    /// Abbruch des laufenden Seriendrucks
    abbruch: Arc<AtomicBool>,
    /// zuletzt in einem Dialog benutzter Ordner
    letzter_ordner: Option<PathBuf>,
    /// zuletzt erstellte Excel-Vorlage
    letzte_vorlage: Option<PathBuf>,
    /// Etikett geändert: Datensätze beim nächsten Takt neu füllen (große Tabellen brauchen etwas)
    serie_veraltet: bool,
    /// kopiertes oder ausgeschnittenes Objekt
    ablage: Option<Objekt>,
    /// Stelle des letzten Rechtsklicks (mm), für „hier einfügen“
    kontext_pos: Option<(f32, f32)>,
    /// laufendes Ziehen an einem Anfasser
    griff: Option<Griffzug>,
    /// Daten des gehaltenen Druckers (Gerät, Akku, Rolle)
    druckerdaten: Option<Druckerdaten>,
    /// Barcode der zuletzt erkannten Rolle: ihr Format wird nur einmal übernommen
    rolle_gesehen: Option<String>,
    /// in dieser Sitzung schon in der NIIMBOT-Cloud nachgeschlagene Rollen (je Rolle nur einmal)
    cloud_gefragt: std::collections::HashSet<String>,
    /// Rolle, deren Maße gerade in der Cloud nachgeschlagen werden
    cloud_laeuft: Option<String>,
}

thread_local! {
    /// Zustand für Meldungen des Druckerdienstes (sie kommen über die Ereignisschleife)
    static ZUSTAND: RefCell<std::rc::Weak<RefCell<Zustand>>> = const { RefCell::new(std::rc::Weak::new()) };
}

/// Größenänderung an einem Anfasser: Ausgangslage, damit jede Bewegung vom Anfang aus rechnet
struct Griffzug {
    /// 0 oben links, dann im Uhrzeigersinn bis 7 links
    nr: i32,
    index: usize,
    start: (f32, f32),
    /// Rechteck des Objekts zu Beginn (x, y, b, h)
    rahmen: (f32, f32, f32, f32),
    objekt: Objekt,
}

struct Serie {
    tabelle: Tabelle,
    /// Beispielzeile der Vorlage (wird unverändert nicht gedruckt)
    beispiel: HashMap<String, String>,
    saetze: Vec<Datensatz>,
    gewaehlt: Vec<bool>,
}

const REITER_SERIE: i32 = 3;

fn zahl(s: &str) -> Option<f32> {
    s.trim().replace(',', ".").parse().ok()
}

fn mm_text(v: f32) -> SharedString {
    format!("{v:.1}").replace('.', ",").into()
}

/// 58 → „58“, 1.5 → „1,5“
fn kurz(v: f32) -> String {
    format!("{}", (v * 10.0).round() / 10.0).replace('.', ",")
}

fn beschreibung(o: &Objekt) -> String {
    match o {
        Objekt::Text(t) => {
            let erste: String = t.inhalt.lines().next().unwrap_or("").chars().take(24).collect();
            format!("Text „{erste}“")
        }
        Objekt::Rahmen(r) => format!("Rahmen {} × {} mm", r.breite_mm, r.hoehe_mm),
        Objekt::Flaeche(f) => format!("Graufläche {} %", f.grau_prozent.round()),
        Objekt::Barcode(b) => {
            let kurz: String = b.inhalt.chars().take(20).collect();
            format!("{} „{kurz}“", b.code.name())
        }
        Objekt::QrCode(q) => {
            let t = qrdaten::typ(&q.typ).unwrap_or(&qrdaten::TYPEN[0]);
            let kurz = q.felder.get(t.kurz).filter(|w| !w.trim().is_empty()).unwrap_or(&q.inhalt);
            let erste: String = kurz.lines().next().unwrap_or("").chars().take(24).collect();
            if t.schluessel == "text" {
                format!("QR-Code „{erste}“")
            } else {
                format!("QR {} „{erste}“", t.titel)
            }
        }
        Objekt::Bild(b) => {
            let datei = b.datei.trim();
            if datei.is_empty() && ist_pdf_bild(b) {
                format!("PDF {} × {} mm", kurz(b.breite_mm), kurz(b.hoehe_mm))
            } else if datei.is_empty() {
                format!("Bild {} × {} mm", kurz(b.breite_mm), kurz(b.hoehe_mm))
            } else {
                let name = std::path::Path::new(datei).file_name().and_then(|n| n.to_str()).unwrap_or(datei);
                format!("Bild „{}“", name.chars().take(24).collect::<String>())
            }
        }
    }
}

/// Eingabemaske des QR-Inhaltstyps aus dem Objekt füllen (neues Modell, also nur bei
/// Auswahl oder Typwechsel – nicht beim Tippen, sonst springt die Schreibmarke).
fn qr_maske_setzen(ui: &Hauptfenster, q: &QrObjekt) {
    let t = qrdaten::typ(&q.typ).unwrap_or(&qrdaten::TYPEN[0]);
    let felder: Vec<QrFeld> = t
        .felder
        .iter()
        .map(|f| {
            let wert = q
                .felder
                .get(f.schluessel)
                .cloned()
                .or_else(|| (t.schluessel == "text").then(|| q.inhalt.clone()))
                .unwrap_or_else(|| f.standard.to_string());
            let tabellenwert = serie::hat_platzhalter(&wert)
                || match f.art {
                    Feldart::Auswahl(liste) => !liste.iter().any(|(_, w)| *w == wert),
                    Feldart::Haken => !["", "0", "1"].contains(&wert.as_str()),
                    _ => false,
                };
            let (art, auswahl, auswahl_index) = match f.art {
                _ if tabellenwert && f.art != Feldart::Mehrzeilig => (6, Vec::new(), 0),
                Feldart::Zeile => (0, Vec::new(), 0),
                Feldart::Mehrzeilig => (1, Vec::new(), 0),
                Feldart::Passwort => (2, Vec::new(), 0),
                Feldart::Auswahl(liste) => (
                    3,
                    liste.iter().map(|(anzeige, _)| SharedString::from(*anzeige)).collect(),
                    liste.iter().position(|(_, w)| *w == wert).unwrap_or(0) as i32,
                ),
                Feldart::Haken => (4, Vec::new(), 0),
                Feldart::Zeitpunkt => (5, Vec::new(), 0),
            };
            QrFeld {
                beschriftung: f.beschriftung.into(),
                art,
                wert: wert.into(),
                platzhalter: f.platzhalter.into(),
                auswahl: ModelRc::new(VecModel::from(auswahl)),
                auswahl_index,
            }
        })
        .collect();
    ui.set_qr_felder(ModelRc::new(VecModel::from(felder)));
    ui.set_qr_typ_index(qrdaten::typ_index(&q.typ) as i32);
    ui.set_qr_typ_hinweis(t.hinweis.into());
    ui.set_qr_fk_fest(t.fehlerkorrektur.is_some());
}

/// Gewähltes QR-Objekt (veränderlich)
fn gewaehltes_qr(z: &mut Zustand) -> Option<&mut QrObjekt> {
    match z.auswahl.and_then(|i| z.etikett.objekte.get_mut(i)) {
        Some(Objekt::QrCode(q)) => Some(q),
        _ => None,
    }
}

/// Hinweis zum gewählten Objekt: Maße und Lesbarkeit der Codes, Passen des Textes, Bildquelle.
/// Gemessen wird am gezeigten Etikett (Platzhalter mit Beispielwerten bzw. Datensatz).
fn hinweis_setzen(ui: &Hauptfenster, z: &Zustand) {
    let Some(i) = z.auswahl else { return ui.set_feld_hinweis("".into()) };
    let gezeigt = anzeige(ui, z);
    let (Some(roh), Some(o)) = (z.etikett.objekte.get(i), gezeigt.objekte.get(i)) else { return };
    let mut zeilen: Vec<String> = match o {
        Objekt::Barcode(b) => vec![codes::barcode_hinweis(b)],
        Objekt::QrCode(q) => vec![codes::qr_hinweis(q)],
        _ => Vec::new(),
    };
    if matches!(o, Objekt::Text(_) | Objekt::Bild(_)) {
        // „Bild aus Spalte …“ steht schon in der Bildquelle
        let bild = matches!(o, Objekt::Bild(_));
        for m in zeichnen::pruefen(o).into_iter().filter(|m| !(bild && m.stufe == zeichnen::Stufe::Hinweis)) {
            let zeichen = match m.stufe {
                zeichnen::Stufe::Hinweis => "ℹ",
                _ => "⚠",
            };
            zeilen.push(format!("{zeichen} {}", m.text));
        }
    }
    let spalten = serie::spalten(&Etikett { objekte: vec![roh.clone()], ..Etikett::leer(0.0, 0.0, 0.0) });
    if !spalten.is_empty() && !matches!(o, Objekt::Bild(_)) {
        let namen: Vec<String> = spalten.iter().map(|c| format!("„{}“", c.name)).collect();
        let beispiele: Vec<String> = z.etikett.beispielwerte.keys().map(|k| serie::schluessel(k)).collect();
        let mit_beispiel = spalten.iter().all(|c| beispiele.contains(&serie::schluessel(&c.name)));
        zeilen.push(format!(
            "Aus Tabellenspalte {}{}",
            namen.join(", "),
            if mit_beispiel { " – die Vorschau zeigt den Beispielwert" } else { "" }
        ));
        if let Objekt::Text(t) = roh {
            if t.feld_breite_mm.is_none() {
                zeilen.push("⚠ Ohne feste Feldgröße kann ein langer Tabellenwert über den Rand laufen.".into());
            }
        }
    }
    ui.set_feld_hinweis(zeilen.join("\n").into());
}

/// Gehört der Hauptwert des Objekts schon zur Tabelle? (sperrt „Aus Tabelle füllen“)
fn aus_tabelle(o: &Objekt) -> bool {
    match o {
        Objekt::QrCode(_) => {
            let mut k = o.clone();
            serie::stellen(&mut k).iter().all(|s| serie::ganz_platzhalter(s.wert))
        }
        _ => serie::stellen(&mut o.clone()).first().is_none_or(|s| serie::hat_platzhalter(s.wert)),
    }
}

/// Was auf der Arbeitsfläche steht: im Reiter „Seriendruck“ der gewählte Datensatz, sonst das
/// Etikett mit den Beispielwerten der Tabellenspalten.
fn anzeige(ui: &Hauptfenster, z: &Zustand) -> Etikett {
    if ui.get_reiter() == REITER_SERIE {
        if let Some(d) = z.vorschau_zeile.and_then(|i| z.serie.as_ref()?.saetze.get(i)) {
            if d.gefuellt.etikett.objekte.len() == z.etikett.objekte.len() {
                return d.gefuellt.etikett.clone();
            }
        }
    }
    serie::mit_beispielen(&z.etikett)
}

fn vorschau_setzen(ui: &Hauptfenster, z: &Zustand) {
    let gezeigt = anzeige(ui, z);
    let bild = needalabel_kern::vorschaubild(&gezeigt, z.einstellungen.profil.modell);
    let mut puffer = SharedPixelBuffer::<Rgba8Pixel>::new(bild.breite as u32, bild.hoehe as u32);
    puffer.make_mut_bytes().copy_from_slice(&bild.als_rgba());
    ui.set_vorschau(Image::from_rgba8(puffer));
    ui.set_bild_breite_mm(bild.breite as f32 / zeichnen::punkte_je_mm());
    ui.set_bild_hoehe_mm(bild.hoehe as f32 / zeichnen::punkte_je_mm());
    let (ab, ah) = z.etikett.ansicht_mm();
    ui.set_etikett_breite_mm(ab);
    ui.set_etikett_hoehe_mm(ah);
    rasterlinien_setzen(ui, z);
    ui.set_lage(match z.etikett.lage {
        Lage::Hoch => 0,
        Lage::Quer => 1,
        Lage::QuerGegen => 2,
    });
    // Was der Drucker quer nicht erreicht (NIIMBOT B1: 48-mm-Druckkopf, P-touch: mittlerer
    // Streifen des Bands), rötlich markieren; bei Bändern den Vorschub an beiden Enden grau
    let p = &z.einstellungen.profil;
    let band = p.modell.ist_band();
    let druckbar = p.modell.druckbar_mm(z.etikett.breite_mm);
    let rand = druckbar.map_or(0.0, |k| ((z.etikett.breite_mm - k) / 2.0).max(0.0));
    ui.set_rand_mm(if rand > 0.05 { rand } else { 0.0 });
    ui.set_rand_quer(!z.etikett.lage.ist_hoch());
    let vorschub = if band { p.band.rand_mm.max(needalabel_kern::ptouch::MIN_RAND_MM) } else { 0.0 };
    ui.set_rand_vorschub_mm(vorschub);
    let mut text = if band {
        format!("Band {} mm · {} mm lang", kurz(z.etikett.breite_mm), kurz(z.etikett.hoehe_mm))
    } else {
        format!("Etikett {} × {} mm", kurz(z.etikett.breite_mm), kurz(z.etikett.hoehe_mm))
    };
    match (band, z.etikett.lage.ist_hoch()) {
        (false, false) => text += " · um 90° gedreht gestaltet",
        (true, true) => text += " · hochkant gestaltet",
        _ => {}
    }
    if let (Some(k), true) = (druckbar, rand > 0.05) {
        text += &format!(" · druckbar {} mm breit", kurz(k));
    }
    if vorschub > 0.0 {
        text += &format!(" · Rand {} mm", kurz(vorschub));
    }
    ui.set_format_text(text.into());
    auswahl_umriss(ui, z, &gezeigt);
}

fn auswahl_setzen(ui: &Hauptfenster, z: &Zustand) {
    auswahl_umriss(ui, z, &anzeige(ui, z));
}

/// Markierung der Auswahl; gemessen am gezeigten (gefüllten) Etikett.
/// Blasses Bild des gewählten Bild-Objekts für den Teil außerhalb des Etiketts
fn ueberstand_setzen(ui: &Hauptfenster, o: Option<&Objekt>) {
    thread_local! {
        static LETZTES: RefCell<Option<(String, Image)>> = const { RefCell::new(None) };
    }
    let Some(Objekt::Bild(b)) = o else { return ui.set_ueberstand_zeigen(false) };
    let Ok(r) = zeichnen::bild_rohdaten(b) else { return ui.set_ueberstand_zeigen(false) };
    let schluessel = format!("{}:{}:{}", r.schluessel, b.seite, b.drehung);
    let gemerkt = LETZTES.with(|l| l.borrow().as_ref().filter(|(k, _)| *k == schluessel).map(|(_, i)| i.clone()));
    let bild = gemerkt.or_else(|| {
        let g = bild::graubild(&r, b.seite, b.drehung, (900.0, 900.0)).ok()?;
        let klein = bild::verkleinert(&g, 1000);
        let mut puffer = SharedPixelBuffer::<Rgba8Pixel>::new(klein.width(), klein.height());
        let (paare, _) = klein.as_raw().as_chunks::<2>();
        for (ziel, &[l, a]) in puffer.make_mut_slice().iter_mut().zip(paare) {
            *ziel = Rgba8Pixel { r: l, g: l, b: l, a };
        }
        let bild = Image::from_rgba8(puffer);
        LETZTES.with(|l| *l.borrow_mut() = Some((schluessel, bild.clone())));
        Some(bild)
    });
    match bild {
        Some(i) => {
            ui.set_ueberstand_bild(i);
            ui.set_ueberstand_zeigen(true);
        }
        None => ui.set_ueberstand_zeigen(false),
    }
}

/// Objekt unter dem Zeiger. Außerhalb des Etiketts nur das gewählte – dort ist nur sein
/// Überstand zu sehen, alles andere wäre ein unsichtbarer Treffer.
fn objekt_unter(z: &Zustand, gezeigt: &Etikett, x: f32, y: f32) -> Option<usize> {
    let (w, h) = z.etikett.ansicht_mm();
    if (0.0..=w).contains(&x) && (0.0..=h).contains(&y) {
        return zeichnen::objekt_an(gezeigt, x, y);
    }
    z.auswahl.filter(|&i| {
        gezeigt.objekte.get(i).filter(|o| !o.gesperrt() && !o.ausgeblendet()).is_some_and(|o| {
            let (ox, oy, ob, oh) = zeichnen::umriss(o);
            x >= ox && x <= ox + ob && y >= oy && y <= oy + oh
        })
    })
}

fn auswahl_umriss(ui: &Hauptfenster, z: &Zustand, gezeigt: &Etikett) {
    ueberstand_setzen(ui, z.auswahl.and_then(|i| gezeigt.objekte.get(i)).filter(|o| !o.ausgeblendet()));
    match z.auswahl.and_then(|i| gezeigt.objekte.get(i)) {
        Some(o) => {
            let (x, y, b, h) = zeichnen::umriss(o);
            ui.set_hat_auswahl(true);
            ui.set_auswahl_x(x);
            ui.set_auswahl_y(y);
            ui.set_auswahl_b(b);
            ui.set_auswahl_h(h);
            ui.set_auswahl_art(o.name().into());
            ui.set_auswahl_gesperrt(o.gesperrt());
            ui.set_auswahl_ausgeblendet(o.ausgeblendet());
        }
        None => {
            ui.set_hat_auswahl(false);
            ui.set_auswahl_art("".into());
            ui.set_auswahl_gesperrt(false);
            ui.set_auswahl_ausgeblendet(false);
        }
    }
    ui.set_auswahl_index(z.auswahl.map(|i| i as i32).unwrap_or(-1));
}

/// Name in der Objektliste: der eigene, sonst nach Art und Inhalt
fn listenname(o: &Objekt) -> String {
    let eigen = o.merkmale().name.trim();
    if eigen.is_empty() { beschreibung(o) } else { eigen.to_string() }
}

/// Objektliste von vorn nach hinten (das zuletzt gezeichnete Objekt steht oben)
fn liste_setzen(ui: &Hauptfenster, z: &Zustand) {
    let eintraege: Vec<ObjektEintrag> = z
        .etikett
        .objekte
        .iter()
        .enumerate()
        .rev()
        .map(|(i, o)| ObjektEintrag {
            index: i as i32,
            name: listenname(o).into(),
            ausgeblendet: o.ausgeblendet(),
            gesperrt: o.gesperrt(),
        })
        .collect();
    ui.set_objekte(ModelRc::new(VecModel::from(eintraege)));
}

/// X und Y in den Eigenschaften: Ankerpunkt des Objekts (bei Text, Barcode, QR-Code auch der Drehpunkt)
fn lage_felder_setzen(ui: &Hauptfenster, z: &Zustand) {
    let Some(o) = z.auswahl.and_then(|i| z.etikett.objekte.get(i)) else { return };
    let (x, y) = o.position();
    ui.set_feld_x(mm_text(x));
    ui.set_feld_y(mm_text(y));
}

fn felder_setzen(ui: &Hauptfenster, z: &Zustand) {
    let Some(o) = z.auswahl.and_then(|i| z.etikett.objekte.get(i)) else { return };
    lage_felder_setzen(ui, z);
    ui.set_feld_drehung(drehung_text(o).unwrap_or_default().into());
    ui.set_feld_aus_tabelle(aus_tabelle(o));
    match o {
        Objekt::Text(t) => {
            ui.set_feld_text(t.inhalt.clone().into());
            ui.set_feld_groesse(mm_text(t.groesse_pt));
            ui.set_feld_kasten(t.feld_breite_mm.is_some());
            ui.set_feld_b(t.feld_breite_mm.map(mm_text).unwrap_or_default());
            ui.set_feld_h(t.feld_hoehe_mm.map(mm_text).unwrap_or_default());
            ui.set_feld_anpassen(t.anpassen.index() as i32);
            ui.set_feld_min(mm_text(t.min_groesse_pt));
            ui.set_feld_fett(t.fett);
            ui.set_feld_ausrichtung(match t.ausrichtung {
                Ausrichtung::Links => 0,
                Ausrichtung::Mitte => 1,
                Ausrichtung::Rechts => 2,
            });
        }
        Objekt::Rahmen(r) => {
            ui.set_feld_b(mm_text(r.breite_mm));
            ui.set_feld_h(mm_text(r.hoehe_mm));
            ui.set_feld_staerke(mm_text(r.staerke_mm));
        }
        Objekt::Flaeche(f) => {
            ui.set_feld_b(mm_text(f.breite_mm));
            ui.set_feld_h(mm_text(f.hoehe_mm));
            ui.set_feld_grau(f.grau_prozent);
        }
        Objekt::Barcode(b) => {
            ui.set_feld_text(b.inhalt.clone().into());
            ui.set_feld_code_art(b.code.index() as i32);
            ui.set_feld_b(mm_text(b.breite_mm));
            ui.set_feld_h(mm_text(b.hoehe_mm));
            ui.set_feld_klartext(b.klartext);
        }
        Objekt::QrCode(q) => {
            qr_maske_setzen(ui, q);
            ui.set_feld_b(mm_text(q.groesse_mm));
            ui.set_feld_fehler(q.fehlerkorrektur.index() as i32);
        }
        Objekt::Bild(b) => {
            ui.set_feld_b(mm_text(b.breite_mm));
            ui.set_feld_h(mm_text(b.hoehe_mm));
            ui.set_feld_darstellung(b.darstellung.index() as i32);
            ui.set_feld_seitenverhaeltnis(b.seitenverhaeltnis);
            ui.set_bild_quelle(bild_quelle(b).into());
            ui.set_bild_pdf_seiten(zeichnen::bild_pdf_seiten(b).unwrap_or(0) as i32);
            ui.set_feld_seite(b.seite as i32 + 1);
            ui.set_bild_original_bekannt(zeichnen::bild_originalgroesse(b).is_some());
            ui.set_feld_massstab(massstab_text(b).into());
        }
    }
    hinweis_setzen(ui, z);
}

/// Drehung zum Anzeigen, z. B. „90°“; Rahmen und Flächen haben keine (sie tauschen nur Breite und Höhe)
fn drehung_text(o: &Objekt) -> Option<String> {
    match o {
        Objekt::Rahmen(_) | Objekt::Flaeche(_) => None,
        Objekt::Bild(b) => Some(format!("{}°", b.drehung % 360)),
        o => Some(format!("{}°", o.drehung())),
    }
}

/// Eingaben aus den Feldern in das gewählte Objekt übernehmen (ungültige Zahlen ignorieren).
fn felder_lesen(ui: &Hauptfenster, z: &mut Zustand) {
    let Some(o) = z.auswahl.and_then(|i| z.etikett.objekte.get_mut(i)) else { return };
    let x = zahl(&ui.get_feld_x());
    let y = zahl(&ui.get_feld_y());
    let b = zahl(&ui.get_feld_b()).filter(|v| *v > 0.0);
    let h = zahl(&ui.get_feld_h()).filter(|v| *v > 0.0);
    match o {
        Objekt::Text(t) => {
            t.x_mm = x.unwrap_or(t.x_mm);
            t.y_mm = y.unwrap_or(t.y_mm);
            t.inhalt = ui.get_feld_text().to_string();
            t.groesse_pt = zahl(&ui.get_feld_groesse()).filter(|v| *v >= 2.0).unwrap_or(t.groesse_pt);
            t.fett = ui.get_feld_fett();
            t.ausrichtung = match ui.get_feld_ausrichtung() {
                1 => Ausrichtung::Mitte,
                2 => Ausrichtung::Rechts,
                _ => Ausrichtung::Links,
            };
            if t.feld_breite_mm.is_some() {
                t.feld_breite_mm = b.or(t.feld_breite_mm);
                let hoehe = ui.get_feld_h();
                if hoehe.trim().is_empty() {
                    t.feld_hoehe_mm = None;
                } else if let Some(h) = h {
                    t.feld_hoehe_mm = Some(h);
                }
                t.anpassen = Anpassung::aus_index(ui.get_feld_anpassen().max(0) as usize);
                t.min_groesse_pt = zahl(&ui.get_feld_min()).filter(|v| *v >= 2.0).unwrap_or(t.min_groesse_pt);
            }
        }
        Objekt::Rahmen(r) => {
            r.x_mm = x.unwrap_or(r.x_mm);
            r.y_mm = y.unwrap_or(r.y_mm);
            r.breite_mm = b.unwrap_or(r.breite_mm);
            r.hoehe_mm = h.unwrap_or(r.hoehe_mm);
            r.staerke_mm = zahl(&ui.get_feld_staerke()).filter(|v| *v > 0.0).unwrap_or(r.staerke_mm);
        }
        Objekt::Flaeche(f) => {
            f.x_mm = x.unwrap_or(f.x_mm);
            f.y_mm = y.unwrap_or(f.y_mm);
            f.breite_mm = b.unwrap_or(f.breite_mm);
            f.hoehe_mm = h.unwrap_or(f.hoehe_mm);
            f.grau_prozent = ui.get_feld_grau().round();
        }
        Objekt::Barcode(bc) => {
            bc.x_mm = x.unwrap_or(bc.x_mm);
            bc.y_mm = y.unwrap_or(bc.y_mm);
            bc.inhalt = ui.get_feld_text().replace(['\n', '\r'], "");
            bc.code = Codeart::aus_index(ui.get_feld_code_art().max(0) as usize);
            bc.breite_mm = b.unwrap_or(bc.breite_mm);
            bc.hoehe_mm = h.unwrap_or(bc.hoehe_mm);
            bc.klartext = ui.get_feld_klartext();
        }
        Objekt::QrCode(q) => {
            q.x_mm = x.unwrap_or(q.x_mm);
            q.y_mm = y.unwrap_or(q.y_mm);
            q.groesse_mm = b.unwrap_or(q.groesse_mm);
            let vorgabe = qrdaten::typ(&q.typ).and_then(|t| t.fehlerkorrektur);
            q.fehlerkorrektur =
                vorgabe.unwrap_or_else(|| Fehlerkorrektur::aus_index(ui.get_feld_fehler().max(0) as usize));
        }
        Objekt::Bild(bi) => {
            bi.x_mm = x.unwrap_or(bi.x_mm);
            bi.y_mm = y.unwrap_or(bi.y_mm);
            bi.darstellung = Bilddarstellung::aus_index(ui.get_feld_darstellung().max(0) as usize);
            let vorher_fest = bi.seitenverhaeltnis;
            bi.seitenverhaeltnis = ui.get_feld_seitenverhaeltnis();
            let seite = (ui.get_feld_seite().max(1) - 1) as u32;
            let seite_neu = seite != bi.seite && zeichnen::bild_pdf_seiten(bi).is_some_and(|n| (seite as usize) < n);
            if seite_neu {
                bi.seite = seite;
            }
            // mit festem Seitenverhältnis folgt die andere Seite; das Feld passt genau ums Bild
            let a = if bi.seitenverhaeltnis { zeichnen::bild_seitenverhaeltnis(bi) } else { None };
            let geaendert = |neu: Option<f32>, alt: f32| neu.filter(|v| (v - alt).abs() > 0.001);
            match (geaendert(b, bi.breite_mm), geaendert(h, bi.hoehe_mm), a) {
                (Some(nb), _, Some(a)) => {
                    (bi.breite_mm, bi.hoehe_mm) = (nb, nb / a);
                    ui.set_feld_h(mm_text(bi.hoehe_mm));
                }
                (None, Some(nh), Some(a)) => {
                    (bi.breite_mm, bi.hoehe_mm) = (nh * a, nh);
                    ui.set_feld_b(mm_text(bi.breite_mm));
                }
                (None, None, Some(a)) if !vorher_fest || seite_neu => {
                    bi.hoehe_mm = bi.breite_mm / a;
                    ui.set_feld_h(mm_text(bi.hoehe_mm));
                }
                (nb, nh, _) => {
                    bi.breite_mm = nb.unwrap_or(bi.breite_mm);
                    bi.hoehe_mm = nh.unwrap_or(bi.hoehe_mm);
                }
            }
            ui.set_feld_massstab(massstab_text(bi).into());
            if seite_neu {
                ui.set_bild_quelle(bild_quelle(bi).into());
            }
        }
    }
}

fn alles_setzen(ui: &Hauptfenster, z: &mut Zustand) {
    liste_setzen(ui, z);
    felder_setzen(ui, z);
    nach_aenderung(ui, z);
}

/// Nach jeder Änderung am Etikett: Spalten, Vorschau und Hinweis sofort; die Datensätze
/// (falls Tabelle im Seriendruck-Reiter) gebündelt beim nächsten Takt.
fn nach_aenderung(ui: &Hauptfenster, z: &mut Zustand) {
    titel_setzen(ui, z);
    spalten_setzen(ui, z);
    if ui.get_reiter() == REITER_SERIE && z.serie.is_some() {
        z.serie_veraltet = true;
    }
    vorschau_setzen(ui, z);
    hinweis_setzen(ui, z);
}

/// Eingebettetes PDF? (Base64 von „%PDF-“ beginnt mit „JVBER“) oder PDF-Datei
fn ist_pdf_bild(b: &BildObjekt) -> bool {
    b.daten.trim_start().starts_with("JVBER") || b.datei.trim().to_lowercase().ends_with(".pdf")
}

/// Beschreibung der Bildquelle für die Eigenschaften
fn bild_quelle(b: &BildObjekt) -> String {
    let datei = b.datei.trim();
    if datei.is_empty() && ist_pdf_bild(b) {
        let seiten = zeichnen::bild_pdf_seiten(b).unwrap_or(0);
        let groesse = zeichnen::bild_originalgroesse(&BildObjekt { drehung: 0, ..b.clone() })
            .map(|(w, h)| format!("{} × {} mm", kurz(w), kurz(h)))
            .unwrap_or_default();
        let seite = if seiten > 1 { format!("Seite {} von {seiten}, ", b.seite + 1) } else { String::new() };
        return format!("Eingebettetes PDF ({seite}{groesse}). Was über das Etikett hinausragt, wird nicht gedruckt.");
    }
    let svg = !b.daten.is_empty() && bild::rohdaten_eingebettet(&b.daten).is_ok_and(|r| bild::ist_svg(&r.bytes));
    let eingebettet = if svg {
        Ok("Vektorgrafik, in jeder Größe scharf".to_string())
    } else {
        bild::aus_daten(&b.daten).map(|g| format!("{} × {} Pixel", g.width(), g.height()))
    };
    match (datei, eingebettet) {
        (d, e) if serie::hat_platzhalter(d) => match e {
            Ok(m) => format!("Aus der Tabelle ({d}). Ohne Wert zeigt die Vorschau das eingebettete Bild ({m})."),
            Err(_) => format!("Aus der Tabelle ({d})."),
        },
        ("", Ok(m)) => format!("Eingebettet · {m}"),
        ("", Err(_)) => "Noch kein Bild gewählt.".into(),
        (d, _) => format!("Datei: {d}"),
    }
}

// ---------------------------------------------------------------- Seriendruck

fn spalten_setzen(ui: &Hauptfenster, z: &Zustand) {
    let spalten = serie::spalten(&z.etikett);
    ui.set_hat_spalten(!spalten.is_empty());
    ui.set_spalten_info(if spalten.is_empty() {
        "Noch keine Datenfelder. Text, Code oder Bild wählen und „Aus Tabelle füllen“ klicken.".into()
    } else {
        let namen: Vec<&str> = spalten.iter().map(|c| c.name.as_str()).collect();
        format!("{} Spalte{}: {}", namen.len(), if namen.len() == 1 { "" } else { "n" }, namen.join(", ")).into()
    });
}

/// Datensätze neu füllen und prüfen (nach Laden der Tabelle oder Änderung am Etikett).
/// Gewählte Zeilen bleiben gewählt; neu druckbare werden gewählt.
fn serie_aktualisieren(ui: &Hauptfenster, z: &mut Zustand) {
    let standard = ui.get_anzahl().max(1) as u32;
    let etikett = z.etikett.clone();
    z.serie_veraltet = false;
    let Some(s) = z.serie.as_mut() else { return };
    let neu = serie::zusammenfuehren(&etikett, &s.tabelle, standard, Some(&s.beispiel));
    let gewaehlt = neu
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let vorher = s.saetze.get(i).filter(|v| v.druckbar()).and(s.gewaehlt.get(i).copied());
            d.druckbar() && vorher.unwrap_or(true)
        })
        .collect();
    s.saetze = neu;
    s.gewaehlt = gewaehlt;
    serie_setzen(ui, z);
}

/// „1 Zeile“, „3 Zeilen“
fn anzahl_text(n: usize, einzahl: &str, mehrzahl: &str) -> String {
    format!("{n} {}", if n == 1 { einzahl } else { mehrzahl })
}

fn kurzwert(w: &str) -> String {
    let w = w.split_whitespace().collect::<Vec<_>>().join(" ");
    if w.chars().count() > 28 { format!("{}…", w.chars().take(27).collect::<String>()) } else { w }
}

/// Datensatzliste, Zahlen und Zusammenfassung in die Oberfläche
fn serie_setzen(ui: &Hauptfenster, z: &Zustand) {
    let Some(s) = z.serie.as_ref() else {
        ui.set_serie_geladen(false);
        ui.set_datenzeilen(ModelRc::new(VecModel::from(Vec::<Datenzeile>::new())));
        ui.set_serie_gewaehlt(0);
        ui.set_serie_druckbar(0);
        return;
    };
    let anzahl_spalte = s.tabelle.spalten.iter().position(|c| serie::schluessel(c) == serie::schluessel(serie::ANZAHL));
    let (mut ok, mut warn, mut fehler) = (0, 0, 0);
    let zeilen: Vec<Datenzeile> = s
        .saetze
        .iter()
        .zip(&s.gewaehlt)
        .map(|(d, &gewaehlt)| {
            let g = &d.gefuellt;
            let (stufe, status, meldung) = if d.beispiel {
                (0, "Beispiel", "unveränderte Beispielzeile – wird nicht gedruckt".to_string())
            } else if !g.fehler.is_empty() {
                fehler += 1;
                (4, "Fehler", g.fehler.join(" · "))
            } else if d.anzahl == 0 {
                (0, "übersprungen", format!("{} 0", serie::ANZAHL))
            } else if !g.warnungen.is_empty() {
                warn += 1;
                (3, "Warnung", g.warnungen.join(" · "))
            } else {
                ok += 1;
                (2, "in Ordnung", g.hinweise.join(" · "))
            };
            let werte: Vec<String> = s.tabelle.zeilen[d.index]
                .iter()
                .enumerate()
                .filter(|(j, w)| Some(*j) != anzahl_spalte && !w.trim().is_empty())
                .take(5)
                .map(|(_, w)| kurzwert(w))
                .collect();
            Datenzeile {
                gewaehlt,
                waehlbar: d.druckbar(),
                zeile: d.zeile.to_string().into(),
                stufe,
                status: status.into(),
                werte: werte.join(" · ").into(),
                anzahl: d.anzahl.to_string().into(),
                meldung: meldung.into(),
            }
        })
        .collect();
    let gewaehlt: Vec<&Datensatz> = s.saetze.iter().zip(&s.gewaehlt).filter(|(_, g)| **g).map(|(d, _)| d).collect();
    let etiketten: u32 = gewaehlt.iter().map(|d| d.anzahl).sum();
    let druckbar = s.saetze.iter().filter(|d| d.druckbar()).count();
    let mut info = format!(
        "{} · {} gewählt ({})\n{ok} in Ordnung · {warn} mit Warnung · {fehler} mit Fehler",
        anzahl_text(s.saetze.len(), "Datensatz", "Datensätze"),
        gewaehlt.len(),
        anzahl_text(etiketten as usize, "Etikett", "Etiketten"),
    );
    let fehlen = serie::fehlende_spalten(&z.etikett, &s.tabelle.spalten);
    if !fehlen.is_empty() {
        info.push_str(&format!("\nFehlende Spalten: {}", fehlen.join(", ")));
    }
    for w in &s.tabelle.warnungen {
        info.push_str(&format!("\n{w}"));
    }
    ui.set_serie_geladen(true);
    ui.set_datenzeilen(ModelRc::new(VecModel::from(zeilen)));
    ui.set_serie_info(info.into());
    ui.set_serie_gewaehlt(gewaehlt.len() as i32);
    ui.set_serie_etiketten(etiketten as i32);
    ui.set_serie_druckbar(druckbar as i32);
    ui.set_datenzeile_aktiv(z.vorschau_zeile.map(|i| i as i32).unwrap_or(-1));
}

/// Tabelle einlesen. Bringt sie ein eingebettetes Etikett mit und passt das aktuelle nicht
/// (keine Datenfelder oder fehlende Spalten), wird das eingebettete übernommen.
fn tabelle_laden(ui: &Hauptfenster, z: &mut Zustand, pfad: &Path, vorlage_uebernehmen: bool) {
    let t = match tabelle::lesen(pfad) {
        Ok(t) => t,
        Err(e) => return ui.set_status(format!("Tabelle nicht gelesen: {e}").into()),
    };
    let name = pfad.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut meldung = format!("Tabelle „{name}“ gelesen: {}", anzahl_text(t.zeilen.len(), "Zeile", "Zeilen"));
    if vorlage_uebernehmen {
        if let Some(v) = &t.vorlage {
            let passt = serie::etikett_hat_platzhalter(&z.etikett) && serie::fehlende_spalten(&z.etikett, &t.spalten).is_empty();
            if !passt {
                z.etikett = v.clone();
                z.auswahl = None;
                format_setzen(ui, z);
                let n = if t.vorlagen_name.is_empty() { String::new() } else { format!(" „{}“", t.vorlagen_name) };
                meldung.push_str(&format!(" · Etikett{n} aus der Tabelle übernommen"));
            }
        }
    }
    let beispiel = serie::beispiel_schluessel(t.vorlage.as_ref().unwrap_or(&z.etikett));
    z.letzter_ordner = pfad.parent().map(Path::to_path_buf);
    z.serie = Some(Serie { tabelle: t, beispiel, saetze: Vec::new(), gewaehlt: Vec::new() });
    z.vorschau_zeile = None;
    ui.set_serie_datei(pfad.display().to_string().into());
    ui.set_tabellen_datei(pfad.display().to_string().into());
    alles_setzen(ui, z);
    serie_aktualisieren(ui, z);
    ui.set_status(meldung.into());
}

/// Gewählte, druckbare Datensätze als Druckteile; `test`: höchstens so viele, je 1 Etikett.
fn serie_teile(z: &Zustand, test: Option<usize>) -> Vec<Serienteil> {
    let Some(s) = z.serie.as_ref() else { return Vec::new() };
    let teile = s.saetze.iter().zip(&s.gewaehlt).filter(|(d, g)| **g && d.druckbar()).map(|(d, _)| Serienteil {
        etikett: d.gefuellt.etikett.clone(),
        anzahl: if test.is_some() { 1 } else { d.anzahl },
    });
    match test {
        Some(n) => teile.take(n).collect(),
        None => teile.collect(),
    }
}

// ---------- Info-Dialog ----------

/// Farben der Abzeichen wie bei shields.io (und needafile)
const SHIELD_ORANGE: slint::Color = slint::Color::from_rgb_u8(0xfe, 0x7d, 0x37);
const SHIELD_BLAU: slint::Color = slint::Color::from_rgb_u8(0x00, 0x7e, 0xc6);
const SHIELD_GRUEN: slint::Color = slint::Color::from_rgb_u8(0x97, 0xca, 0x00);
const SHIELD_GRAU: slint::Color = slint::Color::from_rgb_u8(0x9f, 0x9f, 0x9f);

fn abzeichen(links: &str, rechts: &str, farbe: slint::Color) -> Abzeichen {
    // shields.io schreibt auf hellen Werten dunkel (Grün), sonst weiß
    let schrift = if farbe == SHIELD_GRUEN {
        slint::Color::from_rgb_u8(0x33, 0x33, 0x33)
    } else {
        slint::Color::from_rgb_u8(0xff, 0xff, 0xff)
    };
    Abzeichen { links: links.into(), rechts: rechts.into(), farbe, schrift }
}

/// Versionsabzeichen: „v“ vor Zahlen; orange solange 0.x oder Vorabfassung (alpha, beta …), sonst blau
fn versions_abzeichen(version: &str) -> Abzeichen {
    let vorab = version.starts_with("0.")
        || ["alpha", "beta", "rc", "dev", "pre"].iter().any(|w| version.contains(w));
    let text = if version.starts_with(|c: char| c.is_ascii_digit()) { format!("v{version}") } else { version.to_string() };
    abzeichen("Version", &text, if vorab { SHIELD_ORANGE } else { SHIELD_BLAU })
}

/// Lizenzabzeichen: frei (grün), Copyleft (orange), sonstige (grau)
fn lizenz_abzeichen(lizenz: &str) -> Abzeichen {
    let farbe = if lizenz.contains("GPL") || lizenz.contains("BY-SA") {
        SHIELD_ORANGE
    } else if ["MIT", "Apache", "BSD", "Unlicense", "CDLA-Permissive", "Bitstream", "CC0", "Unicode", "gemeinfrei"]
        .iter()
        .any(|w| lizenz.contains(w))
    {
        SHIELD_GRUEN
    } else {
        SHIELD_GRAU
    };
    abzeichen("Lizenz", lizenz, farbe)
}

fn info_eintrag(name: &str, beschreibung: &str, lizenz: &str, version: &str, url: &str) -> InfoEintrag {
    let mut liste = vec![lizenz_abzeichen(lizenz)];
    if !version.is_empty() {
        liste.push(versions_abzeichen(version));
    }
    InfoEintrag {
        name: name.into(),
        beschreibung: beschreibung.into(),
        abzeichen: ModelRc::new(VecModel::from(liste)),
        url: url.into(),
    }
}

/// Inhalt des Info-Dialogs: Abzeichen der App, unterstützte Drucker, übernommener Code, Bibliotheken
fn info_setzen(ui: &Hauptfenster) {
    let mut kopf = vec![versions_abzeichen(env!("CARGO_PKG_VERSION"))];
    let stand = env!("NEEDALABEL_BUILD");
    let bau = match (stand.is_empty(), cfg!(debug_assertions)) {
        (false, false) => stand.to_string(),
        (false, true) => format!("{stand} · debug"),
        (true, true) => "debug".to_string(),
        (true, false) => String::new(),
    };
    if !bau.is_empty() {
        kopf.push(abzeichen("Build", &bau, SHIELD_GRAU));
    }
    ui.set_info_abzeichen(ModelRc::new(VecModel::from(kopf)));

    let drucker: Vec<InfoEintrag> = Modell::ALLE
        .iter()
        .map(|&m| {
            let wege: Vec<&str> = m.anschlussarten().iter().map(|&a| m.anschlussart_name(a)).collect();
            InfoEintrag {
                name: m.name().into(),
                beschreibung: wege.join(" · ").into(),
                abzeichen: ModelRc::default(),
                url: SharedString::new(),
            }
        })
        .collect();
    ui.set_info_drucker(ModelRc::new(VecModel::from(drucker)));

    // needalabel selbst: freie Software unter der AGPL (LICENSE), Quellcode auf GitHub
    let lizenz = vec![
        info_eintrag(
            "needalabel",
            "Freie Software: nutzen, weitergeben und ändern nach der GNU Affero General Public License 3.0 oder neuer. Ohne jede Gewährleistung.",
            "AGPL-3.0-or-later",
            "",
            "https://www.gnu.org/licenses/agpl-3.0.html",
        ),
        InfoEintrag {
            name: "Quellcode".into(),
            beschreibung: "github.com/Beast-Panik/needalabel · fremder Code und Symbole: THIRD_PARTY_NOTICES.md".into(),
            abzeichen: ModelRc::default(),
            url: "https://github.com/Beast-Panik/needalabel".into(),
        },
    ];
    ui.set_info_lizenz(ModelRc::new(VecModel::from(lizenz)));

    // übernommener Code und Daten (siehe THIRD_PARTY_NOTICES.md)
    let quellen = vec![
        info_eintrag("niimbluelib", "NIIMBOT-Protokoll und Bluetooth-Dienst des B1", "MIT", "", "https://github.com/MultiMote/niimbluelib"),
        info_eintrag("niimdesk", "QR-Inhaltstypen, Druckablauf beim NIIMBOT", "MIT", "", ""),
        info_eintrag("ptdesk", "P-touch-Protokoll des Brother PT-P300BT", "MIT", "", ""),
        info_eintrag("DejaVu Sans", "Schrift auf den Etiketten", "Bitstream Vera", "", "https://dejavu-fonts.github.io"),
        info_eintrag("Material Symbols", "Symbole „Allgemein“ (Google)", "Apache-2.0", "", "https://github.com/google/material-design-icons"),
        info_eintrag("Material Design Icons", "Symbole „Dinge“ (Pictogrammers)", "Apache-2.0", "", "https://pictogrammers.com"),
        info_eintrag("Health Icons", "Symbole „Medizin“ (Resolve to Save Lives)", "CC0-1.0", "", "https://healthicons.org"),
        info_eintrag("OpenMoji", "Symbole „Emoji“ – All emojis designed by OpenMoji, the open-source emoji and icon project", "CC BY-SA 4.0", "", "https://openmoji.org"),
        info_eintrag("Unicode CLDR", "Deutsche Namen der Emoji", "Unicode-3.0", "", "https://cldr.unicode.org"),
        info_eintrag("Erudus Icons", "Allergen-Symbole", "MIT", "", "https://github.com/Erudus/erudus-icons"),
        info_eintrag("Wikimedia Commons", "GHS-Gefahrenpiktogramme, AIGA-Piktogramme, WEEE-Zeichen", "gemeinfrei", "", "https://commons.wikimedia.org"),
    ];
    ui.set_info_quellen(ModelRc::new(VecModel::from(quellen)));

    let bibliotheken = vec![
        info_eintrag("Slint", "Oberfläche", "GPL-3.0-only", env!("NL_V_SLINT"), "https://slint.dev"),
        info_eintrag("btleplug", "Bluetooth LE (NIIMBOT B1)", "MIT/Apache-2.0/BSD-3", env!("NL_V_BTLEPLUG"), "https://github.com/deviceplug/btleplug"),
        info_eintrag("image", "Bilder einlesen", "MIT OR Apache-2.0", env!("NL_V_IMAGE"), "https://github.com/image-rs/image"),
        info_eintrag("hayro", "PDF-Seiten als Bild", "Apache-2.0 OR MIT", env!("NL_V_HAYRO"), "https://github.com/LaurenzV/hayro"),
        info_eintrag("resvg", "SVG-Grafiken und Symbole zeichnen", "Apache-2.0 OR MIT", env!("NL_V_RESVG"), "https://github.com/linebender/resvg"),
        info_eintrag("flate2", "Symbolbibliothek entpacken", "MIT OR Apache-2.0", env!("NL_V_FLATE2"), "https://github.com/rust-lang/flate2-rs"),
        info_eintrag("ab_glyph", "Schrift rastern", "Apache-2.0", env!("NL_V_AB_GLYPH"), "https://github.com/alexheretic/ab-glyph"),
        info_eintrag("qrcode", "QR-Codes", "MIT OR Apache-2.0", env!("NL_V_QRCODE"), "https://github.com/kennytm/qrcode-rust"),
        info_eintrag("barcoders", "Strichcodes", "MIT OR Apache-2.0", env!("NL_V_BARCODERS"), "https://github.com/buntine/barcoders"),
        info_eintrag("calamine", "Tabellen lesen (Seriendruck)", "MIT", env!("NL_V_CALAMINE"), "https://github.com/tafia/calamine"),
        info_eintrag("csv", "CSV lesen", "Unlicense/MIT", env!("NL_V_CSV"), "https://github.com/BurntSushi/rust-csv"),
        info_eintrag("rust_xlsxwriter", "Tabellen schreiben", "MIT OR Apache-2.0", env!("NL_V_RUST_XLSXWRITER"), "https://github.com/jmcnamara/rust_xlsxwriter"),
        info_eintrag("lzokay-native", "LZO-Kompression (Clabel S1)", "MIT", env!("NL_V_LZOKAY_NATIVE"), "https://github.com/arma-tools/lzokay-native-rs"),
        info_eintrag("ureq", "Rollenmaße von der NIIMBOT-Cloud", "MIT OR Apache-2.0", env!("NL_V_UREQ"), "https://github.com/algesten/ureq"),
        info_eintrag("webpki-roots", "Stammzertifikate dazu", "CDLA-Permissive-2.0", env!("NL_V_WEBPKI_ROOTS"), "https://github.com/rustls/webpki-roots"),
        info_eintrag("rfd", "Datei-Dialoge", "MIT", env!("NL_V_RFD"), "https://github.com/PolyMeilex/rfd"),
    ];
    ui.set_info_bibliotheken(ModelRc::new(VecModel::from(bibliotheken)));
}

/// Datei mit dem zugehörigen Programm öffnen (Tabellenkalkulation)
fn extern_oeffnen(pfad: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut befehl = {
        let mut b = std::process::Command::new("cmd");
        b.args(["/C", "start", ""]);
        b
    };
    #[cfg(target_os = "macos")]
    let mut befehl = std::process::Command::new("open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut befehl = std::process::Command::new("xdg-open");
    befehl.arg(pfad).spawn().map(|_| ())
}

/// Text bekommt ein festes Feld aus seinem jetzigen Umriss (am gezeigten Etikett gemessen).
/// `grosszuegig`: bis kurz vor den rechten Etikettrand, damit Tabellenwerte Platz haben.
fn kasten_anlegen(z: &mut Zustand, gezeigt: &Etikett, i: usize, grosszuegig: bool) {
    let Some(o) = gezeigt.objekte.get(i) else { return };
    let (x, y, b, h) = zeichnen::umriss_ungedreht(o);
    let breite_etikett = z.etikett.ansicht_mm().0;
    let Some(Objekt::Text(t)) = z.etikett.objekte.get_mut(i) else { return };
    if t.feld_breite_mm.is_some() {
        return;
    }
    let halb = |v: f32| (v * 2.0).ceil() / 2.0;
    let x = x.max(0.0);
    let mut breite = b.max(10.0);
    if grosszuegig {
        breite = breite.max(breite_etikett - x - 3.0);
    }
    t.x_mm = (x * 2.0).floor() / 2.0;
    t.y_mm = (y * 2.0).floor() / 2.0;
    t.feld_breite_mm = Some(halb(breite.min(breite_etikett - t.x_mm).max(5.0)));
    t.feld_hoehe_mm = Some(halb(h.max(3.0)));
}

/// Geladene Bild- oder PDF-Datei, eingebettet (Base64)
enum Geladen {
    Raster { daten: String, b: u32, h: u32, strich: bool },
    Pdf { daten: String, seiten: Vec<(f32, f32)> },
    /// SVG-Grafik, Größe in ihren eigenen Einheiten
    Svg { daten: String, b: f32, h: f32, strich: bool },
}

/// Bilddatei verkleinert einbetten oder PDF unverändert einbetten
fn bild_laden(pfad: &Path) -> Result<Geladen, String> {
    let bytes = std::fs::read(pfad).map_err(|e| format!("„{}“: {e}", pfad.display()))?;
    if bild::ist_pdf(&bytes) {
        let (daten, seiten) = bild::pdf_einbetten(&bytes)?;
        return Ok(Geladen::Pdf { daten, seiten });
    }
    if bild::ist_svg(&bytes) {
        let (daten, (b, h)) = bild::svg_einbetten(&bytes)?;
        let strich = bild::rohdaten_eingebettet(&daten)
            .and_then(|r| bild::graubild(&r, 0, 0, (256.0, 256.0)))
            .map(|g| bild::strichbild(&g))
            .unwrap_or(true);
        return Ok(Geladen::Svg { daten, b, h, strich });
    }
    let (daten, b, h) = bild::einbetten(&bytes)?;
    let strich = bild::aus_daten(&daten).map(|g| bild::strichbild(&g)).unwrap_or(false);
    Ok(Geladen::Raster { daten, b, h, strich })
}

/// Maßstab gegenüber der Originalgröße (nur PDFs), z. B. „141,4“
fn massstab_text(b: &BildObjekt) -> String {
    match zeichnen::bild_originalgroesse(b) {
        Some((ob, oh)) if ob > 0.0 && oh > 0.0 => {
            let m = (b.breite_mm / ob).min(b.hoehe_mm / oh) * 100.0;
            format!("{}", (m * 10.0).round() / 10.0).replace('.', ",")
        }
        _ => String::new(),
    }
}

/// Maßstab aus dem Feld übernehmen: Größe = Originalgröße × Maßstab, linke obere Ecke bleibt
fn massstab_uebernehmen(ui: &Hauptfenster, z: &mut Zustand) {
    let Some(m) = zahl(&ui.get_feld_massstab()).filter(|m| *m >= 1.0 && *m <= 2000.0) else { return };
    let Some(Objekt::Bild(b)) = z.auswahl.and_then(|i| z.etikett.objekte.get_mut(i)) else { return };
    let Some((ob, oh)) = zeichnen::bild_originalgroesse(b) else { return };
    (b.breite_mm, b.hoehe_mm) = (ob * m / 100.0, oh * m / 100.0);
    ui.set_feld_b(mm_text(b.breite_mm));
    ui.set_feld_h(mm_text(b.hoehe_mm));
    liste_setzen(ui, z);
    nach_aenderung(ui, z);
}

/// Bild so groß wie möglich ganz aufs Etikett, mittig
fn bild_einpassen(b: &mut BildObjekt, etikett_mm: (f32, f32)) {
    let (w, h) = etikett_mm;
    let a = zeichnen::bild_seitenverhaeltnis(b).filter(|_| b.seitenverhaeltnis).unwrap_or(b.breite_mm / b.hoehe_mm.max(0.1));
    let (nb, nh) = if w / h > a { (h * a, h) } else { (w, w / a) };
    (b.breite_mm, b.hoehe_mm) = (nb, nh);
    (b.x_mm, b.y_mm) = ((w - nb) / 2.0, (h - nh) / 2.0);
}

fn dialog_ordner(z: &Zustand) -> PathBuf {
    z.letzter_ordner.clone().filter(|o| o.is_dir()).unwrap_or_else(|| {
        let o = ordner();
        if o.is_dir() { o } else { heim() }
    })
}

fn hinzufuegen(ui: &Hauptfenster, z: &mut Zustand, mut o: Objekt) {
    if let Some(r) = raster_weite(z) {
        an_raster_legen(&z.etikett, &mut o, r);
    }
    z.etikett.objekte.push(o);
    z.auswahl = Some(z.etikett.objekte.len() - 1);
    alles_setzen(ui, z);
}


/// Persönlicher Ordner: unter Windows USERPROFILE (z. B. C:\Users\Name; HOME setzen dort manche
/// Werkzeuge wie Git anders), sonst HOME
fn heim() -> PathBuf {
    let variablen: &[&str] = if cfg!(windows) { &["USERPROFILE", "HOME"] } else { &["HOME"] };
    variablen
        .iter()
        .find_map(|v| std::env::var_os(v).filter(|w| !w.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// ~/needalabel bzw. C:\Users\Name\needalabel: Einstellungen und eigene Vorlagen
/// (übernimmt beim ersten Start den Ordner der früheren Fassung Labelstudio)
fn ordner() -> PathBuf {
    needalabel_kern::profil::datenordner(&heim())
}

/// Fenstertitel: Dateiname, „•“ bei ungespeicherten Änderungen
fn titel_setzen(ui: &Hauptfenster, z: &Zustand) {
    let name = z
        .datei
        .as_deref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Unbenannt".into());
    let punkt = if z.etikett != z.gespeichert { "• " } else { "" };
    ui.set_fenster_titel(format!("{punkt}{name} – needalabel").into());
}

/// Etikett als Datei schreiben; danach gilt es als gespeichert.
fn speichern_in(ui: &Hauptfenster, z: &mut Zustand, pfad: &Path) {
    if let Some(ordner) = pfad.parent() {
        let _ = std::fs::create_dir_all(ordner);
    }
    match std::fs::write(pfad, z.etikett.als_json()) {
        Ok(()) => {
            z.datei = Some(pfad.to_path_buf());
            z.letzter_ordner = pfad.parent().map(Path::to_path_buf);
            z.gespeichert = z.etikett.clone();
            titel_setzen(ui, z);
            ui.set_status(format!("Gespeichert: {}", pfad.display()).into());
        }
        Err(e) => ui.set_status(format!("Speichern fehlgeschlagen ({}): {e}", pfad.display()).into()),
    }
}

/// Etikett aus einer Datei laden
fn datei_laden(ui: &Hauptfenster, z: &mut Zustand, pfad: &Path) {
    let gelesen = std::fs::read_to_string(pfad)
        .map_err(|e| e.to_string())
        .and_then(|t| Etikett::aus_json(&t).map_err(|e| format!("kein needalabel-Etikett ({e})")));
    match gelesen {
        Ok(e) => {
            z.gespeichert = e.clone();
            z.etikett = e;
            z.datei = Some(pfad.to_path_buf());
            z.letzter_ordner = pfad.parent().map(Path::to_path_buf);
            z.auswahl = None;
            z.vorschau_zeile = None;
            format_setzen(ui, z);
            alles_setzen(ui, z);
            ui.set_status(format!("Geöffnet: {}", pfad.display()).into());
        }
        Err(e) => ui.set_status(format!("Öffnen fehlgeschlagen ({}): {e}", pfad.display()).into()),
    }
}

/// Leeres Etikett im selben Format
fn neu_anlegen(ui: &Hauptfenster, z: &mut Zustand) {
    z.etikett = Etikett { lage: z.etikett.lage, ..Etikett::leer(z.etikett.breite_mm, z.etikett.hoehe_mm, z.etikett.luecke_mm) };
    z.gespeichert = z.etikett.clone();
    z.datei = None;
    z.auswahl = None;
    z.vorschau_zeile = None;
    alles_setzen(ui, z);
    ui.set_status("Neues leeres Etikett".into());
}

fn oeffnen_dialog(w: slint::Weak<Hauptfenster>, z: Rc<RefCell<Zustand>>) {
    let ordner = dialog_ordner(&z.borrow());
    let _ = slint::spawn_local(async move {
        let Some(datei) = rfd::AsyncFileDialog::new()
            .set_title("Etikett öffnen")
            .set_directory(&ordner)
            .add_filter("needalabel-Etikett", &["json", "JSON"])
            .pick_file()
            .await
        else {
            return;
        };
        let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
        datei_laden(&ui, &mut z, datei.path());
    });
}

fn speichern_dialog(w: slint::Weak<Hauptfenster>, z: Rc<RefCell<Zustand>>) {
    let (ordner, name) = {
        let z = z.borrow();
        let ordner = z.datei.as_deref().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_else(|| dialog_ordner(&z));
        let name = z
            .datei
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Etikett.json".into());
        (ordner, name)
    };
    let _ = slint::spawn_local(async move {
        let Some(datei) = rfd::AsyncFileDialog::new()
            .set_title("Etikett speichern unter")
            .set_directory(&ordner)
            .set_file_name(&name)
            .add_filter("needalabel-Etikett", &["json"])
            .save_file()
            .await
        else {
            return;
        };
        let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
        let mut pfad = datei.path().to_path_buf();
        if !pfad.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
            let mut n = pfad.file_name().map(|n| n.to_os_string()).unwrap_or_default();
            n.push(".json");
            pfad.set_file_name(n);
        }
        speichern_in(&ui, &mut z, &pfad);
    });
}

fn einstellungen_pfad() -> PathBuf {
    ordner().join("einstellungen.json")
}

fn vorlagen_ordner() -> PathBuf {
    ordner().join("Vorlagen")
}

fn einstellungen_speichern(ui: &Hauptfenster, z: &Zustand) {
    if !z.schreiben {
        return;
    }
    if let Err(e) = z.einstellungen.speichern(&einstellungen_pfad()) {
        ui.set_status(format!("Einstellungen nicht gespeichert: {e}").into());
    }
}

fn format_setzen(ui: &Hauptfenster, z: &Zustand) {
    ui.set_format_b(mm_text(z.etikett.breite_mm));
    ui.set_format_h(mm_text(z.etikett.hoehe_mm));
    ui.set_format_luecke(mm_text(z.etikett.luecke_mm));
}

// ---------------------------------------------------------------- Vorlagen

/// Formate des Druckers, dann alle eigenen Vorlagen
fn vorlagen_laden(modell: Modell) -> Vec<Vorlage> {
    let mut liste: Vec<Vorlage> = modell
        .formate()
        .iter()
        .map(|&(b, h, l)| Vorlage::Format { breite_mm: b, hoehe_mm: h, luecke_mm: l })
        .collect();
    let mut eigene: Vec<Vorlage> = std::fs::read_dir(vorlagen_ordner())
        .map(|d| {
            d.flatten()
                .filter_map(|e| {
                    let pfad = e.path();
                    if pfad.extension()? != "json" {
                        return None;
                    }
                    let etikett = Etikett::aus_json(&std::fs::read_to_string(&pfad).ok()?).ok()?;
                    let name = pfad.file_stem()?.to_string_lossy().into_owned();
                    Some(Vorlage::Eigene { name, pfad, etikett })
                })
                .collect()
        })
        .unwrap_or_default();
    eigene.sort_by_key(|v| match v {
        Vorlage::Eigene { name, .. } => name.to_lowercase(),
        Vorlage::Format { .. } => String::new(),
    });
    liste.extend(eigene);
    liste
}

fn vorlagen_setzen(ui: &Hauptfenster, z: &Zustand, index: usize) {
    let namen: Vec<SharedString> = z.vorlagen.iter().map(|v| v.anzeige().into()).collect();
    ui.set_vorlagen(ModelRc::new(VecModel::from(namen)));
    let index = index.min(z.vorlagen.len().saturating_sub(1));
    ui.set_vorlage_index(index as i32);
    vorlage_markieren(ui, z, index);
}

fn vorlage_markieren(ui: &Hauptfenster, z: &Zustand, index: usize) {
    match z.vorlagen.get(index) {
        Some(Vorlage::Eigene { name, .. }) => {
            ui.set_vorlage_eigen(true);
            ui.set_vorlage_titel(name.clone().into());
        }
        _ => {
            ui.set_vorlage_eigen(false);
            ui.set_vorlage_titel("".into());
        }
    }
}

/// Name als Dateiname: Trenn- und Sonderzeichen ersetzen, nicht leer, nicht versteckt.
fn dateiname(name: &str) -> Option<String> {
    let n: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let n = n.trim_start_matches('.').trim().to_string();
    (!n.is_empty()).then_some(n)
}

// ---------------------------------------------------------------- Verbindung

fn stufe_zahl(s: Stufe) -> i32 {
    match s {
        Stufe::Getrennt => 0,
        Stufe::Laeuft => 1,
        Stufe::Bereit => 2,
        Stufe::Warnung => 3,
        Stufe::Fehler => 4,
    }
}

/// Druckerdaten vom Dienst: in den Zustand übernehmen (ist er gerade belegt, kurz danach)
fn druckerdaten_melden(ui: &Hauptfenster, d: Option<Druckerdaten>) {
    let Some(z) = ZUSTAND.with(|w| w.borrow().upgrade()) else { return };
    let frei = match z.try_borrow_mut() {
        Ok(mut z) => {
            druckerdaten_setzen(ui, &mut z, d.clone());
            true
        }
        Err(_) => false,
    };
    if !frei {
        let w = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(ui) = w.upgrade() {
                druckerdaten_melden(&ui, d);
            }
        });
    }
}

/// Neue Druckerdaten: anzeigen; eine neu erkannte Rolle bekannter Größe gibt das Etikettformat vor
fn druckerdaten_setzen(ui: &Hauptfenster, z: &mut Zustand, d: Option<Druckerdaten>) {
    z.druckerdaten = d;
    let rolle = z.druckerdaten.as_ref().and_then(|d| d.rolle.clone());
    if let Some(r) = rolle.filter(|_| z.einstellungen.profil.modell.bluetooth_le()) {
        if z.rolle_gesehen.as_deref() != Some(r.barcode.as_str()) {
            z.rolle_gesehen = Some(r.barcode.clone());
            if let Some((b, h)) = rollen::groesse(&r.barcode, &z.einstellungen.rollen) {
                if (z.etikett.breite_mm - b).abs() > 0.05 || (z.etikett.hoehe_mm - h).abs() > 0.05 {
                    z.etikett.breite_mm = b;
                    z.etikett.hoehe_mm = h;
                    format_setzen(ui, z);
                    nach_aenderung(ui, z);
                }
                ui.set_status(format!("Rolle {} erkannt: Etikett {} × {} mm", r.barcode, kurz(b), kurz(h)).into());
            } else if rolle_nachschlagen(ui, z, &r.barcode) {
                ui.set_status(format!("Rolle {} erkannt – Maße werden in der NIIMBOT-Cloud nachgeschlagen …", r.barcode).into());
            } else {
                ui.set_status(
                    format!("Rolle {} erkannt, ihre Maße sind unbekannt – Format wählen und „Größe merken“", r.barcode).into(),
                );
            }
        }
    }
    // Bandetiketten: die Breite gibt das eingelegte Band vor (einmal je Band), die Länge bleibt
    let band = z.druckerdaten.as_ref().and_then(|d| d.band.clone());
    if let Some(b) = band.filter(|b| b.bekannt && z.einstellungen.profil.modell.ist_band()) {
        let schluessel = format!("band:{}", b.breite_mm);
        if z.rolle_gesehen.as_deref() != Some(schluessel.as_str()) {
            z.rolle_gesehen = Some(schluessel);
            if (z.etikett.breite_mm - b.breite_mm).abs() > 0.05 {
                z.etikett.breite_mm = b.breite_mm;
                format_setzen(ui, z);
                nach_aenderung(ui, z);
                ui.set_status(format!("Band {} erkannt: Etikett auf {} mm Breite gestellt", b.kurz(), kurz(b.breite_mm)).into());
            } else {
                ui.set_status(format!("Band {} erkannt", b.kurz()).into());
            }
        }
    }
    druckeranzeige_setzen(ui, z);
}

/// Maße einer unbekannten Rolle im Hintergrund in der NIIMBOT-Cloud nachschlagen (je Rolle einmal
/// je Sitzung; gesendet wird nur ihr Barcode). Gefunden: gemerkt wie mit „Größe merken“ und als
/// Format übernommen. Im Bildschirmfoto-Modus ohne Netz; dort spielt `NEEDALABEL_CLOUD=BxH`
/// bzw. `=fehler` eine Antwort vor. Ergebnis: ob nachgeschlagen wird.
fn rolle_nachschlagen(ui: &Hauptfenster, z: &mut Zustand, barcode: &str) -> bool {
    if !z.cloud_gefragt.insert(barcode.to_string()) {
        return false;
    }
    let vorgespielt = if z.schreiben { None } else { Some(std::env::var("NEEDALABEL_CLOUD").ok()) };
    if matches!(vorgespielt, Some(None)) {
        return false;
    }
    z.cloud_laeuft = Some(barcode.to_string());
    let w = ui.as_weak();
    let code = barcode.to_string();
    std::thread::spawn(move || {
        let ergebnis = match vorgespielt.flatten() {
            None => rollen::aus_cloud(&code),
            Some(t) => {
                std::thread::sleep(Duration::from_millis(400));
                t.split_once('x')
                    .and_then(|(b, h)| Some((b.parse::<f32>().ok()?, h.parse::<f32>().ok()?)))
                    .map(|(b, h)| rollen::CloudRolle { breite_mm: b, laenge_mm: h, name: "vorgespielt".into() })
                    .ok_or_else(|| "NIIMBOT-Cloud nicht erreichbar (vorgespielt)".to_string())
            }
        };
        let _ = w.upgrade_in_event_loop(move |ui| cloud_ergebnis(&ui, code, ergebnis));
    });
    true
}

/// Antwort der Cloud übernehmen (ist der Zustand gerade belegt, kurz danach)
fn cloud_ergebnis(ui: &Hauptfenster, code: String, ergebnis: Result<rollen::CloudRolle, String>) {
    let Some(z) = ZUSTAND.with(|w| w.borrow().upgrade()) else { return };
    let Ok(mut z) = z.try_borrow_mut() else {
        let w = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(ui) = w.upgrade() {
                cloud_ergebnis(&ui, code, ergebnis);
            }
        });
        return;
    };
    z.cloud_laeuft = None;
    match ergebnis {
        Ok(r) => {
            z.einstellungen.rollen.insert(code.clone(), [r.breite_mm, r.laenge_mm]);
            einstellungen_speichern(ui, &z);
            // noch dieselbe Rolle eingelegt: Format jetzt übernehmen
            let noch_da = z.druckerdaten.as_ref().and_then(|d| d.rolle.as_ref()).is_some_and(|r| r.barcode == code);
            if noch_da {
                z.rolle_gesehen = None;
                let d = z.druckerdaten.clone();
                druckerdaten_setzen(ui, &mut z, d);
            } else {
                druckeranzeige_setzen(ui, &z);
            }
            let name = if r.name.is_empty() { String::new() } else { format!(" ({})", r.name) };
            ui.set_status(
                format!("Rolle {code}{name}: {} × {} mm aus der NIIMBOT-Cloud übernommen und gemerkt", kurz(r.breite_mm), kurz(r.laenge_mm))
                    .into(),
            );
        }
        Err(e) => {
            druckeranzeige_setzen(ui, &z);
            ui.set_status(format!("Rolle {code}: {e} – bitte „Größe merken“").into());
        }
    }
}

/// Kurzzeile neben der Druckerwahl, Zeilen in den Reitern „Drucken“ und „Einstellungen“ und der Knopf „Größe merken“
fn druckeranzeige_setzen(ui: &Hauptfenster, z: &Zustand) {
    let p = &z.einstellungen.profil;
    let technik = match p.modell.druckkopf_punkte() {
        _ if p.modell.ist_band() => format!("{} dpi · Bänder 3,5 bis 12 mm", p.dpi),
        Some(k) => format!("{} dpi · Druckkopf {:.0} mm", p.dpi, k as f32 / p.dpi as f32 * 25.4),
        None => format!("{} dpi · bis {:.0} mm breit", p.dpi, p.druckbreite_mm),
    };
    let Some(d) = &z.druckerdaten else {
        ui.set_drucker_kurz(technik.into());
        ui.set_drucker_daten("".into());
        ui.set_rolle_merken_zeigen(false);
        ui.set_rolle_merken_text("".into());
        return;
    };
    let mut kurzteile = Vec::new();
    let mut zeile1 = Vec::new();
    let mut merken = None;
    if let Some(r) = &d.rolle {
        let uebrig = (r.gesamt - r.verbraucht).max(0);
        match rollen::groesse(&r.barcode, &z.einstellungen.rollen) {
            Some((b, h)) => {
                kurzteile.push(format!("Rolle {} × {} mm", kurz(b), kurz(h)));
                zeile1.push(format!("Rolle {} × {} mm", kurz(b), kurz(h)));
                if (z.etikett.breite_mm - b).abs() > 0.05 || (z.etikett.hoehe_mm - h).abs() > 0.05 {
                    merken = Some("Format weicht ab");
                }
            }
            None if z.cloud_laeuft.as_deref() == Some(r.barcode.as_str()) => {
                kurzteile.push(format!("Rolle {} (Maße werden nachgeschlagen)", r.barcode));
                zeile1.push(format!("Rolle {}", r.barcode));
                merken = Some("Maße werden gesucht …");
            }
            None => {
                kurzteile.push(format!("Rolle {} (Maße unbekannt)", r.barcode));
                zeile1.push(format!("Rolle {}", r.barcode));
                merken = Some("Maße unbekannt");
            }
        }
        if r.gesamt > 0 {
            kurzteile.push(format!("{uebrig} übrig"));
            zeile1.push(format!("{uebrig} von {} übrig", r.gesamt));
        }
        if d.papier == Some(false) {
            kurzteile.push("kein Papier".to_string());
            zeile1.push("kein Papier".to_string());
        }
    } else if p.modell.ist_band() {
        // Brother P-touch: Band und alle gemeldeten Fehler (auch „Deckel offen“)
        match &d.band {
            Some(b) => {
                kurzteile.push(format!("Band {}", b.kurz()));
                // „laminiertes Band“ → „laminiert“ (Platz im Feld „Zustand“)
                let art = b.art.strip_suffix("es Band").or(b.art.strip_suffix(" Band")).unwrap_or(&b.art);
                zeile1.push(format!("Band {} mm, {art}, {} auf {}", kurz(b.breite_mm), b.schrift, b.farbe));
                if !b.bekannt {
                    kurzteile.push("Bandbreite unbekannt".to_string());
                } else if (z.etikett.breite_mm - b.breite_mm).abs() > 0.05 {
                    kurzteile.push(format!("Etikett {} mm breit", kurz(z.etikett.breite_mm)));
                    zeile1.push(format!("Etikett ist {} mm breit", kurz(z.etikett.breite_mm)));
                }
            }
            None if !d.meldungen.iter().any(|m| m == "kein Band eingelegt") => {
                kurzteile.push("kein Band".to_string());
                zeile1.push("kein Band eingelegt".to_string());
            }
            None => {}
        }
        for m in &d.meldungen {
            kurzteile.push(m.clone());
            zeile1.push(m.clone());
        }
    } else {
        zeile1.push(
            match d.papier {
                Some(true) => "Papier eingelegt",
                Some(false) => "kein Papier",
                None => "Papier unbekannt",
            }
            .to_string(),
        );
        if d.papier == Some(false) {
            kurzteile.push("kein Papier".to_string());
        }
        if d.deckel_zu == Some(true) {
            zeile1.push("Deckel zu".to_string());
        }
        // weitere Meldungen (Clabel S1: „sucht den Etikettanfang“)
        for m in &d.meldungen {
            kurzteile.push(m.clone());
            zeile1.push(m.clone());
        }
    }
    if d.deckel_zu == Some(false) && !p.modell.ist_band() {
        kurzteile.push("Deckel offen".to_string());
        zeile1.push("Deckel offen".to_string());
    }
    let mut zeile2 = Vec::new();
    if let Some(a) = d.akku {
        kurzteile.push(format!("Akku {a} %"));
        zeile2.push(format!("Akku {a} %"));
    }
    if let Some(f) = &d.firmware {
        zeile2.push(format!("Firmware {f}"));
    }
    if let Some(n) = &d.seriennummer {
        zeile2.push(format!("Nr. {n}"));
    }
    if kurzteile.is_empty() {
        kurzteile.push(format!("{} verbunden", d.modell));
    }
    let merken = merken.filter(|_| p.modell.bluetooth_le());
    ui.set_drucker_kurz(kurzteile.join(" · ").into());
    // mit dem Merken-Hinweis ist nur Platz für die erste Zeile
    let daten = if merken.is_some() { zeile1.join(" · ") } else { format!("{}\n{}", zeile1.join(" · "), zeile2.join(" · ")) };
    ui.set_drucker_daten(daten.into());
    ui.set_rolle_merken_text(merken.unwrap_or_default().into());
    ui.set_rolle_merken_zeigen(merken.is_some());
}

/// NIIMBOT-Drucker über Bluetooth LE suchen (im Hintergrund); der erste B1 wird übernommen.
fn ble_suchen(ui: &Hauptfenster) {
    ui.set_status("Suche NIIMBOT-Drucker über Bluetooth LE …".into());
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let ergebnis = needalabel_kern::ble::suchen(Duration::from_secs(6));
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            match ergebnis {
                Ok(g) if g.is_empty() => ui.set_status(
                    "Kein NIIMBOT-Drucker gefunden – eingeschaltet und nicht mit der Handy-App verbunden?".into(),
                ),
                Ok(g) => {
                    let liste: Vec<String> = g.iter().map(|g| format!("{} ({})", g.name, g.adresse)).collect();
                    let neu = g[0].adresse != ui.get_bt_mac().trim().to_uppercase();
                    if neu {
                        ui.set_bt_mac(g[0].adresse.clone().into());
                        ui.invoke_anschluss_geaendert();
                    }
                    let uebernommen = if neu { format!(" · {} übernommen", g[0].adresse) } else { String::new() };
                    ui.set_status(format!("Gefunden: {}{uebernommen}", liste.join(", ")).into());
                }
                Err(e) => ui.set_status(format!("Bluetooth-Suche: {e}").into()),
            }
        });
    });
}

/// Auswahllisten für CUPS und USB neu füllen; das gespeicherte Ziel bleibt wählbar.
fn listen_setzen(ui: &Hauptfenster, z: &mut Zustand) {
    let a = &z.einstellungen.profil.anschluss;

    let mut cups = anschluss::cups_warteschlangen();
    if !a.cups_warteschlange.is_empty() && !cups.contains(&a.cups_warteschlange) {
        cups.insert(0, a.cups_warteschlange.clone());
    }
    let ci = cups.iter().position(|q| *q == a.cups_warteschlange).unwrap_or(0);
    let namen: Vec<SharedString> = cups.iter().map(|q| q.into()).collect();
    ui.set_cups_liste(ModelRc::new(VecModel::from(namen)));
    ui.set_cups_index(ci as i32);

    let mut usb = anschluss::usb_geraete();
    if !a.usb_geraet.is_empty() && !usb.iter().any(|(p, _)| *p == a.usb_geraet) {
        usb.insert(0, (a.usb_geraet.clone(), format!("{} (nicht vorhanden)", a.usb_geraet)));
    }
    let ui_index = usb.iter().position(|(p, _)| *p == a.usb_geraet).unwrap_or(0);
    let namen: Vec<SharedString> = usb.iter().map(|(_, n)| n.into()).collect();
    ui.set_usb_liste(ModelRc::new(VecModel::from(namen)));
    ui.set_usb_index(ui_index as i32);

    z.cups = cups;
    z.usb = usb.into_iter().map(|(p, _)| p).collect();
}

/// Alles, was vom gewählten Drucker abhängt: Liste, Hinweis, Dichtebereich, Anschlussarten
fn drucker_setzen(ui: &Hauptfenster, z: &Zustand) {
    let p = &z.einstellungen.profil;
    let m = p.modell;
    let namen: Vec<SharedString> = Modell::ALLE.iter().map(|m| m.name().into()).collect();
    ui.set_drucker_liste(ModelRc::new(VecModel::from(namen)));
    ui.set_drucker_index(m.index() as i32);
    druckeranzeige_setzen(ui, z);
    ui.set_ist_band(m.ist_band());
    ui.set_dichte_max(m.dichte_bereich().1 as i32);
    let arten = m.etikettenarten();
    // Clabel S1 mit den Wörtern der Hersteller-App (und schmaler, Platz für „Auto-Aus“)
    let namen: Vec<SharedString> = arten
        .iter()
        .map(|a| match (m, a) {
            (Modell::S1, Etikettenart::MitLuecke) => "Lückenpapier".into(),
            (Modell::S1, Etikettenart::SchwarzeMarke) => "Schwarzmarke".into(),
            (_, Etikettenart::MitLuecke) => "Etiketten mit Lücke".into(),
            _ => a.name().into(),
        })
        .collect();
    ui.set_etikettenarten(ModelRc::new(VecModel::from(namen)));
    ui.set_etikettenart(arten.iter().position(|a| *a == p.etikettenart).unwrap_or(0) as i32);
    let arten: Vec<SharedString> = m.anschlussarten().iter().map(|&a| m.anschlussart_name(a).into()).collect();
    ui.set_anschluss_arten(ModelRc::new(VecModel::from(arten)));
    ui.set_auto_aus_zeigen(m == Modell::S1);
    ui.set_auto_aus(auto_aus_index(p.auto_aus_min));
}

/// Die Anschlusssuche hat einen Weg gefunden: übernehmen, anzeigen und merken
fn anschluss_gefunden(ui: &Hauptfenster, modell: Modell, art: Anschlussart) {
    let Some(z) = ZUSTAND.with(|w| w.borrow().upgrade()) else { return };
    let frei = match z.try_borrow_mut() {
        Ok(mut z) => {
            if z.einstellungen.profil.modell == modell {
                z.einstellungen.profil.anschluss.art = art;
                let arten = modell.anschlussarten();
                ui.set_anschluss_art(arten.iter().position(|a| *a == art).unwrap_or(0) as i32);
                ui.set_verbindung_ziel(z.einstellungen.profil.verbindung().into());
                einstellungen_speichern(ui, &z);
            }
            true
        }
        Err(_) => false,
    };
    if !frei {
        let w = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(ui) = w.upgrade() {
                anschluss_gefunden(&ui, modell, art);
            }
        });
    }
}

/// Stelle der Abschaltzeit in der Auswahl (-1: unbekannt)
fn auto_aus_index(minuten: Option<u8>) -> i32 {
    minuten.and_then(|m| clabel::ABSCHALTZEITEN.iter().position(|&x| x == m)).map_or(-1, |i| i as i32)
}

/// Abschaltzeit vom Drucker: merken und anzeigen; `None` (Setzen gescheitert) zeigt wieder den
/// zuletzt bekannten Wert
fn auto_aus_melden(ui: &Hauptfenster, minuten: Option<u8>) {
    let Some(z) = ZUSTAND.with(|w| w.borrow().upgrade()) else { return };
    let frei = match z.try_borrow_mut() {
        Ok(mut z) => {
            if z.einstellungen.profil.modell == Modell::S1 {
                if minuten.is_some() {
                    z.einstellungen.profil.auto_aus_min = minuten;
                    einstellungen_speichern(ui, &z);
                }
                ui.set_auto_aus(auto_aus_index(z.einstellungen.profil.auto_aus_min));
            }
            true
        }
        Err(_) => false,
    };
    if !frei {
        let w = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(ui) = w.upgrade() {
                auto_aus_melden(&ui, minuten);
            }
        });
    }
}

/// Gespeicherte Werte in die Oberfläche.
fn anschluss_setzen(ui: &Hauptfenster, z: &mut Zustand) {
    drucker_setzen(ui, z);
    let p = &z.einstellungen.profil;
    let arten = p.modell.anschlussarten();
    ui.set_anschluss_art(arten.iter().position(|a| *a == p.anschluss.art).unwrap_or(0) as i32);
    ui.set_bt_mac(p.anschluss.bluetooth_mac.clone().into());
    ui.set_netz_adresse(p.anschluss.netz_adresse.clone().into());
    ui.set_netz_port(p.anschluss.netz_port.to_string().into());
    ui.set_verbindung_ziel(p.verbindung().into());
    ui.set_dichte(p.dichte as i32);
    ui.set_versatz(mm_text(p.versatz_y_mm));
    ui.set_band_rand(mm_text(p.band.rand_mm));
    ui.set_band_ende(if p.band.letztes_ausgeben { 0 } else { 1 });
    ui.set_band_schnittmarken(p.band.schnittmarken);
    ui.set_beim_start_verbinden(z.einstellungen.beim_start_verbinden);
    listen_setzen(ui, z);
}

/// Eingaben der Oberfläche übernehmen.
fn anschluss_lesen(ui: &Hauptfenster, z: &mut Zustand) {
    let arten = z.einstellungen.profil.modell.anschlussarten();
    let a = &mut z.einstellungen.profil.anschluss;
    a.art = arten.get(ui.get_anschluss_art().max(0) as usize).or(arten.first()).copied().unwrap_or_default();
    a.bluetooth_mac = ui.get_bt_mac().trim().to_uppercase();
    if let Some(q) = z.cups.get(ui.get_cups_index().max(0) as usize) {
        a.cups_warteschlange = q.clone();
    }
    if let Some(pfad) = z.usb.get(ui.get_usb_index().max(0) as usize) {
        a.usb_geraet = pfad.clone();
    }
    a.netz_adresse = ui.get_netz_adresse().trim().to_string();
    if let Ok(port) = ui.get_netz_port().trim().parse::<u16>() {
        a.netz_port = port;
    }
    ui.set_verbindung_ziel(z.einstellungen.profil.verbindung().into());
}

fn druckwerte_lesen(ui: &Hauptfenster, z: &mut Zustand) {
    let (dmin, dmax) = z.einstellungen.profil.modell.dichte_bereich();
    z.einstellungen.profil.dichte = ui.get_dichte().clamp(dmin as i32, dmax as i32) as u8;
    let arten = z.einstellungen.profil.modell.etikettenarten();
    if let Some(a) = arten.get(ui.get_etikettenart().max(0) as usize).or(arten.first()) {
        z.einstellungen.profil.etikettenart = *a;
    }
    if let Some(v) = zahl(&ui.get_versatz()).filter(|v| v.abs() <= 10.0) {
        z.einstellungen.profil.versatz_y_mm = v;
    }
    if z.einstellungen.profil.modell.ist_band() {
        let b = &mut z.einstellungen.profil.band;
        match zahl(&ui.get_band_rand()) {
            Some(r) if (needalabel_kern::ptouch::MIN_RAND_MM..=30.0).contains(&r) => b.rand_mm = r,
            Some(_) => {
                ui.set_band_rand(mm_text(b.rand_mm));
                ui.set_status("Rand: 2,4 bis 30 mm (weniger als 2,4 mm schafft der Drucker nicht)".into());
            }
            None => {}
        }
        b.letztes_ausgeben = ui.get_band_ende() == 0;
        b.schnittmarken = ui.get_band_schnittmarken();
    }
    z.einstellungen.beim_start_verbinden = ui.get_beim_start_verbinden();
}

/// Bild des Fensters als PPM (für die Selbstprüfung ohne Bildschirm-Werkzeug).
fn bildschirmfoto(ui: &Hauptfenster, pfad: &str) -> Result<(), String> {
    let bild = ui.window().take_snapshot().map_err(|e| e.to_string())?;
    let mut ppm = format!("P6\n{} {}\n255\n", bild.width(), bild.height()).into_bytes();
    for p in bild.as_slice() {
        ppm.extend([p.r, p.g, p.b]);
    }
    std::fs::write(pfad, ppm).map_err(|e| e.to_string())
}

/// Neues Objekt mit Vorgaben an der Stelle (x, y)
fn neues_objekt(art: &str, x: f32, y: f32) -> Objekt {
    match art {
        "rahmen" => Objekt::Rahmen(RahmenObjekt { x_mm: x, y_mm: y, breite_mm: 40.0, hoehe_mm: 20.0, staerke_mm: 0.5, merkmale: Default::default() }),
        "flaeche" => Objekt::Flaeche(FlaechenObjekt { x_mm: x, y_mm: y, breite_mm: 40.0, hoehe_mm: 20.0, grau_prozent: 50.0, merkmale: Default::default() }),
        "barcode" => Objekt::Barcode(BarcodeObjekt {
            x_mm: x,
            y_mm: y,
            inhalt: "NEEDALABEL-001".into(),
            code: Codeart::Code128,
            breite_mm: 60.0,
            hoehe_mm: 15.0,
            klartext: true,
            drehung: 0,
            merkmale: Default::default(),
        }),
        "qr" => {
            let mut q = QrObjekt::text(x, y, "https://example.org", 25.0, Fehlerkorrektur::M);
            q.typ = "url".into();
            q.felder = [("url".to_string(), "https://example.org".to_string())].into();
            Objekt::QrCode(q)
        }
        _ => Objekt::Text(TextObjekt {
            x_mm: x,
            y_mm: y,
            inhalt: "Neuer Text".into(),
            groesse_pt: 14.0,
            ausrichtung: Ausrichtung::Links,
            ..TextObjekt::default()
        }),
    }
}

/// Text, Barcode oder Bild des gewählten Objekts aus einer Tabellenspalte füllen
fn als_spalte_machen(ui: &Hauptfenster, z: &mut Zustand) {
    let Some(i) = z.auswahl else { return };
    let basis = match z.etikett.objekte.get(i) {
        Some(Objekt::Text(_)) => "Text",
        Some(Objekt::Barcode(_)) => "Code",
        Some(Objekt::Bild(_)) => "Bild",
        _ => return,
    };
    if basis == "Text" {
        let gezeigt = anzeige(ui, z);
        kasten_anlegen(z, &gezeigt, i, true);
    }
    match serie::als_spalte(&mut z.etikett, i, basis) {
        Some(name) => ui.set_status(
            format!("Kommt jetzt aus der Tabellenspalte „{name}“. Umbenennen: im Inhalt z. B. {{Artikel}} schreiben. Der bisherige Inhalt bleibt als Beispiel.").into(),
        ),
        None => ui.set_status("Kommt schon aus der Tabelle".into()),
    }
    alles_setzen(ui, z);
}

/// Alle Felder des gewählten QR-Codes aus Tabellenspalten füllen
fn qr_tabelle_machen(ui: &Hauptfenster, z: &mut Zustand) {
    let Some(i) = z.auswahl.filter(|&i| matches!(z.etikett.objekte.get(i), Some(Objekt::QrCode(_)))) else { return };
    let vorher = serie::spalten(&z.etikett).len();
    serie::qr_felder_als_spalten(&mut z.etikett, i);
    let neu = serie::spalten(&z.etikett).len() - vorher;
    ui.set_status(format!("{neu} QR-Felder kommen jetzt aus der Tabelle. Feste Werte einfach direkt ins Feld schreiben.").into());
    alles_setzen(ui, z);
}

/// Umriss eines Objekts, wie es mit den Beispielwerten gezeigt wird
fn gezeigter_umriss(e: &Etikett, o: &Objekt) -> (f32, f32, f32, f32) {
    let probe = Etikett { objekte: vec![o.clone()], beispielwerte: e.beispielwerte.clone(), ..Etikett::leer(0.0, 0.0, 0.0) };
    zeichnen::umriss(&serie::mit_beispielen(&probe).objekte[0])
}

/// Wählbare Rasterweiten in mm (Reihenfolge wie in der Auswahlliste)
const RASTER: [f32; 6] = [0.5, 1.0, 2.0, 2.5, 5.0, 10.0];
/// Abstand der kräftigeren Rasterlinien in mm (ein Vielfaches jeder Rasterweite)
const RASTER_GROB: f32 = 10.0;

/// Wert auf das nächste Vielfache von `r`
fn am_raster(v: f32, r: f32) -> f32 {
    (v / r).round() * r
}

/// Rasterweite, wenn das magnetische Raster an ist
fn raster_weite(z: &Zustand) -> Option<f32> {
    z.einstellungen.raster_an.then_some(z.einstellungen.raster_mm).filter(|r| *r > 0.0)
}

/// Versatz beim Einfügen und Duplizieren: etwa 3 mm, mit Raster ein ganzes Vielfaches davon
fn versatz(z: &Zustand) -> f32 {
    raster_weite(z).map_or(3.0, |r| r * (3.0 / r).ceil())
}

/// Verschiebt das Objekt so, dass die linke obere Ecke seines Umrisses auf dem Raster liegt.
fn an_raster_legen(e: &Etikett, o: &mut Objekt, r: f32) {
    let (ux, uy, _, _) = gezeigter_umriss(e, o);
    o.verschieben(am_raster(ux, r) - ux, am_raster(uy, r) - uy);
}

/// Rasterlinien als SVG-Pfad in mm: alle `schritt` mm, ohne die Ränder.
fn rasterlinien(breite: f32, hoehe: f32, schritt: f32) -> String {
    use std::fmt::Write;
    let mut pfad = String::new();
    let mut k = 1;
    while k as f32 * schritt < breite - 0.01 {
        let x = k as f32 * schritt;
        let _ = write!(pfad, "M{x:.2} 0L{x:.2} {hoehe:.2}");
        k += 1;
    }
    k = 1;
    while k as f32 * schritt < hoehe - 0.01 {
        let y = k as f32 * schritt;
        let _ = write!(pfad, "M0 {y:.2}L{breite:.2} {y:.2}");
        k += 1;
    }
    pfad
}

/// Rasterlinien für die gezeigte Fläche (nur neu setzen, wenn sie sich geändert haben)
fn rasterlinien_setzen(ui: &Hauptfenster, z: &Zustand) {
    let (b, h) = z.etikett.ansicht_mm();
    let fein = rasterlinien(b, h, z.einstellungen.raster_mm.max(0.5));
    if ui.get_raster_fein() != fein.as_str() {
        ui.set_raster_fein(fein.into());
    }
    let grob = rasterlinien(b, h, RASTER_GROB.max(z.einstellungen.raster_mm));
    if ui.get_raster_grob() != grob.as_str() {
        ui.set_raster_grob(grob.into());
    }
}

/// Rasterleiste aus den Einstellungen
fn raster_setzen(ui: &Hauptfenster, z: &Zustand) {
    let r = z.einstellungen.raster_mm;
    let index = (0..RASTER.len())
        .min_by(|&a, &b| (RASTER[a] - r).abs().total_cmp(&(RASTER[b] - r).abs()))
        .unwrap_or(1);
    ui.set_raster_an(z.einstellungen.raster_an);
    ui.set_raster_index(index as i32);
    ui.set_raster_mm(r);
    rasterlinien_setzen(ui, z);
}

/// Objekt nach Ziehen am Anfasser bis zur Zeigerposition (x, y). Freier Text wird skaliert,
/// Text im Feld und alle anderen Objekte ändern ihr Rechteck; gezogene Kanten rasten auf `r` mm ein.
fn groesse_aendern(e: &Etikett, g: &Griffzug, x: f32, y: f32, r: f32, frei: bool) -> Objekt {
    let (dx, dy) = (x - g.start.0, y - g.start.1);
    let d = g.objekt.drehung();
    if d == 0 {
        return groesse_aendern_gerade(e, g.nr, g.rahmen, &g.objekt, dx, dy, r, frei);
    }
    // gedreht: die gezogenen Kanten im Bild einrasten, dann am ungedrehten Objekt rechnen
    let (rx, ry, rb, rh) = g.rahmen;
    let (links, rechts, oben, unten) = griff_kanten(g.nr);
    let raster = |v: f32| if r > 0.0 { am_raster(v, r) } else { v };
    let dx = if links {
        raster(rx + dx) - rx
    } else if rechts {
        raster(rx + rb + dx) - (rx + rb)
    } else {
        0.0
    };
    let dy = if oben {
        raster(ry + dy) - ry
    } else if unten {
        raster(ry + rh + dy) - (ry + rh)
    } else {
        0.0
    };
    // Zugrichtung gegen die Drehung zurückdrehen (im Uhrzeigersinn: (x, y) → (−y, x))
    let (du, dv) = match d {
        90 => (dy, -dx),
        180 => (-dx, -dy),
        _ => (-dy, dx),
    };
    // Anfasser k des ungedrehten Objekts liegt gedreht bei k + 2 je Vierteldrehung
    let nr = (g.nr + 8 - 2 * (d / 90) as i32).rem_euclid(8);
    let mut gerade = g.objekt.clone();
    gerade.drehung_setzen(0);
    let rahmen = match &gerade {
        Objekt::QrCode(q) => (q.x_mm, q.y_mm, q.groesse_mm, q.groesse_mm),
        o => gezeigter_umriss(e, o),
    };
    let mut neu = groesse_aendern_gerade(e, nr, rahmen, &gerade, du, dv, 0.0, frei);
    neu.drehung_setzen(d);
    // der gegenüberliegende Anfasser bleibt auf dem Etikett stehen
    let k = ((g.nr + 4) % 8) as usize;
    let punkt = |(x, y, b, h): (f32, f32, f32, f32)| {
        const FX: [f32; 8] = [0.0, 0.5, 1.0, 1.0, 1.0, 0.5, 0.0, 0.0];
        const FY: [f32; 8] = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 0.5];
        (x + FX[k] * b, y + FY[k] * h)
    };
    let (ax, ay) = punkt(g.rahmen);
    let (bx, by) = punkt(gezeigter_umriss(e, &neu));
    neu.verschieben(ax - bx, ay - by);
    neu
}

/// Welche Kanten ein Anfasser bewegt: (links, rechts, oben, unten); 0 = oben links, im Uhrzeigersinn
fn griff_kanten(nr: i32) -> (bool, bool, bool, bool) {
    (matches!(nr, 0 | 6 | 7), matches!(nr, 2..=4), matches!(nr, 0..=2), matches!(nr, 4..=6))
}

/// Behält das Element beim Ziehen an den Anfassern sein Seitenverhältnis (sofern nicht mit
/// Umschalt frei)? QR-Codes sind ohnehin quadratisch, freier Text skaliert die Schrift, und ein
/// Textfeld mit automatischer Höhe richtet die Höhe nach dem Inhalt.
fn seitenverhaeltnis_beim_ziehen(o: &Objekt) -> bool {
    match o {
        Objekt::Rahmen(_) | Objekt::Flaeche(_) | Objekt::Bild(_) | Objekt::Barcode(_) => true,
        Objekt::Text(t) => t.feld_breite_mm.is_some() && t.feld_hoehe_mm.is_some(),
        Objekt::QrCode(_) => false,
    }
}

/// Größe eines ungedrehten Objekts ändern: Anfasser `nr` um (dx, dy) gezogen, `rahmen` ist der
/// Umriss beim Anfassen; gezogene Kanten rasten auf `r` mm ein (0 = gar nicht). Das
/// Seitenverhältnis bleibt, außer `frei` (Umschalttaste).
#[allow(clippy::too_many_arguments)]
fn groesse_aendern_gerade(
    e: &Etikett,
    nr: i32,
    rahmen: (f32, f32, f32, f32),
    objekt: &Objekt,
    dx: f32,
    dy: f32,
    r: f32,
    frei: bool,
) -> Objekt {
    let (rx, ry, rb, rh) = rahmen;
    let (links, rechts, oben, unten) = griff_kanten(nr);
    let raster = |v: f32| if r > 0.0 { am_raster(v, r) } else { v };
    let min = r.max(1.0);
    let (mut x0, mut y0, mut x1, mut y1) = (rx, ry, rx + rb, ry + rh);
    if links {
        x0 = raster(rx + dx).min(x1 - min);
    }
    if rechts {
        x1 = raster(rx + rb + dx).max(x0 + min);
    }
    if oben {
        y0 = raster(ry + dy).min(y1 - min);
    }
    if unten {
        y1 = raster(ry + rh + dy).max(y0 + min);
    }
    if !frei && rb > 0.0 && rh > 0.0 && seitenverhaeltnis_beim_ziehen(objekt) {
        // an der Ecke zählt die größere Änderung, an einer Kante wächst die andere Richtung mittig mit
        let a = rb / rh;
        let (w, h) = if (links || rechts) && (oben || unten) {
            let w = (x1 - x0).max((y1 - y0) * a);
            (w, w / a)
        } else if links || rechts {
            (x1 - x0, (x1 - x0) / a)
        } else {
            ((y1 - y0) * a, y1 - y0)
        };
        x0 = if links { rx + rb - w } else if rechts { rx } else { rx + (rb - w) / 2.0 };
        y0 = if oben { ry + rh - h } else if unten { ry } else { ry + (rh - h) / 2.0 };
        (x1, y1) = (x0 + w, y0 + h);
    }
    let mut o = objekt.clone();
    match &mut o {
        Objekt::Rahmen(r) => (r.x_mm, r.y_mm, r.breite_mm, r.hoehe_mm) = (x0, y0, x1 - x0, y1 - y0),
        Objekt::Flaeche(f) => (f.x_mm, f.y_mm, f.breite_mm, f.hoehe_mm) = (x0, y0, x1 - x0, y1 - y0),
        Objekt::Bild(b) => (b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm) = (x0, y0, x1 - x0, y1 - y0),
        Objekt::Barcode(b) => {
            // Klartext unter den Strichen behält seine Höhe
            let klartext = rh - b.hoehe_mm;
            (b.x_mm, b.y_mm, b.breite_mm) = (x0, y0, (x1 - x0).max(5.0));
            b.hoehe_mm = (y1 - y0 - klartext).max(2.0);
        }
        Objekt::QrCode(q) => {
            let s = if (links || rechts) && (oben || unten) {
                (x1 - x0).max(y1 - y0)
            } else if links || rechts {
                x1 - x0
            } else {
                y1 - y0
            }
            .max(5.0);
            q.groesse_mm = s;
            q.x_mm = if links { rx + rb - s } else { rx };
            q.y_mm = if oben { ry + rh - s } else { ry };
        }
        Objekt::Text(t) if t.feld_breite_mm.is_some() => {
            (t.x_mm, t.y_mm, t.feld_breite_mm) = (x0, y0, Some(x1 - x0));
            if oben || unten || t.feld_hoehe_mm.is_some() {
                t.feld_hoehe_mm = Some(y1 - y0);
            }
        }
        Objekt::Text(t) => {
            // freier Text: Schrift skalieren, gegenüberliegende Seite bleibt stehen
            let f = if oben || unten { (y1 - y0) / rh.max(0.1) } else { (x1 - x0) / rb.max(0.1) };
            t.groesse_pt = ((t.groesse_pt * f * 2.0).round() / 2.0).clamp(4.0, 300.0);
            let (ux, uy, ub, uh) = gezeigter_umriss(e, &Objekt::Text(t.clone()));
            t.x_mm += if links {
                rx + rb - (ux + ub)
            } else if rechts {
                rx - ux
            } else {
                rx + rb / 2.0 - (ux + ub / 2.0)
            };
            t.y_mm += if oben {
                ry + rh - (uy + uh)
            } else if unten {
                ry - uy
            } else {
                ry + rh / 2.0 - (uy + uh / 2.0)
            };
        }
    }
    o
}

/// Lage beim Gestalten wechseln; wechselt Hoch/Quer, bleiben alle Objekte auf der Fläche.
fn lage_setzen(ui: &Hauptfenster, z: &mut Zustand, lage: Lage) {
    if z.etikett.lage == lage {
        return;
    }
    let drehen = z.etikett.lage.ist_hoch() != lage.ist_hoch();
    z.etikett.lage = lage;
    if drehen {
        let (w, h) = z.etikett.ansicht_mm();
        for o in &mut z.etikett.objekte {
            let (x, y) = o.position();
            o.verschieben(x.clamp(0.0, (w - 2.0).max(0.0)) - x, y.clamp(0.0, (h - 2.0).max(0.0)) - y);
        }
    }
    alles_setzen(ui, z);
    let format = if quer_gezeigt(&z.etikett) { "Querformat" } else { "Hochformat" };
    let druck = match lage {
        Lage::Hoch => "gedruckt wird wie gestaltet",
        Lage::Quer => "zum Druck 90° gedreht, der linke Rand kommt zuerst aus dem Drucker",
        Lage::QuerGegen => "zum Druck 90° gedreht, der rechte Rand kommt zuerst aus dem Drucker",
    };
    ui.set_status(format!("{format}: {druck}").into());
}

/// Die Zeichenfläche zeigt das Etikett quer (breiter als hoch); bei quadratischen zählt die Lage.
/// Gleiche Regel wie `quer-gezeigt` in der Oberfläche.
fn quer_gezeigt(e: &Etikett) -> bool {
    let (b, h) = e.ansicht_mm();
    if (b - h).abs() < 0.01 { !e.lage.ist_hoch() } else { b > h }
}

/// Aktionen aus Kontextmenü, Ribbon und Tastenkürzeln
fn menue_ausfuehren(ui: &Hauptfenster, z: &mut Zustand, aktion: &str) {
    let ort = z.kontext_pos.take();
    let anzahl = z.etikett.objekte.len();
    let gewaehlt = z.auswahl.filter(|&i| i < anzahl);
    if let Some(art) = aktion.strip_prefix("neu_") {
        let (x, y) = ort.unwrap_or((10.0, 10.0));
        return hinzufuegen(ui, z, neues_objekt(art, x, y));
    }
    match (aktion, gewaehlt) {
        ("raster_alle", _) => {
            let r = raster_weite(z).unwrap_or(z.einstellungen.raster_mm.max(0.5));
            let gezeigt = anzeige(ui, z);
            let mut bewegt = 0;
            for (o, g) in z.etikett.objekte.iter_mut().zip(&gezeigt.objekte) {
                let (ux, uy, _, _) = zeichnen::umriss(g);
                let (dx, dy) = (am_raster(ux, r) - ux, am_raster(uy, r) - uy);
                if dx.abs() > 0.001 || dy.abs() > 0.001 {
                    o.verschieben(dx, dy);
                    bewegt += 1;
                }
            }
            felder_setzen(ui, z);
            nach_aenderung(ui, z);
            ui.set_status(match bewegt {
                0 => format!("Alle Objekte liegen schon auf dem {} mm-Raster", kurz(r)),
                1 => format!("1 Objekt ans {} mm-Raster gerückt", kurz(r)),
                n => format!("{n} Objekte ans {} mm-Raster gerückt", kurz(r)),
            }
            .into());
        }
        // zwischen Hoch- und Querformat der Zeichenfläche wechseln (Gestaltung um 90° drehen)
        ("umlegen", _) => lage_setzen(ui, z, if z.etikett.lage.ist_hoch() { Lage::Quer } else { Lage::Hoch }),
        ("drehrichtung", _) => {
            let neu = if z.etikett.lage == Lage::Quer { Lage::QuerGegen } else { Lage::Quer };
            if !z.etikett.lage.ist_hoch() {
                lage_setzen(ui, z, neu);
            }
        }
        ("einfuegen", _) => {
            let Some(mut o) = z.ablage.clone() else { return };
            match ort {
                Some((x, y)) => {
                    let (ux, uy, _, _) = gezeigter_umriss(&z.etikett, &o);
                    o.verschieben(x - ux, y - uy);
                }
                None => {
                    // mehrfach einfügen: jedes Mal ein Stück versetzt
                    let v = versatz(z);
                    o.verschieben(v, v);
                    z.ablage = Some(o.clone());
                }
            }
            hinzufuegen(ui, z, o);
            ui.set_status("Eingefügt".into());
        }
        (_, None) => {}
        ("kopieren", Some(i)) => {
            z.ablage = Some(z.etikett.objekte[i].clone());
            ui.set_ablage_voll(true);
            ui.set_status(format!("{} kopiert", z.etikett.objekte[i].name()).into());
        }
        ("ausschneiden", Some(i)) => {
            let o = z.etikett.objekte.remove(i);
            ui.set_status(format!("{} ausgeschnitten", o.name()).into());
            z.ablage = Some(o);
            z.auswahl = None;
            ui.set_ablage_voll(true);
            alles_setzen(ui, z);
        }
        ("duplizieren", Some(i)) => {
            let mut o = z.etikett.objekte[i].clone();
            let v = versatz(z);
            o.verschieben(v, v);
            if let Some(r) = raster_weite(z) {
                an_raster_legen(&z.etikett, &mut o, r);
            }
            z.etikett.objekte.insert(i + 1, o);
            z.auswahl = Some(i + 1);
            alles_setzen(ui, z);
            ui.set_status("Dupliziert".into());
        }
        ("loeschen", Some(i)) => {
            let o = z.etikett.objekte.remove(i);
            z.auswahl = None;
            alles_setzen(ui, z);
            ui.set_status(format!("{} gelöscht", listenname(&o)).into());
        }
        ("umbenennen", Some(i)) => {
            ui.set_umbenennen_index(i as i32);
            ui.set_status("Neuen Namen eingeben, Eingabetaste übernimmt, Esc bricht ab (leer: automatischer Name)".into());
        }
        ("ausblenden", Some(i)) => {
            let m = z.etikett.objekte[i].merkmale_mut();
            m.ausgeblendet = !m.ausgeblendet;
            let aus = m.ausgeblendet;
            let name = listenname(&z.etikett.objekte[i]);
            alles_setzen(ui, z);
            ui.set_status(
                if aus { format!("{name} ausgeblendet – wird weder angezeigt noch gedruckt") } else { format!("{name} wieder eingeblendet") }
                    .into(),
            );
        }
        ("sperren", Some(i)) => {
            let m = z.etikett.objekte[i].merkmale_mut();
            m.gesperrt = !m.gesperrt;
            let zu = m.gesperrt;
            let name = listenname(&z.etikett.objekte[i]);
            alles_setzen(ui, z);
            ui.set_status(
                if zu {
                    format!("{name} gesperrt – auf der Fläche nicht mehr anklickbar, in der Objektliste weiter wählbar")
                } else {
                    format!("{name} entsperrt")
                }
                .into(),
            );
        }
        ("vorn" | "ganz_vorn" | "hinten" | "ganz_hinten", Some(i)) => {
            let ziel = match aktion {
                "vorn" => (i + 1).min(anzahl - 1),
                "ganz_vorn" => anzahl - 1,
                "hinten" => i.saturating_sub(1),
                _ => 0,
            };
            let o = z.etikett.objekte.remove(i);
            z.etikett.objekte.insert(ziel, o);
            z.auswahl = Some(ziel);
            alles_setzen(ui, z);
        }
        ("mitte_waagerecht" | "mitte_senkrecht" | "mitte_beide" | "rand_links" | "rand_rechts" | "rand_oben" | "rand_unten", Some(i)) => {
            let (w, h) = z.etikett.ansicht_mm();
            let (ux, uy, ub, uh) = zeichnen::umriss(&anzeige(ui, z).objekte[i]);
            let (dx, dy) = match aktion {
                "mitte_waagerecht" => ((w - ub) / 2.0 - ux, 0.0),
                "mitte_senkrecht" => (0.0, (h - uh) / 2.0 - uy),
                "mitte_beide" => ((w - ub) / 2.0 - ux, (h - uh) / 2.0 - uy),
                "rand_links" => (-ux, 0.0),
                "rand_rechts" => (w - ub - ux, 0.0),
                "rand_oben" => (0.0, -uy),
                _ => (0.0, h - uh - uy),
            };
            z.etikett.objekte[i].verschieben(dx, dy);
            felder_setzen(ui, z);
            nach_aenderung(ui, z);
        }
        ("drehen_rechts" | "drehen_links", Some(i)) => {
            // die sichtbare Mitte bleibt stehen (Text, Barcode, QR-Code drehen sonst um ihren Anker)
            let mitte = |e: &Etikett, o: &Objekt| {
                let (x, y, b, h) = gezeigter_umriss(e, o);
                (x + b / 2.0, y + h / 2.0)
            };
            let vorher = mitte(&z.etikett, &z.etikett.objekte[i]);
            z.etikett.objekte[i].drehen(aktion == "drehen_rechts");
            let nachher = mitte(&z.etikett, &z.etikett.objekte[i]);
            let o = &mut z.etikett.objekte[i];
            o.verschieben(vorher.0 - nachher.0, vorher.1 - nachher.1);
            let text = match drehung_text(o) {
                Some(d) => format!("{} gedreht: {d}", o.name()),
                None => format!("{} gedreht: Breite und Höhe getauscht", o.name()),
            };
            felder_setzen(ui, z);
            liste_setzen(ui, z);
            nach_aenderung(ui, z);
            ui.set_status(text.into());
        }
        ("einpassen" | "originalgroesse", Some(i)) => {
            let ansicht = z.etikett.ansicht_mm();
            let Objekt::Bild(b) = &mut z.etikett.objekte[i] else { return };
            let text = match aktion {
                "einpassen" => {
                    bild_einpassen(b, ansicht);
                    "Aufs Etikett eingepasst".into()
                }
                _ => match zeichnen::bild_originalgroesse(b) {
                    Some((ob, oh)) => {
                        (b.breite_mm, b.hoehe_mm) = (ob, oh);
                        format!("Originalgröße {} × {} mm – nur der Teil auf dem Etikett wird gedruckt", kurz(ob), kurz(oh))
                    }
                    None => return,
                },
            };
            felder_setzen(ui, z);
            liste_setzen(ui, z);
            nach_aenderung(ui, z);
            ui.set_status(text.into());
        }
        ("tabelle", Some(i)) => {
            if matches!(z.etikett.objekte[i], Objekt::QrCode(_)) {
                qr_tabelle_machen(ui, z);
            } else {
                als_spalte_machen(ui, z);
            }
        }
        _ => {}
    }
}

/// Bild wählen und einbetten: neues Bild-Objekt oder (`ersetzen`) das gewählte Bild tauschen.
/// PDF einsetzen: neu auf das Etikett eingepasst, oder als Ersatz im gewählten Bild-Objekt
fn pdf_einsetzen(ui: &Hauptfenster, z: &mut Zustand, daten: String, seiten: &[(f32, f32)], name: &str, ersetzen: bool) {
    let (sb, sh) = seiten[0];
    let info = format!(
        "{} Seite{}, {} × {} mm",
        seiten.len(),
        if seiten.len() == 1 { "" } else { "n" },
        kurz(sb),
        kurz(sh)
    );
    let ansicht = z.etikett.ansicht_mm();
    if ersetzen {
        let Some(Objekt::Bild(b)) = z.auswahl.and_then(|i| z.etikett.objekte.get_mut(i)) else { return };
        b.daten = daten;
        if !serie::hat_platzhalter(&b.datei) {
            b.datei.clear();
        }
        (b.seite, b.drehung, b.seitenverhaeltnis, b.darstellung) = (0, 0, true, Bilddarstellung::Strich);
        b.hoehe_mm = b.breite_mm * sh / sb;
        ui.set_status(format!("PDF „{name}“ eingesetzt ({info})").into());
        felder_setzen(ui, z);
        liste_setzen(ui, z);
        nach_aenderung(ui, z);
        return;
    }
    let mut b = BildObjekt { daten, ..BildObjekt::neu(0.0, 0.0, sb, sh) };
    bild_einpassen(&mut b, ansicht);
    hinzufuegen(ui, z, Objekt::Bild(b));
    ui.set_status(
        format!(
            "PDF „{name}“ eingefügt ({info}). Größer ziehen und verschieben – gedruckt wird nur, was auf dem Etikett liegt."
        )
        .into(),
    );
}

fn bild_dialog(w: slint::Weak<Hauptfenster>, z: Rc<RefCell<Zustand>>, ersetzen: bool, ort: Option<(f32, f32)>) {
    let ordner = dialog_ordner(&z.borrow());
    let _ = slint::spawn_local(async move {
        let Some(datei) = rfd::AsyncFileDialog::new()
            .set_title(if ersetzen { "Bild oder PDF ersetzen" } else { "Bild oder PDF einfügen" })
            .set_directory(&ordner)
            .add_filter(
                "Bilder, SVG und PDF",
                &["png", "jpg", "jpeg", "bmp", "gif", "webp", "svg", "pdf", "PNG", "JPG", "JPEG", "SVG", "PDF"],
            )
            .add_filter("PDF", &["pdf", "PDF"])
            .add_filter("SVG-Grafik", &["svg", "SVG"])
            .pick_file()
            .await
        else {
            return;
        };
        let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
        let pfad = datei.path().to_path_buf();
        z.letzter_ordner = pfad.parent().map(Path::to_path_buf);
        let geladen = match bild_laden(&pfad) {
            Ok(x) => x,
            Err(e) => return ui.set_status(format!("Nicht geladen: {e}").into()),
        };
        let name = pfad.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (daten, pb, ph, strich, groesse) = match geladen {
            Geladen::Raster { daten, b, h, strich } => (daten, b as f32, h as f32, strich, format!("{b} × {h} Pixel")),
            Geladen::Svg { daten, b, h, strich } => (daten, b, h, strich, "Vektorgrafik".to_string()),
            Geladen::Pdf { daten, seiten } => return pdf_einsetzen(&ui, &mut z, daten, &seiten, &name, ersetzen),
        };
        let darstellung = if strich { Bilddarstellung::Strich } else { Bilddarstellung::Graustufen };
        let art = if strich { "Strich" } else { "Graustufen" };
        if ersetzen {
            let Some(Objekt::Bild(b)) = z.auswahl.and_then(|i| z.etikett.objekte.get_mut(i)) else { return };
            b.daten = daten;
            if !serie::hat_platzhalter(&b.datei) {
                b.datei.clear();
            }
            b.darstellung = darstellung;
            b.seite = 0;
            if let Some(a) = zeichnen::bild_seitenverhaeltnis(b).filter(|_| b.seitenverhaeltnis) {
                b.hoehe_mm = b.breite_mm / a;
            }
            ui.set_status(format!("Bild „{name}“ eingesetzt ({groesse}, {art})").into());
            felder_setzen(&ui, &z);
            liste_setzen(&ui, &z);
            nach_aenderung(&ui, &mut z);
        } else {
            let (eb, eh) = z.etikett.ansicht_mm();
            let (ox, oy) = ort.unwrap_or((10.0, 10.0));
            let max_b = (eb - 20.0).clamp(10.0, 40.0);
            let max_h = (eh - 20.0).clamp(10.0, 40.0);
            let f = (max_b / pb).min(max_h / ph);
            let runden = |v: f32| ((v * 2.0).round() / 2.0).max(2.0);
            let o = Objekt::Bild(BildObjekt { daten, darstellung, ..BildObjekt::neu(ox, oy, runden(pb * f), runden(ph * f)) });
            hinzufuegen(&ui, &mut z, o);
            ui.set_status(format!("Bild „{name}“ eingefügt ({groesse}, Druck als {art})").into());
        }
    });
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = Hauptfenster::new()?;

    // Selbstprüfung: NEEDALABEL_FOTO=bild.ppm [NEEDALABEL_REITER=0..4] [NEEDALABEL_ART=0..3]
    // [NEEDALABEL_FRAGE=1 zeigt die Löschrückfrage] [NEEDALABEL_INFO=1 zeigt den Info-Dialog]
    // [NEEDALABEL_SYMBOLE=Suche zeigt die Symbolbibliothek]
    // startet ohne gespeicherte Einstellungen, verbindet kein Bluetooth und schreibt nichts.
    let foto = std::env::var("NEEDALABEL_FOTO").ok();
    let mut einstellungen =
        if foto.is_some() { Einstellungen::default() } else { Einstellungen::laden(&einstellungen_pfad()) };
    if foto.is_some() {
        einstellungen.beim_start_verbinden = false;
        // NEEDALABEL_DRUCKER=0..3 wählt den Drucker (0 = D530 Pro, 1 = B1, 2 = PT-P300BT, 3 = Clabel S1)
        if let Some(m) = std::env::var("NEEDALABEL_DRUCKER").ok().and_then(|m| m.parse().ok()) {
            einstellungen.drucker_waehlen(Modell::aus_index(m));
        }
        if let Some(art) = std::env::var("NEEDALABEL_ART").ok().and_then(|a| a.parse().ok()) {
            einstellungen.profil.anschluss.art = Anschlussart::aus_index(art);
        }
        if let Some(r) = std::env::var("NEEDALABEL_REITER").ok().and_then(|r| r.parse().ok()) {
            ui.set_reiter(r);
        }
        // NEEDALABEL_RASTER=mm schaltet das magnetische Raster ein
        if let Some(r) = std::env::var("NEEDALABEL_RASTER").ok().and_then(|r| r.replace(',', ".").parse::<f32>().ok()) {
            einstellungen.raster_an = true;
            einstellungen.raster_mm = r;
        }
        // NEEDALABEL_MENUE=x,y öffnet das Kontextmenü wie ein Rechtsklick an der Stelle (mm)
        if let Some((x, y)) = std::env::var("NEEDALABEL_MENUE").ok().and_then(|t| {
            let (x, y) = t.split_once(',')?;
            Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))
        }) {
            let w = ui.as_weak();
            slint::Timer::single_shot(Duration::from_millis(900), move || {
                if let Some(ui) = w.upgrade() {
                    ui.invoke_menue_zeigen(x, y);
                }
            });
        }
        // NEEDALABEL_LISTENMENUE=Zeile öffnet das Menü wie ein Rechtsklick auf die Zeile der Objektliste
        if let Some(zeile) = std::env::var("NEEDALABEL_LISTENMENUE").ok().and_then(|t| t.trim().parse::<i32>().ok()) {
            let w = ui.as_weak();
            slint::Timer::single_shot(Duration::from_millis(900), move || {
                if let Some(ui) = w.upgrade() {
                    ui.invoke_listen_menue_zeigen(zeile);
                }
            });
        }
        // NEEDALABEL_SYMBOLE=Suche (auch leer) öffnet die Symbolbibliothek, NEEDALABEL_BEREICH=0..4
        if let Ok(suche) = std::env::var("NEEDALABEL_SYMBOLE") {
            let w = ui.as_weak();
            slint::Timer::single_shot(Duration::from_millis(500), move || {
                if let Some(ui) = w.upgrade() {
                    if let Some(b) = std::env::var("NEEDALABEL_BEREICH").ok().and_then(|b| b.parse().ok()) {
                        ui.invoke_symbol_bereich_setzen(b);
                    }
                    ui.set_symbol_suche(suche.clone().into());
                    ui.invoke_symbol_suchen(suche.into());
                    ui.invoke_symbole_oeffnen();
                }
            });
        }
        if std::env::var("NEEDALABEL_INFO").is_ok() {
            let w = ui.as_weak();
            slint::Timer::single_shot(Duration::from_millis(800), move || {
                if let Some(ui) = w.upgrade() {
                    ui.invoke_info_zeigen();
                }
            });
        }
        if std::env::var("NEEDALABEL_FRAGE").is_ok() {
            let w = ui.as_weak();
            slint::Timer::single_shot(Duration::from_millis(800), move || {
                if let Some(ui) = w.upgrade() {
                    ui.set_vorlage_titel("Versand 100 × 150".into());
                    ui.invoke_loeschen_fragen();
                }
            });
        }
    }

    // Druckerdienst: Meldungen laufen über die Ereignisschleife in die Oberfläche
    let w = ui.as_weak();
    let dienst = Druckerdienst::starten(move |m| {
        let _ = w.upgrade_in_event_loop(move |ui| match m {
            Meldung::Zustand(zs) => {
                ui.set_verbindung_stufe(stufe_zahl(zs.stufe));
                ui.set_verbindung_text(zs.text.into());
                ui.set_verbindung_aktiv(zs.aktiv);
            }
            Meldung::Fortschritt { text, anteil } => {
                ui.set_status(text.into());
                ui.set_fortschritt(anteil);
            }
            Meldung::Info(text) => ui.set_status(text.into()),
            Meldung::Druckerdaten(d) => druckerdaten_melden(&ui, d.map(|d| *d)),
            Meldung::AutoAus(m) => auto_aus_melden(&ui, m),
            Meldung::Anschluss { modell, art } => anschluss_gefunden(&ui, modell, art),
            Meldung::Fertig(ergebnis) => {
                ui.set_druckt(false);
                ui.set_serie_laeuft(false);
                ui.set_fortschritt(-1.0);
                ui.set_status(match ergebnis {
                    Ok(t) => t.into(),
                    Err(e) => format!("Fehler: {e}").into(),
                });
            }
        });
    });

    let titel: Vec<SharedString> = qrdaten::TYPEN.iter().map(|t| t.titel.into()).collect();
    ui.set_qr_typen(ModelRc::new(VecModel::from(titel)));
    // Gestaltet und gezeigt wird in der Auflösung des gewählten Druckers
    zeichnen::dpi_setzen(einstellungen.profil.dpi as f32);
    let modell = einstellungen.profil.modell;
    // Erstes Etikett: das Beispiel für den D530, ein leeres Etikett im üblichen Format sonst
    let start = match modell {
        Modell::D530Pro => Etikett::beispiel(),
        _ => {
            let f = einstellungen.profil.startformat();
            Etikett { lage: f.lage, ..Etikett::leer(f.breite_mm, f.hoehe_mm, f.luecke_mm) }
        }
    };
    let z = Rc::new(RefCell::new(Zustand {
        etikett: start.clone(),
        datei: None,
        gespeichert: start,
        auswahl: None,
        zieh_start: None,
        einstellungen,
        vorlagen: vorlagen_laden(modell),
        cups: Vec::new(),
        usb: Vec::new(),
        dienst,
        schreiben: foto.is_none(),
        serie: None,
        vorschau_zeile: None,
        abbruch: Arc::new(AtomicBool::new(false)),
        letzter_ordner: None,
        letzte_vorlage: None,
        serie_veraltet: false,
        ablage: None,
        kontext_pos: None,
        griff: None,
        druckerdaten: None,
        rolle_gesehen: None,
        cloud_gefragt: Default::default(),
        cloud_laeuft: None,
    }));
    ZUSTAND.with(|w| *w.borrow_mut() = Rc::downgrade(&z));
    {
        let mut z = z.borrow_mut();
        if foto.is_some() {
            // Selbstprüfung: NEEDALABEL_ETIKETT=datei.json [NEEDALABEL_AUSWAHL=Index]
            if let Some(e) = std::env::var("NEEDALABEL_ETIKETT")
                .ok()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| Etikett::aus_json(&t).ok())
            {
                z.gespeichert = e.clone();
                z.etikett = e;
            }
            z.auswahl = std::env::var("NEEDALABEL_AUSWAHL")
                .ok()
                .and_then(|i| i.parse().ok())
                .filter(|&i| i < z.etikett.objekte.len());
        }
        format_setzen(&ui, &z);
        raster_setzen(&ui, &z);
        alles_setzen(&ui, &mut z);
        // Selbstprüfung: NEEDALABEL_PDF=datei.pdf fügt ein PDF ein wie über den Dialog,
        // NEEDALABEL_ANSICHT=0..8 wählt die Zoomstufe (4 = eingepasst)
        if let Some(p) = std::env::var("NEEDALABEL_PDF").ok().filter(|_| foto.is_some()) {
            match bild_laden(Path::new(&p)) {
                Ok(Geladen::Pdf { daten, seiten }) => pdf_einsetzen(&ui, &mut z, daten, &seiten, &p, false),
                Ok(Geladen::Raster { .. } | Geladen::Svg { .. }) => eprintln!("{p} ist kein PDF"),
                Err(e) => eprintln!("{e}"),
            }
        }
        if let Some(i) = std::env::var("NEEDALABEL_ANSICHT").ok().and_then(|i| i.parse().ok()).filter(|_| foto.is_some()) {
            ui.set_ansicht_index(i);
        }
        // Selbstprüfung: NEEDALABEL_AKTION=mitte_beide[;…] führt Menüaktionen am gewählten Objekt aus;
        // dazu „schieben:dx,dy“ (mm) und „massstab:Prozent“
        if let Some(aktionen) = std::env::var("NEEDALABEL_AKTION").ok().filter(|_| foto.is_some()) {
            for a in aktionen.split(';') {
                let a = a.trim();
                if let Some((dx, dy)) = a.strip_prefix("schieben:").and_then(|t| t.split_once(',')) {
                    if let (Some(i), Some(dx), Some(dy)) = (z.auswahl, zahl(dx), zahl(dy)) {
                        z.etikett.objekte[i].verschieben(dx, dy);
                        alles_setzen(&ui, &mut z);
                    }
                } else if let Some(m) = a.strip_prefix("massstab:") {
                    ui.set_feld_massstab(m.into());
                    massstab_uebernehmen(&ui, &mut z);
                    felder_setzen(&ui, &z);
                } else {
                    menue_ausfuehren(&ui, &mut z, a);
                }
            }
        }
        if let Some(t) = std::env::var("NEEDALABEL_TABELLE").ok().filter(|_| foto.is_some()) {
            tabelle_laden(&ui, &mut z, Path::new(&t), true);
            z.vorschau_zeile = std::env::var("NEEDALABEL_ZEILE").ok().and_then(|i| i.parse().ok());
            serie_setzen(&ui, &z);
            vorschau_setzen(&ui, &z);
        }
        vorlagen_setzen(&ui, &z, 0);
        anschluss_setzen(&ui, &mut z);
        let p = z.einstellungen.profil.clone();
        if foto.is_some() {
            // die Selbstprüfung belegt kein Bluetooth: nur den gewählten anderen Weg prüfen
            if p.anschluss.art != Anschlussart::Bluetooth {
                z.dienst.senden(Befehl::Verbinden(p));
            }
        } else if z.einstellungen.beim_start_verbinden {
            // alle Anschlüsse des Druckers durchprobieren, den zuletzt benutzten zuerst
            z.dienst.senden(Befehl::Suchen(p));
        }
    }

    // Hilfsmakro: Rückruf mit Zugriff auf Fenster und Zustand
    macro_rules! rueckruf {
        ($setzer:ident, |$ui:ident, $z:ident $(, $a:ident)*| $rumpf:block) => {{
            let w = ui.as_weak();
            let z = z.clone();
            ui.$setzer(move |$($a),*| {
                let $ui = w.unwrap();
                #[allow(unused_mut)]
                let mut $z = z.borrow_mut();
                $rumpf
            });
        }};
    }

    // ---------- Arbeitsfläche ----------
    rueckruf!(on_klick, |ui, z, x, y| {
        z.kontext_pos = None;
        let gezeigt = anzeige(&ui, &z);
        z.auswahl = objekt_unter(&z, &gezeigt, x, y);
        z.zieh_start = z.auswahl.map(|i| {
            let (px, py) = z.etikett.objekte[i].position();
            let (ux, uy, _, _) = zeichnen::umriss(&gezeigt.objekte[i]);
            (px, py, ux - px, uy - py)
        });
        felder_setzen(&ui, &z);
        auswahl_setzen(&ui, &z);
    });
    rueckruf!(on_ziehen, |ui, z, dx, dy| {
        if z.auswahl.and_then(|i| z.etikett.objekte.get(i)).is_some_and(Objekt::gesperrt) {
            return;
        }
        if let (Some(i), Some((sx, sy, vx, vy))) = (z.auswahl, z.zieh_start) {
            // mit Raster rastet die linke obere Umrissecke ein, sonst die Position auf 0,5 mm
            let (zx, zy) = match raster_weite(&z) {
                Some(r) => (am_raster(sx + dx + vx, r) - vx, am_raster(sy + dy + vy, r) - vy),
                None => (am_raster(sx + dx, 0.5), am_raster(sy + dy, 0.5)),
            };
            let (x, y) = z.etikett.objekte[i].position();
            z.etikett.objekte[i].verschieben(zx - x, zy - y);
            lage_felder_setzen(&ui, &z);
            vorschau_setzen(&ui, &z);
        }
    });
    rueckruf!(on_objekt_loeschen, |ui, z, i| {
        let i = i.max(0) as usize;
        if i < z.etikett.objekte.len() {
            z.auswahl = Some(i);
            menue_ausfuehren(&ui, &mut z, "loeschen");
        }
    });
    rueckruf!(on_objekt_waehlen, |ui, z, i| {
        z.auswahl = Some(i as usize).filter(|&i| i < z.etikett.objekte.len());
        z.kontext_pos = None;
        z.zieh_start = None;
        felder_setzen(&ui, &z);
        auswahl_setzen(&ui, &z);
    });
    rueckruf!(on_objekt_umschalten, |ui, z, i, was| {
        let i = i.max(0) as usize;
        if i < z.etikett.objekte.len() {
            z.auswahl = Some(i);
            menue_ausfuehren(&ui, &mut z, &was);
        }
    });
    rueckruf!(on_objekt_umbenennen, |ui, z, i, name| {
        ui.set_umbenennen_index(-1);
        let Some(o) = z.etikett.objekte.get_mut(i.max(0) as usize) else { return };
        let mut neu = name.trim().to_string();
        // den automatischen Namen unverändert bestätigt: kein fester Name
        if neu == beschreibung(o) {
            neu.clear();
        }
        if o.merkmale().name == neu {
            return;
        }
        o.merkmale_mut().name = neu.clone();
        let text = if neu.is_empty() { format!("Eigener Name entfernt: {}", listenname(o)) } else { format!("Umbenannt in „{neu}“") };
        liste_setzen(&ui, &z);
        nach_aenderung(&ui, &mut z);
        ui.set_status(text.into());
    });
    rueckruf!(on_objekt_verschieben, |ui, z, von, nach| {
        let anzahl = z.etikett.objekte.len();
        let (von, nach) = (von.max(0) as usize, (nach.max(0) as usize).min(anzahl.saturating_sub(1)));
        if von >= anzahl || von == nach {
            return;
        }
        let o = z.etikett.objekte.remove(von);
        z.etikett.objekte.insert(nach, o);
        z.auswahl = Some(nach);
        alles_setzen(&ui, &mut z);
        ui.set_status(
            match nach {
                0 => "Ganz nach hinten gelegt".to_string(),
                n if n + 1 == anzahl => "Ganz nach vorn gelegt".to_string(),
                n => format!("Ebene {} von {anzahl} (von hinten gezählt)", n + 1),
            }
            .into(),
        );
    });
    rueckruf!(on_eigenschaft_geaendert, |ui, z| {
        felder_lesen(&ui, &mut z);
        liste_setzen(&ui, &z);
        ui.set_feld_aus_tabelle(z.auswahl.and_then(|i| z.etikett.objekte.get(i)).is_some_and(aus_tabelle));
        nach_aenderung(&ui, &mut z);
    });
    rueckruf!(on_text_feld_umschalten, |ui, z| {
        let Some(i) = z.auswahl else { return };
        if ui.get_feld_kasten() {
            let gezeigt = anzeige(&ui, &z);
            kasten_anlegen(&mut z, &gezeigt, i, false);
        } else if let Some(Objekt::Text(t)) = z.etikett.objekte.get_mut(i) {
            // zurück zum Ankerpunkt je nach Ausrichtung
            if let Some(b) = t.feld_breite_mm.take() {
                t.x_mm += match t.ausrichtung {
                    Ausrichtung::Links => 0.0,
                    Ausrichtung::Mitte => b / 2.0,
                    Ausrichtung::Rechts => b,
                };
                t.feld_hoehe_mm = None;
            }
        }
        felder_setzen(&ui, &z);
        nach_aenderung(&ui, &mut z);
    });
    rueckruf!(on_als_spalte, |ui, z| {
        als_spalte_machen(&ui, &mut z);
    });
    rueckruf!(on_qr_aus_tabelle, |ui, z| {
        qr_tabelle_machen(&ui, &mut z);
    });
    rueckruf!(on_reiter_gewechselt, |ui, z| {
        if ui.get_reiter() != REITER_SERIE {
            z.vorschau_zeile = None;
        } else if z.serie.is_some() {
            serie_aktualisieren(&ui, &mut z);
        }
        nach_aenderung(&ui, &mut z);
    });

    // ---------- Einfügen und Anordnen ----------
    rueckruf!(on_text_einfuegen, |ui, z| {
        hinzufuegen(&ui, &mut z, neues_objekt("text", 10.0, 10.0));
    });
    rueckruf!(on_rahmen_einfuegen, |ui, z| {
        hinzufuegen(&ui, &mut z, neues_objekt("rahmen", 10.0, 10.0));
    });
    rueckruf!(on_flaeche_einfuegen, |ui, z| {
        hinzufuegen(&ui, &mut z, neues_objekt("flaeche", 10.0, 10.0));
    });
    rueckruf!(on_barcode_einfuegen, |ui, z| {
        hinzufuegen(&ui, &mut z, neues_objekt("barcode", 10.0, 10.0));
    });
    rueckruf!(on_qr_einfuegen, |ui, z| {
        hinzufuegen(&ui, &mut z, neues_objekt("qr", 10.0, 10.0));
    });
    symbole::einrichten(&ui, &z, hinzufuegen);

    // ---------- Kontextmenü, Tasten, Anfasser ----------
    rueckruf!(on_rechtsklick, |ui, z, x, y| {
        let gezeigt = anzeige(&ui, &z);
        z.auswahl = objekt_unter(&z, &gezeigt, x, y);
        z.kontext_pos = Some((x, y));
        z.zieh_start = None;
        felder_setzen(&ui, &z);
        auswahl_setzen(&ui, &z);
    });
    info_setzen(&ui);
    ui.on_link_oeffnen(|url| {
        if let Err(e) = extern_oeffnen(Path::new(url.as_str())) {
            eprintln!("{url} lässt sich nicht öffnen: {e}");
        }
    });
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_menue(move |aktion| {
            // Dateidialoge brauchen den Zustand frei (sie laufen asynchron weiter)
            match aktion.as_str() {
                "neu_bild" | "bild_ersetzen" => {
                    let ort = z.borrow_mut().kontext_pos.take();
                    return bild_dialog(w.clone(), z.clone(), aktion == "bild_ersetzen", ort);
                }
                _ => {}
            }
            let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
            menue_ausfuehren(&ui, &mut z, &aktion);
        });
    }
    rueckruf!(on_schieben, |ui, z, dx, dy| {
        let Some(i) = z.auswahl.filter(|&i| i < z.etikett.objekte.len()) else { return };
        if z.etikett.objekte[i].gesperrt() {
            ui.set_status(format!("{} ist gesperrt – zum Verschieben erst entsperren", listenname(&z.etikett.objekte[i])).into());
            return;
        }
        match raster_weite(&z) {
            Some(r) => {
                // ein Rasterschritt, mit Umschalt bis zur nächsten kräftigen Linie (10 mm)
                let schritt = if dx.abs() >= 5.0 || dy.abs() >= 5.0 { RASTER_GROB.max(r) } else { r };
                let (ux, uy, _, _) = zeichnen::umriss(&anzeige(&ui, &z).objekte[i]);
                let neu_x = if dx != 0.0 { am_raster(ux + schritt * dx.signum(), r) } else { ux };
                let neu_y = if dy != 0.0 { am_raster(uy + schritt * dy.signum(), r) } else { uy };
                z.etikett.objekte[i].verschieben(neu_x - ux, neu_y - uy);
            }
            None => z.etikett.objekte[i].verschieben(dx, dy),
        }
        lage_felder_setzen(&ui, &z);
        nach_aenderung(&ui, &mut z);
    });
    rueckruf!(on_massstab_geaendert, |ui, z| {
        massstab_uebernehmen(&ui, &mut z);
    });
    rueckruf!(on_raster_geaendert, |ui, z| {
        let index = (ui.get_raster_index().max(0) as usize).min(RASTER.len() - 1);
        z.einstellungen.raster_an = ui.get_raster_an();
        z.einstellungen.raster_mm = RASTER[index];
        einstellungen_speichern(&ui, &z);
        raster_setzen(&ui, &z);
        ui.set_status(
            if z.einstellungen.raster_an {
                format!("Magnetisches Raster {} mm an", kurz(z.einstellungen.raster_mm))
            } else {
                "Magnetisches Raster aus".into()
            }
            .into(),
        );
    });
    rueckruf!(on_griff_start, |ui, z, nr, x, y| {
        let Some(i) = z.auswahl.filter(|&i| i < z.etikett.objekte.len() && !z.etikett.objekte[i].gesperrt() && !z.etikett.objekte[i].ausgeblendet()) else { return };
        let objekt = z.etikett.objekte[i].clone();
        let gezeigt = anzeige(&ui, &z);
        let rahmen = match &objekt {
            Objekt::QrCode(q) if q.drehung == 0 => (q.x_mm, q.y_mm, q.groesse_mm, q.groesse_mm),
            _ => zeichnen::umriss(&gezeigt.objekte[i]),
        };
        z.griff = Some(Griffzug { nr, index: i, start: (x, y), rahmen, objekt });
    });
    rueckruf!(on_griff_ziehen, |ui, z, x, y, frei| {
        let r = raster_weite(&z).unwrap_or(0.5);
        let Some(g) = z.griff.as_ref() else { return };
        let (index, neu) = (g.index, groesse_aendern(&z.etikett, g, x, y, r, frei));
        let text = match &neu {
            Objekt::Text(t) if t.feld_breite_mm.is_none() => format!("Schrift {} pt", kurz(t.groesse_pt)),
            Objekt::QrCode(q) => format!("QR-Code {} mm", kurz(q.groesse_mm)),
            o => {
                let (_, _, b, h) = zeichnen::umriss(o);
                let art = match (seitenverhaeltnis_beim_ziehen(o), frei) {
                    (false, _) => "",
                    (true, false) => " · Seitenverhältnis fest (Umschalt: frei)",
                    (true, true) => " · frei",
                };
                format!("{} × {} mm{art}", kurz(b), kurz(h))
            }
        };
        if index < z.etikett.objekte.len() {
            z.etikett.objekte[index] = neu;
        }
        ui.set_status(text.into());
        vorschau_setzen(&ui, &z);
    });
    rueckruf!(on_griff_ende, |ui, z| {
        if z.griff.take().is_some() {
            liste_setzen(&ui, &z);
            felder_setzen(&ui, &z);
            nach_aenderung(&ui, &mut z);
        }
    });
    rueckruf!(on_qr_typ_gewaehlt, |ui, z, i| {
        let Some(q) = gewaehltes_qr(&mut z) else { return };
        let t = &qrdaten::TYPEN[(i.max(0) as usize).min(qrdaten::TYPEN.len() - 1)];
        if t.schluessel == q.typ {
            return;
        }
        // freier Text bleibt erhalten, wenn man wieder auf „Text“ geht
        if q.typ == "text" {
            q.felder.entry("text".into()).or_insert_with(|| q.inhalt.clone());
        }
        q.typ = t.schluessel.into();
        if let Some(fk) = t.fehlerkorrektur {
            q.fehlerkorrektur = fk;
        }
        q.inhalt = qrdaten::inhalt_von(q).unwrap_or_default();
        let q = q.clone();
        qr_maske_setzen(&ui, &q);
        ui.set_feld_fehler(q.fehlerkorrektur.index() as i32);
        liste_setzen(&ui, &z);
        nach_aenderung(&ui, &mut z);
    });
    rueckruf!(on_qr_feld_geaendert, |ui, z, i, wert, roh| {
        let Some(q) = gewaehltes_qr(&mut z) else { return };
        let t = qrdaten::typ(&q.typ).unwrap_or(&qrdaten::TYPEN[0]);
        let Some(feld) = t.felder.get(i.max(0) as usize) else { return };
        let wert = match feld.art {
            _ if roh => wert.to_string(),
            Feldart::Auswahl(liste) => {
                let n: usize = wert.parse().unwrap_or(0);
                liste.get(n).map(|(_, w)| w.to_string()).unwrap_or_default()
            }
            _ => wert.to_string(),
        };
        q.felder.insert(feld.schluessel.into(), wert);
        let pruefung = qrdaten::inhalt_von(q);
        q.inhalt = pruefung.clone().unwrap_or_default();
        let mit_tabelle = q.felder.values().any(|w| serie::hat_platzhalter(w));
        ui.set_status(match pruefung {
            _ if mit_tabelle => "QR-Code mit Tabellenfeldern – geprüft wird je Datensatz".into(),
            Ok(_) => "QR-Inhalt gültig".into(),
            Err(e) => format!("QR-Code: {e}").into(),
        });
        liste_setzen(&ui, &z);
        ui.set_feld_aus_tabelle(z.auswahl.and_then(|i| z.etikett.objekte.get(i)).is_some_and(aus_tabelle));
        nach_aenderung(&ui, &mut z);
    });
    rueckruf!(on_loeschen, |ui, z| {
        if let Some(i) = z.auswahl.take() {
            z.etikett.objekte.remove(i);
            alles_setzen(&ui, &mut z);
        }
    });
    rueckruf!(on_nach_vorn, |ui, z| {
        if let Some(i) = z.auswahl.filter(|&i| i + 1 < z.etikett.objekte.len()) {
            z.etikett.objekte.swap(i, i + 1);
            z.auswahl = Some(i + 1);
            alles_setzen(&ui, &mut z);
        }
    });
    rueckruf!(on_nach_hinten, |ui, z| {
        if let Some(i) = z.auswahl.filter(|&i| i > 0) {
            z.etikett.objekte.swap(i, i - 1);
            z.auswahl = Some(i - 1);
            alles_setzen(&ui, &mut z);
        }
    });

    // ---------- Datei ----------
    // Neu und Öffnen fragen bei ungespeicherten Änderungen nach; Speichern ohne bekannte Datei
    // fragt nach dem Namen
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_neu(move || {
            let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
            if z.etikett != z.gespeichert {
                return ui.invoke_verwerfen_fragen("neu".into());
            }
            neu_anlegen(&ui, &mut z);
        });
    }
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_oeffnen(move || {
            let geaendert = z.try_borrow().is_ok_and(|z| z.etikett != z.gespeichert);
            match w.upgrade() {
                Some(ui) if geaendert => ui.invoke_verwerfen_fragen("oeffnen".into()),
                _ => oeffnen_dialog(w.clone(), z.clone()),
            }
        });
    }
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_speichern(move || {
            let Some(pfad) = z.try_borrow().ok().and_then(|z| z.datei.clone()) else {
                return speichern_dialog(w.clone(), z.clone());
            };
            let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
            speichern_in(&ui, &mut z, &pfad);
        });
    }
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_speichern_unter(move || speichern_dialog(w.clone(), z.clone()));
    }
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_verwerfen(move |aktion| match aktion.as_str() {
            "oeffnen" => oeffnen_dialog(w.clone(), z.clone()),
            "beenden" => {
                if let Ok(mut z) = z.try_borrow_mut() {
                    z.gespeichert = z.etikett.clone();
                }
                let _ = slint::quit_event_loop();
            }
            _ => {
                let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
                neu_anlegen(&ui, &mut z);
            }
        });
    }
    {
        // Schließen mit ungespeicherten Änderungen: erst nachfragen
        let w = ui.as_weak();
        let z = z.clone();
        ui.window().on_close_requested(move || {
            let offen = z.try_borrow().is_ok_and(|z| z.schreiben && z.etikett != z.gespeichert);
            match w.upgrade() {
                Some(ui) if offen => {
                    ui.invoke_verwerfen_fragen("beenden".into());
                    slint::CloseRequestResponse::KeepWindowShown
                }
                _ => slint::CloseRequestResponse::HideWindow,
            }
        });
    }

    // ---------- Format und Vorlagen ----------
    rueckruf!(on_vorlage_gewaehlt, |ui, z, i| {
        vorlage_markieren(&ui, &z, i.max(0) as usize);
    });
    rueckruf!(on_vorlage_anwenden, |ui, z| {
        let i = ui.get_vorlage_index().max(0) as usize;
        match z.vorlagen.get(i) {
            Some(&Vorlage::Format { breite_mm, hoehe_mm, luecke_mm }) => {
                z.etikett.breite_mm = breite_mm;
                z.etikett.hoehe_mm = hoehe_mm;
                z.etikett.luecke_mm = luecke_mm;
                format_setzen(&ui, &z);
                vorschau_setzen(&ui, &z);
                ui.set_status(format!("Format {} × {} mm übernommen, Objekte bleiben", kurz(breite_mm), kurz(hoehe_mm)).into());
            }
            Some(Vorlage::Eigene { name, etikett, .. }) => {
                let meldung = format!("Vorlage „{name}“ geladen");
                z.etikett = etikett.clone();
                z.auswahl = None;
                format_setzen(&ui, &z);
                alles_setzen(&ui, &mut z);
                ui.set_status(meldung.into());
            }
            None => {}
        }
    });
    rueckruf!(on_vorlage_speichern, |ui, z| {
        let Some(name) = dateiname(&ui.get_vorlage_name()) else {
            ui.set_status("Bitte einen Namen für die Vorlage eingeben".into());
            return;
        };
        let pfad = vorlagen_ordner().join(format!("{name}.json"));
        let gab_es = pfad.exists();
        let ergebnis = std::fs::create_dir_all(vorlagen_ordner())
            .and_then(|_| std::fs::write(&pfad, z.etikett.als_json()));
        match ergebnis {
            Ok(()) => {
                z.vorlagen = vorlagen_laden(z.einstellungen.profil.modell);
                let i = z.vorlagen.iter().position(|v| matches!(v, Vorlage::Eigene { name: n, .. } if *n == name));
                vorlagen_setzen(&ui, &z, i.unwrap_or(0));
                ui.set_vorlage_name("".into());
                let wie = if gab_es { "überschrieben" } else { "gespeichert" };
                ui.set_status(format!("Vorlage „{name}“ {wie}: {}", pfad.display()).into());
            }
            Err(e) => ui.set_status(format!("Vorlage nicht gespeichert: {e}").into()),
        }
    });
    rueckruf!(on_vorlage_loeschen, |ui, z| {
        let i = ui.get_vorlage_index().max(0) as usize;
        let Some(Vorlage::Eigene { name, pfad, .. }) = z.vorlagen.get(i) else { return };
        let meldung = match std::fs::remove_file(pfad) {
            Ok(()) => format!("Vorlage „{name}“ gelöscht"),
            Err(e) => format!("Vorlage „{name}“ nicht gelöscht: {e}"),
        };
        z.vorlagen = vorlagen_laden(z.einstellungen.profil.modell);
        vorlagen_setzen(&ui, &z, i.saturating_sub(1));
        ui.set_status(meldung.into());
    });
    rueckruf!(on_format_uebernehmen, |ui, z| {
        let modell = z.einstellungen.profil.modell;
        let [bmin, bmax, hmin, hmax] = modell.formatgrenzen();
        if let (Some(b), Some(h), Some(l)) = (
            zahl(&ui.get_format_b())
                .filter(|v| *v >= bmin && *v <= bmax)
                .filter(|v| !modell.ist_band() || needalabel_kern::ptouch::band(*v).is_some()),
            zahl(&ui.get_format_h()).filter(|v| *v >= hmin && *v <= hmax),
            zahl(&ui.get_format_luecke()).filter(|v| *v >= 0.0),
        ) {
            z.etikett.breite_mm = b;
            z.etikett.hoehe_mm = h;
            z.etikett.luecke_mm = l;
            vorschau_setzen(&ui, &z);
            ui.set_status(format!("Format {} × {} mm, Lücke {} mm", kurz(b), kurz(h), kurz(l)).into());
        } else if modell.ist_band() {
            ui.set_status("Format ungültig (Bandbreite 3,5, 6, 9 oder 12 mm, Länge 25–500 mm)".into());
        } else {
            ui.set_status(format!("Format ungültig (Breite {}–{} mm, Höhe {}–{} mm)", kurz(bmin), kurz(bmax), kurz(hmin), kurz(hmax)).into());
        }
    });

    // ---------- Drucken und Verbindung ----------
    rueckruf!(on_auto_aus_gewaehlt, |ui, z, i| {
        let Some(&minuten) = clabel::ABSCHALTZEITEN.get(i.max(0) as usize) else { return };
        anschluss_lesen(&ui, &mut z);
        ui.set_status(format!("stelle Auto-Aus am Drucker auf {minuten} min (über Bluetooth) …").into());
        z.dienst.senden(Befehl::AutoAus { profil: z.einstellungen.profil.clone(), minuten });
    });
    rueckruf!(on_druck_einstellungen_geaendert, |ui, z| {
        druckwerte_lesen(&ui, &mut z);
        einstellungen_speichern(&ui, &z);
    });
    rueckruf!(on_anschluss_geaendert, |ui, z| {
        let vorher = z.einstellungen.profil.anschluss.clone();
        anschluss_lesen(&ui, &mut z);
        einstellungen_speichern(&ui, &z);
        let jetzt = z.einstellungen.profil.anschluss.clone();
        if !vorher.gleiches_ziel(&jetzt) {
            // Bluetooth nur auf Wunsch belegen (sonst ist der Drucker für die Handy-App gesperrt)
            if jetzt.art != Anschlussart::Bluetooth || ui.get_verbindung_aktiv() {
                z.dienst.senden(Befehl::Verbinden(z.einstellungen.profil.clone()));
            } else {
                z.dienst.senden(Befehl::Trennen);
            }
        }
    });
    rueckruf!(on_drucker_gewaehlt, |ui, z| {
        let m = Modell::aus_index(ui.get_drucker_index().max(0) as usize);
        if m == z.einstellungen.profil.modell {
            return;
        }
        // Eingaben und Etikettformat des bisherigen Druckers sichern, seine Verbindung freigeben
        anschluss_lesen(&ui, &mut z);
        druckwerte_lesen(&ui, &mut z);
        let e = &z.etikett;
        let bisher = Etikettformat { breite_mm: e.breite_mm, hoehe_mm: e.hoehe_mm, luecke_mm: e.luecke_mm, lage: e.lage };
        z.einstellungen.profil.format = Some(bisher);
        z.dienst.senden(Befehl::Trennen);
        z.einstellungen.drucker_waehlen(m);
        zeichnen::dpi_setzen(z.einstellungen.profil.dpi as f32);
        // Etikett im Format, das zu diesem Drucker gehört (so, wie es dort eingelegt ist)
        let f = z.einstellungen.profil.startformat();
        z.etikett.breite_mm = f.breite_mm;
        z.etikett.hoehe_mm = f.hoehe_mm;
        z.etikett.luecke_mm = f.luecke_mm;
        z.etikett.lage = f.lage;
        z.druckerdaten = None;
        z.rolle_gesehen = None;
        einstellungen_speichern(&ui, &z);
        anschluss_setzen(&ui, &mut z);
        z.vorlagen = vorlagen_laden(m);
        vorlagen_setzen(&ui, &z, 0);
        format_setzen(&ui, &z);
        nach_aenderung(&ui, &mut z);
        // Gleich verbinden: alle Anschlüsse des Druckers durchprobieren, den zuletzt benutzten
        // zuerst; man sieht sofort, ob er erreichbar ist, und bekommt seine Daten
        let p = z.einstellungen.profil.clone();
        ui.set_status(format!("Drucker: {} · suche Anschluss …", m.name()).into());
        if z.schreiben {
            z.dienst.senden(Befehl::Suchen(p));
        } else if p.anschluss.art != Anschlussart::Bluetooth {
            // (die Selbstprüfung belegt kein Bluetooth)
            z.dienst.senden(Befehl::Verbinden(p));
        }
    });
    rueckruf!(on_rolle_merken, |ui, z| {
        let Some(r) = z.druckerdaten.as_ref().and_then(|d| d.rolle.clone()) else { return };
        let (b, h) = (z.etikett.breite_mm, z.etikett.hoehe_mm);
        z.einstellungen.rollen.insert(r.barcode.clone(), [b, h]);
        einstellungen_speichern(&ui, &z);
        druckeranzeige_setzen(&ui, &z);
        ui.set_status(format!("Rolle {}: {} × {} mm gemerkt", r.barcode, kurz(b), kurz(h)).into());
    });
    rueckruf!(on_verbinden_umschalten, |ui, z| {
        if ui.get_verbindung_aktiv() {
            z.dienst.senden(Befehl::Trennen);
        } else {
            anschluss_lesen(&ui, &mut z);
            einstellungen_speichern(&ui, &z);
            z.dienst.senden(Befehl::Suchen(z.einstellungen.profil.clone()));
        }
    });
    rueckruf!(on_listen_aktualisieren, |ui, z| {
        anschluss_lesen(&ui, &mut z);
        if z.einstellungen.profil.modell.bluetooth_le() {
            ble_suchen(&ui);
            return;
        }
        listen_setzen(&ui, &mut z);
        ui.set_status(format!(
            "Gefunden: {} Druckerwarteschlange(n), {} USB-Drucker",
            anschluss::cups_warteschlangen().len(),
            anschluss::usb_geraete().len()
        ).into());
    });
    rueckruf!(on_status_abfragen, |ui, z| {
        anschluss_lesen(&ui, &mut z);
        ui.set_status(format!("Frage ab: {} …", z.einstellungen.profil.verbindung()).into());
        z.dienst.senden(Befehl::Abfragen(z.einstellungen.profil.clone()));
    });
    rueckruf!(on_drucken, |ui, z| {
        anschluss_lesen(&ui, &mut z);
        druckwerte_lesen(&ui, &mut z);
        ui.set_druckt(true);
        ui.set_fortschritt(0.0);
        z.dienst.senden(Befehl::Drucken {
            etikett: anzeige(&ui, &z),
            profil: z.einstellungen.profil.clone(),
            anzahl: ui.get_anzahl().max(1) as u32,
            titel: "Etikett".into(),
        });
    });
    rueckruf!(on_testetikett_drucken, |ui, z| {
        anschluss_lesen(&ui, &mut z);
        druckwerte_lesen(&ui, &mut z);
        let e = &z.etikett;
        let p = &z.einstellungen.profil;
        let test = if p.modell.ist_band() {
            testetikett::bandetikett(e.breite_mm, e.hoehe_mm, p, &testetikett::jetzt())
        } else {
            testetikett::testetikett(e.breite_mm, e.hoehe_mm, e.luecke_mm, p, &testetikett::jetzt())
        };
        ui.set_druckt(true);
        ui.set_fortschritt(0.0);
        z.dienst.senden(Befehl::Drucken {
            etikett: test,
            profil: z.einstellungen.profil.clone(),
            anzahl: 1,
            titel: format!("Testetikett {} × {} mm", kurz(e.breite_mm), kurz(e.hoehe_mm)),
        });
    });

    // Datensätze nach Änderungen gebündelt neu füllen
    let takt = slint::Timer::default();
    {
        let w = ui.as_weak();
        let z = z.clone();
        takt.start(slint::TimerMode::Repeated, Duration::from_millis(250), move || {
            let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
            if z.serie_veraltet {
                serie_aktualisieren(&ui, &mut z);
                if z.vorschau_zeile.is_some() {
                    vorschau_setzen(&ui, &z);
                    hinweis_setzen(&ui, &z);
                }
            }
        });
    }

    // ---------- Bilder ----------
    // Dialoge laufen asynchron, die Oberfläche bleibt bedienbar
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_bild_einfuegen(move || bild_dialog(w.clone(), z.clone(), false, None));
    }
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_bild_waehlen(move || bild_dialog(w.clone(), z.clone(), true, None));
    }

    // ---------- Seriendruck ----------
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_vorlage_erstellen(move || {
            let (w, z) = (w.clone(), z.clone());
            let (ordner, name) = {
                let zz = z.borrow();
                let ui = w.unwrap();
                let name = dateiname(&ui.get_vorlage_name()).unwrap_or_else(|| "Seriendruck".into());
                (dialog_ordner(&zz), name)
            };
            let _ = slint::spawn_local(async move {
                let Some(datei) = rfd::AsyncFileDialog::new()
                    .set_title("Excel-Vorlage für den Seriendruck speichern")
                    .set_directory(&ordner)
                    .set_file_name(format!("{name}.xlsx"))
                    .add_filter("Excel-Arbeitsmappe", &["xlsx"])
                    .add_filter("CSV (Semikolon)", &["csv"])
                    .save_file()
                    .await
                else {
                    return;
                };
                let mut pfad = datei.path().to_path_buf();
                if !matches!(pfad.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref(), Some("xlsx" | "csv")) {
                    pfad.set_extension("xlsx");
                }
                let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
                serie::beispiele_aufraeumen(&mut z.etikett);
                let titel = pfad.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                match tabelle::vorlage_schreiben(&pfad, &z.etikett, &titel) {
                    Ok(()) => {
                        z.letzter_ordner = pfad.parent().map(Path::to_path_buf);
                        z.letzte_vorlage = Some(pfad.clone());
                        if z.serie.is_none() {
                            ui.set_tabellen_datei(pfad.display().to_string().into());
                        }
                        ui.set_status(format!("Vorlage gespeichert: {} – ausfüllen, speichern, dann „Tabelle öffnen“", pfad.display()).into());
                    }
                    Err(e) => ui.set_status(format!("Vorlage nicht gespeichert: {e}").into()),
                }
            });
        });
    }
    {
        let w = ui.as_weak();
        let z = z.clone();
        ui.on_tabelle_oeffnen(move || {
            let (w, z) = (w.clone(), z.clone());
            let ordner = dialog_ordner(&z.borrow());
            let _ = slint::spawn_local(async move {
                let Some(datei) = rfd::AsyncFileDialog::new()
                    .set_title("Ausgefüllte Tabelle öffnen")
                    .set_directory(&ordner)
                    .add_filter("Tabellen", &tabelle::ENDUNGEN)
                    .add_filter("Alle Dateien", &["*"])
                    .pick_file()
                    .await
                else {
                    return;
                };
                let (Some(ui), Ok(mut z)) = (w.upgrade(), z.try_borrow_mut()) else { return };
                tabelle_laden(&ui, &mut z, datei.path(), true);
            });
        });
    }
    rueckruf!(on_tabelle_neu_laden, |ui, z| {
        let Some(pfad) = z.serie.as_ref().and_then(|s| s.tabelle.pfad.clone()) else { return };
        let zeile = z.vorschau_zeile;
        tabelle_laden(&ui, &mut z, &pfad, false);
        z.vorschau_zeile = zeile.filter(|&i| z.serie.as_ref().is_some_and(|s| i < s.saetze.len()));
        serie_setzen(&ui, &z);
        vorschau_setzen(&ui, &z);
    });
    rueckruf!(on_tabelle_bearbeiten, |ui, z| {
        let pfad = z.serie.as_ref().and_then(|s| s.tabelle.pfad.clone()).or_else(|| z.letzte_vorlage.clone());
        let Some(pfad) = pfad else { return };
        ui.set_status(match extern_oeffnen(&pfad) {
            Ok(()) => format!("Geöffnet: {} – nach dem Speichern „Neu einlesen“", pfad.display()).into(),
            Err(e) => format!("Kein Programm zum Öffnen gefunden: {e}").into(),
        });
    });
    rueckruf!(on_serie_auswahl, |ui, z, art| {
        let Some(s) = z.serie.as_mut() else { return };
        s.gewaehlt = s
            .saetze
            .iter()
            .map(|d| d.druckbar() && art != 0 && (art == 1 || d.gefuellt.warnungen.is_empty()))
            .collect();
        serie_setzen(&ui, &z);
    });
    rueckruf!(on_datenzeile_umschalten, |ui, z, i, an| {
        let Some(s) = z.serie.as_mut() else { return };
        if let (Some(g), Some(d)) = (s.gewaehlt.get_mut(i as usize), s.saetze.get(i as usize)) {
            *g = an && d.druckbar();
        }
        serie_setzen(&ui, &z);
    });
    rueckruf!(on_datenzeile_zeigen, |ui, z, i| {
        let i = i.max(0) as usize;
        z.vorschau_zeile = if z.vorschau_zeile == Some(i) { None } else { Some(i) };
        if let (Some(i), Some(s)) = (z.vorschau_zeile, z.serie.as_ref()) {
            let d = &s.saetze[i];
            let mut m: Vec<String> = d.gefuellt.fehler.iter().chain(&d.gefuellt.warnungen).chain(&d.gefuellt.hinweise).cloned().collect();
            if m.is_empty() {
                m.push("in Ordnung".into());
            }
            ui.set_status(format!("Vorschau Zeile {}: {}", d.zeile, m.join(" · ")).into());
        } else {
            ui.set_status("Vorschau mit den Beispielwerten".into());
        }
        serie_setzen(&ui, &z);
        vorschau_setzen(&ui, &z);
        hinweis_setzen(&ui, &z);
    });
    rueckruf!(on_serie_testdruck, |ui, z| {
        serie_aktualisieren(&ui, &mut z);
        let teile = serie_teile(&z, Some(ui.get_test_anzahl().clamp(1, 3) as usize));
        if teile.is_empty() {
            return ui.set_status("Keine druckbaren Datensätze gewählt".into());
        }
        anschluss_lesen(&ui, &mut z);
        druckwerte_lesen(&ui, &mut z);
        z.abbruch = Arc::new(AtomicBool::new(false));
        ui.set_druckt(true);
        ui.set_serie_laeuft(true);
        ui.set_fortschritt(0.0);
        z.dienst.senden(Befehl::Serie {
            teile,
            profil: z.einstellungen.profil.clone(),
            titel: "Testdruck".into(),
            abbruch: z.abbruch.clone(),
        });
    });
    rueckruf!(on_serie_drucken, |ui, z| {
        serie_aktualisieren(&ui, &mut z);
        let teile = serie_teile(&z, None);
        if teile.is_empty() {
            return ui.set_status("Keine druckbaren Datensätze gewählt".into());
        }
        anschluss_lesen(&ui, &mut z);
        druckwerte_lesen(&ui, &mut z);
        z.abbruch = Arc::new(AtomicBool::new(false));
        ui.set_druckt(true);
        ui.set_serie_laeuft(true);
        ui.set_fortschritt(0.0);
        z.dienst.senden(Befehl::Serie {
            teile,
            profil: z.einstellungen.profil.clone(),
            titel: "Seriendruck".into(),
            abbruch: z.abbruch.clone(),
        });
    });
    rueckruf!(on_serie_abbrechen, |ui, z| {
        z.abbruch.store(true, Ordering::Relaxed);
        ui.set_status("Wird nach dem laufenden Datensatz abgebrochen …".into());
    });

    if let Some(pfad) = foto {
        // NEEDALABEL_DRUCKERDATEN=1 (bekannte Rolle) bzw. 2 (unbekannte Rolle) spielt Daten eines
        // verbundenen B1 ein, 3 (9-mm-Band) bzw. 4 (kein Band, Deckel offen) die eines PT-P300BT,
        // 5 (bereit) bzw. 6 (Deckel offen, kein Papier) die eines Clabel S1, ohne Bluetooth
        if let Some(art) = std::env::var("NEEDALABEL_DRUCKERDATEN").ok().and_then(|i| i.parse::<u8>().ok()) {
            let w = ui.as_weak();
            slint::Timer::single_shot(Duration::from_millis(1000), move || {
                let Some(ui) = w.upgrade() else { return };
                if art >= 5 {
                    let s = needalabel_kern::clabel::Status(if art == 5 { 0 } else { 0x05 });
                    ui.set_verbindung_stufe(if s.bereit() { 2 } else { 3 });
                    ui.set_verbindung_aktiv(true);
                    druckerdaten_melden(
                        &ui,
                        Some(Druckerdaten {
                            modell: "Clabel S1".into(),
                            firmware: Some("V1.2-20260626".into()),
                            akku: Some(80),
                            papier: Some(!s.kein_papier()),
                            deckel_zu: Some(!s.deckel_offen()),
                            ..Default::default()
                        }),
                    );
                    auto_aus_melden(&ui, Some(30));
                    return;
                }
                if art >= 3 {
                    let mut roh = [0u8; 32];
                    roh[..5].copy_from_slice(&[0x80, 0x20, 0x42, 0x30, 0x72]);
                    if art == 3 {
                        (roh[10], roh[11], roh[24], roh[25]) = (9, 0x01, 0x06, 0x08);
                    } else {
                        (roh[8], roh[9]) = (0x01, 0x10);
                    }
                    let s = needalabel_kern::ptouch::Status::aus(&roh).expect("gültiger Status");
                    ui.set_verbindung_stufe(if art == 3 { 2 } else { 3 });
                    ui.set_verbindung_aktiv(true);
                    druckerdaten_melden(
                        &ui,
                        Some(Druckerdaten {
                            modell: format!("Brother {}", s.modellname()),
                            papier: Some(s.band_eingelegt()),
                            deckel_zu: Some(!s.deckel_offen()),
                            band: s.band(),
                            meldungen: s.fehler(),
                            ..Default::default()
                        }),
                    );
                    return;
                }
                let rolle = needalabel_kern::niimbot::Rfid {
                    vorhanden: true,
                    barcode: if art == 2 { "12345678".into() } else { "10262260".into() },
                    seriennummer: "PZ1G328306000147".into(),
                    gesamt: 276,
                    verbraucht: 45,
                    art: 1,
                    ..Default::default()
                };
                ui.set_verbindung_stufe(2);
                ui.set_verbindung_aktiv(true);
                druckerdaten_melden(
                    &ui,
                    Some(Druckerdaten {
                        modell: "NIIMBOT B1".into(),
                        seriennummer: Some("G500000000".into()),
                        firmware: Some("5.20".into()),
                        hardware: Some("5.10".into()),
                        akku: Some(100),
                        papier: Some(true),
                        deckel_zu: Some(true),
                        rolle: Some(rolle),
                        ..Default::default()
                    }),
                );
            });
        }
        // NEEDALABEL_UMSCHALTEN=0..1 wählt nach dem Start einen anderen Drucker wie in der Reiterleiste
        if let Some(i) = std::env::var("NEEDALABEL_UMSCHALTEN").ok().and_then(|i| i.parse::<i32>().ok()) {
            let w = ui.as_weak();
            slint::Timer::single_shot(Duration::from_millis(600), move || {
                if let Some(ui) = w.upgrade() {
                    ui.set_drucker_index(i);
                    ui.invoke_drucker_gewaehlt();
                }
            });
        }
        let w = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(2500), move || {
            if let Some(ui) = w.upgrade() {
                if let Err(e) = bildschirmfoto(&ui, &pfad) {
                    eprintln!("Bildschirmfoto: {e}");
                }
            }
            let _ = slint::quit_event_loop();
        });
    }

    ui.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zug(objekt: Objekt, nr: i32) -> Griffzug {
        let rahmen = match &objekt {
            Objekt::QrCode(q) if q.drehung == 0 => (q.x_mm, q.y_mm, q.groesse_mm, q.groesse_mm),
            o => zeichnen::umriss(o),
        };
        Griffzug { nr, index: 0, start: (0.0, 0.0), rahmen, objekt }
    }

    #[test]
    fn groesse_an_anfassern() {
        let e = Etikett::leer(100.0, 150.0, 3.0);
        // Rahmen unten rechts um 10 × 5 mm größer, auf 0,5 mm gerastert
        let mut g = zug(neues_objekt("rahmen", 10.0, 10.0), 4);
        let Objekt::Rahmen(r) = groesse_aendern(&e, &g, 10.2, 4.9, 0.5, true) else { panic!() };
        assert_eq!((r.x_mm, r.y_mm, r.breite_mm, r.hoehe_mm), (10.0, 10.0, 50.0, 25.0));
        // oben links: Ecke wandert, gegenüberliegende Ecke bleibt; nie kleiner als 1 mm
        g.nr = 0;
        let Objekt::Rahmen(r) = groesse_aendern(&e, &g, 100.0, 100.0, 0.5, true) else { panic!() };
        assert_eq!((r.x_mm + r.breite_mm, r.y_mm + r.hoehe_mm, r.breite_mm), (50.0, 30.0, 1.0));
        // QR-Code bleibt quadratisch, links oben gezogen: rechte untere Ecke fest
        let g = zug(neues_objekt("qr", 10.0, 10.0), 0);
        let Objekt::QrCode(q) = groesse_aendern(&e, &g, -5.0, -2.0, 0.5, false) else { panic!() };
        assert_eq!((q.groesse_mm, q.x_mm + q.groesse_mm, q.y_mm + q.groesse_mm), (30.0, 35.0, 35.0));
        // freier Text: Schrift wächst mit, linke obere Ecke bleibt
        let g = zug(neues_objekt("text", 10.0, 10.0), 4);
        let (_, _, _, h) = g.rahmen;
        let Objekt::Text(t) = groesse_aendern(&e, &g, 0.0, h, 0.5, false) else { panic!() };
        assert!((t.groesse_pt - 28.0).abs() <= 1.0, "{}", t.groesse_pt);
        let (ux, uy, ..) = zeichnen::umriss(&Objekt::Text(t));
        assert!((ux - 10.0).abs() < 0.3 && (uy - 10.0).abs() < 0.3, "{ux} {uy}");
    }

    #[test]
    fn seitenverhaeltnis_fest_ausser_mit_umschalt() {
        let e = Etikett::leer(100.0, 150.0, 3.0);
        // Rahmen 40 × 20: Ecke unten rechts um 10 nach rechts → 50 × 25, mit Umschalt 50 × 20
        let g = zug(neues_objekt("rahmen", 10.0, 10.0), 4);
        let Objekt::Rahmen(r) = groesse_aendern(&e, &g, 10.0, 0.0, 0.5, false) else { panic!() };
        assert_eq!((r.x_mm, r.y_mm, r.breite_mm, r.hoehe_mm), (10.0, 10.0, 50.0, 25.0));
        let Objekt::Rahmen(r) = groesse_aendern(&e, &g, 10.0, 0.0, 0.5, true) else { panic!() };
        assert_eq!((r.breite_mm, r.hoehe_mm), (50.0, 20.0));
        // Ecke oben links: die rechte untere Ecke bleibt stehen
        let g = zug(neues_objekt("flaeche", 10.0, 10.0), 0);
        let Objekt::Flaeche(f) = groesse_aendern(&e, &g, -8.0, 0.0, 0.5, false) else { panic!() };
        assert_eq!((f.x_mm, f.y_mm, f.breite_mm, f.hoehe_mm), (2.0, 6.0, 48.0, 24.0));
        // Barcode: Striche und Klartext wachsen gemeinsam, der Klartext behält seine Höhe
        let b = neues_objekt("barcode", 10.0, 10.0);
        let (_, _, rb, rh) = gezeigter_umriss(&e, &b);
        let Objekt::Barcode(bb) = groesse_aendern(&e, &zug(b, 3), rb * 0.5, 0.0, 0.0, false) else { panic!() };
        let neu = gezeigter_umriss(&e, &Objekt::Barcode(bb));
        assert!((neu.3 - rh * 1.5).abs() < 0.3, "{rh} → {}", neu.3);
        // Textfeld mit fester Höhe proportional, mit automatischer Höhe nur die Breite
        let mut t = neues_objekt("text", 10.0, 10.0);
        if let Objekt::Text(t) = &mut t {
            (t.feld_breite_mm, t.feld_hoehe_mm) = (Some(40.0), Some(10.0));
        }
        let Objekt::Text(tt) = groesse_aendern(&e, &zug(t.clone(), 3), 20.0, 0.0, 0.5, false) else { panic!() };
        assert_eq!((tt.feld_breite_mm, tt.feld_hoehe_mm), (Some(60.0), Some(15.0)));
        if let Objekt::Text(t) = &mut t {
            t.feld_hoehe_mm = None;
        }
        let Objekt::Text(tt) = groesse_aendern(&e, &zug(t, 3), 20.0, 0.0, 0.5, false) else { panic!() };
        assert_eq!((tt.feld_breite_mm, tt.feld_hoehe_mm), (Some(60.0), None));
    }

    #[test]
    fn gedrehte_objekte_skalieren() {
        let e = Etikett::leer(100.0, 150.0, 3.0);
        // QR-Code 90° gedreht, unten rechts gezogen: wird größer, linke obere Ecke im Bild bleibt
        let mut qr = neues_objekt("qr", 40.0, 40.0);
        qr.drehung_setzen(90);
        let vorher = gezeigter_umriss(&e, &qr);
        let Objekt::QrCode(q) = groesse_aendern(&e, &zug(qr.clone(), 4), 6.0, 6.0, 0.5, false) else { panic!() };
        assert_eq!(q.drehung, 90);
        let nachher = gezeigter_umriss(&e, &Objekt::QrCode(q));
        assert!(nachher.2 > vorher.2 + 4.0, "{vorher:?} → {nachher:?}");
        assert!((nachher.0 - vorher.0).abs() < 0.01 && (nachher.1 - vorher.1).abs() < 0.01, "{vorher:?} → {nachher:?}");
        // Barcode 90° gedreht: die rechte Kante im Bild ist die Strichhöhe; die linke bleibt stehen
        let mut b = neues_objekt("barcode", 40.0, 40.0);
        b.drehung_setzen(90);
        let vorher = gezeigter_umriss(&e, &b);
        let Objekt::Barcode(bb) = groesse_aendern(&e, &zug(b, 3), 5.0, 0.0, 0.5, true) else { panic!() };
        assert!((bb.hoehe_mm - 20.0).abs() < 0.01, "{}", bb.hoehe_mm);
        let nachher = gezeigter_umriss(&e, &Objekt::Barcode(bb));
        assert!((nachher.0 - vorher.0).abs() < 0.01 && (nachher.2 - vorher.2 - 5.0).abs() < 0.01, "{vorher:?} → {nachher:?}");
    }

    #[test]
    fn bild_skaliert_proportional_und_dreht() {
        let e = Etikett::leer(100.0, 150.0, 3.0);
        let bild = || Objekt::Bild(BildObjekt::neu(10.0, 10.0, 40.0, 20.0));
        // Ecke unten rechts: Seitenverhältnis 2 : 1 bleibt, linke obere Ecke steht
        let Objekt::Bild(b) = groesse_aendern(&e, &zug(bild(), 4), 20.0, 2.0, 0.5, false) else { panic!() };
        assert_eq!((b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm), (10.0, 10.0, 60.0, 30.0));
        // rechte Kante: Höhe wächst mittig mit
        let Objekt::Bild(b) = groesse_aendern(&e, &zug(bild(), 3), 10.0, 0.0, 0.5, false) else { panic!() };
        assert_eq!((b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm), (10.0, 7.5, 50.0, 25.0));
        // mit Umschalt frei
        let frei = BildObjekt::neu(10.0, 10.0, 40.0, 20.0);
        let Objekt::Bild(b) = groesse_aendern(&e, &zug(Objekt::Bild(frei), 4), 20.0, 2.0, 0.5, true) else { panic!() };
        assert_eq!((b.breite_mm, b.hoehe_mm), (60.0, 22.0));
        // Drehen um die Mitte, zweimal zurück ergibt wieder das Original
        let mut b = BildObjekt::neu(10.0, 10.0, 40.0, 20.0);
        b.drehen(true);
        assert_eq!((b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm, b.drehung), (20.0, 0.0, 20.0, 40.0, 90));
        b.drehen(false);
        assert_eq!(b, BildObjekt::neu(10.0, 10.0, 40.0, 20.0));
        // Einpassen: A4-Seite aufs 100 × 150-Etikett, ganz sichtbar und mittig
        let mut b = BildObjekt::neu(0.0, 0.0, 210.0, 297.0);
        b.seitenverhaeltnis = false;
        bild_einpassen(&mut b, (100.0, 150.0));
        assert!((b.breite_mm - 100.0).abs() < 0.01 && (b.hoehe_mm - 141.43).abs() < 0.01);
        assert!((b.y_mm - 4.29).abs() < 0.01 && b.x_mm.abs() < 0.01);
    }

    #[test]
    fn magnetisches_raster() {
        assert_eq!(am_raster(12.3, 5.0), 10.0);
        assert_eq!(am_raster(12.6, 2.5), 12.5);
        assert_eq!(am_raster(-0.2, 1.0), 0.0);
        // gezogene Kante rastet auf 5 mm ein, Mindestgröße ist ein Rasterschritt
        let e = Etikett::leer(100.0, 150.0, 3.0);
        let g = zug(neues_objekt("rahmen", 10.0, 10.0), 4);
        let Objekt::Rahmen(r) = groesse_aendern(&e, &g, 12.0, -14.0, 5.0, true) else { panic!() };
        assert_eq!((r.breite_mm, r.hoehe_mm), (50.0, 5.0));
        // zentrierter Text: die linke Umrissecke landet auf dem Raster, nicht der Ankerpunkt
        let mut o = neues_objekt("text", 33.3, 21.7);
        if let Objekt::Text(t) = &mut o {
            t.ausrichtung = needalabel_kern::etikett::Ausrichtung::Mitte;
        }
        an_raster_legen(&e, &mut o, 2.0);
        let (ux, uy, ..) = zeichnen::umriss(&o);
        assert!((ux / 2.0 - (ux / 2.0).round()).abs() < 0.001, "{ux}");
        assert!((uy / 2.0 - (uy / 2.0).round()).abs() < 0.001, "{uy}");
        // Linien ohne Ränder: 100 × 50 mm bei 10 mm → 9 senkrechte und 4 waagerechte
        let linien = rasterlinien(100.0, 50.0, 10.0);
        assert_eq!(linien.matches('M').count(), 13);
        assert!(linien.starts_with("M10.00 0L10.00 50.00"));
    }

    #[test]
    fn dateinamen_sicher() {
        assert_eq!(dateiname("  Versand/100:150 ").as_deref(), Some("Versand_100_150"));
        assert_eq!(dateiname("..geheim").as_deref(), Some("geheim"));
        assert_eq!(dateiname(" . "), None);
        assert_eq!(dateiname("Größe 58 × 60").as_deref(), Some("Größe 58 × 60"));
    }

    #[test]
    fn eigene_vorlagen_nach_den_formaten() {
        let heim = std::env::temp_dir().join(format!("needalabel-test-{}", std::process::id()));
        let ordner = heim.join("needalabel").join("Vorlagen");
        std::fs::create_dir_all(&ordner).unwrap();
        std::fs::write(ordner.join("Zebra.json"), Etikett::leer(58.0, 60.0, 3.0).als_json()).unwrap();
        std::fs::write(ordner.join("apfel.json"), Etikett::beispiel().als_json()).unwrap();
        std::fs::write(ordner.join("kaputt.json"), "kein json").unwrap();
        std::env::set_var("HOME", &heim);
        let liste = vorlagen_laden(Modell::D530Pro);
        let namen: Vec<String> = liste.iter().map(Vorlage::anzeige).collect();
        let formate = Modell::D530Pro.formate().len();
        assert_eq!(namen.len(), formate + 2, "{namen:?}");
        assert_eq!(namen[0], "Format 100 × 150 mm");
        assert_eq!(namen[formate], "Vorlage „apfel“ · 100 × 150 mm");
        assert_eq!(namen[formate + 1], "Vorlage „Zebra“ · 58 × 60 mm");
        let b1: Vec<String> = vorlagen_laden(Modell::B1).iter().map(Vorlage::anzeige).collect();
        assert_eq!(b1[0], "Format 50 × 30 mm");
        std::fs::remove_dir_all(&heim).unwrap();
    }
}
