//! Bilder auf dem Etikett: einbetten (Raster verkleinert als Graustufen-PNG, PDF unverändert,
//! jeweils in Base64), aus Datei laden (für Bildspalten im Seriendruck) und für den Druck abtasten.
//!
//! PDF-Seiten werden mit `hayro` (MIT/Apache-2.0) gezeichnet – so fein, wie das Objekt auf dem
//! Etikett groß ist, in Stufen von 2^¼, damit nicht jede kleine Größenänderung neu zeichnet.
//! Dekodierte Bilder werden zwischengespeichert, damit Ziehen und Seriendruck flüssig bleiben.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine;
use image::{DynamicImage, GrayAlphaImage, ImageFormat};

/// Längere Seite einer gezeichneten PDF-Seite höchstens (≈ 50 cm bei 300 dpi)
pub const MAX_PDF_KANTE: f32 = 6000.0;

/// Längere Seite eingebetteter Bilder in Pixeln (reicht für 108 mm bei 300 dpi)
pub const MAX_KANTE: u32 = 1400;

/// Grauwerte mit Transparenz; (0 = schwarz, 255 = weiß)
pub type Graubild = Arc<GrayAlphaImage>;

fn speicher() -> &'static Mutex<HashMap<String, Graubild>> {
    static S: OnceLock<Mutex<HashMap<String, Graubild>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn zwischengespeichert(schluessel: String, laden: impl FnOnce() -> Result<GrayAlphaImage, String>) -> Result<Graubild, String> {
    if let Some(b) = speicher().lock().ok().and_then(|s| s.get(&schluessel).cloned()) {
        return Ok(b);
    }
    let bild = Arc::new(laden()?);
    if let Ok(mut s) = speicher().lock() {
        if s.len() > 64 {
            s.clear();
        }
        s.insert(schluessel, bild.clone());
    }
    Ok(bild)
}

fn dekodieren(bytes: &[u8]) -> Result<DynamicImage, String> {
    image::load_from_memory(bytes).map_err(|e| format!("Bild nicht lesbar: {e}"))
}

/// Rohe Bytes einer Bildquelle mit Schlüssel für den Zwischenspeicher
#[derive(Clone)]
pub struct Rohdaten {
    pub schluessel: String,
    pub bytes: Arc<Vec<u8>>,
}

fn roh_speicher() -> &'static Mutex<HashMap<String, Arc<Vec<u8>>>> {
    static S: OnceLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn roh(schluessel: String, laden: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Rohdaten, String> {
    if let Some(b) = roh_speicher().lock().ok().and_then(|s| s.get(&schluessel).cloned()) {
        return Ok(Rohdaten { schluessel, bytes: b });
    }
    let bytes = Arc::new(laden()?);
    if let Ok(mut s) = roh_speicher().lock() {
        if s.len() > 32 {
            s.clear();
        }
        s.insert(schluessel.clone(), bytes.clone());
    }
    Ok(Rohdaten { schluessel, bytes })
}

/// Eingebettete Daten (Base64) als Rohdaten
pub fn rohdaten_eingebettet(daten: &str) -> Result<Rohdaten, String> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    daten.hash(&mut h);
    roh(format!("daten:{:x}:{}", h.finish(), daten.len()), || {
        base64::engine::general_purpose::STANDARD
            .decode(daten.trim())
            .map_err(|_| "eingebettetes Bild ist beschädigt".to_string())
    })
}

/// Datei als Rohdaten; Änderungen an der Datei werden erkannt.
pub fn rohdaten_datei(pfad: &str) -> Result<Rohdaten, String> {
    let zeit = std::fs::metadata(pfad)
        .and_then(|m| m.modified())
        .map_err(|_| format!("Bild „{pfad}“ nicht gefunden"))?;
    roh(format!("datei:{pfad}:{zeit:?}"), || std::fs::read(pfad).map_err(|e| format!("Bild „{pfad}“: {e}")))
}

/// Ist das ein PDF? (Kopf „%PDF-“ in den ersten 1024 Bytes)
pub fn ist_pdf(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

fn pdf_oeffnen(bytes: &Arc<Vec<u8>>) -> Result<hayro::hayro_syntax::Pdf, String> {
    hayro::hayro_syntax::Pdf::new(bytes.clone()).map_err(|e| match e {
        hayro::hayro_syntax::LoadPdfError::Decryption(_) => "PDF ist verschlüsselt und lässt sich nicht öffnen".into(),
        _ => "PDF nicht lesbar".into(),
    })
}

/// Seitengrößen (Breite, Höhe) in mm
type Seiten = Arc<Vec<(f32, f32)>>;

/// Seitengrößen eines PDFs in mm, so gedreht, wie die Seite angezeigt wird
pub fn pdf_seiten(r: &Rohdaten) -> Result<Seiten, String> {
    static S: OnceLock<Mutex<HashMap<String, Seiten>>> = OnceLock::new();
    let speicher = S.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(v) = speicher.lock().ok().and_then(|s| s.get(&r.schluessel).cloned()) {
        return Ok(v);
    }
    let pdf = pdf_oeffnen(&r.bytes)?;
    let mm = 25.4 / 72.0;
    let seiten: Vec<(f32, f32)> = pdf
        .pages()
        .iter()
        .map(|p| {
            let (b, h) = p.render_dimensions();
            (b * mm, h * mm)
        })
        .collect();
    if seiten.is_empty() {
        return Err("PDF hat keine Seiten".into());
    }
    let seiten = Arc::new(seiten);
    if let Ok(mut s) = speicher.lock() {
        if s.len() > 64 {
            s.clear();
        }
        s.insert(r.schluessel.clone(), seiten.clone());
    }
    Ok(seiten)
}

/// PDF-Seite mit `px_je_mm` zeichnen (weißer Grund, Graustufen)
fn pdf_zeichnen(bytes: &Arc<Vec<u8>>, seite: usize, px_je_mm: f32) -> Result<GrayAlphaImage, String> {
    use hayro::hayro_interpret::InterpreterSettings;
    let pdf = pdf_oeffnen(bytes)?;
    let seiten = pdf.pages();
    let page = seiten.get(seite).ok_or_else(|| format!("PDF hat keine Seite {}", seite + 1))?;
    let skala = px_je_mm * 25.4 / 72.0;
    // hayro ist jung: ein Fehler beim Zeichnen darf die Anwendung nicht mitreißen
    let pixmap = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hayro::render(
            page,
            &hayro::RenderCache::new(),
            &InterpreterSettings::default(),
            &hayro::RenderSettings::default(),
            &hayro::PixmapSettings {
                x_scale: skala,
                y_scale: skala,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            },
        )
    }))
    .map_err(|_| format!("PDF-Seite {} ließ sich nicht zeichnen", seite + 1))?;
    let (b, h) = (pixmap.width() as u32, pixmap.height() as u32);
    let mut grau = GrayAlphaImage::new(b, h);
    for (q, p) in pixmap.data().iter().zip(grau.pixels_mut()) {
        // auf Weiß gezeichnet, also deckend
        let l = 0.299 * q.r as f32 + 0.587 * q.g as f32 + 0.114 * q.b as f32;
        *p = image::LumaA([l.round().clamp(0.0, 255.0) as u8, 255]);
    }
    Ok(grau)
}

/// Große gezeichnete PDF-Seiten: nur die letzten paar behalten
fn pdf_speicher(schluessel: String, laden: impl FnOnce() -> Result<GrayAlphaImage, String>) -> Result<Graubild, String> {
    static S: OnceLock<Mutex<Vec<(String, Graubild)>>> = OnceLock::new();
    let speicher = S.get_or_init(|| Mutex::new(Vec::new()));
    if let Some(b) = speicher.lock().ok().and_then(|s| s.iter().find(|(k, _)| *k == schluessel).map(|(_, b)| b.clone())) {
        return Ok(b);
    }
    let bild = Arc::new(laden()?);
    if let Ok(mut s) = speicher.lock() {
        if s.len() >= 4 {
            s.remove(0);
        }
        s.push((schluessel, bild.clone()));
    }
    Ok(bild)
}

fn gedreht(bild: &GrayAlphaImage, drehung: u16) -> GrayAlphaImage {
    match drehung % 360 {
        90 => image::imageops::rotate90(bild),
        180 => image::imageops::rotate180(bild),
        270 => image::imageops::rotate270(bild),
        _ => bild.clone(),
    }
}

/// Rasterbild (PNG, JPEG …) dekodieren; sehr große Bilder werden verkleinert.
fn raster(r: &Rohdaten) -> Result<Graubild, String> {
    zwischengespeichert(format!("{}:raster", r.schluessel), || {
        let mut bild = dekodieren(&r.bytes)?;
        if bild.width().max(bild.height()) > MAX_KANTE * 2 {
            bild = bild.resize(MAX_KANTE * 2, MAX_KANTE * 2, image::imageops::FilterType::Triangle);
        }
        Ok(bild.to_luma_alpha8())
    })
}

/// Bildquelle als Graubild, im Uhrzeigersinn um `drehung` Grad gedreht. PDF-Seiten werden so fein
/// gezeichnet, dass das (gedrehte) Bild mindestens `ziel_px` (Breite, Höhe) erreicht.
pub fn graubild(r: &Rohdaten, seite: u32, drehung: u16, ziel_px: (f32, f32)) -> Result<Graubild, String> {
    let drehung = drehung % 360;
    let quer = drehung == 90 || drehung == 270;
    if ist_pdf(&r.bytes) {
        let seiten = pdf_seiten(r)?;
        let &(bm, hm) = seiten
            .get(seite as usize)
            .ok_or_else(|| format!("PDF hat nur {} Seite{}", seiten.len(), if seiten.len() == 1 { "" } else { "n" }))?;
        // Ziel in Seitenrichtung
        let (zb, zh) = if quer { (ziel_px.1, ziel_px.0) } else { ziel_px };
        let soll = (zb / bm).max(zh / hm).max(0.5);
        let stufe = 2f32.powf((soll.log2() * 4.0).ceil() / 4.0);
        let px_je_mm = stufe.min(MAX_PDF_KANTE / bm.max(hm));
        let schluessel = format!("{}:pdf{seite}:{px_je_mm:.4}:d{drehung}", r.schluessel);
        let bytes = r.bytes.clone();
        return pdf_speicher(schluessel, || {
            let bild = pdf_zeichnen(&bytes, seite as usize, px_je_mm)?;
            Ok(if drehung == 0 { bild } else { gedreht(&bild, drehung) })
        });
    }
    let bild = raster(r)?;
    if drehung == 0 {
        return Ok(bild);
    }
    zwischengespeichert(format!("{}:raster:d{drehung}", r.schluessel), || Ok(gedreht(&bild, drehung)))
}

/// Lässt sich die Quelle lesen (bei PDFs: gibt es die Seite)? Zeichnet PDFs nicht.
pub fn pruefen(r: &Rohdaten, seite: u32) -> Result<(), String> {
    if ist_pdf(&r.bytes) {
        let seiten = pdf_seiten(r)?;
        if seite as usize >= seiten.len() {
            return Err(format!("PDF hat nur {} Seite{}", seiten.len(), if seiten.len() == 1 { "" } else { "n" }));
        }
        return Ok(());
    }
    raster(r).map(|_| ())
}

/// Originalgröße in mm (nur PDFs: Seitengröße, gedreht wie angezeigt)
pub fn originalgroesse(r: &Rohdaten, seite: u32, drehung: u16) -> Option<(f32, f32)> {
    if !ist_pdf(&r.bytes) {
        return None;
    }
    let &(b, h) = pdf_seiten(r).ok()?.get(seite as usize)?;
    Some(if drehung % 180 == 90 { (h, b) } else { (b, h) })
}

/// Seitenverhältnis Breite/Höhe der (gedrehten) Quelle
pub fn seitenverhaeltnis(r: &Rohdaten, seite: u32, drehung: u16) -> Option<f32> {
    let (b, h) = match originalgroesse(r, seite, drehung) {
        Some(g) => g,
        None => {
            let g = raster(r).ok()?;
            let (b, h) = (g.width() as f32, g.height() as f32);
            if drehung % 180 == 90 { (h, b) } else { (b, h) }
        }
    };
    (h > 0.0).then(|| b / h)
}

/// PDF zum Einbetten: prüfen und unverändert in Base64; liefert auch die Seitengrößen in mm.
pub fn pdf_einbetten(bytes: &[u8]) -> Result<(String, Vec<(f32, f32)>), String> {
    let daten = base64::engine::general_purpose::STANDARD.encode(bytes);
    let r = rohdaten_eingebettet(&daten)?;
    let seiten = pdf_seiten(&r)?;
    // einmal klein zeichnen: scheitert das, gar nicht erst einfügen
    graubild(&r, 0, 0, (200.0, 200.0))?;
    Ok((daten, seiten.to_vec()))
}

/// Bilddatei zum Einbetten aufbereiten: Graustufen mit Transparenz, höchstens [`MAX_KANTE`],
/// als PNG in Base64. Liefert auch Breite und Höhe in Pixeln.
pub fn einbetten(bytes: &[u8]) -> Result<(String, u32, u32), String> {
    let mut bild = dekodieren(bytes)?;
    if bild.width().max(bild.height()) > MAX_KANTE {
        bild = bild.resize(MAX_KANTE, MAX_KANTE, image::imageops::FilterType::Lanczos3);
    }
    let grau = DynamicImage::ImageLumaA8(bild.to_luma_alpha8());
    let mut png = std::io::Cursor::new(Vec::new());
    grau.write_to(&mut png, ImageFormat::Png).map_err(|e| format!("Bild speichern: {e}"))?;
    Ok((base64::engine::general_purpose::STANDARD.encode(png.into_inner()), grau.width(), grau.height()))
}

/// Eingebettetes Rasterbild (Base64) als Graubild.
pub fn aus_daten(daten: &str) -> Result<Graubild, String> {
    raster(&rohdaten_eingebettet(daten)?)
}

/// Rasterbilddatei (z. B. aus einer Tabellenspalte) als Graubild; Änderungen werden erkannt.
pub fn aus_datei(pfad: &str) -> Result<Graubild, String> {
    raster(&rohdaten_datei(pfad)?)
}

/// Verkleinerte Fassung für die Anzeige (längere Seite höchstens `max_kante`)
pub fn verkleinert(bild: &GrayAlphaImage, max_kante: u32) -> GrayAlphaImage {
    let (b, h) = (bild.width(), bild.height());
    if b.max(h) <= max_kante {
        return bild.clone();
    }
    let f = max_kante as f32 / b.max(h) as f32;
    image::imageops::thumbnail(bild, ((b as f32 * f).round() as u32).max(1), ((h as f32 * f).round() as u32).max(1))
}

/// Sieht das Bild nach Logo oder Zeichnung aus (kaum Mitteltöne)? Dann passt „Strich“ besser
/// als Graustufen mit Punktraster.
pub fn strichbild(bild: &GrayAlphaImage) -> bool {
    let (mut mittel, mut n) = (0usize, 0usize);
    for p in bild.pixels().step_by(7) {
        if p[1] < 128 {
            continue;
        }
        n += 1;
        if (40..=215).contains(&p[0]) {
            mittel += 1;
        }
    }
    n > 0 && mittel * 100 / n < 8
}

/// Helligkeit 0..1 (1 = weiß) des Bereichs [x0, x1) × [y0, y1) in Bildpixeln, über Weiß
/// gelegt (Transparenz = Papier).
pub fn helligkeit(bild: &GrayAlphaImage, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let (b, h) = (bild.width() as i64, bild.height() as i64);
    let xa = (x0.floor() as i64).clamp(0, b - 1);
    let ya = (y0.floor() as i64).clamp(0, h - 1);
    let xe = (x1.ceil() as i64).clamp(xa + 1, b);
    let ye = (y1.ceil() as i64).clamp(ya + 1, h);
    let mut summe = 0.0;
    let mut n = 0.0;
    // direkt im Speicher (Grau, Deckung je Punkt) statt get_pixel mit Grenzprüfung je Punkt;
    // gleiche Reihenfolge, also dasselbe Ergebnis
    let roh = bild.as_raw();
    for y in ya..ye {
        let start = ((y * b + xa) * 2) as usize;
        let ende = ((y * b + xe) * 2) as usize;
        for p in roh[start..ende].chunks_exact(2) {
            let a = p[1] as f32 / 255.0;
            summe += p[0] as f32 / 255.0 * a + (1.0 - a);
            n += 1.0;
        }
    }
    if n > 0.0 { summe / n } else { 1.0 }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Einseitiges PDF (Breite × Höhe in pt) mit einem schwarzen Rechteck (x, y, b, h in pt, von unten)
    pub(crate) fn test_pdf(b: f32, h: f32, rechteck: (f32, f32, f32, f32), seiten: usize) -> Vec<u8> {
        let inhalt = format!("{} {} {} {} re f", rechteck.0, rechteck.1, rechteck.2, rechteck.3);
        let kinder: Vec<String> = (0..seiten).map(|i| format!("{} 0 R", 4 + i)).collect();
        let mut objekte = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Kids [{}] /Count {seiten} >>", kinder.join(" ")),
            format!("<< /Length {} >>\nstream\n{inhalt}\nendstream", inhalt.len()),
        ];
        for _ in 0..seiten {
            objekte.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {b} {h}] /Contents 3 0 R >>"));
        }
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut lagen = Vec::new();
        for (i, o) in objekte.iter().enumerate() {
            lagen.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = pdf.len();
        pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objekte.len() + 1).bytes());
        for l in lagen {
            pdf.extend(format!("{l:010} 00000 n \n").bytes());
        }
        pdf.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objekte.len() + 1).bytes());
        pdf
    }

    #[test]
    fn pdf_seiten_zeichnen_und_drehen() {
        // 100 × 50 mm, schwarzes Rechteck in der linken Hälfte
        let mm = 72.0 / 25.4;
        let pdf = test_pdf(100.0 * mm, 50.0 * mm, (0.0, 0.0, 50.0 * mm, 50.0 * mm), 2);
        assert!(ist_pdf(&pdf));
        let (daten, seiten) = pdf_einbetten(&pdf).unwrap();
        assert_eq!(seiten.len(), 2);
        assert!((seiten[0].0 - 100.0).abs() < 0.01 && (seiten[0].1 - 50.0).abs() < 0.01);
        let r = rohdaten_eingebettet(&daten).unwrap();
        assert_eq!(originalgroesse(&r, 0, 90), Some((seiten[0].1, seiten[0].0)));
        assert!(pruefen(&r, 1).is_ok());
        assert!(pruefen(&r, 2).unwrap_err().contains("nur 2 Seiten"));
        // mindestens so fein wie verlangt, gestuft
        let g = graubild(&r, 0, 0, (1181.0, 0.0)).unwrap();
        assert!(g.width() >= 1181 && g.width() < 1181 * 6 / 5, "{}", g.width());
        assert!(helligkeit(&g, 0.0, 0.0, 10.0, 10.0) < 0.05);
        assert!(helligkeit(&g, g.width() as f32 - 10.0, 0.0, g.width() as f32, 10.0) > 0.95);
        // 90° im Uhrzeigersinn: links wird oben
        let d = graubild(&r, 0, 90, (0.0, 1181.0)).unwrap();
        assert!(d.height() > d.width());
        assert!(helligkeit(&d, 0.0, 0.0, 10.0, 10.0) < 0.05);
        assert!(helligkeit(&d, 0.0, d.height() as f32 - 10.0, 10.0, d.height() as f32) > 0.95);
        assert!(pdf_einbetten(b"%PDF-1.4 kaputt").is_err());
    }

    #[test]
    fn einbetten_verkleinert_und_bleibt_lesbar() {
        // 3000 × 1000 Pixel, links schwarz, rechts weiß
        let mut bild = image::RgbImage::new(3000, 1000);
        for (x, _, p) in bild.enumerate_pixels_mut() {
            *p = if x < 1500 { image::Rgb([0, 0, 0]) } else { image::Rgb([255, 255, 255]) };
        }
        let mut png = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(bild).write_to(&mut png, ImageFormat::Png).unwrap();
        let (daten, b, h) = einbetten(png.get_ref()).unwrap();
        assert_eq!((b, h), (MAX_KANTE, 467));
        let g = aus_daten(&daten).unwrap();
        assert!(helligkeit(&g, 0.0, 0.0, 100.0, 100.0) < 0.05);
        assert!(helligkeit(&g, 1300.0, 0.0, 1400.0, 100.0) > 0.95);
        assert!(strichbild(&g));
        assert!(aus_daten("kein bild").is_err());
        assert!(aus_datei("/gibt/es/nicht.png").is_err());
    }
}
