//! Symbolbibliothek am Rechner: Dialog mit Suche, Bereichen und Raster. Ein Klick legt das Symbol
//! als Bild-Objekt mitten aufs Etikett (Suche und Bibliothek: [`needalabel_kern::symbole`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use needalabel_kern::etikett::Objekt;
use needalabel_kern::symbole::{self, Auswahl, Symbol};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, VecModel};

use crate::{Hauptfenster, SymbolKachel, Zustand};

/// Vorschau in Pixeln (Kacheln zeigen das Motiv etwa 50 px groß, auch auf HiDPI scharf)
const VORSCHAU_PX: u32 = 112;

thread_local! {
    static AUSWAHL: RefCell<Auswahl> = RefCell::new(Auswahl::default());
    /// gezeichnete Vorschauen nach (Kennung, Umriss)
    static BILDER: RefCell<HashMap<(&'static str, bool), Image>> = RefCell::new(HashMap::new());
    static SUCHE: Timer = Timer::default();
}

fn vorschau(s: &'static Symbol, umriss: bool) -> Image {
    let u = umriss && s.hat_umriss();
    BILDER.with(|b| {
        let mut b = b.borrow_mut();
        if b.len() > 1000 {
            b.clear();
        }
        b.entry((s.kennung, u))
            .or_insert_with(|| match symbole::vorschau(s, u, VORSCHAU_PX) {
                Some(v) => Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(v.as_raw(), v.width(), v.height())),
                None => Image::default(),
            })
            .clone()
    })
}

/// Gezeigte Treffer und Hinweis in die Oberfläche
fn zeigen(ui: &Hauptfenster) {
    AUSWAHL.with(|a| {
        let a = a.borrow();
        let kacheln: Vec<SymbolKachel> = a
            .sichtbar()
            .iter()
            .map(|s| SymbolKachel { kennung: s.kennung.into(), name: s.name.into(), bild: vorschau(s, a.umriss) })
            .collect();
        ui.set_symbole(ModelRc::new(VecModel::from(kacheln)));
        ui.set_symbol_mehr(a.hat_mehr());
        ui.set_symbol_info(a.info("ein Klick").into());
    });
}

fn suchen(ui: &Hauptfenster) {
    AUSWAHL.with(|a| a.borrow_mut().suchen());
    zeigen(ui);
}

/// Rückrufe des Symbol-Dialogs verbinden; `einfuegen` legt das fertige Objekt aufs Etikett
pub fn einrichten(ui: &Hauptfenster, z: &Rc<RefCell<Zustand>>, einfuegen: fn(&Hauptfenster, &mut Zustand, Objekt)) {
    let w = ui.as_weak();
    ui.on_symbole_oeffnen(move || {
        let ui = w.unwrap();
        // beim ersten Mal entpacken und alles zeigen; danach bleibt die letzte Suche stehen
        if !AUSWAHL.with(|a| a.borrow().gesucht()) {
            suchen(&ui);
        }
        ui.invoke_symbole_zeigen();
    });

    let w = ui.as_weak();
    ui.on_symbol_suchen(move |text| {
        AUSWAHL.with(|a| a.borrow_mut().anfrage = text.to_string());
        // erst suchen, wenn das Tippen kurz ruht
        let w = w.clone();
        SUCHE.with(|t| {
            t.start(slint::TimerMode::SingleShot, Duration::from_millis(150), move || {
                if let Some(ui) = w.upgrade() {
                    suchen(&ui);
                }
            })
        });
    });

    let w = ui.as_weak();
    ui.on_symbol_bereich_setzen(move |b| {
        let ui = w.unwrap();
        AUSWAHL.with(|a| a.borrow_mut().bereich = u8::try_from(b).ok());
        ui.set_symbol_bereich(b);
        suchen(&ui);
    });

    let w = ui.as_weak();
    ui.on_symbol_umriss_geaendert(move || {
        let ui = w.unwrap();
        AUSWAHL.with(|a| a.borrow_mut().umriss = ui.get_symbol_umriss());
        zeigen(&ui);
    });

    let w = ui.as_weak();
    ui.on_symbol_mehr_zeigen(move || {
        let ui = w.unwrap();
        AUSWAHL.with(|a| a.borrow_mut().mehr());
        zeigen(&ui);
    });

    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_symbol_einfuegen(move |kennung| {
        let ui = w.unwrap();
        let Some(s) = symbole::finden(&kennung) else { return };
        let umriss = AUSWAHL.with(|a| a.borrow().umriss);
        let mut z = zc.borrow_mut();
        match symbole::objekt_mittig(s, umriss, z.etikett.ansicht_mm()) {
            Ok(o) => {
                einfuegen(&ui, &mut z, Objekt::Bild(o));
                ui.set_status(format!("Symbol „{}“ eingefügt – lässt sich ohne Verlust beliebig groß ziehen", s.name).into());
            }
            Err(e) => ui.set_status(format!("Symbol ließ sich nicht einfügen: {e}").into()),
        }
    });
}
