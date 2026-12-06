//! Tabellen für den Seriendruck: zum Etikett eine ausfüllbare Excel- oder CSV-Datei schreiben
//! und ausgefüllte Tabellen lesen (Excel .xlsx/.xlsm/.xls, OpenDocument .ods, CSV).
//!
//! Die Excel-Datei enthält die Spalten des Etiketts in Zeile 1 (mit Hinweisen als Kommentar),
//! eine Beispielzeile, Auswahllisten für Felder mit festen Werten und das Etikett selbst in einem
//! versteckten Blatt – beim Öffnen der ausgefüllten Tabelle ist die passende Vorlage wieder da.
//!
//! Aufbau nach `table.py` von niimdesk (MIT).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use calamine::{Data, Reader, SheetVisible};
use rust_xlsxwriter::{
    DataValidation, DataValidationErrorStyle, DataValidationRule, DocProperties, Format, FormatAlign, Formula, Note,
    Workbook, XlsxError,
};

use crate::etikett::Etikett;
use crate::serie::{self, Spaltenart, ANZAHL, DATUM_HINWEIS, MAX_ANZAHL};

pub const ENDUNGEN: [&str; 7] = ["xlsx", "xlsm", "xls", "ods", "csv", "tsv", "txt"];
pub const DATENBLATT: &str = "Etiketten";
pub const HINWEISBLATT: &str = "Hinweise";
pub const LISTENBLATT: &str = "Listen";
pub const VORLAGENBLATT: &str = "needalabel";
pub const VORLAGEN_MARKE: &str = "needalabel-vorlage";
/// Blatt und Marke der Vorlagen, die die App unter ihrem früheren Namen Labelstudio geschrieben hat
const VORLAGENBLATT_ALT: &str = "Labelstudio";
const VORLAGEN_MARKE_ALT: &str = "labelstudio-vorlage";
/// Eine Excel-Zelle fasst höchstens 32767 Zeichen (UTF-16)
const STUECK: usize = 30_000;
const GEPRUEFTE_ZEILEN: u32 = 5000;

#[derive(Clone, Debug, Default)]
pub struct Tabelle {
    pub spalten: Vec<String>,
    /// je Zeile ein Wert pro Spalte
    pub zeilen: Vec<Vec<String>>,
    /// Zeilennummer in der Datei je Zeile (für Meldungen)
    pub zeilennummern: Vec<usize>,
    pub pfad: Option<PathBuf>,
    /// von needalabel eingebettetes Etikett
    pub vorlage: Option<Etikett>,
    pub vorlagen_name: String,
    pub warnungen: Vec<String>,
}

impl Tabelle {
    /// Werte einer Zeile nach [`serie::schluessel`]
    pub fn datensatz(&self, i: usize) -> HashMap<String, String> {
        let zeile = &self.zeilen[i];
        self.spalten
            .iter()
            .enumerate()
            .map(|(j, s)| (serie::schluessel(s), zeile.get(j).cloned().unwrap_or_default()))
            .collect()
    }
}

fn xl(e: XlsxError) -> String {
    format!("Excel-Datei schreiben: {e}")
}

/// Leere Tabelle (Überschriften + Beispielzeile) für die Spalten des Etiketts schreiben.
/// Die Endung entscheidet: .csv oder Excel.
pub fn vorlage_schreiben(pfad: &Path, e: &Etikett, name: &str) -> Result<(), String> {
    if serie::spalten(e).is_empty() {
        return Err("Das Etikett hat noch keine Datenfelder. Erst Text, Code oder Bild „Aus Tabelle“ machen.".into());
    }
    let endung = pfad.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    if endung == "csv" { csv_schreiben(pfad, e) } else { xlsx_schreiben(pfad, e, name) }
}

/// Überschriften und Beispielwerte; „Anzahl“ kommt dazu, wenn das Etikett sie nicht selbst nutzt.
fn kopf_und_beispiel(e: &Etikett) -> (Vec<serie::Spalte>, Vec<String>, bool) {
    let z = serie::beispielzeile(e);
    let mit_anzahl = z.iter().all(|(c, _)| serie::schluessel(&c.name) != serie::schluessel(ANZAHL));
    let (spalten, werte) = z.into_iter().unzip();
    (spalten, werte, mit_anzahl)
}

fn csv_schreiben(pfad: &Path, e: &Etikett) -> Result<(), String> {
    let (spalten, mut werte, mit_anzahl) = kopf_und_beispiel(e);
    let mut kopf: Vec<String> = spalten.into_iter().map(|c| c.name).collect();
    if mit_anzahl {
        kopf.push(ANZAHL.into());
        werte.push("1".into());
    }
    // BOM, damit Excel UTF-8 erkennt; Semikolon wie im deutschen Excel
    let mut puffer = "\u{feff}".as_bytes().to_vec();
    {
        let mut w = csv::WriterBuilder::new().delimiter(b';').from_writer(&mut puffer);
        w.write_record(&kopf).and_then(|_| w.write_record(&werte)).map_err(|e| format!("CSV schreiben: {e}"))?;
        w.flush().map_err(|e| format!("CSV schreiben: {e}"))?;
    }
    std::fs::write(pfad, puffer).map_err(|e| format!("„{}“ speichern: {e}", pfad.display()))
}

/// Spaltenbuchstabe (0 → A, 26 → AA)
fn buchstabe(mut i: u16) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s
}

/// JSON in Stücke für Excel-Zellen teilen (nach UTF-16-Länge, an Zeichengrenzen)
fn stuecke(text: &str) -> Vec<&str> {
    let mut aus = Vec::new();
    let (mut anfang, mut laenge) = (0, 0);
    for (i, c) in text.char_indices() {
        if laenge + c.len_utf16() > STUECK {
            aus.push(&text[anfang..i]);
            anfang = i;
            laenge = 0;
        }
        laenge += c.len_utf16();
    }
    if anfang < text.len() {
        aus.push(&text[anfang..]);
    }
    aus
}

fn xlsx_schreiben(pfad: &Path, e: &Etikett, name: &str) -> Result<(), String> {
    let (spalten, werte, mit_anzahl) = kopf_und_beispiel(e);
    let mut wb = Workbook::new();
    wb.set_properties(&DocProperties::new().set_author("needalabel").set_title(name));

    let fett = Format::new().set_bold();
    let kopf = Format::new().set_bold().set_background_color(0xDDEBF7);
    let text = Format::new().set_num_format("@");
    let umbruch = Format::new().set_text_wrap().set_align(FormatAlign::Top);

    // Listen zuerst sammeln, das Blatt kommt später
    let mut listen: Vec<Vec<String>> = Vec::new();
    {
        let ws = wb.add_worksheet();
        ws.set_name(DATENBLATT).map_err(xl)?;
        for (i, (c, w)) in spalten.iter().zip(&werte).enumerate() {
            let col = i as u16;
            // Textformat: „+49 …“, führende Nullen und Daten bleiben wie getippt
            ws.set_column_format(col, &text).map_err(xl)?;
            let breite = c.name.chars().count().max(w.chars().count()).max(8) + 3;
            ws.set_column_width(col, breite.min(60) as f64).map_err(xl)?;
            ws.write_string_with_format(0, col, &c.name, &kopf).map_err(xl)?;
            ws.insert_note(0, col, &Note::new(c.hinweis()).set_author("needalabel").add_author_prefix(false).set_width(320).set_height(130))
                .map_err(xl)?;
            if !w.is_empty() {
                ws.write_string_with_format(1, col, w, &text).map_err(xl)?;
            }
            let erlaubt = c.erlaubt();
            if !erlaubt.is_empty() {
                listen.push(erlaubt.clone());
                let q = buchstabe(listen.len() as u16 - 1);
                let dv = DataValidation::new()
                    .allow_list_formula(Formula::new(format!("={LISTENBLATT}!${q}$1:${q}${}", erlaubt.len())))
                    .set_error_style(DataValidationErrorStyle::Warning)
                    .set_error_title(&c.name)
                    .map_err(xl)?
                    .set_error_message(format!("Bitte einen Wert aus der Liste wählen: {}", erlaubt.join(", ")))
                    .map_err(xl)?;
                ws.add_data_validation(1, col, GEPRUEFTE_ZEILEN, col, &dv).map_err(xl)?;
            }
            if c.art == Spaltenart::Zeitpunkt {
                let dv = DataValidation::new()
                    .allow_any_value()
                    .set_input_title("Datum und Uhrzeit")
                    .map_err(xl)?
                    .set_input_message(format!("{DATUM_HINWEIS}, z. B. 24.12.2026 18:00"))
                    .map_err(xl)?;
                ws.add_data_validation(1, col, GEPRUEFTE_ZEILEN, col, &dv).map_err(xl)?;
            }
        }
        if mit_anzahl {
            let col = spalten.len() as u16;
            ws.write_string_with_format(0, col, ANZAHL, &kopf).map_err(xl)?;
            ws.insert_note(
                0,
                col,
                &Note::new("Optional: wie oft das Etikett dieser Zeile gedruckt wird.\nLeer = Anzahl aus needalabel, 0 = Zeile überspringen.")
                    .set_author("needalabel")
                    .add_author_prefix(false)
                    .set_width(320)
                    .set_height(90),
            )
            .map_err(xl)?;
            ws.set_column_width(col, 10).map_err(xl)?;
            ws.write_number(1, col, 1).map_err(xl)?;
            let dv = DataValidation::new()
                .allow_whole_number(DataValidationRule::Between(0, MAX_ANZAHL as i32))
                .set_error_style(DataValidationErrorStyle::Warning)
                .set_error_message(format!("Ganze Zahl von 0 bis {MAX_ANZAHL}"))
                .map_err(xl)?;
            ws.add_data_validation(1, col, GEPRUEFTE_ZEILEN, col, &dv).map_err(xl)?;
        }
        ws.set_freeze_panes(1, 0).map_err(xl)?;
        ws.set_active(true);
    }

    {
        let ws = wb.add_worksheet();
        ws.set_name(HINWEISBLATT).map_err(xl)?;
        let zeilen = [
            "So füllst du die Tabelle aus".to_string(),
            String::new(),
            format!("• Im Blatt „{DATENBLATT}“ steht jede Zeile für ein Etikett."),
            "• Die Überschriften in Zeile 1 nicht ändern, needalabel ordnet die Werte über sie zu.".into(),
            "• Zeile 2 ist ein Beispiel. Überschreiben oder löschen; unverändert wird sie nicht gedruckt.".into(),
            "• Bei Feldern mit fester Auswahl gibt es eine Auswahlliste in der Zelle.".into(),
            format!("• Datum und Uhrzeit als {DATUM_HINWEIS}, z. B. 24.12.2026 18:00."),
            "• Bilder und PDFs: Pfad zur Datei, absolut oder relativ zum Ordner dieser Tabelle (z. B. bilder/schraube.png oder labels/paket1.pdf).".into(),
            "• Zu lange Texte werden im Feld umgebrochen und verkleinert; was trotzdem nicht passt, meldet needalabel vor dem Druck.".into(),
            format!("• „{ANZAHL}“ (falls vorhanden): wie oft die Zeile gedruckt wird, 0 = überspringen."),
            "• Danach in needalabel: Seriendruck → Tabelle öffnen …".into(),
            String::new(),
        ];
        ws.write_string_with_format(0, 0, &zeilen[0], &Format::new().set_bold().set_font_size(13)).map_err(xl)?;
        for (r, t) in zeilen.iter().enumerate().skip(1) {
            ws.write_string_with_format(r as u32, 0, t, &umbruch).map_err(xl)?;
        }
        let start = zeilen.len() as u32;
        for (c, t) in ["Spalte", "Verwendet in", "Erlaubte Werte"].iter().enumerate() {
            ws.write_string_with_format(start, c as u16, *t, &fett).map_err(xl)?;
        }
        for (r, c) in spalten.iter().enumerate() {
            let r = start + 1 + r as u32;
            ws.write_string_with_format(r, 0, &c.name, &umbruch).map_err(xl)?;
            ws.write_string_with_format(r, 1, c.verwendung.join(", "), &umbruch).map_err(xl)?;
            let erlaubt = match c.art {
                Spaltenart::Zeitpunkt => DATUM_HINWEIS.to_string(),
                Spaltenart::Bild => "Pfad zur Bild- oder PDF-Datei".to_string(),
                _ => c.erlaubt().join(", "),
            };
            ws.write_string_with_format(r, 2, erlaubt, &umbruch).map_err(xl)?;
        }
        for (c, b) in [(0u16, 28.0), (1, 60.0), (2, 40.0)] {
            ws.set_column_width(c, b).map_err(xl)?;
        }
    }

    {
        let ws = wb.add_worksheet();
        ws.set_name(LISTENBLATT).map_err(xl)?;
        for (c, liste) in listen.iter().enumerate() {
            for (r, t) in liste.iter().enumerate() {
                ws.write_string(r as u32, c as u16, t).map_err(xl)?;
            }
        }
        ws.set_hidden(true);
    }

    {
        // das Etikett selbst, damit die ausgefüllte Tabelle es wieder mitbringt
        let ws = wb.add_worksheet();
        ws.set_name(VORLAGENBLATT).map_err(xl)?;
        ws.write_string(0, 0, VORLAGEN_MARKE).map_err(xl)?;
        ws.write_string(0, 1, name).map_err(xl)?;
        let json = serde_json::to_string(e).map_err(|e| format!("Vorlage: {e}"))?;
        for (r, s) in stuecke(&json).into_iter().enumerate() {
            // „|“ vorne: nie eine Formel
            ws.write_string(r as u32 + 1, 0, format!("|{s}")).map_err(xl)?;
        }
        ws.set_very_hidden(true);
    }

    wb.save(pfad).map_err(|e| match e {
        XlsxError::IoError(io) => format!("„{}“ speichern: {io}", pfad.display()),
        e => xl(e),
    })
}

// ------------------------------------------------------------------ Lesen

pub fn lesen(pfad: &Path) -> Result<Tabelle, String> {
    let endung = pfad.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    let mut t = match endung.as_str() {
        "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" => mappe_lesen(pfad)?,
        "csv" | "tsv" | "txt" => csv_lesen(pfad)?,
        "numbers" => return Err("Numbers-Dateien bitte als .xlsx oder .csv exportieren.".into()),
        _ => return Err("Unbekanntes Dateiformat. Möglich: Excel (.xlsx, .xls), OpenDocument (.ods) und CSV.".into()),
    };
    t.pfad = Some(pfad.to_path_buf());
    Ok(t)
}

fn zahl_text(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}").replace('.', ",")
    }
}

fn zelltext(d: &Data) -> String {
    match d {
        Data::Empty | Data::Error(_) => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => zahl_text(*f),
        Data::Bool(b) => if *b { "ja" } else { "nein" }.into(),
        Data::DateTime(dt) if dt.is_datetime() => {
            let (j, mo, t, h, mi, ..) = dt.to_ymd_hms_milli();
            if dt.as_f64() < 1.0 {
                format!("{h:02}:{mi:02}")
            } else if dt.as_f64().fract() == 0.0 {
                format!("{t:02}.{mo:02}.{j:04}")
            } else {
                format!("{t:02}.{mo:02}.{j:04} {h:02}:{mi:02}")
            }
        }
        Data::DateTime(dt) => zahl_text(dt.as_f64()),
        Data::DateTimeIso(s) => serie::datum_normal(s).unwrap_or_else(|| s.clone()),
        Data::DurationIso(s) => s.clone(),
    }
}

fn mappe_lesen(pfad: &Path) -> Result<Tabelle, String> {
    let mut mappe = calamine::open_workbook_auto(pfad).map_err(|e| format!("Die Datei kann nicht gelesen werden: {e}"))?;
    let blaetter = mappe.sheets_metadata().to_vec();
    let (vorlage, vorlagen_name) = eingebettete_vorlage(&mut mappe);
    let ignorieren = [HINWEISBLATT, LISTENBLATT, VORLAGENBLATT, VORLAGENBLATT_ALT];
    let blatt = blaetter
        .iter()
        .find(|b| b.name == DATENBLATT)
        .or_else(|| blaetter.iter().find(|b| b.visible == SheetVisible::Visible && !ignorieren.contains(&b.name.as_str())))
        .ok_or("Die Datei enthält kein Tabellenblatt.")?
        .name
        .clone();
    let bereich = mappe.worksheet_range(&blatt).map_err(|e| format!("Blatt „{blatt}“: {e}"))?;
    // calamine beginnt beim ersten belegten Feld: Zeilennummern bei der wirklichen Startzeile
    let erste = bereich.start().map(|(r, _)| r as usize).unwrap_or(0);
    let vorne = bereich.start().map(|(_, c)| c as usize).unwrap_or(0);
    let zeilen = bereich
        .rows()
        .enumerate()
        .map(|(n, r)| (erste + n + 1, std::iter::repeat_n(String::new(), vorne).chain(r.iter().map(zelltext)).collect()))
        .collect();
    let mut t = aus_zeilen(zeilen)?;
    t.vorlage = vorlage;
    t.vorlagen_name = vorlagen_name;
    Ok(t)
}

fn eingebettete_vorlage<R: Reader<std::io::BufReader<std::fs::File>>>(mappe: &mut R) -> (Option<Etikett>, String) {
    let Some((b, marke)) = [(VORLAGENBLATT, VORLAGEN_MARKE), (VORLAGENBLATT_ALT, VORLAGEN_MARKE_ALT)]
        .into_iter()
        .find_map(|(blatt, marke)| mappe.worksheet_range(blatt).ok().map(|b| (b, marke)))
    else {
        return (None, String::new());
    };
    if b.get_value((0, 0)).map(zelltext).as_deref() != Some(marke) {
        return (None, String::new());
    }
    let name = b.get_value((0, 1)).map(zelltext).unwrap_or_default();
    let json: String = (1..b.height() as u32)
        .filter_map(|r| b.get_value((r, 0)).map(zelltext))
        .filter_map(|s| s.strip_prefix('|').map(str::to_string))
        .collect();
    match serde_json::from_str::<Etikett>(&json) {
        Ok(e) => (Some(e), name),
        Err(_) => (None, String::new()),
    }
}

fn csv_lesen(pfad: &Path) -> Result<Tabelle, String> {
    let roh = std::fs::read(pfad).map_err(|e| format!("„{}“ lesen: {e}", pfad.display()))?;
    let text = match std::str::from_utf8(&roh) {
        Ok(s) => s.strip_prefix('\u{feff}').unwrap_or(s).to_string(),
        // ältere Excel-Exporte unter Windows
        Err(_) => encoding_rs::WINDOWS_1252.decode(&roh).0.into_owned(),
    };
    let erste = text.lines().find(|z| !z.trim().is_empty()).unwrap_or("");
    let trenner = (*b";,\t")
        .into_iter()
        .max_by_key(|t| (erste.matches(*t as char).count(), *t == b';'))
        .unwrap_or(b';');
    let mut leser = csv::ReaderBuilder::new().delimiter(trenner).has_headers(false).flexible(true).from_reader(text.as_bytes());
    let mut zeilen = Vec::new();
    for r in leser.records() {
        let r = r.map_err(|e| format!("CSV lesen: {e}"))?;
        // Position zeigt auf das Ende des vorigen Datensatzes: Zeilenenden überspringen
        let bytes = text.as_bytes();
        let mut b = r.position().map(|p| p.byte() as usize).unwrap_or(0).min(bytes.len());
        while b < bytes.len() && matches!(bytes[b], b'\r' | b'\n') {
            b += 1;
        }
        let nummer = 1 + bytes[..b].iter().filter(|&&c| c == b'\n').count();
        zeilen.push((nummer, r.iter().map(str::to_string).collect()));
    }
    aus_zeilen(zeilen)
}

/// Erste nichtleere Zeile = Überschriften; leere Zeilen fallen weg. Je Zeile: (Zeilennummer in
/// der Datei, Zellen).
fn aus_zeilen(zeilen: Vec<(usize, Vec<String>)>) -> Result<Tabelle, String> {
    let kopf_bei =
        zeilen.iter().position(|(_, z)| z.iter().any(|c| !c.trim().is_empty())).ok_or("Die Tabelle ist leer.")?;
    let mut t = Tabelle::default();
    let mut positionen = Vec::new();
    for (i, zelle) in zeilen[kopf_bei].1.iter().enumerate() {
        let name = zelle.trim();
        if name.is_empty() {
            continue;
        }
        if t.spalten.iter().any(|s| serie::schluessel(s) == serie::schluessel(name)) {
            t.warnungen.push(format!("Die Spalte „{name}“ gibt es doppelt, verwendet wird die erste."));
            continue;
        }
        t.spalten.push(name.to_string());
        positionen.push(i);
    }
    for (n, z) in zeilen.iter().skip(kopf_bei + 1) {
        let werte: Vec<String> = positionen.iter().map(|&i| z.get(i).cloned().unwrap_or_default()).collect();
        if werte.iter().any(|w| !w.trim().is_empty()) {
            t.zeilen.push(werte);
            t.zeilennummern.push(*n);
        }
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::etikett::{BildObjekt, Bilddarstellung, Objekt, QrObjekt, TextObjekt};

    fn vorlage() -> Etikett {
        let mut e = Etikett::leer(60.0, 40.0, 3.0);
        e.objekte.push(Objekt::Text(TextObjekt { inhalt: "Schraube M4".into(), feld_breite_mm: Some(40.0), ..TextObjekt::default() }));
        serie::als_spalte(&mut e, 0, "Artikel");
        let mut q = QrObjekt::text(0.0, 0.0, "", 25.0, crate::etikett::Fehlerkorrektur::M);
        q.typ = "wlan".into();
        q.felder.insert("ssid".into(), "Gast".into());
        q.felder.insert("passwort".into(), "geheim123".into());
        q.felder.insert("sicherheit".into(), "WPA".into());
        q.felder.insert("versteckt".into(), "1".into());
        e.objekte.push(Objekt::QrCode(q));
        serie::qr_felder_als_spalten(&mut e, 1);
        e.objekte.push(Objekt::Bild(BildObjekt {
            x_mm: 40.0,
            y_mm: 20.0,
            breite_mm: 15.0,
            hoehe_mm: 15.0,
            daten: String::new(),
            datei: "{Foto}".into(),
            darstellung: Bilddarstellung::Strich,
            seitenverhaeltnis: true,
            seite: 0,
            drehung: 0,
            merkmale: Default::default(),
        }));
        e
    }

    fn ordner(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("needalabel-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn spaltenbuchstaben() {
        assert_eq!(buchstabe(0), "A");
        assert_eq!(buchstabe(25), "Z");
        assert_eq!(buchstabe(26), "AA");
        assert_eq!(buchstabe(27), "AB");
        let lang = "ä".repeat(70_000);
        let s = stuecke(&lang);
        assert_eq!(s.len(), 3);
        assert_eq!(s.concat(), lang);
    }

    #[test]
    fn vorlage_der_frueheren_fassung() {
        // Tabellen, die die App noch als Labelstudio geschrieben hat, bringen ihr Etikett weiter mit
        let e = Etikett::leer(50.0, 30.0, 2.0);
        let d = ordner("alt");
        let pfad = d.join("alt.xlsx");
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name(DATENBLATT).unwrap();
        ws.write_string(0, 0, "Artikel").unwrap();
        ws.write_string(1, 0, "Schraube").unwrap();
        let ws = wb.add_worksheet();
        ws.set_name(VORLAGENBLATT_ALT).unwrap();
        ws.write_string(0, 0, VORLAGEN_MARKE_ALT).unwrap();
        ws.write_string(0, 1, "Lager").unwrap();
        ws.write_string(1, 0, format!("|{}", serde_json::to_string(&e).unwrap())).unwrap();
        wb.save(&pfad).unwrap();
        let t = lesen(&pfad).unwrap();
        assert_eq!(t.spalten, ["Artikel".to_string()]);
        assert_eq!(t.vorlage.as_ref(), Some(&e));
        assert_eq!(t.vorlagen_name, "Lager");
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn excel_hin_und_zurueck() {
        let e = vorlage();
        let d = ordner("xlsx");
        let pfad = d.join("serie.xlsx");
        vorlage_schreiben(&pfad, &e, "Lager").unwrap();
        let t = lesen(&pfad).unwrap();
        assert_eq!(t.spalten, ["Artikel", "Netzwerkname (SSID)", "Passwort", "Verschlüsselung", "Verstecktes Netzwerk", "Foto", "Anzahl"]
            .map(|s| s.to_string()));
        assert_eq!(t.zeilen.len(), 1);
        assert_eq!(t.zeilennummern, [2]);
        assert_eq!(t.zeilen[0][0], "Schraube M4");
        assert_eq!(t.zeilen[0][4], "ja");
        assert_eq!(t.zeilen[0][6], "1");
        assert_eq!(t.vorlage.as_ref(), Some(&e));
        assert_eq!(t.vorlagen_name, "Lager");
        // unveränderte Beispielzeile wird erkannt
        let s = serie::zusammenfuehren(&e, &t, 1, Some(&serie::beispiel_schluessel(&e)));
        assert!(s[0].beispiel && !s[0].druckbar());
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn csv_mit_semikolon_und_umlauten() {
        let e = vorlage();
        let d = ordner("csv");
        let pfad = d.join("serie.csv");
        vorlage_schreiben(&pfad, &e, "").unwrap();
        let t = lesen(&pfad).unwrap();
        assert_eq!(t.spalten.len(), 7);
        assert_eq!(t.zeilen[0][3], "WPA / WPA2 / WPA3");

        // Windows-1252, Komma, Leerzeile, fehlende Zellen
        std::fs::write(d.join("alt.csv"), b"Artikel,Foto\r\n\r\nM\xfcnze,\r\nZange\r\n").unwrap();
        let t = lesen(&d.join("alt.csv")).unwrap();
        assert_eq!(t.spalten, ["Artikel", "Foto"]);
        assert_eq!(t.zeilen, [vec!["Münze".to_string(), String::new()], vec!["Zange".into(), String::new()]]);
        assert_eq!(t.zeilennummern, [3, 4]);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn zahlen_als_text() {
        assert_eq!(zahl_text(3.0), "3");
        assert_eq!(zahl_text(2.5), "2,5");
    }

    #[test]
    fn bildpfad_relativ_zur_tabelle() {
        let e = vorlage();
        let d = ordner("bild");
        let roh = image::DynamicImage::ImageLuma8(image::GrayImage::new(20, 20));
        std::fs::create_dir_all(d.join("bilder")).unwrap();
        roh.save(d.join("bilder/schwarz.png")).unwrap();
        let t = Tabelle {
            spalten: ["Artikel", "Netzwerkname (SSID)", "Passwort", "Verschlüsselung", "Verstecktes Netzwerk", "Foto"].map(String::from).to_vec(),
            zeilen: vec![
                ["Zange", "Gast", "geheim123", "WPA", "nein", "bilder/schwarz.png"].map(String::from).to_vec(),
                ["Zange", "Gast", "geheim123", "WPA", "", "bilder/fehlt.png"].map(String::from).to_vec(),
            ],
            zeilennummern: vec![2, 3],
            pfad: Some(d.join("t.csv")),
            ..Tabelle::default()
        };
        let s = serie::zusammenfuehren(&e, &t, 1, None);
        assert!(s[0].druckbar(), "{:?}", s[0].gefuellt);
        assert!(!s[1].druckbar() && s[1].gefuellt.fehler.iter().any(|f| f.contains("nicht gefunden")), "{:?}", s[1].gefuellt);
        std::fs::remove_dir_all(d).ok();
    }
}
