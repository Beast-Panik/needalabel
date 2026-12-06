//! Zeitmessung für die Leistungsprüfung. Was länger als [`SCHWELLE`] dauert, landet als
//! „<was>: <ms> ms“ im Android-Protokoll (Kennung `needalabel`, lesen mit
//! `adb logcat -s needalabel`), am Rechner auf stderr. Bei schnellen Abläufen bleibt es still.

use std::time::{Duration, Instant};

/// Ab hier wird gemeldet: ein ganzes Bild bei 60 Bildern je Sekunde
const SCHWELLE: Duration = Duration::from_millis(16);

/// `f` ausführen und die Dauer melden, wenn sie über der Schwelle liegt
pub fn messen<R>(was: &str, f: impl FnOnce() -> R) -> R {
    let start = Instant::now();
    let r = f();
    let dauer = start.elapsed();
    if dauer >= SCHWELLE {
        schreiben(&format!("{was}: {} ms", dauer.as_millis()));
    }
    r
}

#[cfg(target_os = "android")]
fn schreiben(text: &str) {
    use std::ffi::{c_char, c_int, CString};
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    if let Ok(t) = CString::new(text) {
        // 4 = ANDROID_LOG_INFO
        unsafe {
            __android_log_write(4, c"needalabel".as_ptr(), t.as_ptr());
        }
    }
}

#[cfg(not(target_os = "android"))]
fn schreiben(text: &str) {
    if std::env::var_os("NEEDALABEL_ZEIT").is_some() {
        eprintln!("needalabel: {text}");
    }
}

/// Misst bis zum Ende des Gültigkeitsbereichs (für Rückrufe mit frühem `return`)
pub struct Messung {
    was: &'static str,
    start: Instant,
}

impl Messung {
    pub fn neu(was: &'static str) -> Self {
        Messung { was, start: Instant::now() }
    }
}

impl Drop for Messung {
    fn drop(&mut self) {
        let dauer = self.start.elapsed();
        if dauer >= SCHWELLE {
            schreiben(&format!("{}: {} ms", self.was, dauer.as_millis()));
        }
    }
}

thread_local! {
    static BILD_START: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// Zeit je Bild der Oberfläche messen (Zeichnen auf dem Bildschirm samt Hochladen der Bilder)
pub fn bilder_messen(fenster: &slint::Window) {
    let _ = fenster.set_rendering_notifier(|stand, _| match stand {
        slint::RenderingState::BeforeRendering => BILD_START.with(|b| b.set(Some(Instant::now()))),
        slint::RenderingState::AfterRendering => {
            if let Some(start) = BILD_START.with(|b| b.take()) {
                let dauer = start.elapsed();
                if dauer >= SCHWELLE {
                    schreiben(&format!("Bild auf den Schirm: {} ms", dauer.as_millis()));
                }
            }
        }
        _ => {}
    });
}
