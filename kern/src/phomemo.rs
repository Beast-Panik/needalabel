//! Rahmenprotokoll der Phomemo-Drucker über Bluetooth-SPP (aus dem Labelife-Mitschnitt).
//!
//! `7E | 01 | Länge (LE16) | Daten | Prüfbyte | 7E`; Prüfbyte = 0x7E XOR Längenbytes XOR Daten.
//! Zwischen den beiden 7E wird maskiert: 7D → 7D 01, 7E → 7D 02.
//! Der Drucker bestätigt jeden Rahmen mit `7E 01 7E`.

pub const QUITTUNG: &[u8] = &[0x7E, 0x01, 0x7E];
pub const NUTZDATEN_JE_RAHMEN: usize = 256;

pub fn rahmen(daten: &[u8]) -> Vec<u8> {
    let laenge = (daten.len() as u16).to_le_bytes();
    let pruef = laenge.iter().chain(daten).fold(0x7Eu8, |a, b| a ^ b);
    let mut innen = Vec::with_capacity(daten.len() + 4);
    innen.push(0x01);
    innen.extend_from_slice(&laenge);
    innen.extend_from_slice(daten);
    innen.push(pruef);
    let mut aus = Vec::with_capacity(innen.len() + 8);
    aus.push(0x7E);
    for b in innen {
        match b {
            0x7D => aus.extend_from_slice(&[0x7D, 0x01]),
            0x7E => aus.extend_from_slice(&[0x7D, 0x02]),
            _ => aus.push(b),
        }
    }
    aus.push(0x7E);
    aus
}

/// Rahmen wieder auspacken und Prüfbyte kontrollieren (für Tests).
pub fn entpacken(r: &[u8]) -> Option<Vec<u8>> {
    if r.len() < 2 || r[0] != 0x7E || r[r.len() - 1] != 0x7E {
        return None;
    }
    let mut innen = Vec::with_capacity(r.len());
    let mut it = r[1..r.len() - 1].iter();
    while let Some(&b) = it.next() {
        if b == 0x7D {
            match it.next()? {
                0x01 => innen.push(0x7D),
                0x02 => innen.push(0x7E),
                _ => return None,
            }
        } else {
            innen.push(b);
        }
    }
    if innen.len() < 4 || innen[0] != 0x01 {
        return None;
    }
    let laenge = u16::from_le_bytes([innen[1], innen[2]]) as usize;
    let daten = innen.get(3..3 + laenge)?.to_vec();
    let pruef = *innen.get(3 + laenge)?;
    let soll = innen[1..3].iter().chain(&daten).fold(0x7Eu8, |a, b| a ^ b);
    (pruef == soll).then_some(daten)
}

/// Auftrag in Rahmen zu je 256 Byte Nutzdaten teilen.
pub fn in_rahmen(auftrag: &[u8]) -> Vec<Vec<u8>> {
    auftrag.chunks(NUTZDATEN_JE_RAHMEN).map(rahmen).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rahmen_wie_mitschnitt() {
        let mut erwartet = vec![0x7E, 0x01, 0x0A, 0x00];
        erwartet.extend_from_slice(b"SSSGETSN\r\n");
        erwartet.extend_from_slice(&[0x6B, 0x7E]);
        assert_eq!(rahmen(b"SSSGETSN\r\n"), erwartet);
        assert_eq!(rahmen(b"SSSGETPAPER\r\n")[rahmen(b"SSSGETPAPER\r\n").len() - 2], 0x27);
    }

    #[test]
    fn maskierung_hin_und_zurueck() {
        let daten: Vec<u8> = (0..=255u8).cycle().take(700).collect();
        for r in in_rahmen(&daten) {
            assert!(!r[1..r.len() - 1].contains(&0x7E));
        }
        let zurueck: Vec<u8> = in_rahmen(&daten).iter().flat_map(|r| entpacken(r).unwrap()).collect();
        assert_eq!(zurueck, daten);
    }
}
