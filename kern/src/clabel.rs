//! Steuerprotokoll des Clabel S1 (ChiTeng) neben TSPL.
//!
//! Gedruckt wird mit TSPL ([`crate::tspl`]). Für Zustand und Einstellungen spricht die
//! Hersteller-App „Clabel trade“ daneben ein eigenes Binärprotokoll, das hier aus zwei
//! Bluetooth-Mitschnitten am 05.12.2026 nachgebaut ist (gilt über BLE und über SPP gleich):
//!
//! `DD 00 Gruppe Befehl Länge(2 Byte, big endian) Daten… CRC DD`
//!
//! - CRC-8 mit Polynom 0x07, Startwert 0, über alles zwischen dem ersten `DD` und der Prüfsumme.
//!   Der Drucker prüft sie nicht, schickt aber selbst korrekte.
//! - Die Antwort trägt den Befehl mit gesetztem höchsten Bit (`04` → `84`).
//! - Ohne Daten wird gelesen, mit einem Byte geschrieben; die Antwort nennt den neuen Wert.
//!
//! | Gruppe/Befehl | Bedeutung |
//! |---|---|
//! | `01/01` | Zustand (Bits, siehe [`Status`]); kommt als `01/81` auch ungefragt bei jeder Änderung |
//! | `02/01` | Firmware-Stand, Text in 48 Byte („S1-CORE-99-Jun 26 2026 16:41:00“) |
//! | `05/04` | Geräteinfo: Firmware (16 Byte), Bluetooth-Name (16 Byte), Rest unbekannt |
//! | `05/06` | Akku in Prozent |
//! | `05/07` | Speicherdruck (1 an, 0 aus) |
//! | `05/11` | Papierart (0 Lücke, 2 schwarze Marke) |
//! | `05/12` | Abschaltzeit in Minuten (5, 10, 15, 30) |
//!
//! Druckdichte und Versätze stellt die App nicht im Drucker ein, sie schickt sie mit jedem
//! TSPL-Auftrag (`DENSITY`, `OFFSET` …). Ein „fertig gedruckt“ meldet der S1 nicht.

use std::time::{Duration, Instant};

use crate::transport::Verbindung;

pub const RAHMEN: u8 = 0xDD;

/// Abschaltzeiten, die die Hersteller-App anbietet (Minuten)
pub const ABSCHALTZEITEN: [u8; 4] = [5, 10, 15, 30];

/// CRC-8, Polynom 0x07, Startwert 0
pub fn crc8(daten: &[u8]) -> u8 {
    let mut c = 0u8;
    for &b in daten {
        c ^= b;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { (c << 1) ^ 0x07 } else { c << 1 };
        }
    }
    c
}

/// Rahmen für Gruppe/Befehl mit Daten
pub fn rahmen(gruppe: u8, befehl: u8, daten: &[u8]) -> Vec<u8> {
    let n = daten.len() as u16;
    let mut r = vec![RAHMEN, 0x00, gruppe, befehl, (n >> 8) as u8, n as u8];
    r.extend_from_slice(daten);
    r.push(crc8(&r[1..]));
    r.push(RAHMEN);
    r
}

/// Ein empfangener Rahmen
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Antwort {
    pub gruppe: u8,
    pub befehl: u8,
    pub daten: Vec<u8>,
}

/// Sucht Rahmen in einem Bytestrom; Unverständliches dazwischen wird übersprungen.
#[derive(Default)]
pub struct Leser {
    puffer: Vec<u8>,
}

impl Leser {
    pub fn fuettern(&mut self, daten: &[u8]) {
        self.puffer.extend_from_slice(daten);
    }

    pub fn naechster(&mut self) -> Option<Antwort> {
        loop {
            let start = self.puffer.windows(2).position(|w| w == [RAHMEN, 0x00])?;
            self.puffer.drain(..start);
            if self.puffer.len() < 6 {
                return None;
            }
            let n = (self.puffer[4] as usize) << 8 | self.puffer[5] as usize;
            let ende = 6 + n + 2;
            if n > 1024 {
                self.puffer.drain(..1);
                continue;
            }
            if self.puffer.len() < ende {
                return None;
            }
            if self.puffer[ende - 1] != RAHMEN {
                self.puffer.drain(..1);
                continue;
            }
            let r: Vec<u8> = self.puffer.drain(..ende).collect();
            return Some(Antwort { gruppe: r[2], befehl: r[3], daten: r[6..6 + n].to_vec() });
        }
    }
}

/// Zustandsbits aus `01/81` (am Gerät bestimmt: Deckel auf/zu, Rolle heraus/hinein)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status(pub u8);

impl Status {
    pub fn deckel_offen(self) -> bool {
        self.0 & 0x01 != 0
    }

    pub fn kein_papier(self) -> bool {
        self.0 & 0x04 != 0
    }

    /// Nach dem Schließen des Deckels schiebt der Drucker bis zum nächsten Etikettanfang vor
    pub fn sucht(self) -> bool {
        self.0 & 0x20 != 0
    }

    pub fn bereit(self) -> bool {
        self.0 & !0x20 == 0
    }

    /// Meldungen in Worten (unbekannte Bits als Zahl)
    pub fn meldungen(self) -> Vec<String> {
        let mut m = Vec::new();
        if self.deckel_offen() {
            m.push("Deckel offen".to_string());
        }
        if self.kein_papier() {
            m.push("kein Papier".to_string());
        }
        if self.sucht() {
            m.push("sucht den Etikettanfang".to_string());
        }
        let rest = self.0 & !(0x01 | 0x04 | 0x20);
        if rest != 0 {
            m.push(format!("Zustand 0x{rest:02X}"));
        }
        m
    }
}

/// Papierart, wie der Drucker sie in `05/11` führt
pub fn papierart_name(wert: u8) -> String {
    match wert {
        0 => "Lücke".into(),
        2 => "schwarze Marke".into(),
        w => format!("Art {w}"),
    }
}

/// Wert für `05/11` zur Etikettenart in needalabel
pub fn papierart_wert(art: crate::profil::Etikettenart) -> u8 {
    if art == crate::profil::Etikettenart::SchwarzeMarke { 2 } else { 0 }
}

/// Text aus einem NUL-aufgefüllten Feld
fn text(feld: &[u8]) -> Option<String> {
    let ende = feld.iter().position(|&b| b == 0).unwrap_or(feld.len());
    let t = String::from_utf8_lossy(&feld[..ende]).trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// Was der Drucker über sich sagt
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Geraeteinfo {
    /// „V1.2-20260626“
    pub firmware: Option<String>,
    /// „S1-1A2B“
    pub bluetooth_name: Option<String>,
    /// „S1-CORE-99-Jun 26 2026 16:41:00“
    pub kern: Option<String>,
}

/// Verbindung zum S1: Abfragen über das Steuerprotokoll, Druck als roher TSPL-Auftrag.
pub struct ClabelS1 {
    v: Box<dyn Verbindung>,
    leser: Leser,
    /// Letzter bekannter Zustand (gefragt oder ungefragt gemeldet)
    pub status: Option<Status>,
    pub info: Option<Geraeteinfo>,
    /// Zuletzt gelesene bzw. gesetzte Abschaltzeit in Minuten
    pub abschaltzeit: Option<u8>,
}

const WARTEN: Duration = Duration::from_millis(1500);
/// So lange darf der Drucker nach einem Auftrag mit der Bestätigung brauchen (er packt aus und druckt schon)
const BESTAETIGEN: Duration = Duration::from_secs(15);

impl ClabelS1 {
    pub fn neu(v: Box<dyn Verbindung>) -> Self {
        ClabelS1 { v, leser: Leser::default(), status: None, info: None, abschaltzeit: None }
    }

    /// Ungefragte Zustandsmeldungen merken
    fn merken(&mut self, a: &Antwort) {
        if (a.gruppe, a.befehl) == (0x01, 0x81) {
            if let Some(&s) = a.daten.first() {
                self.status = Some(Status(s));
            }
        }
    }

    /// Befehl senden und die passende Antwort abwarten (Daten der Antwort)
    pub fn fragen(&mut self, gruppe: u8, befehl: u8, daten: &[u8]) -> Result<Vec<u8>, String> {
        self.fragen_warten(gruppe, befehl, daten, WARTEN)
    }

    fn fragen_warten(&mut self, gruppe: u8, befehl: u8, daten: &[u8], warten: Duration) -> Result<Vec<u8>, String> {
        self.v.senden(&rahmen(gruppe, befehl, daten)).map_err(|e| format!("Senden an den Drucker: {e}"))?;
        let ende = Instant::now() + warten;
        loop {
            while let Some(a) = self.leser.naechster() {
                self.merken(&a);
                if a.gruppe == gruppe && a.befehl == befehl | 0x80 {
                    return Ok(a.daten);
                }
            }
            let jetzt = Instant::now();
            if jetzt >= ende {
                return Err(format!("keine Antwort auf {gruppe:02X}/{befehl:02X}"));
            }
            let d = self.v.lesen((ende - jetzt).min(Duration::from_millis(200))).map_err(|e| format!("Lesen vom Drucker: {e}"))?;
            self.leser.fuettern(&d);
        }
    }

    fn byte(&mut self, gruppe: u8, befehl: u8) -> Result<u8, String> {
        self.fragen(gruppe, befehl, &[])?.first().copied().ok_or_else(|| format!("leere Antwort auf {gruppe:02X}/{befehl:02X}"))
    }

    pub fn status_abfragen(&mut self) -> Result<Status, String> {
        let s = Status(self.byte(0x01, 0x01)?);
        self.status = Some(s);
        Ok(s)
    }

    pub fn akku(&mut self) -> Result<u8, String> {
        self.byte(0x05, 0x06)
    }

    pub fn papierart(&mut self) -> Result<u8, String> {
        self.byte(0x05, 0x11)
    }

    /// Papierart im Drucker umstellen (bleibt gespeichert); liefert den neuen Wert
    pub fn papierart_setzen(&mut self, wert: u8) -> Result<u8, String> {
        self.fragen(0x05, 0x11, &[wert])?.first().copied().ok_or_else(|| "leere Antwort auf 05/11".to_string())
    }

    pub fn abschaltzeit_min(&mut self) -> Result<u8, String> {
        let m = self.byte(0x05, 0x12)?;
        self.abschaltzeit = Some(m);
        Ok(m)
    }

    /// Abschaltzeit im Drucker setzen (bleibt gespeichert); liefert den neuen Wert
    pub fn abschaltzeit_setzen(&mut self, minuten: u8) -> Result<u8, String> {
        let m = self.fragen(0x05, 0x12, &[minuten])?.first().copied().ok_or_else(|| "leere Antwort auf 05/12".to_string())?;
        self.abschaltzeit = Some(m);
        if m != minuten {
            return Err(format!("Drucker hat {m} statt {minuten} min übernommen"));
        }
        Ok(m)
    }

    pub fn speicherdruck(&mut self) -> Result<bool, String> {
        Ok(self.byte(0x05, 0x07)? != 0)
    }

    /// Firmware, Bluetooth-Name und Firmware-Stand (einmal je Verbindung)
    pub fn info_abfragen(&mut self) -> Result<Geraeteinfo, String> {
        let d = self.fragen(0x05, 0x04, &[])?;
        let mut i = Geraeteinfo {
            firmware: d.get(..16).and_then(text),
            bluetooth_name: d.get(16..32).and_then(text),
            kern: None,
        };
        i.kern = self.fragen(0x02, 0x01, &[]).ok().and_then(|d| text(&d));
        self.info = Some(i.clone());
        Ok(i)
    }

    /// TSPL-Auftrag roh senden (in Stücken, `melden(gesendet, gesamt)`) und warten, bis der Drucker ihn
    /// ganz hat. Vorher wird geprüft, ob Deckel zu und Papier drin ist.
    pub fn drucken(&mut self, auftrag: &[u8], melden: &mut dyn FnMut(usize, usize)) -> Result<(), String> {
        let s = self.status_abfragen()?;
        if !s.bereit() {
            return Err(format!("Drucker nicht bereit: {}", s.meldungen().join(", ")));
        }
        let mut gesendet = 0;
        for teil in auftrag.chunks(2048) {
            self.v.senden(teil).map_err(|e| format!("Senden an den Drucker: {e}"))?;
            gesendet += teil.len();
            melden(gesendet, auftrag.len());
        }
        self.v.ausstehend_abwarten(Duration::from_secs(30)).map_err(|e| format!("Senden an den Drucker: {e}"))?;
        // Über Bluetooth LE heißt „gesendet“ nur: beim Funkstapel abgegeben (etwa in der Durchreiche eines
        // Displays). Der S1 nimmt ohne Antwort an und bremst per Flusskontrolle, solange er auspackt; wer dann
        // trennt, verliert das Ende samt PRINT (Foto über das Tab5, 10. 12. 2026). Eine Statusabfrage
        // beantwortet er erst, wenn alles davor bei ihm angekommen ist. Bleibt die Antwort aus, war genug Zeit.
        match self.fragen_warten(0x01, 0x01, &[], BESTAETIGEN) {
            Ok(d) => {
                if let Some(b) = d.first() {
                    self.status = Some(Status(*b));
                }
                Ok(())
            }
            Err(e) if e.starts_with("keine Antwort") => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Mitgeschnittene Rahmen: Anfragen der App und Antworten des Druckers
    #[test]
    fn rahmen_wie_im_mitschnitt() {
        let hex = |r: &[u8]| r.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(&rahmen(0x05, 0x04, &[])), "dd0005040000e5dd");
        assert_eq!(hex(&rahmen(0x02, 0x01, &[])), "dd000201000047dd");
        assert_eq!(hex(&rahmen(0x05, 0x06, &[])), "dd000506000033dd");
        assert_eq!(hex(&rahmen(0x05, 0x12, &[0x1e])), "dd00051200011ee9dd");
        assert_eq!(hex(&rahmen(0x05, 0x11, &[0x02])), "dd00051100010287dd");
        // Antworten des Druckers
        assert_eq!(hex(&rahmen(0x01, 0x81, &[0x05])), "dd0001810001054bdd");
        assert_eq!(hex(&rahmen(0x05, 0x86, &[0x50])), "dd0005860001500add");
    }

    #[test]
    fn leser_findet_rahmen_in_stuecken_und_ueberspringt_muell() {
        let mut l = Leser::default();
        let mut strom = b"xx\xdd".to_vec();
        strom.extend(rahmen(0x05, 0x86, &[100]));
        strom.extend(rahmen(0x01, 0x81, &[0x20]));
        let (a, b) = strom.split_at(9);
        l.fuettern(a);
        assert_eq!(l.naechster(), None);
        l.fuettern(b);
        assert_eq!(l.naechster(), Some(Antwort { gruppe: 5, befehl: 0x86, daten: vec![100] }));
        assert_eq!(l.naechster(), Some(Antwort { gruppe: 1, befehl: 0x81, daten: vec![0x20] }));
        assert_eq!(l.naechster(), None);
    }

    #[test]
    fn statusbits() {
        assert!(Status(0).bereit() && Status(0x20).bereit());
        assert_eq!(Status(0x05).meldungen(), ["Deckel offen", "kein Papier"]);
        assert_eq!(Status(0x04).meldungen(), ["kein Papier"]);
        assert!(!Status(0x01).bereit());
    }

    /// Nachgebauter S1: beantwortet das Steuerprotokoll, sammelt alles andere (TSPL)
    pub(crate) struct TestS1 {
        pub zustand: Arc<Mutex<u8>>,
        pub tspl: Arc<Mutex<Vec<u8>>>,
        pub weg: Arc<std::sync::atomic::AtomicBool>,
        pub papierart: Arc<Mutex<u8>>,
        pub abschaltzeit: Arc<Mutex<u8>>,
        /// Gruppe und Befehl jeder Anfrage im Steuerprotokoll, der Reihe nach
        pub anfragen: Arc<Mutex<Vec<(u8, u8)>>>,
        aus: Vec<u8>,
        ein: Leser,
    }

    impl TestS1 {
        pub(crate) fn neu() -> Self {
            TestS1 {
                zustand: Default::default(),
                tspl: Default::default(),
                weg: Default::default(),
                papierart: Default::default(),
                abschaltzeit: Arc::new(Mutex::new(30)),
                anfragen: Default::default(),
                aus: Vec::new(),
                ein: Leser::default(),
            }
        }
    }

    impl Verbindung for TestS1 {
        fn senden(&mut self, daten: &[u8]) -> std::io::Result<()> {
            if daten.starts_with(&[RAHMEN, 0x00]) {
                self.ein.fuettern(daten);
                while let Some(a) = self.ein.naechster() {
                    self.anfragen.lock().unwrap().push((a.gruppe, a.befehl));
                    let antwort: Vec<u8> = match (a.gruppe, a.befehl) {
                        (0x01, 0x01) => vec![*self.zustand.lock().unwrap()],
                        (0x02, 0x01) => b"S1-CORE-99-Jun 26 2026 16:41:00".iter().copied().chain([0; 17]).collect(),
                        (0x05, 0x04) => {
                            let mut d = b"V1.2-20260626".to_vec();
                            d.resize(16, 0);
                            d.extend(b"S1-1A2B");
                            d.resize(48, 0);
                            d
                        }
                        (0x05, 0x06) => vec![80],
                        (0x05, 0x07) => vec![1],
                        (0x05, 0x11) => {
                            if let Some(&w) = a.daten.first() {
                                *self.papierart.lock().unwrap() = w;
                            }
                            vec![*self.papierart.lock().unwrap()]
                        }
                        (0x05, 0x12) => {
                            if let Some(&w) = a.daten.first() {
                                *self.abschaltzeit.lock().unwrap() = w;
                            }
                            vec![*self.abschaltzeit.lock().unwrap()]
                        }
                        _ => continue,
                    };
                    self.aus.extend(rahmen(a.gruppe, a.befehl | 0x80, &antwort));
                }
            } else {
                self.tspl.lock().unwrap().extend_from_slice(daten);
            }
            Ok(())
        }

        fn lesen(&mut self, _warten: Duration) -> std::io::Result<Vec<u8>> {
            if self.weg.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "Drucker hat die Verbindung beendet"));
            }
            Ok(std::mem::take(&mut self.aus))
        }
    }

    #[test]
    fn abfragen_und_drucken() {
        let t = TestS1::neu();
        let (zustand, tspl, anfragen) = (t.zustand.clone(), t.tspl.clone(), t.anfragen.clone());
        let mut s = ClabelS1::neu(Box::new(t));
        let i = s.info_abfragen().unwrap();
        assert_eq!(i.firmware.as_deref(), Some("V1.2-20260626"));
        assert_eq!(i.bluetooth_name.as_deref(), Some("S1-1A2B"));
        assert_eq!(i.kern.as_deref(), Some("S1-CORE-99-Jun 26 2026 16:41:00"));
        assert_eq!(s.akku(), Ok(80));
        assert_eq!(s.abschaltzeit_min(), Ok(30));
        assert_eq!(papierart_name(s.papierart().unwrap()), "Lücke");
        assert_eq!(s.speicherdruck(), Ok(true));
        assert_eq!(s.abschaltzeit_setzen(15), Ok(15));
        assert_eq!((s.abschaltzeit_min(), s.abschaltzeit), (Ok(15), Some(15)));

        let auftrag = b"SIZE 50 mm,30 mm\r\nPRINT 1,1\r\n";
        let mut zuletzt = 0;
        anfragen.lock().unwrap().clear();
        s.drucken(auftrag, &mut |g, _| zuletzt = g).unwrap();
        assert_eq!(&tspl.lock().unwrap()[..], auftrag);
        assert_eq!(zuletzt, auftrag.len());
        // Status vorher (bereit?) und nachher als Empfangsbestätigung: erst dann darf getrennt werden
        assert_eq!(*anfragen.lock().unwrap(), [(0x01, 0x01), (0x01, 0x01)]);

        *zustand.lock().unwrap() = 0x01;
        let e = s.drucken(b"PRINT 1,1\r\n", &mut |_, _| {}).unwrap_err();
        assert_eq!(e, "Drucker nicht bereit: Deckel offen");
    }
}
