//! TSPL-Druckauftrag.
//!
//! Phomemo (D530 Pro): Bild LZO-gepackt (`BITMAP … ,4,`), wie die Labelife-App es sendet. Nach
//! `BITMAP x,y,Breite_Bytes,Höhe,4,` folgen Blöcke aus 4-Byte-Länge (little endian) und
//! LZO1X-Daten von je 4096 Rohbytes; ein Block der Länge 0 beendet das Bild.
//!
//! Andere TSPL-Drucker (Clabel S1): Bild roh nach `BITMAP x,y,Breite_Bytes,Höhe,0,`, ein Bit je
//! Punkt, 1 = weiß – so, wie [`crate::raster::Bild1Bit`] es schon hält.

#[derive(Clone, Debug)]
pub struct Auftragswerte {
    /// Druckdichte 1–15 (Hersteller empfiehlt 8)
    pub dichte: u8,
    /// Geschwindigkeit 1–5 (Hersteller empfiehlt 4); 0: kein `SPEED`, der Drucker nimmt seine
    pub tempo: u8,
    pub anzahl: u32,
    /// Bild LZO-gepackt (Phomemo) statt roh
    pub lzo: bool,
    /// Endlospapier mit schwarzer Marke (`BLINE`) statt Etiketten mit Lücke (`GAP`)
    pub marke: bool,
}

impl Default for Auftragswerte {
    fn default() -> Self {
        Auftragswerte { dichte: 8, tempo: 4, anzahl: 1, lzo: true, marke: false }
    }
}

pub const BLOCK: usize = 4096;

/// LZO-Blöcke mit Längenkopf und Abschluss-Nullblock.
pub fn lzo_bloecke(roh: &[u8]) -> Result<Vec<u8>, String> {
    let mut aus = Vec::with_capacity(roh.len() / 4);
    for stueck in roh.chunks(BLOCK) {
        let gepackt = lzokay_native::compress(stueck).map_err(|e| format!("LZO: {e:?}"))?;
        aus.extend_from_slice(&(gepackt.len() as u32).to_le_bytes());
        aus.extend_from_slice(&gepackt);
    }
    aus.extend_from_slice(&[0, 0, 0, 0]);
    Ok(aus)
}

/// Kompletter Auftrag. `bild` ist das fertige 1-Bit-Bild (1 = weiß).
pub fn auftrag(
    bild: &crate::raster::Bild1Bit,
    breite_mm: f32,
    hoehe_mm: f32,
    luecke_mm: f32,
    werte: &Auftragswerte,
) -> Result<Vec<u8>, String> {
    let tempo = if werte.tempo > 0 { format!("SPEED {}\r\n", werte.tempo) } else { String::new() };
    let trenner = if werte.marke { "BLINE" } else { "GAP" };
    let kopf = format!(
        "\r\nDENSITY {}\r\n{tempo}REFERENCE 0,0\r\nOFFSET 0 mm\r\nSIZE {} mm,{} mm\r\n\
         {trenner} {:.2} mm,0.00 mm\r\nDIRECTION 0,0\r\nCLS\r\nBITMAP 0,0,{},{},{},",
        werte.dichte,
        breite_mm,
        hoehe_mm,
        luecke_mm,
        bild.bytes_je_zeile(),
        bild.hoehe,
        if werte.lzo { 4 } else { 0 },
    );
    let mut aus = kopf.into_bytes();
    if werte.lzo {
        aus.extend(lzo_bloecke(&bild.daten)?);
    } else {
        aus.extend_from_slice(&bild.daten);
    }
    aus.extend(format!("\r\nPRINT {},1\r\n", werte.anzahl.max(1)).into_bytes());
    Ok(aus)
}

/// Gegenprüfung: Bild aus einem Auftrag wieder auspacken (für Tests und Fehlersuche).
pub fn bild_auspacken(auftrag: &[u8]) -> Result<Vec<u8>, String> {
    let start = auftrag
        .windows(3)
        .position(|w| w == b",4,")
        .ok_or("kein BITMAP-Modus 4 im Auftrag")?
        + 3;
    let mut pos = start;
    let mut roh = Vec::new();
    loop {
        let laenge = u32::from_le_bytes(
            auftrag.get(pos..pos + 4).ok_or("Auftrag zu kurz")?.try_into().unwrap(),
        ) as usize;
        pos += 4;
        if laenge == 0 {
            break;
        }
        let block = auftrag.get(pos..pos + laenge).ok_or("Block zu kurz")?;
        let teil = lzokay_native::decompress_all(block, None).map_err(|e| format!("{e:?}"))?;
        roh.extend(teil);
        pos += laenge;
    }
    Ok(roh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Bild1Bit;

    #[test]
    fn kopf_wie_python_100x150() {
        let bild = Bild1Bit::weiss(1184, 1770);
        let a = auftrag(&bild, 100.0, 150.0, 3.0, &Auftragswerte::default()).unwrap();
        let erwartet: &[u8] = b"\r\nDENSITY 8\r\nSPEED 4\r\nREFERENCE 0,0\r\nOFFSET 0 mm\r\n\
SIZE 100 mm,150 mm\r\nGAP 3.00 mm,0.00 mm\r\nDIRECTION 0,0\r\nCLS\r\nBITMAP 0,0,148,1770,4,";
        assert!(a.starts_with(erwartet), "{:?}", String::from_utf8_lossy(&a[..200]));
        assert!(a.ends_with(b"\x00\x00\x00\x00\r\nPRINT 1,1\r\n"));
    }

    #[test]
    fn roh_fuer_clabel_s1() {
        // 50 × 30 mm bei 203 dpi: 400 × 240 Punkte, 50 Byte je Zeile
        let mut bild = Bild1Bit::weiss(400, 240);
        bild.schwarz_setzen(0, 0);
        let werte = Auftragswerte { dichte: 8, tempo: 0, anzahl: 2, lzo: false, marke: false };
        let a = auftrag(&bild, 50.0, 30.0, 2.0, &werte).unwrap();
        let kopf: &[u8] = b"\r\nDENSITY 8\r\nREFERENCE 0,0\r\nOFFSET 0 mm\r\nSIZE 50 mm,30 mm\r\n\
GAP 2.00 mm,0.00 mm\r\nDIRECTION 0,0\r\nCLS\r\nBITMAP 0,0,50,240,0,";
        assert!(a.starts_with(kopf), "{:?}", String::from_utf8_lossy(&a[..120]));
        let daten = &a[kopf.len()..kopf.len() + 50 * 240];
        assert_eq!(daten, &bild.daten[..]);
        assert_eq!(daten[0], 0x7f, "erster Punkt schwarz = Bit 0");
        assert_eq!(&a[kopf.len() + 50 * 240..], b"\r\nPRINT 2,1\r\n");
        // schwarze Marke statt Lücke
        let m = auftrag(&bild, 50.0, 30.0, 3.0, &Auftragswerte { marke: true, ..werte }).unwrap();
        assert!(String::from_utf8_lossy(&m[..120]).contains("\r\nBLINE 3.00 mm,0.00 mm\r\n"));
    }

    #[test]
    fn lzo_hin_und_zurueck() {
        let mut bild = Bild1Bit::weiss(688, 709);
        for y in (0..709).step_by(7) {
            for x in (0..688).step_by(3) {
                bild.schwarz_setzen(x, y);
            }
        }
        let a = auftrag(&bild, 58.0, 60.0, 3.0, &Auftragswerte::default()).unwrap();
        assert_eq!(bild_auspacken(&a).unwrap(), bild.daten);
    }
}
