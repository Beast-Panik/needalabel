//! Brother P-touch (PT-P300BT, „P-touch CUBE“): Rasterbefehle, 32-Byte-Status und Druckablauf.
//!
//! Übernommen aus ptdesk (MIT, siehe THIRD_PARTY_NOTICES.md), das seinerseits auf Brothers
//! „Raster Command Reference PT-E550W/P750W/P710BT“ und der aufgezeichneten Befehlsfolge der
//! offiziellen App beruht. Am Gerät bestätigt (Oktober 2026): Status, Druck, Kopien mit
//! Schnittmarken, Pixelzuordnung (±0,2 mm mittig, kein Versatz nötig).
//!
//! Ablauf eines Drucks: 64 × 00, ESC @, je Seite ESC i a 01, ESC i z, ESC i K, ESC i M, ESC i d,
//! M 02, Rasterzeilen (G … bzw. Z), 0C zwischen den Seiten, 1A am Ende. Während des Drucks
//! meldet der Drucker sich selbst (Phase „druckt“, je Seite „fertig“, Phase „bereit“); in der
//! Zeit darf man ihn nicht nach dem Status fragen und die Verbindung nicht trennen.
//!
//! Eine Rasterzeile deckt den ganzen Druckkopf (128 Pins, erstes Bit = höchstes Bit des ersten
//! Bytes). Das Band liegt mittig; bedruckbar sind je nach Bandbreite nur einige Pins ab dem
//! Pin-Versatz. Der obere Rand des quer gestalteten Etiketts gehört an den ersten dieser Pins.

use std::time::{Duration, Instant};

use crate::niimbot::Abschnitt;
use crate::raster::Bild1Bit;
use crate::transport::Verbindung;

/// Druckkopf des PT-P300BT
pub const KOPF_PINS: usize = 128;
pub const DPI: u32 = 180;
/// Unbedruckter Vorschub am Anfang und am Ende jedes Etiketts: Vorgabe und kleinster Wert des
/// Geräts. Zwischen zwei Etiketten einer Kette liegen zwei Ränder.
pub const RAND_MM: f32 = 2.5;
pub const MIN_RAND_MM: f32 = 2.4;
/// Leerband, das das Ausgeben des letzten Etiketts kostet (Messer vor dem Druckkopf)
pub const AUSGABE_MM: f32 = 25.0;
pub const MIN_LAENGE_MM: f32 = 25.0;
pub const MAX_LAENGE_MM: f32 = 500.0;
pub const MAX_KOPIEN: usize = 200;

/// Ein Band, das der Drucker kennt
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub breite_mm: f32,
    /// Bandbreite, wie sie im Status steht (ganze Millimeter; 3,5 mm meldet er als 4)
    pub statuswert: u8,
    /// Pins, die der Drucker auf diesem Band benutzt
    pub druckbar: usize,
    /// freie Pins vor dem bedruckbaren Bereich
    pub pin_versatz: usize,
}

impl Band {
    /// bedruckbare Breite quer zum Band
    pub fn druckbar_mm(&self) -> f32 {
        self.druckbar as f32 / DPI as f32 * 25.4
    }
}

/// Bänder des PT-P300BT (aus der Druckerbeschreibung der App „P-touch Design&Print 2“)
pub const BAENDER: [Band; 4] = [
    Band { breite_mm: 3.5, statuswert: 4, druckbar: 18, pin_versatz: 55 },
    Band { breite_mm: 6.0, statuswert: 6, druckbar: 32, pin_versatz: 48 },
    Band { breite_mm: 9.0, statuswert: 9, druckbar: 50, pin_versatz: 39 },
    Band { breite_mm: 12.0, statuswert: 12, druckbar: 64, pin_versatz: 32 },
];

/// Band dieser Breite (auf 0,3 mm genau)
pub fn band(breite_mm: f32) -> Option<&'static Band> {
    BAENDER.iter().find(|b| (b.breite_mm - breite_mm).abs() < 0.3)
}

/// Band laut Status
pub fn band_aus_status(wert: u8) -> Option<&'static Band> {
    BAENDER.iter().find(|b| b.statuswert == wert)
}

// ---------------------------------------------------------------- Befehle

const UNGUELTIG: [u8; 64] = [0; 64];
const INITIALISIEREN: &[u8] = b"\x1b@";
const STATUS_ANFRAGE: &[u8] = b"\x1biS";
const RASTERMODUS: &[u8] = b"\x1bia\x01";
const TIFF: &[u8] = b"M\x02";
const SEITE_ENDE: u8 = 0x0c;
const LETZTE_SEITE_ENDE: u8 = 0x1a;

/// 64 × 00, ESC @, ESC i S
pub fn status_anfrage() -> Vec<u8> {
    [&UNGUELTIG[..], INITIALISIEREN, STATUS_ANFRAGE].concat()
}

/// TIFF-PackBits: Läufe von 2 bis 128 gleichen Bytes als (1 − n, Byte), sonst (n − 1, Bytes).
pub fn packbits(daten: &[u8]) -> Vec<u8> {
    let mut aus = Vec::new();
    let (mut i, n) = (0, daten.len());
    while i < n {
        let mut lauf = 1;
        while i + lauf < n && lauf < 128 && daten[i + lauf] == daten[i] {
            lauf += 1;
        }
        if lauf >= 2 {
            aus.push((257 - lauf) as u8);
            aus.push(daten[i]);
            i += lauf;
            continue;
        }
        let start = i;
        i += 1;
        while i < n && i - start < 128 && !(i + 1 < n && daten[i] == daten[i + 1]) {
            i += 1;
        }
        aus.push((i - start - 1) as u8);
        aus.extend_from_slice(&daten[start..i]);
    }
    aus
}

/// Rasterzeile: „Z“ für eine leere, sonst „G“, Länge (2 Byte), PackBits
pub fn rasterzeile(zeile: &[u8]) -> Vec<u8> {
    if zeile.iter().all(|&b| b == 0) {
        return b"Z".to_vec();
    }
    let gepackt = packbits(zeile);
    let mut aus = Vec::with_capacity(gepackt.len() + 3);
    aus.push(b'G');
    aus.extend_from_slice(&(gepackt.len() as u16).to_le_bytes());
    aus.extend(gepackt);
    aus
}

/// Werte eines Druckauftrags
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Auftragswerte {
    /// Medienart und Bandbreite, wie sie der Status meldet
    pub medium: u8,
    pub breite_status: u8,
    pub pin_versatz: usize,
    /// unbedruckter Vorschub vor und nach jedem Etikett (Punkte)
    pub rand_punkte: u16,
    /// Schnittmarke zwischen den Etiketten (der PT-P300BT hat kein Messer)
    pub schnittmarken: bool,
    /// letztes Etikett bis zum Messer ausgeben (sonst Kettendruck: spart etwa 25 mm Band)
    pub letztes_ausgeben: bool,
}

/// Befehle vor den Rasterzeilen einer Seite (Bytes wie die offizielle App)
fn seitenkopf(w: &Auftragswerte, zeilen: usize, erste: bool) -> Vec<u8> {
    let mut d = RASTERMODUS.to_vec();
    // ESC i z: gültig sind Wiederherstellen, Qualität, Breite (C4)
    d.extend_from_slice(b"\x1biz");
    d.extend_from_slice(&[0xc4, w.medium, w.breite_status, 0]);
    d.extend_from_slice(&(zeilen as u32).to_le_bytes());
    d.extend_from_slice(&[if erste { 0 } else { 1 }, 0]);
    d.extend_from_slice(&[0x1b, b'i', b'K', if w.letztes_ausgeben { 0x08 } else { 0 }]);
    d.extend_from_slice(&[0x1b, b'i', b'M', if w.schnittmarken { 0x40 } else { 0 }]);
    d.extend_from_slice(b"\x1bid");
    d.extend_from_slice(&w.rand_punkte.to_le_bytes());
    d.extend_from_slice(TIFF);
    d
}

/// Ganzer Auftrag: `kopien` gleiche Seiten. `bild` ist das Druckbild (siehe [`crate::druckbild`]):
/// je Zeile eine Rasterzeile, Spalte x gehört an den Pin `pin_versatz + x`.
pub fn auftrag(bild: &Bild1Bit, kopien: usize, w: &Auftragswerte) -> Result<Vec<u8>, String> {
    if bild.hoehe == 0 || bild.breite == 0 {
        return Err("Das Etikett ist leer".into());
    }
    if w.pin_versatz + bild.breite > KOPF_PINS {
        return Err(format!("{} Punkte ab Pin {} passen nicht auf den Druckkopf", bild.breite, w.pin_versatz));
    }
    let zeilen: Vec<Vec<u8>> = (0..bild.hoehe)
        .map(|y| {
            let mut z = vec![0u8; KOPF_PINS / 8];
            for x in (0..bild.breite).filter(|&x| bild.ist_schwarz(x, y)) {
                let pin = w.pin_versatz + x;
                z[pin / 8] |= 0x80 >> (pin % 8);
            }
            rasterzeile(&z)
        })
        .collect();
    let kopien = kopien.max(1);
    let mut d = [&UNGUELTIG[..], INITIALISIEREN].concat();
    for seite in 0..kopien {
        d.extend(seitenkopf(w, bild.hoehe, seite == 0));
        for z in &zeilen {
            d.extend_from_slice(z);
        }
        d.push(if seite + 1 == kopien { LETZTE_SEITE_ENDE } else { SEITE_ENDE });
    }
    Ok(d)
}

// ---------------------------------------------------------------- Status

pub const STATUSLAENGE: usize = 32;

/// Art einer Statusmeldung (Byte 18)
pub mod statusart {
    pub const ANTWORT: u8 = 0x00;
    pub const GEDRUCKT: u8 = 0x01;
    pub const FEHLER: u8 = 0x02;
    pub const AUSGESCHALTET: u8 = 0x04;
    pub const PHASENWECHSEL: u8 = 0x06;
}

/// Phase (Byte 19): 0 bereit für Daten, 1 druckt
pub const PHASE_BEREIT: u8 = 0;

/// Fehlerbits (Byte 8 und 9) laut Brothers Rasterbefehls-Referenzen
const FEHLER_1: [(u8, &str); 4] = [
    (0x01, "kein Band eingelegt"),
    (0x04, "Schneidmesser klemmt"),
    (0x08, "Batterien schwach"),
    (0x40, "Netzteil mit zu hoher Spannung"),
];
const FEHLER_2: [(u8, &str); 7] = [
    (0x01, "falsches Band eingelegt"),
    (0x02, "Erweiterungspuffer voll"),
    (0x04, "Übertragungsfehler"),
    (0x08, "Empfangspuffer voll"),
    (0x10, "Deckel offen"),
    (0x20, "Druckkopf überhitzt"),
    (0x80, "Systemfehler"),
];

/// 32-Byte-Status (Antwort auf ESC i S, beim Drucken auch von selbst)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub serie: u8,
    pub modell: u8,
    pub fehler1: u8,
    pub fehler2: u8,
    /// Bandbreite in ganzen Millimetern (0: kein Band)
    pub bandbreite: u8,
    pub medium: u8,
    pub art: u8,
    pub phase: u8,
    pub bandfarbe: u8,
    pub schriftfarbe: u8,
}

impl Status {
    pub fn aus(d: &[u8]) -> Result<Status, String> {
        if d.len() != STATUSLAENGE || d[0] != 0x80 || d[1] != STATUSLAENGE as u8 || d[2] != b'B' {
            return Err("ungültige Statusmeldung".into());
        }
        Ok(Status {
            serie: d[3],
            modell: d[4],
            fehler1: d[8],
            fehler2: d[9],
            bandbreite: d[10],
            medium: d[11],
            art: d[18],
            phase: d[19],
            bandfarbe: d[24],
            schriftfarbe: d[25],
        })
    }

    pub fn modellname(&self) -> String {
        match (self.serie, self.modell) {
            (0x30, 0x72) => "PT-P300BT".into(),
            (s, m) => format!("P-touch (Serie {s:02x}, Modell {m:02x})"),
        }
    }

    /// Gemeldete Fehler als Text
    pub fn fehler(&self) -> Vec<String> {
        let mut aus: Vec<String> = FEHLER_1.iter().filter(|(b, _)| self.fehler1 & b != 0).map(|(_, t)| t.to_string()).collect();
        aus.extend(FEHLER_2.iter().filter(|(b, _)| self.fehler2 & b != 0).map(|(_, t)| t.to_string()));
        let bekannt1: u8 = FEHLER_1.iter().map(|(b, _)| b).sum();
        let bekannt2: u8 = FEHLER_2.iter().map(|(b, _)| b).sum();
        let unbekannt = (self.fehler1 & !bekannt1) as u16 | ((self.fehler2 & !bekannt2) as u16) << 8;
        if unbekannt != 0 {
            aus.push(format!("unbekannter Fehler ({unbekannt:04x})"));
        }
        if aus.is_empty() && self.art == statusart::FEHLER {
            aus.push("Fehler".into());
        }
        aus
    }

    pub fn band_eingelegt(&self) -> bool {
        self.bandbreite > 0 && !matches!(self.medium, 0x00 | 0xff)
    }

    pub fn deckel_offen(&self) -> bool {
        self.fehler2 & 0x10 != 0
    }

    /// Eingelegtes Band, falls der Drucker eines meldet
    pub fn band(&self) -> Option<Bandinfo> {
        if !self.band_eingelegt() {
            return None;
        }
        Some(Bandinfo {
            breite_mm: band_aus_status(self.bandbreite).map_or(self.bandbreite as f32, |b| b.breite_mm),
            bekannt: band_aus_status(self.bandbreite).is_some(),
            art: name(&MEDIEN, self.medium),
            farbe: name(&BANDFARBEN, self.bandfarbe),
            schrift: name(&SCHRIFTFARBEN, self.schriftfarbe),
        })
    }
}

/// Eingelegtes Band, lesbar
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bandinfo {
    pub breite_mm: f32,
    /// eine Breite, die der Drucker kennt (sonst lässt sich nicht drucken)
    pub bekannt: bool,
    /// „laminiertes Band“, „Schrumpfschlauch 2:1“ …
    pub art: String,
    pub farbe: String,
    pub schrift: String,
}

impl Bandinfo {
    /// „12 mm, schwarz auf weiß“
    pub fn kurz(&self) -> String {
        format!("{} mm, {} auf {}", zahl(self.breite_mm), self.schrift, self.farbe)
    }
}

fn zahl(v: f32) -> String {
    format!("{}", (v * 10.0).round() / 10.0).replace('.', ",")
}

fn name(liste: &[(u8, &str)], wert: u8) -> String {
    liste.iter().find(|(w, _)| *w == wert).map_or_else(|| format!("{wert:02x}"), |(_, t)| t.to_string())
}

const MEDIEN: [(u8, &str); 6] = [
    (0x00, "kein Band"),
    (0x01, "laminiertes Band"),
    (0x03, "nicht laminiertes Band"),
    (0x11, "Schrumpfschlauch 2:1"),
    (0x17, "Schrumpfschlauch 3:1"),
    (0xff, "unpassendes Band"),
];

const BANDFARBEN: [(u8, &str); 29] = [
    (0x01, "weiß"),
    (0x02, "sonstige"),
    (0x03, "klar"),
    (0x04, "rot"),
    (0x05, "blau"),
    (0x06, "gelb"),
    (0x07, "grün"),
    (0x08, "schwarz"),
    (0x09, "klar (weiße Schrift)"),
    (0x20, "mattweiß"),
    (0x21, "matt klar"),
    (0x22, "matt silber"),
    (0x23, "satin gold"),
    (0x24, "satin silber"),
    (0x30, "blau (D)"),
    (0x31, "rot (D)"),
    (0x40, "leuchtorange"),
    (0x41, "leuchtgelb"),
    (0x50, "beerenpink"),
    (0x51, "hellgrau"),
    (0x52, "limettengrün"),
    (0x60, "gelb (F)"),
    (0x61, "pink (F)"),
    (0x62, "blau (F)"),
    (0x70, "weiß (Schrumpfschlauch)"),
    (0x90, "weiß (Flex ID)"),
    (0x91, "gelb (Flex ID)"),
    (0xf0, "Reinigungsband"),
    (0xf1, "Schablone"),
];

const SCHRIFTFARBEN: [(u8, &str); 9] = [
    (0x01, "weiß"),
    (0x02, "sonstige"),
    (0x04, "rot"),
    (0x05, "blau"),
    (0x08, "schwarz"),
    (0x0a, "gold"),
    (0x62, "blau (F)"),
    (0xf0, "Reinigungsband"),
    (0xf1, "Schablone"),
];

/// Setzt den Bytestrom zu 32-Byte-Meldungen zusammen (sie kommen geteilt oder aneinander).
#[derive(Default)]
struct Leser {
    puffer: Vec<u8>,
}

impl Leser {
    fn zufuehren(&mut self, daten: &[u8]) -> Vec<Status> {
        self.puffer.extend_from_slice(daten);
        let mut aus = Vec::new();
        loop {
            let Some(start) = self.puffer.windows(2).position(|w| w == [0x80, STATUSLAENGE as u8]) else {
                // ein 0x80 am Ende kann der Anfang der nächsten Meldung sein
                let behalten = usize::from(self.puffer.last() == Some(&0x80));
                let weg = self.puffer.len() - behalten;
                self.puffer.drain(..weg);
                return aus;
            };
            self.puffer.drain(..start);
            if self.puffer.len() < STATUSLAENGE {
                return aus;
            }
            if let Ok(s) = Status::aus(&self.puffer[..STATUSLAENGE]) {
                aus.push(s);
            }
            self.puffer.drain(..STATUSLAENGE);
        }
    }
}

// ---------------------------------------------------------------- Ablauf

const STATUS_WARTEN: Duration = Duration::from_secs(3);
const STATUS_VERSUCHE: usize = 3;
/// Sendeportion (für Fortschritt und Fehlermeldungen zwischendurch)
const PORTION: usize = 512;
/// vorsichtig: der PT-P300BT druckt etwa 20 mm/s
const MIN_MM_JE_S: f32 = 8.0;
const AUFTRAG_ZUSCHLAG: Duration = Duration::from_secs(20);
/// Ruhe nach „bereit“, nach der ein Druck als fertig gilt, wenn Fertigmeldungen fehlen
const NACHLAUF: Duration = Duration::from_secs(3);

/// Druckeinstellungen, die nicht vom Drucker kommen
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Druckwerte {
    pub kopien: usize,
    /// Vorschub vor und nach jedem Etikett (mm, mindestens [`MIN_RAND_MM`])
    pub rand_mm: f32,
    /// Schnittmarke zwischen zwei Etiketten
    pub schnittmarken: bool,
    /// Ist dies der letzte Auftrag einer Folge, das letzte Etikett zum Abtrennen ausgeben;
    /// sonst Kettendruck (das nächste Etikett schließt direkt an, spart etwa 25 mm Band)
    pub letztes_ausgeben: bool,
}

/// Verbindung zu einem P-touch
pub struct PTouch {
    v: Box<dyn Verbindung>,
    leser: Leser,
    /// zuletzt gemeldeter Status
    pub status: Option<Status>,
}

impl PTouch {
    pub fn neu(v: Box<dyn Verbindung>) -> Self {
        PTouch { v, leser: Leser::default(), status: None }
    }

    fn senden(&mut self, d: &[u8]) -> Result<(), String> {
        self.v.senden(d).map_err(|e| format!("Senden an den Drucker fehlgeschlagen: {e}"))
    }

    fn lesen(&mut self, warten: Duration) -> Result<Vec<Status>, String> {
        let d = self.v.lesen(warten).map_err(|e| format!("Lesen vom Drucker fehlgeschlagen: {e}"))?;
        let neu = self.leser.zufuehren(&d);
        if let Some(s) = neu.last() {
            self.status = Some(s.clone());
        }
        Ok(neu)
    }

    /// Status abfragen (bis zu drei Versuche zu je 3 s)
    pub fn status_abfragen(&mut self) -> Result<Status, String> {
        // Liegengebliebenes verwerfen
        self.lesen(Duration::ZERO)?;
        for _ in 0..STATUS_VERSUCHE {
            self.senden(&status_anfrage())?;
            let ende = Instant::now() + STATUS_WARTEN;
            while Instant::now() < ende {
                if let Some(s) = self.lesen(Duration::from_millis(100))?.into_iter().find(|s| s.art == statusart::ANTWORT) {
                    return Ok(s);
                }
            }
        }
        Err("Der Drucker antwortet nicht auf die Statusabfrage".into())
    }

    /// Druckbild `bild` (siehe [`crate::druckbild`]) als ein Auftrag mit `werte.kopien` Seiten
    /// drucken; kehrt erst zurück, wenn der Drucker alle Seiten als gedruckt gemeldet hat.
    pub fn drucken(&mut self, bild: &Bild1Bit, werte: &Druckwerte, fortschritt: &mut dyn FnMut(Abschnitt, f32)) -> Result<(), String> {
        let s = self.status_abfragen()?;
        let fehler = s.fehler();
        if !fehler.is_empty() {
            return Err(format!("Drucker meldet: {}", fehler.join(", ")));
        }
        let band = band_aus_status(s.bandbreite).filter(|_| s.band_eingelegt()).ok_or("Kein passendes Band eingelegt")?;
        if bild.breite != band.druckbar {
            return Err(format!("Eingelegt ist {}-mm-Band – bitte das Etikett auf diese Bandbreite stellen", zahl(band.breite_mm)));
        }
        let kopien = werte.kopien.clamp(1, MAX_KOPIEN);
        let punkte_je_mm = DPI as f32 / 25.4;
        let rand_mm = werte.rand_mm.max(MIN_RAND_MM);
        let rand = (rand_mm * punkte_je_mm).round() as u16;
        let w = Auftragswerte {
            medium: s.medium,
            breite_status: s.bandbreite,
            pin_versatz: band.pin_versatz,
            rand_punkte: rand,
            schnittmarken: werte.schnittmarken,
            letztes_ausgeben: werte.letztes_ausgeben,
        };
        let daten = auftrag(bild, kopien, &w)?;
        let laenge_mm = kopien as f32 * (bild.hoehe as f32 / punkte_je_mm + 2.0 * rand_mm) + AUSGABE_MM;

        // senden; Fehlermeldungen des Druckers zwischendurch abbrechen lassen
        let mut gesendet = 0;
        for stueck in daten.chunks(PORTION) {
            self.senden(stueck)?;
            gesendet += stueck.len();
            fortschritt(Abschnitt::Uebertragen, gesendet as f32 / daten.len() as f32);
            for m in self.lesen(Duration::ZERO)? {
                pruefen(&m)?;
            }
        }

        // warten: je Seite eine Fertigmeldung, danach Phase „bereit“
        fortschritt(Abschnitt::Drucken, 0.0);
        let ende = Instant::now() + AUFTRAG_ZUSCHLAG + Duration::from_secs_f32(laenge_mm / MIN_MM_JE_S);
        let mut fertig = 0;
        let mut bereit_seit: Option<Instant> = None;
        while fertig < kopien {
            if Instant::now() >= ende {
                return Err("Der Drucker meldet nicht, dass der Druck fertig ist".into());
            }
            if bereit_seit.is_some_and(|t| t.elapsed() >= NACHLAUF) {
                break; // bereit, aber Fertigmeldungen fehlen: gilt als gedruckt
            }
            for m in self.lesen(Duration::from_millis(200))? {
                pruefen(&m)?;
                match m.art {
                    statusart::GEDRUCKT => {
                        fertig += 1;
                        bereit_seit = None;
                        fortschritt(Abschnitt::Drucken, fertig as f32 / kopien as f32);
                    }
                    statusart::PHASENWECHSEL if fertig > 0 && m.phase == PHASE_BEREIT => bereit_seit = Some(Instant::now()),
                    _ => {}
                }
            }
        }
        // der Wechsel nach „bereit“ folgt der letzten Fertigmeldung; erst danach darf getrennt werden
        let ende = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < ende {
            let m = self.lesen(Duration::from_millis(100))?;
            for s in &m {
                pruefen(s)?;
            }
            if m.iter().any(|s| s.art == statusart::PHASENWECHSEL && s.phase == PHASE_BEREIT) {
                break;
            }
        }
        fortschritt(Abschnitt::Drucken, 1.0);
        Ok(())
    }
}

/// Fehler oder Ausschalten während des Drucks
fn pruefen(s: &Status) -> Result<(), String> {
    if s.art == statusart::AUSGESCHALTET {
        return Err("Der Drucker hat sich ausgeschaltet".into());
    }
    let f = s.fehler();
    if s.art == statusart::FEHLER || !f.is_empty() {
        return Err(format!("Drucker meldet: {}", f.join(", ")));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::io;

    /// Echte Antwort eines PT-P300BT mit 12-mm-Band, laminiert, schwarz auf weiß
    pub const ANTWORT_12MM: [u8; 32] = [
        0x80, 0x20, 0x42, 0x30, 0x72, 0x30, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    fn mit(art: u8, phase: u8) -> Vec<u8> {
        let mut s = ANTWORT_12MM.to_vec();
        s[18] = art;
        s[19] = phase;
        s
    }

    /// Nachgebauter PT-P300BT: beantwortet ESC i S, meldet nach 1A je Seite „gedruckt“.
    pub struct TestPt {
        pub ausgang: VecDeque<u8>,
        pub empfangen: Vec<u8>,
        pub antwort: Vec<u8>,
        /// alle gesendeten Bytes (für Prüfungen von außen)
        pub alles: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    }

    impl TestPt {
        pub fn neu() -> Self {
            TestPt { ausgang: VecDeque::new(), empfangen: Vec::new(), antwort: ANTWORT_12MM.to_vec(), alles: Default::default() }
        }
    }

    impl Verbindung for TestPt {
        fn senden(&mut self, daten: &[u8]) -> io::Result<()> {
            self.alles.lock().unwrap().extend_from_slice(daten);
            self.empfangen.extend_from_slice(daten);
            if daten.ends_with(STATUS_ANFRAGE) {
                self.empfangen.clear();
                self.ausgang.extend(self.antwort.clone());
            } else if daten.last() == Some(&LETZTE_SEITE_ENDE) {
                let seiten = self.empfangen.windows(3).filter(|w| *w == b"\x1biz").count();
                self.ausgang.extend(mit(statusart::PHASENWECHSEL, 1));
                for _ in 0..seiten {
                    self.ausgang.extend(mit(statusart::GEDRUCKT, 1));
                }
                self.ausgang.extend(mit(statusart::PHASENWECHSEL, 0));
            }
            Ok(())
        }
        fn lesen(&mut self, _warten: Duration) -> io::Result<Vec<u8>> {
            // in kleinen Stücken, wie Bluetooth sie liefert
            let n = self.ausgang.len().min(7);
            Ok(self.ausgang.drain(..n).collect())
        }
    }

    #[test]
    fn echter_status_wird_gelesen() {
        let s = Status::aus(&ANTWORT_12MM).unwrap();
        assert_eq!(s.modellname(), "PT-P300BT");
        assert!(s.fehler().is_empty());
        let b = s.band().unwrap();
        assert_eq!(b.kurz(), "12 mm, schwarz auf weiß");
        assert_eq!(b.art, "laminiertes Band");
        let mut kaputt = ANTWORT_12MM;
        kaputt[8] = 0x01;
        kaputt[9] = 0x10;
        let k = Status::aus(&kaputt).unwrap();
        assert_eq!(k.fehler(), ["kein Band eingelegt", "Deckel offen"]);
        assert!(k.deckel_offen());
        assert!(Status::aus(&ANTWORT_12MM[..31]).is_err());
    }

    #[test]
    fn leser_setzt_geteilte_meldungen_zusammen() {
        let mut l = Leser::default();
        let mut strom = vec![0x00, 0x12, 0x80];
        strom.extend_from_slice(&ANTWORT_12MM[1..]);
        strom.extend_from_slice(&ANTWORT_12MM);
        let (a, b) = strom.split_at(20);
        assert!(l.zufuehren(a).is_empty());
        assert_eq!(l.zufuehren(b).len(), 2);
    }

    #[test]
    fn packbits_wie_tiff() {
        // Beispiel aus der TIFF-Beschreibung (Apple PackBits)
        let roh = [0xaa, 0xaa, 0xaa, 0x80, 0x00, 0x2a, 0xaa, 0xaa, 0xaa, 0xaa, 0x80, 0x00, 0x2a, 0x22, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa];
        assert_eq!(
            packbits(&roh),
            [0xfe, 0xaa, 0x02, 0x80, 0x00, 0x2a, 0xfd, 0xaa, 0x03, 0x80, 0x00, 0x2a, 0x22, 0xf7, 0xaa]
        );
        assert_eq!(rasterzeile(&[0; 16]), b"Z");
        let mut z = [0u8; 16];
        z[4] = 0xff;
        // 4 Nullen, ein Byte FF, 11 Nullen
        assert_eq!(rasterzeile(&z), [b'G', 6, 0, 0xfd, 0x00, 0x00, 0xff, 0xf6, 0x00]);
    }

    /// Ein- und Ausgaben von ptdesks `packbits` (Zufallszeilen, erzeugt am 01.12.2026)
    const PTDESK_PACKBITS: &[(&[u8], &[u8])] = &[
    (&[0], &[0, 0]),
    (&[0, 37], &[1, 0, 37]),
    (&[0, 29, 0], &[2, 0, 29, 0]),
    (&[255, 0, 0, 0, 0, 31, 0, 0, 0, 0, 60, 157, 0, 0, 49, 32], &[0, 255, 253, 0, 0, 31, 253, 0, 1, 60, 157, 255, 0, 1, 49, 32]),
    (&[30, 255, 0, 238, 0, 0, 0, 41, 153, 0, 0, 0, 0, 0, 255, 0], &[3, 30, 255, 0, 238, 254, 0, 1, 41, 153, 252, 0, 1, 255, 0]),
    (&[0, 179, 254, 0, 0, 0, 0, 0, 0, 255, 0, 255, 0, 0, 255, 255], &[2, 0, 179, 254, 251, 0, 2, 255, 0, 255, 255, 0, 255, 255]),
    (&[0, 255, 0, 220, 255, 255, 0, 0, 0, 0, 248, 0, 0, 255, 189, 0, 255, 255, 255, 255, 0, 0, 255, 0, 174, 0, 0, 77, 0, 0, 106, 0, 0, 255, 0, 255, 255, 0, 0, 0], &[3, 0, 255, 0, 220, 255, 255, 253, 0, 0, 248, 255, 0, 2, 255, 189, 0, 253, 255, 255, 0, 2, 255, 0, 174, 255, 0, 0, 77, 255, 0, 0, 106, 255, 0, 1, 255, 0, 255, 255, 254, 0]),
    (&[0, 0, 0, 13, 0, 133, 0, 0, 0, 0, 0, 102, 0, 0, 255, 0, 255, 0, 0, 0, 0, 0, 247, 255, 0, 255, 255, 255, 0, 255, 0, 0, 0, 77, 0, 0, 79, 0, 0, 255, 0, 0, 0, 123, 0, 0, 0, 234, 215, 66, 77, 255, 93, 0, 0, 242, 61, 0, 0, 0, 0, 0, 231, 0, 0, 0, 231, 244, 126, 132, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 220, 0, 0, 0, 0, 0, 255, 255, 169, 151, 0, 0, 0, 0, 0, 255, 255, 76, 0, 0, 0, 0, 0, 0, 42, 0, 0, 0, 173, 0, 0, 0, 0, 0, 0, 156, 0, 228, 0, 0, 0, 0, 97, 0, 0, 255], &[254, 0, 2, 13, 0, 133, 252, 0, 0, 102, 255, 0, 2, 255, 0, 255, 252, 0, 2, 247, 255, 0, 254, 255, 1, 0, 255, 254, 0, 0, 77, 255, 0, 0, 79, 255, 0, 0, 255, 254, 0, 0, 123, 254, 0, 5, 234, 215, 66, 77, 255, 93, 255, 0, 1, 242, 61, 252, 0, 0, 231, 254, 0, 3, 231, 244, 126, 132, 254, 255, 249, 0, 0, 255, 255, 0, 0, 220, 252, 0, 255, 255, 1, 169, 151, 252, 0, 255, 255, 0, 76, 251, 0, 0, 42, 254, 0, 0, 173, 251, 0, 2, 156, 0, 228, 253, 0, 0, 97, 255, 0, 0, 255]),
    (&[201, 0, 0, 0, 0, 0, 0, 255, 0, 255, 144, 0, 255, 0, 255, 0, 0, 0, 0, 0, 0, 255, 255, 142, 0, 0, 0, 255, 255, 0, 0, 43, 79, 0, 0, 145, 0, 219, 71, 8, 0, 0, 0, 255, 231, 0, 255, 0, 0, 47, 255, 0, 0, 0, 255, 0, 0, 23, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 60, 0, 255, 0, 0, 0, 0, 0, 0, 0, 67, 0, 0, 255, 0, 0, 255, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 223, 0, 255, 255, 0, 255, 230, 0, 0, 0, 255, 0, 0, 255, 0, 247, 0, 0, 0, 254, 255, 255, 0, 0, 0, 175, 0, 0, 132, 0, 255, 211, 255, 0, 255, 142, 0, 0, 0, 255, 255, 0, 0, 255, 0, 255, 255, 0, 0, 77, 255, 43, 0, 0, 0, 0, 0, 0, 153, 255, 0, 0, 255, 0, 255, 120, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 253, 0, 255, 28, 255, 0, 12, 255, 0, 255, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 255, 255, 0, 0, 0, 255, 185, 40, 255, 0, 0, 255, 0, 0, 0, 0, 255, 255, 0, 255, 235, 120, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 190, 255, 0, 54, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 253, 0, 0, 202, 79, 0, 0, 0, 255, 0, 255, 0, 0], &[0, 201, 251, 0, 7, 255, 0, 255, 144, 0, 255, 0, 255, 251, 0, 255, 255, 0, 142, 254, 0, 255, 255, 255, 0, 1, 43, 79, 255, 0, 4, 145, 0, 219, 71, 8, 254, 0, 3, 255, 231, 0, 255, 255, 0, 1, 47, 255, 254, 0, 0, 255, 255, 0, 0, 23, 249, 0, 255, 255, 2, 60, 0, 255, 250, 0, 0, 67, 255, 0, 0, 255, 255, 0, 1, 255, 0, 255, 255, 250, 0, 0, 255, 251, 0, 1, 223, 0, 255, 255, 2, 0, 255, 230, 254, 0, 0, 255, 255, 0, 2, 255, 0, 247, 254, 0, 0, 254, 255, 255, 254, 0, 0, 175, 255, 0, 7, 132, 0, 255, 211, 255, 0, 255, 142, 254, 0, 255, 255, 255, 0, 1, 255, 0, 255, 255, 255, 0, 2, 77, 255, 43, 251, 0, 1, 153, 255, 255, 0, 3, 255, 0, 255, 120, 254, 0, 0, 255, 254, 0, 0, 255, 250, 0, 0, 255, 255, 0, 9, 253, 0, 255, 28, 255, 0, 12, 255, 0, 255, 252, 0, 0, 255, 251, 0, 0, 255, 255, 0, 0, 255, 240, 0, 1, 255, 0, 255, 255, 254, 0, 3, 255, 185, 40, 255, 255, 0, 0, 255, 253, 0, 255, 255, 3, 0, 255, 235, 120, 253, 0, 0, 255, 253, 0, 0, 255, 247, 0, 3, 190, 255, 0, 54, 251, 0, 0, 255, 254, 0, 0, 253, 255, 0, 1, 202, 79, 254, 0, 2, 255, 0, 255, 255, 0]),
];

    #[test]
    fn packbits_wie_ptdesk() {
        for (roh, gepackt) in PTDESK_PACKBITS {
            assert_eq!(packbits(roh), *gepackt, "{roh:?}");
        }
    }

    #[test]
    fn auftrag_wie_die_offizielle_app() {
        let mut bild = Bild1Bit::weiss(64, 3);
        bild.schwarz_setzen(0, 0);
        let w = Auftragswerte { medium: 1, breite_status: 12, pin_versatz: 32, rand_punkte: 18, schnittmarken: false, letztes_ausgeben: true };
        let d = auftrag(&bild, 1, &w).unwrap();
        assert!(d[..64].iter().all(|&b| b == 0));
        let kopf = [
            0x1b, b'@', 0x1b, b'i', b'a', 1, // Rastermodus
            0x1b, b'i', b'z', 0xc4, 1, 12, 0, 3, 0, 0, 0, 0, 0, // Druckinformation
            0x1b, b'i', b'K', 0x08, 0x1b, b'i', b'M', 0, 0x1b, b'i', b'd', 18, 0, b'M', 2,
        ];
        assert_eq!(&d[64..64 + kopf.len()], kopf);
        // erste Zeile: Pin 32 = höchstes Bit von Byte 4
        let rest = &d[64 + kopf.len()..];
        assert_eq!(&rest[..9], [b'G', 6, 0, 0xfd, 0x00, 0x00, 0x80, 0xf6, 0x00]);
        assert_eq!(&rest[9..], b"ZZ\x1a");
        // zwei Kopien: zweite Seite mit „nicht erste“, dazwischen 0C, Schnittmarken
        let d2 = auftrag(&bild, 2, &Auftragswerte { schnittmarken: true, ..w }).unwrap();
        assert_eq!(d2.windows(3).filter(|f| *f == b"\x1biz").count(), 2);
        // 0C (nächste Seite) steht direkt vor dem Rastermodus der zweiten Seite
        let zweite = d2.windows(4).rposition(|f| f == RASTERMODUS).unwrap();
        assert_eq!(d2[zweite - 1], SEITE_ENDE);
        assert_eq!(*d2.last().unwrap(), LETZTE_SEITE_ENDE);
        assert!(d2.windows(4).any(|f| f == [0x1b, b'i', b'M', 0x40]));
    }

    #[test]
    fn druck_wartet_auf_alle_fertigmeldungen() {
        let mut p = PTouch::neu(Box::new(TestPt::neu()));
        let s = p.status_abfragen().unwrap();
        assert_eq!(s.band().unwrap().breite_mm, 12.0);
        let bild = Bild1Bit::weiss(64, 300);
        let mut zuletzt = (Abschnitt::Uebertragen, 0.0);
        p.drucken(&bild, &Druckwerte { kopien: 3, rand_mm: 2.0, schnittmarken: true, letztes_ausgeben: true }, &mut |a, x| zuletzt = (a, x))
            .unwrap();
        assert_eq!(zuletzt, (Abschnitt::Drucken, 1.0));
        // falsche Breite: anderes Band eingelegt
        let falsch = Bild1Bit::weiss(50, 10); // 9-mm-Band: 50 Pins
        let e = p.drucken(&falsch, &Druckwerte { kopien: 1, rand_mm: 2.5, schnittmarken: false, letztes_ausgeben: true }, &mut |_, _| {});
        assert!(e.unwrap_err().contains("12-mm-Band"));
    }
}
