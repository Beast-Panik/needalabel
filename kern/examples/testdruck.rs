//! Testetikett über den Druckerdienst drucken – derselbe Weg wie der Knopf „Testetikett“.
//!
//!   cargo run -p labelstudio-kern --example testdruck -- bluetooth|cups|usb|netzwerk [BREITE HOEHE [LUECKE]]
//!
//! Ohne Maße: 100 × 150 mm, Lücke 3 mm. Anschlusswerte wie im Standardprofil des D530 Pro.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use labelstudio_kern::anschluss::Anschlussart;
use labelstudio_kern::dienst::{Befehl, Druckerdienst, Meldung};
use labelstudio_kern::profil::{Einstellungen, Modell};
use labelstudio_kern::testetikett::{jetzt, testetikett};

fn main() {
    let arg: Vec<String> = std::env::args().skip(1).collect();
    let art = match arg.first().map(String::as_str) {
        Some("bluetooth") => Anschlussart::Bluetooth,
        Some("cups") => Anschlussart::Cups,
        Some("usb") => Anschlussart::Usb,
        Some("netzwerk") => Anschlussart::Netzwerk,
        _ => {
            eprintln!("Aufruf: testdruck bluetooth|cups|usb|netzwerk [BREITE HOEHE [LUECKE]]");
            std::process::exit(2);
        }
    };
    let zahl = |i: usize, standard: f32| arg.get(i).and_then(|s| s.replace(',', ".").parse().ok()).unwrap_or(standard);
    let (b, h, l) = (zahl(1, 100.0), zahl(2, 150.0), zahl(3, 3.0));

    let mut profil = Einstellungen::gespeichertes_profil(Modell::D530Pro);
    profil.anschluss.art = art;
    let etikett = testetikett(b, h, l, &profil, &jetzt());
    println!("Testetikett {b} × {h} mm, Lücke {l} mm über {}", profil.anschluss.beschreibung());

    let (tx, rx) = mpsc::channel();
    let dienst = Druckerdienst::starten(move |m| {
        let _ = tx.send(m);
    });
    dienst.senden(Befehl::Drucken { etikett, profil, anzahl: 1, titel: "Testetikett".into() });

    let beginn = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_secs(120)) {
            Ok(Meldung::Fertig(ergebnis)) => {
                println!("{:6.1} s  Ergebnis: {ergebnis:?}", beginn.elapsed().as_secs_f32());
                std::process::exit(if ergebnis.is_ok() { 0 } else { 1 });
            }
            Ok(m) => println!("{:6.1} s  {m:?}", beginn.elapsed().as_secs_f32()),
            Err(_) => {
                println!("keine Rückmeldung nach 120 s");
                std::process::exit(1);
            }
        }
    }
}
