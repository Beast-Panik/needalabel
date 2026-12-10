//! needalabel ohne Oberfläche für den ioBroker-Adapter: JSON-Zeilen auf stdin/stdout.
//! Die Befehle beschreibt [`steuerung`].

mod steuerung;

use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex};

use serde_json::json;
use steuerung::{Steuerung, Weiter};

fn main() {
    let stdout = Arc::new(Mutex::new(io::stdout()));
    let aus: steuerung::Ausgabe = Arc::new(move |v| {
        if let Ok(mut a) = stdout.lock() {
            let _ = writeln!(a, "{v}");
            let _ = a.flush();
        }
    });
    aus(json!({ "meldung": "bereit", "version": env!("CARGO_PKG_VERSION") }));
    let mut s = Steuerung::neu(aus);
    for zeile in io::stdin().lock().lines() {
        let Ok(zeile) = zeile else { break };
        if s.zeile(&zeile) == Weiter::Ende {
            break;
        }
    }
    // dem Druckerdienst Zeit zum Trennen lassen
    std::thread::sleep(std::time::Duration::from_millis(300));
}

#[cfg(test)]
mod tests;
