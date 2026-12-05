//! NIIMBOT B1 über Bluetooth LE prüfen, ohne zu drucken.
//!
//!   cargo run -p labelstudio-kern --example b1 -- suchen
//!   cargo run -p labelstudio-kern --example b1 -- info [ADRESSE]
//!   cargo run -p labelstudio-kern --example b1 -- testbild AUSGABE.pbm [BREITE HOEHE]
//!     (Druckbild des Testetiketts so, wie es zum B1 ginge: 203 dpi, auf 384 Punkte beschnitten)
//!   cargo run -p labelstudio-kern --example b1 -- testdruck [BREITE HOEHE]
//!     (druckt das Testetikett über den Druckerdienst, wie der Knopf „Testetikett“ – DRUCKT WIRKLICH)

use std::time::Duration;

use labelstudio_kern::ble::{self, Ble};
use labelstudio_kern::niimbot::Niimbot;
use labelstudio_kern::profil::{Einstellungen, Modell};

fn main() {
    let arg: Vec<String> = std::env::args().skip(1).collect();
    match arg.first().map(String::as_str) {
        Some("suchen") => match ble::suchen(Duration::from_secs(6)) {
            Ok(g) if g.is_empty() => println!("kein NIIMBOT-Drucker gefunden"),
            Ok(g) => g.iter().for_each(|g| println!("{}  {}  {:?} dBm", g.adresse, g.name, g.signal)),
            Err(e) => eprintln!("Fehler: {e}"),
        },
        Some("info") => {
            let adresse = arg.get(1).cloned().unwrap_or(Einstellungen::gespeichertes_profil(Modell::B1).anschluss.bluetooth_mac);
            let start = std::time::Instant::now();
            let v = match Ble::verbinden(&adresse, Duration::from_secs(10)) {
                Ok(v) => v,
                Err(e) => return eprintln!("Verbinden: {e}"),
            };
            println!("verbunden nach {:.1} s, Schreibgröße {} Bytes", start.elapsed().as_secs_f32(), v.schreibgroesse());
            let mut n = Niimbot::neu(Box::new(v));
            match n.verbinden() {
                Ok(i) => println!(
                    "Modell {} (Nummer {}), Protokoll {}, Seriennr. {:?}, Software {:?}, Hardware {:?}, Akku {:?} %, Druckkopf {:?} Punkte",
                    i.modellname(), i.modell_id, i.protokoll, i.seriennummer, i.software, i.hardware, i.akku, i.kopfbreite
                ),
                Err(e) => return eprintln!("Aushandeln: {e}"),
            }
            match n.herzschlag() {
                Ok(h) => println!("Herzschlag: {h:?}"),
                Err(e) => eprintln!("Herzschlag: {e}"),
            }
            match n.rfid() {
                Ok(r) => println!("Rolle: {r:?}"),
                Err(e) => eprintln!("RFID: {e}"),
            }
        }
        Some("testbild") => {
            let zahl = |i: usize, s: f32| arg.get(i).and_then(|t| t.parse::<f32>().ok()).unwrap_or(s);
            let p = Einstellungen::gespeichertes_profil(Modell::B1);
            let e = labelstudio_kern::testetikett::testetikett(zahl(2, 50.0), zahl(3, 30.0), 3.0, &p, &labelstudio_kern::testetikett::jetzt());
            let bild = labelstudio_kern::druckbild(&e, &p);
            println!("{} × {} Punkte", bild.breite, bild.hoehe);
            std::fs::write(&arg[1], bild.als_pbm()).expect("schreiben");
        }
        Some("testdruck") => {
            use labelstudio_kern::dienst::{Befehl, Druckerdienst, Meldung};
            let zahl = |i: usize, s: f32| arg.get(i).and_then(|t| t.parse::<f32>().ok()).unwrap_or(s);
            let (b, h) = (zahl(1, 50.0), zahl(2, 30.0));
            let p = Einstellungen::gespeichertes_profil(Modell::B1);
            let e = labelstudio_kern::testetikett::testetikett(b, h, 3.0, &p, &labelstudio_kern::testetikett::jetzt());
            let (tx, rx) = std::sync::mpsc::channel();
            let d = Druckerdienst::starten(move |m| {
                let _ = tx.send(m);
            });
            let beginn = std::time::Instant::now();
            d.senden(Befehl::Drucken { etikett: e, profil: p, anzahl: 1, titel: format!("Testetikett {b} × {h} mm") });
            while let Ok(m) = rx.recv_timeout(Duration::from_secs(90)) {
                println!("{:6.1} s  {m:?}", beginn.elapsed().as_secs_f32());
                if matches!(m, Meldung::Fertig(_)) {
                    break;
                }
            }
            // kurz verbunden: der Dienst trennt selbst; Zeit lassen, bis die Verbindung abgebaut ist
            drop(d);
            std::thread::sleep(Duration::from_secs(3));
        }
        _ => eprintln!("Aufruf: b1 suchen | b1 info [ADRESSE] | b1 testbild AUSGABE.pbm [BREITE HOEHE] | b1 testdruck [BREITE HOEHE]"),
    }
}
