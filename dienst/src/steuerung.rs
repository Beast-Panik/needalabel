//! Befehle des Dienstprogramms: je Zeile ein JSON-Objekt hinein, Meldungen als JSON-Objekte heraus.
//!
//! Eingaben (`befehl`):
//! - `drucker`: `{id, profil?, adresse?, weg?}` legt einen Drucker an oder ändert ihn. `profil` ergänzt die
//!   Werkseinstellungen des Modells (`profil.modell`, Vorgabe D530 Pro), `adresse` ist die Bluetooth-Adresse.
//!   `weg: "fern"` schickt die Bytes über den Aufrufer statt über das eigene Bluetooth (siehe unten).
//! - `abfragen`, `verbinden`, `trennen`: `{id}`; älter und weiter gültig: `abfragen` mit `modell` und `adresse`.
//! - `vorschau`: `{n, etikett, werte?, id? | modell?}` → Meldung `vorschau` mit PNG (Base64) und Prüfergebnis.
//! - `drucken`: `{n, id, etikett, werte?, anzahl?, titel?, streng?}` → Meldung `druck` mit `n`, sobald er fertig
//!   ist oder die Prüfung ihn verhindert; dazwischen `fortschritt` mit `n`. Warnungen der Prüfung (Text
//!   abgeschnitten …) stehen in `warnungen`; mit `streng: true` verhindern sie den Druck wie Fehler.
//!   Seriendruck: `serie: [{werte, anzahl?, zeile?}]` statt `werte`/`anzahl`, eine Verbindung für alle Datensätze;
//!   die Meldung `druck` nennt dann `datensaetze`, `von` und `etiketten`. Beispielwerte gelten hier nicht.
//! - `abbrechen`: `{n, id}` hält laufende Seriendrucke des Druckers nach dem aktuellen Datensatz an.
//! - `felder`: `{n, etikett}` → Meldung `felder` mit den Platzhaltern (Name, Art, wo verwendet, erlaubte Werte).
//! - `tabelle_lesen`: `{n, etikett, daten (Base64), name, anzahl?, zusatz?}` → Meldung `tabelle`: Spalten, fehlende
//!   Spalten und je Zeile die Werte der Tabelle, Anzahl, ob druckbar, Fehler und Warnungen (Excel, OpenDocument, CSV).
//!   `zusatz` (Name → Wert) füllt für die Prüfung fehlende Spalten und leere Zellen, etwa Werte aus ioBroker.
//! - `tabelle_vorlage`: `{n, etikett, name?, art: xlsx|csv}` → Meldung `tabellenvorlage` mit der Datei (Base64).
//! - `ende`.
//!
//! `werte` füllen die Platzhalter `{Name}`; was fehlt, kommt aus den Beispielwerten des Etiketts.
//! Fehlt ein Wert ganz oder passt ein Inhalt nicht (ungültiger Code), wird nicht gedruckt.
//!
//! Fernweg (`weg: "fern"`, etwa über die Bluetooth-Durchreiche eines Myzel-Displays): Der Dienst meldet
//! - `fern_verbinden` `{id, anfrage, adresse, modell, art: ble|spp, kanal?, bevorzugt: [{dienst, schreiben, melden}],
//!   abstand_ms}`,
//! - `fern_senden` `{id, anfrage, daten}` (base64url ohne `=`, höchstens 4 KB Bytes je Meldung, je Drucker immer nur
//!   eine unterwegs),
//! - `fern_trennen` `{id}`.
//!
//! Der Aufrufer antwortet mit `fern_antwort` `{id, anfrage, ok, fehler?}` (nach der Annahme eines Blocks) und
//! reicht `fern_empfang` `{id, daten}` (Base64, auch base64url) und `fern_getrennt` `{id, grund}` herein.
//! Fristen: 60 s für das Verbinden (Suche, Verbinden, ein zweiter Versuch), 20 s je Block.

use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use needalabel_kern::anschluss::Anschlussart;
use needalabel_kern::dienst::{Befehl, Druckerdaten, Druckerdienst, Meldung, Serienteil, Stufe};
use needalabel_kern::dienst::Verbinder;
use needalabel_kern::etikett::Etikett;
use needalabel_kern::fern::{self, Fern};
use needalabel_kern::profil::{Geraeteprofil, Modell};
use needalabel_kern::{serie, tabelle};
use serde_json::{json, Map, Value};

/// Wohin Meldungen gehen (stdout im Betrieb, eine Liste in Tests)
pub type Ausgabe = Arc<dyn Fn(Value) + Send + Sync>;

/// Baut je Drucker einen Druckerdienst (im Betrieb mit Bluetooth, in Tests mit einem Ersatz)
pub type Dienststarter = Box<dyn Fn(Box<dyn Fn(Meldung) + Send>) -> Druckerdienst>;

struct Drucker {
    profil: Geraeteprofil,
    /// Bytes über den Aufrufer (`fern_*`) statt über das eigene Bluetooth
    fern: bool,
    dienst: Option<Druckerdienst>,
    /// Nummern der Druckaufträge in der Reihenfolge, in der sie an den Druckerdienst gingen
    auftraege: Arc<Mutex<VecDeque<u64>>>,
    /// Abbruchschalter laufender Seriendrucke je Auftragsnummer
    abbrueche: Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>>,
    /// Warnungen der Prüfung je Auftragsnummer; sie kommen mit der Fertig-Meldung zurück
    warnungen: Arc<Mutex<HashMap<u64, Vec<String>>>>,
}

impl Drucker {
    fn neu(profil: Geraeteprofil, fern: bool) -> Self {
        Drucker { profil, fern, dienst: None, auftraege: Arc::default(), abbrueche: Arc::default(), warnungen: Arc::default() }
    }
}

/// Bluetooth-Schnittstelle je Modell für den Fernweg: Dienst, Merkmal zum Schreiben, Merkmal für Meldungen.
/// NIIMBOT wie in niimbluelib; Clabel S1 über seine ISSC-UART (gemessen am 10. 12. 2026; die Merkmale
/// `…aca3-…` des Dienstes nicht nutzen).
fn bevorzugt(modell: Modell) -> Value {
    match modell {
        Modell::B1 => json!([{
            "dienst": "e7810a71-73ae-499d-8c15-faa9aef0c3f2",
            "schreiben": "bef8d6c9-9c21-4c9e-b632-bd58c1009f9f",
            "melden": "bef8d6c9-9c21-4c9e-b632-bd58c1009f9f",
        }]),
        Modell::S1 => json!([{
            "dienst": "49535343-fe7d-4ae5-8fa9-9fafd205e455",
            "schreiben": "49535343-8841-43f4-a8d4-ecbe34729bb3",
            "melden": "49535343-1e4d-4bd9-ba61-23c647249616",
        }]),
        _ => json!([]),
    }
}

/// Pause der Durchreiche nach jedem geschriebenen LE-Stück. Der S1 schreibt ohne Antwort und ohne Flusskontrolle:
/// Ein Foto (3,2 KB gepackt) am Stück verwarf er am 10. 12. 2026 stillschweigend, 905 Byte Text gingen. Die
/// Hersteller-App lässt zwischen ihren Schreibvorgängen etwa 20 ms.
pub(crate) fn fern_abstand_ms(modell: Modell) -> u32 {
    match modell {
        Modell::B1 => 10,
        Modell::S1 => 20,
        _ => 0,
    }
}

/// Verbinder für den Fernweg: jede Verbindung bekommt einen frischen Eingang, die Ausgänge gehen als
/// Meldungen `fern_*` an den Aufrufer.
fn fern_verbinder(id: &str, aus: Ausgabe, kanaele: Kanaele) -> Verbinder {
    let id = id.to_string();
    Box::new(move |p: &Geraeteprofil| {
        let (tx, rx) = mpsc::channel();
        kanaele.lock().map_err(|_| std::io::Error::other("Fernkanäle gesperrt"))?.insert(id.clone(), tx);
        // SPP (D530 Pro, PT-P300BT) später über einen eigenen ESP32-Proxy; B1 und S1 über Bluetooth LE
        let ble = matches!(p.modell, Modell::B1 | Modell::S1);
        let mut verbinden = json!({
            "id": id,
            "meldung": "fern_verbinden",
            "adresse": p.anschluss.bluetooth_mac,
            "modell": p.modell,
            "art": if ble { "ble" } else { "spp" },
            "bevorzugt": bevorzugt(p.modell),
            "abstand_ms": fern_abstand_ms(p.modell),
        });
        if !ble {
            verbinden["kanal"] = json!(p.anschluss.spp_kanal);
        }
        let (aus, id) = (aus.clone(), id.clone());
        let raus = Box::new(move |a: fern::Ausgang| {
            aus(match a {
                fern::Ausgang::Verbinden { anfrage } => {
                    let mut v = verbinden.clone();
                    v["anfrage"] = json!(anfrage);
                    v
                }
                fern::Ausgang::Senden { anfrage, daten } => json!({
                    "id": id,
                    "meldung": "fern_senden",
                    "anfrage": anfrage,
                    "daten": base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(daten),
                }),
                fern::Ausgang::Trennen => json!({ "id": id, "meldung": "fern_trennen" }),
            })
        });
        Ok(Box::new(Fern::verbinden(raus, rx, FERN_VERBINDEN)?) as Box<dyn needalabel_kern::transport::Verbindung>)
    })
}

/// Base64 in beiden Alphabeten, mit oder ohne `=`
fn base64_lesen(t: &str) -> Result<Vec<u8>, String> {
    let t: String = t.trim().trim_end_matches('=').chars().map(|c| match c {
        '+' => '-',
        '/' => '_',
        c => c,
    }).collect();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(t).map_err(|e| format!("Daten unlesbar: {e}"))
}

/// Höchstzahl der Datensätze in einer Tabelle bzw. einem Seriendruck
const MAX_DATENSAETZE: usize = 1000;

pub struct Steuerung {
    aus: Ausgabe,
    starter: Dienststarter,
    drucker: HashMap<String, Drucker>,
    /// Eingang der laufenden Fernverbindung je Drucker
    kanaele: Kanaele,
}

type Kanaele = Arc<Mutex<HashMap<String, Sender<fern::Eingang>>>>;

/// So lange darf der Aufrufer zum Verbinden über den Fernweg brauchen: Suche und Verbinden über bis zu zwei
/// Displays (der Adapter wartet je Display bis 45 s auf die Durchreiche und hält sich an 140 s insgesamt)
const FERN_VERBINDEN: Duration = Duration::from_secs(150);

/// Ergebnis einer Zeile für die Hauptschleife
#[derive(Debug, PartialEq, Eq)]
pub enum Weiter {
    Ja,
    Ende,
}

impl Steuerung {
    pub fn neu(aus: Ausgabe) -> Self {
        Self::mit_starter(aus, Box::new(Druckerdienst::starten))
    }

    /// Für Tests: eigener Verbinder statt Bluetooth
    #[cfg(test)]
    pub fn mit_verbinder(aus: Ausgabe, verbinder: impl Fn() -> Verbinder + 'static) -> Self {
        Self::mit_starter(aus, Box::new(move |melden| Druckerdienst::starten_mit(verbinder(), melden)))
    }

    pub fn mit_starter(aus: Ausgabe, starter: Dienststarter) -> Self {
        Steuerung { aus, starter, drucker: HashMap::new(), kanaele: Kanaele::default() }
    }

    fn melden(&self, v: Value) {
        (self.aus)(v)
    }

    pub fn zeile(&mut self, zeile: &str) -> Weiter {
        if zeile.trim().is_empty() {
            return Weiter::Ja;
        }
        let e: Value = match serde_json::from_str(zeile) {
            Ok(v @ Value::Object(_)) => v,
            Ok(_) => {
                self.melden(json!({ "meldung": "fehler", "text": "Zeile ist kein JSON-Objekt" }));
                return Weiter::Ja;
            }
            Err(f) => {
                self.melden(json!({ "meldung": "fehler", "text": format!("Zeile unlesbar: {f}") }));
                return Weiter::Ja;
            }
        };
        let id = e["id"].as_str().unwrap_or("").to_string();
        let n = e["n"].as_u64();
        let fehler = |text: String| json!({ "id": id, "n": n, "meldung": "fehler", "text": text });
        let ergebnis = match e["befehl"].as_str().unwrap_or("") {
            "ende" => {
                for d in self.drucker.values() {
                    if let Some(dienst) = &d.dienst {
                        dienst.senden(Befehl::Trennen);
                    }
                }
                return Weiter::Ende;
            }
            "drucker" => self.drucker_setzen(&id, &e),
            "abfragen" => self.abfragen(&id, &e),
            "verbinden" => self.an_dienst(&id, Befehl::Verbinden),
            "trennen" => self.an_dienst(&id, |_| Befehl::Trennen),
            "vorschau" => self.vorschau(&e),
            "felder" => self.felder(&e),
            "drucken" => self.drucken(&id, &e),
            "abbrechen" => self.abbrechen(&id, &e),
            "tabelle_lesen" => self.tabelle_lesen(&e),
            "tabelle_vorlage" => self.tabelle_vorlage(&e),
            "fern_antwort" | "fern_empfang" | "fern_getrennt" => self.fern_eingang(&id, &e),
            anders => Err(format!("unbekannter Befehl „{anders}“")),
        };
        if let Err(text) = ergebnis {
            self.melden(fehler(text));
        }
        Weiter::Ja
    }

    fn drucker_setzen(&mut self, id: &str, e: &Value) -> Result<(), String> {
        if id.is_empty() {
            return Err("Drucker ohne id".into());
        }
        let fern = match e.get("weg").and_then(Value::as_str) {
            None | Some("direkt") => false,
            Some("fern") => true,
            Some(w) => return Err(format!("unbekannter Weg „{w}“ (direkt oder fern)")),
        };
        // auf dem Fernweg findet die Gegenstelle den Drucker auch ohne Adresse (über den Namen)
        let adresse = e["adresse"].as_str().filter(|a| !a.is_empty()).or(fern.then_some("fern"));
        let profil = profil_aus(&e["profil"], adresse)?;
        match self.drucker.get_mut(id) {
            Some(d) => {
                if d.profil.anschluss != profil.anschluss || d.profil.modell != profil.modell || d.fern != fern {
                    if let Some(dienst) = &d.dienst {
                        dienst.senden(Befehl::Trennen);
                    }
                }
                if d.fern != fern {
                    // anderer Verbinder: der Druckerdienst wird beim nächsten Befehl neu gestartet
                    d.dienst = None;
                }
                d.profil = profil;
                d.fern = fern;
            }
            None => {
                self.drucker.insert(id.to_string(), Drucker::neu(profil, fern));
            }
        }
        self.melden(json!({ "id": id, "meldung": "drucker", "ok": true }));
        Ok(())
    }

    fn abfragen(&mut self, id: &str, e: &Value) -> Result<(), String> {
        // ältere Form: Modell und Adresse direkt in der Zeile
        if !self.drucker.contains_key(id) && e.get("modell").is_some() {
            let profil = profil_aus(&json!({ "modell": e["modell"] }), e["adresse"].as_str())?;
            self.drucker.insert(id.to_string(), Drucker::neu(profil, false));
        }
        self.an_dienst(id, Befehl::Abfragen)
    }

    /// Befehl an den Druckerdienst dieses Druckers; startet ihn beim ersten Mal
    fn an_dienst(&mut self, id: &str, befehl: impl FnOnce(Geraeteprofil) -> Befehl) -> Result<(), String> {
        let d = self.dienst(id)?;
        let b = befehl(d.profil.clone());
        d.dienst.as_ref().expect("eben gestartet").senden(b);
        Ok(())
    }

    fn dienst(&mut self, id: &str) -> Result<&mut Drucker, String> {
        let d = self.drucker.get_mut(id).ok_or_else(|| format!("Drucker „{id}“ ist nicht angelegt"))?;
        if d.dienst.is_none() {
            let (aus, id, auftraege, abbrueche, warnungen) =
                (self.aus.clone(), id.to_string(), d.auftraege.clone(), d.abbrueche.clone(), d.warnungen.clone());
            let fern_verbinder = d.fern.then(|| fern_verbinder(&id, self.aus.clone(), self.kanaele.clone()));
            let melden: Box<dyn Fn(Meldung) + Send> = Box::new(move |m| {
                let mut v = meldung_als_json(&m);
                v["id"] = json!(id);
                match &m {
                    Meldung::Fortschritt { .. } => {
                        if let Some(n) = auftraege.lock().ok().and_then(|a| a.front().copied()) {
                            v["n"] = json!(n);
                        }
                    }
                    Meldung::Fertig(ergebnis) => {
                        let n = auftraege.lock().ok().and_then(|mut a| a.pop_front());
                        v["n"] = json!(n);
                        if let Some(w) = n.and_then(|n| warnungen.lock().ok().and_then(|mut w| w.remove(&n))) {
                            v["warnungen"] = json!(w);
                        }
                        if let Some(n) = n {
                            if abbrueche.lock().ok().and_then(|mut a| a.remove(&n)).is_some() {
                                let text = match ergebnis {
                                    Ok(t) | Err(t) => t,
                                };
                                if let Some((fertig, von, etiketten)) = serienmengen(text) {
                                    v["datensaetze"] = json!(fertig);
                                    v["von"] = json!(von);
                                    v["etiketten"] = json!(etiketten);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                aus(v);
            });
            d.dienst = Some(match fern_verbinder {
                Some(v) => Druckerdienst::starten_mit(v, melden),
                None => (self.starter)(melden),
            });
        }
        Ok(d)
    }

    /// Antwort, Daten oder Trennung vom Aufrufer an die laufende Fernverbindung des Druckers.
    /// Ohne laufende Verbindung (verspätete Nachricht) geht sie stillschweigend verloren.
    fn fern_eingang(&mut self, id: &str, e: &Value) -> Result<(), String> {
        let eingang = match e["befehl"].as_str().unwrap_or("") {
            "fern_antwort" => {
                let anfrage = e["anfrage"].as_u64().ok_or("fern_antwort ohne anfrage")?;
                let ergebnis = if e["ok"].as_bool() == Some(true) {
                    Ok(())
                } else {
                    Err(e["fehler"].as_str().unwrap_or("Gegenstelle meldet einen Fehler").to_string())
                };
                fern::Eingang::Antwort { anfrage, ergebnis }
            }
            "fern_empfang" => fern::Eingang::Empfang(base64_lesen(e["daten"].as_str().unwrap_or(""))?),
            _ => fern::Eingang::Getrennt(e["grund"].as_str().unwrap_or("getrennt").to_string()),
        };
        if let Some(tx) = self.kanaele.lock().map_err(|_| "Fernkanäle gesperrt")?.get(id) {
            let _ = tx.send(eingang);
        }
        Ok(())
    }

    fn vorschau(&mut self, e: &Value) -> Result<(), String> {
        let n = e["n"].as_u64();
        let profil = match e["id"].as_str().and_then(|id| self.drucker.get(id)) {
            Some(d) => d.profil.clone(),
            None => profil_basis(&json!({ "modell": e.get("modell").cloned().unwrap_or(json!("d530_pro")) }))?,
        };
        let etikett: Etikett = serde_json::from_value(e["etikett"].clone()).map_err(|f| format!("Etikett unlesbar: {f}"))?;
        let gefuellt = fuellen(&etikett, &e["werte"]);
        let bild = needalabel_kern::zeichnen::mit_dpi(profil.dpi as f32, || needalabel_kern::vorschaubild(&gefuellt.etikett, profil.modell));
        let png = als_png(&bild)?;
        self.melden(json!({
            "n": n,
            "meldung": "vorschau",
            "ok": gefuellt.fehler.is_empty(),
            "png": base64::engine::general_purpose::STANDARD.encode(png),
            "breite": bild.breite,
            "hoehe": bild.hoehe,
            "dpi": profil.dpi,
            "fehler": gefuellt.fehler,
            "warnungen": gefuellt.warnungen,
            "hinweise": gefuellt.hinweise,
        }));
        Ok(())
    }

    fn felder(&mut self, e: &Value) -> Result<(), String> {
        let etikett: Etikett = serde_json::from_value(e["etikett"].clone()).map_err(|f| format!("Etikett unlesbar: {f}"))?;
        let felder: Vec<Value> = serie::spalten(&etikett)
            .into_iter()
            .map(|s| {
                let art = match s.art {
                    serie::Spaltenart::Zeile => "text",
                    serie::Spaltenart::Auswahl(_) => "auswahl",
                    serie::Spaltenart::Haken => "haken",
                    serie::Spaltenart::Zeitpunkt => "zeitpunkt",
                    serie::Spaltenart::Bild => "bild",
                };
                json!({ "name": s.name, "art": art, "verwendung": s.verwendung, "erlaubt": s.erlaubt() })
            })
            .collect();
        self.melden(json!({ "n": e["n"].as_u64(), "meldung": "felder", "felder": felder, "beispielwerte": etikett.beispielwerte }));
        Ok(())
    }

    fn drucken(&mut self, id: &str, e: &Value) -> Result<(), String> {
        let n = e["n"].as_u64().ok_or("Druckauftrag ohne Nummer n")?;
        let etikett: Etikett = serde_json::from_value(e["etikett"].clone()).map_err(|f| format!("Etikett unlesbar: {f}"))?;
        let anzahl = e["anzahl"].as_u64().unwrap_or(1).clamp(1, serie::MAX_ANZAHL as u64) as u32;
        let titel = e["titel"].as_str().unwrap_or("needalabel").to_string();
        if let Some(saetze) = e.get("serie") {
            return self.serie_drucken(id, n, &etikett, titel, saetze, e["streng"].as_bool() == Some(true));
        }
        let gefuellt = fuellen(&etikett, &e["werte"]);
        // streng: Warnungen (Text abgeschnitten, Code schwer lesbar …) verhindern den Druck wie Fehler
        let streng = e["streng"].as_bool() == Some(true);
        if !gefuellt.fehler.is_empty() || (streng && !gefuellt.warnungen.is_empty()) {
            let gruende = if gefuellt.fehler.is_empty() { &gefuellt.warnungen } else { &gefuellt.fehler };
            self.melden(json!({
                "id": id, "n": n, "meldung": "druck", "ok": false,
                "text": format!("nicht gedruckt: {}", gruende.join("; ")),
                "fehler": gefuellt.fehler, "warnungen": gefuellt.warnungen,
            }));
            return Ok(());
        }
        let d = self.dienst(id)?;
        let profil = d.profil.clone();
        if !gefuellt.warnungen.is_empty() {
            if let Ok(mut w) = d.warnungen.lock() {
                w.insert(n, gefuellt.warnungen.clone());
            }
        }
        if let Ok(mut a) = d.auftraege.lock() {
            a.push_back(n);
        }
        d.dienst.as_ref().expect("eben gestartet").senden(Befehl::Drucken { etikett: gefuellt.etikett, profil, anzahl, titel });
        Ok(())
    }
}

impl Steuerung {
    /// Seriendruck: alle Datensätze prüfen, dann eine Serie an den Druckerdienst. Scheitert die Prüfung
    /// eines Datensatzes, wird nichts gedruckt.
    fn serie_drucken(&mut self, id: &str, n: u64, etikett: &Etikett, titel: String, saetze: &Value, streng: bool) -> Result<(), String> {
        let saetze = saetze.as_array().ok_or("serie muss eine Liste sein")?;
        if saetze.is_empty() {
            return Err("Seriendruck ohne Datensätze".into());
        }
        if saetze.len() > MAX_DATENSAETZE {
            return Err(format!("höchstens {MAX_DATENSAETZE} Datensätze je Seriendruck"));
        }
        let mut teile = Vec::with_capacity(saetze.len());
        let (mut fehler, mut warnungen) = (Vec::new(), Vec::new());
        for (i, s) in saetze.iter().enumerate() {
            let wo = match s["zeile"].as_u64() {
                Some(z) => format!("Zeile {z}"),
                None => format!("Datensatz {}", i + 1),
            };
            let g = serie::fuellen(etikett, &werte_aus(&s["werte"], HashMap::new()), None);
            fehler.extend(g.fehler.iter().map(|f| format!("{wo}: {f}")));
            warnungen.extend(g.warnungen.iter().map(|f| format!("{wo}: {f}")));
            let anzahl = s["anzahl"].as_u64().unwrap_or(1).clamp(1, serie::MAX_ANZAHL as u64) as u32;
            teile.push(Serienteil { etikett: g.etikett, anzahl });
        }
        if !fehler.is_empty() || (streng && !warnungen.is_empty()) {
            let gruende = if fehler.is_empty() { &warnungen } else { &fehler };
            self.melden(json!({
                "id": id, "n": n, "meldung": "druck", "ok": false,
                "text": format!("nicht gedruckt: {}", gruende.iter().take(5).cloned().collect::<Vec<_>>().join("; ")),
                "fehler": fehler, "warnungen": warnungen,
            }));
            return Ok(());
        }
        let d = self.dienst(id)?;
        let profil = d.profil.clone();
        if !warnungen.is_empty() {
            if let Ok(mut w) = d.warnungen.lock() {
                w.insert(n, warnungen.clone());
            }
        }
        let abbruch = Arc::new(AtomicBool::new(false));
        if let Ok(mut a) = d.abbrueche.lock() {
            a.insert(n, abbruch.clone());
        }
        if let Ok(mut a) = d.auftraege.lock() {
            a.push_back(n);
        }
        d.dienst.as_ref().expect("eben gestartet").senden(Befehl::Serie { teile, profil, titel, abbruch });
        Ok(())
    }

    fn abbrechen(&mut self, id: &str, e: &Value) -> Result<(), String> {
        let d = self.drucker.get(id).ok_or_else(|| format!("Drucker „{id}“ ist nicht angelegt"))?;
        let anzahl = d.abbrueche.lock().map(|a| a.values().map(|b| b.store(true, Ordering::Relaxed)).count()).unwrap_or(0);
        self.melden(json!({ "id": id, "n": e["n"].as_u64(), "meldung": "abbrechen", "ok": anzahl > 0, "anzahl": anzahl }));
        Ok(())
    }

    fn tabelle_lesen(&mut self, e: &Value) -> Result<(), String> {
        let n = e["n"].as_u64();
        let etikett: Etikett = serde_json::from_value(e["etikett"].clone()).map_err(|f| format!("Etikett unlesbar: {f}"))?;
        let daten = base64::engine::general_purpose::STANDARD
            .decode(e["daten"].as_str().unwrap_or(""))
            .map_err(|f| format!("Tabelle unlesbar: {f}"))?;
        let name = e["name"].as_str().unwrap_or("tabelle.csv");
        let mut t = mit_zwischendatei(n, &endung(name), |pfad| {
            std::fs::write(pfad, &daten).map_err(|f| format!("Zwischendatei: {f}"))?;
            tabelle::lesen(pfad)
        })?;
        // Werte der Tabelle selbst, bevor `zusatz` sie ergänzt
        let roh: Vec<Map<String, Value>> = t
            .zeilen
            .iter()
            .map(|z| {
                t.spalten
                    .iter()
                    .zip(z.iter().chain(std::iter::repeat(&String::new())))
                    .filter(|(s, _)| !s.trim().is_empty())
                    .map(|(s, w)| (s.clone(), json!(w)))
                    .collect()
            })
            .collect();
        let eigene = t.spalten.clone();
        let zusatz: Vec<(String, String)> =
            e["zusatz"].as_object().map(|z| z.iter().map(|(k, v)| (k.clone(), als_text(v))).collect()).unwrap_or_default();
        for (k, wert) in &zusatz {
            let j = match t.spalten.iter().position(|s| serie::schluessel(s) == serie::schluessel(k)) {
                Some(j) => j,
                None => {
                    t.spalten.push(k.clone());
                    t.spalten.len() - 1
                }
            };
            for zeile in &mut t.zeilen {
                if zeile.len() <= j {
                    zeile.resize(j + 1, String::new());
                }
                if zeile[j].trim().is_empty() {
                    zeile[j] = wert.clone();
                }
            }
        }
        let standard = e["anzahl"].as_u64().unwrap_or(1).clamp(1, serie::MAX_ANZAHL as u64) as u32;
        let beispiel = serie::beispiel_schluessel(&etikett);
        let mut saetze = serie::zusammenfuehren(&etikett, &t, standard, Some(&beispiel));
        let mut warnungen = t.warnungen.clone();
        if saetze.len() > MAX_DATENSAETZE {
            warnungen.push(format!("nur die ersten {MAX_DATENSAETZE} von {} Zeilen übernommen", saetze.len()));
            saetze.truncate(MAX_DATENSAETZE);
        }
        let datensaetze: Vec<Value> = saetze
            .iter()
            .map(|d| {
                json!({
                    "zeile": d.zeile, "werte": roh[d.index], "anzahl": d.anzahl, "druckbar": d.druckbar(), "beispiel": d.beispiel,
                    "fehler": d.gefuellt.fehler, "warnungen": d.gefuellt.warnungen,
                })
            })
            .collect();
        self.melden(json!({
            "n": n, "meldung": "tabelle", "ok": true,
            "spalten": eigene, "fehlend": serie::fehlende_spalten(&etikett, &t.spalten),
            "datensaetze": datensaetze, "warnungen": warnungen, "eingebettet": t.vorlagen_name,
            "zusatz": zusatz.iter().map(|(k, _)| k).collect::<Vec<_>>(),
        }));
        Ok(())
    }

    fn tabelle_vorlage(&mut self, e: &Value) -> Result<(), String> {
        let n = e["n"].as_u64();
        let etikett: Etikett = serde_json::from_value(e["etikett"].clone()).map_err(|f| format!("Etikett unlesbar: {f}"))?;
        if !serie::etikett_hat_platzhalter(&etikett) {
            return Err("Das Etikett hat keine Platzhalter {Name}, also nichts für eine Tabelle.".into());
        }
        let name = e["name"].as_str().unwrap_or("needalabel");
        let art = if e["art"].as_str() == Some("csv") { "csv" } else { "xlsx" };
        let daten = mit_zwischendatei(n, art, |pfad| {
            tabelle::vorlage_schreiben(pfad, &etikett, name)?;
            std::fs::read(pfad).map_err(|f| format!("Zwischendatei: {f}"))
        })?;
        self.melden(json!({
            "n": n, "meldung": "tabellenvorlage", "ok": true, "art": art,
            "daten": base64::engine::general_purpose::STANDARD.encode(daten),
        }));
        Ok(())
    }
}

/// Endung eines Dateinamens, nur Kleinbuchstaben und Ziffern (Rest landet im Fehler von `tabelle::lesen`)
fn endung(name: &str) -> String {
    let e = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    if !e.is_empty() && e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()) { e } else { "unbekannt".into() }
}

/// Der Kern liest und schreibt Tabellen als Dateien: kurz eine Zwischendatei, danach wieder weg
fn mit_zwischendatei<T>(n: Option<u64>, endung: &str, f: impl FnOnce(&PathBuf) -> Result<T, String>) -> Result<T, String> {
    let pfad = std::env::temp_dir().join(format!("needalabel-dienst-{}-{}.{endung}", std::process::id(), n.unwrap_or(0)));
    let ergebnis = f(&pfad);
    let _ = std::fs::remove_file(&pfad);
    ergebnis
}

/// Mengen aus dem Abschlusstext einer Serie des Kerns: „… 3 von 10 Datensätzen (5 Etiketten) …“
pub fn serienmengen(text: &str) -> Option<(u64, u64, u64)> {
    let (vorne, hinten) = text.split_once(" Datensätzen (")?;
    let mut w = vorne.rsplit(' ');
    let von: u64 = w.next()?.parse().ok()?;
    if w.next()? != "von" {
        return None;
    }
    let fertig: u64 = w.next()?.trim_start_matches('(').parse().ok()?;
    let etiketten: u64 = hinten.split(' ').next()?.parse().ok()?;
    Some((fertig, von, etiketten))
}

/// Platzhalter füllen; die Meldungen des Kerns sprechen von Tabellenspalten (Seriendruck),
/// hier kommen die Werte aus ioBroker
fn fuellen(etikett: &Etikett, werte: &Value) -> serie::Gefuellt {
    let beispiele = etikett.beispielwerte.iter().map(|(k, v)| (serie::schluessel(k), v.clone())).collect();
    let mut g = serie::fuellen(etikett, &werte_aus(werte, beispiele), None);
    for f in &mut g.fehler {
        if let Some(name) = f.strip_prefix("Spalte „").and_then(|r| r.strip_suffix("“ fehlt in der Tabelle")) {
            *f = format!("kein Wert für {{{name}}}");
        } else if f == "Bild: kein Dateiname in der Tabelle" {
            *f = "Bild: kein Dateiname".into();
        }
    }
    g
}

/// Werte für die Platzhalter: `basis` (Beispielwerte beim Einzeldruck), darüber die übergebenen
fn werte_aus(werte: &Value, mut aus: HashMap<String, String>) -> HashMap<String, String> {
    if let Some(w) = werte.as_object() {
        for (k, v) in w {
            aus.insert(serie::schluessel(k), als_text(v));
        }
    }
    aus
}

fn als_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        anders => anders.to_string(),
    }
}

/// Werkseinstellungen des Modells, ergänzt um die übergebenen Felder; Anschluss immer Bluetooth
/// mit Adresse (aus `adresse` oder `teil.anschluss.bluetooth_mac`)
pub fn profil_aus(teil: &Value, adresse: Option<&str>) -> Result<Geraeteprofil, String> {
    let mut profil = profil_basis(teil)?;
    profil.anschluss.art = Anschlussart::Bluetooth;
    if let Some(a) = adresse.filter(|a| !a.is_empty()) {
        profil.anschluss.bluetooth_mac = a.to_string();
    }
    if profil.anschluss.bluetooth_mac.is_empty() {
        return Err("Bluetooth-Adresse fehlt".into());
    }
    Ok(profil)
}

/// Werkseinstellungen des Modells, ergänzt um die übergebenen Felder (für die Vorschau genügt das)
fn profil_basis(teil: &Value) -> Result<Geraeteprofil, String> {
    let modell: Modell = match teil.get("modell") {
        Some(m) => serde_json::from_value(m.clone()).map_err(|_| format!("unbekanntes Modell {m}"))?,
        None => Modell::default(),
    };
    let mut basis = serde_json::to_value(modell.standardprofil()).map_err(|f| f.to_string())?;
    if let (Some(b), Some(t)) = (basis.as_object_mut(), teil.as_object()) {
        zusammenfuehren(b, t);
    }
    serde_json::from_value(basis).map_err(|f| format!("Profil unlesbar: {f}"))
}

fn zusammenfuehren(basis: &mut Map<String, Value>, teil: &Map<String, Value>) {
    for (k, v) in teil {
        match (basis.get_mut(k), v) {
            (Some(Value::Object(b)), Value::Object(t)) => zusammenfuehren(b, t),
            _ => {
                basis.insert(k.clone(), v.clone());
            }
        }
    }
}

fn als_png(bild: &needalabel_kern::raster::Bild1Bit) -> Result<Vec<u8>, String> {
    let mut grau = image::GrayImage::new(bild.breite as u32, bild.hoehe as u32);
    for (x, y, p) in grau.enumerate_pixels_mut() {
        p.0 = [if bild.ist_schwarz(x as usize, y as usize) { 0 } else { 255 }];
    }
    let mut png = Vec::new();
    grau.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).map_err(|f| format!("PNG: {f}"))?;
    Ok(png)
}

pub fn meldung_als_json(m: &Meldung) -> Value {
    match m {
        Meldung::Zustand(z) => json!({
            "meldung": "zustand",
            "stufe": match z.stufe {
                Stufe::Getrennt => "getrennt",
                Stufe::Laeuft => "verbindet",
                Stufe::Bereit => "bereit",
                Stufe::Warnung => "warnung",
                Stufe::Fehler => "fehler",
            },
            "text": z.text,
            "aktiv": z.aktiv,
        }),
        Meldung::Druckerdaten(d) => json!({ "meldung": "druckerdaten", "daten": d.as_deref().map(druckerdaten_als_json) }),
        Meldung::Fortschritt { text, anteil } => json!({ "meldung": "fortschritt", "text": text, "anteil": anteil }),
        Meldung::Info(text) => json!({ "meldung": "info", "text": text }),
        Meldung::Anschluss { modell, art } => json!({ "meldung": "anschluss", "modell": modell, "art": format!("{art:?}").to_lowercase() }),
        Meldung::AutoAus(minuten) => json!({ "meldung": "auto_aus", "minuten": minuten }),
        Meldung::Fertig(Ok(text)) => json!({ "meldung": "druck", "ok": true, "text": text }),
        Meldung::Fertig(Err(text)) => json!({ "meldung": "druck", "ok": false, "text": text }),
    }
}

fn druckerdaten_als_json(d: &Druckerdaten) -> Value {
    json!({
        "modell": d.modell,
        "seriennummer": d.seriennummer,
        "firmware": d.firmware,
        "hardware": d.hardware,
        "akku": d.akku,
        "papier": d.papier,
        "deckel_zu": d.deckel_zu,
        "rolle": d.rolle.as_ref().map(|r| json!({ "barcode": r.barcode, "gesamt": r.gesamt, "verbraucht": r.verbraucht })),
        "band": d.band.as_ref().map(|b| json!({ "breite_mm": b.breite_mm, "art": b.art, "farbe": b.farbe, "schrift": b.schrift })),
        "meldungen": d.meldungen,
    })
}
