//! Barcodes und QR-Codes: Inhalt → Module, Maße auf ganzen Druckpunkten, Hinweise.
//!
//! Strichmuster kommen aus `barcoders`, QR-Matrizen aus `qrcode` (beide MIT/Apache-2.0).
//! Code 128 wird automatisch zwischen Zeichensatz B (Text) und C (Ziffernpaare) umgeschaltet.

use barcoders::sym::{code128::Code128, code39::Code39, ean13::EAN13, ean8::EAN8};
use qrcode::{EcLevel, QrCode};

use crate::etikett::{BarcodeObjekt, Codeart, Fehlerkorrektur, QrObjekt};
use crate::zeichnen::{mm_zu_punkt, punkte_je_mm};

/// Daten für `barcoders`: Code 128 mit Zeichensatzwechseln (Ɓ = B, Ć = C).
/// Ziffernfolgen ab 4 Stellen laufen paarweise in Satz C, alles andere in Satz B.
fn code128_daten(inhalt: &str) -> Result<String, String> {
    if let Some(c) = inhalt.chars().find(|c| !(' '..='~').contains(c)) {
        return Err(format!("Code 128 kann „{c}“ nicht darstellen (nur ASCII ohne Umlaute)"));
    }
    let z: Vec<char> = inhalt.chars().collect();
    let mut aus = String::new();
    let mut satz = ' ';
    let mut wechsel = |aus: &mut String, s: char| {
        if satz != s {
            aus.push(s);
            satz = s;
        }
    };
    let mut i = 0;
    while i < z.len() {
        let lauf = z[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if lauf >= 4 {
            if lauf % 2 == 1 {
                wechsel(&mut aus, 'Ɓ');
                aus.push(z[i]);
                i += 1;
            }
            wechsel(&mut aus, 'Ć');
            let gerade = lauf - lauf % 2;
            aus.extend(&z[i..i + gerade]);
            i += gerade;
        } else {
            wechsel(&mut aus, 'Ɓ');
            aus.push(z[i]);
            i += 1;
        }
    }
    Ok(aus)
}

fn nur_ziffern(inhalt: &str, art: &str, laengen: [usize; 2]) -> Result<(), String> {
    if !inhalt.chars().all(|c| c.is_ascii_digit()) || !laengen.contains(&inhalt.len()) {
        return Err(format!(
            "{art} braucht {} Ziffern (oder {} mit Prüfziffer)",
            laengen[0], laengen[1]
        ));
    }
    Ok(())
}

/// Module des Strichcodes (true = Strich), mit Start-, Stopp- und Prüfzeichen, ohne Ruhezone.
pub fn striche(code: Codeart, inhalt: &str) -> Result<Vec<bool>, String> {
    if inhalt.is_empty() {
        return Err("kein Inhalt (leeres Feld)".into());
    }
    let module = match code {
        Codeart::Code128 => Code128::new(code128_daten(inhalt)?)
            .map_err(|e| format!("Code 128: {e}"))?
            .encode(),
        Codeart::Ean13 => {
            nur_ziffern(inhalt, "EAN-13", [12, 13])?;
            EAN13::new(inhalt).map_err(|_| "EAN-13: Prüfziffer stimmt nicht".to_string())?.encode()
        }
        Codeart::Ean8 => {
            nur_ziffern(inhalt, "EAN-8", [7, 8])?;
            EAN8::new(inhalt).map_err(|_| "EAN-8: Prüfziffer stimmt nicht".to_string())?.encode()
        }
        Codeart::Code39 => Code39::new(inhalt)
            .map_err(|_| "Code 39 kennt nur A–Z, 0–9, Leerzeichen und - . $ / + %".to_string())?
            .encode(),
    };
    Ok(module.into_iter().map(|m| m == 1).collect())
}

/// Prüfziffer nach EAN (Gewichte 3 und 1 von rechts).
fn ean_pruefziffer(ziffern: &str) -> char {
    let summe: u32 = ziffern
        .chars()
        .rev()
        .enumerate()
        .map(|(i, c)| c.to_digit(10).unwrap_or(0) * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    char::from_digit((10 - summe % 10) % 10, 10).unwrap_or('0')
}

/// Klartext unter den Strichen (EAN mit ergänzter Prüfziffer).
pub fn klartext(code: Codeart, inhalt: &str) -> String {
    match code {
        Codeart::Ean13 if inhalt.len() == 12 => format!("{inhalt}{}", ean_pruefziffer(inhalt)),
        Codeart::Ean8 if inhalt.len() == 7 => format!("{inhalt}{}", ean_pruefziffer(inhalt)),
        _ => inhalt.to_string(),
    }
}

/// Mindestens frei zu lassender Rand links und rechts, in Modulen.
pub fn ruhezone_module(code: Codeart) -> usize {
    match code {
        Codeart::Code128 | Codeart::Code39 => 10,
        Codeart::Ean13 => 11,
        Codeart::Ean8 => 7,
    }
}

/// Fertig berechneter Strichcode.
pub struct Strichcode {
    pub module: Vec<bool>,
    /// Breite eines Moduls in Druckpunkten
    pub modul_punkte: usize,
    pub text: String,
}

impl Strichcode {
    pub fn breite_punkte(&self) -> usize {
        self.module.len() * self.modul_punkte
    }
}

/// Größte ganze Modulbreite, mit der `anzahl` Module in `breite_mm` passen (mindestens 1).
fn modul_fuer(breite_mm: f32, anzahl: usize) -> usize {
    ((mm_zu_punkt(breite_mm) + 0.01) / anzahl.max(1) as f32).floor().max(1.0) as usize
}

pub fn strichcode(b: &BarcodeObjekt) -> Result<Strichcode, String> {
    let module = striche(b.code, &b.inhalt)?;
    let modul_punkte = modul_fuer(b.breite_mm, module.len());
    Ok(Strichcode { modul_punkte, text: klartext(b.code, &b.inhalt), module })
}

fn ec(f: Fehlerkorrektur) -> EcLevel {
    match f {
        Fehlerkorrektur::L => EcLevel::L,
        Fehlerkorrektur::M => EcLevel::M,
        Fehlerkorrektur::Q => EcLevel::Q,
        Fehlerkorrektur::H => EcLevel::H,
    }
}

/// Fertig berechneter QR-Code.
pub struct Qr {
    /// Module je Seite
    pub seite: usize,
    /// zeilenweise, true = dunkel
    pub module: Vec<bool>,
    pub modul_punkte: usize,
    pub version: i16,
}

impl Qr {
    pub fn kante_punkte(&self) -> usize {
        self.seite * self.modul_punkte
    }

    pub fn dunkel(&self, x: usize, y: usize) -> bool {
        self.module[y * self.seite + x]
    }
}

pub fn qr(q: &QrObjekt) -> Result<Qr, String> {
    let inhalt = crate::qrdaten::inhalt_von(q)?;
    let code = QrCode::with_error_correction_level(inhalt.as_bytes(), ec(q.fehlerkorrektur))
        .map_err(|_| "zu viel Inhalt für einen QR-Code".to_string())?;
    let seite = code.width();
    let version = match code.version() {
        qrcode::Version::Normal(v) | qrcode::Version::Micro(v) => v,
    };
    Ok(Qr { seite, module: code.to_colors().into_iter().map(|f| f == qrcode::Color::Dark).collect(), modul_punkte: modul_fuer(q.groesse_mm, seite), version })
}

fn mm(punkte: f32) -> String {
    format!("{:.1}", punkte / punkte_je_mm()).replace('.', ",")
}

/// Hinweis für die Eigenschaften: tatsächliche Maße, Modulbreite, Ruhezone, Warnungen.
pub fn barcode_hinweis(b: &BarcodeObjekt) -> String {
    match strichcode(b) {
        Err(e) => format!("⚠ {e}"),
        Ok(s) => {
            let mut t = format!(
                "{} Module · Strich {} Punkt{} ({} mm) · {} mm breit",
                s.module.len(),
                s.modul_punkte,
                if s.modul_punkte == 1 { "" } else { "e" },
                mm(s.modul_punkte as f32),
                mm(s.breite_punkte() as f32),
            );
            let ruhe = ruhezone_module(b.code) * s.modul_punkte;
            t.push_str(&format!("\nlinks und rechts {} mm frei lassen", mm(ruhe as f32)));
            if s.breite_punkte() as f32 > mm_zu_punkt(b.breite_mm) + 0.5 {
                t.push_str("\n⚠ passt nicht in die Breite – breiter machen oder kürzen");
            } else if s.modul_punkte < 2 {
                t.push_str("\n⚠ nur 1 Punkt je Strich – breiter machen, sonst schwer lesbar");
            }
            t
        }
    }
}

pub fn qr_hinweis(q: &QrObjekt) -> String {
    match qr(q) {
        Err(e) => format!("⚠ {e}"),
        Ok(c) => {
            let mut t = format!(
                "Version {} · {} × {} Module · Modul {} Punkte ({} mm) · {} mm",
                c.version,
                c.seite,
                c.seite,
                c.modul_punkte,
                mm(c.modul_punkte as f32),
                mm(c.kante_punkte() as f32),
            );
            t.push_str(&format!("\nringsum {} mm frei lassen", mm((4 * c.modul_punkte) as f32)));
            if c.kante_punkte() as f32 > mm_zu_punkt(q.groesse_mm) + 0.5 {
                t.push_str("\n⚠ passt nicht in die Größe – größer machen oder kürzen");
            } else if c.modul_punkte < 3 {
                t.push_str("\n⚠ Module sehr klein – größer machen, sonst schwer lesbar");
            }
            t
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code128_schaltet_saetze() {
        assert_eq!(code128_daten("ABC").unwrap(), "ƁABC");
        assert_eq!(code128_daten("123456").unwrap(), "Ć123456");
        assert_eq!(code128_daten("12345").unwrap(), "Ɓ1Ć2345");
        assert_eq!(code128_daten("AB12").unwrap(), "ƁAB12");
        assert_eq!(code128_daten("AB1234").unwrap(), "ƁABĆ1234");
        assert_eq!(code128_daten("A123B").unwrap(), "ƁA123B");
        assert!(code128_daten("Größe").is_err());
    }

    #[test]
    fn ean_pruefziffern() {
        assert_eq!(ean_pruefziffer("400638133393"), '1');
        assert_eq!(klartext(Codeart::Ean13, "400638133393"), "4006381333931");
        assert_eq!(klartext(Codeart::Ean8, "9638507"), "96385074");
        assert!(striche(Codeart::Ean13, "4006381333932").is_err());
        assert!(striche(Codeart::Ean13, "40063813339").is_err());
        assert_eq!(striche(Codeart::Ean13, "400638133393").unwrap().len(), 95);
        assert_eq!(striche(Codeart::Ean8, "9638507").unwrap().len(), 67);
    }

    #[test]
    fn module_auf_ganzen_punkten() {
        let b = BarcodeObjekt {
            x_mm: 0.0,
            y_mm: 0.0,
            inhalt: "LABELSTUDIO".into(),
            code: Codeart::Code128,
            breite_mm: 50.0,
            hoehe_mm: 10.0,
            klartext: true,
            drehung: 0,
            merkmale: Default::default(),
        };
        let s = strichcode(&b).unwrap();
        // 50 mm = 590,6 Punkte; 11 Zeichen B + Start, Prüf, Stopp = 14×11+2 = 156 Module → 3 Punkte
        assert_eq!(s.module.len(), 156);
        assert_eq!(s.modul_punkte, 3);
        assert!(s.breite_punkte() as f32 <= mm_zu_punkt(50.0));
    }
}
