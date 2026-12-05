//! Clabel S1 über den Druckerdienst prüfen.
//!
//!   cargo run -p labelstudio-kern --example s1 -- cups|usb|bt [testdruck | autoaus MINUTEN]
//!
//! Ohne Zusatz: verbinden (Bluetooth) bzw. Erreichbarkeit prüfen, abfragen, trennen.
//! Mit „testdruck“ kommt dazwischen ein Testetikett 50 × 30 mm – das kostet ein Etikett.
//! Mit „autoaus 30“ wird die Abschaltzeit im Drucker gesetzt (immer über Bluetooth, bei
//! cups/usb über eine kurze Verbindung).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use labelstudio_kern::anschluss::Anschlussart;
use labelstudio_kern::dienst::{Befehl, Druckerdienst, Meldung, Stufe, TAKT};
use labelstudio_kern::profil::{Einstellungen, Modell};
use labelstudio_kern::testetikett;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut profil = Einstellungen::gespeichertes_profil(Modell::S1);
    profil.anschluss.art = match args.next().as_deref() {
        Some("usb") => Anschlussart::Usb,
        Some("bt") => Anschlussart::Bluetooth,
        _ => Anschlussart::Cups,
    };
    let zusatz = args.next();
    let drucken = zusatz.as_deref() == Some("testdruck");
    let auto_aus: Option<u8> = if zusatz.as_deref() == Some("autoaus") { args.next().and_then(|m| m.parse().ok()) } else { None };
    println!("{}", profil.verbindung());

    let (tx, rx) = mpsc::channel();
    let d = Druckerdienst::starten(move |m| {
        let _ = tx.send(m);
    });
    let beginn = Instant::now();
    // Meldungen zeigen, bis `fertig` zutrifft oder `dauer` abläuft
    let abwarten = |dauer: Duration, fertig: &dyn Fn(&Meldung) -> bool| {
        let ende = Instant::now() + dauer;
        while let Ok(m) = rx.recv_timeout(ende.saturating_duration_since(Instant::now())) {
            if !matches!(m, Meldung::Fortschritt { .. }) {
                println!("{:6.1} s  {m:?}", beginn.elapsed().as_secs_f32());
            }
            if fertig(&m) {
                break;
            }
        }
    };
    let nie = |_: &Meldung| false;

    d.senden(Befehl::Verbinden(profil.clone()));
    abwarten(Duration::from_secs(25), &|m| matches!(m, Meldung::Zustand(z) if z.stufe != Stufe::Laeuft));
    if drucken {
        let (b, h, l) = (50.0, 30.0, 2.0);
        let etikett = testetikett::testetikett(b, h, l, &profil, &testetikett::jetzt());
        let titel = format!("Testetikett {b} × {h} mm");
        d.senden(Befehl::Drucken { etikett, profil: profil.clone(), anzahl: 1, titel });
        abwarten(Duration::from_secs(90), &|m| matches!(m, Meldung::Fertig(_)));
    } else if let Some(minuten) = auto_aus {
        d.senden(Befehl::AutoAus { profil: profil.clone(), minuten });
        abwarten(Duration::from_secs(25), &|m| matches!(m, Meldung::Info(_)));
    } else {
        abwarten(TAKT + Duration::from_secs(2), &nie);
    }
    d.senden(Befehl::Abfragen(profil));
    abwarten(Duration::from_secs(5), &|m| matches!(m, Meldung::Info(_)));
    d.senden(Befehl::Trennen);
    abwarten(Duration::from_secs(3), &nie);
}
