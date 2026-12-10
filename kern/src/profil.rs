//! Geräteprofil: alles, was vom Druckermodell und vom einzelnen Gerät abhängt,
//! dazu die gespeicherten Einstellungen der Oberfläche.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::anschluss::{Anschluss, Anschlussart};
use crate::etikett::Lage;
use crate::raster::Kennlinie;

/// Ordner der App im Benutzerverzeichnis: `~/needalabel` bzw. `C:\Users\Name\needalabel`
/// (Einstellungen, eigene Vorlagen, Etiketten). Bis Version 0.1.0 hieß die App Labelstudio und
/// der Ordner `Labelstudio`; gibt es nur den alten, wird er beim ersten Aufruf kopiert. Er bleibt
/// stehen, damit eine ältere Fassung weiter ihre Einstellungen findet.
pub fn datenordner(heim: &Path) -> PathBuf {
    let neu = heim.join("needalabel");
    let alt = heim.join("Labelstudio");
    if !neu.exists() && alt.is_dir() {
        if let Err(e) = ordner_kopieren(&alt, &neu) {
            eprintln!("Ordner {} nicht übernommen: {e}", alt.display());
            let _ = std::fs::remove_dir_all(&neu);
            return alt;
        }
    }
    neu
}

fn ordner_kopieren(von: &Path, nach: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(nach)?;
    for eintrag in std::fs::read_dir(von)? {
        let eintrag = eintrag?;
        let ziel = nach.join(eintrag.file_name());
        if eintrag.file_type()?.is_dir() {
            ordner_kopieren(&eintrag.path(), &ziel)?;
        } else {
            std::fs::copy(eintrag.path(), ziel)?;
        }
    }
    Ok(())
}

/// Druckermodelle, die needalabel ansprechen kann.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modell {
    /// Phomemo D530 Pro: 300 dpi, TSPL im Phomemo-Rahmen (Bluetooth SPP), USB, Netzwerk
    #[default]
    D530Pro,
    /// NIIMBOT B1: 203 dpi, Druckkopf 384 Punkte, NIIMBOT-Protokoll über Bluetooth LE
    B1,
    /// Brother PT-P300BT (P-touch CUBE): Bandetiketten 3,5–12 mm, 180 dpi, Druckkopf 128 Pins,
    /// P-touch-Rasterbefehle über Bluetooth SPP
    #[serde(rename = "pt_p300bt")]
    PtP300bt,
    /// Clabel S1 (ChiTeng): 203 dpi, Druckkopf 576 Punkte (72 mm), Etiketten 20–75 mm breit,
    /// TSPL mit unkomprimiertem Bild über USB (CUPS oder direkt) und Bluetooth SPP
    #[serde(rename = "clabel_s1")]
    S1,
}

impl Modell {
    pub const ALLE: [Modell; 4] = [Modell::D530Pro, Modell::B1, Modell::PtP300bt, Modell::S1];

    pub fn name(self) -> &'static str {
        match self {
            Modell::D530Pro => "Phomemo D530 Pro",
            Modell::B1 => "NIIMBOT B1",
            Modell::PtP300bt => "Brother PT-P300BT",
            Modell::S1 => "Clabel S1",
        }
    }

    /// Endlosband statt einzelner Etiketten: die Breite gibt das eingelegte Band vor, die Länge
    /// ist frei, an beiden Enden bleibt ein Vorschub frei.
    pub fn ist_band(self) -> bool {
        self == Modell::PtP300bt
    }

    pub fn index(self) -> usize {
        Self::ALLE.iter().position(|m| *m == self).unwrap_or(0)
    }

    pub fn aus_index(i: usize) -> Self {
        Self::ALLE.get(i).copied().unwrap_or_default()
    }

    /// Werkseinstellungen des Modells
    pub fn standardprofil(self) -> Geraeteprofil {
        match self {
            Modell::D530Pro => Geraeteprofil::d530_pro(),
            Modell::B1 => Geraeteprofil::b1(),
            Modell::PtP300bt => Geraeteprofil::pt_p300bt(),
            Modell::S1 => Geraeteprofil::s1(),
        }
    }

    /// Breite des Druckkopfs in Punkten, falls das Modell schmaler druckt als manches Etikett
    pub fn druckkopf_punkte(self) -> Option<usize> {
        match self {
            Modell::D530Pro => None,
            Modell::B1 => Some(384),
            Modell::PtP300bt => Some(crate::ptouch::KOPF_PINS),
            Modell::S1 => Some(S1_KOPF_PUNKTE),
        }
    }

    /// Breite, die der Drucker auf einem Etikett dieser Breite erreicht (quer zum Vorschub);
    /// `None`: die ganze Breite
    pub fn druckbar_mm(self, breite_mm: f32) -> Option<f32> {
        match self {
            Modell::D530Pro => None,
            Modell::B1 => Some((384.0 / 203.0 * 25.4f32).min(breite_mm)),
            Modell::PtP300bt => Some(crate::ptouch::band(breite_mm).map_or(breite_mm.min(9.0), |b| b.druckbar_mm())),
            Modell::S1 => Some((S1_KOPF_PUNKTE as f32 / 203.0 * 25.4).min(breite_mm)),
        }
    }

    /// Erlaubte Etikettmaße: kleinste und größte Breite, kleinste und größte Höhe (mm)
    pub fn formatgrenzen(self) -> [f32; 4] {
        match self {
            Modell::PtP300bt => [3.5, 12.0, crate::ptouch::MIN_LAENGE_MM, crate::ptouch::MAX_LAENGE_MM],
            // laut Handbuch: Etiketten 20–75 mm breit, mindestens 15 mm hoch, Druck bis 200 mm
            Modell::S1 => [20.0, 75.0, 15.0, 200.0],
            _ => [10.0, 108.0, 10.0, 367.5],
        }
    }

    /// Einstellbare Druckdichte (kleinste, größte)
    pub fn dichte_bereich(self) -> (u8, u8) {
        match self {
            Modell::D530Pro | Modell::S1 => (1, 15),
            Modell::B1 => (1, 5),
            // ohne einstellbare Dichte
            Modell::PtP300bt => (1, 1),
        }
    }

    /// Anschlussarten, über die das Modell erreichbar ist (immer ein Anfang von
    /// [`Anschlussart::ALLE`], weil die Oberfläche die Felder nach der Nummer zeigt)
    pub fn anschlussarten(self) -> &'static [Anschlussart] {
        match self {
            Modell::D530Pro => &Anschlussart::ALLE,
            Modell::B1 | Modell::PtP300bt => &[Anschlussart::Bluetooth],
            // in der Reihenfolge von Anschlussart::ALLE: die Oberfläche zeigt die Felder nach Nummer
            Modell::S1 => &[Anschlussart::Bluetooth, Anschlussart::Cups, Anschlussart::Usb],
        }
    }

    /// Name der Anschlussart bei diesem Modell („Bluetooth LE“ statt „Bluetooth (SPP)“)
    pub fn anschlussart_name(self, a: Anschlussart) -> &'static str {
        if self.bluetooth_le() && a == Anschlussart::Bluetooth { "Bluetooth LE" } else { a.name() }
    }

    /// Etikettenarten, zwischen denen man wählen kann (leer: keine Wahl)
    pub fn etikettenarten(self) -> &'static [Etikettenart] {
        match self {
            Modell::B1 => &Etikettenart::ALLE,
            Modell::S1 => &[Etikettenart::MitLuecke, Etikettenart::SchwarzeMarke],
            Modell::D530Pro | Modell::PtP300bt => &[],
        }
    }

    /// Druckt mit TSPL-Aufträgen ([`crate::druckauftrag`]); der Drucker schneidet selbst ab,
    /// was über den Druckkopf hinausgeht
    pub fn ist_tspl(self) -> bool {
        matches!(self, Modell::D530Pro | Modell::S1)
    }

    /// Bilddaten im TSPL-Auftrag LZO-gepackt (`BITMAP … ,4,`, nur Phomemo)
    pub fn tspl_lzo(self) -> bool {
        self == Modell::D530Pro
    }

    /// Wie das Bild im TSPL-Auftrag steht: LZO beim Phomemo, Deflate beim Clabel S1 (wie die Hersteller-App)
    pub fn tspl_packung(self) -> crate::tspl::Packung {
        match self {
            Modell::D530Pro => crate::tspl::Packung::Lzo,
            Modell::S1 => crate::tspl::Packung::Deflate,
            Modell::B1 | Modell::PtP300bt => crate::tspl::Packung::Roh,
        }
    }

    /// Spricht das Modell über Bluetooth Low Energy (GATT) statt über SPP?
    pub fn bluetooth_le(self) -> bool {
        self == Modell::B1
    }

    /// Kennlinie für Grauflächen (Punktraster)
    pub fn kennlinie(self) -> &'static Kennlinie {
        match self {
            Modell::D530Pro => Kennlinie::d530_pro(),
            Modell::B1 | Modell::PtP300bt | Modell::S1 => Kennlinie::linear(),
        }
    }

    /// Übliche Etikettengrößen (Breite, Höhe, Lücke in mm) für die Formatwahl
    pub fn formate(self) -> &'static [(f32, f32, f32)] {
        match self {
            Modell::D530Pro => &[(100.0, 150.0, 3.0), (100.0, 100.0, 3.0), (58.0, 60.0, 3.0), (58.0, 40.0, 3.0), (50.0, 30.0, 3.0)],
            Modell::B1 => &[
                (50.0, 30.0, 3.0),
                (50.0, 20.0, 3.0),
                (40.0, 30.0, 3.0),
                (40.0, 20.0, 3.0),
                (30.0, 20.0, 3.0),
                (30.0, 15.0, 3.0),
                (25.0, 15.0, 3.0),
                (20.0, 10.0, 3.0),
            ],
            // Band × Länge, ohne Lücke
            Modell::PtP300bt => &[
                (12.0, 50.0, 0.0),
                (12.0, 30.0, 0.0),
                (12.0, 80.0, 0.0),
                (9.0, 50.0, 0.0),
                (9.0, 30.0, 0.0),
                (6.0, 40.0, 0.0),
                (6.0, 25.0, 0.0),
                (3.5, 30.0, 0.0),
            ],
            Modell::S1 => &[
                (50.0, 30.0, 2.0),
                (40.0, 30.0, 2.0),
                (60.0, 40.0, 2.0),
                (70.0, 50.0, 2.0),
                (75.0, 50.0, 2.0),
                (50.0, 25.0, 2.0),
                (40.0, 20.0, 2.0),
                (30.0, 20.0, 2.0),
            ],
        }
    }
}

/// Druckkopf des Clabel S1 in Punkten (72 mm bei 203 dpi)
pub const S1_KOPF_PUNKTE: usize = 576;

/// Art der Etiketten (NIIMBOT, Clabel S1): wie der Drucker den Etikettenanfang findet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Etikettenart {
    /// Etiketten mit Lücke (Standard)
    #[default]
    MitLuecke,
    /// Endlospapier mit schwarzer Marke
    SchwarzeMarke,
    /// Durchsichtige Etiketten
    Transparent,
}

impl Etikettenart {
    pub const ALLE: [Etikettenart; 3] = [Etikettenart::MitLuecke, Etikettenart::SchwarzeMarke, Etikettenart::Transparent];

    pub fn name(self) -> &'static str {
        match self {
            Etikettenart::MitLuecke => "Mit Lücke",
            Etikettenart::SchwarzeMarke => "Schwarze Marke",
            Etikettenart::Transparent => "Transparent",
        }
    }

    /// Wert für den NIIMBOT-Befehl SetLabelType
    pub fn niimbot_wert(self) -> u8 {
        match self {
            Etikettenart::MitLuecke => 1,
            Etikettenart::SchwarzeMarke => 2,
            Etikettenart::Transparent => 5,
        }
    }

    pub fn index(self) -> usize {
        Self::ALLE.iter().position(|a| *a == self).unwrap_or(0)
    }

    pub fn aus_index(i: usize) -> Self {
        Self::ALLE.get(i).copied().unwrap_or_default()
    }
}

/// Einstellungen für Bandetiketten (Brother P-touch)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bandeinstellungen {
    /// Vorschub vor und nach jedem Etikett (mindestens 2,4 mm); zwischen zwei Etiketten einer
    /// Kette liegt er zweimal
    pub rand_mm: f32,
    /// Das letzte Etikett eines Drucks bis zum Abtrennen ausgeben (kostet etwa 25 mm Band).
    /// Etiketten davor (Kopien, Seriendruck) hängen immer ohne diesen Vorschub aneinander.
    /// Aus: Kettendruck, das letzte Etikett bleibt im Drucker, bis das nächste kommt.
    pub letztes_ausgeben: bool,
    /// Schnittmarken zwischen den Etiketten
    pub schnittmarken: bool,
}

impl Default for Bandeinstellungen {
    fn default() -> Self {
        Bandeinstellungen { rand_mm: crate::ptouch::RAND_MM, letztes_ausgeben: true, schnittmarken: true }
    }
}

/// Etikettformat, das ein Drucker zuletzt hatte (beim Umschalten wiederhergestellt)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Etikettformat {
    pub breite_mm: f32,
    pub hoehe_mm: f32,
    pub luecke_mm: f32,
    #[serde(default)]
    pub lage: Lage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Geraeteprofil {
    pub name: String,
    /// Modell (ältere Einstellungsdateien kennen nur den D530 Pro)
    pub modell: Modell,
    pub dpi: u32,
    /// größte bedruckbare Breite
    pub druckbreite_mm: f32,
    /// Ausgleich der Druckposition: Inhalt so weit nach unten schieben
    pub versatz_y_mm: f32,
    pub dichte: u8,
    pub tempo: u8,
    /// Etikettenart (NIIMBOT, Clabel S1)
    pub etikettenart: Etikettenart,
    /// Rand, Ausgeben und Schnittmarken (nur Bandetiketten)
    pub band: Bandeinstellungen,
    pub anschluss: Anschluss,
    /// Clabel S1: zuletzt vom Drucker gelesene oder gesetzte Abschaltzeit (Minuten)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_aus_min: Option<u8>,
    /// Zuletzt benutztes Etikettformat dieses Druckers
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<Etikettformat>,
}

impl Default for Geraeteprofil {
    fn default() -> Self {
        Self::d530_pro()
    }
}

impl Geraeteprofil {
    /// Phomemo D530 Pro, eingemessen am 29.11.2026 (Dichte 8, Versatz 1 mm).
    pub fn d530_pro() -> Self {
        Geraeteprofil {
            name: "Phomemo D530 Pro".into(),
            modell: Modell::D530Pro,
            dpi: 300,
            druckbreite_mm: 108.0,
            versatz_y_mm: 1.0,
            dichte: 8,
            tempo: 4,
            etikettenart: Etikettenart::MitLuecke,
            band: Bandeinstellungen::default(),
            anschluss: Anschluss::default(),
            auto_aus_min: None,
            format: None,
        }
    }

    /// „Bluetooth LE · 12:34:56:78:9A:BC“, „USB über CUPS · Warteschlange D530-Pro“ …
    pub fn verbindung(&self) -> String {
        format!("{} · {}", self.modell.anschlussart_name(self.anschluss.art), self.anschluss.ziel())
    }

    /// Format für ein neues Etikett: das zuletzt benutzte, sonst das erste übliche des Modells
    /// (Bandetiketten quer: das Band läuft waagerecht wie aus dem Drucker)
    pub fn startformat(&self) -> Etikettformat {
        self.format.unwrap_or_else(|| {
            let (breite_mm, hoehe_mm, luecke_mm) = self.modell.formate()[0];
            let lage = if self.modell.ist_band() { Lage::Quer } else { Lage::Hoch };
            Etikettformat { breite_mm, hoehe_mm, luecke_mm, lage }
        })
    }

    /// Brother PT-P300BT: 180 dpi, Druckkopf 128 Pins, Bänder 3,5/6/9/12 mm. Werte wie in ptdesk;
    /// laut Foto druckt er auf ±0,2 mm mittig, also ohne Versatz. Das Gerät der Werkstatt heißt
    /// „PT-P300BT8324“ (nur klassisches Bluetooth, RFCOMM-Kanal 1).
    pub fn pt_p300bt() -> Self {
        Geraeteprofil {
            name: "Brother PT-P300BT".into(),
            modell: Modell::PtP300bt,
            dpi: crate::ptouch::DPI,
            druckbreite_mm: crate::ptouch::BAENDER[3].druckbar_mm(),
            versatz_y_mm: 0.0,
            dichte: 1,
            tempo: 0,
            etikettenart: Etikettenart::MitLuecke,
            band: Bandeinstellungen::default(),
            anschluss: Anschluss {
                art: Anschlussart::Bluetooth,
                bluetooth_mac: String::new(),
                spp_kanal: 1,
                ..Anschluss::default()
            },
            auto_aus_min: None,
            format: None,
        }
    }

    /// Clabel S1: 203 dpi, Druckkopf 576 Punkte (72 mm), Dichte wie auf der Selbsttestseite 8,
    /// ohne Versatz („Paper Feed Offset: 0mm“). Standard ist Bluetooth („S1-…“, klassisches
    /// SPP auf Kanal 1): nur darüber meldet er Papier, Deckel und Akku. Per USB hat CUPS ihn als
    /// Warteschlange „S1“ (gedruckt wird roh, der Treiber der Warteschlange spielt keine Rolle).
    pub fn s1() -> Self {
        Geraeteprofil {
            name: "Clabel S1".into(),
            modell: Modell::S1,
            dpi: 203,
            druckbreite_mm: S1_KOPF_PUNKTE as f32 / 203.0 * 25.4,
            versatz_y_mm: 0.0,
            dichte: 8,
            tempo: 0,
            etikettenart: Etikettenart::MitLuecke,
            band: Bandeinstellungen::default(),
            anschluss: Anschluss {
                art: Anschlussart::Bluetooth,
                bluetooth_mac: String::new(),
                spp_kanal: 1,
                cups_warteschlange: "S1".into(),
                usb_geraet: crate::anschluss::USB_VORGABE.into(),
                ..Anschluss::default()
            },
            auto_aus_min: None,
            format: None,
        }
    }

    /// NIIMBOT B1: 203 dpi, Druckkopf 384 Punkte (≈ 48 mm), Dichte 1–5 (Standard 3).
    /// Werte wie in niimdesk/niimbluelib; ein B1 meldet sich als „B1-“ und Seriennummer.
    /// Versatz 0,5 mm: eingemessen am 01.12.2026 (Testetikett 50 × 30 lag 0,5 mm zu hoch).
    pub fn b1() -> Self {
        Geraeteprofil {
            name: "NIIMBOT B1".into(),
            modell: Modell::B1,
            dpi: 203,
            druckbreite_mm: 384.0 / 203.0 * 25.4,
            versatz_y_mm: 0.5,
            dichte: 3,
            tempo: 0,
            etikettenart: Etikettenart::MitLuecke,
            band: Bandeinstellungen::default(),
            anschluss: Anschluss { art: Anschlussart::Bluetooth, ..Anschluss::default() },
            auto_aus_min: None,
            format: None,
        }
    }
}

/// Was sich die Oberfläche zwischen zwei Starts merkt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Einstellungen {
    /// Der gewählte Drucker
    pub profil: Geraeteprofil,
    /// Profile der übrigen Drucker (bleiben beim Umschalten erhalten)
    pub weitere_drucker: Vec<Geraeteprofil>,
    /// Beim Start gleich verbinden (Bluetooth: Verbindung halten, sonst Erreichbarkeit überwachen)
    pub beim_start_verbinden: bool,
    /// Magnetisches Raster beim Gestalten: Objekte rasten mit der linken oberen Ecke ein
    pub raster_an: bool,
    /// Rasterweite in mm
    pub raster_mm: f32,
    /// Selbst angegebene Maße von NIIMBOT-Etikettenrollen (siehe [`crate::rollen`])
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rollen: crate::rollen::Gemerkt,
}

impl Default for Einstellungen {
    fn default() -> Self {
        let mut e = Einstellungen {
            profil: Geraeteprofil::d530_pro(),
            weitere_drucker: Vec::new(),
            beim_start_verbinden: true,
            raster_an: false,
            raster_mm: 1.0,
            rollen: Default::default(),
        };
        e.vervollstaendigen();
        e
    }
}

impl Einstellungen {
    /// Für die Prüfprogramme in `examples/`: Profil des Modells aus den gespeicherten
    /// Einstellungen der App (`~/needalabel/einstellungen.json`, dort stehen die
    /// Bluetooth-Adressen), sonst die Vorgabe.
    pub fn gespeichertes_profil(modell: Modell) -> Geraeteprofil {
        let heim = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default();
        let mut e = Einstellungen::laden(&datenordner(Path::new(&heim)).join("einstellungen.json"));
        e.drucker_waehlen(modell);
        e.profil
    }

    /// Liest die Datei; fehlt sie oder ist sie unlesbar, gelten die Standardwerte.
    pub fn laden(pfad: &Path) -> Self {
        let mut e: Einstellungen = std::fs::read_to_string(pfad)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        e.vervollstaendigen();
        e
    }

    pub fn speichern(&self, pfad: &Path) -> std::io::Result<()> {
        if let Some(ordner) = pfad.parent() {
            std::fs::create_dir_all(ordner)?;
        }
        let text = serde_json::to_string_pretty(self).expect("Einstellungen lassen sich immer als JSON schreiben");
        std::fs::write(pfad, text)
    }

    /// Jedes Modell genau einmal: fehlende mit Werkseinstellungen ergänzen, doppelte streichen.
    pub fn vervollstaendigen(&mut self) {
        let aktiv = self.profil.modell;
        let mut gesehen = vec![aktiv];
        self.weitere_drucker.retain(|p| {
            let neu = !gesehen.contains(&p.modell);
            gesehen.push(p.modell);
            neu
        });
        for m in Modell::ALLE {
            if !self.weitere_drucker.iter().any(|p| p.modell == m) && m != aktiv {
                self.weitere_drucker.push(m.standardprofil());
            }
        }
        self.weitere_drucker.sort_by_key(|p| p.modell.index());
    }

    /// Anderen Drucker wählen; das bisherige Profil wandert zu den übrigen.
    pub fn drucker_waehlen(&mut self, modell: Modell) {
        if self.profil.modell == modell {
            return;
        }
        let neu = match self.weitere_drucker.iter().position(|p| p.modell == modell) {
            Some(i) => self.weitere_drucker.remove(i),
            None => modell.standardprofil(),
        };
        let alt = std::mem::replace(&mut self.profil, neu);
        self.weitere_drucker.push(alt);
        self.vervollstaendigen();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alter_ordner_wird_kopiert() {
        let heim = std::env::temp_dir().join(format!("needalabel-test-heim-{}", std::process::id()));
        std::fs::create_dir_all(heim.join("Labelstudio").join("Vorlagen")).unwrap();
        std::fs::write(heim.join("Labelstudio").join("einstellungen.json"), "{}").unwrap();
        std::fs::write(heim.join("Labelstudio").join("Vorlagen").join("a.json"), "[]").unwrap();
        let o = datenordner(&heim);
        assert_eq!(o, heim.join("needalabel"));
        assert_eq!(std::fs::read_to_string(o.join("einstellungen.json")).unwrap(), "{}");
        assert_eq!(std::fs::read_to_string(o.join("Vorlagen").join("a.json")).unwrap(), "[]");
        // der alte Ordner bleibt, ein zweiter Aufruf kopiert nicht noch einmal
        assert!(heim.join("Labelstudio").join("einstellungen.json").exists());
        std::fs::write(o.join("einstellungen.json"), "{\"neu\": 1}").unwrap();
        assert_eq!(datenordner(&heim), o);
        assert_eq!(std::fs::read_to_string(o.join("einstellungen.json")).unwrap(), "{\"neu\": 1}");
        std::fs::remove_dir_all(heim).ok();
    }

    #[test]
    fn fehlende_felder_bekommen_standardwerte() {
        let e: Einstellungen = serde_json::from_str(r#"{"profil":{"dichte":10}}"#).unwrap();
        assert_eq!(e.profil.dichte, 10);
        assert_eq!(e.profil.versatz_y_mm, 1.0);
        assert_eq!(e.profil.anschluss.bluetooth_mac, "");
        assert!(e.beim_start_verbinden);
        assert!(!e.raster_an);
        assert_eq!(e.raster_mm, 1.0);
        assert_eq!(e.profil.modell, Modell::D530Pro);
        let zurueck: Einstellungen = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(zurueck, e);
    }

    #[test]
    fn drucker_umschalten_behaelt_beide_profile() {
        // alte Datei ohne weitere Drucker: der B1 kommt mit Werkseinstellungen dazu
        let mut e: Einstellungen = serde_json::from_str(r#"{"profil":{"dichte":10}}"#).unwrap();
        e.vervollstaendigen();
        assert_eq!(e.weitere_drucker.len(), 3);
        assert_eq!(e.weitere_drucker[0], Geraeteprofil::b1());
        assert_eq!(e.weitere_drucker[1], Geraeteprofil::pt_p300bt());
        assert_eq!(e.weitere_drucker[2], Geraeteprofil::s1());

        e.drucker_waehlen(Modell::B1);
        assert_eq!(e.profil.modell, Modell::B1);
        assert_eq!(e.profil.dpi, 203);
        e.profil.dichte = 4;
        e.drucker_waehlen(Modell::D530Pro);
        assert_eq!(e.profil.dichte, 10, "Einstellungen des D530 bleiben erhalten");
        e.drucker_waehlen(Modell::B1);
        assert_eq!(e.profil.dichte, 4, "Einstellungen des B1 bleiben erhalten");
        assert_eq!(e.weitere_drucker.len(), 3);
        e.drucker_waehlen(Modell::PtP300bt);
        assert_eq!(e.profil.dpi, 180);
        assert_eq!(e.profil.startformat().lage, Lage::Quer, "Band läuft waagerecht");
        assert_eq!(e.profil.modell.druckbar_mm(12.0).map(|d| (d * 100.0).round()), Some(903.0));
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains("\"pt_p300bt\""), "{json}");
        e.drucker_waehlen(Modell::B1);
        assert!((e.profil.druckbreite_mm - 48.05).abs() < 0.01);
        e.drucker_waehlen(Modell::S1);
        assert_eq!((e.profil.dpi, e.profil.dichte), (203, 8));
        assert_eq!(e.profil.anschluss.art, Anschlussart::Bluetooth);
        assert_eq!(e.profil.anschluss.cups_warteschlange, "S1");
        assert_eq!(e.profil.startformat().lage, Lage::Hoch);
        assert!((e.profil.druckbreite_mm - 72.07).abs() < 0.01);
        assert_eq!(e.profil.modell.druckbar_mm(50.0), Some(50.0));
        assert!(!e.profil.modell.tspl_lzo() && Modell::D530Pro.tspl_lzo());
        assert!(serde_json::to_string(&e).unwrap().contains("\"clabel_s1\""));
    }
}
