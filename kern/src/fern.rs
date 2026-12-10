//! Fernverbindung: Bytes zum Drucker über Nachrichten statt über das eigene Bluetooth, etwa über die
//! Bluetooth-Durchreiche eines Myzel-Displays (ioBroker). Wer die Nachrichten trägt, steht außerhalb:
//! [`Fern`] gibt [`Ausgang`] heraus und bekommt [`Eingang`] zurück; nach innen ist es eine gewöhnliche,
//! blockierende [`Verbindung`].
//!
//! Ablauf: `Verbinden` und jedes `Senden` tragen eine Anfragenummer, die Gegenstelle antwortet mit
//! derselben Nummer. Je Verbindung ist höchstens ein Block unterwegs (die Gegenstelle antwortet, sobald
//! sie ihn angenommen hat), ein Block hat höchstens [`HOECHSTENS_JE_BLOCK`] Bytes. Meldungen des Druckers
//! kommen jederzeit als `Empfang`, eine Trennung von außen als `Getrennt`.

use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::transport::Verbindung;

/// Größter Block je Nachricht (die Durchreiche nimmt bis 4 KB je Nachricht)
pub const HOECHSTENS_JE_BLOCK: usize = 4096;

/// So lange darf die Annahme eines Blocks dauern
pub const FRIST_SENDEN: Duration = Duration::from_secs(20);

/// Nachricht an die Gegenstelle
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ausgang {
    Verbinden { anfrage: u64 },
    Senden { anfrage: u64, daten: Vec<u8> },
    Trennen,
}

/// Nachricht von der Gegenstelle
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Eingang {
    /// Antwort auf `Verbinden` oder `Senden`: Ok oder Fehlertext
    Antwort { anfrage: u64, ergebnis: Result<(), String> },
    /// Daten vom Drucker
    Empfang(Vec<u8>),
    /// Verbindung von außen getrennt, mit Grund
    Getrennt(String),
}

/// Verbindung zum Drucker über eine Gegenstelle
pub struct Fern {
    raus: Box<dyn Fn(Ausgang) + Send>,
    rein: Receiver<Eingang>,
    /// schon empfangen, noch nicht gelesen
    vorrat: Vec<u8>,
    naechste: u64,
    getrennt: Option<String>,
    frist_senden: Duration,
}

fn getrennt_fehler(grund: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, format!("Fernverbindung getrennt: {grund}"))
}

impl Fern {
    /// Verbindung über die Gegenstelle aufbauen; wartet höchstens `frist` auf ihre Antwort.
    pub fn verbinden(raus: Box<dyn Fn(Ausgang) + Send>, rein: Receiver<Eingang>, frist: Duration) -> io::Result<Fern> {
        let mut f = Fern { raus, rein, vorrat: Vec::new(), naechste: 1, getrennt: None, frist_senden: FRIST_SENDEN };
        let a = f.anfrage();
        (f.raus)(Ausgang::Verbinden { anfrage: a });
        f.antwort_abwarten(a, frist)?;
        Ok(f)
    }

    /// Frist für die Annahme eines Blocks ändern (Vorgabe [`FRIST_SENDEN`])
    pub fn mit_frist_senden(mut self, frist: Duration) -> Self {
        self.frist_senden = frist;
        self
    }

    fn anfrage(&mut self) -> u64 {
        let a = self.naechste;
        self.naechste += 1;
        a
    }

    fn antwort_abwarten(&mut self, anfrage: u64, frist: Duration) -> io::Result<()> {
        let ende = Instant::now() + frist;
        loop {
            let rest = ende.saturating_duration_since(Instant::now());
            if rest.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "Gegenstelle antwortet nicht"));
            }
            match self.rein.recv_timeout(rest) {
                Ok(Eingang::Antwort { anfrage: a, ergebnis }) if a == anfrage => {
                    return ergebnis.map_err(io::Error::other);
                }
                // Antwort auf eine frühere, schon aufgegebene Anfrage
                Ok(Eingang::Antwort { .. }) => {}
                Ok(Eingang::Empfang(d)) => self.vorrat.extend(d),
                Ok(Eingang::Getrennt(g)) => {
                    let e = getrennt_fehler(&g);
                    self.getrennt = Some(g);
                    return Err(e);
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "Gegenstelle antwortet nicht"));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.getrennt = Some("Gegenstelle beendet".into());
                    return Err(getrennt_fehler("Gegenstelle beendet"));
                }
            }
        }
    }

    /// Alles, was ohne Warten schon da ist, in den Vorrat holen
    fn nachholen(&mut self) {
        while let Ok(e) = self.rein.try_recv() {
            match e {
                Eingang::Empfang(d) => self.vorrat.extend(d),
                Eingang::Getrennt(g) => self.getrennt = Some(g),
                Eingang::Antwort { .. } => {}
            }
        }
    }
}

impl Verbindung for Fern {
    fn senden(&mut self, daten: &[u8]) -> io::Result<()> {
        if let Some(g) = &self.getrennt {
            return Err(getrennt_fehler(g));
        }
        for stueck in daten.chunks(HOECHSTENS_JE_BLOCK) {
            let a = self.anfrage();
            (self.raus)(Ausgang::Senden { anfrage: a, daten: stueck.to_vec() });
            self.antwort_abwarten(a, self.frist_senden)?;
        }
        Ok(())
    }

    fn lesen(&mut self, warten: Duration) -> io::Result<Vec<u8>> {
        self.nachholen();
        if self.vorrat.is_empty() {
            if let Some(g) = &self.getrennt {
                return Err(getrennt_fehler(g));
            }
            let ende = Instant::now() + warten;
            loop {
                let rest = ende.saturating_duration_since(Instant::now());
                match self.rein.recv_timeout(rest) {
                    Ok(Eingang::Empfang(d)) => {
                        self.vorrat.extend(d);
                        break;
                    }
                    Ok(Eingang::Getrennt(g)) => {
                        let e = getrennt_fehler(&g);
                        self.getrennt = Some(g);
                        return Err(e);
                    }
                    Ok(Eingang::Antwort { .. }) => {
                        if rest.is_zero() {
                            return Ok(Vec::new());
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => return Ok(Vec::new()),
                    Err(RecvTimeoutError::Disconnected) => {
                        self.getrennt = Some("Gegenstelle beendet".into());
                        return Err(getrennt_fehler("Gegenstelle beendet"));
                    }
                }
            }
            self.nachholen();
        }
        Ok(std::mem::take(&mut self.vorrat))
    }
}

impl Drop for Fern {
    fn drop(&mut self) {
        if self.getrennt.is_none() {
            (self.raus)(Ausgang::Trennen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Arc, Mutex};

    /// Gegenstelle zum Nachbauen: merkt sich alles Ausgehende
    fn gegenstelle() -> (Box<dyn Fn(Ausgang) + Send>, Arc<Mutex<Vec<Ausgang>>>) {
        let liste = Arc::new(Mutex::new(Vec::new()));
        let l = liste.clone();
        (Box::new(move |a| l.lock().unwrap().push(a)), liste)
    }

    fn ok(tx: &Sender<Eingang>, anfrage: u64) {
        tx.send(Eingang::Antwort { anfrage, ergebnis: Ok(()) }).unwrap();
    }

    #[test]
    fn verbinden_senden_in_bloecken_lesen_trennen() {
        let (raus, liste) = gegenstelle();
        let (tx, rx) = mpsc::channel();
        // Antworten vorab: Verbinden (1), dazwischen eine Meldung des Druckers, dann drei Blöcke (2–4)
        ok(&tx, 1);
        tx.send(Eingang::Empfang(vec![0xDD, 0x00])).unwrap();
        ok(&tx, 2);
        ok(&tx, 3);
        ok(&tx, 4);
        let mut f = Fern::verbinden(raus, rx, Duration::from_secs(1)).unwrap();
        let daten = vec![7u8; 2 * HOECHSTENS_JE_BLOCK + 10];
        f.senden(&daten).unwrap();
        tx.send(Eingang::Empfang(vec![0x01, 0xDD])).unwrap();
        assert_eq!(f.lesen(Duration::from_millis(50)).unwrap(), vec![0xDD, 0x00, 0x01, 0xDD]);
        assert_eq!(f.lesen(Duration::from_millis(20)).unwrap(), Vec::<u8>::new());
        drop(f);
        let l = liste.lock().unwrap();
        assert_eq!(l[0], Ausgang::Verbinden { anfrage: 1 });
        let bloecke: Vec<usize> = l
            .iter()
            .filter_map(|a| match a {
                Ausgang::Senden { daten, .. } => Some(daten.len()),
                _ => None,
            })
            .collect();
        assert_eq!(bloecke, vec![HOECHSTENS_JE_BLOCK, HOECHSTENS_JE_BLOCK, 10]);
        assert_eq!(l.last(), Some(&Ausgang::Trennen));
    }

    #[test]
    fn fehler_frist_und_trennung() {
        // Ablehnung beim Verbinden mit Grund
        let (raus, _) = gegenstelle();
        let (tx, rx) = mpsc::channel();
        tx.send(Eingang::Antwort { anfrage: 1, ergebnis: Err("Gerät nicht kürzlich gefunden".into()) }).unwrap();
        let e = Fern::verbinden(raus, rx, Duration::from_secs(1)).err().unwrap();
        assert!(e.to_string().contains("nicht kürzlich gefunden"));

        // keine Antwort: Frist
        let (raus, _) = gegenstelle();
        let (_tx, rx) = mpsc::channel::<Eingang>();
        let e = Fern::verbinden(raus, rx, Duration::from_millis(30)).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);

        // Trennung von außen: erst den Vorrat lesen, dann Fehler; kein Trennen zurück
        let (raus, liste) = gegenstelle();
        let (tx, rx) = mpsc::channel();
        ok(&tx, 1);
        let mut f = Fern::verbinden(raus, rx, Duration::from_secs(1)).unwrap().mit_frist_senden(Duration::from_millis(30));
        tx.send(Eingang::Empfang(vec![1, 2])).unwrap();
        tx.send(Eingang::Getrennt("Leerlauf".into())).unwrap();
        assert_eq!(f.lesen(Duration::from_millis(50)).unwrap(), vec![1, 2]);
        assert_eq!(f.lesen(Duration::from_millis(50)).unwrap_err().kind(), io::ErrorKind::NotConnected);
        assert_eq!(f.senden(&[1]).unwrap_err().kind(), io::ErrorKind::NotConnected);
        drop(f);
        assert!(!liste.lock().unwrap().contains(&Ausgang::Trennen));

        // Block wird nicht angenommen: Frist beim Senden
        let (raus, _) = gegenstelle();
        let (tx, rx) = mpsc::channel();
        ok(&tx, 1);
        let mut f = Fern::verbinden(raus, rx, Duration::from_secs(1)).unwrap().mit_frist_senden(Duration::from_millis(30));
        assert_eq!(f.senden(&[1, 2, 3]).unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
