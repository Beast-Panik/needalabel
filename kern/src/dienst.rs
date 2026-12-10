//! Druckerdienst: ein eigener Faden hält die Verbindung, überwacht den Zustand und druckt.
//! Die Oberfläche schickt [`Befehl`]e und bekommt [`Meldung`]en über einen Rückruf.
//!
//! - Bluetooth: „Verbinden“ hält die Verbindung offen (D530 Pro: SPP mit Phomemo-Rahmen,
//!   NIIMBOT B1: Bluetooth LE mit NIIMBOT-Protokoll, Brother PT-P300BT: SPP mit
//!   P-touch-Rasterbefehlen, Clabel S1: SPP mit TSPL und dem Steuerprotokoll aus
//!   [`crate::clabel`]) und fragt alle paar Sekunden Papier und Deckel bzw. Band und Fehler ab.
//!   Ohne gehaltene Verbindung wird zum Drucken kurz verbunden.
//! - CUPS, USB direkt, Netzwerk: „Verbinden“ überwacht nur die Erreichbarkeit; jeder Druck
//!   öffnet den Weg neu.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::anschluss::{self, Anschluss, Anschlussart, Versand};
use crate::clabel::{self, ClabelS1};
use crate::drucker::{self, Fehler, Fortschritt};
use crate::etikett::Etikett;
use crate::niimbot::{Abschnitt, Druckwerte, Herzschlag, Niimbot, Rfid};
use crate::profil::{Geraeteprofil, Modell};
use crate::ptouch::{self, Bandinfo, PTouch};
use crate::raster::Bild1Bit;
use crate::transport::Verbindung;

/// Wie oft eine gehaltene bzw. überwachte Verbindung geprüft wird.
pub const TAKT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stufe {
    Getrennt,
    /// Verbindungsaufbau oder Prüfung läuft
    Laeuft,
    Bereit,
    /// Verbunden, aber nicht druckbereit (Papier, Deckel, keine Antwort)
    Warnung,
    Fehler,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Zustand {
    pub stufe: Stufe,
    pub text: String,
    /// Verbindung gehalten (Bluetooth) bzw. Erreichbarkeit überwacht (sonst)
    pub aktiv: bool,
}

pub enum Befehl {
    /// Genau über den Anschluss des Profils verbinden (Bluetooth halten, sonst überwachen)
    Verbinden(Geraeteprofil),
    /// Alle Anschlüsse des Modells durchprobieren, den des Profils zuerst, und den ersten
    /// nehmen, der antwortet; welcher es ist, meldet [`Meldung::Anschluss`]
    Suchen(Geraeteprofil),
    Trennen,
    /// Gerätedaten abfragen (Bluetooth) bzw. Erreichbarkeit sofort prüfen
    Abfragen(Geraeteprofil),
    Drucken { etikett: Etikett, profil: Geraeteprofil, anzahl: u32, titel: String },
    /// Clabel S1: Abschaltzeit im Drucker setzen (über Bluetooth, ohne gehaltene Verbindung kurz)
    AutoAus { profil: Geraeteprofil, minuten: u8 },
    /// Seriendruck: Datensätze nacheinander, eine Verbindung für alle. `abbruch` wird zwischen
    /// zwei Datensätzen geprüft (bei CUPS liegen schon übergebene Aufträge in der Warteschlange).
    Serie { teile: Vec<Serienteil>, profil: Geraeteprofil, titel: String, abbruch: Arc<AtomicBool> },
}

/// Ein Datensatz im Seriendruck
#[derive(Clone, Debug)]
pub struct Serienteil {
    pub etikett: Etikett,
    pub anzahl: u32,
}

/// Was der Druckerdienst über den gehaltenen Drucker weiß (für die Anzeige)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Druckerdaten {
    pub modell: String,
    pub seriennummer: Option<String>,
    pub firmware: Option<String>,
    pub hardware: Option<String>,
    pub akku: Option<u8>,
    pub papier: Option<bool>,
    pub deckel_zu: Option<bool>,
    /// Eingelegte Rolle mit RFID-Chip (NIIMBOT)
    pub rolle: Option<Rfid>,
    /// Eingelegtes Band (Brother P-touch)
    pub band: Option<Bandinfo>,
    /// Fehler, die der Drucker meldet (Brother P-touch: Deckel offen, Batterien schwach …)
    pub meldungen: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Meldung {
    Zustand(Zustand),
    /// Daten des gehaltenen Druckers; `None`, sobald keine Verbindung gehalten wird
    Druckerdaten(Option<Box<Druckerdaten>>),
    Fortschritt { text: String, anteil: f32 },
    /// Ergebnis einer Abfrage, für die Statuszeile
    Info(String),
    /// Die Suche hat diesen Anschluss gefunden (Verbindung gehalten bzw. Drucker bereit)
    Anschluss { modell: Modell, art: Anschlussart },
    /// Clabel S1: Abschaltzeit des Druckers in Minuten (gelesen oder eben gesetzt);
    /// `None`, wenn das Setzen scheiterte und der Wert unbekannt ist
    AutoAus(Option<u8>),
    /// Druck beendet: Ok mit Erfolgsmeldung oder Err mit Fehlertext
    Fertig(Result<String, String>),
}

/// Baut eine Bluetooth-Verbindung auf, je nach Modell SPP oder Bluetooth LE (austauschbar für Tests).
pub type Verbinder = Box<dyn Fn(&Geraeteprofil) -> io::Result<Box<dyn Verbindung>> + Send>;

pub struct Druckerdienst {
    tx: Sender<Befehl>,
}

impl Druckerdienst {
    pub fn starten(melden: impl Fn(Meldung) + Send + 'static) -> Self {
        Self::starten_mit(Box::new(bluetooth_verbinden), melden)
    }

    pub fn starten_mit(verbinder: Verbinder, melden: impl Fn(Meldung) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("druckerdienst".into())
            .spawn(move || Lauf { verbinder, melden, aktiv: None, bt: None, stille: 0, abbau: None, kenndaten: None }.laufen(rx))
            .expect("Faden für den Druckerdienst starten");
        Druckerdienst { tx }
    }

    pub fn senden(&self, befehl: Befehl) {
        let _ = self.tx.send(befehl);
    }
}

/// So lange wird nach einem Bluetooth-LE-Drucker gesucht, den BlueZ noch nicht kennt
const BLE_SUCHEN: Duration = Duration::from_secs(10);

fn bluetooth_verbinden(p: &Geraeteprofil) -> io::Result<Box<dyn Verbindung>> {
    if p.modell.bluetooth_le() {
        return Ok(Box::new(crate::ble::Ble::verbinden(&p.anschluss.bluetooth_mac, BLE_SUCHEN)?));
    }
    spp_verbinden(&p.anschluss)
}

#[cfg(any(target_os = "linux", windows))]
fn spp_verbinden(a: &Anschluss) -> io::Result<Box<dyn Verbindung>> {
    Ok(Box::new(crate::transport::Spp::verbinden(&a.bluetooth_mac, a.spp_kanal)?))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn spp_verbinden(_a: &Anschluss) -> io::Result<Box<dyn Verbindung>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Bluetooth SPP gibt es nur unter Linux und Windows"))
}

/// Gleicher Drucker auf gleichem Weg?
fn gleiches_ziel(a: &Geraeteprofil, b: &Geraeteprofil) -> bool {
    a.modell == b.modell && a.anschluss.gleiches_ziel(&b.anschluss)
}

/// Gehaltene Bluetooth-Verbindung
enum Gehalten {
    /// Phomemo (SPP mit Rahmenprotokoll)
    Phomemo(Box<dyn Verbindung>),
    /// NIIMBOT (Bluetooth LE), schon ausgehandelt
    Niimbot(Box<Niimbot>),
    /// Brother P-touch (SPP), Status schon einmal gelesen
    Brother(Box<PTouch>),
    /// Clabel S1 (SPP): Steuerprotokoll für Zustand und Akku, gedruckt wird TSPL, Geräteinfo
    /// schon einmal gelesen
    Clabel(Box<ClabelS1>),
}

/// Fehler, nach denen die NIIMBOT- bzw. P-touch-Verbindung nicht mehr trägt
fn nb_getrennt(e: &str) -> bool {
    e.starts_with("Senden an den Drucker") || e.starts_with("Lesen vom Drucker")
}

/// Zustand aus dem NIIMBOT-Herzschlag
fn nb_zustand(h: &Herzschlag) -> (Stufe, String) {
    let mut teile = vec!["verbunden".to_string()];
    teile.push(match h.papier {
        Some(true) => "Papier eingelegt".into(),
        Some(false) => "kein Papier".into(),
        None => "Papier unbekannt".into(),
    });
    teile.push(match h.deckel_zu {
        Some(true) => "Deckel zu".into(),
        Some(false) => "Deckel offen".into(),
        None => "Deckel unbekannt".into(),
    });
    if let Some(a) = h.akku {
        teile.push(format!("Akku {a} %"));
    }
    let bereit = h.papier != Some(false) && h.deckel_zu != Some(false);
    (if bereit { Stufe::Bereit } else { Stufe::Warnung }, teile.join(" · "))
}

/// Gerätedaten und Rolle eines NIIMBOT für die Statuszeile
fn nb_abfragen(n: &mut Niimbot) -> Result<String, String> {
    let h = n.herzschlag()?;
    let i = n.info.clone().unwrap_or_default();
    let unbekannt = || "?".to_string();
    let mut t = format!(
        "NIIMBOT {} · Seriennr. {} · Firmware {} · Hardware {}",
        i.modellname(),
        i.seriennummer.clone().unwrap_or_else(unbekannt),
        i.software.clone().unwrap_or_else(unbekannt),
        i.hardware.clone().unwrap_or_else(unbekannt),
    );
    t += &format!(" · {}", nb_zustand(&h).1.trim_start_matches("verbunden · "));
    match n.rfid() {
        Ok(r) if r.vorhanden && r.gesamt > 0 => {
            t += &format!(" · Rolle {}: {} von {} Etiketten übrig", r.barcode, (r.gesamt - r.verbraucht).max(0), r.gesamt)
        }
        Ok(r) if r.vorhanden => t += &format!(" · Rolle {}", r.barcode),
        Ok(_) => t += " · Rolle ohne Chip",
        Err(_) => {}
    }
    Ok(t)
}

/// Zustand aus dem P-touch-Status
fn pt_zustand(s: &ptouch::Status) -> (Stufe, String) {
    let mut teile = vec!["verbunden".to_string()];
    match s.band() {
        Some(b) if b.bekannt => teile.push(format!("Band {}", b.kurz())),
        Some(b) => teile.push(format!("unbekanntes Band ({} mm)", b.breite_mm)),
        None => {}
    }
    let fehler = s.fehler();
    teile.extend(fehler.iter().cloned());
    let bereit = fehler.is_empty() && s.band().is_some_and(|b| b.bekannt);
    (if bereit { Stufe::Bereit } else { Stufe::Warnung }, teile.join(" · "))
}

/// Druckerdaten aus dem P-touch-Status
fn pt_daten(s: &ptouch::Status) -> Druckerdaten {
    Druckerdaten {
        modell: format!("Brother {}", s.modellname()),
        papier: Some(s.band_eingelegt()),
        deckel_zu: Some(!s.deckel_offen()),
        band: s.band(),
        meldungen: s.fehler(),
        ..Default::default()
    }
}

/// Text für „Status abfragen“ beim P-touch
fn pt_abfragen(p: &mut PTouch) -> Result<String, String> {
    let s = p.status_abfragen()?;
    let mut t = format!("Brother {}", s.modellname());
    match s.band() {
        Some(b) => t += &format!(" · Band {} mm, {}, {} auf {}", b.breite_mm.to_string().replace('.', ","), b.art, b.schrift, b.farbe),
        None => t += " · kein Band",
    }
    let f = s.fehler();
    t += &if f.is_empty() { " · keine Fehler".to_string() } else { format!(" · {}", f.join(", ")) };
    Ok(t)
}

/// Zustand des Clabel S1 aus Statusbits und Akku
fn s1_zustand(s: clabel::Status, akku: Option<u8>) -> (Stufe, String) {
    let mut teile = vec!["verbunden".to_string()];
    let meldungen = s.meldungen();
    if meldungen.is_empty() {
        teile.push("Papier eingelegt · Deckel zu".into());
    }
    teile.extend(meldungen);
    if let Some(a) = akku {
        teile.push(format!("Akku {a} %"));
    }
    (if s.bereit() { Stufe::Bereit } else { Stufe::Warnung }, teile.join(" · "))
}

/// Druckerdaten des Clabel S1
fn s1_daten(c: &ClabelS1, s: clabel::Status, akku: Option<u8>) -> Druckerdaten {
    let i = c.info.clone().unwrap_or_default();
    Druckerdaten {
        modell: "Clabel S1".into(),
        firmware: i.firmware,
        hardware: i.kern,
        akku,
        papier: Some(!s.kein_papier()),
        deckel_zu: Some(!s.deckel_offen()),
        meldungen: s.meldungen().into_iter().filter(|m| m != "Deckel offen" && m != "kein Papier").collect(),
        ..Default::default()
    }
}

/// Text für „Status abfragen“ beim Clabel S1
fn s1_abfragen(c: &mut ClabelS1) -> Result<String, String> {
    let i = c.info_abfragen()?;
    let s = c.status_abfragen()?;
    let mut t = format!("Clabel S1 · Firmware {}", i.firmware.unwrap_or_else(|| "?".into()));
    if let Some(k) = i.kern {
        t += &format!(" ({k})");
    }
    if let Some(n) = i.bluetooth_name {
        t += &format!(" · Bluetooth {n}");
    }
    if let Ok(a) = c.akku() {
        t += &format!(" · Akku {a} %");
    }
    let m = s.meldungen();
    t += &if m.is_empty() { " · Papier eingelegt, Deckel zu".to_string() } else { format!(" · {}", m.join(", ")) };
    if let Ok(p) = c.papierart() {
        t += &format!(" · Papierart {}", clabel::papierart_name(p));
    }
    if let Ok(z) = c.abschaltzeit_min() {
        t += &format!(" · schaltet nach {z} min ab");
    }
    if let Ok(sp) = c.speicherdruck() {
        t += if sp { " · Speicherdruck an" } else { " · Speicherdruck aus" };
    }
    Ok(t)
}

/// Verständlicher Text zu den typischen RFCOMM-Fehlern.
fn bt_fehlertext(e: &io::Error) -> String {
    #[cfg(target_os = "linux")]
    if let Some(n) = e.raw_os_error() {
        let hinweis = match n {
            libc::EHOSTDOWN | libc::EHOSTUNREACH | libc::ETIMEDOUT => Some(
                "Drucker aus, außer Reichweite oder schon mit einem anderen Gerät verbunden (z. B. der Handy-App)",
            ),
            libc::ECONNREFUSED => Some("Drucker lehnt die Verbindung ab (falscher Kanal?)"),
            libc::EBUSY => Some("Bluetooth ist gerade belegt"),
            _ => None,
        };
        if let Some(h) = hinweis {
            return format!("nicht verbunden – {h} ({e})");
        }
    }
    // Winsock-Fehlernummern (WSAE…)
    #[cfg(windows)]
    if let Some(n) = e.raw_os_error() {
        let hinweis = match n {
            10060 | 10064 | 10065 => Some(
                "Drucker aus, außer Reichweite oder schon mit einem anderen Gerät verbunden (z. B. der Handy-App)",
            ),
            10061 => Some("Drucker lehnt die Verbindung ab (falscher Kanal?)"),
            10047 | 10050 | 10051 => Some("Bluetooth am Rechner ist aus oder es gibt keinen Bluetooth-Adapter"),
            10013 | 10049 => Some(
                "Windows lässt die Verbindung nicht zu – Drucker in den Bluetooth-Einstellungen koppeln (PIN 0000 oder 1234)",
            ),
            _ => None,
        };
        if let Some(h) = hinweis {
            return format!("nicht verbunden – {h} ({e})");
        }
    }
    format!("nicht verbunden – {e}")
}

/// „SSSGETPAPER:YES“ → „YES“
fn wert(antwort: &str) -> &str {
    antwort.split(" | ").next().unwrap_or("").split_once(':').map(|(_, w)| w.trim()).unwrap_or(antwort)
}

/// Zustand aus den Antworten auf SSSGETPAPER und SSSGETCAP.
/// Papier eingelegt? Deckel zu? (aus SSSGETPAPER und SSSGETCAP)
fn bt_werte(antworten: &[(String, String)]) -> (Option<bool>, Option<bool>) {
    let alles: String = antworten.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" ");
    let papier = if alles.contains("PAPER:YES") {
        Some(true)
    } else if alles.contains("PAPER:") {
        Some(false)
    } else {
        None
    };
    let deckel_zu = if alles.contains("CAP:CLOSE") {
        Some(true)
    } else if alles.contains("CAP:") {
        Some(false)
    } else {
        None
    };
    (papier, deckel_zu)
}

/// Zustand aus den Antworten auf SSSGETPAPER und SSSGETCAP.
fn bt_zustand(antworten: &[(String, String)]) -> (Stufe, String) {
    match bt_werte(antworten) {
        (None, None) => (Stufe::Warnung, "verbunden, aber der Drucker antwortet nicht".into()),
        (Some(true), Some(true)) => (Stufe::Bereit, "verbunden · Papier eingelegt · Deckel zu".into()),
        (p, d) => {
            let p = match p {
                Some(true) => "Papier eingelegt",
                Some(false) => "kein Papier",
                None => "Papier unbekannt",
            };
            let d = match d {
                Some(true) => "Deckel zu",
                Some(false) => "Deckel offen",
                None => "Deckel unbekannt",
            };
            (Stufe::Warnung, format!("verbunden · {p} · {d}"))
        }
    }
}

/// Liegengebliebene Antworten verwerfen, bevor ein neuer Austausch beginnt.
fn leeren(v: &mut dyn Verbindung) -> io::Result<()> {
    for _ in 0..20 {
        if v.lesen(Duration::from_millis(30))?.is_empty() {
            break;
        }
    }
    Ok(())
}

/// Anschlüsse in der Reihenfolge der Suche: der des Profils zuerst, dann die übrigen des
/// Modells. „USB direkt“ nur, wenn er gewählt ist (die Gerätedatei sagt nicht, welcher
/// Drucker dranhängt; CUPS prüft das an der Seriennummer), Netzwerk nur mit Adresse.
pub fn suchreihenfolge(p: &Geraeteprofil) -> Vec<Anschlussart> {
    let arten = p.modell.anschlussarten();
    let mut r: Vec<Anschlussart> = arten.iter().copied().filter(|a| *a == p.anschluss.art).collect();
    r.extend(arten.iter().copied().filter(|a| {
        *a != p.anschluss.art
            && match a {
                Anschlussart::Usb => false,
                Anschlussart::Netzwerk => !p.anschluss.netz_adresse.trim().is_empty(),
                Anschlussart::Cups => !p.anschluss.cups_warteschlange.trim().is_empty(),
                Anschlussart::Bluetooth => !p.anschluss.bluetooth_mac.trim().is_empty(),
            }
    }));
    r
}

struct Lauf<M: Fn(Meldung)> {
    verbinder: Verbinder,
    melden: M,
    /// verbunden bzw. überwacht
    aktiv: Option<Geraeteprofil>,
    /// gehaltene Bluetooth-Verbindung
    bt: Option<Gehalten>,
    /// Abfragen ohne Antwort in Folge
    stille: u32,
    /// Kurze Verbindung eines fertigen Drucks: wird erst nach der Fertigmeldung abgebaut
    /// (Bluetooth LE braucht dafür ein, zwei Sekunden)
    abbau: Option<Gehalten>,
    /// Typ, Seriennummer und Firmware des gehaltenen Phomemo (einmal beim Verbinden gefragt)
    kenndaten: Option<Druckerdaten>,
}

impl<M: Fn(Meldung)> Lauf<M> {
    fn zustand(&self, stufe: Stufe, text: impl Into<String>, aktiv: bool) {
        (self.melden)(Meldung::Zustand(Zustand { stufe, text: text.into(), aktiv }));
    }

    fn daten(&self, d: Option<Druckerdaten>) {
        (self.melden)(Meldung::Druckerdaten(d.map(Box::new)));
    }

    fn fortschritt(&self, text: impl Into<String>, anteil: f32) {
        (self.melden)(Meldung::Fortschritt { text: text.into(), anteil });
    }

    fn laufen(mut self, rx: Receiver<Befehl>) {
        loop {
            let befehl = if self.aktiv.is_some() {
                match rx.recv_timeout(TAKT) {
                    Ok(b) => Some(b),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match rx.recv() {
                    Ok(b) => Some(b),
                    Err(_) => break,
                }
            };
            match befehl {
                None => self.ueberwachen(),
                Some(Befehl::Verbinden(a)) => self.verbinden(a),
                Some(Befehl::Suchen(a)) => self.suchen(a),
                Some(Befehl::Trennen) => {
                    // erst melden, dann abbauen (Bluetooth LE braucht dafür ein, zwei Sekunden)
                    let alt = self.bt.take();
                    self.aktiv = None;
                    self.zustand(Stufe::Getrennt, "nicht verbunden", false);
                    self.daten(None);
                    drop(alt);
                }
                Some(Befehl::Abfragen(a)) => self.abfragen(a),
                Some(Befehl::AutoAus { profil, minuten }) => self.auto_aus(profil, minuten),
                Some(Befehl::Drucken { etikett, profil, anzahl, titel }) => {
                    let teile = [Serienteil { etikett, anzahl }];
                    let ergebnis = self.drucken(&teile, &profil, &titel, None);
                    (self.melden)(Meldung::Fertig(ergebnis));
                    self.abbau = None;
                    if self.aktiv.is_some() {
                        self.ueberwachen();
                    }
                }
                Some(Befehl::Serie { teile, profil, titel, abbruch }) => {
                    let ergebnis = self.drucken(&teile, &profil, &titel, Some(&abbruch));
                    (self.melden)(Meldung::Fertig(ergebnis));
                    self.abbau = None;
                    if self.aktiv.is_some() {
                        self.ueberwachen();
                    }
                }
            }
        }
    }

    /// Bluetooth-Verbindung öffnen; beim NIIMBOT gleich aushandeln, beim P-touch den Status lesen.
    fn oeffnen(&self, p: &Geraeteprofil) -> Result<Gehalten, String> {
        let v = (self.verbinder)(p).map_err(|e| bt_fehlertext(&e))?;
        if p.modell.ist_tspl() && !p.modell.tspl_lzo() {
            let mut c = ClabelS1::neu(v);
            c.info_abfragen().map_err(|e| format!("nicht verbunden – {e}"))?;
            let _ = c.abschaltzeit_min();
            return Ok(Gehalten::Clabel(Box::new(c)));
        }
        if p.modell.ist_band() {
            let mut pt = PTouch::neu(v);
            pt.status_abfragen().map_err(|e| format!("nicht verbunden – {e}"))?;
            return Ok(Gehalten::Brother(Box::new(pt)));
        }
        if !p.modell.bluetooth_le() {
            return Ok(Gehalten::Phomemo(v));
        }
        let mut n = Niimbot::neu(v);
        n.verbinden().map_err(|e| format!("nicht verbunden – {e}"))?;
        Ok(Gehalten::Niimbot(Box::new(n)))
    }

    /// Typ, Seriennummer und Firmware eines eben verbundenen Phomemo
    fn phomemo_kenndaten(&mut self, p: &Geraeteprofil) -> Option<Druckerdaten> {
        let Some(Gehalten::Phomemo(v)) = self.bt.as_mut() else { return None };
        leeren(v.as_mut()).ok()?;
        let a = drucker::abfragen(v.as_mut(), &["SSSGETTYPE", "SSSGETSN", "SSSGETVERSION"]).ok()?;
        let w = |i: usize| Some(wert(&a[i].1).to_string()).filter(|t| !t.is_empty());
        Some(Druckerdaten {
            modell: w(0).unwrap_or_else(|| p.modell.name().to_string()),
            seriennummer: w(1),
            firmware: w(2),
            ..Default::default()
        })
    }

    /// Alles Bisherige vergessen (vor einem neuen Verbinden oder Suchen)
    fn zuruecksetzen(&mut self) {
        self.bt = None;
        self.aktiv = None;
        self.stille = 0;
        self.kenndaten = None;
        self.daten(None);
    }

    /// Bluetooth-Verbindung ist offen: halten, Kenndaten lesen, überwachen
    fn gehalten_uebernehmen(&mut self, g: Gehalten, p: Geraeteprofil) {
        if let Gehalten::Clabel(c) = &g {
            if let Some(m) = c.abschaltzeit {
                (self.melden)(Meldung::AutoAus(Some(m)));
            }
        }
        self.bt = Some(g);
        self.kenndaten = self.phomemo_kenndaten(&p);
        self.aktiv = Some(p);
        self.ueberwachen();
    }

    fn verbinden(&mut self, p: Geraeteprofil) {
        self.zuruecksetzen();
        let a = &p.anschluss;
        if a.ist_bluetooth() {
            self.zustand(Stufe::Laeuft, format!("verbinde mit {} …", a.ziel()), false);
            match self.oeffnen(&p) {
                Ok(g) => self.gehalten_uebernehmen(g, p),
                Err(t) => self.zustand(Stufe::Fehler, t, false),
            }
        } else {
            self.zustand(Stufe::Laeuft, "prüfe …", true);
            self.aktiv = Some(p);
            self.ueberwachen();
        }
    }

    fn suchen(&mut self, p: Geraeteprofil) {
        let arten = suchreihenfolge(&p);
        if arten.len() <= 1 {
            return self.verbinden(p);
        }
        self.zuruecksetzen();
        let mut gruende = Vec::new();
        for art in arten {
            let mut q = p.clone();
            q.anschluss.art = art;
            let name = q.modell.anschlussart_name(art);
            self.zustand(Stufe::Laeuft, format!("suche Anschluss: {name} ({}) …", q.anschluss.ziel()), false);
            if art == Anschlussart::Bluetooth {
                match self.oeffnen(&q) {
                    Ok(g) => {
                        (self.melden)(Meldung::Anschluss { modell: q.modell, art });
                        return self.gehalten_uebernehmen(g, q);
                    }
                    Err(t) => gruende.push(format!("{name}: {}", t.trim_start_matches("nicht verbunden – "))),
                }
            } else {
                let pr = anschluss::pruefen(&q.anschluss);
                if pr.bereit {
                    (self.melden)(Meldung::Anschluss { modell: q.modell, art });
                    self.aktiv = Some(q);
                    return self.ueberwachen();
                }
                gruende.push(format!("{name}: {}", pr.text));
            }
        }
        self.zustand(Stufe::Fehler, format!("kein Anschluss antwortet – {}", gruende.join(" · ")), false);
    }

    /// Bluetooth beenden, weil die Verbindung nicht mehr trägt.
    fn verloren(&mut self, text: String) {
        self.bt = None;
        self.aktiv = None;
        self.zustand(Stufe::Fehler, text, false);
        self.daten(None);
    }

    fn ueberwachen(&mut self) {
        let Some(profil) = self.aktiv.clone() else { return };
        let a = &profil.anschluss;
        if !a.ist_bluetooth() {
            let p = anschluss::pruefen(a);
            let stufe = if p.bereit { Stufe::Bereit } else { Stufe::Fehler };
            return self.zustand(stufe, p.text, true);
        }
        let v = match self.bt.as_mut() {
            None => {
                self.aktiv = None;
                return self.zustand(Stufe::Getrennt, "nicht verbunden", false);
            }
            Some(Gehalten::Niimbot(n)) => {
                match n.herzschlag() {
                    Ok(h) => {
                        // Rolle jedes Mal neu lesen: sie kann gewechselt worden sein, der Zähler läuft
                        let rolle = n.rfid().ok().filter(|r| r.vorhanden);
                        let i = n.info.clone().unwrap_or_default();
                        let daten = Druckerdaten {
                            modell: format!("NIIMBOT {}", i.modellname()),
                            seriennummer: i.seriennummer,
                            firmware: i.software,
                            hardware: i.hardware,
                            akku: h.akku.or(i.akku),
                            papier: h.papier,
                            deckel_zu: h.deckel_zu,
                            rolle,
                            ..Default::default()
                        };
                        self.stille = 0;
                        let (stufe, text) = nb_zustand(&h);
                        self.zustand(stufe, text, true);
                        self.daten(Some(daten));
                    }
                    Err(e) if nb_getrennt(&e) => self.verloren(format!("Verbindung verloren – {e}")),
                    Err(e) => {
                        self.stille += 1;
                        if self.stille >= 3 {
                            self.verloren("Drucker antwortet nicht mehr – Verbindung getrennt".into());
                        } else {
                            self.zustand(Stufe::Warnung, format!("verbunden, aber {e}"), true);
                        }
                    }
                }
                return;
            }
            Some(Gehalten::Brother(pt)) => {
                match pt.status_abfragen() {
                    Ok(s) => {
                        self.stille = 0;
                        let (stufe, text) = pt_zustand(&s);
                        self.zustand(stufe, text, true);
                        self.daten(Some(pt_daten(&s)));
                    }
                    Err(e) if nb_getrennt(&e) => {
                        self.verloren(format!("Verbindung verloren – {e} (schaltet sich der Drucker nach einigen Minuten ab?)"))
                    }
                    Err(e) => {
                        self.stille += 1;
                        if self.stille >= 3 {
                            self.verloren("Drucker antwortet nicht mehr (ausgeschaltet?) – Verbindung getrennt".into());
                        } else {
                            self.zustand(Stufe::Warnung, format!("verbunden, aber {e}"), true);
                        }
                    }
                }
                return;
            }
            Some(Gehalten::Clabel(c)) => {
                match c.status_abfragen() {
                    Ok(s) => {
                        self.stille = 0;
                        let akku = c.akku().ok();
                        let (stufe, text) = s1_zustand(s, akku);
                        let daten = s1_daten(c, s, akku);
                        self.zustand(stufe, text, true);
                        self.daten(Some(daten));
                    }
                    Err(e) if nb_getrennt(&e) => self.verloren(format!("Verbindung verloren – {e} (Drucker ausgeschaltet?)")),
                    Err(e) => {
                        self.stille += 1;
                        if self.stille >= 3 {
                            self.verloren("Drucker antwortet nicht mehr (ausgeschaltet?) – Verbindung getrennt".into());
                        } else {
                            self.zustand(Stufe::Warnung, format!("verbunden, aber {e}"), true);
                        }
                    }
                }
                return;
            }
            Some(Gehalten::Phomemo(v)) => v,
        };
        match drucker::abfragen(v.as_mut(), &["SSSGETPAPER", "SSSGETCAP"]) {
            Ok(antworten) => {
                let (stufe, text) = bt_zustand(&antworten);
                let stumm = antworten.iter().all(|(_, t)| t.is_empty());
                self.stille = if stumm { self.stille + 1 } else { 0 };
                if self.stille >= 3 {
                    self.verloren("Drucker antwortet nicht mehr – Verbindung getrennt".into());
                } else {
                    self.zustand(stufe, text, true);
                    let (papier, deckel_zu) = bt_werte(&antworten);
                    let grund = Druckerdaten { modell: profil.modell.name().to_string(), ..Default::default() };
                    let daten = Druckerdaten { papier, deckel_zu, ..self.kenndaten.clone().unwrap_or(grund) };
                    self.daten(Some(daten));
                }
            }
            Err(e) => self.verloren(format!("Verbindung verloren – {e}")),
        }
    }

    fn abfragen(&mut self, profil: Geraeteprofil) {
        let a = &profil.anschluss;
        if !a.ist_bluetooth() {
            let p = anschluss::pruefen(a);
            (self.melden)(Meldung::Info(format!("{}: {}", a.beschreibung(), p.text)));
            if self.aktiv.is_some() {
                self.ueberwachen();
            }
            return;
        }
        let gehalten = matches!((&self.aktiv, &self.bt), (Some(x), Some(_)) if gleiches_ziel(x, &profil));
        let mut kurz = None;
        if !gehalten {
            self.zustand(Stufe::Laeuft, format!("verbinde mit {} …", a.ziel()), false);
            match self.oeffnen(&profil) {
                Ok(g) => kurz = Some(g),
                Err(t) => return self.zustand(Stufe::Fehler, t, false),
            }
        }
        let g = if gehalten { self.bt.as_mut() } else { kurz.as_mut() }.expect("Verbindung vorhanden");
        let v = match g {
            Gehalten::Phomemo(v) => v,
            Gehalten::Niimbot(n) => {
                let ergebnis = nb_abfragen(n);
                // erst melden, dann abbauen
                self.nach_abfrage(gehalten, ergebnis);
                drop(kurz);
                return;
            }
            Gehalten::Brother(pt) => {
                let ergebnis = pt_abfragen(pt);
                self.nach_abfrage(gehalten, ergebnis);
                drop(kurz);
                return;
            }
            Gehalten::Clabel(c) => {
                let ergebnis = s1_abfragen(c);
                if let Some(m) = c.abschaltzeit {
                    (self.melden)(Meldung::AutoAus(Some(m)));
                }
                self.nach_abfrage(gehalten, ergebnis);
                drop(kurz);
                return;
            }
        };
        let befehle = ["SSSGETTYPE", "SSSGETSN", "SSSGETVERSION", "SSSGETPAPER", "SSSGETCAP", "SSSGETSENSOR"];
        let ergebnis = leeren(v.as_mut())
            .map_err(Fehler::from)
            .and_then(|_| drucker::abfragen(v.as_mut(), &befehle));
        drop(kurz);
        let ergebnis = ergebnis.map_err(|e| e.to_string()).map(|antw| {
            let w = |i: usize| wert(&antw[i].1).to_string();
            format!(
                "{} · Seriennr. {} · Firmware {} · Papier {} · Deckel {} · Sensor {}",
                w(0), w(1), w(2), w(3), w(4), w(5)
            )
        });
        self.nach_abfrage(gehalten, ergebnis);
    }

    /// Abschaltzeit des Clabel S1 setzen. Geht nur über Bluetooth: ohne gehaltene Verbindung
    /// (auch wenn sonst über CUPS oder USB gedruckt wird) wird kurz verbunden.
    fn auto_aus(&mut self, profil: Geraeteprofil, minuten: u8) {
        let gehalten = matches!((&self.aktiv, &self.bt), (Some(x), Some(Gehalten::Clabel(_)))
            if x.modell == profil.modell && x.anschluss.bluetooth_mac == profil.anschluss.bluetooth_mac);
        let mut kurz = None;
        if !gehalten {
            self.zustand(Stufe::Laeuft, format!("verbinde per Bluetooth mit {} …", profil.anschluss.bluetooth_mac), self.aktiv.is_some());
            match self.oeffnen(&profil) {
                Ok(g) => kurz = Some(g),
                Err(t) => {
                    (self.melden)(Meldung::AutoAus(None));
                    (self.melden)(Meldung::Info(format!("Auto-Aus nicht gesetzt – Bluetooth {t}")));
                    return self.nach_kurzer_verbindung();
                }
            }
        }
        let g = if gehalten { self.bt.as_mut() } else { kurz.as_mut() }.expect("Verbindung vorhanden");
        let ergebnis = match g {
            Gehalten::Clabel(c) => c.abschaltzeit_setzen(minuten).map_err(|e| (e, c.abschaltzeit)),
            _ => Err(("Auto-Aus gibt es nur beim Clabel S1".to_string(), None)),
        };
        drop(kurz);
        match ergebnis {
            Ok(m) => {
                (self.melden)(Meldung::AutoAus(Some(m)));
                (self.melden)(Meldung::Info(format!("Auto-Aus am Drucker auf {m} min gestellt")));
            }
            Err((e, jetzt)) => {
                (self.melden)(Meldung::AutoAus(jetzt));
                (self.melden)(Meldung::Info(format!("Auto-Aus nicht gesetzt – {e}")));
                if gehalten && nb_getrennt(&e) {
                    return self.verloren(format!("Verbindung verloren – {e}"));
                }
            }
        }
        if !gehalten {
            self.nach_kurzer_verbindung();
        }
    }

    /// Nach einer kurzen Bluetooth-Verbindung den vorherigen Zustand wieder anzeigen
    fn nach_kurzer_verbindung(&mut self) {
        if self.aktiv.is_some() {
            self.ueberwachen();
        } else {
            self.zustand(Stufe::Getrennt, "nicht verbunden", false);
        }
    }

    fn nach_abfrage(&mut self, gehalten: bool, ergebnis: Result<String, String>) {
        match ergebnis {
            Ok(text) => {
                (self.melden)(Meldung::Info(text));
                if gehalten {
                    self.ueberwachen();
                } else {
                    self.zustand(Stufe::Getrennt, "nicht verbunden · Drucker eben erreichbar", false);
                }
            }
            Err(e) if gehalten => self.verloren(format!("Verbindung verloren – {e}")),
            Err(e) => self.zustand(Stufe::Fehler, format!("Abfrage fehlgeschlagen – {e}"), false),
        }
    }

    /// Einzeldruck (ein Teil) oder Seriendruck. Aufträge entstehen erst kurz vor dem Senden.
    fn drucken(
        &mut self,
        teile: &[Serienteil],
        profil: &Geraeteprofil,
        titel: &str,
        abbruch: Option<&AtomicBool>,
    ) -> Result<String, String> {
        self.fortschritt("bereite den Druck vor …", 0.0);
        let a = &profil.anschluss;
        let serie = abbruch.is_some();
        let mut lauf = Folge { teile, profil, titel, serie, gedruckt: 0, etiketten: 0, abbruch };
        if profil.modell.bluetooth_le() {
            self.nb_drucken(profil, &mut lauf)
        } else if profil.modell.ist_band() {
            self.pt_drucken(profil, &mut lauf)
        } else if a.ist_bluetooth() && profil.modell.tspl_lzo() {
            self.bt_drucken(profil, &mut lauf)
        } else if a.ist_bluetooth() {
            self.s1_drucken(profil, &mut lauf)
        } else {
            self.roh_drucken(a, &mut lauf)
        }
    }

    /// Gehaltene Verbindung zum Drucker des Profils oder eine kurze nur für diesen Druck
    fn zum_drucken(&mut self, p: &Geraeteprofil) -> Result<(bool, Option<Gehalten>), String> {
        let gehalten = matches!((&self.aktiv, &self.bt), (Some(x), Some(_)) if gleiches_ziel(x, p));
        if gehalten {
            return Ok((true, None));
        }
        let a = &p.anschluss;
        self.zustand(Stufe::Laeuft, format!("verbinde mit {} zum Drucken …", a.ziel()), false);
        self.fortschritt(format!("verbinde mit {} …", a.ziel()), 0.0);
        match self.oeffnen(p) {
            Ok(g) => {
                self.zustand(Stufe::Bereit, "für diesen Druck verbunden", false);
                Ok((false, Some(g)))
            }
            Err(t) => {
                self.zustand(Stufe::Fehler, t.clone(), false);
                Err(t)
            }
        }
    }

    fn bt_drucken(&mut self, p: &Geraeteprofil, f: &mut Folge) -> Result<String, String> {
        let (gehalten, mut kurz) = self.zum_drucken(p)?;
        let melden = &self.melden;
        let g = if gehalten { self.bt.as_mut() } else { kurz.as_mut() }.expect("Verbindung vorhanden");
        let Gehalten::Phomemo(v) = g else { return Err("Falsche Verbindungsart für diesen Drucker".into()) };
        let mut ohne_rueckmeldung = false;
        let mut fehler = None;
        while let Some(i) = f.naechster() {
            let auftrag = match f.auftrag(i) {
                Ok(x) => x,
                Err(e) => {
                    fehler = Some(Err(e));
                    break;
                }
            };
            let (vor, n) = (f.vorsilbe(i), f.teile.len() as f32);
            let anteil = |x: f32| (i as f32 + x) / n;
            let ergebnis = leeren(v.as_mut()).map_err(Fehler::from).and_then(|_| {
                drucker::drucken(v.as_mut(), &auftrag, |fs| match fs {
                    Fortschritt::Status(s) => {
                        melden(Meldung::Fortschritt { text: format!("{vor}Drucker: {s}"), anteil: anteil(0.0) })
                    }
                    Fortschritt::Rahmen { gesendet, gesamt } => melden(Meldung::Fortschritt {
                        text: format!("{vor}sende {gesendet} von {gesamt} Rahmen"),
                        anteil: anteil(0.9 * gesendet as f32 / gesamt as f32),
                    }),
                    Fortschritt::Druckt => {
                        melden(Meldung::Fortschritt { text: format!("{vor}Drucker druckt …"), anteil: anteil(0.95) })
                    }
                    Fortschritt::OhneRueckmeldung => ohne_rueckmeldung = true,
                    Fortschritt::Fertig => {}
                })
            });
            match ergebnis {
                Ok(()) => f.fertig(i),
                Err(e) => {
                    fehler = Some(Ok(e));
                    break;
                }
            }
        }
        if let Some(g) = kurz.take() {
            self.abbau = Some(g);
            self.zustand(Stufe::Getrennt, "nicht verbunden", false);
        }
        match fehler {
            None if ohne_rueckmeldung => Ok(format!("{}, aber keine Fertigmeldung vom Drucker", f.erfolg("übertragen"))),
            None => Ok(f.erfolg("gedruckt")),
            Some(Err(e)) => Err(f.fehler(&e)),
            Some(Ok(Fehler::Verbindung(e))) => {
                if gehalten {
                    self.verloren(format!("Verbindung verloren – {e}"));
                }
                Err(f.fehler(&format!("Verbindung zum Drucker: {e}")))
            }
            Some(Ok(e)) => Err(f.fehler(&e.to_string())),
        }
    }

    /// NIIMBOT: je Datensatz ein Bild, Kopien zählt der Drucker selbst
    fn nb_drucken(&mut self, p: &Geraeteprofil, f: &mut Folge) -> Result<String, String> {
        let (gehalten, mut kurz) = self.zum_drucken(p)?;
        let melden = &self.melden;
        let g = if gehalten { self.bt.as_mut() } else { kurz.as_mut() }.expect("Verbindung vorhanden");
        let Gehalten::Niimbot(n) = g else { return Err("Falsche Verbindungsart für diesen Drucker".into()) };
        let (dmin, dmax) = p.modell.dichte_bereich();
        let mut fehler = None;
        while let Some(i) = f.naechster() {
            let bild = f.bild(i);
            let (vor, anzahl) = (f.vorsilbe(i), f.teile[i].anzahl);
            let werte = Druckwerte {
                dichte: p.dichte.clamp(dmin, dmax),
                etikettenart: p.etikettenart.niimbot_wert(),
                kopien: anzahl.max(1) as usize,
            };
            let n_teile = f.teile.len() as f32;
            let anteil = |x: f32| (i as f32 + x) / n_teile;
            let ergebnis = n.drucken(
                &bild,
                werte,
                &mut |abschnitt, x| {
                    let (text, a) = match abschnitt {
                        Abschnitt::Uebertragen => (format!("{vor}sende Bilddaten … {:.0} %", x * 100.0), 0.5 * x),
                        Abschnitt::Drucken if anzahl > 1 => (format!("{vor}Drucker druckt … {:.0} %", x * 100.0), 0.5 + 0.5 * x),
                        Abschnitt::Drucken => (format!("{vor}Drucker druckt …"), 0.5 + 0.5 * x),
                    };
                    melden(Meldung::Fortschritt { text, anteil: anteil(a) });
                },
                &|| false,
            );
            match ergebnis {
                Ok(()) => f.fertig(i),
                Err(e) => {
                    fehler = Some(e);
                    break;
                }
            }
        }
        if let Some(g) = kurz.take() {
            self.abbau = Some(g);
            self.zustand(Stufe::Getrennt, "nicht verbunden", false);
        }
        match fehler {
            None => Ok(f.erfolg("gedruckt")),
            Some(e) if nb_getrennt(&e) => {
                if gehalten {
                    self.verloren(format!("Verbindung verloren – {e}"));
                }
                Err(f.fehler(&format!("Verbindung zum Drucker: {e}")))
            }
            Some(e) => Err(f.fehler(&e)),
        }
    }

    /// Brother P-touch: je Datensatz ein Auftrag mit seinen Kopien. Alle Etiketten hängen ohne
    /// Ausgabevorschub aneinander (Kettendruck); nur der letzte Auftrag gibt das letzte Etikett
    /// zum Abtrennen aus, wenn das eingestellt ist.
    fn pt_drucken(&mut self, p: &Geraeteprofil, f: &mut Folge) -> Result<String, String> {
        let (gehalten, mut kurz) = self.zum_drucken(p)?;
        let melden = &self.melden;
        let g = if gehalten { self.bt.as_mut() } else { kurz.as_mut() }.expect("Verbindung vorhanden");
        let Gehalten::Brother(pt) = g else { return Err("Falsche Verbindungsart für diesen Drucker".into()) };
        let mut fehler = None;
        let mut ausgegeben = true;
        while let Some(i) = f.naechster() {
            let bild = f.bild(i);
            let (vor, anzahl) = (f.vorsilbe(i), f.teile[i].anzahl);
            let letzter = i + 1 == f.teile.len();
            let werte = ptouch::Druckwerte {
                kopien: anzahl.max(1) as usize,
                rand_mm: p.band.rand_mm,
                schnittmarken: p.band.schnittmarken,
                letztes_ausgeben: p.band.letztes_ausgeben && letzter,
            };
            let n_teile = f.teile.len() as f32;
            let anteil = |x: f32| (i as f32 + x) / n_teile;
            let ergebnis = pt.drucken(&bild, &werte, &mut |abschnitt, x| {
                let (text, a) = match abschnitt {
                    Abschnitt::Uebertragen => (format!("{vor}sende Bilddaten … {:.0} %", x * 100.0), 0.3 * x),
                    Abschnitt::Drucken if anzahl > 1 => (format!("{vor}Drucker druckt … {:.0} %", x * 100.0), 0.3 + 0.7 * x),
                    Abschnitt::Drucken => (format!("{vor}Drucker druckt …"), 0.3 + 0.7 * x),
                };
                melden(Meldung::Fortschritt { text, anteil: anteil(a) });
            });
            match ergebnis {
                Ok(()) => {
                    f.fertig(i);
                    ausgegeben = werte.letztes_ausgeben;
                }
                Err(e) => {
                    fehler = Some(e);
                    break;
                }
            }
        }
        if let Some(g) = kurz.take() {
            self.abbau = Some(g);
            self.zustand(Stufe::Getrennt, "nicht verbunden", false);
        }
        // Kettendruck: das letzte Etikett steckt noch im Drucker
        let hinweis = if f.gedruckt > 0 && !ausgegeben {
            " – das letzte Etikett steckt noch im Drucker (Ein-Taste zweimal kurz drücken schiebt es vor)"
        } else {
            ""
        };
        match fehler {
            None => Ok(format!("{}{hinweis}", f.erfolg("gedruckt"))),
            Some(e) if nb_getrennt(&e) => {
                if gehalten {
                    self.verloren(format!("Verbindung verloren – {e}"));
                }
                Err(f.fehler(&format!("Verbindung zum Drucker: {e}")))
            }
            Some(e) => Err(format!("{}{hinweis}", f.fehler(&e))),
        }
    }

    /// Clabel S1 über Bluetooth: vorher Papierart abgleichen, dann je Datensatz ein
    /// TSPL-Auftrag. Der Drucker meldet kein „fertig“; gewartet wird, bis der Sendepuffer leer ist.
    fn s1_drucken(&mut self, p: &Geraeteprofil, f: &mut Folge) -> Result<String, String> {
        let (gehalten, mut kurz) = self.zum_drucken(p)?;
        let melden = &self.melden;
        let g = if gehalten { self.bt.as_mut() } else { kurz.as_mut() }.expect("Verbindung vorhanden");
        let Gehalten::Clabel(c) = g else { return Err("Falsche Verbindungsart für diesen Drucker".into()) };
        let mut fehler = None;
        // Papierart des Druckers wie in needalabel gewählt (die Hersteller-App macht es ebenso)
        let gewuenscht = clabel::papierart_wert(p.etikettenart);
        let mut hinweis = String::new();
        match c.papierart() {
            Ok(w) if w != gewuenscht => match c.papierart_setzen(gewuenscht) {
                Ok(_) => hinweis = format!(" – Papierart am Drucker auf {} umgestellt", clabel::papierart_name(gewuenscht)),
                Err(e) => fehler = Some(e),
            },
            Ok(_) => {}
            Err(e) => fehler = Some(e),
        }
        while let Some(i) = f.naechster().filter(|_| fehler.is_none()) {
            let auftrag = match f.auftrag(i) {
                Ok(x) => x,
                Err(e) => {
                    fehler = Some(e);
                    break;
                }
            };
            let (vor, n) = (f.vorsilbe(i), f.teile.len() as f32);
            let ergebnis = c.drucken(&auftrag, &mut |gesendet, gesamt| {
                melden(Meldung::Fortschritt {
                    text: format!("{vor}sende {} von {} kB", gesendet.div_ceil(1024), gesamt.div_ceil(1024)),
                    anteil: (i as f32 + 0.95 * gesendet as f32 / gesamt.max(1) as f32) / n,
                });
            });
            match ergebnis {
                Ok(()) => f.fertig(i),
                Err(e) => {
                    fehler = Some(e);
                    break;
                }
            }
        }
        if let Some(g) = kurz.take() {
            self.abbau = Some(g);
            self.zustand(Stufe::Getrennt, "nicht verbunden", false);
        }
        match fehler {
            None => Ok(format!("{}{hinweis}", f.erfolg("an den Drucker übertragen"))),
            Some(e) if nb_getrennt(&e) => {
                if gehalten {
                    self.verloren(format!("Verbindung verloren – {e}"));
                }
                Err(f.fehler(&format!("Verbindung zum Drucker: {e}")))
            }
            Some(e) => Err(f.fehler(&e)),
        }
    }

    fn roh_drucken(&mut self, a: &Anschluss, f: &mut Folge) -> Result<String, String> {
        let melden = &self.melden;
        let mut letzter = None;
        let mut text = String::new();
        while let Some(i) = f.naechster() {
            let auftrag = f.auftrag(i).map_err(|e| f.fehler(&e))?;
            let (vor, n) = (f.vorsilbe(i), f.teile.len() as f32);
            let versand = anschluss::roh_senden(a, &auftrag, |g, t| {
                melden(Meldung::Fortschritt {
                    text: format!("{vor}sende {} von {} kB", g.div_ceil(1024), t.div_ceil(1024)),
                    anteil: (i as f32 + g as f32 / t.max(1) as f32) / n,
                })
            })
            .map_err(|e| f.fehler(&e))?;
            f.fertig(i);
            match versand {
                Versand::Uebertragen(t) => text = t,
                // CUPS bzw. die Windows-Druckwarteschlange reiht ein; gewartet wird nur auf den letzten Auftrag
                Versand::BeiCups { warteschlange, nummer } => letzter = Some((warteschlange, nummer)),
            }
        }
        let Some((warteschlange, nummer)) = letzter else {
            return Ok(if f.serie { f.erfolg("übertragen") } else { format!("{} {text}", f.titel) });
        };
        self.fortschritt(format!("Druckauftrag {nummer} läuft …"), 1.0);
        let ende = Instant::now() + Duration::from_secs(60);
        while anschluss::cups_auftrag_offen(&warteschlange, &nummer) {
            if Instant::now() >= ende {
                return Ok(format!(
                    "{}: Druckauftrag {nummer} wartet noch (Drucker aus?)",
                    f.erfolg("an die Druckerwarteschlange übergeben")
                ));
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        Ok(if f.serie { f.erfolg("an den Drucker übertragen") } else { format!("{}: Druckauftrag {nummer} an den Drucker übertragen", f.titel) })
    }
}

/// Ablauf eines Drucks über mehrere Datensätze: was ist dran, was ist geschafft, Texte.
struct Folge<'a> {
    teile: &'a [Serienteil],
    profil: &'a Geraeteprofil,
    titel: &'a str,
    serie: bool,
    /// fertige Datensätze bzw. Etiketten
    gedruckt: usize,
    etiketten: u32,
    abbruch: Option<&'a AtomicBool>,
}

impl Folge<'_> {
    fn abgebrochen(&self) -> bool {
        self.abbruch.is_some_and(|a| a.load(Ordering::Relaxed))
    }

    fn naechster(&self) -> Option<usize> {
        (self.gedruckt < self.teile.len() && !self.abgebrochen()).then_some(self.gedruckt)
    }

    /// Druckbild für NIIMBOT und Brother P-touch
    fn bild(&self, i: usize) -> Bild1Bit {
        crate::druckbild(&self.teile[i].etikett, self.profil)
    }

    fn auftrag(&self, i: usize) -> Result<Vec<u8>, String> {
        let t = &self.teile[i];
        crate::druckauftrag(&t.etikett, self.profil, t.anzahl).map_err(|e| format!("Druckauftrag: {e}"))
    }

    fn fertig(&mut self, i: usize) {
        self.gedruckt = i + 1;
        self.etiketten += self.teile[i].anzahl;
    }

    fn vorsilbe(&self, i: usize) -> String {
        if self.serie { format!("Datensatz {} von {} · ", i + 1, self.teile.len()) } else { String::new() }
    }

    fn mengen(&self) -> String {
        let e = if self.etiketten == 1 { "1 Etikett".to_string() } else { format!("{} Etiketten", self.etiketten) };
        format!("{} von {} Datensätzen ({e})", self.gedruckt, self.teile.len())
    }

    /// „Testetikett gedruckt“ bzw. „Seriendruck: 12 von 12 Datensätzen (24 Etiketten) gedruckt“
    fn erfolg(&self, wie: &str) -> String {
        if !self.serie {
            return format!("{} {wie}", self.titel);
        }
        if self.abgebrochen() && self.gedruckt < self.teile.len() {
            return format!("{}: abgebrochen – {} {wie}", self.titel, self.mengen());
        }
        format!("{}: {} {wie}", self.titel, self.mengen())
    }

    fn fehler(&self, e: &str) -> String {
        if self.serie {
            format!("{}: Datensatz {} – {e} ({} fertig)", self.titel, self.gedruckt + 1, self.mengen())
        } else {
            e.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phomemo::{entpacken, QUITTUNG};
    use std::collections::VecDeque;

    /// Nachgebauter Drucker: quittiert Rahmen, beantwortet Abfragen, meldet DONE nach PRINT.
    struct Attrappe {
        ausgang: VecDeque<u8>,
        empfangen: Vec<u8>,
        deckel_offen: bool,
    }

    impl Verbindung for Attrappe {
        fn senden(&mut self, daten: &[u8]) -> io::Result<()> {
            let nutz = entpacken(daten).expect("gültiger Rahmen");
            self.ausgang.extend(QUITTUNG);
            let text = String::from_utf8_lossy(&nutz).into_owned();
            if text.starts_with("SSSGET") {
                for befehl in text.split("\r\n").filter(|b| !b.is_empty()) {
                    let antwort = match befehl {
                        "SSSGETPAPER" => "SSSGETPAPER:YES".to_string(),
                        "SSSGETCAP" if self.deckel_offen => "SSSGETCAP:OPEN".to_string(),
                        "SSSGETCAP" => "SSSGETCAP:CLOSE".to_string(),
                        "SSSGETTYPE" => "SSSGETTYPE:D530 Pro".to_string(),
                        andere => format!("{andere}:1"),
                    };
                    self.ausgang.extend(format!("{antwort}\r\n").bytes());
                }
            } else {
                self.empfangen.extend(&nutz);
                let text = String::from_utf8_lossy(&self.empfangen);
                if text.ends_with("\r\n") && text.trim_end().rsplit("\r\n").next().is_some_and(|z| z.starts_with("PRINT ")) {
                    self.ausgang.extend(b"SSSGETPRINTING:DOING\r\nSSSGETPRINTING:DONE\r\n");
                }
            }
            Ok(())
        }
        fn lesen(&mut self, _warten: Duration) -> io::Result<Vec<u8>> {
            Ok(self.ausgang.drain(..).collect())
        }
    }

    fn dienst(deckel_offen: bool) -> (Druckerdienst, Receiver<Meldung>) {
        let (tx, rx) = mpsc::channel();
        let d = Druckerdienst::starten_mit(
            Box::new(move |_a| {
                Ok(Box::new(Attrappe { ausgang: VecDeque::new(), empfangen: Vec::new(), deckel_offen })
                    as Box<dyn Verbindung>)
            }),
            move |m| {
                let _ = tx.send(m);
            },
        );
        (d, rx)
    }

    fn warten(rx: &Receiver<Meldung>, mut passt: impl FnMut(&Meldung) -> bool) -> Meldung {
        loop {
            let m = rx.recv_timeout(Duration::from_secs(10)).expect("Meldung kommt");
            if passt(&m) {
                return m;
            }
        }
    }

    fn zustand(m: Meldung) -> Zustand {
        match m {
            Meldung::Zustand(z) => z,
            andere => panic!("kein Zustand: {andere:?}"),
        }
    }

    #[test]
    fn verbinden_drucken_trennen() {
        let (d, rx) = dienst(false);
        d.senden(Befehl::Verbinden(Geraeteprofil::d530_pro()));
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.stufe != Stufe::Laeuft)));
        assert_eq!(z, Zustand { stufe: Stufe::Bereit, text: "verbunden · Papier eingelegt · Deckel zu".into(), aktiv: true });

        let profil = Geraeteprofil::d530_pro();
        let etikett = Etikett::leer(58.0, 40.0, 3.0);
        d.senden(Befehl::Drucken { etikett, profil, anzahl: 1, titel: "Test".into() });
        let fertig = warten(&rx, |m| matches!(m, Meldung::Fertig(_)));
        assert_eq!(fertig, Meldung::Fertig(Ok("Test gedruckt".into())));

        d.senden(Befehl::Trennen);
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if !z.aktiv)));
        assert_eq!(z.stufe, Stufe::Getrennt);
    }

    #[test]
    fn deckel_offen_ist_warnung_und_abfrage_liefert_typ() {
        let (d, rx) = dienst(true);
        d.senden(Befehl::Abfragen(Geraeteprofil::d530_pro()));
        let info = warten(&rx, |m| matches!(m, Meldung::Info(_)));
        let Meldung::Info(text) = info else { unreachable!() };
        assert!(text.starts_with("D530 Pro · "), "{text}");
        assert!(text.contains("Deckel OPEN"), "{text}");

        d.senden(Befehl::Verbinden(Geraeteprofil::d530_pro()));
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.aktiv && z.stufe != Stufe::Laeuft)));
        assert_eq!(z.stufe, Stufe::Warnung);
        assert_eq!(z.text, "verbunden · Papier eingelegt · Deckel offen");
        let Meldung::Druckerdaten(Some(d)) = warten(&rx, |m| matches!(m, Meldung::Druckerdaten(Some(_)))) else { unreachable!() };
        assert_eq!((d.modell.as_str(), d.papier, d.deckel_zu), ("D530 Pro", Some(true), Some(false)));
    }

    #[test]
    fn serie_mit_fortschritt_und_abbruch() {
        let (d, rx) = dienst(false);
        let profil = Geraeteprofil::d530_pro();
        let teile: Vec<Serienteil> =
            [1, 2, 1].iter().map(|&anzahl| Serienteil { etikett: Etikett::leer(58.0, 40.0, 3.0), anzahl }).collect();
        let abbruch = Arc::new(AtomicBool::new(false));
        d.senden(Befehl::Serie { teile: teile.clone(), profil: profil.clone(), titel: "Seriendruck".into(), abbruch });
        let mut texte = Vec::new();
        let fertig = warten(&rx, |m| {
            if let Meldung::Fortschritt { text, .. } = m {
                texte.push(text.clone());
            }
            matches!(m, Meldung::Fertig(_))
        });
        assert_eq!(fertig, Meldung::Fertig(Ok("Seriendruck: 3 von 3 Datensätzen (4 Etiketten) gedruckt".into())));
        assert!(texte.iter().any(|t| t.starts_with("Datensatz 3 von 3 · ")), "{texte:?}");

        let abbruch = Arc::new(AtomicBool::new(true));
        d.senden(Befehl::Serie { teile, profil, titel: "Seriendruck".into(), abbruch });
        let fertig = warten(&rx, |m| matches!(m, Meldung::Fertig(_)));
        assert_eq!(
            fertig,
            Meldung::Fertig(Ok("Seriendruck: abgebrochen – 0 von 3 Datensätzen (0 Etiketten) gedruckt".into()))
        );
    }

    #[test]
    fn serie_ueber_netzwerk_je_datensatz_ein_auftrag() {
        use std::io::Read;
        let lauscher = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = lauscher.local_addr().unwrap().port();
        let empfang = std::thread::spawn(move || {
            let mut auftraege = Vec::new();
            for _ in 0..3 {
                let (mut s, _) = lauscher.accept().unwrap();
                let mut daten = Vec::new();
                s.read_to_end(&mut daten).unwrap();
                auftraege.push(String::from_utf8_lossy(&daten).into_owned());
            }
            auftraege
        });
        let (d, rx) = dienst(false);
        let mut profil = Geraeteprofil::d530_pro();
        profil.anschluss =
            Anschluss { art: anschluss::Anschlussart::Netzwerk, netz_adresse: "127.0.0.1".into(), netz_port: port, ..Anschluss::default() };
        let teile: Vec<Serienteil> =
            [1, 3, 1].iter().map(|&anzahl| Serienteil { etikett: Etikett::leer(58.0, 40.0, 3.0), anzahl }).collect();
        d.senden(Befehl::Serie { teile, profil, titel: "Seriendruck".into(), abbruch: Arc::new(AtomicBool::new(false)) });
        let fertig = warten(&rx, |m| matches!(m, Meldung::Fertig(_)));
        assert_eq!(fertig, Meldung::Fertig(Ok("Seriendruck: 3 von 3 Datensätzen (5 Etiketten) übertragen".into())));
        let auftraege = empfang.join().unwrap();
        assert!(auftraege[1].contains("PRINT 3,1") && auftraege[2].contains("PRINT 1,1"), "{:?}", &auftraege[1][..60]);
    }

    #[test]
    fn netzwerk_ohne_ziel_ist_fehler() {
        let (d, rx) = dienst(false);
        let mut p = Geraeteprofil::d530_pro();
        p.anschluss = Anschluss { art: anschluss::Anschlussart::Netzwerk, netz_adresse: String::new(), ..Anschluss::default() };
        d.senden(Befehl::Verbinden(p));
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.stufe != Stufe::Laeuft)));
        assert_eq!(z.stufe, Stufe::Fehler);
        assert!(z.aktiv);
    }

    #[test]
    fn s1_ueber_bluetooth_mit_steuerprotokoll() {
        use crate::clabel::tests::TestS1;
        let t = TestS1::neu();
        let (bits, tspl, weg, papierart) = (t.zustand.clone(), t.tspl.clone(), t.weg.clone(), t.papierart.clone());
        let geraet = std::sync::Mutex::new(Some(t));
        let (tx, rx) = mpsc::channel();
        let d = Druckerdienst::starten_mit(
            Box::new(move |p| {
                assert_eq!((p.anschluss.bluetooth_mac.as_str(), p.anschluss.spp_kanal), ("12:34:56:78:9A:BC", 1));
                let t = geraet.lock().unwrap().take().expect("nur eine Verbindung");
                Ok(Box::new(t) as Box<dyn Verbindung>)
            }),
            move |m| {
                let _ = tx.send(m);
            },
        );
        let mut p = Geraeteprofil::s1();
        p.anschluss.bluetooth_mac = "12:34:56:78:9A:BC".into();
        p.anschluss.art = crate::anschluss::Anschlussart::Bluetooth;
        d.senden(Befehl::Verbinden(p.clone()));
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.stufe != Stufe::Laeuft)));
        assert_eq!(z, Zustand { stufe: Stufe::Bereit, text: "verbunden · Papier eingelegt · Deckel zu · Akku 80 %".into(), aktiv: true });
        let Meldung::Druckerdaten(Some(daten)) = warten(&rx, |m| matches!(m, Meldung::Druckerdaten(Some(_)))) else { unreachable!() };
        assert_eq!(daten.modell, "Clabel S1");
        assert_eq!(daten.firmware.as_deref(), Some("V1.2-20260626"));
        assert_eq!((daten.akku, daten.papier, daten.deckel_zu), (Some(80), Some(true), Some(true)));

        d.senden(Befehl::Abfragen(p.clone()));
        let Meldung::Info(text) = warten(&rx, |m| matches!(m, Meldung::Info(_))) else { unreachable!() };
        assert_eq!(
            text,
            "Clabel S1 · Firmware V1.2-20260626 (S1-CORE-99-Jun 26 2026 16:41:00) · Bluetooth S1-1A2B · Akku 80 % · \
             Papier eingelegt, Deckel zu · Papierart Lücke · schaltet nach 30 min ab · Speicherdruck an"
        );

        // Auto-Aus über die gehaltene Verbindung umstellen
        d.senden(Befehl::AutoAus { profil: p.clone(), minuten: 15 });
        assert_eq!(warten(&rx, |m| matches!(m, Meldung::AutoAus(_))), Meldung::AutoAus(Some(15)));
        assert_eq!(warten(&rx, |m| matches!(m, Meldung::Info(_))), Meldung::Info("Auto-Aus am Drucker auf 15 min gestellt".into()));

        d.senden(Befehl::Drucken { etikett: Etikett::leer(50.0, 30.0, 2.0), profil: p.clone(), anzahl: 2, titel: "Etikett".into() });
        assert_eq!(warten(&rx, |m| matches!(m, Meldung::Fertig(_))), Meldung::Fertig(Ok("Etikett an den Drucker übertragen".into())));
        let gesendet = String::from_utf8_lossy(&tspl.lock().unwrap()).into_owned();
        assert!(gesendet.starts_with("\r\nDENSITY 8\r\nREFERENCE 0,0\r\n"), "ohne SPEED: {:?}", &gesendet[..60]);
        assert!(gesendet.contains("SIZE 50 mm,30 mm\r\nGAP 2.00 mm,0.00 mm\r\n"));
        // gepackt wie die Hersteller-App: 400 × 240 Punkte in drei Streifen zu 80 Zeilen
        for y in [0, 80, 160] {
            assert!(gesendet.contains(&format!("BITMAP 0,{y},50,80,3,")), "Streifen ab Zeile {y}");
        }
        assert!(gesendet.ends_with("PRINT 2,1\r\n"));
        assert!(tspl.lock().unwrap().len() < 1000, "gepackt");

        // schwarze Marke: der Drucker wird umgestellt, der Auftrag nimmt BLINE
        tspl.lock().unwrap().clear();
        let marke = Geraeteprofil { etikettenart: crate::profil::Etikettenart::SchwarzeMarke, ..p.clone() };
        d.senden(Befehl::Drucken { etikett: Etikett::leer(50.0, 30.0, 3.0), profil: marke, anzahl: 1, titel: "Etikett".into() });
        let Meldung::Fertig(Ok(text)) = warten(&rx, |m| matches!(m, Meldung::Fertig(_))) else { panic!("Druck fehlgeschlagen") };
        assert_eq!(text, "Etikett an den Drucker übertragen – Papierart am Drucker auf schwarze Marke umgestellt");
        assert_eq!(*papierart.lock().unwrap(), 2);
        assert!(String::from_utf8_lossy(&tspl.lock().unwrap()).contains("BLINE 3.00 mm,0.00 mm"));

        // Deckel offen: kein Druck, Warnung im Zustand
        tspl.lock().unwrap().clear();
        *bits.lock().unwrap() = 0x01;
        d.senden(Befehl::Drucken { etikett: Etikett::leer(50.0, 30.0, 2.0), profil: p.clone(), anzahl: 1, titel: "Etikett".into() });
        assert_eq!(warten(&rx, |m| matches!(m, Meldung::Fertig(_))), Meldung::Fertig(Err("Drucker nicht bereit: Deckel offen".into())));
        assert!(tspl.lock().unwrap().is_empty());
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(_))));
        assert_eq!((z.stufe, z.text.as_str()), (Stufe::Warnung, "verbunden · Deckel offen · Akku 80 %"));

        // ausgeschaltet: die Abfrage merkt die Trennung
        weg.store(true, Ordering::Relaxed);
        d.senden(Befehl::Abfragen(p));
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.stufe == Stufe::Fehler)));
        assert!(!z.aktiv && z.text.starts_with("Verbindung verloren"), "{z:?}");
    }

    #[test]
    fn suchreihenfolge_gewaehlter_anschluss_zuerst() {
        use Anschlussart::*;
        let mut s1 = Geraeteprofil::s1();
        s1.anschluss.art = Cups;
        assert_eq!(suchreihenfolge(&s1), [Cups], "Bluetooth nur mit Adresse");
        s1.anschluss.art = Bluetooth;
        s1.anschluss.bluetooth_mac = "12:34:56:78:9A:BC".into();
        assert_eq!(suchreihenfolge(&s1), [Bluetooth, Cups]);
        s1.anschluss.art = Cups;
        assert_eq!(suchreihenfolge(&s1), [Cups, Bluetooth]);
        s1.anschluss.art = Usb;
        assert_eq!(suchreihenfolge(&s1), [Usb, Bluetooth, Cups], "USB direkt nur, wenn gewählt");
        let mut d530 = Geraeteprofil::d530_pro();
        d530.anschluss.bluetooth_mac = "12:34:56:78:9A:BC".into();
        assert_eq!(suchreihenfolge(&d530), [Bluetooth, Cups], "Netzwerk nur mit Adresse");
        d530.anschluss.netz_adresse = "192.168.77.5".into();
        assert_eq!(suchreihenfolge(&d530), [Bluetooth, Cups, Netzwerk]);
        assert_eq!(suchreihenfolge(&Geraeteprofil::b1()), [Bluetooth]);
    }

    #[test]
    fn suchen_nimmt_den_ersten_anschluss_der_antwortet() {
        // Bluetooth antwortet nicht, das Netzwerk schon
        let horcher = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = horcher.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        let d = Druckerdienst::starten_mit(
            Box::new(|_p| Err(io::Error::new(io::ErrorKind::TimedOut, "keine Antwort"))),
            move |m| {
                let _ = tx.send(m);
            },
        );
        let mut p = Geraeteprofil::d530_pro();
        p.anschluss.cups_warteschlange.clear();
        p.anschluss.netz_adresse = "127.0.0.1".into();
        p.anschluss.netz_port = port;
        d.senden(Befehl::Suchen(p));
        assert_eq!(
            warten(&rx, |m| matches!(m, Meldung::Anschluss { .. })),
            Meldung::Anschluss { modell: Modell::D530Pro, art: Anschlussart::Netzwerk }
        );
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.stufe != Stufe::Laeuft)));
        assert_eq!((z.stufe, z.aktiv), (Stufe::Bereit, true), "{z:?}");

        // keiner antwortet: Fehler mit den Gründen
        drop(horcher);
        let mut p = Geraeteprofil::s1();
        p.anschluss.cups_warteschlange = "gibt-es-nicht-xyz".into();
        d.senden(Befehl::Suchen(p));
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.stufe == Stufe::Fehler)));
        let erwartet = format!("kein Anschluss antwortet – Bluetooth (SPP): keine Antwort · {}: ", Anschlussart::Cups.name());
        assert!(z.text.starts_with(&erwartet), "{}", z.text);
    }

    #[test]
    fn pt_verbinden_abfragen_drucken_als_kette() {
        use crate::ptouch::tests::TestPt;
        let alles: Arc<std::sync::Mutex<Vec<u8>>> = Default::default();
        let (tx, rx) = mpsc::channel();
        let a = alles.clone();
        let d = Druckerdienst::starten_mit(
            Box::new(move |p| {
                assert!(p.modell.ist_band() && p.anschluss.spp_kanal == 1);
                let mut t = TestPt::neu();
                t.alles = a.clone();
                Ok(Box::new(t) as Box<dyn Verbindung>)
            }),
            move |m| {
                let _ = tx.send(m);
            },
        );
        let p = Geraeteprofil::pt_p300bt();
        d.senden(Befehl::Verbinden(p.clone()));
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.stufe != Stufe::Laeuft)));
        assert_eq!(z, Zustand { stufe: Stufe::Bereit, text: "verbunden · Band 12 mm, schwarz auf weiß".into(), aktiv: true });
        let Meldung::Druckerdaten(Some(daten)) = warten(&rx, |m| matches!(m, Meldung::Druckerdaten(Some(_)))) else { unreachable!() };
        assert_eq!(daten.modell, "Brother PT-P300BT");
        assert_eq!(daten.band.as_ref().map(|b| (b.breite_mm, b.art.as_str())), Some((12.0, "laminiertes Band")));
        assert!(daten.meldungen.is_empty());

        d.senden(Befehl::Abfragen(p.clone()));
        let Meldung::Info(text) = warten(&rx, |m| matches!(m, Meldung::Info(_))) else { unreachable!() };
        assert_eq!(text, "Brother PT-P300BT · Band 12 mm, laminiertes Band, schwarz auf weiß · keine Fehler");

        // Seriendruck mit drei Datensätzen: nur der letzte gibt das letzte Etikett aus
        alles.lock().unwrap().clear();
        let e = Etikett { lage: crate::etikett::Lage::Quer, ..Etikett::leer(12.0, 40.0, 0.0) };
        let teile: Vec<Serienteil> = [1, 2, 1].iter().map(|&anzahl| Serienteil { etikett: e.clone(), anzahl }).collect();
        d.senden(Befehl::Serie { teile, profil: p.clone(), titel: "Seriendruck".into(), abbruch: Arc::new(AtomicBool::new(false)) });
        let fertig = warten(&rx, |m| matches!(m, Meldung::Fertig(_)));
        assert_eq!(fertig, Meldung::Fertig(Ok("Seriendruck: 3 von 3 Datensätzen (4 Etiketten) gedruckt".into())));
        let gesendet = alles.lock().unwrap().clone();
        let ausgabe: Vec<u8> = gesendet.windows(4).filter(|w| w[..3] == *b"\x1biK").map(|w| w[3]).collect();
        assert_eq!(ausgabe, [0, 0, 0, 0x08], "Kette, nur die letzte Seite des letzten Auftrags wird ausgegeben");
        let rand: Vec<u8> = gesendet.windows(5).filter(|w| w[..3] == *b"\x1bid").map(|w| w[3]).collect();
        assert!(rand.iter().all(|&r| r == 18), "2,5 mm Rand = 18 Punkte: {rand:?}");

        // ohne Ausgeben: Kettendruck bis zum Ende, mit Hinweis
        let kette = Geraeteprofil { band: crate::profil::Bandeinstellungen { letztes_ausgeben: false, ..Default::default() }, ..p };
        d.senden(Befehl::Drucken { etikett: e, profil: kette, anzahl: 1, titel: "Etikett".into() });
        let Meldung::Fertig(Ok(text)) = warten(&rx, |m| matches!(m, Meldung::Fertig(_))) else { panic!("Druck fehlgeschlagen") };
        assert!(text.starts_with("Etikett gedruckt – das letzte Etikett steckt noch im Drucker"), "{text}");
    }

    #[test]
    fn b1_verbinden_abfragen_drucken() {
        use crate::niimbot::tests::{Protokoll, TestB1};
        use std::sync::Mutex;
        let geteilt = Arc::new(Mutex::new(Protokoll::default()));
        let (tx, rx) = mpsc::channel();
        let g = geteilt.clone();
        let d = Druckerdienst::starten_mit(
            Box::new(move |p| {
                assert!(p.modell.bluetooth_le(), "der B1 spricht Bluetooth LE");
                let (mut t, _) = TestB1::neu();
                t.protokoll = g.clone();
                Ok(Box::new(t) as Box<dyn Verbindung>)
            }),
            move |m| {
                let _ = tx.send(m);
            },
        );
        let p = Geraeteprofil::b1();
        d.senden(Befehl::Verbinden(p.clone()));
        let z = zustand(warten(&rx, |m| matches!(m, Meldung::Zustand(z) if z.stufe != Stufe::Laeuft)));
        assert_eq!(z, Zustand { stufe: Stufe::Bereit, text: "verbunden · Papier eingelegt · Deckel zu · Akku 100 %".into(), aktiv: true });
        let Meldung::Druckerdaten(Some(daten)) = warten(&rx, |m| matches!(m, Meldung::Druckerdaten(Some(_)))) else { unreachable!() };
        assert_eq!(daten.modell, "NIIMBOT B1");
        assert_eq!((daten.seriennummer.as_deref(), daten.firmware.as_deref()), (Some("G327071185"), Some("5.22")));
        assert_eq!((daten.akku, daten.papier, daten.deckel_zu), (Some(100), Some(true), Some(true)));
        let rolle = daten.rolle.expect("Rolle mit RFID");
        assert_eq!((rolle.barcode.as_str(), rolle.gesamt, rolle.verbraucht), ("10262260", 276, 153));
        assert_eq!(crate::rollen::groesse(&rolle.barcode, &Default::default()), Some((50.0, 30.0)));

        d.senden(Befehl::Abfragen(p.clone()));
        let Meldung::Info(text) = warten(&rx, |m| matches!(m, Meldung::Info(_))) else { unreachable!() };
        assert!(text.starts_with("NIIMBOT B1 · Seriennr. G327071185 · Firmware 5.22 · Hardware 5.10 · "), "{text}");
        assert!(text.ends_with("Rolle 10262260: 123 von 276 Etiketten übrig"), "{text}");

        geteilt.lock().unwrap().gesendet.clear();
        let mut e = Etikett::leer(50.0, 30.0, 3.0);
        e.objekte.push(crate::etikett::Objekt::Flaeche(crate::etikett::FlaechenObjekt {
            x_mm: 5.0, y_mm: 5.0, breite_mm: 20.0, hoehe_mm: 10.0, grau_prozent: 100.0,
            merkmale: Default::default(),
        }));
        d.senden(Befehl::Drucken { etikett: e, profil: p, anzahl: 2, titel: "Etikett".into() });
        let fertig = warten(&rx, |m| matches!(m, Meldung::Fertig(_)));
        assert_eq!(fertig, Meldung::Fertig(Ok("Etikett gedruckt".into())));
        let gesendet = geteilt.lock().unwrap().gesendet.clone();
        let groesse = gesendet.iter().find(|p| p.befehl == crate::niimbot::anfrage::SEITENGROESSE).unwrap();
        assert_eq!(groesse.daten, [0, 240, 1, 128, 0, 2], "240 Zeilen × 384 Punkte, 2 Kopien");
        let dichte = gesendet.iter().find(|p| p.befehl == crate::niimbot::anfrage::DICHTE).unwrap();
        assert_eq!(dichte.daten, [3], "Dichte 3");
        assert_eq!(gesendet.last().unwrap().befehl, crate::niimbot::anfrage::DRUCKENDE);
    }
}
