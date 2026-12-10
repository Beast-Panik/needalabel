// Gleiches Bild wie im Browser? Etikett (JSON) nativ rastern und Byte für Byte mit dem Bild
// vergleichen, das `werkzeuge/messen.mjs` aus dem WebAssembly-Modul geschrieben hat.
// Aufruf: cargo run -p needalabel-web --example vergleich -- <etikett.json> <modell 0-3> <bild.bin>
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let modelle = [needalabel_kern::profil::Modell::D530Pro, needalabel_kern::profil::Modell::B1, needalabel_kern::profil::Modell::PtP300bt, needalabel_kern::profil::Modell::S1];
    let m = modelle[a[2].parse::<usize>().unwrap()];
    let e: needalabel_kern::etikett::Etikett = serde_json::from_slice(&std::fs::read(&a[1]).unwrap()).unwrap();
    let b = needalabel_kern::zeichnen::mit_dpi(m.standardprofil().dpi as f32, || needalabel_kern::vorschaubild(&e, m));
    let wasm = std::fs::read(&a[3]).unwrap();
    let gleich = wasm == b.daten;
    let abweichend = wasm.iter().zip(&b.daten).filter(|(x, y)| x != y).count();
    println!("{}x{} gleich={gleich} abweichende_bytes={abweichend} von {}", b.breite, b.hoehe, b.daten.len());
}
