//! Druckablauf über eine Verbindung mit dem Phomemo-Rahmenprotokoll:
//! Status prüfen (Papier, Deckel) → Rahmen einzeln senden und auf Quittung warten →
//! auf `SSSGETPRINTING:DONE` warten.

use std::fmt;
use std::time::{Duration, Instant};

use crate::phomemo::{in_rahmen, rahmen, QUITTUNG};
use crate::transport::Verbindung;

#[derive(Debug)]
pub enum Fehler {
    Verbindung(std::io::Error),
    /// Papier fehlt oder Deckel offen (Antwort des Druckers)
    NichtBereit(String),
    KeineQuittung { rahmen: usize, gesamt: usize },
    Auftrag(String),
}

impl fmt::Display for Fehler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fehler::Verbindung(e) => write!(f, "Verbindung zum Drucker: {e}"),
            Fehler::NichtBereit(s) => write!(f, "Drucker nicht bereit (Papier oder Deckel): {s}"),
            Fehler::KeineQuittung { rahmen, gesamt } => {
                write!(f, "Drucker hat Rahmen {rahmen} von {gesamt} nicht bestätigt")
            }
            Fehler::Auftrag(s) => write!(f, "Druckauftrag: {s}"),
        }
    }
}

impl std::error::Error for Fehler {}

impl From<std::io::Error> for Fehler {
    fn from(e: std::io::Error) -> Self {
        Fehler::Verbindung(e)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fortschritt {
    Status(String),
    Rahmen { gesendet: usize, gesamt: usize },
    Druckt,
    Fertig,
    /// Daten sind angekommen, aber kein „DONE“ innerhalb der Wartezeit
    OhneRueckmeldung,
}

/// Liest, bis `fertig` den gesammelten Puffer akzeptiert oder `dauer` abläuft.
fn lesen_bis(
    v: &mut dyn Verbindung,
    dauer: Duration,
    mut fertig: impl FnMut(&[u8]) -> bool,
) -> Result<Vec<u8>, Fehler> {
    let ende = Instant::now() + dauer;
    let mut puffer = Vec::new();
    while !fertig(&puffer) {
        let jetzt = Instant::now();
        if jetzt >= ende {
            break;
        }
        puffer.extend(v.lesen((ende - jetzt).min(Duration::from_millis(200)))?);
    }
    Ok(puffer)
}

fn enthaelt(heu: &[u8], nadel: &[u8]) -> bool {
    heu.windows(nadel.len()).any(|w| w == nadel)
}

/// Antworttext ohne Quittungen, Zeilen mit „ | “ verbunden.
pub fn als_text(antwort: &[u8]) -> String {
    let mut ohne = Vec::with_capacity(antwort.len());
    let mut i = 0;
    while i < antwort.len() {
        if antwort[i..].starts_with(QUITTUNG) {
            i += QUITTUNG.len();
        } else {
            ohne.push(antwort[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&ohne).trim().replace("\r\n", " | ")
}

/// Statusabfragen senden (jede in eigenem Rahmen) und die Antworten als Text liefern.
pub fn abfragen(v: &mut dyn Verbindung, befehle: &[&str]) -> Result<Vec<(String, String)>, Fehler> {
    let mut aus = Vec::new();
    for b in befehle {
        v.senden(&rahmen(format!("{b}\r\n").as_bytes()))?;
        let antwort = lesen_bis(v, Duration::from_millis(1500), |p| {
            let t = als_text(p);
            enthaelt(p, QUITTUNG) && (t.contains(':') || t.contains("error"))
        })?;
        aus.push((b.to_string(), als_text(&antwort)));
    }
    Ok(aus)
}

/// Auftrag drucken. `melden` bekommt den Fortschritt (für Statuszeile und Balken).
pub fn drucken(
    v: &mut dyn Verbindung,
    auftrag: &[u8],
    mut melden: impl FnMut(Fortschritt),
) -> Result<(), Fehler> {
    // 1. Bereit?
    v.senden(&rahmen(b"SSSGETPAPER\r\nSSSGETCAP\r\n"))?;
    let st = lesen_bis(v, Duration::from_secs(3), |p| {
        enthaelt(p, b"SSSGETCAP:") && p.ends_with(b"\r\n")
    })?;
    let text = als_text(&st);
    melden(Fortschritt::Status(text.clone()));
    if !enthaelt(&st, b"PAPER:YES") || !enthaelt(&st, b"CAP:CLOSE") {
        return Err(Fehler::NichtBereit(if text.is_empty() { "keine Antwort".into() } else { text }));
    }

    // 2. Rahmen mit Quittung
    let alle = in_rahmen(auftrag);
    let gesamt = alle.len();
    let mut rest = Vec::new();
    for (n, r) in alle.iter().enumerate() {
        v.senden(r)?;
        let ende = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(i) = rest.windows(QUITTUNG.len()).position(|w| w == QUITTUNG) {
                rest.drain(..i + QUITTUNG.len());
                break;
            }
            let jetzt = Instant::now();
            if jetzt >= ende {
                return Err(Fehler::KeineQuittung { rahmen: n + 1, gesamt });
            }
            rest.extend(v.lesen((ende - jetzt).min(Duration::from_millis(200)))?);
        }
        if (n + 1) % 8 == 0 || n + 1 == gesamt {
            melden(Fortschritt::Rahmen { gesendet: n + 1, gesamt });
        }
    }

    // 3. Druckmeldung abwarten
    melden(Fortschritt::Druckt);
    let mut meldung = rest;
    let ende = Instant::now() + Duration::from_secs(30);
    while !enthaelt(&meldung, b"PRINTING:DONE") {
        let jetzt = Instant::now();
        if jetzt >= ende {
            melden(Fortschritt::OhneRueckmeldung);
            return Ok(());
        }
        meldung.extend(v.lesen((ende - jetzt).min(Duration::from_millis(300)))?);
    }
    melden(Fortschritt::Fertig);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phomemo::entpacken;
    use std::collections::VecDeque;

    /// Nachgebauter Drucker: quittiert jeden Rahmen, antwortet auf Statusabfragen.
    struct Attrappe {
        ausgang: VecDeque<u8>,
        empfangen: Vec<u8>,
        rahmen: usize,
    }

    impl Verbindung for Attrappe {
        fn senden(&mut self, daten: &[u8]) -> std::io::Result<()> {
            let nutz = entpacken(daten).expect("gültiger Rahmen");
            self.rahmen += 1;
            self.ausgang.extend(QUITTUNG);
            if nutz.starts_with(b"SSSGETPAPER") {
                self.ausgang.extend(b"SSSGETPAPER:YES\r\nSSSGETCAP:CLOSE\r\n");
            } else {
                self.empfangen.extend(&nutz);
                if self.empfangen.ends_with(b"PRINT 1,1\r\n") {
                    self.ausgang.extend(b"SSSGETPRINTING:DOING\r\nSSSGETPRINTING:DONE\r\n");
                }
            }
            Ok(())
        }
        fn lesen(&mut self, _warten: Duration) -> std::io::Result<Vec<u8>> {
            Ok(self.ausgang.drain(..).collect())
        }
    }

    #[test]
    fn ablauf_mit_attrappe() {
        let auftrag: Vec<u8> = (0..2000u32).map(|i| (i % 251) as u8).chain(*b"\r\nPRINT 1,1\r\n").collect();
        let mut a = Attrappe { ausgang: VecDeque::new(), empfangen: Vec::new(), rahmen: 0 };
        let mut meldungen = Vec::new();
        drucken(&mut a, &auftrag, |m| meldungen.push(m)).unwrap();
        assert_eq!(a.empfangen, auftrag);
        assert_eq!(meldungen.last(), Some(&Fortschritt::Fertig));
        assert_eq!(a.rahmen, 1 + auftrag.len().div_ceil(256));
    }
}
