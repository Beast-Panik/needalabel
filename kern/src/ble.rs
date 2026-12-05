//! Bluetooth Low Energy (GATT) für NIIMBOT-Drucker, über btleplug (Linux: BlueZ, Windows: WinRT).
//!
//! Der Drucker hat ein Merkmal für beide Richtungen: Antworten kommen als Benachrichtigungen,
//! Anfragen werden ohne Antwort geschrieben. Koppeln ist nicht nötig (unter Windows sogar
//! schädlich: gekoppelt verbindet und trennt der B1 ständig).
//!
//! btleplug arbeitet asynchron; eine kleine tokio-Laufzeit mit einem Faden trägt die
//! Bluetooth-Verbindung, nach außen ist [`Ble`] eine gewöhnliche, blockierende [`Verbindung`].

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use btleplug::api::{Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures_util::StreamExt;
use tokio::runtime::Runtime;
use uuid::Uuid;

use crate::transport::Verbindung;

/// Dienst und Merkmal der NIIMBOT-Drucker (wie in niimbluelib)
pub const DIENST: Uuid = Uuid::from_u128(0xe7810a71_73ae_499d_8c15_faa9aef0c3f2);
pub const MERKMAL: Uuid = Uuid::from_u128(0xbef8d6c9_9c21_4c9e_b632_bd58c1009f9f);
/// Endung aller genormten Bluetooth-UUIDs (herstellereigene Dienste haben eine andere)
const NORM_ENDUNG: &str = "-0000-1000-8000-00805f9b34fb";
/// Schreibgröße, solange keine größere MTU ausgehandelt ist (23 − 3)
const STANDARD_GROESSE: usize = 20;

fn laufzeit() -> io::Result<&'static Runtime> {
    static L: OnceLock<Result<Runtime, String>> = OnceLock::new();
    L.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("bluetooth-le")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| fehler(format!("Bluetooth-Laufzeit: {e}")))
}

fn fehler(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}

fn bt(e: btleplug::Error) -> io::Error {
    match e {
        btleplug::Error::NotConnected => io::Error::new(io::ErrorKind::NotConnected, "Bluetooth-LE-Verbindung getrennt"),
        btleplug::Error::TimedOut(_) => io::Error::new(io::ErrorKind::TimedOut, "Bluetooth antwortet nicht"),
        andere => fehler(format!("Bluetooth: {andere}")),
    }
}

async fn adapter() -> io::Result<(Manager, Adapter)> {
    let m = Manager::new().await.map_err(|e| fehler(format!("Bluetooth nicht verfügbar: {e}")))?;
    let a = m
        .adapters()
        .await
        .map_err(|e| fehler(format!("Bluetooth nicht verfügbar: {e}")))?
        .into_iter()
        .next()
        .ok_or_else(|| fehler("Kein Bluetooth-Adapter gefunden"))?;
    Ok((m, a))
}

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

async fn niimbot_unter(a: &Adapter) -> Vec<(Peripheral, Gefunden)> {
    let mut r = Vec::new();
    for p in a.peripherals().await.unwrap_or_default() {
        let Ok(Some(e)) = p.properties().await else { continue };
        let name = e.local_name.clone().or(e.advertisement_name.clone()).unwrap_or_default();
        // Der B1 zeigt sich auch über klassisches Bluetooth (mit Geräteklasse, ohne den Dienst):
        // dieser Teil spricht kein GATT und bleibt draußen.
        if e.services.contains(&DIENST) || (ist_b1_name(&name) && e.class.is_none()) {
            r.push((p, Gefunden { adresse: e.address.to_string(), name, signal: e.rssi }));
        }
    }
    r
}

/// NIIMBOT-Drucker in der Nähe suchen: B1 zuerst, dann nach Signalstärke.
pub fn suchen(dauer: Duration) -> io::Result<Vec<Gefunden>> {
    laufzeit()?.block_on(async {
        let (_m, a) = adapter().await?;
        a.start_scan(ScanFilter::default()).await.map_err(|e| fehler(format!("Bluetooth-Suche: {e}")))?;
        tokio::time::sleep(dauer).await;
        let _ = a.stop_scan().await;
        let mut g: Vec<Gefunden> = niimbot_unter(&a).await.into_iter().map(|(_, g)| g).collect();
        g.sort_by_key(|g| (!ist_b1_name(&g.name), -(g.signal.unwrap_or(-999) as i32)));
        Ok(g)
    })
}

/// Gehaltene Verbindung zu einem NIIMBOT-Drucker
pub struct Ble {
    _manager: Manager,
    geraet: Peripheral,
    merkmal: Characteristic,
    eingang: Receiver<Vec<u8>>,
    groesse: usize,
    weiterleitung: tokio::task::JoinHandle<()>,
}

impl Ble {
    /// Drucker mit dieser Adresse suchen (höchstens `suchen` lang) und verbinden.
    pub fn verbinden(adresse: &str, suchen: Duration) -> io::Result<Ble> {
        laufzeit()?.block_on(Self::verbinden_async(adresse.trim().to_uppercase(), suchen))
    }

    async fn verbinden_async(adresse: String, suchen: Duration) -> io::Result<Ble> {
        let (manager, a) = adapter().await?;
        let finden = |a: Adapter, adresse: String| async move {
            a.peripherals().await.unwrap_or_default().into_iter().find(|p| p.address().to_string().eq_ignore_ascii_case(&adresse))
        };
        // Bekannt (z. B. von einer früheren Suche)? Sonst suchen, bis er auftaucht.
        let mut geraet = finden(a.clone(), adresse.clone()).await;
        if geraet.is_none() {
            a.start_scan(ScanFilter::default()).await.map_err(|e| fehler(format!("Bluetooth-Suche: {e}")))?;
            let ende = Instant::now() + suchen;
            while geraet.is_none() && Instant::now() < ende {
                tokio::time::sleep(Duration::from_millis(250)).await;
                geraet = finden(a.clone(), adresse.clone()).await;
            }
            let _ = a.stop_scan().await;
        }
        let geraet = geraet.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{adresse} nicht gefunden – ist der Drucker eingeschaltet, in der Nähe und nicht mit der Handy-App verbunden?"),
            )
        })?;

        if !geraet.is_connected().await.unwrap_or(false) {
            match tokio::time::timeout(Duration::from_secs(20), geraet.connect()).await {
                Ok(r) => r.map_err(|e| fehler(format!("Verbindung zu {adresse} fehlgeschlagen: {e}")))?,
                Err(_) => return Err(io::Error::new(io::ErrorKind::TimedOut, format!("Verbindung zu {adresse}: keine Antwort"))),
            }
        }
        let ergebnis = Self::einrichten(manager, geraet.clone()).await;
        if ergebnis.is_err() {
            let _ = geraet.disconnect().await;
        }
        ergebnis
    }

    async fn einrichten(manager: Manager, geraet: Peripheral) -> io::Result<Ble> {
        geraet.discover_services().await.map_err(bt)?;
        let merkmal = merkmal_finden(&geraet)?;
        let mut strom = geraet.notifications().await.map_err(bt)?;
        geraet.subscribe(&merkmal).await.map_err(bt)?;

        let (tx, eingang) = mpsc::channel();
        let uuid = merkmal.uuid;
        let weiterleitung = tokio::spawn(async move {
            while let Some(n) = strom.next().await {
                if n.uuid == uuid && tx.send(n.value).is_err() {
                    break;
                }
            }
            // Strom zu Ende: Sender fällt weg, `lesen` meldet die Trennung
        });

        // Die ausgehandelte MTU kommt oft einen Moment nach dem Verbinden
        let mut mtu = geraet.mtu() as usize;
        for _ in 0..4 {
            if mtu > STANDARD_GROESSE + 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            let _ = geraet.discover_services().await;
            mtu = geraet.mtu() as usize;
        }
        let groesse = mtu.saturating_sub(3).max(STANDARD_GROESSE);
        Ok(Ble { _manager: manager, geraet, merkmal, eingang, groesse, weiterleitung })
    }

    /// Größte Schreibmenge je Bluetooth-Paket
    pub fn schreibgroesse(&self) -> usize {
        self.groesse
    }
}

/// Das Merkmal des Druckers; sonst wie niimbluelib das erste mit Benachrichtigung und
/// Schreiben ohne Antwort in einem herstellereigenen Dienst.
fn merkmal_finden(geraet: &Peripheral) -> io::Result<Characteristic> {
    let alle = geraet.characteristics();
    if let Some(m) = alle.iter().find(|c| c.uuid == MERKMAL) {
        return Ok(m.clone());
    }
    alle.into_iter()
        .find(|c| {
            !c.service_uuid.to_string().ends_with(NORM_ENDUNG)
                && c.properties.contains(CharPropFlags::NOTIFY)
                && c.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
        })
        .ok_or_else(|| fehler("Keine passende Bluetooth-Schnittstelle gefunden – ist das ein NIIMBOT-Drucker?"))
}

impl Verbindung for Ble {
    fn senden(&mut self, daten: &[u8]) -> io::Result<()> {
        let l = laufzeit()?;
        for stueck in daten.chunks(self.groesse) {
            l.block_on(self.geraet.write(&self.merkmal, stueck, WriteType::WithoutResponse)).map_err(bt)?;
        }
        Ok(())
    }

    fn lesen(&mut self, warten: Duration) -> io::Result<Vec<u8>> {
        let mut daten = match self.eingang.recv_timeout(warten) {
            Ok(d) => d,
            Err(RecvTimeoutError::Timeout) => return Ok(Vec::new()),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::new(io::ErrorKind::NotConnected, "Bluetooth-LE-Verbindung getrennt"))
            }
        };
        while let Ok(mehr) = self.eingang.try_recv() {
            daten.extend(mehr);
        }
        Ok(daten)
    }
}

impl Drop for Ble {
    fn drop(&mut self) {
        self.weiterleitung.abort();
        if let Ok(l) = laufzeit() {
            let g = self.geraet.clone();
            let _ = l.block_on(async move { tokio::time::timeout(Duration::from_secs(3), g.disconnect()).await });
        }
    }
}
