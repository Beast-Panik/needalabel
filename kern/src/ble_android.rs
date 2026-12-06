//! Bluetooth LE unter Android: Die Verbindung baut die App über die Java-Schnittstellen des
//! Systems auf und reicht sie dem Druckerdienst als eigenen Verbinder herein
//! ([`crate::dienst::Druckerdienst::starten_mit`]). Hier stehen nur die Kennungen der
//! NIIMBOT-Drucker, die dafür gebraucht werden; Suchen und Verbinden über btleplug gibt es nicht.

use std::io;
use std::time::Duration;

use uuid::Uuid;

use crate::transport::Verbindung;

/// Dienst und Merkmal der NIIMBOT-Drucker (wie in niimbluelib)
pub const DIENST: Uuid = Uuid::from_u128(0xe7810a71_73ae_499d_8c15_faa9aef0c3f2);
pub const MERKMAL: Uuid = Uuid::from_u128(0xbef8d6c9_9c21_4c9e_b632_bd58c1009f9f);

/// Gefundener NIIMBOT-Drucker
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gefunden {
    pub adresse: String,
    pub name: String,
    pub signal: Option<i16>,
}

/// Der B1 meldet sich als „B1-<Seriennummer>“ (manche Firmware „B1_…“).
pub fn ist_b1_name(name: &str) -> bool {
    name.starts_with("B1-") || name.starts_with("B1_")
}

fn nicht_hier() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "Bluetooth LE läuft unter Android über die App")
}

pub fn suchen(_dauer: Duration) -> io::Result<Vec<Gefunden>> {
    Err(nicht_hier())
}

/// Platzhalter, damit der Standard-Verbinder des Druckerdienstes übersetzt wird
pub struct Ble;

impl Ble {
    pub fn verbinden(_adresse: &str, _suchen: Duration) -> io::Result<Ble> {
        Err(nicht_hier())
    }
}

impl Verbindung for Ble {
    fn senden(&mut self, _daten: &[u8]) -> io::Result<()> {
        Err(nicht_hier())
    }

    fn lesen(&mut self, _warten: Duration) -> io::Result<Vec<u8>> {
        Err(nicht_hier())
    }
}
