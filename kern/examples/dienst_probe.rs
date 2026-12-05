//! Druckerdienst gegen den echten Drucker prüfen – nur Statusabfragen, kein Druck:
//! Bluetooth verbinden, zwei Überwachungsrunden abwarten, Gerätedaten abfragen, trennen.
//!
//!   cargo run -p labelstudio-kern --example dienst_probe [b1|pt]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use labelstudio_kern::profil::{Einstellungen, Modell};
use labelstudio_kern::dienst::{Befehl, Druckerdienst, Meldung, TAKT};

fn main() {
    let (tx, rx) = mpsc::channel();
    let d = Druckerdienst::starten(move |m| {
        let _ = tx.send(m);
    });
    let beginn = Instant::now();
    let zeigen = |m: Meldung| println!("{:6.1} s  {m:?}", beginn.elapsed().as_secs_f32());
    let abwarten = |dauer: Duration| {
        let ende = Instant::now() + dauer;
        while let Ok(m) = rx.recv_timeout(ende.saturating_duration_since(Instant::now())) {
            zeigen(m);
        }
    };
    let profil = match std::env::args().nth(1).as_deref() {
        Some("b1") => Einstellungen::gespeichertes_profil(Modell::B1),
        Some("pt") => Einstellungen::gespeichertes_profil(Modell::PtP300bt),
        _ => Einstellungen::gespeichertes_profil(Modell::D530Pro),
    };
    d.senden(Befehl::Verbinden(profil.clone()));
    abwarten(TAKT * 2 + Duration::from_secs(4));
    d.senden(Befehl::Abfragen(profil));
    abwarten(Duration::from_secs(5));
    d.senden(Befehl::Trennen);
    abwarten(Duration::from_secs(5));
}
