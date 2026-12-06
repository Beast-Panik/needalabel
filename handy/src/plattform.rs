//! Was auf Android und auf dem Rechner verschieden läuft: Druckerdienst mit passendem
//! Bluetooth-Verbinder, Gerätesuche, Berechtigungen, das Öffnen von Links und die Dateiauswahl.

use std::path::PathBuf;

use needalabel_kern::dienst::{Druckerdienst, Meldung};

/// Gefundenes Bluetooth-Gerät
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Geraet {
    pub name: String,
    pub adresse: String,
}

/// Ergebnis der Dateiauswahl
#[derive(Clone, Debug, PartialEq)]
pub enum Dateiergebnis {
    /// kein Auftrag offen
    Nichts,
    /// Öffnen: `pfad` ist eine lesbare Kopie, `adresse` die Quelle (Android: content-Adresse) zum
    /// Neu-Einlesen. Speichern: `pfad` bleibt leer.
    Fertig { pfad: PathBuf, name: String, adresse: String },
    Abbruch,
    Fehler(String),
}

#[cfg(target_os = "android")]
pub use crate::bruecke::{
    berechtigungen_anfragen, datei_anzeigen, datei_ergebnis, datei_holen, datei_oeffnen, datei_speichern, link_oeffnen,
    suche_beenden, suche_ergebnisse, suche_laeuft, suche_starten,
};
#[cfg(not(target_os = "android"))]
pub use rechner::{datei_anzeigen, datei_ergebnis, datei_holen, datei_oeffnen, datei_speichern};

/// Auf dem Rechner öffnet das System den Link (zum Prüfen der Handy-Oberfläche).
#[cfg(not(target_os = "android"))]
pub fn link_oeffnen(url: &str) {
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(not(target_os = "windows"))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = r {
        eprintln!("{url} lässt sich nicht öffnen: {e}");
    }
}

#[cfg(target_os = "android")]
pub fn dienst_starten(melden: impl Fn(Meldung) + Send + 'static) -> Druckerdienst {
    Druckerdienst::starten_mit(Box::new(crate::bruecke::verbinden), melden)
}

/// Auf dem Rechner verbindet der Druckerdienst wie in der Desktop-Fassung.
#[cfg(not(target_os = "android"))]
pub fn dienst_starten(melden: impl Fn(Meldung) + Send + 'static) -> Druckerdienst {
    Druckerdienst::starten(melden)
}

/// Auf dem Rechner sucht die Desktop-Fassung; die Handy-Oberfläche zeigt hier nur vorgespielte
/// Geräte (`NEEDALABEL_GERAETE`).
#[cfg(not(target_os = "android"))]
pub fn suche_starten(_le: bool) -> Result<(), String> {
    Err("Auf dem Rechner sucht die Desktop-Fassung nach Druckern.".into())
}

#[cfg(not(target_os = "android"))]
pub fn suche_ergebnisse() -> Vec<Geraet> {
    Vec::new()
}

#[cfg(not(target_os = "android"))]
pub fn suche_laeuft() -> bool {
    false
}

#[cfg(not(target_os = "android"))]
pub fn suche_beenden() {}

#[cfg(not(target_os = "android"))]
pub fn berechtigungen_anfragen() {}

/// Dateiauswahl auf dem Rechner (zum Prüfen der Handy-Oberfläche) mit den Dialogen des Systems.
/// Im Selbsttest liefert `NEEDALABEL_DATEI` die Datei ohne Dialog.
#[cfg(not(target_os = "android"))]
mod rechner {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use super::Dateiergebnis;

    enum Stand {
        Frei,
        Laeuft,
        Da(Dateiergebnis),
    }

    thread_local! {
        static STAND: RefCell<Stand> = const { RefCell::new(Stand::Frei) };
    }

    fn setzen(s: Stand) {
        STAND.with(|x| *x.borrow_mut() = s);
    }

    /// Dateiendungen zu den MIME-Typen der Android-Auswahl
    fn endungen(arten: &[&str]) -> Vec<&'static str> {
        let mut e = Vec::new();
        for a in arten {
            e.extend_from_slice(match *a {
                "image/*" => &["png", "jpg", "jpeg", "bmp", "gif", "webp"][..],
                "application/pdf" => &["pdf"],
                "application/json" => &["json"],
                "text/csv" | "text/comma-separated-values" => &["csv", "tsv", "txt"],
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => &["xlsx", "xlsm"],
                "application/vnd.ms-excel" => &["xls"],
                "application/vnd.oasis.opendocument.spreadsheet" => &["ods"],
                _ => &[],
            });
        }
        e
    }

    fn fertig(pfad: PathBuf) -> Dateiergebnis {
        let name = pfad.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        Dateiergebnis::Fertig { adresse: pfad.display().to_string(), name, pfad }
    }

    pub fn datei_oeffnen(arten: &[&str]) -> Result<(), String> {
        if let Some(p) = std::env::var_os("NEEDALABEL_DATEI") {
            setzen(Stand::Da(fertig(PathBuf::from(p))));
            return Ok(());
        }
        let endungen = endungen(arten);
        setzen(Stand::Laeuft);
        slint::spawn_local(async move {
            let mut d = rfd::AsyncFileDialog::new().set_title("Datei wählen");
            if !endungen.is_empty() {
                d = d.add_filter("Passende Dateien", &endungen);
            }
            setzen(Stand::Da(match d.pick_file().await {
                Some(f) => fertig(f.path().to_path_buf()),
                None => Dateiergebnis::Abbruch,
            }));
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    pub fn datei_speichern(quelle: &Path, vorschlag: &str, _art: &str) -> Result<(), String> {
        let quelle = quelle.to_path_buf();
        let vorschlag = vorschlag.to_string();
        setzen(Stand::Laeuft);
        slint::spawn_local(async move {
            let ziel = rfd::AsyncFileDialog::new().set_title("Speichern unter").set_file_name(&vorschlag).save_file().await;
            setzen(Stand::Da(match ziel {
                Some(z) => match std::fs::copy(&quelle, z.path()) {
                    Ok(_) => Dateiergebnis::Fertig {
                        pfad: PathBuf::new(),
                        name: z.file_name(),
                        adresse: z.path().display().to_string(),
                    },
                    Err(e) => Dateiergebnis::Fehler(e.to_string()),
                },
                None => Dateiergebnis::Abbruch,
            }));
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    pub fn datei_ergebnis() -> Option<Dateiergebnis> {
        STAND.with(|x| {
            let mut s = x.borrow_mut();
            match std::mem::replace(&mut *s, Stand::Frei) {
                Stand::Laeuft => {
                    *s = Stand::Laeuft;
                    None
                }
                Stand::Frei => Some(Dateiergebnis::Nichts),
                Stand::Da(e) => Some(e),
            }
        })
    }

    /// Auf dem Rechner ist die Adresse der Pfad selbst.
    pub fn datei_holen(adresse: &str, _name: &str) -> Result<PathBuf, String> {
        let p = PathBuf::from(adresse);
        if p.is_file() { Ok(p) } else { Err(format!("„{adresse}“ gibt es nicht mehr")) }
    }

    pub fn datei_anzeigen(adresse: &str, _art: &str) {
        super::link_oeffnen(adresse);
    }
}
