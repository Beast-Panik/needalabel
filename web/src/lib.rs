//! Druckkern als WebAssembly für den Etiketten-Editor in ioBroker.
//!
//! Erster Stand (Spike S1): schlichte Schnittstelle ohne wasm-bindgen, damit sich Ladegröße und
//! Zeichenzeit messen lassen. Ablauf aus JavaScript:
//! 1. `speicher_holen(n)` liefert einen Puffer, dorthin das Etikett als JSON (UTF-8) schreiben.
//! 2. `vorschau(zeiger, n, modell)` zeichnet und rastert es wie der Druck; 0 heißt Erfolg.
//! 3. `ergebnis_zeiger()`, `ergebnis_laenge()`, `bild_breite()`, `bild_hoehe()` lesen das Bild
//!    (1 Bit je Punkt, Zeilen auf volle Bytes aufgefüllt, gesetztes Bit = weiß) oder bei einem
//!    Fehler den Fehlertext.
//! 4. `speicher_freigeben(zeiger, n)` gibt den Puffer aus Schritt 1 zurück.
//!
//! Für den Editor: `aufruf(zeiger, n)` mit einem Befehl als JSON (siehe [`editor`]); 0 heißt Erfolg.
//! Die Antwort (JSON, bei Fehler der Text) liegt bei `antwort_zeiger()`/`antwort_laenge()`, ein Bild
//! bei `bild_zeiger()`/`bild_laenge()` (Maße in der Antwort).

use std::cell::RefCell;

pub mod editor;

use needalabel_kern::etikett::Etikett;
use needalabel_kern::profil::Modell;

thread_local! {
    static ERGEBNIS: RefCell<(Vec<u8>, u32, u32)> = const { RefCell::new((Vec::new(), 0, 0)) };
}

/// Modelle in der Reihenfolge der Kennzahlen, die JavaScript übergibt
const MODELLE: [Modell; 4] = [Modell::D530Pro, Modell::B1, Modell::PtP300bt, Modell::S1];

#[no_mangle]
pub extern "C" fn speicher_holen(laenge: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(laenge.max(1));
    let zeiger = v.as_mut_ptr();
    std::mem::forget(v);
    zeiger
}

/// # Safety
/// `zeiger` und `laenge` stammen aus [`speicher_holen`] und werden nur einmal freigegeben.
#[no_mangle]
pub unsafe extern "C" fn speicher_freigeben(zeiger: *mut u8, laenge: usize) {
    drop(Vec::from_raw_parts(zeiger, 0, laenge.max(1)));
}

/// Etikett (JSON wie in App und Programm) für `modell` zeichnen und rastern.
/// Rückgabe 0: Bild bereit; 1: Fehler, Text im Ergebnis.
///
/// # Safety
/// `zeiger` zeigt auf `laenge` gültige Bytes.
#[no_mangle]
pub unsafe extern "C" fn vorschau(zeiger: *const u8, laenge: usize, modell: u32) -> u32 {
    let bytes = std::slice::from_raw_parts(zeiger, laenge);
    let ergebnis = vorschau_aus_json(bytes, modell);
    ERGEBNIS.with(|e| {
        *e.borrow_mut() = match ergebnis {
            Ok(r) => r,
            Err(text) => (text.into_bytes(), 0, 0),
        }
    });
    ERGEBNIS.with(|e| u32::from(e.borrow().1 == 0))
}

fn vorschau_aus_json(bytes: &[u8], modell: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let modell = *MODELLE.get(modell as usize).ok_or("unbekanntes Modell")?;
    let etikett: Etikett =
        serde_json::from_slice(bytes).map_err(|e| format!("Etikett unlesbar: {e}"))?;
    let bild = needalabel_kern::zeichnen::mit_dpi(modell.standardprofil().dpi as f32, || {
        needalabel_kern::vorschaubild(&etikett, modell)
    });
    Ok((bild.daten, bild.breite as u32, bild.hoehe as u32))
}

#[no_mangle]
pub extern "C" fn ergebnis_zeiger() -> *const u8 {
    ERGEBNIS.with(|e| e.borrow().0.as_ptr())
}

#[no_mangle]
pub extern "C" fn ergebnis_laenge() -> usize {
    ERGEBNIS.with(|e| e.borrow().0.len())
}

#[no_mangle]
pub extern "C" fn bild_breite() -> u32 {
    ERGEBNIS.with(|e| e.borrow().1)
}

#[no_mangle]
pub extern "C" fn bild_hoehe() -> u32 {
    ERGEBNIS.with(|e| e.borrow().2)
}

thread_local! {
    static ANTWORT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static BILD: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Symbolbibliothek (Inhalt von `kern/assets/symbole.bin`) nachreichen. Rückgabe 1: übernommen,
/// 0: war schon da.
///
/// # Safety
/// `zeiger` zeigt auf `laenge` gültige Bytes.
#[no_mangle]
pub unsafe extern "C" fn symbole_setzen(zeiger: *const u8, laenge: usize) -> u32 {
    let bytes = std::slice::from_raw_parts(zeiger, laenge).to_vec();
    needalabel_kern::symbole::daten_setzen(bytes) as u32
}

/// Editor-Befehl als JSON ausführen. Rückgabe 0: Antwort (und ggf. Bild) bereit; 1: Fehlertext.
///
/// # Safety
/// `zeiger` zeigt auf `laenge` gültige Bytes.
#[no_mangle]
pub unsafe extern "C" fn aufruf(zeiger: *const u8, laenge: usize) -> u32 {
    let bytes = std::slice::from_raw_parts(zeiger, laenge);
    let ergebnis = serde_json::from_slice::<serde_json::Value>(bytes)
        .map_err(|f| format!("Befehl unlesbar: {f}"))
        .and_then(|v| editor::aufruf(&v));
    let (antwort, bild, code) = match ergebnis {
        Ok((v, bild)) => (
            v.to_string().into_bytes(),
            bild.map(|b| b.daten).unwrap_or_default(),
            0,
        ),
        Err(text) => (text.into_bytes(), Vec::new(), 1),
    };
    ANTWORT.with(|a| *a.borrow_mut() = antwort);
    BILD.with(|b| *b.borrow_mut() = bild);
    code
}

#[no_mangle]
pub extern "C" fn antwort_zeiger() -> *const u8 {
    ANTWORT.with(|a| a.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn antwort_laenge() -> usize {
    ANTWORT.with(|a| a.borrow().len())
}

#[no_mangle]
pub extern "C" fn bild_zeiger() -> *const u8 {
    BILD.with(|b| b.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn bild_laenge() -> usize {
    BILD.with(|b| b.borrow().len())
}
