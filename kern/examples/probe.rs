//! Prüfprogramm für den Druckkern (ohne Oberfläche).
//!
//!   cargo run -p labelstudio-kern --example probe -- vorschau AUSGABE.pbm [ETIKETT.json]
//!   cargo run -p labelstudio-kern --example probe -- auftrag  AUSGABE.bin [ETIKETT.json]
//!   cargo run -p labelstudio-kern --example probe -- testetikett AUSGABE.pbm BREITE HOEHE
//!   cargo run -p labelstudio-kern --example probe -- status
//!   cargo run -p labelstudio-kern --example probe -- drucken [ETIKETT.json]
//!
//! Ohne ETIKETT.json wird das Beispieletikett verwendet.

use std::time::Instant;

use labelstudio_kern::{drucker, etikett::Etikett, profil::{Einstellungen, Modell}};

fn etikett_laden(pfad: Option<&String>) -> Etikett {
    match pfad {
        Some(p) => Etikett::aus_json(&std::fs::read_to_string(p).expect("Datei lesen"))
            .expect("gültiges Etikett"),
        None => Etikett::beispiel(),
    }
}

fn main() {
    let arg: Vec<String> = std::env::args().skip(1).collect();
    let profil = Einstellungen::gespeichertes_profil(Modell::D530Pro);
    match arg.first().map(String::as_str) {
        Some("vorschau") => {
            let e = etikett_laden(arg.get(2));
            let t = Instant::now();
            let bild = labelstudio_kern::vorschaubild(&e, profil.modell);
            println!("gezeichnet und gerastert in {:?}: {}×{} Punkte", t.elapsed(), bild.breite, bild.hoehe);
            std::fs::write(&arg[1], bild.als_pbm()).expect("schreiben");
        }
        Some("testetikett") => {
            let zahl = |i: usize| arg.get(i).and_then(|s| s.parse::<f32>().ok()).expect("Breite und Höhe in mm");
            let e = labelstudio_kern::testetikett::testetikett(
                zahl(2), zahl(3), 3.0, &profil, &labelstudio_kern::testetikett::jetzt());
            std::fs::write(&arg[1], labelstudio_kern::vorschaubild(&e, profil.modell).als_pbm()).expect("schreiben");
            println!("{} Objekte", e.objekte.len());
        }
        Some("auftrag") => {
            let e = etikett_laden(arg.get(2));
            let a = labelstudio_kern::druckauftrag(&e, &profil, 1).expect("Auftrag");
            println!("Auftrag {} Byte", a.len());
            std::fs::write(&arg[1], a).expect("schreiben");
        }
        Some("status") => {
            let mut v = labelstudio_kern::transport::Spp::verbinden(&profil.anschluss.bluetooth_mac, profil.anschluss.spp_kanal)
                .expect("Verbindung");
            let befehle = ["SSSGETTYPE", "SSSGETSN", "SSSGETVERSION", "SSSGETPAPER", "SSSGETCAP", "SSSGETSENSOR"];
            for (b, a) in drucker::abfragen(&mut v, &befehle).expect("Abfrage") {
                println!("{b:16} {a}");
            }
        }
        Some("drucken") => {
            let e = etikett_laden(arg.get(1));
            let a = labelstudio_kern::druckauftrag(&e, &profil, 1).expect("Auftrag");
            println!("Auftrag {} Byte, verbinde mit {} …", a.len(), profil.anschluss.bluetooth_mac);
            let mut v = labelstudio_kern::transport::Spp::verbinden(&profil.anschluss.bluetooth_mac, profil.anschluss.spp_kanal)
                .expect("Verbindung");
            let t = Instant::now();
            let r = drucker::drucken(&mut v, &a, |m| println!("  {m:?}"));
            println!("Ergebnis nach {:?}: {:?}", t.elapsed(), r.map_err(|e| e.to_string()));
        }
        _ => eprintln!("Aufruf: probe vorschau|auftrag AUSGABE [ETIKETT.json] | status | drucken [ETIKETT.json]"),
    }
}
