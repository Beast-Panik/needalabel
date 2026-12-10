//! Anschlussarten und alles, was ohne gehaltene Verbindung geht:
//! Erreichbarkeit prüfen, Geräte auflisten, fertigen TSPL-Auftrag roh senden.
//!
//! Beim D530 Pro spricht nur Bluetooth (SPP) das Phomemo-Rahmenprotokoll mit Quittungen und
//! Statusabfragen. USB (über CUPS oder direkt) und Netzwerk bekommen denselben TSPL-Auftrag ohne
//! Rahmen – so, wie ihn auch der Phomemo-CUPS-Filter per USB schickt. Der Clabel S1 bekommt
//! seinen TSPL-Auftrag auf jedem Weg roh.
//!
//! Unter Windows tritt die Windows-Druckwarteschlange an die Stelle von CUPS und usbprint.sys an
//! die Stelle von `/dev/usb/lp*` (siehe `windruck`); die Anschlussart heißt intern weiter `Cups`,
//! damit gespeicherte Einstellungen auf beiden Systemen gelten.

use std::io::{self, Write};
use std::net::{TcpStream, ToSocketAddrs};
#[cfg(not(windows))]
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anschlussart {
    #[default]
    Bluetooth,
    Cups,
    Usb,
    Netzwerk,
}

impl Anschlussart {
    pub const ALLE: [Anschlussart; 4] =
        [Anschlussart::Bluetooth, Anschlussart::Cups, Anschlussart::Usb, Anschlussart::Netzwerk];

    pub fn name(self) -> &'static str {
        match self {
            Anschlussart::Bluetooth => "Bluetooth (SPP)",
            Anschlussart::Cups if cfg!(windows) => "Windows-Drucker",
            Anschlussart::Cups => "USB über CUPS",
            Anschlussart::Usb => "USB direkt",
            Anschlussart::Netzwerk => "Netzwerk (TCP)",
        }
    }

    pub fn index(self) -> usize {
        Self::ALLE.iter().position(|a| *a == self).unwrap_or(0)
    }

    pub fn aus_index(i: usize) -> Self {
        Self::ALLE.get(i).copied().unwrap_or_default()
    }
}

/// Gewählte Anschlussart samt den Angaben aller Arten (bleiben beim Umschalten erhalten).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Anschluss {
    pub art: Anschlussart,
    pub bluetooth_mac: String,
    pub spp_kanal: u8,
    pub cups_warteschlange: String,
    pub usb_geraet: String,
    pub netz_adresse: String,
    pub netz_port: u16,
}

impl Default for Anschluss {
    /// Vorgaben für den Phomemo D530 Pro; die Bluetooth-Adresse trägt man selbst ein.
    fn default() -> Self {
        Anschluss {
            art: Anschlussart::Bluetooth,
            bluetooth_mac: String::new(),
            spp_kanal: 1,
            cups_warteschlange: "D530-Pro".into(),
            usb_geraet: USB_VORGABE.into(),
            netz_adresse: String::new(),
            netz_port: 9100,
        }
    }
}

/// Vorgabe für „USB direkt“: unter Linux die übliche Gerätedatei, unter Windows nichts (dort
/// heißen die Geräte nach ihrer USB-Kennung und werden aus der Liste gewählt).
pub const USB_VORGABE: &str = if cfg!(windows) { "" } else { "/dev/usb/lp1" };

impl Anschluss {
    /// Ziel der gewählten Art, z. B. „12:34:56:78:9A:BC“ oder „Warteschlange D530-Pro“.
    pub fn ziel(&self) -> String {
        match self.art {
            Anschlussart::Bluetooth => self.bluetooth_mac.clone(),
            Anschlussart::Cups => format!("Warteschlange {}", self.cups_warteschlange),
            Anschlussart::Usb if cfg!(windows) => usb_kurzname(&self.usb_geraet),
            Anschlussart::Usb => self.usb_geraet.clone(),
            Anschlussart::Netzwerk => format!("{}:{}", self.netz_adresse, self.netz_port),
        }
    }

    pub fn beschreibung(&self) -> String {
        format!("{} · {}", self.art.name(), self.ziel())
    }

    /// Bluetooth: die Verbindung wird gehalten (D530 Pro mit Phomemo-Rahmen, B1, PT-P300BT, S1);
    /// alle anderen Wege werden je Druck neu geöffnet.
    pub fn ist_bluetooth(&self) -> bool {
        self.art == Anschlussart::Bluetooth
    }

    /// Gleiches Ziel (für die Frage, ob eine gehaltene Verbindung weiter passt).
    pub fn gleiches_ziel(&self, anderer: &Anschluss) -> bool {
        self.art == anderer.art && self.ziel() == anderer.ziel() && self.spp_kanal == anderer.spp_kanal
    }
}

/// Ergebnis einer Prüfung ohne gehaltene Verbindung.
#[derive(Clone, Debug, PartialEq)]
pub struct Pruefung {
    pub bereit: bool,
    pub text: String,
}

pub(crate) fn ok(text: impl Into<String>) -> Pruefung {
    Pruefung { bereit: true, text: text.into() }
}

pub(crate) fn nicht(text: impl Into<String>) -> Pruefung {
    Pruefung { bereit: false, text: text.into() }
}

/// Prüft CUPS, USB und Netzwerk (Bluetooth prüft der Druckerdienst über die Verbindung selbst).
pub fn pruefen(a: &Anschluss) -> Pruefung {
    match a.art {
        Anschlussart::Bluetooth => nicht("Bluetooth wird über die Verbindung geprüft"),
        Anschlussart::Cups => cups_pruefen(&a.cups_warteschlange),
        Anschlussart::Usb => usb_pruefen(&a.usb_geraet),
        Anschlussart::Netzwerk => netz_pruefen(&a.netz_adresse, a.netz_port),
    }
}

/// Windows-Gerätepfad `\\?\usb#vid_28e9&pid_02a5#…` kurz als „USB 28e9:02a5“ (unter Linux unverändert)
fn usb_kurzname(pfad: &str) -> String {
    let k = pfad.to_ascii_lowercase();
    let wert = |s: &str| k.find(s).and_then(|i| k.get(i + s.len()..i + s.len() + 4));
    match (wert("vid_"), wert("pid_")) {
        (Some(v), Some(p)) => format!("USB {v}:{p}"),
        _ => pfad.to_string(),
    }
}

/// Programm mit englischer Ausgabe aufrufen (für sicheres Auswerten), stdout bei Erfolg.
#[cfg(not(windows))]
fn befehl(programm: &str, argumente: &[&str]) -> Option<String> {
    let aus = Command::new(programm).args(argumente).env("LC_ALL", "C").output().ok()?;
    aus.status.success().then(|| String::from_utf8_lossy(&aus.stdout).into_owned())
}

// ---------------------------------------------------------------- CUPS

/// Aktive CUPS-Warteschlangen (`lpstat -e`), unter Windows die Drucker der Windows-Druckwarteschlange.
#[cfg(windows)]
pub fn cups_warteschlangen() -> Vec<String> {
    crate::windruck::warteschlangen()
}

/// Aktive CUPS-Warteschlangen (`lpstat -e`), unter Windows die Drucker der Windows-Druckwarteschlange.
#[cfg(not(windows))]
pub fn cups_warteschlangen() -> Vec<String> {
    befehl("lpstat", &["-e"])
        .map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

/// Seriennummer aus einer CUPS-Geräteadresse wie `usb:///D530%20Pro?serial=Q750G0000000000`.
#[cfg_attr(windows, allow(dead_code))]
fn usb_serie_aus_uri(uri: &str) -> Option<String> {
    if !uri.starts_with("usb:") {
        return None;
    }
    let rest = uri.split_once("serial=")?.1;
    Some(rest.split('&').next().unwrap_or(rest).to_string())
}

fn cups_pruefen(q: &str) -> Pruefung {
    let q = q.trim();
    if q.is_empty() {
        return nicht("keine Warteschlange gewählt");
    }
    #[cfg(windows)]
    return crate::windruck::pruefen(q);
    #[cfg(not(windows))]
    cups_pruefen_lpstat(q)
}

#[cfg(not(windows))]
fn cups_pruefen_lpstat(q: &str) -> Pruefung {
    let Some(p) = befehl("lpstat", &["-p", q]) else {
        return nicht(format!("Warteschlange {q} nicht gefunden (läuft CUPS?)"));
    };
    if p.contains("disabled") {
        return nicht(angehalten_text(q, &p));
    }
    let wartend = befehl("lpstat", &["-o", q]).map(|t| t.lines().filter(|l| !l.trim().is_empty()).count());
    let auftraege = match wartend {
        Some(0) | None => String::new(),
        Some(1) => " · 1 Auftrag wartet".into(),
        Some(n) => format!(" · {n} Aufträge warten"),
    };
    let uri = befehl("lpstat", &["-v", q]).and_then(|v| v.split_once(": ").map(|(_, u)| u.trim().to_string()));
    match uri.as_deref().and_then(usb_serie_aus_uri) {
        Some(serie) => match usb_mit_serie(&serie) {
            Some(Some(name)) => ok(format!("Warteschlange bereit · {name} per USB angeschlossen{auftraege}")),
            Some(None) => nicht(format!(
                "Warteschlange bereit, aber der Drucker ist nicht per USB angeschlossen oder aus{auftraege}"
            )),
            None => ok(format!("Warteschlange bereit{auftraege}")),
        },
        None => ok(format!("Warteschlange bereit{auftraege}")),
    }
}

/// Text zu einer angehaltenen Warteschlange; der Grund steht in der Zeile nach `lpstat -p`.
/// „Unplugged or turned off“ setzt das System, wenn ein USB-Drucker ausgesteckt wird, und gibt
/// die Warteschlange beim Einstecken von selbst wieder frei.
#[cfg_attr(windows, allow(dead_code))]
fn angehalten_text(q: &str, lpstat: &str) -> String {
    let grund = lpstat.lines().nth(1).map(str::trim).filter(|g| !g.is_empty() && *g != "-");
    match grund {
        Some(g) if g.contains("Unplugged") => {
            format!("Warteschlange {q} angehalten – Drucker ausgesteckt oder aus (beim Einstecken wieder frei)")
        }
        Some(g) => format!("Warteschlange {q} ist angehalten ({g})"),
        None => format!("Warteschlange {q} ist angehalten"),
    }
}

/// Übergibt den Auftrag roh an CUPS und liefert die Auftragsnummer (z. B. „D530-Pro-12“);
/// unter Windows als Rohdaten (RAW) an die Windows-Druckwarteschlange.
#[cfg(windows)]
fn cups_senden(q: &str, auftrag: &[u8]) -> Result<String, String> {
    crate::windruck::senden(q, auftrag)
}

/// Übergibt den Auftrag roh an CUPS und liefert die Auftragsnummer (z. B. „D530-Pro-12“).
#[cfg(not(windows))]
fn cups_senden(q: &str, auftrag: &[u8]) -> Result<String, String> {
    let mut kind = Command::new("lp")
        .args(["-d", q, "-o", "raw", "-t", "needalabel"])
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("lp starten: {e}"))?;
    if let Some(mut eingabe) = kind.stdin.take() {
        eingabe.write_all(auftrag).map_err(|e| format!("an lp übergeben: {e}"))?;
    }
    let aus = kind.wait_with_output().map_err(|e| format!("lp: {e}"))?;
    if !aus.status.success() {
        return Err(format!("CUPS: {}", String::from_utf8_lossy(&aus.stderr).trim()));
    }
    // „request id is D530-Pro-12 (1 file(s))“
    let text = String::from_utf8_lossy(&aus.stdout);
    Ok(text.split_whitespace().nth(3).unwrap_or("?").to_string())
}

/// Ist der Auftrag in der Windows-Druckwarteschlange noch nicht abgeschlossen?
#[cfg(windows)]
pub fn cups_auftrag_offen(q: &str, nummer: &str) -> bool {
    crate::windruck::auftrag_offen(q, nummer)
}

/// Ist der CUPS-Auftrag noch nicht abgeschlossen?
#[cfg(not(windows))]
pub fn cups_auftrag_offen(q: &str, nummer: &str) -> bool {
    befehl("lpstat", &["-W", "not-completed", "-o", q])
        .map(|t| t.lines().any(|l| l.split_whitespace().next() == Some(nummer)))
        .unwrap_or(false)
}

// ---------------------------------------------------------------- USB

/// USB-Drucker unter Windows (usbprint.sys): Gerätepfad und Anzeige
#[cfg(windows)]
pub fn usb_geraete() -> Vec<(String, String)> {
    crate::windruck::usb_geraete()
}

/// USB-Druckergeräte (`/dev/usb/lp*`) mit Hersteller und Name, soweit bekannt.
#[cfg(not(windows))]
pub fn usb_geraete() -> Vec<(String, String)> {
    let mut liste: Vec<(String, String)> = std::fs::read_dir("/dev/usb")
        .map(|d| {
            d.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    name.starts_with("lp").then(|| {
                        let pfad = format!("/dev/usb/{name}");
                        let anzeige = match usb_geraetename(&pfad) {
                            Some(n) => format!("{name} – {n}"),
                            None => pfad.clone(),
                        };
                        (pfad, anzeige)
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    liste.sort();
    liste
}

#[cfg(target_os = "linux")]
fn lies(pfad: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(pfad).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// „QIN LabelPrinter“ aus /sys/class/usbmisc/lpN/device/..
#[cfg(target_os = "linux")]
fn usb_geraetename(pfad: &str) -> Option<String> {
    let name = std::path::Path::new(pfad).file_name()?.to_string_lossy().into_owned();
    let geraet = std::fs::canonicalize(format!("/sys/class/usbmisc/{name}/device")).ok()?.join("..");
    let teile: Vec<String> = [lies(&geraet.join("manufacturer")), lies(&geraet.join("product"))]
        .into_iter()
        .flatten()
        .collect();
    (!teile.is_empty()).then(|| teile.join(" "))
}

#[cfg(all(not(target_os = "linux"), not(windows)))]
fn usb_geraetename(_pfad: &str) -> Option<String> {
    None
}

/// Sucht ein USB-Gerät mit dieser Seriennummer: Some(Some(Name)) gefunden, Some(None) nicht
/// gefunden, None = auf diesem System nicht prüfbar.
#[cfg(target_os = "linux")]
fn usb_mit_serie(serie: &str) -> Option<Option<String>> {
    let Ok(d) = std::fs::read_dir("/sys/bus/usb/devices") else { return None };
    for e in d.flatten() {
        let p = e.path();
        if lies(&p.join("serial")).as_deref() == Some(serie) {
            let name = lies(&p.join("product")).unwrap_or_else(|| "Drucker".into());
            return Some(Some(name));
        }
    }
    Some(None)
}

#[cfg(all(not(target_os = "linux"), not(windows)))]
fn usb_mit_serie(_serie: &str) -> Option<Option<String>> {
    None
}

#[cfg(target_os = "linux")]
fn schreibbar(pfad: &str) -> bool {
    let Ok(c) = std::ffi::CString::new(pfad) else { return false };
    // SAFETY: gültige, nullterminierte Zeichenkette; access ändert nichts
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(all(not(target_os = "linux"), not(windows)))]
fn schreibbar(_pfad: &str) -> bool {
    true
}

#[cfg(not(windows))]
const LP_KURZ: &str = "keine Schreibrechte (Gruppe lp fehlt)";
const LP_HINWEIS: &str = "keine Schreibrechte – dafür muss der Nutzer in der Gruppe lp sein \
                          (sudo usermod -aG lp $USER, danach neu anmelden)";

#[cfg(windows)]
fn usb_pruefen(pfad: &str) -> Pruefung {
    crate::windruck::usb_pruefen(pfad)
}

#[cfg(not(windows))]
fn usb_pruefen(pfad: &str) -> Pruefung {
    let pfad = pfad.trim();
    if pfad.is_empty() {
        return nicht("kein USB-Gerät gewählt");
    }
    if !std::path::Path::new(pfad).exists() {
        return nicht(format!("{pfad} fehlt – Drucker aus oder nicht angeschlossen"));
    }
    let name = usb_geraetename(pfad).unwrap_or_else(|| "Gerät".into());
    if !schreibbar(pfad) {
        return nicht(format!("{name} angeschlossen, aber {LP_KURZ}"));
    }
    ok(format!("{name} angeschlossen"))
}

// ---------------------------------------------------------------- Netzwerk

fn netz_verbinden(adresse: &str, port: u16, warten: Duration) -> io::Result<TcpStream> {
    let adresse = adresse.trim();
    if adresse.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "keine Adresse eingetragen"));
    }
    let mut letzter = io::Error::new(io::ErrorKind::NotFound, "Adresse nicht auflösbar");
    for ziel in (adresse, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&ziel, warten) {
            Ok(s) => return Ok(s),
            Err(e) => letzter = e,
        }
    }
    Err(letzter)
}

fn netz_pruefen(adresse: &str, port: u16) -> Pruefung {
    match netz_verbinden(adresse, port, Duration::from_millis(1500)) {
        Ok(_) => ok(format!("Drucker unter {}:{port} erreichbar", adresse.trim())),
        Err(e) => nicht(format!("nicht erreichbar: {e}")),
    }
}

// ---------------------------------------------------------------- Senden

fn stueckweise(w: &mut impl Write, daten: &[u8], melden: &mut impl FnMut(usize, usize)) -> io::Result<()> {
    let mut gesendet = 0;
    for teil in daten.chunks(4096) {
        w.write_all(teil)?;
        gesendet += teil.len();
        melden(gesendet, daten.len());
    }
    w.flush()
}

/// Ergebnis eines rohen Versands.
#[derive(Clone, Debug, PartialEq)]
pub enum Versand {
    /// Daten sind beim Gerät bzw. Drucker angekommen
    Uebertragen(String),
    /// An CUPS übergeben; die Nummer lässt sich mit [`cups_auftrag_offen`] verfolgen
    BeiCups { warteschlange: String, nummer: String },
}

/// Sendet einen fertigen TSPL-Auftrag ohne Rahmen (CUPS, USB direkt, Netzwerk).
/// `melden(gesendet, gesamt)` bekommt den Fortschritt in Byte.
pub fn roh_senden(
    a: &Anschluss,
    auftrag: &[u8],
    mut melden: impl FnMut(usize, usize),
) -> Result<Versand, String> {
    match a.art {
        Anschlussart::Bluetooth => Err("Bluetooth braucht das Rahmenprotokoll".into()),
        Anschlussart::Cups => {
            let q = a.cups_warteschlange.trim().to_string();
            let nummer = cups_senden(&q, auftrag)?;
            melden(auftrag.len(), auftrag.len());
            Ok(Versand::BeiCups { warteschlange: q, nummer })
        }
        Anschlussart::Usb => {
            let pfad = a.usb_geraet.trim();
            let mut f = std::fs::OpenOptions::new().write(true).open(pfad).map_err(|e| {
                if e.kind() == io::ErrorKind::PermissionDenied && !cfg!(windows) {
                    format!("{pfad}: {LP_HINWEIS}")
                } else {
                    format!("{pfad}: {e}")
                }
            })?;
            stueckweise(&mut f, auftrag, &mut melden).map_err(|e| format!("{pfad}: {e}"))?;
            Ok(Versand::Uebertragen(format!("an {pfad} übertragen")))
        }
        Anschlussart::Netzwerk => {
            let mut s = netz_verbinden(&a.netz_adresse, a.netz_port, Duration::from_secs(3))
                .map_err(|e| format!("Verbindung: {e}"))?;
            s.set_write_timeout(Some(Duration::from_secs(15))).ok();
            stueckweise(&mut s, auftrag, &mut melden).map_err(|e| format!("Senden: {e}"))?;
            let _ = s.shutdown(std::net::Shutdown::Write);
            Ok(Versand::Uebertragen(format!("an {} übertragen", a.ziel())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serie_aus_cups_adresse() {
        assert_eq!(
            usb_serie_aus_uri("usb:///D530%20Pro?serial=Q750G0000000000").as_deref(),
            Some("Q750G0000000000")
        );
        assert_eq!(usb_serie_aus_uri("usb://X/Y?serial=AB&interface=1").as_deref(), Some("AB"));
        assert_eq!(usb_serie_aus_uri("bjnp://192.168.77.250:8611"), None);
    }

    #[test]
    fn grund_einer_angehaltenen_warteschlange() {
        let p = "printer S1 disabled since Sat Dec  5 06:16:21 2026 -\n\tUnplugged or turned off\n";
        assert_eq!(angehalten_text("S1", p), "Warteschlange S1 angehalten – Drucker ausgesteckt oder aus (beim Einstecken wieder frei)");
        assert_eq!(angehalten_text("S1", "printer S1 disabled since …\n\tPaused\n"), "Warteschlange S1 ist angehalten (Paused)");
        assert_eq!(angehalten_text("S1", "printer S1 disabled since …\n"), "Warteschlange S1 ist angehalten");
    }

    #[test]
    fn netzwerk_versand_kommt_an() {
        use std::io::Read;
        let horcher = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = horcher.local_addr().unwrap().port();
        let faden = std::thread::spawn(move || {
            let (mut s, _) = horcher.accept().unwrap();
            let mut alles = Vec::new();
            s.read_to_end(&mut alles).unwrap();
            alles
        });
        let a = Anschluss {
            art: Anschlussart::Netzwerk,
            netz_adresse: "127.0.0.1".into(),
            netz_port: port,
            ..Anschluss::default()
        };
        let daten: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
        let mut zuletzt = 0;
        let r = roh_senden(&a, &daten, |g, _| zuletzt = g);
        assert!(matches!(r, Ok(Versand::Uebertragen(_))), "{r:?}");
        assert_eq!(zuletzt, daten.len());
        assert_eq!(faden.join().unwrap(), daten);
    }
}
