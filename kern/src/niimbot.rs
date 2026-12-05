//! NIIMBOT-Protokoll für den B1: Rahmen, Befehle, Zeilenkodierung, Antworten und Druckablauf.
//!
//! Rahmen: `55 55 | Befehl | Länge | Daten | XOR(Befehl, Länge, Daten) | AA AA`, die
//! Verbindungsanfrage zusätzlich mit vorangestelltem `03`.
//!
//! Befehlsnummern, Datenlayouts, Zeilenkodierung und Druckablauf sind aus niimbluelib von
//! MultiMote (MIT-Lizenz) übernommen, über den Python-Nachbau niimdesk; siehe
//! `THIRD_PARTY_NOTICES.md`. Die Testdaten stammen aus echtem B1-Verkehr (Firmware 5.22)
//! aus den Testaufzeichnungen von niimbluelib.
//!
//! Der Ablauf ist synchron und läuft über eine [`Verbindung`] (beim B1 Bluetooth LE),
//! damit er im Druckerdienst-Faden genauso läuft wie der Phomemo-Ablauf.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::raster::Bild1Bit;
use crate::transport::Verbindung;

const KOPF: [u8; 2] = [0x55, 0x55];
const ENDE: [u8; 2] = [0xAA, 0xAA];
/// Kopf + Befehl + Länge + Prüfsumme + Ende
const RAHMEN: usize = 7;

/// Anfragen (Rechner → Drucker)
pub mod anfrage {
    pub const DRUCKSTART: u8 = 0x01;
    pub const SEITENSTART: u8 = 0x03;
    pub const SEITENGROESSE: u8 = 0x13;
    pub const RFID: u8 = 0x1A;
    pub const DICHTE: u8 = 0x21;
    pub const ETIKETTENART: u8 = 0x23;
    pub const DRUCKERINFO: u8 = 0x40;
    pub const ZEILE_INDIZIERT: u8 = 0x83;
    pub const LEERE_ZEILEN: u8 = 0x84;
    pub const ZEILE: u8 = 0x85;
    pub const DRUCKSTATUS: u8 = 0xA3;
    pub const STATUSDATEN: u8 = 0xA5;
    pub const VERBINDEN: u8 = 0xC1;
    pub const ABBRECHEN: u8 = 0xDA;
    pub const HERZSCHLAG: u8 = 0xDC;
    pub const SEITENENDE: u8 = 0xE3;
    pub const DRUCKENDE: u8 = 0xF3;
}

/// Antworten und unaufgeforderte Meldungen (Drucker → Rechner)
pub mod antwort {
    pub const NICHT_UNTERSTUETZT: u8 = 0x00;
    pub const DRUCKSTART: u8 = 0x02;
    pub const SEITENSTART: u8 = 0x04;
    pub const SEITENGROESSE: u8 = 0x14;
    pub const RFID: u8 = 0x1B;
    pub const DICHTE: u8 = 0x31;
    pub const ETIKETTENART: u8 = 0x33;
    pub const DRUCKSTATUS: u8 = 0xB3;
    pub const STATUSDATEN: u8 = 0xB5;
    pub const VERBINDEN: u8 = 0xC2;
    pub const ABBRECHEN: u8 = 0xD0;
    pub const HERZSCHLAG_ERWEITERT2: u8 = 0xD9;
    pub const DRUCKFEHLER: u8 = 0xDB;
    pub const HERZSCHLAG_ERWEITERT1: u8 = 0xDD;
    pub const HERZSCHLAG_EINFACH: u8 = 0xDE;
    pub const HERZSCHLAG_DRUCKERINFO: u8 = 0xDF;
    pub const SEITENENDE: u8 = 0xE4;
    pub const DRUCKENDE: u8 = 0xF4;
}

/// Unterarten der Druckerinfo-Anfrage; die Antwort hat den Befehl `0x40 + Art`.
pub mod info {
    pub const MODELL: u8 = 8;
    pub const SOFTWARE: u8 = 9;
    pub const AKKU: u8 = 10;
    pub const SERIENNUMMER: u8 = 11;
    pub const HARDWARE: u8 = 12;
}

/// Arten der Herzschlag-Anfrage
pub mod herzschlag_art {
    pub const ERWEITERT1: u8 = 1;
    pub const DRUCKERINFO: u8 = 3;
    pub const ERWEITERT2: u8 = 4;
}

/// Modellnummern aus der Druckerinfo
pub const MODELL_B1: u16 = 4096;
pub const MODELL_B1_PRO: u16 = 4097;
pub const MODELL_B1_SE: u16 = 4098;

pub fn modellname(id: u16) -> String {
    match id {
        MODELL_B1 => "B1".into(),
        MODELL_B1_SE => "B1 SE".into(),
        MODELL_B1_PRO => "B1 Pro".into(),
        _ => format!("unbekannt (Nummer {id})"),
    }
}

/// Fehlercodes des Druckers als deutscher Text
pub fn fehlertext(code: u8) -> String {
    let t = match code {
        0x01 => "Deckel ist offen",
        0x02 => "Kein Papier eingelegt",
        0x03 => "Akku zu schwach",
        0x04 => "Akkufehler",
        0x05 => "Druck am Gerät abgebrochen",
        0x06 => "Datenfehler",
        0x07 => "Drucker überhitzt",
        0x08 => "Papierausgabe gestört",
        0x09 => "Drucker ist beschäftigt",
        0x0A => "Kein Druckkopf erkannt",
        0x0B => "Temperatur zu niedrig",
        0x0C => "Druckkopf locker",
        0x10 => "Falsches Papier",
        0x11 => "Papiereinstellung fehlgeschlagen",
        0x12 => "Druckmodus konnte nicht gesetzt werden",
        0x13 => "Druckdichte konnte nicht gesetzt werden",
        0x16 => "Kommunikationsfehler",
        0x17 => "Verbindung getrennt",
        0x18 => "Ungültige Etikettenparameter",
        0x1C => "Papierprüfung fehlgeschlagen",
        0x1E => "Druckdichte wird nicht unterstützt",
        0x32 => "Ungültige Seite",
        0x34 => "Zeitüberschreitung beim Datenempfang",
        _ => return format!("Unbekannter Druckerfehler (Code 0x{code:02x})"),
    };
    t.into()
}

// ---------- Rahmen ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paket {
    pub befehl: u8,
    pub daten: Vec<u8>,
}

impl Paket {
    pub fn neu(befehl: u8, daten: impl Into<Vec<u8>>) -> Self {
        let daten = daten.into();
        assert!(daten.len() <= 0xFF, "NIIMBOT-Paket mit mehr als 255 Datenbytes");
        Paket { befehl, daten }
    }

    pub fn pruefsumme(&self) -> u8 {
        self.daten.iter().fold(self.befehl ^ self.daten.len() as u8, |s, b| s ^ b)
    }

    /// Fertiger Rahmen zum Senden
    pub fn bytes(&self) -> Vec<u8> {
        let mut r = Vec::with_capacity(RAHMEN + 1 + self.daten.len());
        if self.befehl == anfrage::VERBINDEN {
            r.push(0x03);
        }
        r.extend_from_slice(&KOPF);
        r.push(self.befehl);
        r.push(self.daten.len() as u8);
        r.extend_from_slice(&self.daten);
        r.push(self.pruefsumme());
        r.extend_from_slice(&ENDE);
        r
    }

    /// Genau einen Rahmen lesen (ohne vorangestelltes `03`)
    pub fn aus_bytes(rahmen: &[u8]) -> Result<Paket, String> {
        if rahmen.len() < RAHMEN {
            return Err(format!("Paket zu kurz ({} Bytes)", rahmen.len()));
        }
        if rahmen[..2] != KOPF || rahmen[rahmen.len() - 2..] != ENDE {
            return Err("Paket ohne gültigen Anfang oder gültiges Ende".into());
        }
        let n = rahmen[3] as usize;
        if rahmen.len() != RAHMEN + n {
            return Err(format!("Paketlänge passt nicht ({} statt {})", rahmen.len(), RAHMEN + n));
        }
        let p = Paket { befehl: rahmen[2], daten: rahmen[4..4 + n].to_vec() };
        if p.pruefsumme() != rahmen[4 + n] {
            return Err("Prüfsumme falsch".into());
        }
        Ok(p)
    }
}

/// Setzt Pakete aus beliebig zerstückelten Teilen zusammen (Bluetooth-LE-Benachrichtigungen).
/// Müll vor einem Rahmen und Rahmen mit falscher Prüfsumme werden übersprungen.
#[derive(Default)]
pub struct Leser {
    puffer: Vec<u8>,
}

impl Leser {
    pub fn fuettern(&mut self, teil: &[u8]) -> Vec<Paket> {
        self.puffer.extend_from_slice(teil);
        let mut pakete = Vec::new();
        loop {
            let Some(start) = self.puffer.windows(2).position(|w| w == KOPF) else {
                // ein einzelnes 0x55 am Ende kann die erste Hälfte des nächsten Kopfes sein
                let behalten = usize::from(self.puffer.last() == Some(&0x55));
                self.puffer.drain(..self.puffer.len() - behalten);
                break;
            };
            self.puffer.drain(..start);
            if self.puffer.len() < 4 {
                break;
            }
            let laenge = RAHMEN + self.puffer[3] as usize;
            if self.puffer.len() < laenge {
                break;
            }
            match Paket::aus_bytes(&self.puffer[..laenge]) {
                Ok(p) => {
                    pakete.push(p);
                    self.puffer.drain(..laenge);
                }
                // kein echter Rahmenanfang: diesen Kopf überspringen und weitersuchen
                Err(_) => {
                    self.puffer.drain(..1);
                }
            }
        }
        pakete
    }

    pub fn leeren(&mut self) {
        self.puffer.clear();
    }
}

// ---------- Befehle ----------

fn u16_be(wert: usize) -> [u8; 2] {
    (wert as u16).to_be_bytes()
}

pub fn verbinden() -> Paket {
    Paket::neu(anfrage::VERBINDEN, [1])
}

pub fn statusdaten() -> Paket {
    Paket::neu(anfrage::STATUSDATEN, [1])
}

pub fn druckerinfo(art: u8) -> Paket {
    Paket::neu(anfrage::DRUCKERINFO, [art])
}

pub fn herzschlag(art: u8) -> Paket {
    Paket::neu(anfrage::HERZSCHLAG, [art])
}

pub fn rfid() -> Paket {
    Paket::neu(anfrage::RFID, [1])
}

pub fn dichte(wert: u8) -> Paket {
    Paket::neu(anfrage::DICHTE, [wert])
}

pub fn etikettenart(wert: u8) -> Paket {
    Paket::neu(anfrage::ETIKETTENART, [wert])
}

/// B1-Form: `[Seiten u16, 0, 0, 0, 0, Seitenfarbe]`
pub fn druckstart(seiten: usize) -> Paket {
    let s = u16_be(seiten);
    Paket::neu(anfrage::DRUCKSTART, [s[0], s[1], 0, 0, 0, 0, 0])
}

pub fn seitenstart() -> Paket {
    Paket::neu(anfrage::SEITENSTART, [1])
}

/// B1-Form mit 6 Bytes: `[Zeilen u16, Spalten u16, Kopien u16]`
/// (die Form mit 4 Bytes lässt den B1 ein leeres erstes Etikett oder zu viele Kopien drucken)
pub fn seitengroesse(zeilen: usize, spalten: usize, kopien: usize) -> Paket {
    let mut d = Vec::with_capacity(6);
    d.extend(u16_be(zeilen));
    d.extend(u16_be(spalten));
    d.extend(u16_be(kopien));
    Paket::neu(anfrage::SEITENGROESSE, d)
}

pub fn seitenende() -> Paket {
    Paket::neu(anfrage::SEITENENDE, [1])
}

pub fn druckstatus() -> Paket {
    Paket::neu(anfrage::DRUCKSTATUS, [1])
}

pub fn druckende() -> Paket {
    Paket::neu(anfrage::DRUCKENDE, [1])
}

pub fn leere_zeilen(zeile: usize, wiederholung: usize) -> Paket {
    let z = u16_be(zeile);
    Paket::neu(anfrage::LEERE_ZEILEN, [z[0], z[1], wiederholung as u8])
}

fn zeilenpaket(befehl: u8, zeile: usize, wiederholung: usize, zahlen: [u8; 3], rest: &[u8]) -> Paket {
    let mut d = Vec::with_capacity(6 + rest.len());
    d.extend(u16_be(zeile));
    d.extend(zahlen);
    d.push(wiederholung as u8);
    d.extend_from_slice(rest);
    Paket::neu(befehl, d)
}

/// Antworten, auf die eine Anfrage wartet; `None` bei Paketen ohne Antwort (Bildzeilen)
pub fn erwartete_antworten(p: &Paket) -> Option<Vec<u8>> {
    use anfrage as a;
    use antwort as r;
    let e: &[u8] = match p.befehl {
        a::DRUCKERINFO => return Some(vec![0x40 + p.daten.first().copied().unwrap_or(0)]),
        a::ZEILE_INDIZIERT | a::LEERE_ZEILEN | a::ZEILE => return None,
        a::DRUCKSTART => &[r::DRUCKSTART],
        a::SEITENSTART => &[r::SEITENSTART],
        a::SEITENGROESSE => &[r::SEITENGROESSE],
        a::RFID => &[r::RFID],
        a::DICHTE => &[r::DICHTE],
        a::ETIKETTENART => &[r::ETIKETTENART],
        a::DRUCKSTATUS => &[r::DRUCKSTATUS],
        a::STATUSDATEN => &[r::STATUSDATEN],
        a::VERBINDEN => &[r::VERBINDEN],
        a::ABBRECHEN => &[r::ABBRECHEN],
        a::HERZSCHLAG => &[
            r::HERZSCHLAG_EINFACH,
            r::HERZSCHLAG_DRUCKERINFO,
            r::HERZSCHLAG_ERWEITERT1,
            r::HERZSCHLAG_ERWEITERT2,
        ],
        a::SEITENENDE => &[r::SEITENENDE],
        a::DRUCKENDE => &[r::DRUCKENDE],
        _ => &[],
    };
    Some(e.to_vec())
}

// ---------- Zeilenkodierung ----------

/// Nach so vielen Zeilen beginnt immer ein neuer Lauf (wie im Original, Prüfzeilen-Grenze)
const PRUEFZEILEN_ABSTAND: usize = 200;
/// Mehr schwarze Punkte in einer indizierten Zeile schalten den Drucker aus
const MAX_INDIZIERT: u32 = 6;

/// Gleiche aufeinanderfolgende Zeilen, zusammengefasst
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zeilenlauf {
    pub zeile: usize,
    pub wiederholung: usize,
    /// `None` = ganz weiße Zeilen; sonst die Zeile mit 1 = schwarz, höchstes Bit links
    pub daten: Option<Vec<u8>>,
    pub schwarz: u32,
}

/// Zeilen des Bildes im NIIMBOT-Format (1 = schwarz; [`Bild1Bit`] hat 0 = schwarz)
pub fn zeilen(bild: &Bild1Bit) -> Vec<Vec<u8>> {
    bild.daten.chunks(bild.bytes_je_zeile().max(1)).take(bild.hoehe).map(|z| z.iter().map(|b| !b).collect()).collect()
}

pub fn kodieren(bild: &Bild1Bit) -> Vec<Zeilenlauf> {
    let mut laeufe: Vec<Zeilenlauf> = Vec::new();
    for (y, z) in zeilen(bild).into_iter().enumerate() {
        let schwarz: u32 = z.iter().map(|b| b.count_ones()).sum();
        let daten = (schwarz > 0).then_some(z);
        match laeufe.last_mut() {
            Some(l) if !y.is_multiple_of(PRUEFZEILEN_ABSTAND) && l.daten == daten => l.wiederholung += 1,
            _ => laeufe.push(Zeilenlauf { zeile: y, wiederholung: 1, daten, schwarz }),
        }
    }
    laeufe
}

/// Die drei „Anzahl schwarzer Punkte“-Bytes einer Bildzeile: je Drittel des Druckkopfs,
/// wenn die Zeile auf den Kopf passt, sonst `[0, gesamt_lo, gesamt_hi]`.
pub fn punktzahlen(daten: &[u8], kopf_punkte: usize) -> [u8; 3] {
    let stueck = kopf_punkte / 8 / 3;
    if stueck > 0 && daten.len() <= stueck * 3 {
        let mut teile = [0u32; 3];
        for (i, b) in daten.iter().enumerate() {
            teile[i / stueck] += b.count_ones();
        }
        return teile.map(|t| t.min(255) as u8);
    }
    let gesamt: u32 = daten.iter().map(|b| b.count_ones()).sum();
    [0, (gesamt & 0xFF) as u8, ((gesamt >> 8) & 0xFF) as u8]
}

/// Stellen aller schwarzen Punkte, je als u16 (höchstes Byte zuerst)
pub fn punktstellen(daten: &[u8]) -> Vec<u8> {
    let mut r = Vec::new();
    for (i, b) in daten.iter().enumerate() {
        for bit in 0..8 {
            if b & (0x80 >> bit) != 0 {
                r.extend(u16_be(i * 8 + bit));
            }
        }
    }
    r
}

/// Alle Bildpakete: leere Zeilen, indizierte Zeilen (bis 6 Punkte) und volle Zeilen
pub fn bildpakete(bild: &Bild1Bit, kopf_punkte: usize) -> Vec<Paket> {
    kodieren(bild)
        .into_iter()
        .map(|l| match &l.daten {
            None => leere_zeilen(l.zeile, l.wiederholung),
            Some(d) => {
                let zahlen = punktzahlen(d, kopf_punkte);
                if l.schwarz <= MAX_INDIZIERT {
                    zeilenpaket(anfrage::ZEILE_INDIZIERT, l.zeile, l.wiederholung, zahlen, &punktstellen(d))
                } else {
                    zeilenpaket(anfrage::ZEILE, l.zeile, l.wiederholung, zahlen, d)
                }
            }
        })
        .collect()
}

// ---------- Antworten lesen ----------

fn mindestens(p: &Paket, n: usize) -> Result<(), String> {
    if p.daten.len() < n {
        return Err(format!("Antwort 0x{:02x} zu kurz ({} Bytes)", p.befehl, p.daten.len()));
    }
    Ok(())
}

fn genau(p: &Paket, n: usize) -> Result<(), String> {
    if p.daten.len() != n {
        return Err(format!("Antwort 0x{:02x} mit unerwarteter Länge {}", p.befehl, p.daten.len()));
    }
    Ok(())
}

/// Ältere Firmware meldet den Akku in Stufen 0..4 statt in Prozent
fn akku_prozent(wert: u8) -> u8 {
    if wert <= 4 { wert * 25 } else { wert }
}

/// Ergebnis der Verbindungsanfrage: 1 verbunden, 2 neues Protokoll, 3 Protokoll ab V3
pub fn lies_verbinden(p: &Paket) -> Result<u8, String> {
    mindestens(p, 1)?;
    Ok(p.daten[0])
}

/// Protokollversion aus den Statusdaten (0 = unbekannt)
pub fn lies_protokoll(p: &Paket) -> u8 {
    if p.daten.len() < 13 {
        return 0;
    }
    match p.daten[11] as u32 * 100 + p.daten[12] as u32 {
        204..=299 => 3,
        300..=301 => 4,
        302.. => 5,
        _ => 0,
    }
}

pub fn lies_modell(p: &Paket) -> Result<u16, String> {
    mindestens(p, 1)?;
    if p.daten.len() == 1 {
        return Ok((p.daten[0] as u16) << 8);
    }
    genau(p, 2)?;
    Ok(u16::from_be_bytes([p.daten[0], p.daten[1]]))
}

fn version(haupt: u8, neben: u8) -> String {
    format!("{:.2}", haupt as f32 + neben as f32 / 100.0)
}

pub fn lies_version(p: &Paket) -> Result<String, String> {
    genau(p, 2)?;
    Ok(version(p.daten[0], p.daten[1]))
}

pub fn lies_seriennummer(p: &Paket) -> Result<String, String> {
    mindestens(p, 1)?;
    Ok(if p.daten.len() >= 8 {
        String::from_utf8_lossy(&p.daten).into_owned()
    } else if p.daten.len() >= 4 {
        p.daten[..4].iter().map(|b| format!("{b:02X}")).collect()
    } else {
        String::new()
    })
}

pub fn lies_akku(p: &Paket) -> Result<u8, String> {
    genau(p, 1)?;
    Ok(akku_prozent(p.daten[0]))
}

/// Antwort auf den Herzschlag der Art 3: Versionen und Druckkopf
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kopfinfo {
    pub hardware: String,
    pub software: String,
    pub kopfbreite: u16,
    /// 2 = 203 dpi, 3 = 300 dpi
    pub aufloesung: u8,
    pub rfid: bool,
}

pub fn lies_kopfinfo(p: &Paket) -> Result<Kopfinfo, String> {
    genau(p, 10)?;
    let d = &p.daten;
    Ok(Kopfinfo {
        hardware: version(d[0], d[1]),
        software: version(d[2], d[3]),
        kopfbreite: u16::from_be_bytes([d[4], d[5]]),
        aufloesung: d[6],
        rfid: d[8] != 0,
    })
}

/// Zustand aus dem Herzschlag; `None`, wo die Firmware nichts meldet
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Herzschlag {
    pub akku: Option<u8>,
    pub deckel_zu: Option<bool>,
    pub papier: Option<bool>,
    pub rfid_ok: Option<bool>,
}

pub fn lies_herzschlag(p: &Paket) -> Result<Herzschlag, String> {
    let d = &p.daten;
    match p.befehl {
        antwort::HERZSCHLAG_ERWEITERT2 => {
            mindestens(p, 9)?;
            Ok(Herzschlag { akku: Some(akku_prozent(d[2])), deckel_zu: Some(d[4] == 0), papier: Some(d[5] == 0), rfid_ok: Some(d[6] != 0) })
        }
        antwort::HERZSCHLAG_ERWEITERT1 => match d.len() {
            10 => Ok(Herzschlag { deckel_zu: Some(d[8] == 0), akku: Some(akku_prozent(d[9])), ..Default::default() }),
            13 | 19 => {
                let o = if d.len() == 13 { 9 } else { 15 };
                Ok(Herzschlag {
                    deckel_zu: Some(d[o] == 0),
                    akku: Some(akku_prozent(d[o + 1])),
                    papier: Some(d[o + 2] == 0),
                    rfid_ok: Some(d[o + 3] != 0),
                })
            }
            20 => Ok(Herzschlag { papier: Some(d[18] == 0), rfid_ok: Some(d[19] != 0), ..Default::default() }),
            n => Err(format!("Herzschlag mit unerwarteter Länge {n}")),
        },
        b => Err(format!("Herzschlag-Antwort 0x{b:02x} wird nicht verstanden")),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Druckstatus {
    pub seite: usize,
    pub druck_prozent: u8,
    pub vorschub_prozent: u8,
    pub fehler: u8,
}

pub fn lies_druckstatus(p: &Paket) -> Result<Druckstatus, String> {
    mindestens(p, 4)?;
    let d = &p.daten;
    Ok(Druckstatus {
        seite: u16::from_be_bytes([d[0], d[1]]) as usize,
        druck_prozent: d[2],
        vorschub_prozent: d[3],
        fehler: if d.len() == 10 { d[6] } else { 0 },
    })
}

/// Angaben vom RFID-Chip der Etikettenrolle
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rfid {
    pub vorhanden: bool,
    pub uuid: String,
    pub barcode: String,
    pub seriennummer: String,
    pub gesamt: i32,
    pub verbraucht: i32,
    pub art: u8,
}

pub fn lies_rfid(p: &Paket) -> Result<Rfid, String> {
    let d = &p.daten;
    if d.len() <= 1 {
        return Ok(Rfid { vorhanden: false, gesamt: -1, verbraucht: -1, ..Default::default() });
    }
    let mut pos = 0;
    let mut nimm = |n: usize| -> Result<&[u8], String> {
        let s = d.get(pos..pos + n).ok_or("RFID-Antwort abgeschnitten")?;
        pos += n;
        Ok(s)
    };
    let uuid = nimm(8)?.iter().map(|b| format!("{b:02x}")).collect();
    let n = nimm(1)?[0] as usize;
    let barcode = String::from_utf8_lossy(nimm(n)?).into_owned();
    let n = nimm(1)?[0] as usize;
    let seriennummer = String::from_utf8_lossy(nimm(n)?).into_owned();
    let g = nimm(2)?;
    let gesamt = u16::from_be_bytes([g[0], g[1]]) as i32;
    let v = nimm(2)?;
    let verbraucht = u16::from_be_bytes([v[0], v[1]]) as i32;
    let art = nimm(1)?[0];
    Ok(Rfid { vorhanden: true, uuid, barcode, seriennummer, gesamt, verbraucht, art })
}

// ---------- Ablauf ----------

/// Wartezeit auf gewöhnliche Antworten
const WARTEN: Duration = Duration::from_secs(1);
/// Seitenstart und Seitenende brauchen länger
const SEITE_WARTEN: Duration = Duration::from_secs(10);
const STATUS_WARTEN: Duration = Duration::from_secs(5);
/// Abbruch, wenn der Drucker so lange keinen Fortschritt meldet
const OHNE_FORTSCHRITT: Duration = Duration::from_secs(30);

/// Was der Drucker beim Verbinden über sich verrät
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Druckerinfo {
    pub modell_id: u16,
    pub protokoll: u8,
    pub seriennummer: Option<String>,
    pub software: Option<String>,
    pub hardware: Option<String>,
    pub akku: Option<u8>,
    pub kopfbreite: Option<u16>,
}

impl Druckerinfo {
    pub fn modellname(&self) -> String {
        modellname(self.modell_id)
    }
}

/// Werte eines Druckauftrags
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Druckwerte {
    /// 1–5
    pub dichte: u8,
    /// 1 mit Lücke, 2 schwarze Marke, 5 transparent
    pub etikettenart: u8,
    pub kopien: usize,
}

/// Abschnitt eines Druckauftrags für die Fortschrittsanzeige
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Abschnitt {
    /// Bilddaten werden übertragen
    Uebertragen,
    /// Der Drucker druckt
    Drucken,
}

/// Gesprächspartner B1 über eine bestehende Verbindung.
pub struct Niimbot {
    verbindung: Box<dyn Verbindung>,
    leser: Leser,
    eingang: VecDeque<Paket>,
    pub info: Option<Druckerinfo>,
    /// Pause vor jedem Paket (schneller lässt der B1 bei großen Bildern Daten fallen)
    pub abstand: Duration,
    /// Takt der Statusabfrage während des Drucks
    pub abfrage_takt: Duration,
    /// Zuletzt unaufgefordert gemeldeter Fehler (z. B. Deckel geöffnet)
    pub letzter_fehler: Option<u8>,
}

impl Niimbot {
    pub fn neu(verbindung: Box<dyn Verbindung>) -> Self {
        Niimbot {
            verbindung,
            leser: Leser::default(),
            eingang: VecDeque::new(),
            info: None,
            abstand: Duration::from_millis(10),
            abfrage_takt: Duration::from_millis(300),
            letzter_fehler: None,
        }
    }

    fn schreiben(&mut self, p: &Paket) -> Result<(), String> {
        if !self.abstand.is_zero() {
            std::thread::sleep(self.abstand);
        }
        self.verbindung.senden(&p.bytes()).map_err(|e| format!("Senden an den Drucker: {e}"))
    }

    /// Paket senden und auf seine Antwort warten; Pakete ohne Antwort kommen selbst zurück.
    pub fn anfrage(&mut self, p: &Paket, warten: Duration) -> Result<Paket, String> {
        // Liegengebliebenes verwerfen, unaufgeforderte Fehlermeldungen aber merken
        for alt in self.eingang.drain(..) {
            if alt.befehl == antwort::DRUCKFEHLER && !alt.daten.is_empty() {
                self.letzter_fehler = Some(alt.daten[0]);
            }
        }
        let erwartet = erwartete_antworten(p);
        self.schreiben(p)?;
        let Some(erwartet) = erwartet else {
            return Ok(p.clone());
        };
        let ende = Instant::now() + warten;
        loop {
            while let Some(a) = self.eingang.pop_front() {
                if erwartet.contains(&a.befehl) {
                    return Ok(a);
                }
                if a.befehl == antwort::DRUCKFEHLER && !a.daten.is_empty() {
                    return Err(fehlertext(a.daten[0]));
                }
                if a.befehl == antwort::NICHT_UNTERSTUETZT {
                    return Err(format!("Befehl 0x{:02x} wird vom Drucker nicht unterstützt", p.befehl));
                }
            }
            let jetzt = Instant::now();
            if jetzt >= ende {
                return Err(format!("Keine Antwort vom Drucker (Befehl 0x{:02x})", p.befehl));
            }
            let daten = self.verbindung.lesen(ende - jetzt).map_err(|e| format!("Lesen vom Drucker: {e}"))?;
            let neu = self.leser.fuettern(&daten);
            self.eingang.extend(neu);
        }
    }

    fn optional<T>(&mut self, p: Paket, lies: impl Fn(&Paket) -> Result<T, String>) -> Option<T> {
        self.anfrage(&p, WARTEN).and_then(|a| lies(&a)).ok()
    }

    /// Verbindung aushandeln und den Drucker kennenlernen
    pub fn verbinden(&mut self) -> Result<Druckerinfo, String> {
        self.leser.leeren();
        self.eingang.clear();
        let ergebnis = lies_verbinden(&self.anfrage(&verbinden(), WARTEN)?)?;
        let protokoll = match ergebnis {
            2 => 1,
            3 => lies_protokoll(&self.anfrage(&statusdaten(), WARTEN)?),
            _ => 0,
        };
        let modell_id = lies_modell(&self.anfrage(&druckerinfo(info::MODELL), WARTEN)?)?;
        let mut i = Druckerinfo { modell_id, protokoll, ..Default::default() };
        i.seriennummer = self.optional(druckerinfo(info::SERIENNUMMER), lies_seriennummer);
        i.akku = self.optional(druckerinfo(info::AKKU), lies_akku);
        if let Some(k) = self.optional(herzschlag(herzschlag_art::DRUCKERINFO), lies_kopfinfo) {
            i.software = Some(k.software);
            i.hardware = Some(k.hardware);
            i.kopfbreite = Some(k.kopfbreite);
        } else {
            i.software = self.optional(druckerinfo(info::SOFTWARE), lies_version);
            i.hardware = self.optional(druckerinfo(info::HARDWARE), lies_version);
        }
        self.info = Some(i.clone());
        Ok(i)
    }

    /// Akku, Deckel, Papier und Rolle abfragen
    pub fn herzschlag(&mut self) -> Result<Herzschlag, String> {
        let protokoll = self.info.as_ref().map_or(0, |i| i.protokoll);
        let art = if protokoll >= 3 { herzschlag_art::ERWEITERT2 } else { herzschlag_art::ERWEITERT1 };
        let h = lies_herzschlag(&self.anfrage(&herzschlag(art), WARTEN)?)?;
        if let (Some(i), Some(a)) = (self.info.as_mut(), h.akku) {
            i.akku = Some(a);
        }
        Ok(h)
    }

    /// Angaben der eingelegten Etikettenrolle
    pub fn rfid(&mut self) -> Result<Rfid, String> {
        lies_rfid(&self.anfrage(&rfid(), WARTEN)?)
    }

    fn bestaetigt(&mut self, p: Paket, was: &str, warten: Duration, streng: bool) -> Result<(), String> {
        let a = self.anfrage(&p, warten)?;
        if streng && a.daten.first() != Some(&1) {
            return Err(format!("Der Drucker hat „{was}“ abgelehnt"));
        }
        Ok(())
    }

    /// Bild drucken (Breite quer zum Druckkopf, Höhe in Vorschubrichtung).
    /// `fortschritt` bekommt Abschnitt und Anteil 0..1, `abbrechen` wird laufend gefragt.
    pub fn drucken(
        &mut self,
        bild: &Bild1Bit,
        werte: Druckwerte,
        fortschritt: &mut dyn FnMut(Abschnitt, f32),
        abbrechen: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let Some(info) = self.info.clone() else {
            return Err("Drucker ist nicht verbunden".into());
        };
        if info.modell_id == MODELL_B1_PRO {
            return Err("Der B1 Pro (300 dpi) wird noch nicht unterstützt".into());
        }
        if !(1..=5).contains(&werte.dichte) {
            return Err("Die Dichte muss zwischen 1 und 5 liegen".into());
        }
        if !(1..=0xFFFF).contains(&werte.kopien) {
            return Err("Ungültige Anzahl Kopien".into());
        }
        let kopf = info.kopfbreite.map_or(384, usize::from);
        if bild.breite > kopf {
            return Err(format!("Bild ist {} Punkte breit, der Druckkopf schafft nur {kopf}", bild.breite));
        }
        if bild.hoehe == 0 || bild.hoehe > 0xFFFF {
            return Err("Ungültige Bildhöhe".into());
        }
        let pakete = bildpakete(bild, kopf);

        let ergebnis = self.druckablauf(bild, &pakete, werte, fortschritt, abbrechen);
        // Druckende immer senden, sonst bleibt der Drucker im Druckmodus
        let ende = self.anfrage(&druckende(), WARTEN);
        ergebnis.and(ende.map(|_| ()))
    }

    fn druckablauf(
        &mut self,
        bild: &Bild1Bit,
        pakete: &[Paket],
        werte: Druckwerte,
        fortschritt: &mut dyn FnMut(Abschnitt, f32),
        abbrechen: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let abgebrochen = || Err::<(), String>("Druck abgebrochen".into());
        self.bestaetigt(dichte(werte.dichte), "Druckdichte setzen", WARTEN, false)?;
        self.bestaetigt(etikettenart(werte.etikettenart), "Etikettenart setzen", WARTEN, false)?;
        self.bestaetigt(druckstart(werte.kopien), "Druckstart", WARTEN, false)?;
        if abbrechen() {
            return abgebrochen();
        }
        self.bestaetigt(seitenstart(), "Seitenstart", SEITE_WARTEN, true)?;
        self.anfrage(&seitengroesse(bild.hoehe, bild.breite, werte.kopien), SEITE_WARTEN)?;
        for (i, p) in pakete.iter().enumerate() {
            if abbrechen() {
                return abgebrochen();
            }
            self.anfrage(p, WARTEN)?;
            fortschritt(Abschnitt::Uebertragen, (i + 1) as f32 / pakete.len() as f32);
        }
        self.bestaetigt(seitenende(), "Seitenende", SEITE_WARTEN, true)?;

        // Warten, bis alle Kopien gedruckt sind
        let mut letzter = None;
        let mut seit = Instant::now();
        loop {
            if abbrechen() {
                return abgebrochen();
            }
            if !self.abfrage_takt.is_zero() {
                std::thread::sleep(self.abfrage_takt);
            }
            let antwort = match self.anfrage(&druckstatus(), STATUS_WARTEN) {
                Ok(a) => a,
                // einmal wiederholen
                Err(_) => self.anfrage(&druckstatus(), STATUS_WARTEN)?,
            };
            let s = lies_druckstatus(&antwort)?;
            if s.fehler != 0 {
                return Err(fehlertext(s.fehler));
            }
            let anteil = if s.seite < werte.kopien {
                (s.seite as f32 + s.druck_prozent as f32 / 100.0) / werte.kopien as f32
            } else {
                1.0
            };
            fortschritt(Abschnitt::Drucken, anteil.clamp(0.0, 1.0));
            if s.seite >= werte.kopien {
                return Ok(());
            }
            let stand = (s.seite, s.druck_prozent, s.vorschub_prozent);
            if letzter != Some(stand) {
                letzter = Some(stand);
                seit = Instant::now();
            } else if seit.elapsed() > OHNE_FORTSCHRITT {
                return Err("Der Drucker meldet keinen Fortschritt mehr".into());
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io;
    use std::sync::{Arc, Mutex};

    fn hex(t: &str) -> Vec<u8> {
        t.split_whitespace().flat_map(|w| (0..w.len()).step_by(2).map(move |i| u8::from_str_radix(&w[i..i + 2], 16).unwrap())).collect()
    }

    fn als_hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
    }

    /// Echter B1-Verkehr (Firmware 5.22) aus den Testaufzeichnungen von niimbluelib (MIT, MultiMote)
    const B1_V5_22: &[(&str, &str)] = &[
        ("03 55 55 c1 01 01 c1 aa aa", "55 55 c2 01 03 c0 aa aa"),
        ("55 55 a5 01 01 a5 aa aa", "55 55 b5 10 30 30 03 20 00 c8 00 00 00 0f 01 02 04 01 98 00 df aa aa"),
        ("55 55 40 01 08 49 aa aa", "55 55 48 02 10 00 5a aa aa"),
        ("55 55 40 01 0b 4a aa aa", "55 55 4b 0a 47 33 32 37 30 37 31 31 38 35 3a aa aa"),
        ("55 55 40 01 0a 4b aa aa", "55 55 4a 01 04 4f aa aa"),
        ("55 55 dc 01 03 de aa aa", "55 55 de 0a 05 0a 05 16 01 80 02 02 01 00 48 aa aa"),
        ("55 55 dc 01 04 d9 aa aa", "55 55 d9 09 20 41 04 4d 00 00 01 00 00 f9 aa aa"),
        (
            "55 55 1a 01 01 1a aa aa",
            "55 55 1b 27 88 1d 7e 4f d9 97 00 00 08 31 30 32 36 32 32 36 30 10 50 5a 31 47 32 32 31 33 32 32 30 30 34 32 30 35 01 14 00 99 01 3d aa aa",
        ),
    ];

    fn antwort(befehl: u8) -> Paket {
        B1_V5_22.iter().map(|(_, a)| Paket::aus_bytes(&hex(a)).unwrap()).find(|p| p.befehl == befehl).unwrap()
    }

    #[test]
    fn rahmen_wie_niimbluelib() {
        assert_eq!(als_hex(&druckstart(1).bytes()), "55 55 01 07 00 01 00 00 00 00 00 07 aa aa");
        assert_eq!(als_hex(&seitengroesse(240, 384, 1).bytes()), "55 55 13 06 00 f0 01 80 00 01 65 aa aa");
        assert_eq!(als_hex(&verbinden().bytes()), "03 55 55 c1 01 01 c1 aa aa");
    }

    #[test]
    fn anfragen_wie_echter_b1_verkehr() {
        let gebaut = [
            verbinden(),
            statusdaten(),
            druckerinfo(info::MODELL),
            druckerinfo(info::SERIENNUMMER),
            druckerinfo(info::AKKU),
            herzschlag(herzschlag_art::DRUCKERINFO),
            herzschlag(herzschlag_art::ERWEITERT2),
            rfid(),
        ];
        for (p, (anfrage, antwort)) in gebaut.iter().zip(B1_V5_22) {
            assert_eq!(p.bytes(), hex(anfrage));
            let a = Paket::aus_bytes(&hex(antwort)).unwrap();
            assert!(erwartete_antworten(p).unwrap().contains(&a.befehl), "0x{:02x}", a.befehl);
        }
    }

    #[test]
    fn rahmen_hin_und_zurueck_und_falsche_pruefsumme() {
        let p = Paket::neu(0x85, (0..54).collect::<Vec<u8>>());
        assert_eq!(Paket::aus_bytes(&p.bytes()).unwrap(), p);
        assert!(Paket::aus_bytes(&hex("5555c2010300aaaa")).is_err());
    }

    #[test]
    fn leser_setzt_teile_zusammen_und_findet_wieder_tritt() {
        let roh = hex("55554a01044faaaa5555f60101f6aaaa");
        let mut l = Leser::default();
        let mut alle = Vec::new();
        for b in &roh {
            alle.extend(l.fuettern(std::slice::from_ref(b)));
        }
        assert_eq!(alle, vec![Paket::neu(0x4A, [4]), Paket::neu(0xF6, [1])]);

        let mut l = Leser::default();
        assert_eq!(l.fuettern(&hex("00 13 55 55 c2 01 03 00 aa aa 55 55 c2 01 03 c0 aa aa")), vec![Paket::neu(0xC2, [3])]);
        assert!(l.fuettern(&hex("55")).is_empty());
        assert_eq!(l.fuettern(&hex("55 4a 01 04 4f aa aa")), vec![Paket::neu(0x4A, [4])]);
    }

    #[test]
    fn antworten_lesen() {
        assert_eq!(lies_verbinden(&antwort(0xC2)).unwrap(), 3);
        assert_eq!(lies_protokoll(&antwort(0xB5)), 3);
        assert_eq!(lies_modell(&antwort(0x48)).unwrap(), MODELL_B1);
        assert_eq!(lies_seriennummer(&antwort(0x4B)).unwrap(), "G327071185");
        assert_eq!(lies_akku(&antwort(0x4A)).unwrap(), 100);
        let k = lies_kopfinfo(&antwort(0xDE)).unwrap();
        assert_eq!((k.hardware.as_str(), k.software.as_str(), k.kopfbreite, k.aufloesung), ("5.10", "5.22", 384, 2));
        let h = lies_herzschlag(&antwort(0xD9)).unwrap();
        assert_eq!(h, Herzschlag { akku: Some(100), deckel_zu: Some(true), papier: Some(true), rfid_ok: Some(true) });
        let alt = lies_herzschlag(&Paket::neu(0xDD, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 1])).unwrap();
        assert_eq!(alt, Herzschlag { akku: Some(75), deckel_zu: Some(true), papier: Some(true), rfid_ok: Some(true) });
        let r = lies_rfid(&antwort(0x1B)).unwrap();
        assert!(r.vorhanden);
        assert_eq!((r.barcode.as_str(), r.seriennummer.as_str()), ("10262260", "PZ1G221322004205"));
        assert_eq!((r.gesamt, r.verbraucht, r.art), (276, 153, 1));
        assert!(!lies_rfid(&Paket::neu(0x1B, [0])).unwrap().vorhanden);
        let s = lies_druckstatus(&Paket::neu(0xB3, [0, 1, 100, 50, 0, 0, 2, 0, 0, 0])).unwrap();
        assert_eq!((s.seite, s.druck_prozent, s.vorschub_prozent, s.fehler), (1, 100, 50, 2));
        assert_eq!(fehlertext(1), "Deckel ist offen");
    }

    fn bild(b: usize, h: usize, schwarz: &[(usize, usize)]) -> Bild1Bit {
        let mut bild = Bild1Bit::weiss(b, h);
        for &(x, y) in schwarz {
            bild.schwarz_setzen(x, y);
        }
        bild
    }

    #[test]
    fn bitfolge_schwarz_ist_eins_hoechstes_bit_links() {
        assert_eq!(zeilen(&bild(16, 1, &[(0, 0), (9, 0)])), vec![vec![0x80, 0x40]]);
    }

    #[test]
    fn leere_zeilen_werden_zusammengefasst() {
        let b = bild(384, 50, &[]);
        assert_eq!(kodieren(&b), vec![Zeilenlauf { zeile: 0, wiederholung: 50, daten: None, schwarz: 0 }]);
        let p = bildpakete(&b, 384);
        assert_eq!(p.len(), 1);
        assert_eq!(als_hex(&p[0].bytes()), "55 55 84 03 00 00 32 b5 aa aa");
        let laeufe: Vec<_> = kodieren(&bild(384, 450, &[])).iter().map(|l| (l.zeile, l.wiederholung)).collect();
        assert_eq!(laeufe, vec![(0, 200), (200, 200), (400, 50)], "alle 200 Zeilen ein neuer Lauf");
    }

    #[test]
    fn gleiche_zeilen_zusammen_aenderung_trennt() {
        let mut punkte = Vec::new();
        for x in 0..384 {
            punkte.push((x, 2));
            punkte.push((x, 3));
        }
        for x in 0..=100 {
            punkte.push((x, 4));
        }
        let l: Vec<_> = kodieren(&bild(384, 10, &punkte)).iter().map(|l| (l.zeile, l.wiederholung, l.schwarz)).collect();
        assert_eq!(l, vec![(0, 2, 0), (2, 2, 384), (4, 1, 101), (5, 5, 0)]);
    }

    #[test]
    fn volle_zeile_mit_dritteln() {
        let p = bildpakete(&bild(384, 1, &(0..384).map(|x| (x, 0)).collect::<Vec<_>>()), 384);
        assert_eq!(p[0].befehl, anfrage::ZEILE);
        assert_eq!(p[0].daten.len(), 54);
        assert_eq!(p[0].daten[..6], [0, 0, 128, 128, 128, 1]);
        assert!(p[0].daten[6..].iter().all(|&b| b == 0xFF));
        assert_eq!(p[0].bytes().len(), 61);
        assert_eq!(punktzahlen(&[0xFF; 50], 384), [0, (400 & 0xFF) as u8, (400 >> 8) as u8]);
    }

    #[test]
    fn indizierte_zeile_wie_niimbluelib() {
        // aus niimbluelib: 5555 83 0e 007e 000400 01 0027 0028 0029 002a fa aaaa (Druckkopf 96 Punkte)
        let b = bild(96, 127, &[(39, 126), (40, 126), (41, 126), (42, 126)]);
        let p = bildpakete(&b, 96);
        assert_eq!(als_hex(&p.last().unwrap().bytes()).replace(' ', ""), "5555830e007e00040001002700280029002afaaaaa");
        // ab 7 Punkten volle Zeile
        let p = bildpakete(&bild(384, 1, &(0..7).map(|x| (x, 0)).collect::<Vec<_>>()), 384);
        assert_eq!(p[0].befehl, anfrage::ZEILE);
    }

    // ---------- Testdrucker ----------

    #[derive(Default)]
    pub(crate) struct Protokoll {
        pub gesendet: Vec<Paket>,
        pub statusfehler: Option<u8>,
        pub stumm: bool,
    }

    /// Antwortet wie ein B1 mit Firmware 5.22, in Stücken zu 3 Bytes (wie BLE-Benachrichtigungen)
    pub(crate) struct TestB1 {
        pub protokoll: Arc<Mutex<Protokoll>>,
        leser: Leser,
        ausgang: VecDeque<Vec<u8>>,
        kopien: usize,
        seite: usize,
    }

    impl TestB1 {
        pub fn neu() -> (Self, Arc<Mutex<Protokoll>>) {
            let p = Arc::new(Mutex::new(Protokoll::default()));
            (TestB1 { protokoll: p.clone(), leser: Leser::default(), ausgang: VecDeque::new(), kopien: 0, seite: 0 }, p)
        }

        fn antwort(&mut self, p: &Paket) -> Option<Paket> {
            let roh = p.bytes();
            let roh = roh.strip_prefix(&[0x03]).unwrap_or(&roh);
            for (a, b) in B1_V5_22 {
                let a = hex(a);
                if a.strip_prefix(&[0x03]).unwrap_or(&a) == roh {
                    return Some(Paket::aus_bytes(&hex(b)).unwrap());
                }
            }
            let ok = |b: u8| Some(Paket::neu(b, [1]));
            match p.befehl {
                anfrage::DRUCKSTART => {
                    self.kopien = u16::from_be_bytes([p.daten[0], p.daten[1]]) as usize;
                    self.seite = 0;
                    ok(antwort::DRUCKSTART)
                }
                anfrage::DICHTE => ok(antwort::DICHTE),
                anfrage::ETIKETTENART => ok(antwort::ETIKETTENART),
                anfrage::SEITENSTART => ok(antwort::SEITENSTART),
                anfrage::SEITENGROESSE => ok(antwort::SEITENGROESSE),
                anfrage::SEITENENDE => ok(antwort::SEITENENDE),
                anfrage::DRUCKENDE => ok(antwort::DRUCKENDE),
                anfrage::DRUCKSTATUS => {
                    if let Some(f) = self.protokoll.lock().unwrap().statusfehler {
                        return Some(Paket::neu(antwort::DRUCKSTATUS, [0, self.seite as u8, 0, 0, 0, 0, f, 0, 0, 0]));
                    }
                    self.seite = (self.seite + 1).min(self.kopien);
                    let s = (self.seite as u16).to_be_bytes();
                    Some(Paket::neu(antwort::DRUCKSTATUS, [s[0], s[1], 100, 100]))
                }
                _ => None,
            }
        }
    }

    impl Verbindung for TestB1 {
        fn senden(&mut self, daten: &[u8]) -> io::Result<()> {
            let daten = daten.strip_prefix(&[0x03]).unwrap_or(daten);
            for p in self.leser.fuettern(daten) {
                self.protokoll.lock().unwrap().gesendet.push(p.clone());
                if let Some(a) = self.antwort(&p) {
                    if !self.protokoll.lock().unwrap().stumm {
                        self.ausgang.extend(a.bytes().chunks(3).map(<[u8]>::to_vec));
                    }
                }
            }
            Ok(())
        }

        fn lesen(&mut self, warten: Duration) -> io::Result<Vec<u8>> {
            match self.ausgang.pop_front() {
                Some(t) => Ok(t),
                None => {
                    std::thread::sleep(warten.min(Duration::from_millis(5)));
                    Ok(Vec::new())
                }
            }
        }
    }

    fn testdrucker() -> (Niimbot, Arc<Mutex<Protokoll>>) {
        let (t, p) = TestB1::neu();
        let mut n = Niimbot::neu(Box::new(t));
        n.abstand = Duration::ZERO;
        n.abfrage_takt = Duration::ZERO;
        (n, p)
    }

    fn etikettbild() -> Bild1Bit {
        let mut punkte = Vec::new();
        for x in 0..384 {
            punkte.push((x, 0));
            punkte.push((x, 239));
        }
        for y in 0..240 {
            punkte.push((0, y));
            punkte.push((383, y));
        }
        punkte.extend((100..110).map(|x| (x, 120)));
        bild(384, 240, &punkte)
    }

    #[test]
    fn verbinden_liest_druckerinfo() {
        let (mut n, _) = testdrucker();
        let i = n.verbinden().unwrap();
        assert_eq!(i.modellname(), "B1");
        assert_eq!(i.protokoll, 3);
        assert_eq!(i.seriennummer.as_deref(), Some("G327071185"));
        assert_eq!((i.software.as_deref(), i.hardware.as_deref()), (Some("5.22"), Some("5.10")));
        assert_eq!((i.kopfbreite, i.akku), (Some(384), Some(100)));
        assert_eq!(n.herzschlag().unwrap().deckel_zu, Some(true));
        assert_eq!(n.rfid().unwrap().gesamt, 276);
    }

    #[test]
    fn druckablauf_fuer_zwei_kopien() {
        let (mut n, p) = testdrucker();
        n.verbinden().unwrap();
        p.lock().unwrap().gesendet.clear();
        let mut abschnitte = Vec::new();
        let werte = Druckwerte { dichte: 3, etikettenart: 1, kopien: 2 };
        n.drucken(&etikettbild(), werte, &mut |a, f| abschnitte.push((a, f)), &|| false).unwrap();
        let g = &p.lock().unwrap().gesendet;
        let befehle: Vec<u8> = g.iter().map(|p| p.befehl).collect();
        assert_eq!(befehle[..5], [0x21, 0x23, 0x01, 0x03, 0x13]);
        assert_eq!(g[0].daten, [3]);
        assert_eq!(g[1].daten, [1]);
        assert_eq!(als_hex(&g[2].daten), "00 02 00 00 00 00 00", "Druckstart: 2 Seiten, einfarbig");
        assert_eq!(als_hex(&g[4].daten), "00 f0 01 80 00 02", "240 Zeilen, 384 Spalten, 2 Kopien");
        assert_eq!(*befehle.last().unwrap(), 0xF3);
        let seitenende = befehle.iter().position(|&b| b == 0xE3).unwrap();
        assert!(befehle[5..seitenende].iter().all(|b| [0x83, 0x84, 0x85].contains(b)));
        assert!(befehle[seitenende + 1..befehle.len() - 1].iter().all(|&b| b == 0xA3));
        assert_eq!(*abschnitte.last().unwrap(), (Abschnitt::Drucken, 1.0));
        assert!(abschnitte.iter().any(|(a, _)| *a == Abschnitt::Uebertragen));
    }

    #[test]
    fn fehler_im_status_beendet_trotzdem_den_druck() {
        let (mut n, p) = testdrucker();
        n.verbinden().unwrap();
        p.lock().unwrap().statusfehler = Some(1);
        let werte = Druckwerte { dichte: 3, etikettenart: 1, kopien: 1 };
        let e = n.drucken(&etikettbild(), werte, &mut |_, _| {}, &|| false).unwrap_err();
        assert_eq!(e, "Deckel ist offen");
        assert_eq!(p.lock().unwrap().gesendet.last().unwrap().befehl, anfrage::DRUCKENDE);
    }

    #[test]
    fn abbruch_und_falsche_werte() {
        let (mut n, p) = testdrucker();
        n.verbinden().unwrap();
        let werte = Druckwerte { dichte: 3, etikettenart: 1, kopien: 1 };
        assert_eq!(n.drucken(&etikettbild(), werte, &mut |_, _| {}, &|| true).unwrap_err(), "Druck abgebrochen");
        assert!(!p.lock().unwrap().gesendet.iter().any(|p| p.befehl == anfrage::ZEILE), "keine Bilddaten nach Abbruch");
        assert!(n.drucken(&bild(400, 10, &[]), werte, &mut |_, _| {}, &|| false).unwrap_err().contains("Druckkopf"));
        assert!(n.drucken(&etikettbild(), Druckwerte { dichte: 6, ..werte }, &mut |_, _| {}, &|| false).is_err());
    }

    #[test]
    fn stummer_drucker_laeuft_in_die_zeit() {
        let (mut n, p) = testdrucker();
        p.lock().unwrap().stumm = true;
        let e = n.anfrage(&verbinden(), Duration::from_millis(30)).unwrap_err();
        assert!(e.contains("Keine Antwort"), "{e}");
    }
}
