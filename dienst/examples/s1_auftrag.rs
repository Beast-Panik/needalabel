// Werkzeug für Versuche: TSPL-Auftrag eines Testetiketts für den Clabel S1 in eine Datei schreiben,
// etwa um ihn über einen anderen Weg (Bluetooth LE) zu schicken.
// Aufruf: cargo run -p needalabel-dienst --example s1_auftrag -- <datei> [breite_mm] [hoehe_mm] [luecke_mm]
use needalabel_kern::profil::Geraeteprofil;
use needalabel_kern::testetikett::{jetzt, testetikett};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let zahl = |i: usize, vorgabe: f32| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(vorgabe);
    let (breite, hoehe, luecke) = (zahl(2, 50.0), zahl(3, 30.0), zahl(4, 2.0));
    let profil = Geraeteprofil::s1();
    let etikett = testetikett(breite, hoehe, luecke, &profil, &jetzt());
    let auftrag = needalabel_kern::druckauftrag(&etikett, &profil, 1).expect("Auftrag bauen");
    std::fs::write(&a[1], &auftrag).expect("Datei schreiben");
    println!("{} Bytes, {breite} × {hoehe} mm, Lücke {luecke} mm", auftrag.len());
}
