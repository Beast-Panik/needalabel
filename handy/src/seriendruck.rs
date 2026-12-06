//! Seriendruck wie in der Desktop-Fassung: Excel-Vorlage aus den Datenfeldern des Etiketts,
//! ausgefüllte Tabelle einlesen, Datensätze prüfen, wählen, ansehen, testen und drucken.
//! Die Tabelle kommt über die Dateiauswahl; ihre Adresse bleibt zum Neu-Einlesen und zum
//! Bearbeiten im Tabellenprogramm.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use needalabel_kern::dienst::{Befehl, Serienteil};
use needalabel_kern::etikett::{Etikett, Objekt};
use needalabel_kern::serie::{self, Datensatz};
use needalabel_kern::tabelle::{self, Tabelle};
use slint::{ModelRc, VecModel};

use crate::{Datenzeile, Handyfenster, Zustand, datei, melden, plattform};

/// Nummer des Seriendruck-Blatts in der Oberfläche
pub const BLATT: i32 = 7;

pub struct Serie {
    tabelle: Tabelle,
    /// Beispielzeile der Vorlage (wird unverändert nicht gedruckt)
    beispiel: HashMap<String, String>,
    saetze: Vec<Datensatz>,
    gewaehlt: Vec<bool>,
    /// Woher die Tabelle kam: Adresse (Android: content-Adresse, Rechner: Pfad) und Dateiname
    adresse: String,
    name: String,
}

/// Datei, die sich im Tabellenprogramm öffnen lässt: Adresse und Dateiname
pub type Quelle = (String, String);

/// MIME-Typ nach der Dateiendung (für „Im Tabellenprogramm“)
fn art(name: &str) -> &'static str {
    match Path::new(name).extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() {
        Some("xlsx") => XLSX,
        Some("xlsm") => "application/vnd.ms-excel.sheet.macroEnabled.12",
        Some("xls") => "application/vnd.ms-excel",
        Some("ods") => "application/vnd.oasis.opendocument.spreadsheet",
        Some("csv") => "text/csv",
        Some("tsv") => "text/tab-separated-values",
        Some("txt") => "text/plain",
        _ => "*/*",
    }
}

pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// Was die Dateiauswahl beim Öffnen einer Tabelle anbietet. Manche Speicher melden
/// Excel-Dateien ohne Typ, deshalb auch octet-stream.
pub const TABELLEN_ARTEN: [&str; 10] = [
    XLSX,
    "application/vnd.ms-excel",
    "application/vnd.ms-excel.sheet.macroEnabled.12",
    "application/vnd.oasis.opendocument.spreadsheet",
    "text/csv",
    "text/comma-separated-values",
    "text/tab-separated-values",
    "text/plain",
    "application/csv",
    "application/octet-stream",
];

/// „1 Zeile“, „3 Zeilen“
fn anzahl_text(n: usize, einzahl: &str, mehrzahl: &str) -> String {
    format!("{n} {}", if n == 1 { einzahl } else { mehrzahl })
}

fn kurzwert(w: &str) -> String {
    let w = w.split_whitespace().collect::<Vec<_>>().join(" ");
    if w.chars().count() > 28 { format!("{}…", w.chars().take(27).collect::<String>()) } else { w }
}

/// Gehört der Hauptwert des Objekts schon zur Tabelle? (sperrt „Aus Tabelle füllen“)
pub fn aus_tabelle(o: &Objekt) -> bool {
    match o {
        Objekt::QrCode(_) => {
            let mut k = o.clone();
            serie::stellen(&mut k).iter().all(|s| serie::ganz_platzhalter(s.wert))
        }
        _ => serie::stellen(&mut o.clone()).first().is_none_or(|s| serie::hat_platzhalter(s.wert)),
    }
}

/// Text, Barcode, Bild oder alle QR-Felder des gewählten Objekts aus Tabellenspalten füllen
/// (wie „Aus Tabelle füllen“ am Rechner); liefert die Meldung
pub fn als_spalte(z: &mut Zustand) -> String {
    let Some(i) = z.auswahl else { return String::new() };
    let basis = match z.etikett.objekte.get(i) {
        Some(Objekt::Text(_)) => "Text",
        Some(Objekt::Barcode(_)) => "Code",
        Some(Objekt::Bild(_)) => "Bild",
        Some(Objekt::QrCode(_)) => {
            let vorher = serie::spalten(&z.etikett).len();
            serie::qr_felder_als_spalten(&mut z.etikett, i);
            let neu = serie::spalten(&z.etikett).len() - vorher;
            return match neu {
                0 => "Alle QR-Felder kommen schon aus der Tabelle".into(),
                1 => "1 QR-Feld kommt jetzt aus der Tabelle. Feste Werte einfach direkt ins Feld schreiben.".into(),
                n => format!("{n} QR-Felder kommen jetzt aus der Tabelle. Feste Werte einfach direkt ins Feld schreiben."),
            };
        }
        _ => return String::new(),
    };
    if basis == "Text" {
        // Tabellenwerte sind verschieden lang: festes Feld bis kurz vor den rechten Rand
        crate::kasten_anlegen(z, i, true);
    }
    match serie::als_spalte(&mut z.etikett, i, basis) {
        Some(name) => format!(
            "Kommt jetzt aus der Tabellenspalte „{name}“. Umbenennen: im Inhalt z. B. {{Artikel}} schreiben. Der bisherige Inhalt bleibt als Beispiel."
        ),
        None => "Kommt schon aus der Tabelle".into(),
    }
}

/// Datensätze neu füllen und prüfen (nach dem Laden oder einer Änderung am Etikett).
/// Gewählte Zeilen bleiben gewählt; neu druckbare werden gewählt.
pub fn aktualisieren(ui: &Handyfenster, z: &mut Zustand) {
    let standard = ui.get_anzahl().max(1) as u32;
    let etikett = z.etikett.clone();
    if let Some(s) = z.serie.as_mut() {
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
    }
    if z.vorschau_zeile.is_some_and(|i| z.serie.as_ref().is_none_or(|s| i >= s.saetze.len())) {
        z.vorschau_zeile = None;
    }
    setzen(ui, z);
}

/// Datenfelder, Tabelle, Datensatzliste und Vorschau in die Oberfläche
pub fn setzen(ui: &Handyfenster, z: &Zustand) {
    let _t = crate::zeit::Messung::neu("Seriendruck: Blatt füllen");
    let spalten = serie::spalten(&z.etikett);
    ui.set_hat_spalten(!spalten.is_empty());
    ui.set_spalten_info(
        if spalten.is_empty() {
            "Noch keine Datenfelder. Text, Code, QR-Code oder Bild antippen, „Bearbeiten“ und dann „Aus Tabelle füllen“.".into()
        } else {
            let namen: Vec<&str> = spalten.iter().map(|c| c.name.as_str()).collect();
            format!("{}: {}", anzahl_text(namen.len(), "Spalte", "Spalten"), namen.join(", "))
        }
        .into(),
    );
    ui.set_tabelle_bearbeitbar(z.serie.is_some() || z.letzte_vorlage.is_some());
    vorschau_setzen(ui, z);
    let Some(s) = z.serie.as_ref() else {
        ui.set_serie_geladen(false);
        ui.set_serie_datei("".into());
        ui.set_datenzeilen(ModelRc::new(VecModel::from(Vec::<Datenzeile>::new())));
        ui.set_serie_gewaehlt(0);
        ui.set_serie_etiketten(0);
        ui.set_serie_druckbar(0);
        ui.set_datenzeile_aktiv(-1);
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
    ui.set_serie_datei(s.name.clone().into());
    ui.set_datenzeilen(ModelRc::new(VecModel::from(zeilen)));
    ui.set_serie_info(info.into());
    ui.set_serie_gewaehlt(gewaehlt.len() as i32);
    ui.set_serie_etiketten(etiketten as i32);
    ui.set_serie_druckbar(druckbar as i32);
    ui.set_datenzeile_aktiv(z.vorschau_zeile.map(|i| i as i32).unwrap_or(-1));
}

/// Vorschau im Blatt: der angetippte Datensatz, sonst das Etikett mit den Beispielwerten
fn vorschau_setzen(ui: &Handyfenster, z: &Zustand) {
    let _t = crate::zeit::Messung::neu("Seriendruck: Vorschau");
    let datensatz = z
        .vorschau_zeile
        .and_then(|i| z.serie.as_ref()?.saetze.get(i))
        .filter(|d| d.gefuellt.etikett.objekte.len() == z.etikett.objekte.len());
    let (e, text): (Etikett, String) = match datensatz {
        Some(d) => {
            let mut m: Vec<String> =
                d.gefuellt.fehler.iter().chain(&d.gefuellt.warnungen).chain(&d.gefuellt.hinweise).cloned().collect();
            if m.is_empty() {
                m.push("in Ordnung".into());
            }
            (d.gefuellt.etikett.clone(), format!("Zeile {}: {}", d.zeile, m.join(" · ")))
        }
        None => (serie::mit_beispielen(&z.etikett), "Vorschau mit den Beispielwerten – eine Zeile antippen zeigt ihren Datensatz".into()),
    };
    let bild = needalabel_kern::vorschaubild(&e, z.einstellungen.profil.modell);
    ui.set_serie_bild(crate::bild_aus(&bild));
    ui.set_serie_bild_text(text.into());
}

/// Tabelle einlesen. Bringt sie ein eingebettetes Etikett mit und passt das aktuelle nicht
/// (keine Datenfelder oder fehlende Spalten), wird das eingebettete als neues Etikett geöffnet.
fn tabelle_laden(ui: &Handyfenster, z: &mut Zustand, pfad: &Path, quelle: Quelle, vorlage_uebernehmen: bool) -> String {
    let _t = crate::zeit::Messung::neu("Seriendruck: Tabelle laden");
    let t = match tabelle::lesen(pfad) {
        Ok(t) => t,
        Err(e) => return format!("Tabelle nicht gelesen: {e}"),
    };
    let mut meldung = format!("Tabelle „{}“ gelesen: {}", quelle.1, anzahl_text(t.zeilen.len(), "Zeile", "Zeilen"));
    if vorlage_uebernehmen {
        if let Some(v) = &t.vorlage {
            let passt = serie::etikett_hat_platzhalter(&z.etikett) && serie::fehlende_spalten(&z.etikett, &t.spalten).is_empty();
            if !passt {
                // als eigenes Etikett: das bisherige bleibt unter „Meine Etiketten“
                crate::oeffnen(ui, z, v.clone(), None);
                crate::etikett_speichern(z);
                let n = if t.vorlagen_name.is_empty() { String::new() } else { format!(" „{}“", t.vorlagen_name) };
                meldung.push_str(&format!(" · Etikett{n} aus der Tabelle übernommen"));
            }
        }
    }
    let beispiel = serie::beispiel_schluessel(t.vorlage.as_ref().unwrap_or(&z.etikett));
    let (adresse, name) = quelle;
    z.serie = Some(Serie { tabelle: t, beispiel, saetze: Vec::new(), gewaehlt: Vec::new(), adresse, name });
    aktualisieren(ui, z);
    meldung
}

/// Die Dateiauswahl hat eine Tabelle geliefert
pub fn tabelle_erhalten(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>, pfad: &Path, name: &str, adresse: &str) {
    let meldung = {
        let mut zz = z.borrow_mut();
        zz.vorschau_zeile = None;
        tabelle_laden(ui, &mut zz, pfad, (adresse.to_string(), name.to_string()), true)
    };
    // Auf dem Handy ist die Datei eine Kopie im Zwischenspeicher; „Neu einlesen“ holt sie neu
    if cfg!(target_os = "android") {
        let _ = std::fs::remove_file(pfad);
    }
    ui.set_seite(1);
    ui.set_blatt(BLATT);
    melden(ui, meldung);
}

/// Dieselbe Tabelle noch einmal holen und lesen (nach dem Bearbeiten im Tabellenprogramm)
pub fn neu_laden(ui: &Handyfenster, z: &mut Zustand) {
    let Some((adresse, name)) = z.serie.as_ref().map(|s| (s.adresse.clone(), s.name.clone())) else { return };
    let pfad = match plattform::datei_holen(&adresse, &name) {
        Ok(p) => p,
        Err(e) => return melden(ui, format!("Tabelle nicht gelesen: {e}")),
    };
    let zeile = z.vorschau_zeile;
    let meldung = tabelle_laden(ui, z, &pfad, (adresse, name), false);
    if cfg!(target_os = "android") {
        let _ = std::fs::remove_file(&pfad);
    }
    z.vorschau_zeile = zeile.filter(|&i| z.serie.as_ref().is_some_and(|s| i < s.saetze.len()));
    setzen(ui, z);
    melden(ui, meldung);
}

/// Tabelle (oder die zuletzt erstellte Vorlage) mit einer anderen App bearbeiten
pub fn bearbeiten(ui: &Handyfenster, z: &Zustand) {
    let quelle = z.serie.as_ref().map(|s| (s.adresse.clone(), s.name.clone())).or_else(|| z.letzte_vorlage.clone());
    let Some((adresse, name)) = quelle else { return };
    plattform::datei_anzeigen(&adresse, art(&name));
    melden(ui, format!("„{name}“ geöffnet – nach dem Speichern dort hier „Neu einlesen“"));
}

/// Leere Tabelle für die Datenfelder schreiben und Ort und Namen wählen lassen
pub fn vorlage_erstellen(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>) {
    let (pfad, name) = {
        let mut zz = z.borrow_mut();
        if serie::spalten(&zz.etikett).is_empty() {
            return melden(ui, "Erst ein Datenfeld anlegen: Objekt bearbeiten, dann „Aus Tabelle füllen“.");
        }
        serie::beispiele_aufraeumen(&mut zz.etikett);
        let titel = crate::dateiname(&crate::etikettname(&zz)).unwrap_or_else(|| "Seriendruck".into());
        let ordner = crate::ablage_ordner();
        let pfad = ordner.join(format!("{titel}.xlsx"));
        if let Err(e) = std::fs::create_dir_all(&ordner).map_err(|e| e.to_string()).and_then(|_| tabelle::vorlage_schreiben(&pfad, &zz.etikett, &titel)) {
            return melden(ui, format!("Vorlage nicht gespeichert: {e}"));
        }
        (pfad, format!("{titel}.xlsx"))
    };
    datei::weitergeben(ui, z, &pfad, &name, XLSX, datei::Auftrag::Vorlage);
}

/// Die erstellte Vorlage liegt jetzt am gewählten Ort
pub fn vorlage_gespeichert(ui: &Handyfenster, z: &mut Zustand, name: &str, adresse: &str) {
    z.letzte_vorlage = Some((adresse.to_string(), name.to_string()));
    setzen(ui, z);
    melden(ui, format!("Vorlage „{name}“ gespeichert – im Tabellenprogramm ausfüllen, speichern, dann „Tabelle öffnen“"));
}

/// Auswahl: 0 keine, 1 alle druckbaren, 2 nur ohne Warnung
pub fn auswahl(ui: &Handyfenster, z: &mut Zustand, art: i32) {
    let Some(s) = z.serie.as_mut() else { return };
    s.gewaehlt = s
        .saetze
        .iter()
        .map(|d| d.druckbar() && art != 0 && (art == 1 || d.gefuellt.warnungen.is_empty()))
        .collect();
    setzen(ui, z);
}

pub fn zeile_umschalten(ui: &Handyfenster, z: &mut Zustand, i: usize) {
    let Some(s) = z.serie.as_mut() else { return };
    if let (Some(g), Some(d)) = (s.gewaehlt.get_mut(i), s.saetze.get(i)) {
        *g = !*g && d.druckbar();
    }
    setzen(ui, z);
}

/// Datensatz in der Vorschau zeigen; erneutes Antippen zeigt wieder die Beispielwerte
pub fn zeile_zeigen(ui: &Handyfenster, z: &mut Zustand, i: usize) {
    z.vorschau_zeile = if z.vorschau_zeile == Some(i) { None } else { Some(i) };
    setzen(ui, z);
}

/// Gewählte, druckbare Datensätze als Druckteile; `test`: höchstens so viele, je 1 Etikett
fn teile(z: &Zustand, test: Option<usize>) -> Vec<Serienteil> {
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

/// Testdruck (`test`: die ersten 1 bis 3 gewählten Datensätze, je ein Etikett) oder die ganze Auswahl
pub fn drucken(ui: &Handyfenster, z: &mut Zustand, test: bool) {
    aktualisieren(ui, z);
    let teile = teile(z, test.then(|| ui.get_test_anzahl().clamp(1, 3) as usize));
    if teile.is_empty() {
        return melden(ui, "Keine druckbaren Datensätze gewählt");
    }
    if !crate::drucker::bereit(&z.einstellungen.profil) {
        ui.set_blatt(1);
        return melden(ui, "Erst den Drucker suchen und antippen.");
    }
    crate::etikett_speichern(z);
    z.abbruch = Arc::new(AtomicBool::new(false));
    ui.set_druckt(true);
    ui.set_serie_laeuft(true);
    ui.set_fortschritt(0.0);
    ui.set_fortschritt_text("".into());
    z.dienst.senden(Befehl::Serie {
        teile,
        profil: z.einstellungen.profil.clone(),
        titel: if test { "Testdruck" } else { "Seriendruck" }.into(),
        abbruch: z.abbruch.clone(),
    });
}

pub fn abbrechen(ui: &Handyfenster, z: &Zustand) {
    z.abbruch.store(true, Ordering::Relaxed);
    melden(ui, "Wird nach dem laufenden Datensatz abgebrochen …");
}
