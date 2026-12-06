//! Testetikett im aktuellen Format: Rahmen 1,5 mm vom Rand, Millimeterlineal oben und links,
//! Mittelkreuz, Graustufen 0–100 % und die Druckwerte als Text. Zeigt, ob das Bild mittig,
//! vollständig und mit unterscheidbaren Grautönen auf dem Etikett landet.
//!
//! Gebaut aus gewöhnlichen Objekten, damit es denselben Weg geht wie jedes andere Etikett.

use crate::etikett::{Ausrichtung, Etikett, FlaechenObjekt, Objekt, RahmenObjekt, TextObjekt};
use crate::profil::Geraeteprofil;

/// Strichbreite der Linealstriche: 2 Punkte bei 300 dpi
const STRICH: f32 = 0.17;

/// Gefülltes Rechteck als Rahmen, dessen Linie die ganze Fläche deckt (scharf, ohne Raster).
fn balken(x: f32, y: f32, b: f32, h: f32) -> Objekt {
    Objekt::Rahmen(RahmenObjekt { x_mm: x, y_mm: y, breite_mm: b, hoehe_mm: h, staerke_mm: b.min(h), merkmale: Default::default() })
}

fn text(x: f32, y: f32, inhalt: impl Into<String>, pt: f32, fett: bool, ausrichtung: Ausrichtung) -> Objekt {
    Objekt::Text(TextObjekt { x_mm: x, y_mm: y, inhalt: inhalt.into(), groesse_pt: pt, fett, ausrichtung, ..TextObjekt::default() })
}

/// 58 → „58“, 1.5 → „1,5“
fn zahl(v: f32) -> String {
    let gerundet = (v * 100.0).round() / 100.0;
    format!("{gerundet}").replace('.', ",")
}

pub fn testetikett(breite_mm: f32, hoehe_mm: f32, luecke_mm: f32, profil: &Geraeteprofil, zeitpunkt: &str) -> Etikett {
    let (b, h) = (breite_mm, hoehe_mm);
    let mut o = Vec::new();
    use Ausrichtung::{Links, Mitte, Rechts};

    // Rahmen 1,5 mm vom Rand
    o.push(Objekt::Rahmen(RahmenObjekt { x_mm: 1.5, y_mm: 1.5, breite_mm: b - 3.0, hoehe_mm: h - 3.0, staerke_mm: 0.25, merkmale: Default::default() }));

    // Lineal oben und links, in mm ab Etikettrand, nur innerhalb des Rahmens
    let laenge = |i: u32| if i.is_multiple_of(10) { 2.0 } else if i.is_multiple_of(5) { 1.4 } else { 0.8 };
    let mut i = 2u32;
    while (i as f32) < b - 1.5 {
        o.push(balken(i as f32 - STRICH / 2.0, 1.5, STRICH, laenge(i)));
        if i.is_multiple_of(10) && (i as f32) < b - 3.0 {
            o.push(text(i as f32, 3.9, i.to_string(), 5.0, false, Mitte));
        }
        i += 1;
    }
    let mut i = 2u32;
    while (i as f32) < h - 1.5 {
        o.push(balken(1.5, i as f32 - STRICH / 2.0, laenge(i), STRICH));
        if i.is_multiple_of(10) && (i as f32) < h - 3.0 {
            o.push(text(4.0, i as f32 - 0.7, i.to_string(), 5.0, false, Links));
        }
        i += 1;
    }

    // Mittelkreuz mit Quadrat
    let (mx, my) = (b / 2.0, h / 2.0);
    let k = (h / 8.0).min(b / 8.0).min(4.0);
    o.push(balken(mx - k, my - STRICH / 2.0, 2.0 * k, STRICH));
    o.push(balken(mx - STRICH / 2.0, my - k, STRICH, 2.0 * k));
    o.push(Objekt::Rahmen(RahmenObjekt {
        x_mm: mx - k * 0.375,
        y_mm: my - k * 0.375,
        breite_mm: k * 0.75,
        hoehe_mm: k * 0.75,
        staerke_mm: STRICH,
        merkmale: Default::default(),
    }));

    // Texte – ausführlich ab 50 × 58 mm, sonst nur das Format
    let format = format!("{} × {} mm", zahl(b), zahl(h));
    let werte = format!(
        "Lücke {} mm · Versatz {}{} mm · Dichte {}",
        zahl(luecke_mm),
        if profil.versatz_y_mm >= 0.0 { "+" } else { "" },
        zahl(profil.versatz_y_mm),
        profil.dichte
    );
    let gross = b >= 50.0 && h >= 58.0;
    if gross {
        o.push(text(mx, 8.0, format, 13.0, true, Mitte));
        o.push(text(mx, 14.0, "needalabel · Testetikett", 6.5, false, Mitte));
        o.push(text(mx, 17.0, werte, 6.0, false, Mitte));
        o.push(text(mx, 19.8, profil.anschluss.beschreibung(), 6.0, false, Mitte));
        o.push(text(mx, my + k + 2.0, "Mitte", 6.0, false, Mitte));
        o.push(text(mx, h - 15.0, zeitpunkt, 6.0, false, Mitte));
    } else {
        o.push(text(mx, 6.6, format, 8.0, true, Mitte));
        if h >= 35.0 {
            o.push(text(mx, 10.6, werte, 5.0, false, Mitte));
        }
    }

    // Graustufen 0–100 % in Zehnerschritten (Punktraster mit Kennlinie)
    let streifen = b - 14.0;
    let feld = streifen / 11.0;
    let sh = if gross { 4.0 } else { (h * 0.1).clamp(2.0, 4.0) };
    let sy = if gross { h - 10.0 } else { h - sh - 4.0 };
    for s in 0..=10 {
        o.push(Objekt::Flaeche(FlaechenObjekt {
            x_mm: 7.0 + s as f32 * feld,
            y_mm: sy,
            breite_mm: feld,
            hoehe_mm: sh,
            grau_prozent: s as f32 * 10.0,
            merkmale: Default::default(),
        }));
    }
    o.push(Objekt::Rahmen(RahmenObjekt { x_mm: 7.0, y_mm: sy, breite_mm: streifen, hoehe_mm: sh, staerke_mm: 0.1, merkmale: Default::default() }));
    if gross {
        o.push(text(7.0, sy + sh + 0.8, "0 %", 5.0, false, Links));
        o.push(text(mx, sy + sh + 0.8, "50 %", 5.0, false, Mitte));
        o.push(text(b - 7.0, sy + sh + 0.8, "100 %", 5.0, false, Rechts));
    }

    Etikett { breite_mm: b, hoehe_mm: h, luecke_mm, objekte: o, beispielwerte: Default::default(), lage: Default::default() }
}

/// Testetikett für Bandetiketten (Brother P-touch), quer gestaltet: Rahmen genau um den
/// bedruckbaren Streifen zwischen den Vorschubrändern, Millimeterstriche entlang des Bands, in
/// der Mitte Bandbreite, Länge und Zeitpunkt. Zeigt, ob der Druck mittig auf dem Band liegt und
/// ob Länge und Rand stimmen.
pub fn bandetikett(breite_mm: f32, laenge_mm: f32, profil: &Geraeteprofil, zeitpunkt: &str) -> Etikett {
    use crate::etikett::Lage;
    let druckbar = profil.modell.druckbar_mm(breite_mm).unwrap_or(breite_mm).min(breite_mm);
    let oben = (breite_mm - druckbar) / 2.0;
    let rand = profil.band.rand_mm.max(crate::ptouch::MIN_RAND_MM).min(laenge_mm / 4.0);
    let innen = laenge_mm - 2.0 * rand;
    let mut o = vec![Objekt::Rahmen(RahmenObjekt {
        x_mm: rand,
        y_mm: oben,
        breite_mm: innen,
        hoehe_mm: druckbar,
        staerke_mm: 0.3,
        merkmale: Default::default(),
    })];
    // Striche jeden Millimeter ab dem Bandanfang, länger bei 5 und 10 mm
    let strich = |i: u32| if i.is_multiple_of(10) { 0.35 } else if i.is_multiple_of(5) { 0.25 } else { 0.15 } * druckbar;
    let mut i = rand.ceil() as u32;
    while (i as f32) < laenge_mm - rand {
        o.push(balken(i as f32 - STRICH / 2.0, oben, STRICH, strich(i)));
        i += 1;
    }
    // Text im Feld unter den Strichen; zu lang für ein kurzes Band: kleiner
    o.push(Objekt::Text(TextObjekt {
        x_mm: rand + 0.5,
        y_mm: oben + druckbar * 0.4,
        inhalt: format!("{} mm · {} mm · {zeitpunkt}", zahl(breite_mm), zahl(laenge_mm)),
        groesse_pt: (druckbar * 0.32 / 0.3528).clamp(4.0, 12.0),
        fett: true,
        ausrichtung: Ausrichtung::Mitte,
        feld_breite_mm: Some(innen - 1.0),
        feld_hoehe_mm: Some(druckbar * 0.55),
        anpassen: crate::etikett::Anpassung::Verkleinern,
        min_groesse_pt: 2.5,
        ..TextObjekt::default()
    }));
    Etikett { breite_mm, hoehe_mm: laenge_mm, luecke_mm: 0.0, objekte: o, beispielwerte: Default::default(), lage: Lage::Quer }
}

/// Ortszeit als „29.11.2026 16:05“.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn jetzt() -> String {
    // SAFETY: time und localtime_r mit gültigen Zeigern
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return String::new();
        }
        format!("{:02}.{:02}.{} {:02}:{:02}", tm.tm_mday, tm.tm_mon + 1, tm.tm_year + 1900, tm.tm_hour, tm.tm_min)
    }
}

/// Ortszeit als „29.11.2026 16:05“.
#[cfg(windows)]
pub fn jetzt() -> String {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
    // SAFETY: gültiger Zeiger auf SYSTEMTIME
    let t = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!("{:02}.{:02}.{} {:02}:{:02}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute)
}

/// Ohne Zeitzonen-Bibliothek: Weltzeit (UTC).
#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
pub fn jetzt() -> String {
    let s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Tage seit 1970 → Datum (Verfahren nach Howard Hinnant)
    let z = s.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let tag = doy - (153 * mp + 2) / 5 + 1;
    let monat = if mp < 10 { mp + 3 } else { mp - 9 };
    let jahr = yoe + era * 400 + i64::from(monat <= 2);
    let sek = s.rem_euclid(86_400);
    format!("{tag:02}.{monat:02}.{jahr} {:02}:{:02} UTC", sek / 3600, sek % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zeichnen;

    #[test]
    fn alles_liegt_auf_dem_etikett() {
        let p = Geraeteprofil::d530_pro();
        for (b, h) in [(100.0, 150.0), (58.0, 60.0), (58.0, 40.0), (50.0, 30.0), (20.0, 12.0)] {
            let e = testetikett(b, h, 3.0, &p, "29.11.2026 12:00");
            for obj in &e.objekte {
                let (x, y, w, hh) = zeichnen::umriss(obj);
                assert!(x >= 0.0 && y >= 0.0 && x + w <= b + 0.01 && y + hh <= h + 0.01, "{b}×{h}: {obj:?}");
            }
            let bild = crate::vorschaubild(&e, crate::profil::Modell::D530Pro);
            assert_eq!((bild.breite, bild.hoehe), zeichnen::bildgroesse(b, h));
        }
    }

    #[test]
    fn bandetikett_liegt_im_druckbaren_streifen() {
        let p = Geraeteprofil::pt_p300bt();
        for (b, l) in [(12.0, 50.0), (9.0, 40.0), (6.0, 30.0), (3.5, 25.0)] {
            let e = bandetikett(b, l, &p, "01.12.2026 12:00");
            let (ab, ah) = e.ansicht_mm();
            assert_eq!((ab, ah), (l, b));
            let druckbar = p.modell.druckbar_mm(b).unwrap();
            for obj in &e.objekte {
                let (x, y, w, hh) = zeichnen::umriss(obj);
                assert!(x >= 2.4 && x + w <= l - 2.4 + 0.01, "{b}×{l}: {obj:?}");
                assert!(y >= (b - druckbar) / 2.0 - 0.01 && y + hh <= (b + druckbar) / 2.0 + 0.2, "{b}×{l}: {obj:?}");
            }
            // es wird auch etwas gedruckt
            let bild = crate::druckbild(&e, &p);
            assert!((0..bild.hoehe).any(|y| (0..bild.breite).any(|x| bild.ist_schwarz(x, y))));
        }
    }

    #[test]
    fn zahlen_deutsch() {
        assert_eq!(zahl(58.0), "58");
        assert_eq!(zahl(1.5), "1,5");
        assert_eq!(zahl(367.5), "367,5");
    }

    #[test]
    fn zeit_hat_form() {
        let t = jetzt();
        assert_eq!(t.as_bytes()[2], b'.', "{t}");
        assert!(t.len() >= 16, "{t}");
    }
}
