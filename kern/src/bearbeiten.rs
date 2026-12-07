//! Regeln beim Bearbeiten eines Etiketts, wie sie die Desktop-Fassung anwendet (aus
//! `app/src/main.rs` übernommen), damit die Handy-Fassung genauso arbeitet: Größe an den
//! Anfassern, magnetisches Raster, Ausrichten und Anordnen, Drehen um die sichtbare Mitte,
//! Bilder einpassen und skalieren, Namen der Objekte für Listen und Meldungen.

use crate::etikett::{Etikett, Lage, Objekt, BildObjekt};
use crate::{bild, qrdaten, serie, zeichnen};

/// Wählbare Rasterweiten in mm
pub const RASTER: [f32; 6] = [0.5, 1.0, 2.0, 2.5, 5.0, 10.0];
/// Abstand der kräftigeren Rasterlinien in mm (ein Vielfaches jeder Rasterweite)
pub const RASTER_GROB: f32 = 10.0;

/// 58 → „58“, 1.5 → „1,5“
pub fn kurz(v: f32) -> String {
    format!("{}", (v * 10.0).round() / 10.0).replace('.', ",")
}

/// Wert auf das nächste Vielfache von `r`
pub fn am_raster(v: f32, r: f32) -> f32 {
    (v / r).round() * r
}

/// Umriss eines Objekts, wie es mit den Beispielwerten gezeigt wird
pub fn gezeigter_umriss(e: &Etikett, o: &Objekt) -> (f32, f32, f32, f32) {
    let probe = Etikett { objekte: vec![o.clone()], beispielwerte: e.beispielwerte.clone(), ..Etikett::leer(0.0, 0.0, 0.0) };
    zeichnen::umriss(&serie::mit_beispielen(&probe).objekte[0])
}

/// Verschiebt das Objekt so, dass die linke obere Ecke seines Umrisses auf dem Raster liegt.
pub fn an_raster_legen(e: &Etikett, o: &mut Objekt, r: f32) {
    let (ux, uy, _, _) = gezeigter_umriss(e, o);
    o.verschieben(am_raster(ux, r) - ux, am_raster(uy, r) - uy);
}

/// Alle Objekte mit der linken oberen Ecke ihres Umrisses ans Raster; liefert, wie viele sich bewegt haben.
pub fn alle_ans_raster(e: &mut Etikett, r: f32) -> usize {
    let gezeigt = serie::mit_beispielen(e);
    let mut bewegt = 0;
    for (o, g) in e.objekte.iter_mut().zip(&gezeigt.objekte) {
        let (ux, uy, _, _) = zeichnen::umriss(g);
        let (dx, dy) = (am_raster(ux, r) - ux, am_raster(uy, r) - uy);
        if dx.abs() > 0.001 || dy.abs() > 0.001 {
            o.verschieben(dx, dy);
            bewegt += 1;
        }
    }
    bewegt
}

/// Rasterlinien als SVG-Pfad in mm: alle `schritt` mm, ohne die Ränder.
pub fn rasterlinien(breite: f32, hoehe: f32, schritt: f32) -> String {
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

// ------------------------------------------------------------------ Namen

/// Kurze Beschreibung nach Art und Inhalt, z. B. „Text „Hallo““
pub fn beschreibung(o: &Objekt) -> String {
    match o {
        Objekt::Text(t) => {
            let erste: String = t.inhalt.lines().next().unwrap_or("").chars().take(24).collect();
            format!("Text „{erste}“")
        }
        Objekt::Rahmen(r) => format!("Rahmen {} × {} mm", kurz(r.breite_mm), kurz(r.hoehe_mm)),
        Objekt::Flaeche(f) => format!("Graufläche {} %", f.grau_prozent.round()),
        Objekt::Barcode(b) => {
            let k: String = b.inhalt.chars().take(20).collect();
            format!("{} „{k}“", b.code.name())
        }
        Objekt::QrCode(q) => {
            let t = qrdaten::typ(&q.typ).unwrap_or(&qrdaten::TYPEN[0]);
            let k = q.felder.get(t.kurz).filter(|w| !w.trim().is_empty()).unwrap_or(&q.inhalt);
            let erste: String = k.lines().next().unwrap_or("").chars().take(24).collect();
            if t.schluessel == "text" { format!("QR-Code „{erste}“") } else { format!("QR {} „{erste}“", t.titel) }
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

/// Name in der Objektliste: der eigene, sonst die Beschreibung
pub fn listenname(o: &Objekt) -> String {
    let eigen = o.merkmale().name.trim();
    if eigen.is_empty() { beschreibung(o) } else { eigen.to_string() }
}

/// Drehung zum Anzeigen, z. B. „90°“; Rahmen und Flächen haben keine (sie tauschen nur Breite und Höhe)
pub fn drehung_text(o: &Objekt) -> Option<String> {
    match o {
        Objekt::Rahmen(_) | Objekt::Flaeche(_) => None,
        Objekt::Bild(b) => Some(format!("{}°", b.drehung % 360)),
        o => Some(format!("{}°", o.drehung())),
    }
}

// ------------------------------------------------------------------ Bilder

/// Eingebettetes PDF? (Base64 von „%PDF-“ beginnt mit „JVBER“) oder PDF-Datei
pub fn ist_pdf_bild(b: &BildObjekt) -> bool {
    b.daten.trim_start().starts_with("JVBER") || b.datei.trim().to_lowercase().ends_with(".pdf")
}

/// Beschreibung der Bildquelle für die Eigenschaften
pub fn bild_quelle(b: &BildObjekt) -> String {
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

/// Bild so groß wie möglich ganz aufs Etikett, mittig
pub fn bild_einpassen(b: &mut BildObjekt, etikett_mm: (f32, f32)) {
    let (w, h) = etikett_mm;
    let a = zeichnen::bild_seitenverhaeltnis(b).filter(|_| b.seitenverhaeltnis).unwrap_or(b.breite_mm / b.hoehe_mm.max(0.1));
    let (nb, nh) = if w / h > a { (h * a, h) } else { (w, w / a) };
    (b.breite_mm, b.hoehe_mm) = (nb, nh);
    (b.x_mm, b.y_mm) = ((w - nb) / 2.0, (h - nh) / 2.0);
}

/// Maßstab gegenüber der Originalgröße in Prozent (nur PDFs)
pub fn massstab(b: &BildObjekt) -> Option<f32> {
    match zeichnen::bild_originalgroesse(b) {
        Some((ob, oh)) if ob > 0.0 && oh > 0.0 => Some((b.breite_mm / ob).min(b.hoehe_mm / oh) * 100.0),
        _ => None,
    }
}

/// Maßstab als Text, z. B. „141,4“ (leer ohne Originalgröße)
pub fn massstab_text(b: &BildObjekt) -> String {
    massstab(b).map(|m| format!("{}", (m * 10.0).round() / 10.0).replace('.', ",")).unwrap_or_default()
}

/// Größe = Originalgröße × Maßstab (1 … 2000 %), die linke obere Ecke bleibt
pub fn massstab_setzen(b: &mut BildObjekt, prozent: f32) -> bool {
    if !(1.0..=2000.0).contains(&prozent) {
        return false;
    }
    let Some((ob, oh)) = zeichnen::bild_originalgroesse(b) else { return false };
    (b.breite_mm, b.hoehe_mm) = (ob * prozent / 100.0, oh * prozent / 100.0);
    true
}

/// Breite oder Höhe eines Bilds setzen; mit festem Seitenverhältnis folgt die andere Seite.
pub fn bild_groesse_setzen(b: &mut BildObjekt, breite: Option<f32>, hoehe: Option<f32>) {
    let a = if b.seitenverhaeltnis { zeichnen::bild_seitenverhaeltnis(b) } else { None };
    match (breite, hoehe, a) {
        (Some(nb), _, Some(a)) => (b.breite_mm, b.hoehe_mm) = (nb, nb / a),
        (None, Some(nh), Some(a)) => (b.breite_mm, b.hoehe_mm) = (nh * a, nh),
        (nb, nh, _) => {
            b.breite_mm = nb.unwrap_or(b.breite_mm);
            b.hoehe_mm = nh.unwrap_or(b.hoehe_mm);
        }
    }
}

/// PDF-Seite wechseln (ab 0); mit festem Seitenverhältnis passt sich die Höhe an.
pub fn bild_seite_setzen(b: &mut BildObjekt, seite: u32) -> bool {
    if seite == b.seite || !zeichnen::bild_pdf_seiten(b).is_some_and(|n| (seite as usize) < n) {
        return false;
    }
    b.seite = seite;
    if let Some(a) = zeichnen::bild_seitenverhaeltnis(b).filter(|_| b.seitenverhaeltnis) {
        b.hoehe_mm = b.breite_mm / a;
    }
    true
}

/// Seitenverhältnis behalten ein- oder ausschalten; beim Einschalten passt das Feld wieder ums Bild.
pub fn bild_seitenverhaeltnis_setzen(b: &mut BildObjekt, an: bool) {
    b.seitenverhaeltnis = an;
    if let Some(a) = zeichnen::bild_seitenverhaeltnis(b).filter(|_| an) {
        b.hoehe_mm = b.breite_mm / a;
    }
}

// ------------------------------------------------------------------ Anordnen, Ausrichten, Drehen

/// Nach vorn, ganz nach vorn, nach hinten, ganz nach hinten („vorn“, „ganz_vorn“, „hinten“,
/// „ganz_hinten“); liefert die neue Stelle.
pub fn anordnen(e: &mut Etikett, i: usize, aktion: &str) -> usize {
    let anzahl = e.objekte.len();
    if i >= anzahl {
        return i;
    }
    let ziel = match aktion {
        "vorn" => (i + 1).min(anzahl - 1),
        "ganz_vorn" => anzahl - 1,
        "hinten" => i.saturating_sub(1),
        _ => 0,
    };
    let o = e.objekte.remove(i);
    e.objekte.insert(ziel, o);
    ziel
}

/// Am Etikett ausrichten: „mitte_waagerecht“, „mitte_senkrecht“, „mitte_beide“, „rand_links“,
/// „rand_rechts“, „rand_oben“, „rand_unten“ (gemessen am gezeigten Umriss)
pub fn ausrichten(e: &mut Etikett, i: usize, aktion: &str) {
    let (w, h) = e.ansicht_mm();
    let Some(o) = e.objekte.get(i) else { return };
    let (ux, uy, ub, uh) = gezeigter_umriss(e, o);
    let (dx, dy) = match aktion {
        "mitte_waagerecht" => ((w - ub) / 2.0 - ux, 0.0),
        "mitte_senkrecht" => (0.0, (h - uh) / 2.0 - uy),
        "mitte_beide" => ((w - ub) / 2.0 - ux, (h - uh) / 2.0 - uy),
        "rand_links" => (-ux, 0.0),
        "rand_rechts" => (w - ub - ux, 0.0),
        "rand_oben" => (0.0, -uy),
        "rand_unten" => (0.0, h - uh - uy),
        _ => return,
    };
    e.objekte[i].verschieben(dx, dy);
}

/// Um 90° drehen; die sichtbare Mitte bleibt stehen (Text, Barcode, QR-Code drehen sonst um
/// ihren Anker). Liefert die Meldung, z. B. „Text gedreht: 90°“.
pub fn drehen_um_mitte(e: &mut Etikett, i: usize, uhrzeigersinn: bool) -> String {
    let mitte = |e: &Etikett, o: &Objekt| {
        let (x, y, b, h) = gezeigter_umriss(e, o);
        (x + b / 2.0, y + h / 2.0)
    };
    let Some(o) = e.objekte.get(i) else { return String::new() };
    let vorher = mitte(e, o);
    e.objekte[i].drehen(uhrzeigersinn);
    let nachher = mitte(e, &e.objekte[i]);
    let o = &mut e.objekte[i];
    o.verschieben(vorher.0 - nachher.0, vorher.1 - nachher.1);
    match drehung_text(o) {
        Some(d) => format!("{} gedreht: {d}", o.name()),
        None => format!("{} gedreht: Breite und Höhe getauscht", o.name()),
    }
}

/// Lage beim Gestalten wechseln; wechselt Hoch/Quer, bleiben alle Objekte auf der Fläche.
/// Liefert die Meldung zur neuen Lage.
pub fn lage_setzen(e: &mut Etikett, lage: Lage) -> String {
    let drehen = e.lage.ist_hoch() != lage.ist_hoch();
    e.lage = lage;
    if drehen {
        let (w, h) = e.ansicht_mm();
        for o in &mut e.objekte {
            let (x, y) = o.position();
            o.verschieben(x.clamp(0.0, (w - 2.0).max(0.0)) - x, y.clamp(0.0, (h - 2.0).max(0.0)) - y);
        }
    }
    let format = if quer_gezeigt(e) { "Querformat" } else { "Hochformat" };
    let druck = match lage {
        Lage::Hoch => "gedruckt wird wie gestaltet",
        Lage::Quer => "zum Druck 90° gedreht, der linke Rand kommt zuerst aus dem Drucker",
        Lage::QuerGegen => "zum Druck 90° gedreht, der rechte Rand kommt zuerst aus dem Drucker",
    };
    format!("{format}: {druck}")
}

/// Die Zeichenfläche zeigt das Etikett quer (breiter als hoch); bei quadratischen zählt die Lage.
pub fn quer_gezeigt(e: &Etikett) -> bool {
    let (b, h) = e.ansicht_mm();
    if (b - h).abs() < 0.01 { !e.lage.ist_hoch() } else { b > h }
}

// ------------------------------------------------------------------ Größe an den Anfassern

/// Ein Zug an einem Anfasser: `nr` 0 = oben links, im Uhrzeigersinn bis 7 = links Mitte;
/// `start` ist die Zeigerposition beim Anfassen (mm), `rahmen` der gezeigte Umriss.
#[derive(Clone, Debug)]
pub struct Griffzug {
    pub nr: i32,
    pub start: (f32, f32),
    pub rahmen: (f32, f32, f32, f32),
    pub objekt: Objekt,
}

/// Welche Kanten ein Anfasser bewegt: (links, rechts, oben, unten)
pub fn griff_kanten(nr: i32) -> (bool, bool, bool, bool) {
    (matches!(nr, 0 | 6 | 7), matches!(nr, 2..=4), matches!(nr, 0..=2), matches!(nr, 4..=6))
}

/// Behält das Objekt beim Ziehen an den Anfassern sein Seitenverhältnis (sofern nicht frei)?
/// QR-Codes sind ohnehin quadratisch, freier Text skaliert die Schrift, und ein Textfeld mit
/// automatischer Höhe richtet die Höhe nach dem Inhalt.
pub fn seitenverhaeltnis_beim_ziehen(o: &Objekt) -> bool {
    match o {
        Objekt::Rahmen(_) | Objekt::Flaeche(_) | Objekt::Bild(_) | Objekt::Barcode(_) => true,
        Objekt::Text(t) => t.feld_breite_mm.is_some() && t.feld_hoehe_mm.is_some(),
        Objekt::QrCode(_) => false,
    }
}

/// Objekt nach Ziehen am Anfasser bis zur Zeigerposition (x, y). Freier Text wird skaliert,
/// Text im Feld und alle anderen Objekte ändern ihr Rechteck; gezogene Kanten rasten auf `r` mm
/// ein (0 = gar nicht). Das Seitenverhältnis bleibt, außer `frei`.
pub fn groesse_aendern(e: &Etikett, g: &Griffzug, x: f32, y: f32, r: f32, frei: bool) -> Objekt {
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

/// Größe eines ungedrehten Objekts ändern: Anfasser `nr` um (dx, dy) gezogen, `rahmen` ist der
/// Umriss beim Anfassen; gezogene Kanten rasten auf `r` mm ein (0 = gar nicht).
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::etikett::{Objekt, RahmenObjekt};

    fn rahmen(x: f32, y: f32, b: f32, h: f32) -> Objekt {
        Objekt::Rahmen(RahmenObjekt { x_mm: x, y_mm: y, breite_mm: b, hoehe_mm: h, staerke_mm: 0.5, merkmale: Default::default() })
    }

    #[test]
    fn anordnen_und_ausrichten() {
        let mut e = Etikett::leer(50.0, 30.0, 2.0);
        e.objekte = vec![rahmen(1.0, 1.0, 10.0, 10.0), rahmen(5.0, 5.0, 4.0, 4.0)];
        assert_eq!(anordnen(&mut e, 1, "ganz_hinten"), 0);
        ausrichten(&mut e, 0, "mitte_beide");
        let (x, y) = e.objekte[0].position();
        assert!((x - 23.0).abs() < 0.01 && (y - 13.0).abs() < 0.01);
        ausrichten(&mut e, 1, "rand_rechts");
        assert!((e.objekte[1].position().0 - 40.0).abs() < 0.01);
    }

    #[test]
    fn ecke_behaelt_seitenverhaeltnis() {
        let e = Etikett::leer(50.0, 30.0, 2.0);
        let g = Griffzug { nr: 4, start: (20.0, 10.0), rahmen: (0.0, 0.0, 20.0, 10.0), objekt: rahmen(0.0, 0.0, 20.0, 10.0) };
        let Objekt::Rahmen(r) = groesse_aendern(&e, &g, 30.0, 12.0, 0.0, false) else { panic!() };
        assert!((r.breite_mm - 30.0).abs() < 0.01 && (r.hoehe_mm - 15.0).abs() < 0.01);
        let Objekt::Rahmen(r) = groesse_aendern(&e, &g, 30.0, 12.0, 0.0, true) else { panic!() };
        assert!((r.breite_mm - 30.0).abs() < 0.01 && (r.hoehe_mm - 12.0).abs() < 0.01);
    }
}
