//! Dateien über die Auswahl des Systems: Bilder und PDFs einfügen, ersetzen oder als neues
//! Etikett anlegen (wie „Bild/PDF“ in der Desktop-Fassung), Etiketten als Datei öffnen und
//! speichern, Tabellen für den Seriendruck öffnen und Vorlagen dafür ablegen. Die Auswahl läuft auf Android in einer eigenen Activity; ein Takt fragt, bis das
//! Ergebnis da ist.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use needalabel_kern::bearbeiten::{self, kurz};
use needalabel_kern::etikett::{BildObjekt, Bilddarstellung, Etikett, Objekt};
use needalabel_kern::{bild, serie};
use slint::{ComponentHandle, Timer};

use crate::plattform::{self, Dateiergebnis};
use crate::{Handyfenster, Zustand};

/// Wozu die Dateiauswahl läuft
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auftrag {
    /// Bild oder PDF als neues Objekt
    Bild,
    /// Bild oder PDF im gewählten Bild-Objekt tauschen
    BildErsetzen,
    /// Neues Etikett mit dem Bild oder PDF, aufs Etikett eingepasst (Startseite)
    BildEtikett,
    /// Etikett aus einer Datei öffnen (needalabel-JSON, auch von der Desktop-Fassung)
    Oeffnen,
    /// Etikett unter gewähltem Namen ablegen; die fertige Datei liegt im Ausgabeordner
    Speichern,
    /// Ausgefüllte Tabelle für den Seriendruck
    Tabelle,
    /// Excel-Vorlage für den Seriendruck ablegen; die fertige Datei liegt im Ausgabeordner
    Vorlage,
}

const BILD_ARTEN: [&str; 2] = ["image/*", "application/pdf"];
/// JSON-Dateien melden manche Speicher als Text oder ohne Typ
const ETIKETT_ARTEN: [&str; 3] = ["application/json", "application/octet-stream", "text/*"];

/// Dateiauswahl starten; `was` ist das Kennwort aus der Oberfläche.
pub fn waehlen(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>, was: &str) {
    let auftrag = match was {
        "bild" => Auftrag::Bild,
        "bild_ersetzen" => Auftrag::BildErsetzen,
        "bild_etikett" => Auftrag::BildEtikett,
        "oeffnen" => Auftrag::Oeffnen,
        "tabelle" => Auftrag::Tabelle,
        _ => return,
    };
    let arten: &[&str] = match auftrag {
        Auftrag::Oeffnen => &ETIKETT_ARTEN,
        Auftrag::Tabelle => &crate::seriendruck::TABELLEN_ARTEN,
        _ => &BILD_ARTEN,
    };
    match plattform::datei_oeffnen(arten) {
        Ok(()) => {
            z.borrow_mut().dateiauftrag = Some(auftrag);
            verfolgen(ui, z);
        }
        Err(e) => crate::melden(ui, format!("Dateiauswahl lässt sich nicht öffnen: {e}")),
    }
}

/// Auf das Ergebnis der Auswahl warten
fn verfolgen(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>) {
    thread_local! {
        static TAKT: Timer = Timer::default();
    }
    let w = ui.as_weak();
    let z = z.clone();
    TAKT.with(|t| {
        t.start(slint::TimerMode::Repeated, Duration::from_millis(200), move || {
            let Some(ui) = w.upgrade() else { return };
            let Some(ergebnis) = plattform::datei_ergebnis() else { return };
            TAKT.with(|t| t.stop());
            let Some(auftrag) = z.borrow_mut().dateiauftrag.take() else { return };
            match (ergebnis, auftrag) {
                (Dateiergebnis::Fertig { name, .. }, Auftrag::Speichern) => {
                    let _ = std::fs::remove_dir_all(crate::ablage_ordner());
                    crate::melden(&ui, format!("Gespeichert als „{name}“"));
                }
                (Dateiergebnis::Fertig { name, adresse, .. }, Auftrag::Vorlage) => {
                    let _ = std::fs::remove_dir_all(crate::ablage_ordner());
                    crate::seriendruck::vorlage_gespeichert(&ui, &mut z.borrow_mut(), &name, &adresse);
                }
                (Dateiergebnis::Fertig { pfad, name, adresse }, Auftrag::Tabelle) => {
                    crate::seriendruck::tabelle_erhalten(&ui, &z, &pfad, &name, &adresse)
                }
                (Dateiergebnis::Fertig { pfad, name, .. }, Auftrag::Oeffnen) => etikett_erhalten(&ui, &z, &pfad, &name),
                (Dateiergebnis::Fertig { pfad, name, .. }, _) => bild_erhalten(&ui, &z, auftrag, &pfad, &name),
                (Dateiergebnis::Fehler(e), _) => crate::melden(&ui, format!("Datei: {e}")),
                (Dateiergebnis::Abbruch | Dateiergebnis::Nichts, _) => {}
            }
        })
    });
}

/// Geladene Bild- oder PDF-Datei, eingebettet (Base64)
enum Geladen {
    Raster { daten: String, b: u32, h: u32, strich: bool },
    Pdf { daten: String, seiten: Vec<(f32, f32)> },
    /// SVG-Grafik, Größe in ihren eigenen Einheiten
    Svg { daten: String, b: f32, h: f32, strich: bool },
}

/// Bilddatei verkleinert einbetten oder PDF unverändert einbetten (wie am Rechner)
fn bild_laden(pfad: &Path) -> Result<Geladen, String> {
    let bytes = std::fs::read(pfad).map_err(|e| e.to_string())?;
    if bild::ist_pdf(&bytes) {
        let (daten, seiten) = bild::pdf_einbetten(&bytes)?;
        if seiten.is_empty() {
            return Err("Das PDF hat keine Seiten".into());
        }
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

fn bild_erhalten(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>, auftrag: Auftrag, pfad: &Path, name: &str) {
    let geladen = bild_laden(pfad);
    // Auf dem Handy ist die Datei eine Kopie im Zwischenspeicher; eingebettet wird sie nicht mehr gebraucht
    if cfg!(target_os = "android") {
        let _ = std::fs::remove_file(pfad);
    }
    let geladen = match geladen {
        Ok(g) => g,
        Err(e) => return crate::melden(ui, format!("„{name}“ ließ sich nicht laden: {e}")),
    };
    let meldung = {
        let mut zz = z.borrow_mut();
        if auftrag == Auftrag::BildEtikett {
            let e = crate::leeres_etikett(&zz);
            crate::oeffnen(ui, &mut zz, e, None);
        }
        crate::merken(&mut zz);
        einsetzen(&mut zz, geladen, name, auftrag)
    };
    crate::nach_aenderung(ui, z);
    crate::melden(ui, meldung);
}

/// Dateiname ohne Endung als Name des Bild-Objekts (für Objektliste und Etikettnamen)
fn objektname(name: &str) -> String {
    let stamm = Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    stamm.chars().take(40).collect::<String>().trim().to_string()
}

/// Geladenes Bild oder PDF einsetzen; liefert die Meldung
fn einsetzen(z: &mut Zustand, g: Geladen, name: &str, auftrag: Auftrag) -> String {
    let ansicht = z.etikett.ansicht_mm();
    let ersetzen = auftrag == Auftrag::BildErsetzen;
    match g {
        Geladen::Pdf { daten, seiten } => {
            let (sb, sh) = seiten[0];
            let info = format!(
                "{} Seite{}, {} × {} mm",
                seiten.len(),
                if seiten.len() == 1 { "" } else { "n" },
                kurz(sb),
                kurz(sh)
            );
            if ersetzen {
                let Some(Objekt::Bild(b)) = z.auswahl.and_then(|i| z.etikett.objekte.get_mut(i)) else { return String::new() };
                b.daten = daten;
                if !serie::hat_platzhalter(&b.datei) {
                    b.datei.clear();
                }
                (b.seite, b.drehung, b.seitenverhaeltnis, b.darstellung) = (0, 0, true, Bilddarstellung::Strich);
                b.hoehe_mm = b.breite_mm * sh / sb;
                return format!("PDF „{name}“ eingesetzt ({info})");
            }
            let mut b = BildObjekt { daten, ..BildObjekt::neu(0.0, 0.0, sb, sh) };
            b.merkmale.name = objektname(name);
            bearbeiten::bild_einpassen(&mut b, ansicht);
            z.etikett.objekte.push(Objekt::Bild(b));
            z.auswahl = Some(z.etikett.objekte.len() - 1);
            format!("PDF „{name}“ eingefügt ({info}). Größer ziehen und verschieben – gedruckt wird nur, was auf dem Etikett liegt.")
        }
        Geladen::Raster { daten, b: pb, h: ph, strich } => {
            let darstellung = if strich { Bilddarstellung::Strich } else { Bilddarstellung::Graustufen };
            let art = if strich { "Strich" } else { "Graustufen" };
            if ersetzen {
                let Some(Objekt::Bild(b)) = z.auswahl.and_then(|i| z.etikett.objekte.get_mut(i)) else { return String::new() };
                b.daten = daten;
                if !serie::hat_platzhalter(&b.datei) {
                    b.datei.clear();
                }
                b.darstellung = darstellung;
                b.seite = 0;
                if let Some(a) = needalabel_kern::zeichnen::bild_seitenverhaeltnis(b).filter(|_| b.seitenverhaeltnis) {
                    b.hoehe_mm = b.breite_mm / a;
                }
                return format!("Bild „{name}“ eingesetzt ({pb} × {ph} Pixel, {art})");
            }
            let mut b = BildObjekt { daten, darstellung, ..BildObjekt::neu(0.0, 0.0, pb as f32, ph as f32) };
            b.merkmale.name = objektname(name);
            platzieren(z, b, auftrag, ansicht);
            format!("Bild „{name}“ eingefügt ({pb} × {ph} Pixel, Druck als {art})")
        }
        Geladen::Svg { daten, b: sb, h: sh, strich } => {
            let darstellung = if strich { Bilddarstellung::Strich } else { Bilddarstellung::Graustufen };
            if ersetzen {
                let Some(Objekt::Bild(b)) = z.auswahl.and_then(|i| z.etikett.objekte.get_mut(i)) else { return String::new() };
                b.daten = daten;
                if !serie::hat_platzhalter(&b.datei) {
                    b.datei.clear();
                }
                (b.seite, b.darstellung, b.seitenverhaeltnis) = (0, darstellung, true);
                if let Some(a) = needalabel_kern::zeichnen::bild_seitenverhaeltnis(b) {
                    b.hoehe_mm = b.breite_mm / a;
                }
                return format!("Vektorgrafik „{name}“ eingesetzt");
            }
            let mut b = BildObjekt { daten, darstellung, ..BildObjekt::neu(0.0, 0.0, sb, sh) };
            b.merkmale.name = objektname(name);
            platzieren(z, b, auftrag, ansicht);
            format!("Vektorgrafik „{name}“ eingefügt – bleibt in jeder Größe scharf")
        }
    }
}

/// Neues Bild aufs Etikett: als neues Etikett eingepasst, sonst wie am Rechner höchstens
/// 40 mm groß mit Rand zum Etikett
fn platzieren(z: &mut Zustand, mut b: BildObjekt, auftrag: Auftrag, ansicht: (f32, f32)) {
    if auftrag == Auftrag::BildEtikett {
        bearbeiten::bild_einpassen(&mut b, ansicht);
        z.etikett.objekte.push(Objekt::Bild(b));
        z.auswahl = Some(z.etikett.objekte.len() - 1);
        return;
    }
    let (pb, ph) = (b.breite_mm, b.hoehe_mm);
    let (eb, eh) = ansicht;
    let rand = 10.0_f32.min(eb / 5.0).min(eh / 5.0);
    let max_b = (eb - 2.0 * rand).clamp(5.0, 40.0);
    let max_h = (eh - 2.0 * rand).clamp(5.0, 40.0);
    let f = (max_b / pb).min(max_h / ph);
    let runden = |v: f32| ((v * 2.0).round() / 2.0).max(2.0);
    (b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm) = (rand, rand, runden(pb * f), runden(ph * f));
    crate::hinzufuegen(z, Objekt::Bild(b));
}

/// Etikett aus einer Datei: als neues Etikett unter „Meine Etiketten“ öffnen
fn etikett_erhalten(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>, pfad: &Path, name: &str) {
    let gelesen = std::fs::read_to_string(pfad)
        .map_err(|e| e.to_string())
        .and_then(|t| Etikett::aus_json(&t).map_err(|e| format!("kein needalabel-Etikett ({e})")));
    if cfg!(target_os = "android") {
        let _ = std::fs::remove_file(pfad);
    }
    match gelesen {
        Ok(e) => {
            let mut zz = z.borrow_mut();
            crate::oeffnen(ui, &mut zz, e, None);
            crate::etikett_speichern(&mut zz);
            crate::melden(ui, format!("„{name}“ geöffnet – liegt jetzt auch unter „Meine Etiketten“"));
        }
        Err(e) => crate::melden(ui, format!("„{name}“ ließ sich nicht öffnen: {e}")),
    }
}

/// Etikett als Datei sichern: erst in den Ausgabeordner schreiben, dann Ort und Namen wählen lassen
pub fn speichern(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>) {
    let (json, name) = {
        let zz = z.borrow();
        if zz.etikett.objekte.is_empty() {
            return crate::melden(ui, "Das Etikett ist noch leer.");
        }
        let name = crate::dateiname(&crate::etikettname(&zz)).unwrap_or_else(|| "Etikett".into());
        (zz.etikett.als_json(), format!("{name}.json"))
    };
    let ordner = crate::ablage_ordner();
    let pfad = ordner.join(&name);
    if let Err(e) = std::fs::create_dir_all(&ordner).and_then(|_| std::fs::write(&pfad, json)) {
        return crate::melden(ui, format!("Speichern geht nicht: {e}"));
    }
    weitergeben(ui, z, &pfad, &name, "application/json", Auftrag::Speichern);
}

/// Fertige Datei aus dem Ausgabeordner an einen gewählten Ort unter gewähltem Namen ablegen
pub fn weitergeben(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>, pfad: &Path, name: &str, art: &str, auftrag: Auftrag) {
    match plattform::datei_speichern(pfad, name, art) {
        Ok(()) => {
            z.borrow_mut().dateiauftrag = Some(auftrag);
            verfolgen(ui, z);
        }
        Err(e) => crate::melden(ui, format!("Dateiauswahl lässt sich nicht öffnen: {e}")),
    }
}
