//! needalabel fürs Handy: Startseite mit den gespeicherten Etiketten, Arbeitsfläche zum
//! Gestalten und Drucken. Läuft unter Android (Einstieg [`android_main`]) und zum Prüfen auch
//! auf dem Rechner (`cargo run -p needalabel-handy`, Selbsttest siehe [`starten`]).

slint::include_modules!();

#[cfg(target_os = "android")]
mod bruecke;
mod datei;
mod drucker;
mod plattform;
mod seriendruck;
mod symbole;
mod zeit;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use needalabel_kern::bearbeiten::{self, Griffzug};
use needalabel_kern::anschluss::Anschlussart;
use needalabel_kern::dienst::{Befehl, Druckerdaten, Druckerdienst, Meldung, Stufe};
use needalabel_kern::etikett::{
    Anpassung, Ausrichtung, BarcodeObjekt, BildObjekt, Bilddarstellung, Codeart, Etikett, FlaechenObjekt,
    Fehlerkorrektur, Lage, Objekt, QrObjekt, RahmenObjekt, TextObjekt,
};
use needalabel_kern::profil::{Einstellungen, Etikettformat, Modell};
use needalabel_kern::qrdaten::{self, Feldart};
use needalabel_kern::{codes, serie, testetikett, zeichnen};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, VecModel};

/// So viele Schritte lassen sich rückgängig machen
const VERLAUF: usize = 50;

struct Zug {
    index: usize,
    start_mm: (f32, f32),
    start_pos: (f32, f32),
    /// linke obere Ecke des gezeigten Umrisses minus Position (für das Raster)
    versatz: (f32, f32),
    bewegt: bool,
    vorher: Etikett,
}

/// Zug an einem Anfasser der Auswahl
struct Griff {
    index: usize,
    zug: Griffzug,
    bewegt: bool,
    vorher: Etikett,
}

struct Zustand {
    etikett: Etikett,
    /// Datei des Etiketts in `Etiketten/` (erst nach der ersten Änderung angelegt)
    datei: Option<PathBuf>,
    auswahl: Option<usize>,
    zug: Option<Zug>,
    griff: Option<Griff>,
    verlauf: Vec<Etikett>,
    einstellungen: Einstellungen,
    dienst: Druckerdienst,
    geraete: Vec<plattform::Geraet>,
    verbunden: bool,
    zustand_text: String,
    zustand_stufe: Stufe,
    /// Im Selbsttest (Bildschirmfoto) wird nichts gespeichert und nichts verbunden
    schreiben: bool,
    /// Gespeicherte Etiketten auf der Startseite, gleiche Reihenfolge wie dort
    dateien: Vec<PathBuf>,
    /// Kacheln der Startseite je Datei (mit Änderungszeit und Modell), damit nicht bei jedem
    /// Besuch alle Etiketten neu gelesen und gezeichnet werden
    kacheln: HashMap<PathBuf, (std::time::SystemTime, Modell, Kachel)>,
    /// Vorgezeichnetes Objektbild für den nächsten Zug (siehe [`vorbereiten_planen`])
    vorbereitet: Option<Vorbereitet>,
    /// Was die QR-Eingabemaske gerade zeigt (Objekt, Typ, Feldwerte). Die Maske wird nur neu
    /// gebaut, wenn das Objekt davon abweicht – nicht beim Tippen, sonst springt die Schreibmarke.
    qr_maske: RefCell<Option<QrMaske>>,
    /// Kopiertes oder ausgeschnittenes Objekt
    ablage: Option<Objekt>,
    /// Laufende Dateiauswahl und was mit der Datei geschehen soll
    dateiauftrag: Option<datei::Auftrag>,
    /// Eigene Vorlagen (Name, Datei, Etikett), nach Namen sortiert
    vorlagen: Vec<(String, PathBuf, Etikett)>,
    /// Eingelesene Tabelle mit ihren Datensätzen (Seriendruck)
    serie: Option<seriendruck::Serie>,
    /// Im Seriendruck-Blatt angetippter Datensatz (Vorschau)
    vorschau_zeile: Option<usize>,
    /// Abbruch des laufenden Seriendrucks (wirkt zwischen zwei Datensätzen)
    abbruch: Arc<AtomicBool>,
    /// Zuletzt erstellte Excel-Vorlage, solange keine Tabelle geladen ist (zum Bearbeiten)
    letzte_vorlage: Option<seriendruck::Quelle>,
    /// Was der verbundene Drucker meldet (Rolle, Band, Papier, Akku …)
    druckerdaten: Option<Druckerdaten>,
    /// Zuletzt erkannte Rolle bzw. zuletzt erkanntes Band (gibt das Format nur einmal vor)
    rolle_gesehen: Option<String>,
    /// In dieser Sitzung schon in der NIIMBOT-Cloud nachgeschlagene Rollen
    cloud_gefragt: HashSet<String>,
    /// Rolle, deren Maße gerade nachgeschlagen werden
    cloud_laeuft: Option<String>,
}

type QrMaske = (usize, String, BTreeMap<String, String>);

// ---------------------------------------------------------------- Ordner

fn heim() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn ordner() -> PathBuf {
    needalabel_kern::profil::datenordner(&heim())
}

fn einstellungen_pfad() -> PathBuf {
    ordner().join("einstellungen.json")
}

fn etiketten_ordner() -> PathBuf {
    ordner().join("Etiketten")
}

/// Eigene Vorlagen wie in der Desktop-Fassung
fn vorlagen_ordner() -> PathBuf {
    ordner().join("Vorlagen")
}

/// Arbeitsordner für Dateien, die die Dateiauswahl gleich weitergibt (Speichern unter …)
fn ablage_ordner() -> PathBuf {
    ordner().join("Ausgabe")
}

/// Sicherer Dateiname aus einem Text (wie in der Desktop-Fassung)
fn dateiname(name: &str) -> Option<String> {
    let n: String = name
        .trim()
        .chars()
        .take(40)
        .map(|c| if c.is_control() || "/\\:*?\"<>|\n".contains(c) { '_' } else { c })
        .collect();
    let n = n.trim_start_matches('.').trim().to_string();
    (!n.is_empty()).then_some(n)
}

// ---------------------------------------------------------------- Anzeige

fn kurz(v: f32) -> String {
    let t = format!("{:.1}", v);
    t.trim_end_matches(".0").replace('.', ",")
}

/// Eingetippte Zahl, mit Komma oder Punkt
fn zahl(s: &str) -> Option<f32> {
    s.trim().replace(',', ".").parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Zahl für ein Eingabefeld: höchstens zwei Nachkommastellen, mit Komma
fn zahl_text(v: f32) -> String {
    let t = format!("{v:.2}");
    t.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
}

/// Zahlenfeld nur neu schreiben, wenn es eine andere Zahl zeigt – sonst springt beim Tippen
/// die Schreibmarke. `None` = leeres Feld (z. B. Feldhöhe automatisch).
fn zahl_zeigen(alt: SharedString, neu: Option<f32>, setzen: impl FnOnce(SharedString)) {
    let gleich = match (zahl(&alt), neu) {
        (Some(a), Some(n)) => (a - n).abs() < 0.005,
        (None, None) => true,
        _ => false,
    };
    if !gleich {
        setzen(neu.map(zahl_text).unwrap_or_default().into());
    }
}

/// Rasterweite, wenn das magnetische Raster an ist
fn raster_weite(z: &Zustand) -> Option<f32> {
    z.einstellungen.raster_an.then_some(z.einstellungen.raster_mm).filter(|r| *r > 0.0)
}

/// Versatz beim Einfügen und Duplizieren: etwa 3 mm, mit Raster ein ganzes Vielfaches davon
fn versatz(z: &Zustand) -> f32 {
    raster_weite(z).map_or(3.0, |r| r * (3.0 / r).ceil())
}

fn gezeigt(z: &Zustand) -> Etikett {
    serie::mit_beispielen(&z.etikett)
}

/// 1-Bit-Bild für die Oberfläche: direkt in den Zielpuffer (ohne Zwischenkopie), die Zeilen auf
/// einige Fäden verteilt (auf dem Handy sonst rund 13 ms je Vorschau)
fn bild_aus(bild: &needalabel_kern::raster::Bild1Bit) -> Image {
    let (b, h) = (bild.breite, bild.hoehe);
    let mut puffer = SharedPixelBuffer::<Rgba8Pixel>::new(b as u32, h as u32);
    if b == 0 || h == 0 {
        return Image::from_rgba8(puffer);
    }
    let bz = bild.bytes_je_zeile();
    let zeilen = |ziel: &mut [Rgba8Pixel], quelle: &[u8]| {
        const WEISS: Rgba8Pixel = Rgba8Pixel { r: 255, g: 255, b: 255, a: 255 };
        const SCHWARZ: Rgba8Pixel = Rgba8Pixel { r: 0, g: 0, b: 0, a: 255 };
        for (zeile, q) in ziel.chunks_exact_mut(b).zip(quelle.chunks_exact(bz)) {
            for (x, p) in zeile.iter_mut().enumerate() {
                *p = if q[x / 8] & (0x80 >> (x % 8)) == 0 { SCHWARZ } else { WEISS };
            }
        }
    };
    let teile = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4);
    let je_teil = h.div_ceil(teile);
    let ziel = puffer.make_mut_slice();
    if teile == 1 || b * h < 200_000 {
        zeilen(ziel, &bild.daten);
    } else {
        std::thread::scope(|bereich| {
            for (z, q) in ziel.chunks_mut(je_teil * b).zip(bild.daten.chunks(je_teil * bz)) {
                bereich.spawn(move || zeilen(z, q));
            }
        });
    }
    Image::from_rgba8(puffer)
}

/// Name des Etiketts: Dateiname, sonst der erste Text
/// Ablage des Testetiketts: außerhalb von „Meine Etiketten“
fn testetikett_datei() -> PathBuf {
    ordner().join("testetikett.json")
}

/// Auf dem Handy gibt es keine eigene Benennung: Ein Etikett heißt nach seinem ersten Text.
fn etikettname(z: &Zustand) -> String {
    if z.datei.as_deref() == Some(testetikett_datei().as_path()) {
        return "Testetikett".into();
    }
    erster_text(&z.etikett)
        .or_else(|| z.datei.as_ref().and_then(|d| d.file_stem()).map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_else(|| "Neues Etikett".into())
}

/// Heißt die Datei schon so (oder „Name 2“, „Name 3“ …)?
fn name_passt(pfad: &Path, basis: &str) -> bool {
    let Some(stamm) = pfad.file_stem().map(|s| s.to_string_lossy().to_string()) else { return false };
    stamm == basis
        || stamm.strip_prefix(basis).and_then(|r| r.strip_prefix(' ')).is_some_and(|n| n.parse::<u32>().is_ok())
}

/// Erste Textzeile des Etiketts, sonst der eigene Name des ersten benannten Objekts (z. B. ein
/// eingefügtes PDF heißt wie seine Datei). Platzhalter aus der Tabelle zählen mit ihrem
/// Beispielwert; ohne Beispiel bleibt der Spaltenname ohne Klammern.
fn erster_text(e: &Etikett) -> Option<String> {
    let e = serie::mit_beispielen(e);
    e.objekte
        .iter()
        .find_map(|o| match o {
            Objekt::Text(t) => t.inhalt.lines().next().map(|l| l.replace(['{', '}'], "").trim().to_string()).filter(|l| !l.is_empty()),
            _ => None,
        })
        .or_else(|| e.objekte.iter().map(|o| o.merkmale().name.trim().to_string()).find(|n| !n.is_empty()))
}

fn format_text(e: &Etikett, modell: Modell) -> String {
    if modell.ist_band() {
        format!("Band {} mm · {} mm lang", kurz(e.breite_mm), kurz(e.hoehe_mm))
    } else {
        let lage = if e.lage.ist_hoch() { "" } else { " · quer gestaltet" };
        format!("{} × {} mm{lage} · Format ändern", kurz(e.breite_mm), kurz(e.hoehe_mm))
    }
}

fn vorschau_setzen(ui: &Handyfenster, z: &Zustand) {
    zeit::messen("Vorschau gesamt", || vorschau_setzen_innen(ui, z));
}

fn vorschau_setzen_innen(ui: &Handyfenster, z: &Zustand) {
    let g = zeit::messen("Vorschau: Beispielwerte", || gezeigt(z));
    let bild = zeit::messen("Vorschau: zeichnen", || needalabel_kern::vorschaubild(&g, z.einstellungen.profil.modell));
    zeit::messen("Vorschau: Bild übergeben", || ui.set_vorschau(bild_aus(&bild)));
    ui.set_zug_aktiv(false);
    ui.set_bild_breite_mm(bild.breite as f32 / zeichnen::punkte_je_mm());
    ui.set_bild_hoehe_mm(bild.hoehe as f32 / zeichnen::punkte_je_mm());
    ui.set_titel(etikettname(z).into());
    ui.set_format_text(format_text(&z.etikett, z.einstellungen.profil.modell).into());
    ui.set_kann_zurueck(!z.verlauf.is_empty());
    auswahl_setzen(ui, z, &g);
    zeit::messen("Vorschau: Objektliste", || liste_setzen(ui, z));
    zeit::messen("Vorschau: Raster", || raster_setzen(ui, z));
    vorbereiten_planen(ui);
}

/// Ausgang eines Zugs an den Anfassern oder mit zwei Fingern: das Objekt und sein Umriss. Ein
/// Bild mit festem Seitenverhältnis bekommt vorher wieder ein Feld genau um das sichtbare Bild
/// (von früher kann es noch verzerrt sein), damit beim Ziehen genau dieses Verhältnis bleibt.
fn zug_ausgang(o: Objekt, sichtbar: &Objekt) -> (Objekt, (f32, f32, f32, f32)) {
    if let (Objekt::Bild(b), Objekt::Bild(s)) = (&o, sichtbar) {
        if let Some(n) = feld_ums_bild(b, s) {
            let n = Objekt::Bild(n);
            let rahmen = zeichnen::umriss(&n);
            return (n, rahmen);
        }
    }
    let rahmen = zeichnen::umriss(sichtbar);
    (o, rahmen)
}

/// Feld eines Bilds mit festem Seitenverhältnis auf das sichtbare, mittig eingepasste Bild
/// verkleinern (`None`, wenn es schon passt). Das Verhältnis kommt vom gezeigten Bild `s`.
fn feld_ums_bild(b: &BildObjekt, s: &BildObjekt) -> Option<BildObjekt> {
    let (w, h) = (b.breite_mm, b.hoehe_mm);
    if !b.seitenverhaeltnis || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let a = zeichnen::bild_seitenverhaeltnis(s)?;
    let (nb, nh) = if w / h > a { (h * a, h) } else { (w, w / a) };
    if (w - nb).abs() < 0.05 && (h - nh).abs() < 0.05 {
        return None;
    }
    let mut n = b.clone();
    n.x_mm += (w - nb) / 2.0;
    n.y_mm += (h - nh) / 2.0;
    (n.breite_mm, n.hoehe_mm) = (nb, nh);
    Some(n)
}

/// Erster Schritt eines Zugs an den Anfassern oder mit zwei Fingern: das Ausgangsobjekt
/// einsetzen (ein Bildfeld kann gerade ums Bild gelegt worden sein), dann schweben lassen
fn zug_beginnen(ui: &Handyfenster, z: &mut Zustand, i: usize) {
    let ersatz = z.griff.as_ref().map(|g| &g.zug.objekt).filter(|o| z.etikett.objekte.get(i) != Some(*o)).cloned();
    if let (Some(o), Some(platz)) = (ersatz, z.etikett.objekte.get_mut(i)) {
        *platz = o;
    }
    schweben(ui, z, i);
}

/// Beim Ziehen, Größe-Ändern und bei der Zwei-Finger-Geste nicht bei jeder Bewegung neu zeichnen
/// (auf dem Handy viel zu langsam, vor allem mit Bildern und PDFs): Der Hintergrund ohne das
/// Objekt und das Objekt allein werden einmal gezeichnet. Bis zum Loslassen verschiebt bzw.
/// streckt die Oberfläche nur noch das Objektbild auf den Rahmen der Auswahl; danach zeichnet
/// [`vorschau_setzen`] wieder alles.
fn schweben(ui: &Handyfenster, z: &Zustand, i: usize) {
    let modell = z.einstellungen.profil.modell;
    let dpi = z.einstellungen.profil.dpi as f32;
    // schon vorgezeichnet (in einer ruhigen Sekunde nach der Auswahl)?
    let bilder = match &z.vorbereitet {
        Some(v) if v.index == i && v.modell == modell && v.dpi == dpi && v.etikett == z.etikett => Some((v.hintergrund.clone(), v.objekt.clone())),
        _ => zeit::messen("Zugbeginn (Hintergrund und Objektbild)", || schweben_bilder(z, i)),
    };
    if let Some((hintergrund, objekt)) = bilder {
        ui.set_vorschau(hintergrund);
        ui.set_zug_bild(objekt);
        ui.set_zug_aktiv(true);
    }
}

/// Hintergrund ohne das Objekt `i` und das Objekt allein (Weiß durchsichtig)
fn schweben_bilder(z: &Zustand, i: usize) -> Option<(Image, Image)> {
    let modell = z.einstellungen.profil.modell;
    let mut hintergrund = gezeigt(z);
    if i >= hintergrund.objekte.len() {
        return None;
    }
    let mut o = hintergrund.objekte.remove(i);
    let (ux, uy, ub, uh) = zeichnen::umriss(&o);
    let hintergrund_bild = bild_aus(&needalabel_kern::vorschaubild(&hintergrund, modell));
    // das Objekt allein auf einem Etikett in der Größe seines Umrisses
    hintergrund.objekte.clear();
    let mut allein = hintergrund;
    allein.breite_mm = ub.max(0.5);
    allein.hoehe_mm = uh.max(0.5);
    o.verschieben(-ux, -uy);
    allein.objekte.push(o);
    let bild = needalabel_kern::vorschaubild(&allein, modell);
    let pj = zeichnen::punkte_je_mm();
    let b = ((ub * pj).round() as usize).clamp(1, bild.breite.max(1));
    let h = ((uh * pj).round() as usize).clamp(1, bild.hoehe.max(1));
    let mut puffer = SharedPixelBuffer::<Rgba8Pixel>::new(b as u32, h as u32);
    // Weiß wird durchsichtig, damit die anderen Objekte darunter sichtbar bleiben
    for (n, p) in puffer.make_mut_slice().iter_mut().enumerate() {
        let a = if bild.ist_schwarz(n % b, n / b) { 255 } else { 0 };
        *p = Rgba8Pixel { r: 0, g: 0, b: 0, a };
    }
    Some((hintergrund_bild, Image::from_rgba8(puffer)))
}

/// Vorgezeichnete Bilder für einen Zug am gewählten Objekt, gültig für genau diesen Stand
struct Vorbereitet {
    index: usize,
    etikett: Etikett,
    modell: Modell,
    dpi: f32,
    hintergrund: Image,
    objekt: Image,
}

/// Kurz nach jeder Änderung bzw. Auswahl, wenn nichts los ist, die Bilder für einen Zug am
/// gewählten Objekt schon vorzeichnen; der Zug beginnt dann ohne Stocken. Nicht bei offenem
/// Blatt (dort wird z. B. getippt) und nicht während eines Zugs.
fn vorbereiten_planen(ui: &Handyfenster) {
    thread_local! {
        static VORBEREITEN: Timer = Timer::default();
    }
    let w = ui.as_weak();
    VORBEREITEN.with(|t| {
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(150), move || {
            let (Some(ui), Some(zc)) = (w.upgrade(), zustand()) else { return };
            if ui.get_seite() != 1 || ui.get_blatt() != 0 || ui.get_zug_aktiv() {
                return;
            }
            let neu = {
                let Ok(z) = zc.try_borrow() else { return };
                let Some(i) = z.auswahl.filter(|&i| z.etikett.objekte.get(i).is_some_and(|o| !o.gesperrt() && !o.ausgeblendet())) else {
                    return;
                };
                if z.zug.is_some() || z.griff.is_some() {
                    return;
                }
                let (modell, dpi) = (z.einstellungen.profil.modell, z.einstellungen.profil.dpi as f32);
                if z.vorbereitet.as_ref().is_some_and(|v| v.index == i && v.modell == modell && v.dpi == dpi && v.etikett == z.etikett) {
                    return;
                }
                let ergebnis = zeit::messen("Zug vorbereiten", || schweben_bilder(&z, i)).map(|(hintergrund, objekt)| Vorbereitet {
                    index: i,
                    etikett: z.etikett.clone(),
                    modell,
                    dpi,
                    hintergrund,
                    objekt,
                });
                ergebnis
            };
            if let Ok(mut z) = zc.try_borrow_mut() {
                z.vorbereitet = neu;
            };
        })
    });
}

/// Rahmen der Auswahl während eines Zugs (das Objektbild folgt ihm)
fn rahmen_setzen(ui: &Handyfenster, (x, y, b, h): (f32, f32, f32, f32)) {
    ui.set_auswahl_x(x);
    ui.set_auswahl_y(y);
    ui.set_auswahl_b(b);
    ui.set_auswahl_h(h);
}

/// Umriss eines Objekts, wie es gezeigt wird (Platzhalter mit den Beispielwerten gefüllt)
fn sichtbarer_umriss(z: &Zustand, o: &Objekt) -> (f32, f32, f32, f32) {
    if z.etikett.beispielwerte.is_empty() || matches!(o, Objekt::Bild(_)) {
        return zeichnen::umriss(o);
    }
    let mut huelle = Etikett::leer(z.etikett.breite_mm, z.etikett.hoehe_mm, z.etikett.luecke_mm);
    huelle.beispielwerte = z.etikett.beispielwerte.clone();
    huelle.objekte.push(o.clone());
    serie::mit_beispielen(&huelle).objekte.first().map_or_else(|| zeichnen::umriss(o), zeichnen::umriss)
}

/// Rahmen, Art und Name der Auswahl (ohne neu zu zeichnen)
fn auswahl_setzen(ui: &Handyfenster, z: &Zustand, g: &Etikett) {
    match z.auswahl.and_then(|i| g.objekte.get(i)) {
        Some(o) => {
            ui.set_hat_auswahl(true);
            rahmen_setzen(ui, zeichnen::umriss(o));
            ui.set_auswahl_art(o.name().into());
            ui.set_auswahl_gesperrt(o.gesperrt());
            ui.set_auswahl_index(z.auswahl.unwrap_or_default() as i32);
            ui.set_auswahl_name(z.etikett.objekte.get(z.auswahl.unwrap_or_default()).map(bearbeiten::listenname).unwrap_or_default().into());
        }
        None => {
            ui.set_hat_auswahl(false);
            ui.set_auswahl_art("".into());
            ui.set_auswahl_gesperrt(false);
            ui.set_auswahl_index(-1);
        }
    }
}

/// Objektliste von vorn nach hinten (das zuletzt gezeichnete Objekt steht oben)
fn liste_setzen(ui: &Handyfenster, z: &Zustand) {
    let zeilen: Vec<ObjektZeile> = z
        .etikett
        .objekte
        .iter()
        .enumerate()
        .rev()
        .map(|(i, o)| ObjektZeile {
            index: i as i32,
            name: bearbeiten::listenname(o).into(),
            ausgeblendet: o.ausgeblendet(),
            gesperrt: o.gesperrt(),
        })
        .collect();
    ui.set_objekte(ModelRc::new(VecModel::from(zeilen)));
    ui.set_ablage_voll(z.ablage.is_some());
}

/// Raster aus den Einstellungen; die Linien nur neu setzen, wenn sie sich geändert haben
fn raster_setzen(ui: &Handyfenster, z: &Zustand) {
    let r = z.einstellungen.raster_mm.max(0.5);
    let index = (0..bearbeiten::RASTER.len())
        .min_by(|&a, &b| (bearbeiten::RASTER[a] - r).abs().total_cmp(&(bearbeiten::RASTER[b] - r).abs()))
        .unwrap_or(1);
    ui.set_raster_an(z.einstellungen.raster_an);
    ui.set_raster_index(index as i32);
    if !z.einstellungen.raster_an {
        return;
    }
    let (b, h) = z.etikett.ansicht_mm();
    ui.set_raster_breite(b);
    ui.set_raster_hoehe(h);
    let fein = bearbeiten::rasterlinien(b, h, r);
    if ui.get_raster_fein() != fein.as_str() {
        ui.set_raster_fein(fein.into());
    }
    let grob = bearbeiten::rasterlinien(b, h, bearbeiten::RASTER_GROB.max(r));
    if ui.get_raster_grob() != grob.as_str() {
        ui.set_raster_grob(grob.into());
    }
}

/// Felder des Bearbeiten-Blatts aus dem gewählten Objekt
fn felder_setzen(ui: &Handyfenster, z: &Zustand) {
    let Some(o) = z.auswahl.and_then(|i| z.etikett.objekte.get(i)) else { return };
    let (x, y) = o.position();
    zahl_zeigen(ui.get_bearb_x(), Some(x), |t| ui.set_bearb_x(t));
    zahl_zeigen(ui.get_bearb_y(), Some(y), |t| ui.set_bearb_y(t));
    ui.set_bearb_drehung(bearbeiten::drehung_text(o).unwrap_or_default().into());
    let m = o.merkmale();
    if ui.get_bearb_name() != m.name.as_str() {
        ui.set_bearb_name(m.name.clone().into());
    }
    ui.set_bearb_ausgeblendet(m.ausgeblendet);
    ui.set_bearb_gesperrt(m.gesperrt);
    ui.set_bearb_hinweis(hinweis(z).into());
    ui.set_bearb_aus_tabelle(seriendruck::aus_tabelle(o));
    let breite = |v: Option<f32>| zahl_zeigen(ui.get_bearb_breite(), v, |t| ui.set_bearb_breite(t));
    let hoehe = |v: Option<f32>| zahl_zeigen(ui.get_bearb_hoehe(), v, |t| ui.set_bearb_hoehe(t));
    match o {
        Objekt::Text(t) => {
            // Nur bei echtem Unterschied schreiben: Zurückschreiben während des Tippens setzt
            // Cursor und Eingabezustand der Bildschirmtastatur zurück
            if ui.get_bearb_text() != t.inhalt.as_str() {
                ui.set_bearb_text(t.inhalt.clone().into());
            }
            zahl_zeigen(ui.get_bearb_groesse(), Some(t.groesse_pt), |v| ui.set_bearb_groesse(v));
            ui.set_bearb_fett(t.fett);
            ui.set_bearb_ausrichtung(match t.ausrichtung {
                Ausrichtung::Links => 0,
                Ausrichtung::Mitte => 1,
                Ausrichtung::Rechts => 2,
            });
            ui.set_bearb_kasten(t.feld_breite_mm.is_some());
            breite(t.feld_breite_mm);
            hoehe(t.feld_hoehe_mm);
            ui.set_bearb_anpassen(t.anpassen.index() as i32);
            zahl_zeigen(ui.get_bearb_min(), Some(t.min_groesse_pt), |v| ui.set_bearb_min(v));
        }
        Objekt::Rahmen(r) => {
            breite(Some(r.breite_mm));
            hoehe(Some(r.hoehe_mm));
            zahl_zeigen(ui.get_bearb_staerke(), Some(r.staerke_mm), |v| ui.set_bearb_staerke(v));
        }
        Objekt::Flaeche(f) => {
            breite(Some(f.breite_mm));
            hoehe(Some(f.hoehe_mm));
            zahl_zeigen(ui.get_bearb_grau(), Some(f.grau_prozent.round()), |v| ui.set_bearb_grau(v));
        }
        Objekt::Barcode(b) => {
            if ui.get_bearb_inhalt() != b.inhalt.as_str() {
                ui.set_bearb_inhalt(b.inhalt.clone().into());
            }
            ui.set_bearb_codeart(b.code.index() as i32);
            ui.set_bearb_klartext(b.klartext);
            breite(Some(b.breite_mm));
            hoehe(Some(b.hoehe_mm));
        }
        Objekt::QrCode(q) => {
            let stand = (z.auswahl.unwrap_or_default(), q.typ.clone(), q.felder.clone());
            if z.qr_maske.borrow().as_ref() != Some(&stand) {
                qr_maske_setzen(ui, q);
                *z.qr_maske.borrow_mut() = Some(stand);
            }
            hoehe(Some(q.groesse_mm));
            ui.set_bearb_fehler(q.fehlerkorrektur.index() as i32);
            let (meldung, fehler) = match qrdaten::inhalt_von(q) {
                Err(e) => (format!("⚠ {e}"), true),
                Ok(_) => {
                    let h = codes::qr_hinweis(q);
                    let fehler = h.contains('⚠');
                    (h, fehler)
                }
            };
            ui.set_qr_meldung(meldung.into());
            ui.set_qr_meldung_fehler(fehler);
        }
        Objekt::Bild(b) => {
            breite(Some(b.breite_mm));
            hoehe(Some(b.hoehe_mm));
            ui.set_bild_quelle(bearbeiten::bild_quelle(b).into());
            ui.set_bild_seiten(zeichnen::bild_pdf_seiten(b).unwrap_or(0) as i32);
            ui.set_bild_seite(b.seite as i32 + 1);
            ui.set_bild_darstellung(b.darstellung.index() as i32);
            ui.set_bild_seitenverhaeltnis(b.seitenverhaeltnis);
            ui.set_bild_original(zeichnen::bild_originalgroesse(b).is_some());
            zahl_zeigen(ui.get_bild_massstab(), bearbeiten::massstab(b), |v| ui.set_bild_massstab(v));
        }
    }
}

/// Hinweise zum gewählten Objekt wie am Rechner: Lesbarkeit des Barcodes, Passen des Textes,
/// Bildquelle, Tabellenspalten. Gemessen wird am gezeigten Etikett (mit Beispielwerten).
fn hinweis(z: &Zustand) -> String {
    let Some(i) = z.auswahl else { return String::new() };
    let g = gezeigt(z);
    let (Some(roh), Some(o)) = (z.etikett.objekte.get(i), g.objekte.get(i)) else { return String::new() };
    // Die Hinweise zum QR-Code stehen schon unter seiner Eingabemaske
    let mut zeilen: Vec<String> = match o {
        Objekt::Barcode(b) => vec![codes::barcode_hinweis(b)],
        _ => Vec::new(),
    };
    if matches!(o, Objekt::Text(_) | Objekt::Bild(_)) {
        let bild = matches!(o, Objekt::Bild(_));
        for m in zeichnen::pruefen(o).into_iter().filter(|m| !(bild && m.stufe == zeichnen::Stufe::Hinweis)) {
            let zeichen = if m.stufe == zeichnen::Stufe::Hinweis { "ℹ" } else { "⚠" };
            zeilen.push(format!("{zeichen} {}", m.text));
        }
    }
    let spalten = serie::spalten(&Etikett { objekte: vec![roh.clone()], ..Etikett::leer(0.0, 0.0, 0.0) });
    if !spalten.is_empty() && !matches!(o, Objekt::Bild(_)) {
        let namen: Vec<String> = spalten.iter().map(|c| format!("„{}“", c.name)).collect();
        let beispiele: Vec<String> = z.etikett.beispielwerte.keys().map(|k| serie::schluessel(k)).collect();
        let mit_beispiel = spalten.iter().all(|c| beispiele.contains(&serie::schluessel(&c.name)));
        zeilen.push(format!(
            "Aus Tabellenspalte {}{}",
            namen.join(", "),
            if mit_beispiel { " – die Vorschau zeigt den Beispielwert" } else { "" }
        ));
        if let Objekt::Text(t) = roh {
            if t.feld_breite_mm.is_none() {
                zeilen.push("⚠ Ohne feste Feldgröße kann ein langer Tabellenwert über den Rand laufen.".into());
            }
        }
    }
    zeilen.retain(|z| !z.trim().is_empty());
    zeilen.join("\n")
}

/// Eingabemaske des QR-Inhaltstyps aus dem Objekt füllen (neues Modell, wie in der Desktop-Fassung)
fn qr_maske_setzen(ui: &Handyfenster, q: &QrObjekt) {
    let t = qrdaten::typ(&q.typ).unwrap_or(&qrdaten::TYPEN[0]);
    let felder: Vec<QrFeld> = t
        .felder
        .iter()
        .map(|f| {
            let wert = q
                .felder
                .get(f.schluessel)
                .cloned()
                .or_else(|| (t.schluessel == "text").then(|| q.inhalt.clone()))
                .unwrap_or_else(|| f.standard.to_string());
            // Platzhalter aus der Tabelle (am Rechner angelegt) bleiben als Text bearbeitbar
            let tabellenwert = serie::hat_platzhalter(&wert)
                || match f.art {
                    Feldart::Auswahl(liste) => !liste.iter().any(|(_, w)| *w == wert),
                    Feldart::Haken => !["", "0", "1"].contains(&wert.as_str()),
                    _ => false,
                };
            let (art, auswahl, auswahl_index) = match f.art {
                _ if tabellenwert && f.art != Feldart::Mehrzeilig => (6, Vec::new(), 0),
                Feldart::Zeile => (0, Vec::new(), 0),
                Feldart::Mehrzeilig => (1, Vec::new(), 0),
                Feldart::Passwort => (2, Vec::new(), 0),
                Feldart::Auswahl(liste) => (
                    3,
                    liste.iter().map(|(anzeige, _)| SharedString::from(*anzeige)).collect(),
                    liste.iter().position(|(_, w)| *w == wert).unwrap_or(0) as i32,
                ),
                Feldart::Haken => (4, Vec::new(), 0),
                Feldart::Zeitpunkt => (5, Vec::new(), 0),
            };
            QrFeld {
                beschriftung: f.beschriftung.into(),
                art,
                wert: wert.into(),
                platzhalter: f.platzhalter.into(),
                auswahl: ModelRc::new(VecModel::from(auswahl)),
                auswahl_index,
            }
        })
        .collect();
    ui.set_qr_felder(ModelRc::new(VecModel::from(felder)));
    ui.set_qr_typ_index(qrdaten::typ_index(&q.typ) as i32);
    ui.set_qr_typ_hinweis(t.hinweis.into());
    ui.set_qr_fk_fest(t.fehlerkorrektur.is_some());
}

fn stufe_zahl(s: Stufe) -> i32 {
    match s {
        Stufe::Getrennt => 0,
        Stufe::Laeuft => 1,
        Stufe::Bereit => 2,
        Stufe::Warnung => 3,
        Stufe::Fehler => 4,
    }
}

/// Druckerzeile, Druckerliste, Bluetooth-Gerät und Formate
fn drucker_setzen(ui: &Handyfenster, z: &Zustand) {
    let p = &z.einstellungen.profil;
    ui.set_drucker_name(p.modell.name().into());
    let mac = p.anschluss.bluetooth_mac.trim();
    let netz = p.anschluss.art == Anschlussart::Netzwerk;
    let bereit = drucker::bereit(p);
    let text = match (bereit, netz) {
        (true, _) => z.zustand_text.clone(),
        (false, true) => "noch keine Netzwerkadresse – antippen".to_string(),
        (false, false) => "noch kein Gerät gewählt – antippen".to_string(),
    };
    ui.set_drucker_text(text.into());
    ui.set_drucker_stufe(if bereit { stufe_zahl(z.zustand_stufe) } else { 0 });
    ui.set_verbunden(z.verbunden);
    ui.set_bluetooth_le(p.modell.bluetooth_le());
    let zeilen: Vec<DruckerZeile> = Modell::ALLE
        .iter()
        .map(|&m| {
            let gewaehlt = m == p.modell;
            let profil = if gewaehlt { p } else { z.einstellungen.weitere_drucker.iter().find(|q| q.modell == m).unwrap_or(p) };
            let netz = profil.anschluss.art == Anschlussart::Netzwerk;
            let art = if netz { "Netzwerk" } else if m.bluetooth_le() { "Bluetooth LE" } else { "Bluetooth" };
            let ziel = if netz { profil.verbindung() } else { profil.anschluss.bluetooth_mac.clone() };
            let text = match (gewaehlt, drucker::bereit(profil)) {
                (true, true) => format!("{art} · {}", z.zustand_text),
                (_, false) => format!("{art} · {}", if netz { "noch keine Adresse" } else { "noch kein Gerät" }),
                (false, true) => format!("{art} · {ziel}"),
            };
            DruckerZeile {
                name: m.name().into(),
                text: text.into(),
                stufe: if gewaehlt && bereit { stufe_zahl(z.zustand_stufe) } else { 0 },
                gewaehlt,
            }
        })
        .collect();
    ui.set_drucker(ModelRc::new(VecModel::from(zeilen)));
    ui.set_geraet_text(
        if mac.is_empty() { "Noch kein Gerät – bitte suchen".to_string() } else { format!("Gerät {mac}") }.into(),
    );
    drucker::einstellungen_setzen(ui, z);
    let geraete: Vec<Geraet> =
        z.geraete.iter().map(|g| Geraet { name: g.name.clone().into(), adresse: g.adresse.clone().into() }).collect();
    ui.set_geraete(ModelRc::new(VecModel::from(geraete)));
    let e = &z.etikett;
    let formate: Vec<SharedString> = p
        .modell
        .formate()
        .iter()
        .map(|&(b, h, _)| if p.modell.ist_band() { format!("Band {} mm · {} mm lang", kurz(b), kurz(h)) } else { format!("{} × {} mm", kurz(b), kurz(h)) }.into())
        .collect();
    ui.set_formate(ModelRc::new(VecModel::from(formate)));
    let index = p
        .modell
        .formate()
        .iter()
        .position(|&(b, h, _)| (b - e.breite_mm).abs() < 0.01 && (h - e.hoehe_mm).abs() < 0.01)
        .map_or(-1, |i| i as i32);
    ui.set_format_index(index);
    ui.set_format_quer(bearbeiten::quer_gezeigt(e));
    ui.set_format_lage(match e.lage {
        Lage::Hoch => 0,
        Lage::Quer => 1,
        Lage::QuerGegen => 2,
    });
    ui.set_format_band(p.modell.ist_band());
    zahl_zeigen(ui.get_format_b(), Some(e.breite_mm), |t| ui.set_format_b(t));
    zahl_zeigen(ui.get_format_h(), Some(e.hoehe_mm), |t| ui.set_format_h(t));
    zahl_zeigen(ui.get_format_luecke(), Some(e.luecke_mm), |t| ui.set_format_luecke(t));
    let vorlagen: Vec<VorlageZeile> = z
        .vorlagen
        .iter()
        .map(|(name, _, e)| VorlageZeile {
            name: name.clone().into(),
            info: format!(
                "{} × {} mm · {} {}",
                kurz(e.breite_mm),
                kurz(e.hoehe_mm),
                e.objekte.len(),
                if e.objekte.len() == 1 { "Objekt" } else { "Objekte" }
            )
            .into(),
        })
        .collect();
    ui.set_vorlagen(ModelRc::new(VecModel::from(vorlagen)));
}

/// Eigene Vorlagen aus dem Vorlagenordner, nach Namen sortiert
fn vorlagen_laden() -> Vec<(String, PathBuf, Etikett)> {
    let mut v: Vec<(String, PathBuf, Etikett)> = std::fs::read_dir(vorlagen_ordner())
        .map(|d| {
            d.flatten()
                .filter_map(|e| {
                    let pfad = e.path();
                    if pfad.extension()? != "json" {
                        return None;
                    }
                    let etikett = Etikett::aus_json(&std::fs::read_to_string(&pfad).ok()?).ok()?;
                    let name = pfad.file_stem()?.to_string_lossy().into_owned();
                    Some((name, pfad, etikett))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|(n, _, _)| n.to_lowercase());
    v
}

fn alles_setzen(ui: &Handyfenster, z: &Zustand) {
    zeichnen::dpi_setzen(z.einstellungen.profil.dpi as f32);
    // Die Vorschau braucht nur der Editor; wer ihn zeigt, setzt vorher die Seite (siehe `oeffnen`)
    if ui.get_seite() == 1 {
        vorschau_setzen(ui, z);
    }
    felder_setzen(ui, z);
    drucker_setzen(ui, z);
}

// ---------------------------------------------------------------- Meldungen

fn melden(ui: &Handyfenster, text: impl Into<SharedString>) {
    thread_local! {
        static AUSBLENDEN: Timer = Timer::default();
    }
    ui.set_status(text.into());
    let w = ui.as_weak();
    AUSBLENDEN.with(|t| {
        t.start(slint::TimerMode::SingleShot, Duration::from_secs(6), move || {
            if let Some(ui) = w.upgrade() {
                ui.set_status("".into());
            }
        })
    });
}

// ---------------------------------------------------------------- Speichern

fn einstellungen_speichern(z: &Zustand) {
    if z.schreiben {
        let _ = z.einstellungen.speichern(&einstellungen_pfad());
    }
}

/// Etikett in `Etiketten/` sichern; leere Etiketten werden nicht angelegt.
fn etikett_speichern(z: &mut Zustand) {
    if !z.schreiben || z.etikett.objekte.is_empty() {
        return;
    }
    let basis = dateiname(&erster_text(&z.etikett).unwrap_or_else(|| "Etikett".into())).unwrap_or_else(|| "Etikett".into());
    let o = etiketten_ordner();
    // Der Dateiname folgt dem ersten Text; Dateien außerhalb (Testetikett) bleiben, wo sie sind
    let pfad = match &z.datei {
        Some(p) if !p.starts_with(&o) || name_passt(p, &basis) => p.clone(),
        _ => {
            let mut p = o.join(format!("{basis}.json"));
            let mut n = 2;
            while p.exists() {
                p = o.join(format!("{basis} {n}.json"));
                n += 1;
            }
            p
        }
    };
    if let Some(o) = pfad.parent() {
        let _ = std::fs::create_dir_all(o);
    }
    if std::fs::write(&pfad, z.etikett.als_json()).is_ok() {
        if let Some(alt) = z.datei.replace(pfad.clone()) {
            if alt != pfad && alt.starts_with(&o) {
                let _ = std::fs::remove_file(alt);
            }
        }
    }
}

/// Zug am Anfasser oder Zwei-Finger-Geste beenden: in den Verlauf, neu zeichnen, speichern
fn griff_beenden(ui: &Handyfenster, zc: &Rc<RefCell<Zustand>>) {
    let bewegt = {
        let mut z = zc.borrow_mut();
        match z.griff.take() {
            Some(g) if g.bewegt => {
                z.verlauf.push(g.vorher);
                if z.verlauf.len() > VERLAUF {
                    z.verlauf.remove(0);
                }
                true
            }
            _ => false,
        }
    };
    if bewegt {
        nach_aenderung(ui, zc);
    }
}

/// Nach jeder Änderung: neu zeichnen, kurz darauf speichern
fn nach_aenderung(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>) {
    thread_local! {
        static SPEICHERN: Timer = Timer::default();
    }
    {
        let zz = z.borrow();
        vorschau_setzen(ui, &zz);
        zeit::messen("Felder", || felder_setzen(ui, &zz));
    }
    let z = z.clone();
    SPEICHERN.with(|t| {
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(800), move || {
            zeit::messen("Speichern", || etikett_speichern(&mut z.borrow_mut()))
        })
    });
}

fn merken(z: &mut Zustand) {
    z.verlauf.push(z.etikett.clone());
    if z.verlauf.len() > VERLAUF {
        z.verlauf.remove(0);
    }
}

// ---------------------------------------------------------------- Startseite

fn miniatur(e: &Etikett, modell: Modell) -> Image {
    let bild = zeit::messen("Miniatur", || zeichnen::mit_dpi(60.0, || needalabel_kern::vorschaubild(&serie::mit_beispielen(e), modell)));
    bild_aus(&bild)
}

fn etiketten_setzen(ui: &Handyfenster, z: &mut Zustand) {
    zeit::messen("Startseite: Etiketten", || etiketten_setzen_innen(ui, z));
}

fn etiketten_setzen_innen(ui: &Handyfenster, z: &mut Zustand) {
    let mut dateien: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(etiketten_ordner())
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
                .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
                .collect()
        })
        .unwrap_or_default();
    dateien.sort_by(|a, b| b.0.cmp(&a.0));
    let modell = z.einstellungen.profil.modell;
    let mut kacheln = Vec::new();
    z.dateien.clear();
    // nur neue und geänderte Etiketten lesen und zeichnen
    z.kacheln.retain(|p, _| dateien.iter().any(|(_, d)| d == p));
    for (zeit, p) in dateien {
        if let Some((z_alt, m_alt, k)) = z.kacheln.get(&p) {
            if *z_alt == zeit && *m_alt == modell {
                kacheln.push(k.clone());
                z.dateien.push(p);
                continue;
            }
        }
        let Ok(e) = std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| Etikett::aus_json(&t).map_err(|e| e.to_string()))
        else {
            continue;
        };
        let kachel = Kachel {
            // wie der Titel: nach dem ersten Text, sonst nach der Datei
            name: erster_text(&e)
                .or_else(|| p.file_stem().map(|s| s.to_string_lossy().to_string()))
                .unwrap_or_default()
                .into(),
            info: format!(
                "{} × {} mm · {} {}",
                kurz(e.breite_mm),
                kurz(e.hoehe_mm),
                e.objekte.len(),
                if e.objekte.len() == 1 { "Objekt" } else { "Objekte" }
            )
            .into(),
            bild: miniatur(&e, modell),
        };
        z.kacheln.insert(p.clone(), (zeit, modell, kachel.clone()));
        kacheln.push(kachel);
        z.dateien.push(p);
    }
    ui.set_etiketten(ModelRc::new(VecModel::from(kacheln)));
}

/// Leeres Etikett im Format des gewählten Druckers
fn leeres_etikett(z: &Zustand) -> Etikett {
    let f = z.einstellungen.profil.startformat();
    Etikett { lage: f.lage, ..Etikett::leer(f.breite_mm, f.hoehe_mm, f.luecke_mm) }
}

fn oeffnen(ui: &Handyfenster, z: &mut Zustand, e: Etikett, datei: Option<PathBuf>) {
    z.etikett = e;
    z.datei = datei;
    z.auswahl = None;
    z.vorschau_zeile = None;
    z.vorbereitet = None;
    z.verlauf.clear();
    ui.set_blatt(0);
    ui.set_seite(1);
    zeit::messen("Öffnen", || alles_setzen(ui, z));
}

// ---------------------------------------------------------------- Bearbeiten

/// Neues Objekt passend zur Etikettgröße
fn neues_objekt(art: &str, e: &Etikett) -> Objekt {
    let (w, h) = e.ansicht_mm();
    let rand = 2.0_f32.min(w / 10.0);
    match art {
        "rahmen" => Objekt::Rahmen(RahmenObjekt {
            x_mm: 1.0,
            y_mm: 1.0,
            breite_mm: (w - 2.0).max(2.0),
            hoehe_mm: (h - 2.0).max(2.0),
            staerke_mm: 0.5,
            merkmale: Default::default(),
        }),
        "flaeche" => Objekt::Flaeche(FlaechenObjekt {
            x_mm: rand,
            y_mm: rand,
            breite_mm: (w / 2.0).round().max(2.0),
            hoehe_mm: (h / 3.0).round().max(2.0),
            grau_prozent: 50.0,
            merkmale: Default::default(),
        }),
        "barcode" => Objekt::Barcode(BarcodeObjekt {
            x_mm: rand,
            y_mm: (h / 2.0).round(),
            inhalt: "NEEDALABEL-001".into(),
            code: Codeart::Code128,
            breite_mm: (w - 2.0 * rand).min(60.0).max(10.0),
            hoehe_mm: (h / 4.0).round().clamp(4.0, 15.0),
            klartext: true,
            drehung: 0,
            merkmale: Default::default(),
        }),
        "qr" => {
            let g = (w.min(h) - 2.0 * rand).clamp(8.0, 25.0).round();
            Objekt::QrCode(QrObjekt::text(w - g - rand, rand, "https://example.org", g, Fehlerkorrektur::M))
        }
        _ => Objekt::Text(TextObjekt {
            x_mm: rand,
            y_mm: rand,
            inhalt: "Text".into(),
            groesse_pt: if h < 20.0 { 10.0 } else { 14.0 },
            ausrichtung: Ausrichtung::Links,
            ..TextObjekt::default()
        }),
    }
}

/// Wert eines Felds im Bearbeiten-Blatt um einen Schritt ändern (`r` = −1 oder +1)
fn wert_aendern(o: &mut Objekt, feld: &str, r: f32) {
    let schritt = |v: f32, s: f32| ((v + r * s) / s).round() * s;
    match (o, feld) {
        (o, "x") => {
            let (x, _) = o.position();
            o.verschieben(schritt(x, 0.5) - x, 0.0);
        }
        (o, "y") => {
            let (_, y) = o.position();
            o.verschieben(0.0, schritt(y, 0.5) - y);
        }
        (Objekt::Text(t), "breite") => {
            let b = t.feld_breite_mm.unwrap_or_else(|| zeichnen::umriss_ungedreht(&Objekt::Text(t.clone())).2);
            t.feld_breite_mm = Some(schritt(b, 1.0).clamp(2.0, 1000.0));
        }
        (Objekt::Text(t), "hoehe") => {
            let h = t.feld_hoehe_mm.unwrap_or_else(|| zeichnen::umriss_ungedreht(&Objekt::Text(t.clone())).3);
            t.feld_hoehe_mm = Some(schritt(h, 1.0).clamp(2.0, 1000.0));
        }
        (Objekt::Bild(b), "breite") => bearbeiten::bild_groesse_setzen(b, Some(schritt(b.breite_mm, 1.0).clamp(1.0, 1000.0)), None),
        (Objekt::Bild(b), "hoehe") => bearbeiten::bild_groesse_setzen(b, None, Some(schritt(b.hoehe_mm, 1.0).clamp(1.0, 1000.0))),
        (Objekt::Bild(b), "massstab") => {
            if let Some(m) = bearbeiten::massstab(b) {
                bearbeiten::massstab_setzen(b, schritt(m, 5.0).clamp(1.0, 2000.0));
            }
        }
        (Objekt::Bild(b), "seite") => {
            let n = zeichnen::bild_pdf_seiten(b).unwrap_or(1).max(1) as i64;
            let seite = (b.seite as i64 + r as i64).clamp(0, n - 1) as u32;
            bearbeiten::bild_seite_setzen(b, seite);
        }
        (o, feld) => {
            let v = match (&*o, feld) {
                (Objekt::Text(t), "groesse") => t.groesse_pt,
                (Objekt::Text(t), "min") => t.min_groesse_pt,
                (Objekt::Rahmen(x), "breite") => x.breite_mm,
                (Objekt::Rahmen(x), "hoehe") => x.hoehe_mm,
                (Objekt::Rahmen(x), "staerke") => x.staerke_mm,
                (Objekt::Flaeche(x), "breite") => x.breite_mm,
                (Objekt::Flaeche(x), "hoehe") => x.hoehe_mm,
                (Objekt::Flaeche(x), "grau") => x.grau_prozent,
                (Objekt::Barcode(x), "breite") => x.breite_mm,
                (Objekt::Barcode(x), "hoehe") => x.hoehe_mm,
                (Objekt::QrCode(x), "hoehe") => x.groesse_mm,
                _ => return,
            };
            let s = match feld {
                "staerke" => 0.1,
                "grau" => 10.0,
                _ => 1.0,
            };
            zahl_setzen(o, feld, Some(schritt(v, s)));
        }
    }
}

/// Eingetippten Wert übernehmen (`None` = Feld geleert); unpassende Werte werden begrenzt
/// oder verworfen. Liefert, ob sich etwas geändert hat.
fn zahl_setzen(o: &mut Objekt, feld: &str, v: Option<f32>) -> bool {
    // leer ist nur bei der Feldhöhe eines Texts erlaubt (= wächst mit dem Inhalt)
    if v.is_none() {
        if let (Objekt::Text(t), "hoehe") = (&mut *o, feld) {
            return t.feld_hoehe_mm.take().is_some();
        }
    }
    let Some(v) = v else { return false };
    let vorher = o.clone();
    match (&mut *o, feld) {
        (o, "x") => {
            let (x, _) = o.position();
            o.verschieben(v.clamp(-1000.0, 1000.0) - x, 0.0);
        }
        (o, "y") => {
            let (_, y) = o.position();
            o.verschieben(0.0, v.clamp(-1000.0, 1000.0) - y);
        }
        (Objekt::Text(t), "groesse") if v >= 2.0 => t.groesse_pt = v.min(300.0),
        (Objekt::Text(t), "min") if v >= 2.0 => t.min_groesse_pt = v.min(300.0),
        (Objekt::Text(t), "breite") if v > 0.0 && t.feld_breite_mm.is_some() => t.feld_breite_mm = Some(v.min(1000.0)),
        (Objekt::Text(t), "hoehe") if v > 0.0 && t.feld_breite_mm.is_some() => t.feld_hoehe_mm = Some(v.min(1000.0)),
        (Objekt::Rahmen(x), "breite") if v > 0.0 => x.breite_mm = v.min(1000.0),
        (Objekt::Rahmen(x), "hoehe") if v > 0.0 => x.hoehe_mm = v.min(1000.0),
        (Objekt::Rahmen(x), "staerke") if v > 0.0 => x.staerke_mm = v.clamp(0.1, 20.0),
        (Objekt::Flaeche(x), "breite") if v > 0.0 => x.breite_mm = v.min(1000.0),
        (Objekt::Flaeche(x), "hoehe") if v > 0.0 => x.hoehe_mm = v.min(1000.0),
        (Objekt::Flaeche(x), "grau") => x.grau_prozent = v.round().clamp(0.0, 100.0),
        (Objekt::Barcode(x), "breite") if v > 0.0 => x.breite_mm = v.clamp(5.0, 1000.0),
        (Objekt::Barcode(x), "hoehe") if v > 0.0 => x.hoehe_mm = v.clamp(2.0, 500.0),
        (Objekt::QrCode(x), "hoehe") if v > 0.0 => x.groesse_mm = v.clamp(5.0, 500.0),
        (Objekt::Bild(b), "breite") if v > 0.0 => bearbeiten::bild_groesse_setzen(b, Some(v.min(2000.0)), None),
        (Objekt::Bild(b), "hoehe") if v > 0.0 => bearbeiten::bild_groesse_setzen(b, None, Some(v.min(2000.0))),
        (Objekt::Bild(b), "massstab") => {
            bearbeiten::massstab_setzen(b, v);
        }
        _ => {}
    }
    *o != vorher
}

/// Text in fester Feldgröße: Feld um den gezeigten Text legen (wie am Rechner); aus: zurück
/// zum Ankerpunkt je nach Ausrichtung
fn kasten_umschalten(z: &mut Zustand, i: usize) {
    let Some(Objekt::Text(t)) = z.etikett.objekte.get_mut(i) else { return };
    if let Some(b) = t.feld_breite_mm.take() {
        t.x_mm += match t.ausrichtung {
            Ausrichtung::Links => 0.0,
            Ausrichtung::Mitte => b / 2.0,
            Ausrichtung::Rechts => b,
        };
        t.feld_hoehe_mm = None;
        return;
    }
    kasten_anlegen(z, i, false);
}

/// Text bekommt ein festes Feld aus seinem jetzigen Umriss (am gezeigten Etikett gemessen).
/// `grosszuegig`: bis kurz vor den rechten Etikettrand, damit Tabellenwerte Platz haben.
fn kasten_anlegen(z: &mut Zustand, i: usize, grosszuegig: bool) {
    let g = gezeigt(z);
    let breite_etikett = z.etikett.ansicht_mm().0;
    let Some(o) = g.objekte.get(i) else { return };
    let Some(Objekt::Text(t)) = z.etikett.objekte.get_mut(i) else { return };
    if t.feld_breite_mm.is_some() {
        return;
    }
    let (x, y, b, h) = zeichnen::umriss_ungedreht(o);
    let halb = |v: f32| (v * 2.0).ceil() / 2.0;
    let x = x.max(0.0);
    let mut breite = b.max(10.0);
    if grosszuegig {
        breite = breite.max(breite_etikett - x - 3.0);
    }
    t.x_mm = (x * 2.0).floor() / 2.0;
    t.y_mm = (y * 2.0).floor() / 2.0;
    t.feld_breite_mm = Some(halb(breite.min(breite_etikett - t.x_mm).max(5.0)));
    t.feld_hoehe_mm = Some(halb(h.max(3.0)));
}

/// Neues Objekt aufs Etikett (mit Raster eingerastet) und auswählen
fn hinzufuegen(z: &mut Zustand, mut o: Objekt) {
    if let Some(r) = raster_weite(z) {
        bearbeiten::an_raster_legen(&z.etikett, &mut o, r);
    }
    z.etikett.objekte.push(o);
    z.auswahl = Some(z.etikett.objekte.len() - 1);
}

/// Aktionen aus dem Aktionen-Blatt, der Objektliste und dem Etikett-Menü mit den Kennwörtern
/// der Desktop-Fassung. Liefert die Meldung (leer: keine); `merken` ist schon geschehen.
fn aktion_ausfuehren(ui: &Handyfenster, z: &mut Zustand, aktion: &str) -> String {
    let anzahl = z.etikett.objekte.len();
    let gewaehlt = z.auswahl.filter(|&i| i < anzahl);
    match (aktion, gewaehlt) {
        ("raster_alle", _) => {
            let r = raster_weite(z).unwrap_or(z.einstellungen.raster_mm.max(0.5));
            let k = bearbeiten::kurz(r);
            match bearbeiten::alle_ans_raster(&mut z.etikett, r) {
                0 => format!("Alle Objekte liegen schon auf dem {k} mm-Raster"),
                1 => format!("1 Objekt ans {k} mm-Raster gerückt"),
                n => format!("{n} Objekte ans {k} mm-Raster gerückt"),
            }
        }
        ("leeren", _) => {
            // alle Objekte weg, Format und Einstellungen bleiben; der Rückgängig-Schritt ist gemerkt
            z.etikett.objekte.clear();
            z.auswahl = None;
            ui.set_blatt(0);
            match anzahl {
                0 => "Das Etikett ist schon leer".into(),
                1 => "Etikett geleert: 1 Objekt entfernt. „Rückgängig“ holt es zurück.".into(),
                n => format!("Etikett geleert: {n} Objekte entfernt. „Rückgängig“ holt sie zurück."),
            }
        }
        ("einfuegen", _) => {
            let Some(mut o) = z.ablage.clone() else { return String::new() };
            // mehrfach einfügen: jedes Mal ein Stück versetzt
            let v = versatz(z);
            o.verschieben(v, v);
            z.ablage = Some(o.clone());
            hinzufuegen(z, o);
            "Eingefügt".into()
        }
        (_, None) => String::new(),
        ("tabelle", Some(_)) => seriendruck::als_spalte(z),
        ("kopieren", Some(i)) => {
            z.ablage = Some(z.etikett.objekte[i].clone());
            format!("{} kopiert", z.etikett.objekte[i].name())
        }
        ("ausschneiden", Some(i)) => {
            let o = z.etikett.objekte.remove(i);
            let t = format!("{} ausgeschnitten", o.name());
            z.ablage = Some(o);
            z.auswahl = None;
            ui.set_blatt(0);
            t
        }
        ("duplizieren", Some(i)) => {
            let mut o = z.etikett.objekte[i].clone();
            let v = versatz(z);
            o.verschieben(v, v);
            if let Some(r) = raster_weite(z) {
                bearbeiten::an_raster_legen(&z.etikett, &mut o, r);
            }
            z.etikett.objekte.insert(i + 1, o);
            z.auswahl = Some(i + 1);
            "Dupliziert".into()
        }
        ("ausblenden", Some(i)) => {
            let m = z.etikett.objekte[i].merkmale_mut();
            m.ausgeblendet = !m.ausgeblendet;
            let aus = m.ausgeblendet;
            let name = bearbeiten::listenname(&z.etikett.objekte[i]);
            if aus { format!("{name} ausgeblendet – wird weder angezeigt noch gedruckt") } else { format!("{name} wieder eingeblendet") }
        }
        ("sperren", Some(i)) => {
            let m = z.etikett.objekte[i].merkmale_mut();
            m.gesperrt = !m.gesperrt;
            let zu = m.gesperrt;
            let name = bearbeiten::listenname(&z.etikett.objekte[i]);
            if zu {
                format!("{name} gesperrt – auf der Fläche nicht mehr verschiebbar, in der Objektliste weiter wählbar")
            } else {
                format!("{name} entsperrt")
            }
        }
        ("vorn" | "ganz_vorn" | "hinten" | "ganz_hinten", Some(i)) => {
            z.auswahl = Some(bearbeiten::anordnen(&mut z.etikett, i, aktion));
            match aktion {
                "vorn" => "Eine Ebene nach vorn",
                "ganz_vorn" => "Liegt jetzt ganz vorn",
                "hinten" => "Eine Ebene nach hinten",
                _ => "Liegt jetzt ganz hinten",
            }
            .into()
        }
        (a, Some(i)) if a.starts_with("mitte_") || a.starts_with("rand_") => {
            bearbeiten::ausrichten(&mut z.etikett, i, a);
            String::new()
        }
        ("drehen_rechts" | "drehen_links", Some(i)) => bearbeiten::drehen_um_mitte(&mut z.etikett, i, aktion == "drehen_rechts"),
        ("einpassen" | "originalgroesse", Some(i)) => {
            let ansicht = z.etikett.ansicht_mm();
            let Objekt::Bild(b) = &mut z.etikett.objekte[i] else { return String::new() };
            if aktion == "einpassen" {
                bearbeiten::bild_einpassen(b, ansicht);
                "Aufs Etikett eingepasst".into()
            } else {
                match zeichnen::bild_originalgroesse(b) {
                    Some((ob, oh)) => {
                        (b.breite_mm, b.hoehe_mm) = (ob, oh);
                        format!(
                            "Originalgröße {} × {} mm – nur der Teil auf dem Etikett wird gedruckt",
                            bearbeiten::kurz(ob),
                            bearbeiten::kurz(oh)
                        )
                    }
                    None => String::new(),
                }
            }
        }
        _ => String::new(),
    }
}

// ---------------------------------------------------------------- Info-Seite

/// Farben der Abzeichen wie bei shields.io (und in der Desktop-Fassung)
const SHIELD_ORANGE: slint::Color = slint::Color::from_rgb_u8(0xfe, 0x7d, 0x37);
const SHIELD_BLAU: slint::Color = slint::Color::from_rgb_u8(0x00, 0x7e, 0xc6);
const SHIELD_GRUEN: slint::Color = slint::Color::from_rgb_u8(0x97, 0xca, 0x00);
const SHIELD_GRAU: slint::Color = slint::Color::from_rgb_u8(0x9f, 0x9f, 0x9f);

fn abzeichen(links: &str, rechts: &str, farbe: slint::Color) -> Abzeichen {
    // shields.io schreibt auf hellen Werten dunkel (Grün), sonst weiß
    let schrift = if farbe == SHIELD_GRUEN {
        slint::Color::from_rgb_u8(0x33, 0x33, 0x33)
    } else {
        slint::Color::from_rgb_u8(0xff, 0xff, 0xff)
    };
    Abzeichen { links: links.into(), rechts: rechts.into(), farbe, schrift }
}

/// Versionsabzeichen: „v“ vor Zahlen; orange solange 0.x oder Vorabfassung (alpha, beta …), sonst blau
fn versions_abzeichen(version: &str) -> Abzeichen {
    let vorab = version.starts_with("0.")
        || ["alpha", "beta", "rc", "dev", "pre"].iter().any(|w| version.contains(w));
    let text = if version.starts_with(|c: char| c.is_ascii_digit()) { format!("v{version}") } else { version.to_string() };
    abzeichen("Version", &text, if vorab { SHIELD_ORANGE } else { SHIELD_BLAU })
}

/// Lizenzabzeichen: frei (grün), Copyleft (orange), sonstige (grau)
fn lizenz_abzeichen(lizenz: &str) -> Abzeichen {
    let farbe = if lizenz.contains("GPL") || lizenz.contains("BY-SA") {
        SHIELD_ORANGE
    } else if ["MIT", "Apache", "BSD", "Unlicense", "Bitstream", "CC0", "Unicode", "gemeinfrei"].iter().any(|w| lizenz.contains(w)) {
        SHIELD_GRUEN
    } else {
        SHIELD_GRAU
    };
    abzeichen("Lizenz", lizenz, farbe)
}

fn info_eintrag(name: &str, beschreibung: &str, lizenz: &str, version: &str, url: &str) -> InfoEintrag {
    let mut liste = vec![lizenz_abzeichen(lizenz)];
    if !version.is_empty() {
        liste.push(versions_abzeichen(version));
    }
    InfoEintrag {
        name: name.into(),
        beschreibung: beschreibung.into(),
        abzeichen: ModelRc::new(VecModel::from(liste)),
        url: url.into(),
    }
}

/// Inhalt der Info-Seite: Abzeichen der App, Drucker, übernommener Code, Bibliotheken der Handy-Fassung
fn info_setzen(ui: &Handyfenster) {
    let mut kopf = vec![versions_abzeichen(env!("CARGO_PKG_VERSION"))];
    let stand = env!("NEEDALABEL_BUILD");
    let bau = match (stand.is_empty(), cfg!(debug_assertions)) {
        (false, false) => stand.to_string(),
        (false, true) => format!("{stand} · debug"),
        (true, true) => "debug".to_string(),
        (true, false) => String::new(),
    };
    if !bau.is_empty() {
        kopf.push(abzeichen("Build", &bau, SHIELD_GRAU));
    }
    ui.set_info_abzeichen(ModelRc::new(VecModel::from(kopf)));

    // Am Handy gibt es nur Bluetooth (kein CUPS, USB oder Netzwerk)
    let drucker: Vec<InfoEintrag> = Modell::ALLE
        .iter()
        .map(|&m| InfoEintrag {
            name: m.name().into(),
            beschreibung: if m.bluetooth_le() { "Bluetooth LE" } else { "Bluetooth" }.into(),
            abzeichen: ModelRc::default(),
            url: SharedString::new(),
        })
        .collect();
    ui.set_info_drucker(ModelRc::new(VecModel::from(drucker)));

    // needalabel selbst: freie Software unter der AGPL (LICENSE), Quellcode auf GitHub
    let lizenz = vec![
        info_eintrag(
            "needalabel",
            "Freie Software: nutzen, weitergeben und ändern nach der GNU Affero General Public License 3.0 oder neuer. Ohne jede Gewährleistung.",
            "AGPL-3.0-or-later",
            "",
            "https://www.gnu.org/licenses/agpl-3.0.html",
        ),
        InfoEintrag {
            name: "Quellcode".into(),
            beschreibung: "github.com/Beast-Panik/needalabel · fremder Code und Symbole: THIRD_PARTY_NOTICES.md".into(),
            abzeichen: ModelRc::default(),
            url: "https://github.com/Beast-Panik/needalabel".into(),
        },
    ];
    ui.set_info_lizenz(ModelRc::new(VecModel::from(lizenz)));

    // übernommener Code und Daten (siehe THIRD_PARTY_NOTICES.md)
    let quellen = vec![
        info_eintrag("niimbluelib", "NIIMBOT-Protokoll und Bluetooth-Dienst des B1", "MIT", "", "https://github.com/MultiMote/niimbluelib"),
        info_eintrag("niimdesk", "QR-Inhaltstypen, Druckablauf beim NIIMBOT", "MIT", "", ""),
        info_eintrag("ptdesk", "P-touch-Protokoll des Brother PT-P300BT", "MIT", "", ""),
        info_eintrag("DejaVu Sans", "Schrift auf den Etiketten", "Bitstream Vera", "", "https://dejavu-fonts.github.io"),
        info_eintrag("Material Symbols", "Symbole „Allgemein“ (Google)", "Apache-2.0", "", "https://github.com/google/material-design-icons"),
        info_eintrag("Material Design Icons", "Symbole „Dinge“ (Pictogrammers)", "Apache-2.0", "", "https://pictogrammers.com"),
        info_eintrag("Health Icons", "Symbole „Medizin“ (Resolve to Save Lives)", "CC0-1.0", "", "https://healthicons.org"),
        info_eintrag("OpenMoji", "Symbole „Emoji“ – All emojis designed by OpenMoji, the open-source emoji and icon project", "CC BY-SA 4.0", "", "https://openmoji.org"),
        info_eintrag("Unicode CLDR", "Deutsche Namen der Emoji", "Unicode-3.0", "", "https://cldr.unicode.org"),
        info_eintrag("Erudus Icons", "Allergen-Symbole", "MIT", "", "https://github.com/Erudus/erudus-icons"),
        info_eintrag("Wikimedia Commons", "GHS-Gefahrenpiktogramme, AIGA-Piktogramme, WEEE-Zeichen", "gemeinfrei", "", "https://commons.wikimedia.org"),
    ];
    ui.set_info_quellen(ModelRc::new(VecModel::from(quellen)));

    // nur, was in der Handy-Fassung steckt (kein btleplug, rfd, ureq, keine Tabellen)
    let bibliotheken = vec![
        info_eintrag("Slint", "Oberfläche", "GPL-3.0-only", env!("NL_V_SLINT"), "https://slint.dev"),
        info_eintrag("jni", "Brücke zu Android (Bluetooth, Links)", "MIT OR Apache-2.0", env!("NL_V_JNI"), "https://github.com/jni-rs/jni-rs"),
        info_eintrag("image", "Bilder einlesen", "MIT OR Apache-2.0", env!("NL_V_IMAGE"), "https://github.com/image-rs/image"),
        info_eintrag("hayro", "PDF-Seiten als Bild", "Apache-2.0 OR MIT", env!("NL_V_HAYRO"), "https://github.com/LaurenzV/hayro"),
        info_eintrag("resvg", "SVG-Grafiken und Symbole zeichnen", "Apache-2.0 OR MIT", env!("NL_V_RESVG"), "https://github.com/linebender/resvg"),
        info_eintrag("flate2", "Symbolbibliothek entpacken", "MIT OR Apache-2.0", env!("NL_V_FLATE2"), "https://github.com/rust-lang/flate2-rs"),
        info_eintrag("ab_glyph", "Schrift rastern", "Apache-2.0", env!("NL_V_AB_GLYPH"), "https://github.com/alexheretic/ab-glyph"),
        info_eintrag("qrcode", "QR-Codes", "MIT OR Apache-2.0", env!("NL_V_QRCODE"), "https://github.com/kennytm/qrcode-rust"),
        info_eintrag("barcoders", "Strichcodes", "MIT OR Apache-2.0", env!("NL_V_BARCODERS"), "https://github.com/buntine/barcoders"),
        info_eintrag("lzokay-native", "LZO-Kompression (Clabel S1)", "MIT", env!("NL_V_LZOKAY_NATIVE"), "https://github.com/arma-tools/lzokay-native-rs"),
    ];
    ui.set_info_bibliotheken(ModelRc::new(VecModel::from(bibliotheken)));
}

/// Bildschirmfoto für den Selbsttest
fn bildschirmfoto(ui: &Handyfenster, pfad: &str) -> Result<(), String> {
    let bild = ui.window().take_snapshot().map_err(|e| e.to_string())?;
    let mut ppm = format!("P6\n{} {}\n255\n", bild.width(), bild.height()).into_bytes();
    for p in bild.as_slice() {
        ppm.extend([p.r, p.g, p.b]);
    }
    std::fs::write(pfad, ppm).map_err(|e| e.to_string())
}

fn umgebung<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok())
}

/// Startet die Oberfläche und läuft, bis sie geschlossen wird.
///
/// Selbsttest auf dem Rechner (schreibt nichts, verbindet nichts):
/// `NEEDALABEL_FOTO=bild.ppm [NEEDALABEL_SEITE=0|1|2 (2 = Info)] [NEEDALABEL_BLATT=0..8]
/// [NEEDALABEL_DRUCKER=0..3] [NEEDALABEL_ETIKETT=datei.json] [NEEDALABEL_AUSWAHL=Index]
/// [NEEDALABEL_GERAETE="Name=Adresse;…"] [NEEDALABEL_STATUS=Text] [NEEDALABEL_HOEHE=Pixel]
/// [NEEDALABEL_ZIEHEN=dx,dy[,faktor] (mit NEEDALABEL_AUSWAHL: mitten im Zug)]
/// [NEEDALABEL_WAEHLEN=bild|bild_etikett|oeffnen|tabelle NEEDALABEL_DATEI=pfad [NEEDALABEL_ZEILE=n]]
/// [Blatt 8: NEEDALABEL_SUCHE=Text NEEDALABEL_BEREICH=0..4 NEEDALABEL_UMRISS=1]
/// [NEEDALABEL_SYMBOL=Kennung (Symbol einfügen)]
/// cargo run -p needalabel-handy`
pub fn starten() -> Result<(), slint::PlatformError> {
    let foto = std::env::var("NEEDALABEL_FOTO").ok();
    let ui = Handyfenster::new()?;
    zeit::bilder_messen(ui.window());
    let erster_start = !einstellungen_pfad().exists();
    let mut einstellungen = Einstellungen::laden(&einstellungen_pfad());
    if foto.is_some() {
        einstellungen = Einstellungen::default();
        if let Some(m) = umgebung::<usize>("NEEDALABEL_DRUCKER") {
            einstellungen.drucker_waehlen(Modell::ALLE[m.min(3)]);
        }
    }
    zeichnen::dpi_setzen(einstellungen.profil.dpi as f32);

    let w = ui.as_weak();
    let dienst = plattform::dienst_starten(move |m| {
        let _ = w.upgrade_in_event_loop(move |ui| meldung(&ui, m));
    });
    let z = Rc::new(RefCell::new(Zustand {
        etikett: Etikett::leer(50.0, 30.0, 2.0),
        datei: None,
        auswahl: None,
        zug: None,
        griff: None,
        verlauf: Vec::new(),
        einstellungen,
        dienst,
        geraete: Vec::new(),
        verbunden: false,
        zustand_text: "nicht verbunden".into(),
        zustand_stufe: Stufe::Getrennt,
        schreiben: foto.is_none(),
        dateien: Vec::new(),
        kacheln: HashMap::new(),
        vorbereitet: None,
        qr_maske: RefCell::new(None),
        ablage: None,
        dateiauftrag: None,
        vorlagen: Vec::new(),
        serie: None,
        vorschau_zeile: None,
        abbruch: Arc::new(AtomicBool::new(false)),
        letzte_vorlage: None,
        druckerdaten: None,
        rolle_gesehen: None,
        cloud_gefragt: HashSet::new(),
        cloud_laeuft: None,
    }));
    let qr_typen: Vec<SharedString> = qrdaten::TYPEN.iter().map(|t| t.titel.into()).collect();
    ui.set_qr_typen(ModelRc::new(VecModel::from(qr_typen)));
    ZUSTAND.with(|s| *s.borrow_mut() = Some(z.clone()));
    {
        let mut zz = z.borrow_mut();
        zz.etikett = leeres_etikett(&zz);
        zz.vorlagen = vorlagen_laden();
        etiketten_setzen(&ui, &mut zz);
        alles_setzen(&ui, &zz);
    }

    // ---- Startseite
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_neu(move || {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let e = leeres_etikett(&z);
        oeffnen(&ui, &mut z, e, None);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_etikett_oeffnen(move |i| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let Some(p) = z.dateien.get(i as usize).cloned() else { return };
        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| Etikett::aus_json(&t).map_err(|e| e.to_string())) {
            Ok(e) => oeffnen(&ui, &mut z, e, Some(p)),
            Err(e) => melden(&ui, format!("Ließ sich nicht öffnen: {e}")),
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_etikett_loeschen(move |i| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let Some(p) = z.dateien.get(i as usize).cloned() else { return };
        if z.schreiben {
            let _ = std::fs::remove_file(&p);
        }
        etiketten_setzen(&ui, &mut z);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_zurueck(move || {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        etikett_speichern(&mut z);
        etiketten_setzen(&ui, &mut z);
        ui.set_blatt(0);
        ui.set_seite(0);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_rueckgaengig(move || {
        let ui = w.unwrap();
        {
            let mut z = zc.borrow_mut();
            let Some(e) = z.verlauf.pop() else { return };
            z.etikett = e;
            if z.auswahl.is_some_and(|i| i >= z.etikett.objekte.len()) {
                z.auswahl = None;
            }
        }
        nach_aenderung(&ui, &zc);
        drucker_setzen(&ui, &zc.borrow());
    });

    // ---- Ziehen und Auswählen
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_zug_start(move |x, y| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let g = gezeigt(&z);
        // Das gewählte Objekt bleibt greifbar, auch wenn ein anderes darüber liegt
        let behalten = z.auswahl.filter(|&i| {
            g.objekte.get(i).is_some_and(|o| {
                let (ox, oy, ob, oh) = zeichnen::umriss(o);
                !o.gesperrt() && !o.ausgeblendet() && x >= ox - 1.5 && x <= ox + ob + 1.5 && y >= oy - 1.5 && y <= oy + oh + 1.5
            })
        });
        z.auswahl = behalten.or_else(|| zeichnen::objekt_an(&g, x, y));
        z.zug = z.auswahl.and_then(|i| {
            let o = z.etikett.objekte.get(i)?;
            let (ux, uy, _, _) = zeichnen::umriss(g.objekte.get(i)?);
            let (px, py) = o.position();
            Some(Zug {
                index: i,
                start_mm: (x, y),
                start_pos: (px, py),
                versatz: (ux - px, uy - py),
                bewegt: false,
                vorher: z.etikett.clone(),
            })
        });
        // Antippen zeichnet nichts neu, es zeigt nur die Auswahl
        auswahl_setzen(&ui, &z, &g);
        liste_setzen(&ui, &z);
        vorbereiten_planen(&ui);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_zug(move |x, y| {
        let _t = zeit::Messung::neu("Zugschritt");
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let Some(zug) = z.zug.as_mut() else { return };
        let (dx, dy) = (x - zug.start_mm.0, y - zug.start_mm.1);
        if !zug.bewegt && dx.hypot(dy) < 1.0 {
            return;
        }
        let erster = !zug.bewegt;
        zug.bewegt = true;
        let (sx, sy) = zug.start_pos;
        let (vx, vy) = zug.versatz;
        let i = zug.index;
        if erster {
            schweben(&ui, &z, i);
        }
        // mit Raster rastet die linke obere Umrissecke ein, sonst die Position auf 0,5 mm
        let ziel = match raster_weite(&z) {
            Some(r) => (bearbeiten::am_raster(sx + dx + vx, r) - vx, bearbeiten::am_raster(sy + dy + vy, r) - vy),
            None => (bearbeiten::am_raster(sx + dx, 0.5), bearbeiten::am_raster(sy + dy, 0.5)),
        };
        if let Some(o) = z.etikett.objekte.get_mut(i) {
            let (ax, ay) = o.position();
            o.verschieben(ziel.0 - ax, ziel.1 - ay);
        }
        // nur das Objektbild verschieben; neu gezeichnet wird beim Loslassen
        ui.set_auswahl_x(ziel.0 + vx);
        ui.set_auswahl_y(ziel.1 + vy);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_zug_ende(move || {
        let ui = w.unwrap();
        let bewegt = {
            let mut z = zc.borrow_mut();
            match z.zug.take() {
                Some(zug) if zug.bewegt => {
                    z.verlauf.push(zug.vorher);
                    if z.verlauf.len() > VERLAUF {
                        z.verlauf.remove(0);
                    }
                    true
                }
                _ => false,
            }
        };
        if bewegt {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_doppeltipp(move |x, y| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let g = gezeigt(&z);
        if let Some(i) = zeichnen::objekt_an(&g, x, y) {
            z.auswahl = Some(i);
            merken(&mut z);
            vorschau_setzen(&ui, &z);
            *z.qr_maske.borrow_mut() = None;
            felder_setzen(&ui, &z);
            ui.set_blatt(2);
        }
    });

    // ---- Objekte
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_einfuegen(move |art| {
        let ui = w.unwrap();
        {
            let mut z = zc.borrow_mut();
            merken(&mut z);
            let o = neues_objekt(&art, &z.etikett);
            hinzufuegen(&mut z, o);
        }
        nach_aenderung(&ui, &zc);
        // Text gleich eintippen
        if art == "text" {
            ui.set_blatt(2);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_bearbeiten(move || {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        if z.auswahl.is_some() {
            merken(&mut z);
            *z.qr_maske.borrow_mut() = None;
            felder_setzen(&ui, &z);
            ui.set_blatt(2);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_aktionen_oeffnen(move || {
        let ui = w.unwrap();
        let z = zc.borrow();
        if z.auswahl.is_some() {
            felder_setzen(&ui, &z);
            ui.set_blatt(6);
        }
    });
    let w = ui.as_weak();
    ui.on_objekte_oeffnen(move || w.unwrap().set_blatt(4));
    let w = ui.as_weak();
    ui.on_menue_oeffnen(move || w.unwrap().set_blatt(5));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_aktion(move |aktion| {
        let ui = w.unwrap();
        let meldung = {
            let mut z = zc.borrow_mut();
            merken(&mut z);
            let vorher = z.etikett.clone();
            let t = aktion_ausfuehren(&ui, &mut z, &aktion);
            // nichts geändert (z. B. Kopieren): keinen leeren Rückgängig-Schritt behalten
            if z.etikett == vorher {
                z.verlauf.pop();
            }
            t
        };
        nach_aenderung(&ui, &zc);
        if !meldung.is_empty() {
            melden(&ui, meldung);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_objekt_waehlen(move |i| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        z.auswahl = Some(i.max(0) as usize).filter(|&i| i < z.etikett.objekte.len());
        *z.qr_maske.borrow_mut() = None;
        vorschau_setzen(&ui, &z);
        felder_setzen(&ui, &z);
        ui.set_blatt(0);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_objekt_schalten(move |i, was| {
        let ui = w.unwrap();
        let meldung = {
            let mut z = zc.borrow_mut();
            let i = i.max(0) as usize;
            if i >= z.etikett.objekte.len() {
                return;
            }
            merken(&mut z);
            let bisher = z.auswahl;
            z.auswahl = Some(i);
            let t = aktion_ausfuehren(&ui, &mut z, &was);
            z.auswahl = bisher;
            t
        };
        nach_aenderung(&ui, &zc);
        melden(&ui, meldung);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_objekt_schieben(move |i, richtung| {
        let ui = w.unwrap();
        {
            let mut z = zc.borrow_mut();
            let i = i.max(0) as usize;
            if i >= z.etikett.objekte.len() {
                return;
            }
            merken(&mut z);
            let neu = bearbeiten::anordnen(&mut z.etikett, i, if richtung > 0 { "vorn" } else { "hinten" });
            // die Auswahl bleibt beim selben Objekt
            z.auswahl = z.auswahl.map(|a| if a == i { neu } else if a == neu { i } else { a });
        }
        nach_aenderung(&ui, &zc);
    });

    // ---- Anfasser
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_griff_start(move |nr, x, y| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let g = gezeigt(&z);
        let Some(i) = z.auswahl.filter(|&i| i < z.etikett.objekte.len()) else { return };
        let (Some(o), Some(sichtbar)) = (z.etikett.objekte.get(i).cloned(), g.objekte.get(i)) else { return };
        if o.gesperrt() {
            return;
        }
        let (o, rahmen) = zug_ausgang(o, sichtbar);
        z.zug = None;
        z.griff = Some(Griff { index: i, zug: Griffzug { nr, start: (x, y), rahmen, objekt: o }, bewegt: false, vorher: z.etikett.clone() });
        let _ = ui;
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_griff_zug(move |x, y| {
        let _t = zeit::Messung::neu("Anfasserschritt");
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let r = raster_weite(&z).unwrap_or(0.0);
        let Some(griff) = z.griff.as_ref() else { return };
        if !griff.bewegt && (x - griff.zug.start.0).hypot(y - griff.zug.start.1) < 0.5 {
            return;
        }
        // Bilder mit „Seitenverhältnis behalten“ verzerren nie, ohne diese Wahl ganz frei; bei den
        // übrigen Objekten behalten die Ecken das Seitenverhältnis, Kanten ändern nur ihre Richtung
        let frei = match &griff.zug.objekt {
            Objekt::Bild(b) => !b.seitenverhaeltnis,
            _ => griff.zug.nr % 2 == 1,
        };
        let neu = bearbeiten::groesse_aendern(&z.etikett, &griff.zug, x, y, r, frei);
        let (i, erster) = (griff.index, !griff.bewegt);
        if erster {
            zug_beginnen(&ui, &mut z, i);
        }
        if let Some(griff) = z.griff.as_mut() {
            griff.bewegt = true;
        }
        let rahmen = sichtbarer_umriss(&z, &neu);
        if let Some(o) = z.etikett.objekte.get_mut(i) {
            *o = neu;
        }
        // nur das Objektbild strecken; neu gezeichnet wird beim Loslassen
        rahmen_setzen(&ui, rahmen);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_griff_ende(move || griff_beenden(&w.unwrap(), &zc));

    // ---- Zwei Finger: Größe des gewählten Objekts (sonst des Objekts unter den Fingern) ändern
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_geste_start(move |x, y| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        z.zug = None;
        let g = gezeigt(&z);
        let Some(i) = z.auswahl.filter(|&i| i < g.objekte.len()).or_else(|| zeichnen::objekt_an(&g, x, y)) else { return };
        let (Some(o), Some(sichtbar)) = (z.etikett.objekte.get(i).cloned(), g.objekte.get(i)) else { return };
        z.auswahl = Some(i);
        auswahl_setzen(&ui, &z, &g);
        liste_setzen(&ui, &z);
        if o.gesperrt() {
            return;
        }
        // wie ein Zug am Anfasser unten rechts, das Seitenverhältnis bleibt
        let (o, rahmen) = zug_ausgang(o, sichtbar);
        let ecke = (rahmen.0 + rahmen.2, rahmen.1 + rahmen.3);
        z.griff = Some(Griff { index: i, zug: Griffzug { nr: 4, start: ecke, rahmen, objekt: o }, bewegt: false, vorher: z.etikett.clone() });
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_geste(move |faktor| {
        let _t = zeit::Messung::neu("Gestenschritt");
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let Some(griff) = z.griff.as_ref() else { return };
        if !griff.bewegt && (faktor - 1.0).abs() < 0.02 {
            return;
        }
        let (rx, ry, rb, rh) = griff.zug.rahmen;
        let f = faktor.clamp(0.05, 20.0);
        let mut neu = bearbeiten::groesse_aendern(&z.etikett, &griff.zug, rx + rb * f, ry + rh * f, 0.0, false);
        let (i, erster) = (griff.index, !griff.bewegt);
        if erster {
            zug_beginnen(&ui, &mut z, i);
        }
        if let Some(griff) = z.griff.as_mut() {
            griff.bewegt = true;
        }
        // um die Mitte des Objekts wachsen bzw. schrumpfen
        let (nx, ny, nb, nh) = sichtbarer_umriss(&z, &neu);
        let (mx, my) = (rx + rb / 2.0 - nb / 2.0, ry + rh / 2.0 - nh / 2.0);
        neu.verschieben(mx - nx, my - ny);
        if let Some(o) = z.etikett.objekte.get_mut(i) {
            *o = neu;
        }
        rahmen_setzen(&ui, (mx, my, nb, nh));
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_geste_ende(move || griff_beenden(&w.unwrap(), &zc));

    // ---- Raster
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_raster_umschalten(move || {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        z.einstellungen.raster_an = !z.einstellungen.raster_an;
        einstellungen_speichern(&z);
        raster_setzen(&ui, &z);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_raster_weite(move |i| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        if let Some(&r) = bearbeiten::RASTER.get(i.max(0) as usize) {
            z.einstellungen.raster_mm = r;
            z.einstellungen.raster_an = true;
            einstellungen_speichern(&z);
            raster_setzen(&ui, &z);
        }
    });

    // ---- Dateien (Bild oder PDF)
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_datei_waehlen(move |was| {
        let ui = w.unwrap();
        datei::waehlen(&ui, &zc, &was);
    });

    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_drehen(move || {
        let ui = w.unwrap();
        {
            let mut z = zc.borrow_mut();
            let Some(i) = z.auswahl.filter(|&i| i < z.etikett.objekte.len()) else { return };
            merken(&mut z);
            let t = bearbeiten::drehen_um_mitte(&mut z.etikett, i, true);
            melden(&ui, t);
        }
        nach_aenderung(&ui, &zc);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_duplizieren(move || {
        let ui = w.unwrap();
        {
            let mut z = zc.borrow_mut();
            if z.auswahl.is_none() {
                return;
            }
            merken(&mut z);
            aktion_ausfuehren(&ui, &mut z, "duplizieren");
        }
        nach_aenderung(&ui, &zc);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_loeschen(move || {
        let ui = w.unwrap();
        {
            let mut z = zc.borrow_mut();
            let Some(i) = z.auswahl.filter(|&i| i < z.etikett.objekte.len()) else { return };
            merken(&mut z);
            z.etikett.objekte.remove(i);
            z.auswahl = None;
        }
        ui.set_blatt(0);
        nach_aenderung(&ui, &zc);
    });

    // ---- Bearbeiten-Blatt
    let aendern = |zc: &Rc<RefCell<Zustand>>, f: &mut dyn FnMut(&mut Objekt)| {
        let mut z = zc.borrow_mut();
        let Some(i) = z.auswahl else { return false };
        match z.etikett.objekte.get_mut(i) {
            Some(o) => {
                f(o);
                true
            }
            None => false,
        }
    };
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_text_geaendert(move |t| {
        let ui = w.unwrap();
        if aendern(&zc, &mut |o| {
            if let Objekt::Text(x) = o {
                x.inhalt = t.to_string();
            }
        }) {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_inhalt_geaendert(move |t| {
        let ui = w.unwrap();
        if aendern(&zc, &mut |o| {
            if let Objekt::Barcode(x) = o {
                x.inhalt = t.to_string();
            }
        }) {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_wert_aendern(move |feld, r| {
        let ui = w.unwrap();
        if aendern(&zc, &mut |o| wert_aendern(o, &feld, r as f32)) {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_schalter(move |was| {
        let ui = w.unwrap();
        if was == "kasten" {
            {
                let mut z = zc.borrow_mut();
                let Some(i) = z.auswahl else { return };
                kasten_umschalten(&mut z, i);
            }
            return nach_aenderung(&ui, &zc);
        }
        if aendern(&zc, &mut |o| match (o, was.as_str()) {
            (Objekt::Text(x), "fett") => x.fett = !x.fett,
            (Objekt::Barcode(x), "klartext") => x.klartext = !x.klartext,
            (Objekt::Bild(b), "strich") => b.darstellung = Bilddarstellung::Strich,
            (Objekt::Bild(b), "graustufen") => b.darstellung = Bilddarstellung::Graustufen,
            (Objekt::Bild(b), "seitenverhaeltnis") => {
                let an = !b.seitenverhaeltnis;
                bearbeiten::bild_seitenverhaeltnis_setzen(b, an);
            }
            _ => {}
        }) {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_anpassen_setzen(move |a| {
        let ui = w.unwrap();
        if aendern(&zc, &mut |o| {
            if let Objekt::Text(t) = o {
                t.anpassen = Anpassung::aus_index(a.max(0) as usize);
            }
        }) {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_zahl_gesetzt(move |feld, text| {
        let ui = w.unwrap();
        let v = zahl(&text);
        if text.trim().is_empty() || v.is_some() {
            let mut geaendert = false;
            aendern(&zc, &mut |o| geaendert = zahl_setzen(o, &feld, v));
            if geaendert {
                nach_aenderung(&ui, &zc);
            }
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_name_geaendert(move |name| {
        let ui = w.unwrap();
        if aendern(&zc, &mut |o| o.merkmale_mut().name = name.trim().to_string()) {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_ausrichtung_setzen(move |a| {
        let ui = w.unwrap();
        if aendern(&zc, &mut |o| {
            if let Objekt::Text(x) = o {
                x.ausrichtung = match a {
                    1 => Ausrichtung::Mitte,
                    2 => Ausrichtung::Rechts,
                    _ => Ausrichtung::Links,
                };
            }
        }) {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_codeart_setzen(move |c| {
        let ui = w.unwrap();
        if aendern(&zc, &mut |o| {
            if let Objekt::Barcode(x) = o {
                x.code = Codeart::aus_index(c as usize);
            }
        }) {
            nach_aenderung(&ui, &zc);
        }
    });

    // ---- QR-Code: Inhaltstyp, Felder, Fehlerkorrektur
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_qr_typ_gewaehlt(move |i| {
        let ui = w.unwrap();
        let t = &qrdaten::TYPEN[(i.max(0) as usize).min(qrdaten::TYPEN.len() - 1)];
        if aendern(&zc, &mut |o| {
            let Objekt::QrCode(q) = o else { return };
            if t.schluessel == q.typ {
                return;
            }
            // freier Text bleibt erhalten, wenn man wieder auf „Text“ geht
            if q.typ == "text" {
                q.felder.entry("text".into()).or_insert_with(|| q.inhalt.clone());
            }
            q.typ = t.schluessel.into();
            if let Some(fk) = t.fehlerkorrektur {
                q.fehlerkorrektur = fk;
            }
            q.inhalt = qrdaten::inhalt_von(q).unwrap_or_default();
        }) {
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_qr_feld_geaendert(move |i, wert, roh| {
        let ui = w.unwrap();
        let mut stand = None;
        if aendern(&zc, &mut |o| {
            let Objekt::QrCode(q) = o else { return };
            let t = qrdaten::typ(&q.typ).unwrap_or(&qrdaten::TYPEN[0]);
            let Some(feld) = t.felder.get(i.max(0) as usize) else { return };
            let wert = match feld.art {
                _ if roh => wert.to_string(),
                Feldart::Auswahl(liste) => {
                    let n: usize = wert.parse().unwrap_or(0);
                    liste.get(n).map(|(_, w)| w.to_string()).unwrap_or_default()
                }
                _ => wert.to_string(),
            };
            q.felder.insert(feld.schluessel.into(), wert);
            q.inhalt = qrdaten::inhalt_von(q).unwrap_or_default();
            // Getippter Text steht schon im Feld: Maske nicht neu bauen. Auswahl und Haken
            // zeigen den neuen Wert erst mit neuer Maske.
            if roh {
                stand = Some((q.typ.clone(), q.felder.clone()));
            }
        }) {
            if let Some((typ, felder)) = stand {
                let z = zc.borrow();
                *z.qr_maske.borrow_mut() = z.auswahl.map(|i| (i, typ, felder));
            }
            nach_aenderung(&ui, &zc);
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_fehler_setzen(move |f| {
        let ui = w.unwrap();
        if aendern(&zc, &mut |o| {
            if let Objekt::QrCode(q) = o {
                // GiroCode schreibt M vor
                if qrdaten::typ(&q.typ).and_then(|t| t.fehlerkorrektur).is_none() {
                    q.fehlerkorrektur = Fehlerkorrektur::aus_index(f.max(0) as usize);
                }
            }
        }) {
            nach_aenderung(&ui, &zc);
        }
    });

    // ---- Drucken
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_anzahl_aendern(move |d| {
        let ui = w.unwrap();
        let _ = &zc;
        ui.set_anzahl((ui.get_anzahl() + d).clamp(1, 99));
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_drucken(move || {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        if !drucker::bereit(&z.einstellungen.profil) {
            ui.set_blatt(1);
            return melden(&ui, "Erst den Drucker suchen und antippen.");
        }
        if z.etikett.objekte.is_empty() {
            return melden(&ui, "Das Etikett ist noch leer.");
        }
        etikett_speichern(&mut z);
        ui.set_druckt(true);
        ui.set_fortschritt(0.0);
        let titel = etikettname(&z);
        z.dienst.senden(Befehl::Drucken {
            etikett: gezeigt(&z),
            profil: z.einstellungen.profil.clone(),
            anzahl: ui.get_anzahl().max(1) as u32,
            titel,
        });
    });

    // ---- Drucker
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_drucker_oeffnen(move || {
        let ui = w.unwrap();
        drucker_setzen(&ui, &zc.borrow());
        ui.set_blatt(1);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_drucker_waehlen(move |i| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let modell = Modell::ALLE[(i as usize).min(3)];
        if modell == z.einstellungen.profil.modell {
            return;
        }
        // Format des bisherigen Druckers merken, das des neuen übernehmen
        let e = &z.etikett;
        let format = Etikettformat { breite_mm: e.breite_mm, hoehe_mm: e.hoehe_mm, luecke_mm: e.luecke_mm, lage: e.lage };
        z.einstellungen.profil.format = Some(format);
        z.dienst.senden(Befehl::Trennen);
        z.verbunden = false;
        z.einstellungen.drucker_waehlen(modell);
        z.geraete.clear();
        ui.set_such_text("".into());
        let f = z.einstellungen.profil.startformat();
        if z.etikett.objekte.is_empty() || ui.get_seite() == 0 {
            z.etikett.breite_mm = f.breite_mm;
            z.etikett.hoehe_mm = f.hoehe_mm;
            z.etikett.luecke_mm = f.luecke_mm;
            z.etikett.lage = f.lage;
        }
        z.zustand_text = "nicht verbunden".into();
        z.zustand_stufe = Stufe::Getrennt;
        z.druckerdaten = None;
        z.rolle_gesehen = None;
        einstellungen_speichern(&z);
        alles_setzen(&ui, &z);
        etiketten_setzen(&ui, &mut z);
        if z.schreiben && drucker::bereit(&z.einstellungen.profil) {
            z.dienst.senden(Befehl::Verbinden(z.einstellungen.profil.clone()));
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_suchen(move || {
        let ui = w.unwrap();
        let le = zc.borrow().einstellungen.profil.modell.bluetooth_le();
        match plattform::suche_starten(le) {
            Ok(()) => {
                ui.set_sucht(true);
                ui.set_such_text(
                    if le { "Sucht Bluetooth-LE-Geräte in der Nähe (etwa 10 s) …" } else { "Sucht Bluetooth-Geräte in der Nähe (etwa 12 s) …" }
                        .into(),
                );
                suche_verfolgen(&ui, &zc);
            }
            Err(e) => ui.set_such_text(e.into()),
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_geraet_waehlen(move |i| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let Some(g) = z.geraete.get(i as usize).cloned() else { return };
        plattform::suche_beenden();
        ui.set_sucht(false);
        z.einstellungen.profil.anschluss.art = needalabel_kern::anschluss::Anschlussart::Bluetooth;
        z.einstellungen.profil.anschluss.bluetooth_mac = g.adresse.clone();
        z.geraete.clear();
        ui.set_such_text(format!("{} gewählt, verbindet …", g.name).into());
        einstellungen_speichern(&z);
        drucker_setzen(&ui, &z);
        if z.schreiben {
            z.dienst.senden(Befehl::Verbinden(z.einstellungen.profil.clone()));
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_verbinden(move || {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        // eingetippte, noch nicht bestätigte Adresse mitnehmen
        if z.einstellungen.profil.anschluss.art == Anschlussart::Netzwerk {
            drucker::netz_gesetzt(&ui, &mut z);
        }
        if !drucker::bereit(&z.einstellungen.profil) {
            return ui.set_such_text(
                if z.einstellungen.profil.anschluss.art == Anschlussart::Netzwerk {
                    "Erst Adresse und Port des Druckers eintragen."
                } else {
                    "Erst „Suchen“ und den Drucker antippen."
                }
                .into(),
            );
        }
        z.dienst.senden(Befehl::Verbinden(z.einstellungen.profil.clone()));
    });
    let zc = z.clone();
    ui.on_trennen(move || {
        zc.borrow().dienst.senden(Befehl::Trennen);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_druckwert(move |was, v| drucker::wert(&w.unwrap(), &mut zc.borrow_mut(), &was, v));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_druckzahl(move |was, t| drucker::zahl_gesetzt(&w.unwrap(), &mut zc.borrow_mut(), &was, &t));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_anschluss_setzen(move |art| drucker::anschluss_setzen(&w.unwrap(), &mut zc.borrow_mut(), art));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_netz_gesetzt(move || drucker::netz_gesetzt(&w.unwrap(), &mut zc.borrow_mut()));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_auto_aus_waehlen(move |i| drucker::auto_aus(&w.unwrap(), &mut zc.borrow_mut(), i));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_status_abfragen(move || drucker::abfragen(&w.unwrap(), &zc.borrow()));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_rolle_merken(move || drucker::rolle_merken(&w.unwrap(), &mut zc.borrow_mut()));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_testetikett(move || {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let p = z.einstellungen.profil.clone();
        let f = p.startformat();
        let jetzt = testetikett::jetzt();
        let e = if p.modell.ist_band() {
            testetikett::bandetikett(f.breite_mm, f.hoehe_mm, &p, &jetzt)
        } else {
            testetikett::testetikett(f.breite_mm, f.hoehe_mm, f.luecke_mm, &p, &jetzt)
        };
        oeffnen(&ui, &mut z, e, None);
        // Testetiketten nicht unter „Meine Etiketten“ ablegen
        z.datei = Some(testetikett_datei());
        ui.set_titel("Testetikett".into());
        melden(&ui, "Testetikett – zum Drucken unten auf „Drucken“ tippen.");
    });

    // ---- Format
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_format_oeffnen(move || {
        let ui = w.unwrap();
        drucker_setzen(&ui, &zc.borrow());
        ui.set_blatt(3);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_format_waehlen(move |i| {
        let ui = w.unwrap();
        {
            let mut z = zc.borrow_mut();
            let Some(&(b, h, l)) = z.einstellungen.profil.modell.formate().get(i as usize) else { return };
            merken(&mut z);
            z.etikett.breite_mm = b;
            z.etikett.hoehe_mm = h;
            z.etikett.luecke_mm = l;
            let lage = z.etikett.lage;
            z.einstellungen.profil.format = Some(Etikettformat { breite_mm: b, hoehe_mm: h, luecke_mm: l, lage });
            einstellungen_speichern(&z);
            drucker_setzen(&ui, &z);
        }
        nach_aenderung(&ui, &zc);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_lage_umlegen(move || {
        let ui = w.unwrap();
        let meldung = {
            let mut z = zc.borrow_mut();
            merken(&mut z);
            let neu = if z.etikett.lage.ist_hoch() { Lage::Quer } else { Lage::Hoch };
            let t = bearbeiten::lage_setzen(&mut z.etikett, neu);
            drucker_setzen(&ui, &z);
            t
        };
        nach_aenderung(&ui, &zc);
        melden(&ui, meldung);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_drehrichtung_tauschen(move || {
        let ui = w.unwrap();
        let meldung = {
            let mut z = zc.borrow_mut();
            if z.etikett.lage.ist_hoch() {
                return;
            }
            merken(&mut z);
            let neu = if z.etikett.lage == Lage::Quer { Lage::QuerGegen } else { Lage::Quer };
            let t = bearbeiten::lage_setzen(&mut z.etikett, neu);
            drucker_setzen(&ui, &z);
            t
        };
        nach_aenderung(&ui, &zc);
        melden(&ui, meldung);
    });
    let w = ui.as_weak();
    ui.on_format_wert(move |feld, r| {
        let ui = w.unwrap();
        let (alt, schritt, min) = match feld.as_str() {
            "b" => (ui.get_format_b(), 1.0, 1.0),
            "h" => (ui.get_format_h(), 1.0, 1.0),
            _ => (ui.get_format_luecke(), 0.5, 0.0),
        };
        let v = ((zahl(&alt).unwrap_or(0.0) + r as f32 * schritt) / schritt).round() * schritt;
        let t: SharedString = zahl_text(v.max(min)).into();
        match feld.as_str() {
            "b" => ui.set_format_b(t),
            "h" => ui.set_format_h(t),
            _ => ui.set_format_luecke(t),
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_format_uebernehmen(move || {
        let ui = w.unwrap();
        let meldung = {
            let mut z = zc.borrow_mut();
            let modell = z.einstellungen.profil.modell;
            let [bmin, bmax, hmin, hmax] = modell.formatgrenzen();
            let b = zahl(&ui.get_format_b())
                .filter(|v| *v >= bmin && *v <= bmax)
                .filter(|v| !modell.ist_band() || needalabel_kern::ptouch::band(*v).is_some());
            let h = zahl(&ui.get_format_h()).filter(|v| *v >= hmin && *v <= hmax);
            let l = if modell.ist_band() { Some(0.0) } else { zahl(&ui.get_format_luecke()).filter(|v| *v >= 0.0 && *v <= 50.0) };
            match (b, h, l) {
                (Some(b), Some(h), Some(l)) => {
                    merken(&mut z);
                    (z.etikett.breite_mm, z.etikett.hoehe_mm, z.etikett.luecke_mm) = (b, h, l);
                    let lage = z.etikett.lage;
                    z.einstellungen.profil.format = Some(Etikettformat { breite_mm: b, hoehe_mm: h, luecke_mm: l, lage });
                    einstellungen_speichern(&z);
                    drucker_setzen(&ui, &z);
                    Ok(format!("Format {} × {} mm, Lücke {} mm", kurz(b), kurz(h), kurz(l)))
                }
                _ if modell.ist_band() => Err("Format ungültig (Bandbreite 3,5, 6, 9 oder 12 mm, Länge 25–500 mm)".to_string()),
                _ => Err(format!(
                    "Format ungültig (Breite {}–{} mm, Höhe {}–{} mm)",
                    kurz(bmin),
                    kurz(bmax),
                    kurz(hmin),
                    kurz(hmax)
                )),
            }
        };
        match meldung {
            Ok(t) => {
                nach_aenderung(&ui, &zc);
                melden(&ui, t);
            }
            Err(t) => melden(&ui, t),
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_vorlage_laden(move |i| {
        let ui = w.unwrap();
        let meldung = {
            let mut z = zc.borrow_mut();
            let Some((name, _, e)) = z.vorlagen.get(i.max(0) as usize).cloned() else { return };
            merken(&mut z);
            z.etikett = e;
            z.auswahl = None;
            drucker_setzen(&ui, &z);
            ui.set_blatt(0);
            format!("Vorlage „{name}“ geladen – Rückgängig holt das vorige Etikett zurück")
        };
        nach_aenderung(&ui, &zc);
        melden(&ui, meldung);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_vorlage_loeschen(move |i| {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let Some((name, pfad, _)) = z.vorlagen.get(i.max(0) as usize).cloned() else { return };
        let meldung = if !z.schreiben {
            format!("Vorlage „{name}“ gelöscht (Selbsttest: nicht wirklich)")
        } else {
            match std::fs::remove_file(&pfad) {
                Ok(()) => format!("Vorlage „{name}“ gelöscht"),
                Err(e) => format!("Vorlage „{name}“ nicht gelöscht: {e}"),
            }
        };
        z.vorlagen = vorlagen_laden();
        drucker_setzen(&ui, &z);
        melden(&ui, meldung);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_vorlage_speichern(move || {
        let ui = w.unwrap();
        let mut z = zc.borrow_mut();
        let Some(name) = dateiname(&ui.get_vorlage_name()) else {
            return melden(&ui, "Bitte einen Namen für die Vorlage eingeben");
        };
        let pfad = vorlagen_ordner().join(format!("{name}.json"));
        let gab_es = pfad.exists();
        let ergebnis = if z.schreiben {
            std::fs::create_dir_all(vorlagen_ordner()).and_then(|_| std::fs::write(&pfad, z.etikett.als_json()))
        } else {
            Ok(())
        };
        match ergebnis {
            Ok(()) => {
                z.vorlagen = vorlagen_laden();
                ui.set_vorlage_name("".into());
                drucker_setzen(&ui, &z);
                let wie = if gab_es { "überschrieben" } else { "gespeichert" };
                melden(&ui, format!("Vorlage „{name}“ {wie}"));
            }
            Err(e) => melden(&ui, format!("Vorlage nicht gespeichert: {e}")),
        }
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_datei_speichern(move || {
        let ui = w.unwrap();
        datei::speichern(&ui, &zc);
    });

    // ---- Seriendruck
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_serie_oeffnen(move || {
        let ui = w.unwrap();
        seriendruck::aktualisieren(&ui, &mut zc.borrow_mut());
        ui.set_serie_frage(false);
        ui.set_blatt(seriendruck::BLATT);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_vorlage_erstellen(move || seriendruck::vorlage_erstellen(&w.unwrap(), &zc));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_tabelle_oeffnen(move || datei::waehlen(&w.unwrap(), &zc, "tabelle"));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_tabelle_neu_laden(move || seriendruck::neu_laden(&w.unwrap(), &mut zc.borrow_mut()));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_tabelle_bearbeiten(move || seriendruck::bearbeiten(&w.unwrap(), &zc.borrow()));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_serie_auswahl(move |art| seriendruck::auswahl(&w.unwrap(), &mut zc.borrow_mut(), art));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_datenzeile_umschalten(move |i| seriendruck::zeile_umschalten(&w.unwrap(), &mut zc.borrow_mut(), i.max(0) as usize));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_datenzeile_zeigen(move |i| seriendruck::zeile_zeigen(&w.unwrap(), &mut zc.borrow_mut(), i.max(0) as usize));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_serie_testdruck(move || seriendruck::drucken(&w.unwrap(), &mut zc.borrow_mut(), true));
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_serie_drucken(move || {
        let ui = w.unwrap();
        ui.set_serie_frage(false);
        seriendruck::drucken(&ui, &mut zc.borrow_mut(), false);
    });
    let zc = z.clone();
    let w = ui.as_weak();
    ui.on_serie_abbrechen(move || seriendruck::abbrechen(&w.unwrap(), &zc.borrow()));

    let w = ui.as_weak();
    ui.on_blatt_schliessen(move || {
        let ui = w.unwrap();
        ui.set_blatt(0);
    });

    // ---- Symbolbibliothek
    symbole::einrichten(&ui, &z);

    // ---- Info
    info_setzen(&ui);
    ui.on_link_oeffnen(|url| plattform::link_oeffnen(&url));

    // ---- Selbsttest und Start
    if let Some(pfad) = foto {
        let mut zz = z.borrow_mut();
        if let Ok(p) = std::env::var("NEEDALABEL_ETIKETT") {
            match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| Etikett::aus_json(&t).map_err(|e| e.to_string())) {
                Ok(e) => {
                    zz.etikett = e;
                    ui.set_seite(1);
                }
                Err(e) => eprintln!("NEEDALABEL_ETIKETT: {e}"),
            }
        }
        if let Some(s) = umgebung::<i32>("NEEDALABEL_SEITE") {
            ui.set_seite(s);
        }
        zz.auswahl = umgebung::<usize>("NEEDALABEL_AUSWAHL").filter(|&i| i < zz.etikett.objekte.len());
        if let Some(g) = std::env::var("NEEDALABEL_GERAETE").ok() {
            zz.geraete = g
                .split(';')
                .filter_map(|t| t.split_once('='))
                .map(|(n, a)| plattform::Geraet { name: n.trim().into(), adresse: a.trim().into() })
                .collect();
            zz.einstellungen.profil.anschluss.bluetooth_mac = zz.geraete.first().map(|g| g.adresse.clone()).unwrap_or_default();
            zz.zustand_text = "verbunden · Papier eingelegt · Deckel zu · Akku 80 %".into();
            zz.zustand_stufe = Stufe::Bereit;
            zz.verbunden = true;
        }
        // NEEDALABEL_NETZ=Adresse:Port: Netzwerkdrucker statt Bluetooth (D530 Pro)
        if let Some((adresse, port)) = std::env::var("NEEDALABEL_NETZ").ok().as_deref().and_then(|n| n.rsplit_once(':')) {
            let a = &mut zz.einstellungen.profil.anschluss;
            a.art = Anschlussart::Netzwerk;
            a.netz_adresse = adresse.to_string();
            a.netz_port = port.parse().unwrap_or(9100);
        }
        alles_setzen(&ui, &zz);
        // NEEDALABEL_DRUCKERDATEN=1 (bekannte Rolle) bzw. 2 (unbekannte Rolle) spielt Daten eines
        // B1 ein, 5 die eines Clabel S1 (ohne Bluetooth)
        if let Some(art) = umgebung::<u8>("NEEDALABEL_DRUCKERDATEN") {
            let d = if art >= 5 {
                Druckerdaten {
                    modell: "Clabel S1".into(),
                    firmware: Some("V1.2-20260626".into()),
                    akku: Some(80),
                    papier: Some(true),
                    deckel_zu: Some(true),
                    ..Default::default()
                }
            } else {
                Druckerdaten {
                    modell: "NIIMBOT B1".into(),
                    akku: Some(75),
                    seriennummer: Some("H62B12345".into()),
                    papier: Some(true),
                    rolle: Some(needalabel_kern::niimbot::Rfid {
                        vorhanden: true,
                        barcode: if art == 2 { "12345678".into() } else { "10262260".into() },
                        gesamt: 276,
                        verbraucht: 45,
                        art: 1,
                        ..Default::default()
                    }),
                    ..Default::default()
                }
            };
            drucker::daten_setzen(&ui, &mut zz, Some(d));
            if art >= 5 {
                drucker::auto_aus_gemeldet(&ui, &mut zz, Some(30));
            }
            alles_setzen(&ui, &zz);
        }
        if let Some(b) = umgebung::<i32>("NEEDALABEL_BLATT") {
            ui.set_blatt(b);
        }
        if let Ok(s) = std::env::var("NEEDALABEL_STATUS") {
            ui.set_status(s.into());
        }
        // NEEDALABEL_ZIEHEN=dx,dy[,faktor]: das gewählte Objekt mitten im Zug zeigen (schwebendes
        // Objektbild um dx/dy mm verschoben und um den Faktor gestreckt, Hintergrund ohne Objekt)
        if let (Some(i), Ok(v)) = (zz.auswahl, std::env::var("NEEDALABEL_ZIEHEN")) {
            let w: Vec<f32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            if let Some(o) = gezeigt(&zz).objekte.get(i) {
                let (x, y, b, h) = zeichnen::umriss(o);
                let f = w.get(2).copied().unwrap_or(1.0);
                schweben(&ui, &zz, i);
                rahmen_setzen(&ui, (x + w.first().copied().unwrap_or(0.0), y + w.get(1).copied().unwrap_or(0.0), b * f, h * f));
            }
        }
        // höheres Fenster, damit lange Blätter ganz aufs Foto passen
        if let Some(h) = umgebung::<f32>("NEEDALABEL_HOEHE") {
            ui.window().set_size(slint::LogicalSize::new(390.0, h));
        }
        drop(zz);
        // Symbolbibliothek: Blatt 8 mit Suche, Bereich und Umriss; NEEDALABEL_SYMBOL fügt ein
        if umgebung::<i32>("NEEDALABEL_BLATT") == Some(8) {
            if let Some(b) = umgebung::<i32>("NEEDALABEL_BEREICH") {
                ui.invoke_symbol_bereich_setzen(b);
            }
            if umgebung::<u8>("NEEDALABEL_UMRISS") == Some(1) {
                ui.invoke_symbol_umriss_schalten();
            }
            if let Ok(t) = std::env::var("NEEDALABEL_SUCHE") {
                ui.set_symbol_suche(t.clone().into());
                ui.invoke_symbol_suchen(t.into());
            }
            ui.invoke_symbole_oeffnen();
        }
        if let Ok(k) = std::env::var("NEEDALABEL_SYMBOL") {
            ui.invoke_symbol_einfuegen(k.into());
        }
        // Dateiauswahl nachstellen (die Datei kommt aus NEEDALABEL_DATEI)
        if let Ok(was) = std::env::var("NEEDALABEL_WAEHLEN") {
            datei::waehlen(&ui, &z, &was);
            if let Some(b) = umgebung::<i32>("NEEDALABEL_BLATT") {
                let w = ui.as_weak();
                Timer::single_shot(Duration::from_millis(400), move || {
                    if let Some(ui) = w.upgrade() {
                        ui.set_blatt(b);
                    }
                });
            }
            // NEEDALABEL_ZEILE: diesen Datensatz der eingelesenen Tabelle in der Vorschau zeigen
            if let Some(i) = umgebung::<usize>("NEEDALABEL_ZEILE") {
                let w = ui.as_weak();
                let z = z.clone();
                Timer::single_shot(Duration::from_millis(500), move || {
                    if let Some(ui) = w.upgrade() {
                        seriendruck::zeile_zeigen(&ui, &mut z.borrow_mut(), i);
                    }
                });
            }
        }
        let w = ui.as_weak();
        Timer::single_shot(Duration::from_millis(900), move || {
            if let Some(ui) = w.upgrade() {
                if let Err(e) = bildschirmfoto(&ui, &pfad) {
                    eprintln!("Bildschirmfoto: {e}");
                }
            }
            let _ = slint::quit_event_loop();
        });
        ui.show()?;
        return slint::run_event_loop();
    }

    plattform::berechtigungen_anfragen();
    {
        let z = z.borrow();
        let p = &z.einstellungen.profil;
        if z.einstellungen.beim_start_verbinden && drucker::bereit(p) {
            z.dienst.senden(Befehl::Verbinden(p.clone()));
        }
    }
    if erster_start {
        ui.set_blatt(1);
    }
    ui.run()
}

thread_local! {
    static ZUSTAND: RefCell<Option<Rc<RefCell<Zustand>>>> = const { RefCell::new(None) };
}

/// Suchergebnisse holen, solange die Suche läuft
fn suche_verfolgen(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>) {
    thread_local! {
        static TAKT: Timer = Timer::default();
    }
    let w = ui.as_weak();
    let z = z.clone();
    TAKT.with(|t| {
        t.start(slint::TimerMode::Repeated, Duration::from_millis(500), move || {
            let Some(ui) = w.upgrade() else { return };
            let mut zz = z.borrow_mut();
            let modell = zz.einstellungen.profil.modell;
            let mut g = plattform::suche_ergebnisse();
            // Passende Drucker zuerst
            let passt = |n: &str| match modell {
                Modell::S1 => n.starts_with("S1"),
                Modell::D530Pro => n.contains("D530") || n.starts_with("Q") || n.starts_with("M"),
                Modell::PtP300bt => n.starts_with("PT-"),
                Modell::B1 => n.starts_with("B1"),
            };
            g.sort_by_key(|x| (!passt(&x.name), x.name.is_empty()));
            zz.geraete = g;
            let laeuft = plattform::suche_laeuft();
            ui.set_sucht(laeuft);
            if !laeuft {
                ui.set_such_text(
                    if zz.geraete.is_empty() {
                        "Nichts gefunden. Drucker an und in der Nähe? Bluetooth am Handy an?"
                    } else {
                        "Drucker antippen, um ihn zu nehmen."
                    }
                    .into(),
                );
            }
            drucker_setzen(&ui, &zz);
            if !laeuft {
                TAKT.with(|t| t.stop());
            }
        })
    });
}

/// Der gemeinsame Zustand (für Meldungen aus anderen Fäden)
fn zustand() -> Option<Rc<RefCell<Zustand>>> {
    ZUSTAND.with(|s| s.borrow().clone())
}

/// Das Etikettformat hat sich von außen geändert (erkannte Rolle oder erkanntes Band)
fn format_geaendert(ui: &Handyfenster, z: &Rc<RefCell<Zustand>>) {
    drucker_setzen(ui, &z.borrow());
    nach_aenderung(ui, z);
}

fn meldung(ui: &Handyfenster, m: Meldung) {
    let Some(rc) = zustand() else { return };
    if let Meldung::Druckerdaten(d) = m {
        return drucker::daten_gemeldet(ui, &rc, d.map(|d| *d));
    }
    let mut z = rc.borrow_mut();
    match m {
        Meldung::Zustand(zs) => {
            z.zustand_stufe = zs.stufe;
            z.zustand_text = zs.text;
            z.verbunden = zs.aktiv;
            drucker_setzen(ui, &z);
        }
        Meldung::Fortschritt { text, anteil } => {
            ui.set_fortschritt(anteil);
            ui.set_fortschritt_text(text.into());
        }
        Meldung::Info(t) => melden(ui, t),
        Meldung::Fertig(ergebnis) => {
            ui.set_druckt(false);
            ui.set_serie_laeuft(false);
            ui.set_fortschritt_text("".into());
            ui.set_fortschritt(-1.0);
            melden(
                ui,
                match ergebnis {
                    Ok(t) => t,
                    Err(e) => format!("Fehler: {e}"),
                },
            );
        }
        Meldung::AutoAus(m) => drucker::auto_aus_gemeldet(ui, &mut z, m),
        Meldung::Druckerdaten(_) | Meldung::Anschluss { .. } => {}
    }
}

#[allow(dead_code)]
fn pfad_text(p: &Path) -> String {
    p.display().to_string()
}

/// Einstieg unter Android (NativeActivity): Datenordner als HOME setzen, Java-Brücke
/// einrichten, dann wie auf dem Rechner starten.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    if let Some(p) = app.internal_data_path() {
        std::env::set_var("HOME", p);
    }
    if let Err(e) = bruecke::einrichten(&app) {
        eprintln!("Java-Brücke: {e}");
    }
    slint::android::init(app).expect("Slint für Android starten");
    if let Err(e) = starten() {
        eprintln!("needalabel: {e}");
    }
}
