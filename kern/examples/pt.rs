//! Brother PT-P300BT über Bluetooth (SPP) prüfen.
//!
//!   cargo run -p labelstudio-kern --example pt -- info [ADRESSE]
//!     (verbindet, liest den Status, trennt – druckt nichts)
//!   cargo run -p labelstudio-kern --example pt -- testbild AUSGABE.pbm [BREITE LAENGE]
//!     (Druckbild des Band-Testetiketts so, wie es zum Drucker ginge)
//!   cargo run -p labelstudio-kern --example pt -- testdruck [BREITE LAENGE]
//!     (druckt das Band-Testetikett über den Druckerdienst – DRUCKT WIRKLICH, kostet Band)

use std::time::{Duration, Instant};

use labelstudio_kern::profil::{Einstellungen, Modell};
use labelstudio_kern::ptouch::PTouch;
use labelstudio_kern::testetikett;

fn main() {
    let arg: Vec<String> = std::env::args().skip(1).collect();
    let zahl = |i: usize, s: f32| arg.get(i).and_then(|t| t.replace(',', ".").parse::<f32>().ok()).unwrap_or(s);
    match arg.first().map(String::as_str) {
        #[cfg(any(target_os = "linux", windows))]
        Some("info") => {
            let p = Einstellungen::gespeichertes_profil(Modell::PtP300bt);
            let adresse = arg.get(1).cloned().unwrap_or(p.anschluss.bluetooth_mac.clone());
            let start = Instant::now();
            let v = match labelstudio_kern::transport::Spp::verbinden(&adresse, p.anschluss.spp_kanal) {
                Ok(v) => v,
                Err(e) => return eprintln!("Verbinden: {e} (eingeschaltet? mit dem Handy verbunden?)"),
            };
            println!("verbunden nach {:.1} s", start.elapsed().as_secs_f32());
            let mut pt = PTouch::neu(Box::new(v));
            match pt.status_abfragen() {
                Ok(s) => {
                    println!("Modell {} (Serie {:02x}, Modell {:02x})", s.modellname(), s.serie, s.modell);
                    match s.band() {
                        Some(b) => println!("Band {} mm, {}, {} auf {} (bekannt: {})", b.breite_mm, b.art, b.schrift, b.farbe, b.bekannt),
                        None => println!("kein Band"),
                    }
                    let f = s.fehler();
                    println!("Fehler: {}", if f.is_empty() { "keine".to_string() } else { f.join(", ") });
                }
                Err(e) => eprintln!("Status: {e}"),
            }
            drop(pt);
            std::thread::sleep(Duration::from_millis(300));
        }
        Some("testbild") => {
            let p = Einstellungen::gespeichertes_profil(Modell::PtP300bt);
            let e = testetikett::bandetikett(zahl(2, 12.0), zahl(3, 50.0), &p, &testetikett::jetzt());
            let bild = labelstudio_kern::druckbild(&e, &p);
            println!("{} Pins × {} Rasterzeilen", bild.breite, bild.hoehe);
            std::fs::write(&arg[1], bild.als_pbm()).expect("schreiben");
        }
        Some("testdruck") => {
            use labelstudio_kern::dienst::{Befehl, Druckerdienst, Meldung};
            let (b, l) = (zahl(1, 12.0), zahl(2, 50.0));
            let p = Einstellungen::gespeichertes_profil(Modell::PtP300bt);
            let e = testetikett::bandetikett(b, l, &p, &testetikett::jetzt());
            let (tx, rx) = std::sync::mpsc::channel();
            let d = Druckerdienst::starten(move |m| {
                let _ = tx.send(m);
            });
            let beginn = Instant::now();
            d.senden(Befehl::Drucken { etikett: e, profil: p, anzahl: 1, titel: format!("Testetikett Band {b} × {l} mm") });
            while let Ok(m) = rx.recv_timeout(Duration::from_secs(90)) {
                println!("{:6.1} s  {m:?}", beginn.elapsed().as_secs_f32());
                if matches!(m, Meldung::Fertig(_)) {
                    break;
                }
            }
            drop(d);
            std::thread::sleep(Duration::from_secs(1));
        }
        _ => eprintln!("Aufruf: pt info [ADRESSE] | pt testbild AUSGABE.pbm [BREITE LAENGE] | pt testdruck [BREITE LAENGE]"),
    }
}
