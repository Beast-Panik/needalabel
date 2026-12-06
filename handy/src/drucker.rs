//! Drucker wie in der Desktop-Fassung: Anschluss (Bluetooth, beim D530 Pro auch Netzwerk),
//! Druckwerte (Dichte, Etikettenart, Versatz, Band), Auto-Aus des Clabel S1 und die Daten
//! des verbundenen Druckers (Rolle, Band, Papier, Akku) mit „Größe merken“ und dem
//! Nachschlagen unbekannter NIIMBOT-Rollen.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use needalabel_kern::anschluss::Anschlussart;
use needalabel_kern::dienst::{Befehl, Druckerdaten};
use needalabel_kern::profil::{Etikettenart, Geraeteprofil, Modell};
use needalabel_kern::{clabel, ptouch, rollen};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::{Handyfenster, Zustand, kurz, melden, zahl, zahl_zeigen};

/// Ist ein Ziel eingetragen, über das sich der Drucker erreichen lässt?
pub fn bereit(p: &Geraeteprofil) -> bool {
    match p.anschluss.art {
        Anschlussart::Netzwerk => !p.anschluss.netz_adresse.trim().is_empty(),
        _ => !p.anschluss.bluetooth_mac.trim().is_empty(),
    }
}

/// Auf dem Handy gibt es kein CUPS und kein USB direkt; Netzwerk (TCP) nur, wo das Modell es kennt
pub fn netz_moeglich(m: Modell) -> bool {
    m.anschlussarten().contains(&Anschlussart::Netzwerk)
}

/// Gespeicherte Werte in das Drucker-Blatt
pub fn einstellungen_setzen(ui: &Handyfenster, z: &Zustand) {
    let p = &z.einstellungen.profil;
    let m = p.modell;
    let netz = p.anschluss.art == Anschlussart::Netzwerk;
    ui.set_netz_moeglich(netz_moeglich(m));
    ui.set_anschluss_netz(netz);
    if ui.get_netz_adresse() != p.anschluss.netz_adresse.as_str() {
        ui.set_netz_adresse(p.anschluss.netz_adresse.clone().into());
    }
    if ui.get_netz_port().trim().parse::<u16>().ok() != Some(p.anschluss.netz_port) {
        ui.set_netz_port(p.anschluss.netz_port.to_string().into());
    }
    ui.set_dichte(p.dichte as i32);
    let arten: Vec<SharedString> = m
        .etikettenarten()
        .iter()
        .map(|a| match (m, a) {
            (Modell::S1, Etikettenart::MitLuecke) => "Lückenpapier".into(),
            (Modell::S1, Etikettenart::SchwarzeMarke) => "Schwarzmarke".into(),
            (_, Etikettenart::MitLuecke) => "Mit Lücke".into(),
            _ => a.name().into(),
        })
        .collect();
    ui.set_etikettenarten(ModelRc::new(VecModel::from(arten)));
    ui.set_etikettenart(m.etikettenarten().iter().position(|a| *a == p.etikettenart).unwrap_or(0) as i32);
    zahl_zeigen(ui.get_druck_versatz(), Some(p.versatz_y_mm), |t| ui.set_druck_versatz(t));
    ui.set_ist_band(m.ist_band());
    zahl_zeigen(ui.get_band_rand(), Some(p.band.rand_mm), |t| ui.set_band_rand(t));
    ui.set_band_ende(if p.band.letztes_ausgeben { 0 } else { 1 });
    ui.set_band_schnittmarken(p.band.schnittmarken);
    ui.set_beim_start_verbinden(z.einstellungen.beim_start_verbinden);
    ui.set_auto_aus_zeigen(m == Modell::S1);
    ui.set_auto_aus(auto_aus_index(p.auto_aus_min));
    anzeige_setzen(ui, z);
}

/// Stelle der Abschaltzeit in der Auswahl (−1: unbekannt)
fn auto_aus_index(minuten: Option<u8>) -> i32 {
    minuten.and_then(|m| clabel::ABSCHALTZEITEN.iter().position(|&x| x == m)).map_or(-1, |i| i as i32)
}

/// Druckwert mit Minus und Plus ändern (`richtung` −1 oder 1) bzw. eine Wahl treffen (Index)
pub fn wert(ui: &Handyfenster, z: &mut Zustand, was: &str, v: i32) {
    let p = &mut z.einstellungen.profil;
    match was {
        "dichte" => {
            let (dmin, dmax) = p.modell.dichte_bereich();
            p.dichte = (p.dichte as i32 + v).clamp(dmin as i32, dmax as i32) as u8;
        }
        "versatz" => p.versatz_y_mm = ((p.versatz_y_mm * 2.0).round() / 2.0 + v as f32 * 0.5).clamp(-10.0, 10.0),
        "rand" => p.band.rand_mm = ((p.band.rand_mm * 2.0).round() / 2.0 + v as f32 * 0.5).clamp(ptouch::MIN_RAND_MM, 30.0),
        "art" => {
            if let Some(a) = p.modell.etikettenarten().get(v.max(0) as usize) {
                p.etikettenart = *a;
            }
        }
        "band_ende" => p.band.letztes_ausgeben = v == 0,
        "schnittmarken" => p.band.schnittmarken = !p.band.schnittmarken,
        "beim_start" => z.einstellungen.beim_start_verbinden = !z.einstellungen.beim_start_verbinden,
        _ => return,
    }
    crate::einstellungen_speichern(z);
    einstellungen_setzen(ui, z);
}

/// Eingetippte Zahl übernehmen (Versatz, Rand)
pub fn zahl_gesetzt(ui: &Handyfenster, z: &mut Zustand, was: &str, text: &str) {
    let Some(v) = zahl(text) else { return };
    let p = &mut z.einstellungen.profil;
    match was {
        "versatz" if v.abs() <= 10.0 => p.versatz_y_mm = v,
        "rand" if (ptouch::MIN_RAND_MM..=30.0).contains(&v) => p.band.rand_mm = v,
        "rand" => {
            melden(ui, "Rand: 2,4 bis 30 mm (weniger als 2,4 mm schafft der Drucker nicht)");
            return;
        }
        "versatz" => {
            melden(ui, "Versatz: höchstens 10 mm nach oben oder unten");
            return;
        }
        _ => return,
    }
    crate::einstellungen_speichern(z);
    anzeige_setzen(ui, z);
}

/// Bluetooth (0) oder Netzwerk (1)
pub fn anschluss_setzen(ui: &Handyfenster, z: &mut Zustand, art: i32) {
    let neu = if art == 1 && netz_moeglich(z.einstellungen.profil.modell) { Anschlussart::Netzwerk } else { Anschlussart::Bluetooth };
    if z.einstellungen.profil.anschluss.art == neu {
        return;
    }
    z.dienst.senden(Befehl::Trennen);
    z.verbunden = false;
    z.einstellungen.profil.anschluss.art = neu;
    crate::einstellungen_speichern(z);
    crate::drucker_setzen(ui, z);
}

/// Adresse und Port des Netzwerkdruckers aus den Feldern übernehmen
pub fn netz_gesetzt(ui: &Handyfenster, z: &mut Zustand) {
    let a = &mut z.einstellungen.profil.anschluss;
    a.netz_adresse = ui.get_netz_adresse().trim().to_string();
    match ui.get_netz_port().trim().parse::<u16>() {
        Ok(port) if port > 0 => a.netz_port = port,
        _ => melden(ui, "Port: eine Zahl von 1 bis 65535 (meist 9100)"),
    }
    crate::einstellungen_speichern(z);
    crate::drucker_setzen(ui, z);
}

/// Clabel S1: Abschaltzeit am Drucker setzen
pub fn auto_aus(ui: &Handyfenster, z: &mut Zustand, i: i32) {
    let Some(&minuten) = clabel::ABSCHALTZEITEN.get(i.max(0) as usize) else { return };
    if !bereit(&z.einstellungen.profil) {
        return melden(ui, "Erst den Drucker suchen und antippen.");
    }
    ui.set_auto_aus(i);
    melden(ui, format!("Stelle Auto-Aus am Drucker auf {minuten} min …"));
    z.dienst.senden(Befehl::AutoAus { profil: z.einstellungen.profil.clone(), minuten });
}

/// Abschaltzeit vom Drucker: merken und anzeigen; `None` (Setzen gescheitert) zeigt wieder den
/// zuletzt bekannten Wert
pub fn auto_aus_gemeldet(ui: &Handyfenster, z: &mut Zustand, minuten: Option<u8>) {
    if z.einstellungen.profil.modell != Modell::S1 {
        return;
    }
    if minuten.is_some() {
        z.einstellungen.profil.auto_aus_min = minuten;
        crate::einstellungen_speichern(z);
    }
    ui.set_auto_aus(auto_aus_index(z.einstellungen.profil.auto_aus_min));
}

pub fn abfragen(ui: &Handyfenster, z: &Zustand) {
    let p = &z.einstellungen.profil;
    if !bereit(p) {
        return melden(ui, "Erst den Drucker suchen und antippen.");
    }
    melden(ui, format!("Frage ab: {} …", p.verbindung()));
    z.dienst.senden(Befehl::Abfragen(p.clone()));
}

/// Format des Etiketts als Maße der eingelegten Rolle merken
pub fn rolle_merken(ui: &Handyfenster, z: &mut Zustand) {
    let Some(r) = z.druckerdaten.as_ref().and_then(|d| d.rolle.clone()) else { return };
    let (b, h) = (z.etikett.breite_mm, z.etikett.hoehe_mm);
    z.einstellungen.rollen.insert(r.barcode.clone(), [b, h]);
    crate::einstellungen_speichern(z);
    anzeige_setzen(ui, z);
    melden(ui, format!("Rolle {}: {} × {} mm gemerkt", r.barcode, kurz(b), kurz(h)));
}

/// Neue Druckerdaten: anzeigen; eine neu erkannte Rolle bekannter Größe bzw. ein erkanntes Band
/// gibt das Etikettformat vor. Ergebnis: ob sich das Etikett geändert hat.
pub fn daten_setzen(ui: &Handyfenster, z: &mut Zustand, d: Option<Druckerdaten>) -> bool {
    z.druckerdaten = d;
    let mut geaendert = false;
    let rolle = z.druckerdaten.as_ref().and_then(|d| d.rolle.clone());
    if let Some(r) = rolle.filter(|_| z.einstellungen.profil.modell.bluetooth_le()) {
        if z.rolle_gesehen.as_deref() != Some(r.barcode.as_str()) {
            z.rolle_gesehen = Some(r.barcode.clone());
            if let Some((b, h)) = rollen::groesse(&r.barcode, &z.einstellungen.rollen) {
                if (z.etikett.breite_mm - b).abs() > 0.05 || (z.etikett.hoehe_mm - h).abs() > 0.05 {
                    z.etikett.breite_mm = b;
                    z.etikett.hoehe_mm = h;
                    geaendert = true;
                }
                melden(ui, format!("Rolle {} erkannt: Etikett {} × {} mm", r.barcode, kurz(b), kurz(h)));
            } else if rolle_nachschlagen(ui, z, &r.barcode) {
                melden(ui, format!("Rolle {} erkannt – Maße werden in der NIIMBOT-Cloud nachgeschlagen …", r.barcode));
            } else {
                melden(ui, format!("Rolle {} erkannt, ihre Maße sind unbekannt – Format wählen und „Größe merken“", r.barcode));
            }
        }
    }
    // Bandetiketten: die Breite gibt das eingelegte Band vor (einmal je Band), die Länge bleibt
    let band = z.druckerdaten.as_ref().and_then(|d| d.band.clone());
    if let Some(b) = band.filter(|b| b.bekannt && z.einstellungen.profil.modell.ist_band()) {
        let schluessel = format!("band:{}", b.breite_mm);
        if z.rolle_gesehen.as_deref() != Some(schluessel.as_str()) {
            z.rolle_gesehen = Some(schluessel);
            if (z.etikett.breite_mm - b.breite_mm).abs() > 0.05 {
                z.etikett.breite_mm = b.breite_mm;
                geaendert = true;
                melden(ui, format!("Band {} erkannt: Etikett auf {} mm Breite gestellt", b.kurz(), kurz(b.breite_mm)));
            } else {
                melden(ui, format!("Band {} erkannt", b.kurz()));
            }
        }
    }
    anzeige_setzen(ui, z);
    geaendert
}

/// Maße einer unbekannten Rolle im Hintergrund in der NIIMBOT-Cloud nachschlagen (je Rolle einmal
/// je Sitzung; gesendet wird nur ihr Barcode). Im Selbsttest ohne Netz. Ergebnis: ob nachgeschlagen wird.
fn rolle_nachschlagen(ui: &Handyfenster, z: &mut Zustand, barcode: &str) -> bool {
    if !z.schreiben || !z.cloud_gefragt.insert(barcode.to_string()) {
        return false;
    }
    z.cloud_laeuft = Some(barcode.to_string());
    let w = ui.as_weak();
    let code = barcode.to_string();
    std::thread::spawn(move || {
        let ergebnis = rollen::aus_cloud(&code);
        let _ = w.upgrade_in_event_loop(move |ui| cloud_ergebnis(&ui, code, ergebnis));
    });
    true
}

/// Antwort der Cloud übernehmen
fn cloud_ergebnis(ui: &Handyfenster, code: String, ergebnis: Result<rollen::CloudRolle, String>) {
    let Some(rc) = crate::zustand() else { return };
    let Ok(mut z) = rc.try_borrow_mut() else {
        // gerade belegt: kurz danach noch einmal
        let w = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(ui) = w.upgrade() {
                cloud_ergebnis(&ui, code, ergebnis);
            }
        });
        return;
    };
    z.cloud_laeuft = None;
    let mut geaendert = false;
    match ergebnis {
        Ok(r) => {
            z.einstellungen.rollen.insert(code.clone(), [r.breite_mm, r.laenge_mm]);
            crate::einstellungen_speichern(&z);
            // noch dieselbe Rolle eingelegt: Format jetzt übernehmen
            let noch_da = z.druckerdaten.as_ref().and_then(|d| d.rolle.as_ref()).is_some_and(|r| r.barcode == code);
            if noch_da {
                z.rolle_gesehen = None;
                let d = z.druckerdaten.clone();
                geaendert = daten_setzen(ui, &mut z, d);
            } else {
                anzeige_setzen(ui, &z);
            }
            let name = if r.name.is_empty() { String::new() } else { format!(" ({})", r.name) };
            melden(
                ui,
                format!("Rolle {code}{name}: {} × {} mm aus der NIIMBOT-Cloud übernommen und gemerkt", kurz(r.breite_mm), kurz(r.laenge_mm)),
            );
        }
        Err(e) => {
            anzeige_setzen(ui, &z);
            melden(ui, format!("Rolle {code}: {e} – bitte „Größe merken“"));
        }
    }
    drop(z);
    if geaendert {
        crate::format_geaendert(ui, &rc);
    }
}

/// Zeilen „Rolle, Papier, Deckel …“ und „Akku, Firmware …“ und der Knopf „Größe merken“
pub fn anzeige_setzen(ui: &Handyfenster, z: &Zustand) {
    let p = &z.einstellungen.profil;
    let technik = match p.modell.druckkopf_punkte() {
        _ if p.modell.ist_band() => format!("{} dpi · Bänder 3,5 bis 12 mm", p.dpi),
        Some(k) => format!("{} dpi · Druckkopf {:.0} mm", p.dpi, k as f32 / p.dpi as f32 * 25.4),
        None => format!("{} dpi · bis {:.0} mm breit", p.dpi, p.druckbreite_mm),
    };
    let Some(d) = &z.druckerdaten else {
        ui.set_drucker_daten(format!("{technik}\nNoch keine Daten vom Drucker – verbinden oder „Status abfragen“.").into());
        ui.set_rolle_merken_zeigen(false);
        ui.set_rolle_merken_text("".into());
        return;
    };
    let mut zeile1 = Vec::new();
    let mut merken = None;
    if let Some(r) = &d.rolle {
        let uebrig = (r.gesamt - r.verbraucht).max(0);
        match rollen::groesse(&r.barcode, &z.einstellungen.rollen) {
            Some((b, h)) => {
                zeile1.push(format!("Rolle {} × {} mm", kurz(b), kurz(h)));
                if (z.etikett.breite_mm - b).abs() > 0.05 || (z.etikett.hoehe_mm - h).abs() > 0.05 {
                    merken = Some("Das Etikettformat weicht von der Rolle ab.");
                }
            }
            None if z.cloud_laeuft.as_deref() == Some(r.barcode.as_str()) => {
                zeile1.push(format!("Rolle {}", r.barcode));
                merken = Some("Maße der Rolle werden gesucht …");
            }
            None => {
                zeile1.push(format!("Rolle {}", r.barcode));
                merken = Some("Maße der Rolle unbekannt: Format wählen, dann „Größe merken“.");
            }
        }
        if r.gesamt > 0 {
            zeile1.push(format!("{uebrig} von {} übrig", r.gesamt));
        }
        if d.papier == Some(false) {
            zeile1.push("kein Papier".to_string());
        }
    } else if p.modell.ist_band() {
        match &d.band {
            Some(b) => {
                let art = b.art.strip_suffix("es Band").or(b.art.strip_suffix(" Band")).unwrap_or(&b.art);
                zeile1.push(format!("Band {} mm, {art}, {} auf {}", kurz(b.breite_mm), b.schrift, b.farbe));
                if b.bekannt && (z.etikett.breite_mm - b.breite_mm).abs() > 0.05 {
                    zeile1.push(format!("Etikett ist {} mm breit", kurz(z.etikett.breite_mm)));
                }
            }
            None if !d.meldungen.iter().any(|m| m == "kein Band eingelegt") => zeile1.push("kein Band eingelegt".to_string()),
            None => {}
        }
        zeile1.extend(d.meldungen.iter().cloned());
    } else {
        zeile1.push(
            match d.papier {
                Some(true) => "Papier eingelegt",
                Some(false) => "kein Papier",
                None => "Papier unbekannt",
            }
            .to_string(),
        );
        if d.deckel_zu == Some(true) {
            zeile1.push("Deckel zu".to_string());
        }
        zeile1.extend(d.meldungen.iter().cloned());
    }
    if d.deckel_zu == Some(false) && !p.modell.ist_band() {
        zeile1.push("Deckel offen".to_string());
    }
    let mut zeile2 = Vec::new();
    if let Some(a) = d.akku {
        zeile2.push(format!("Akku {a} %"));
    }
    if let Some(f) = &d.firmware {
        zeile2.push(format!("Firmware {f}"));
    }
    if let Some(n) = &d.seriennummer {
        zeile2.push(format!("Nr. {n}"));
    }
    if zeile2.is_empty() {
        zeile2.push(technik);
    }
    let merken = merken.filter(|_| p.modell.bluetooth_le());
    ui.set_drucker_daten(format!("{}\n{}", zeile1.join(" · "), zeile2.join(" · ")).into());
    ui.set_rolle_merken_text(merken.unwrap_or_default().into());
    ui.set_rolle_merken_zeigen(merken.is_some());
}

/// Druckerdaten kommen vom Druckerdienst (außerhalb jeder Ausleihe des Zustands)
pub fn daten_gemeldet(ui: &Handyfenster, rc: &Rc<RefCell<Zustand>>, d: Option<Druckerdaten>) {
    let geaendert = daten_setzen(ui, &mut rc.borrow_mut(), d);
    if geaendert {
        crate::format_geaendert(ui, rc);
    }
}
