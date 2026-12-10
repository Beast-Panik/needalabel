//! Druckkern von needalabel.
//!
//! Kette: [`etikett::Etikett`] → [`zeichnen`] (Strich- und Grauebene, Auflösung des Druckers) →
//! [`raster`] (Punktraster + Kennlinie) → [`tspl`] (BITMAP Modus 4 mit LZO, beim Clabel S1 roh) →
//! [`phomemo`] (Rahmen) → [`transport`] (SPP) → [`drucker`] (Ablauf mit Quittungen).
//! Andere Wege (CUPS, USB direkt, Netzwerk) bekommen den Auftrag ohne Rahmen ([`anschluss`]).
//! [`dienst`] hält die Verbindung in einem eigenen Faden und überwacht sie.

pub mod anschluss;
pub mod bearbeiten;
#[cfg_attr(any(target_os = "android", target_arch = "wasm32"), path = "ble_android.rs")]
pub mod ble;
pub mod bild;
pub mod clabel;
pub mod codes;
pub mod dienst;
pub mod drucker;
pub mod etikett;
pub mod fern;
pub mod niimbot;
pub mod phomemo;
pub mod profil;
pub mod ptouch;
pub mod qrdaten;
pub mod raster;
pub mod rollen;
pub mod serie;
pub mod symbole;
pub mod tabelle;
pub mod testetikett;
pub mod transport;
#[cfg(windows)]
mod windruck;
pub mod tspl;
pub mod zeichnen;

use etikett::Etikett;
use profil::{Geraeteprofil, Modell};
use raster::Bild1Bit;

/// Bild so, wie es auf dem Etikett erscheinen soll (für die Vorschau, ohne Versatz),
/// in der Auflösung dieses Fadens ([`zeichnen::dpi`]) und mit der Kennlinie des Modells.
pub fn vorschaubild(etikett: &Etikett, modell: Modell) -> Bild1Bit {
    zeichnen::zeichnen(etikett).rastern(modell.kennlinie())
}

/// Bild für den Drucker in dessen Auflösung: wie die Vorschau, quer gestaltete Etiketten in
/// Drucklage gedreht, um den Versatz des Geräts verschoben und bei schmalem Druckkopf
/// (NIIMBOT B1: 384 Punkte) mittig auf dessen Breite beschnitten. TSPL-Drucker bekommen das
/// ganze Etikett und schneiden selbst ab (Clabel S1 bei 75 mm breiten Etiketten).
/// Bandetiketten siehe [`bandbild`].
pub fn druckbild(etikett: &Etikett, profil: &Geraeteprofil) -> Bild1Bit {
    if profil.modell.ist_band() {
        return zeichnen::mit_dpi(profil.dpi as f32, || bandbild(etikett, profil));
    }
    zeichnen::mit_dpi(profil.dpi as f32, || {
        let punkte = zeichnen::mm_zu_punkt(profil.versatz_y_mm).round() as i32;
        let bild = vorschaubild(etikett, profil.modell);
        let (b, h) = zeichnen::bildgroesse(etikett.breite_mm, etikett.hoehe_mm);
        let bild = match etikett.lage {
            etikett::Lage::Hoch => bild,
            etikett::Lage::Quer => bild.gedreht(true, b, h),
            etikett::Lage::QuerGegen => bild.gedreht(false, b, h),
        };
        let bild = bild.verschoben(punkte);
        match profil.modell.druckkopf_punkte() {
            Some(kopf) if !profil.modell.ist_tspl() => bild.mittig_beschnitten(kopf),
            _ => bild,
        }
    })
}

/// Bandetikett (Brother P-touch): nur der bedruckbare Streifen quer zum Band (mittig, so breit
/// wie der Drucker ihn auf diesem Band erreicht) und ohne den Vorschub an beiden Enden, den der
/// Drucker selbst einfügt. Zeile y ist die y-te Rasterzeile (die erste kommt zuerst heraus),
/// Spalte x gehört an den Pin „Pin-Versatz + x“: x = 0 ist der obere Rand des quer gestalteten
/// Etiketts (so liest sich der Text auf dem Band, wie ptdesk am Gerät bestätigt hat).
fn bandbild(etikett: &Etikett, profil: &Geraeteprofil) -> Bild1Bit {
    let bild = vorschaubild(etikett, profil.modell);
    let je_mm = zeichnen::punkte_je_mm();
    let quer = (etikett.breite_mm * je_mm).round() as usize;
    let laenge = (etikett.hoehe_mm * je_mm).round() as usize;
    let druckbar = ptouch::band(etikett.breite_mm).map_or(quer.min(64), |b| b.druckbar);
    let oben = quer.saturating_sub(druckbar) / 2;
    let rand = ((profil.band.rand_mm.max(ptouch::MIN_RAND_MM) * je_mm).round() as usize).min(laenge / 2);
    let zeilen = laenge - 2 * rand;
    let versatz = (profil.versatz_y_mm * je_mm).round() as i64;
    let mut aus = Bild1Bit::weiss(druckbar, zeilen.max(1));
    for z in 0..zeilen {
        // Stelle entlang des Bands (Versatz schiebt den Inhalt nach hinten)
        let a = (rand + z) as i64 - versatz;
        if a < 0 || a >= laenge as i64 {
            continue;
        }
        let a = a as usize;
        for k in 0..druckbar {
            // Abstand quer zum Band vom Rand, der an den ersten Pin gehört
            let q = oben + k;
            if q >= quer {
                continue;
            }
            let (x, y) = match etikett.lage {
                etikett::Lage::Quer => (a, q),
                etikett::Lage::QuerGegen => (laenge - 1 - a, quer - 1 - q),
                etikett::Lage::Hoch => (quer - 1 - q, a),
            };
            if x < bild.breite && y < bild.hoehe && bild.ist_schwarz(x, y) {
                aus.schwarz_setzen(k, z);
            }
        }
    }
    aus
}

/// Fertiger TSPL-Auftrag (noch ohne Rahmen) für den D530 Pro und den Clabel S1.
pub fn druckauftrag(etikett: &Etikett, profil: &Geraeteprofil, anzahl: u32) -> Result<Vec<u8>, String> {
    let bild = druckbild(etikett, profil);
    let werte = tspl::Auftragswerte {
        dichte: profil.dichte,
        tempo: profil.tempo,
        anzahl,
        packung: profil.modell.tspl_packung(),
        marke: profil.modell.etikettenarten().contains(&profil::Etikettenart::SchwarzeMarke)
            && profil.etikettenart == profil::Etikettenart::SchwarzeMarke,
    };
    tspl::auftrag(&bild, etikett.breite_mm, etikett.hoehe_mm, etikett.luecke_mm, &werte)
}

#[cfg(test)]
mod tests {
    use super::*;
    use etikett::{FlaechenObjekt, Lage, Objekt};

    /// Schwarzes Quadrat oben links in der Gestaltung: wo landet es im Druckbild?
    fn ecke(lage: Lage) -> (bool, bool, bool, bool) {
        let mut e = Etikett::leer(40.0, 60.0, 3.0);
        e.lage = lage;
        e.objekte.push(Objekt::Flaeche(FlaechenObjekt { x_mm: 0.0, y_mm: 0.0, breite_mm: 5.0, hoehe_mm: 5.0, grau_prozent: 100.0, merkmale: Default::default() }));
        let mut profil = Geraeteprofil::d530_pro();
        profil.versatz_y_mm = 0.0;
        let b = druckbild(&e, &profil);
        assert_eq!((b.breite, b.hoehe), zeichnen::bildgroesse(40.0, 60.0));
        let (x1, y1) = (b.breite - 3, b.hoehe - 3);
        (b.ist_schwarz(2, 2), b.ist_schwarz(x1, 2), b.ist_schwarz(2, y1), b.ist_schwarz(x1, y1))
    }

    #[test]
    fn b1_druckt_mit_203_dpi_auf_384_punkten() {
        // 50 × 30 mm: 400 × 240 Punkte gezeichnet, mittig auf den Druckkopf beschnitten
        let mut e = Etikett::leer(50.0, 30.0, 3.0);
        e.objekte.push(Objekt::Flaeche(FlaechenObjekt { x_mm: 0.0, y_mm: 0.0, breite_mm: 2.0, hoehe_mm: 2.0, grau_prozent: 100.0, merkmale: Default::default() }));
        e.objekte.push(Objekt::Flaeche(FlaechenObjekt { x_mm: 24.0, y_mm: 14.0, breite_mm: 2.0, hoehe_mm: 2.0, grau_prozent: 100.0, merkmale: Default::default() }));
        let b1 = Geraeteprofil { versatz_y_mm: 0.0, ..Geraeteprofil::b1() };
        let b = druckbild(&e, &b1);
        assert_eq!((b.breite, b.hoehe), (384, 240));
        // die Ecke oben links liegt außerhalb des Druckkopfs (8 Punkte ≈ 1 mm je Seite)
        assert!(b.ist_schwarz(3, 3), "1 mm weit noch schwarz: 2 mm Fläche − 1 mm Beschnitt");
        assert!(!b.ist_schwarz(10, 3));
        // die Mitte bleibt die Mitte
        assert!(b.ist_schwarz(192, 120));
        // der Faden ist danach wieder auf seiner alten Auflösung
        assert_eq!(zeichnen::dpi(), zeichnen::DPI_STANDARD);
        // der D530 bleibt unverändert bei 300 dpi
        assert_eq!(druckbild(&e, &Geraeteprofil::d530_pro()).breite, 592);
    }

    #[test]
    fn band_nur_bedruckbarer_streifen_ohne_vorschub() {
        // 12-mm-Band, 50 mm lang, quer gestaltet: Quadrat 5–7 mm entlang, 1,5–3,5 mm von oben
        let pt = Geraeteprofil::pt_p300bt();
        let mut e = Etikett { lage: Lage::Quer, ..Etikett::leer(12.0, 50.0, 0.0) };
        let quadrat = |x: f32, y: f32| {
            Objekt::Flaeche(FlaechenObjekt { x_mm: x, y_mm: y, breite_mm: 2.0, hoehe_mm: 2.0, grau_prozent: 100.0, merkmale: Default::default() })
        };
        e.objekte.push(quadrat(5.0, 1.5));
        let b = druckbild(&e, &pt);
        // 64 Pins quer, 50 mm − 2 × 2,5 mm Vorschub entlang (180 dpi)
        assert_eq!((b.breite, b.hoehe), (64, 354 - 2 * 18));
        // Band 85 Punkte, druckbar ab Punkt 10: 1,5 mm ≈ 11 Punkte → Pin 1 bis 14;
        // 5 mm ≈ 35 Punkte, minus 18 Punkte Vorschub → Zeile 17 bis 31
        assert!(b.ist_schwarz(2, 20) && b.ist_schwarz(13, 30));
        assert!(!b.ist_schwarz(2, 10) && !b.ist_schwarz(20, 20) && !b.ist_schwarz(63 - 2, 20));
        // dasselbe hochkant gestaltet (um 90° im Uhrzeigersinn gedreht) ergibt dasselbe Druckbild
        let mut h = Etikett::leer(12.0, 50.0, 0.0);
        h.objekte.push(quadrat(12.0 - 1.5 - 2.0, 5.0));
        let bh = druckbild(&h, &pt);
        let gleich = (0..b.hoehe).flat_map(|y| (0..b.breite).map(move |x| (x, y))).filter(|&(x, y)| b.ist_schwarz(x, y) != bh.ist_schwarz(x, y)).count();
        assert!(gleich < 20, "{gleich} Punkte verschieden");
        // größerer Rand, kürzeres Druckbild
        let mehr_rand = Geraeteprofil { band: profil::Bandeinstellungen { rand_mm: 5.0, ..Default::default() }, ..pt };
        assert_eq!(druckbild(&e, &mehr_rand).hoehe, 354 - 2 * 35);
    }

    #[test]
    fn quer_gestaltet_wird_zum_druck_gedreht() {
        let e = Etikett { lage: Lage::Quer, ..Etikett::leer(40.0, 60.0, 3.0) };
        assert_eq!(e.ansicht_mm(), (60.0, 40.0));
        // (oben links, oben rechts, unten links, unten rechts)
        assert_eq!(ecke(Lage::Hoch), (true, false, false, false));
        assert_eq!(ecke(Lage::Quer), (false, true, false, false));
        assert_eq!(ecke(Lage::QuerGegen), (false, false, true, false));
    }
}
