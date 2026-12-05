//! 1-Bit-Bild, Punktraster 45° und Kennlinie des Druckers.
//!
//! Entspricht `graustufen_raster.py` und `kennlinie_test.py` aus der Recherche:
//! Grauwert → gewünschte Schwärzung (wie am Bildschirm, Gamma 2,2) → Deckung über die
//! umgekehrte gemessene Kennlinie → Punktraster (Schwellen nach Rang der Spotfunktion).

use std::sync::OnceLock;

/// Einfarbiges Bild in Druckerpunkten. Zeilenweise gepackt, höchstes Bit zuerst, jede Zeile auf
/// volle Bytes aufgefüllt (weiß), **1 = weiß, 0 = schwarz** (so erwartet es der Drucker bei `BITMAP`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bild1Bit {
    pub breite: usize,
    pub hoehe: usize,
    pub daten: Vec<u8>,
}

impl Bild1Bit {
    /// Neues weißes Bild (für TSPL muss die Breite ein Vielfaches von 8 sein, siehe
    /// [`crate::zeichnen::bildgroesse`]; Bandetiketten haben z. B. 18 oder 50 Punkte).
    pub fn weiss(breite: usize, hoehe: usize) -> Self {
        Bild1Bit { breite, hoehe, daten: vec![0xFF; breite.div_ceil(8) * hoehe] }
    }

    pub fn bytes_je_zeile(&self) -> usize {
        self.breite.div_ceil(8)
    }

    pub fn schwarz_setzen(&mut self, x: usize, y: usize) {
        let i = y * self.bytes_je_zeile() + x / 8;
        self.daten[i] &= !(0x80 >> (x % 8));
    }

    pub fn ist_schwarz(&self, x: usize, y: usize) -> bool {
        let i = y * self.bytes_je_zeile() + x / 8;
        self.daten[i] & (0x80 >> (x % 8)) == 0
    }

    /// Inhalt um `punkte` Zeilen nach unten schieben (negativ: nach oben); Größe bleibt.
    pub fn verschoben(&self, punkte: i32) -> Bild1Bit {
        let mut neu = Bild1Bit::weiss(self.breite, self.hoehe);
        let bz = self.bytes_je_zeile();
        for y in 0..self.hoehe as i32 {
            let quelle = y - punkte;
            if quelle >= 0 && (quelle as usize) < self.hoehe {
                let q = quelle as usize * bz;
                neu.daten[y as usize * bz..(y as usize + 1) * bz]
                    .copy_from_slice(&self.daten[q..q + bz]);
            }
        }
        neu
    }

    /// Mittig auf `punkte` Spalten beschnitten, falls breiter (schmaler Druckkopf, z. B. NIIMBOT B1).
    /// `punkte` muss ein Vielfaches von 8 sein; schmalere Bilder bleiben, wie sie sind.
    pub fn mittig_beschnitten(&self, punkte: usize) -> Bild1Bit {
        if self.breite <= punkte {
            return self.clone();
        }
        let start = (self.breite - punkte) / 2;
        let mut neu = Bild1Bit::weiss(punkte, self.hoehe);
        for y in 0..self.hoehe {
            for x in 0..punkte {
                if self.ist_schwarz(start + x, y) {
                    neu.schwarz_setzen(x, y);
                }
            }
        }
        neu
    }

    /// Um 90° gedreht auf `breite` × `hoehe` Punkte (überstehende Punkte fallen weg):
    /// im Uhrzeigersinn wird die linke Spalte zur obersten Zeile, sonst die rechte.
    pub fn gedreht(&self, uhrzeigersinn: bool, breite: usize, hoehe: usize) -> Bild1Bit {
        let mut neu = Bild1Bit::weiss(breite, hoehe);
        for y in 0..hoehe {
            for x in 0..breite {
                let (qx, qy) = if uhrzeigersinn { (y, breite - 1 - x) } else { (hoehe - 1 - y, x) };
                if qx < self.breite && qy < self.hoehe && self.ist_schwarz(qx, qy) {
                    neu.schwarz_setzen(x, y);
                }
            }
        }
        neu
    }

    /// RGBA für die Vorschau (schwarz auf weiß).
    pub fn als_rgba(&self) -> Vec<u8> {
        let mut aus = Vec::with_capacity(self.breite * self.hoehe * 4);
        for y in 0..self.hoehe {
            for x in 0..self.breite {
                let v = if self.ist_schwarz(x, y) { 0 } else { 255 };
                aus.extend_from_slice(&[v, v, v, 255]);
            }
        }
        aus
    }

    /// PBM (P4) zum Prüfen mit anderen Werkzeugen; dort gilt 1 = schwarz.
    pub fn als_pbm(&self) -> Vec<u8> {
        let mut aus = format!("P4\n{} {}\n", self.breite, self.hoehe).into_bytes();
        aus.extend(self.daten.iter().map(|b| !b));
        aus
    }
}

// ---------- Punktraster 45° ----------

/// Schwellenmatrix 8×8: Gitter (4,4)/(4,−4), 32 Punkte je Rasterzelle, ~53 lpi bei 300 dpi.
/// Rang der Spotfunktion cos(2πu)+cos(2πv) → die gedruckte Fläche wächst linear mit der Deckung.
pub fn punktraster_schwelle() -> &'static [[f32; 8]; 8] {
    static SCHWELLE: OnceLock<[[f32; 8]; 8]> = OnceLock::new();
    SCHWELLE.get_or_init(|| {
        let mut s = [0f64; 64];
        for y in 0..8 {
            for x in 0..8 {
                let (xf, yf) = (x as f64 + 0.5, y as f64 + 0.5);
                let u = (xf + yf) / 8.0;
                let v = (xf - yf) / 8.0;
                let tau = std::f64::consts::TAU;
                s[y * 8 + x] = (tau * u).cos() + (tau * v).cos() + 1e-6 * (y * 8 + x) as f64;
            }
        }
        let mut reihenfolge: Vec<usize> = (0..64).collect();
        reihenfolge.sort_by(|&a, &b| s[b].partial_cmp(&s[a]).unwrap());
        let mut t = [[0f32; 8]; 8];
        for (rang, &i) in reihenfolge.iter().enumerate() {
            t[i / 8][i % 8] = ((rang as f64 + 0.5) / 64.0) as f32;
        }
        t
    })
}

/// Punkt (x, y) schwarz, wenn die Deckung `c` (0..1) über der Schwelle liegt.
pub fn punktraster_schwarz(c: f32, x: usize, y: usize) -> bool {
    c > punktraster_schwelle()[y % 8][x % 8]
}

// ---------- Kennlinie ----------

/// Gemessene Kennlinie: Deckung → Schwärzung (0..1), streng steigend gemacht.
pub struct Kennlinie {
    deckung: Vec<f32>,
    schwaerzung: Vec<f32>,
}

#[derive(serde::Deserialize)]
struct KennlinieDatei {
    deckung: Vec<f32>,
    schwaerzung: Vec<f32>,
}

impl Kennlinie {
    pub fn aus_json(text: &str) -> Result<Self, serde_json::Error> {
        let d: KennlinieDatei = serde_json::from_str(text)?;
        // wie in Python: + 1e-6 * Index, damit die Umkehrung eindeutig ist
        let schwaerzung =
            d.schwaerzung.iter().enumerate().map(|(i, s)| s + 1e-6 * i as f32).collect();
        Ok(Kennlinie { deckung: d.deckung, schwaerzung })
    }

    /// Kennlinie des D530 Pro (Punktraster, Dichte 8), gemessen am 29.11.2026.
    pub fn d530_pro() -> &'static Kennlinie {
        static K: OnceLock<Kennlinie> = OnceLock::new();
        K.get_or_init(|| {
            Kennlinie::aus_json(include_str!("../assets/kennlinie_punktraster.json"))
                .expect("eingebaute Kennlinie ist gültig")
        })
    }

    /// Ohne Messung: Deckung = Schwärzung (für Drucker ohne eigene Kennlinie)
    pub fn linear() -> &'static Kennlinie {
        static K: OnceLock<Kennlinie> = OnceLock::new();
        K.get_or_init(|| Kennlinie { deckung: vec![0.0, 1.0], schwaerzung: vec![0.0, 1.0] })
    }

    /// Nötige Deckung für eine gewünschte Schwärzung (Umkehrung, lineare Interpolation).
    pub fn deckung_fuer(&self, schwaerzung: f32) -> f32 {
        if schwaerzung <= 0.0 {
            return 0.0; // Papierweiß bleibt weiß
        }
        if schwaerzung >= 1.0 {
            return 1.0; // Vollschwarz bleibt schwarz
        }
        interp(schwaerzung, &self.schwaerzung, &self.deckung)
    }
}

/// Wie `numpy.interp`: lineare Interpolation, außerhalb des Bereichs die Randwerte.
fn interp(x: f32, xp: &[f32], fp: &[f32]) -> f32 {
    if x <= xp[0] {
        return fp[0];
    }
    if x >= xp[xp.len() - 1] {
        return fp[fp.len() - 1];
    }
    let i = xp.partition_point(|&v| v <= x); // erstes xp > x
    let (x0, x1, f0, f1) = (xp[i - 1], xp[i], fp[i - 1], fp[i]);
    f0 + (f1 - f0) * (x - x0) / (x1 - x0)
}

/// Grauwert wie im Bildprogramm (0 = weiß, 1 = schwarz) → gewünschte Schwärzung,
/// bezogen auf Papierweiß und Vollschwarz: 1 − (1 − g)^2,2.
pub fn schwaerzung_soll(grauwert: f32) -> f32 {
    1.0 - (1.0 - grauwert.clamp(0.0, 1.0)).powf(2.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schwelle_wie_python() {
        // Zeilen 0 und 3 von SCHWELLE_PUNKT aus graustufen_raster.py
        let t = punktraster_schwelle();
        let zeile0 = [
            0.1171875, 0.3671875, 0.8671875, 0.9921875, 0.9765625, 0.8515625, 0.3515625,
            0.1015625,
        ];
        let zeile3 = [
            0.9609375, 0.7734375, 0.2734375, 0.0859375, 0.0703125, 0.2578125, 0.7578125,
            0.9453125,
        ];
        for (a, b) in t[0].iter().zip(zeile0.iter()).chain(t[3].iter().zip(zeile3.iter())) {
            assert!((a - b).abs() < 1e-6, "{:?}", t);
        }
    }

    #[test]
    fn kennlinie_wie_python() {
        let k = Kennlinie::d530_pro();
        assert_eq!(k.deckung_fuer(0.0), 0.0);
        assert_eq!(k.deckung_fuer(1.0), 1.0);
        // Werte aus kennlinie_test.deckung_fuer (Python)
        let c50 = k.deckung_fuer(schwaerzung_soll(0.5));
        let c10 = k.deckung_fuer(schwaerzung_soll(0.1));
        assert!((c50 - 0.472_041).abs() < 1e-4, "{c50}");
        assert!((c10 - 0.184_803).abs() < 1e-4, "{c10}");
    }

    #[test]
    fn verschieben_nach_unten() {
        let mut b = Bild1Bit::weiss(16, 4);
        b.schwarz_setzen(3, 0);
        let v = b.verschoben(2);
        assert!(v.ist_schwarz(3, 2));
        assert!(!v.ist_schwarz(3, 0));
    }
}
