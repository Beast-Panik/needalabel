//! Tests ohne Gerät: ein nachgebauter Clabel S1 beantwortet das Steuerprotokoll und sammelt den TSPL-Auftrag.

use std::io;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use needalabel_kern::clabel::{rahmen, Leser};
use needalabel_kern::dienst::Verbinder;
use needalabel_kern::transport::Verbindung;
use serde_json::{json, Value};

use crate::steuerung::{profil_aus, Steuerung, Weiter};

const ADRESSE: &str = "12:34:56:78:9A:BC";

/// Nachgebauter S1: bereit, Akku 80 %, nimmt alles außer Rahmen als TSPL an
struct ErsatzS1 {
    tspl: Arc<Mutex<Vec<u8>>>,
    ein: Leser,
    aus: Vec<u8>,
}

impl Verbindung for ErsatzS1 {
    fn senden(&mut self, daten: &[u8]) -> io::Result<()> {
        if daten.starts_with(&[0xDD, 0x00]) {
            self.ein.fuettern(daten);
            while let Some(a) = self.ein.naechster() {
                let antwort: Vec<u8> = match (a.gruppe, a.befehl) {
                    (0x01, 0x01) => vec![0],
                    (0x02, 0x01) => b"S1-CORE-99-Jun 26 2026 16:41:00".iter().copied().chain([0; 17]).collect(),
                    (0x05, 0x04) => {
                        let mut d = b"V1.2-20260626".to_vec();
                        d.resize(16, 0);
                        d.extend(b"S1-1A2B");
                        d.resize(48, 0);
                        d
                    }
                    (0x05, 0x06) => vec![80],
                    (0x05, 0x07) => vec![1],
                    (0x05, 0x11) => vec![0],
                    (0x05, 0x12) => vec![30],
                    _ => continue,
                };
                self.aus.extend(rahmen(a.gruppe, a.befehl | 0x80, &antwort));
            }
        } else {
            self.tspl.lock().unwrap().extend_from_slice(daten);
        }
        Ok(())
    }

    fn lesen(&mut self, _warten: Duration) -> io::Result<Vec<u8>> {
        Ok(std::mem::take(&mut self.aus))
    }
}

/// Steuerung mit Ersatz-S1; liefert die Meldungen und den gesammelten TSPL-Strom
fn aufbau() -> (Steuerung, mpsc::Receiver<Value>, Arc<Mutex<Vec<u8>>>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let tspl: Arc<Mutex<Vec<u8>>> = Arc::default();
    let fuer_verbinder = tspl.clone();
    let s = Steuerung::mit_verbinder(Arc::new(move |v| tx.lock().unwrap().send(v).unwrap()), move || -> Verbinder {
        let tspl = fuer_verbinder.clone();
        Box::new(move |p| {
            assert_eq!(p.anschluss.bluetooth_mac, ADRESSE);
            Ok(Box::new(ErsatzS1 { tspl: tspl.clone(), ein: Leser::default(), aus: Vec::new() }) as Box<dyn Verbindung>)
        })
    });
    (s, rx, tspl)
}

fn warten(rx: &mpsc::Receiver<Value>, passt: impl Fn(&Value) -> bool) -> Value {
    loop {
        let v = rx.recv_timeout(Duration::from_secs(10)).expect("Meldung kommt");
        if passt(&v) {
            return v;
        }
    }
}

fn etikett() -> Value {
    json!({
        "breite_mm": 50.0, "hoehe_mm": 30.0, "luecke_mm": 2.0,
        "objekte": [
            { "art": "text", "x_mm": 2.0, "y_mm": 2.0, "inhalt": "Temperatur {Temperatur}", "groesse_pt": 10.0 },
            { "art": "barcode", "x_mm": 2.0, "y_mm": 12.0, "inhalt": "{EAN}", "code": "ean13", "breite_mm": 30.0, "hoehe_mm": 8.0 }
        ],
        "beispielwerte": { "EAN": "4006381333931" }
    })
}

fn zeile(s: &mut Steuerung, v: Value) -> Weiter {
    s.zeile(&v.to_string())
}

#[test]
fn profil_aus_teilen_und_adresse() {
    let p = profil_aus(&json!({ "modell": "clabel_s1", "dichte": 10 }), Some(ADRESSE)).unwrap();
    assert_eq!((p.dpi, p.dichte, p.anschluss.spp_kanal), (203, 10, 1));
    assert_eq!(p.anschluss.bluetooth_mac, ADRESSE);
    assert!(profil_aus(&json!({ "modell": "clabel_s1" }), None).unwrap_err().contains("Adresse"));
    assert!(profil_aus(&json!({ "modell": "gibt_es_nicht" }), Some(ADRESSE)).is_err());
}

#[test]
fn unlesbare_zeilen_und_unbekannte_befehle_melden_fehler() {
    let (mut s, rx, _) = aufbau();
    assert_eq!(s.zeile("kein json"), Weiter::Ja);
    assert_eq!(rx.recv().unwrap()["meldung"], "fehler");
    zeile(&mut s, json!({ "befehl": "tanzen", "id": "a" }));
    assert!(rx.recv().unwrap()["text"].as_str().unwrap().contains("tanzen"));
    zeile(&mut s, json!({ "befehl": "abfragen", "id": "fehlt" }));
    assert!(rx.recv().unwrap()["text"].as_str().unwrap().contains("nicht angelegt"));
    assert_eq!(zeile(&mut s, json!({ "befehl": "ende" })), Weiter::Ende);
}

#[test]
fn vorschau_mit_werten_und_pruefung() {
    let (mut s, rx, _) = aufbau();
    zeile(&mut s, json!({ "befehl": "vorschau", "n": 7, "modell": "clabel_s1", "etikett": etikett(), "werte": { "Temperatur": "21,5 °C" } }));
    let v = rx.recv().unwrap();
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool()), (Some(7), Some(true)), "{v}");
    assert_eq!((v["breite"].as_u64(), v["hoehe"].as_u64(), v["dpi"].as_u64()), (Some(400), Some(240), Some(203)));
    let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, v["png"].as_str().unwrap()).unwrap();
    assert!(png.starts_with(b"\x89PNG"));

    // ohne Wert für {Temperatur}: Vorschau ja, aber mit Fehler
    zeile(&mut s, json!({ "befehl": "vorschau", "n": 8, "modell": "clabel_s1", "etikett": etikett() }));
    let v = rx.recv().unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["fehler"][0], "kein Wert für {Temperatur}", "{v}");
}

#[test]
fn drucken_fuellt_platzhalter_und_meldet_mit_nummer() {
    let (mut s, rx, tspl) = aufbau();
    zeile(&mut s, json!({ "befehl": "drucker", "id": "s1", "profil": { "modell": "clabel_s1" }, "adresse": ADRESSE }));
    assert_eq!(warten(&rx, |v| v["meldung"] == "drucker")["ok"], true);

    // fehlender Wert: wird nicht gedruckt, nichts geht an den Drucker
    zeile(&mut s, json!({ "befehl": "drucken", "n": 1, "id": "s1", "etikett": etikett() }));
    let v = warten(&rx, |v| v["meldung"] == "druck");
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool()), (Some(1), Some(false)), "{v}");
    assert!(tspl.lock().unwrap().is_empty());

    zeile(&mut s, json!({ "befehl": "drucken", "n": 2, "id": "s1", "etikett": etikett(), "werte": { "Temperatur": 21.5 }, "anzahl": 3 }));
    let v = warten(&rx, |v| v["meldung"] == "druck");
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool(), v["id"].as_str()), (Some(2), Some(true), Some("s1")), "{v}");
    let gesendet = String::from_utf8_lossy(&tspl.lock().unwrap()).into_owned();
    assert!(gesendet.contains("SIZE 50 mm,30 mm\r\n"), "{}", &gesendet[..80]);
    assert!(gesendet.contains("BITMAP 0,0,50,80,3,"), "gepackt wie die Hersteller-App");
    assert!(gesendet.ends_with("PRINT 3,1\r\n"));

    zeile(&mut s, json!({ "befehl": "trennen", "id": "s1" }));
    assert_eq!(zeile(&mut s, json!({ "befehl": "ende" })), Weiter::Ende);
}

#[test]
fn abfragen_liefert_info() {
    let (mut s, rx, _) = aufbau();
    zeile(&mut s, json!({ "befehl": "abfragen", "id": "s1", "modell": "clabel_s1", "adresse": ADRESSE }));
    let v = warten(&rx, |v| v["meldung"] == "info");
    assert_eq!(v["id"], "s1");
    assert!(v["text"].as_str().unwrap().contains("Akku 80 %"), "{v}");
}

#[test]
fn felder_des_etiketts() {
    let (mut s, rx, _) = aufbau();
    zeile(&mut s, json!({ "befehl": "felder", "n": 3, "etikett": etikett() }));
    let v = rx.recv().unwrap();
    assert_eq!((v["meldung"].as_str(), v["n"].as_u64()), (Some("felder"), Some(3)), "{v}");
    let namen: Vec<&str> = v["felder"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(namen, ["Temperatur", "EAN"]);
    assert_eq!(v["beispielwerte"]["EAN"], "4006381333931");
}

#[test]
fn seriendruck_eine_verbindung_mit_mengen() {
    let (mut s, rx, tspl) = aufbau();
    zeile(&mut s, json!({ "befehl": "drucker", "id": "s1", "profil": { "modell": "clabel_s1" }, "adresse": ADRESSE }));
    warten(&rx, |v| v["meldung"] == "drucker");

    // fehlender Wert in einem Datensatz: nichts wird gedruckt, die Zeile steht im Fehler
    let serie = json!([
        { "werte": { "Temperatur": "20 °C", "EAN": "4006381333931" }, "zeile": 2 },
        { "werte": { "Temperatur": "21 °C" }, "zeile": 3 }
    ]);
    zeile(&mut s, json!({ "befehl": "drucken", "n": 4, "id": "s1", "etikett": etikett(), "serie": serie }));
    let v = warten(&rx, |v| v["meldung"] == "druck");
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool()), (Some(4), Some(false)), "{v}");
    assert!(v["text"].as_str().unwrap().contains("Zeile 3"), "{v}");
    assert!(tspl.lock().unwrap().is_empty());

    let serie = json!([
        { "werte": { "Temperatur": "20 °C", "EAN": "4006381333931" }, "anzahl": 2 },
        { "werte": { "Temperatur": "21 °C", "EAN": "4006381333931" } }
    ]);
    zeile(&mut s, json!({ "befehl": "drucken", "n": 5, "id": "s1", "etikett": etikett(), "serie": serie, "titel": "Probe" }));
    let v = warten(&rx, |v| v["meldung"] == "druck");
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool()), (Some(5), Some(true)), "{v}");
    assert_eq!((v["datensaetze"].as_u64(), v["von"].as_u64(), v["etiketten"].as_u64()), (Some(2), Some(2), Some(3)), "{v}");
    let gesendet = String::from_utf8_lossy(&tspl.lock().unwrap()).into_owned();
    assert_eq!(gesendet.matches("PRINT ").count(), 2, "{gesendet}");
    assert!(gesendet.contains("PRINT 2,1\r\n"));

    // nichts läuft mehr: Abbrechen trifft nichts
    zeile(&mut s, json!({ "befehl": "abbrechen", "n": 6, "id": "s1" }));
    let v = warten(&rx, |v| v["meldung"] == "abbrechen");
    assert_eq!((v["ok"].as_bool(), v["anzahl"].as_u64()), (Some(false), Some(0)));
}

#[test]
fn tabelle_lesen_und_vorlage_schreiben() {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let (mut s, rx, _) = aufbau();
    let csv = "Temperatur;EAN;Anzahl\r\n21,5 °C;4006381333931;2\r\n22 °C;123;\r\n";
    zeile(&mut s, json!({ "befehl": "tabelle_lesen", "n": 8, "etikett": etikett(), "name": "Liste.CSV", "daten": b64.encode(csv) }));
    let v = warten(&rx, |v| v["n"] == 8);
    assert_eq!(v["meldung"], "tabelle", "{v}");
    assert_eq!(v["spalten"], json!(["Temperatur", "EAN", "Anzahl"]));
    assert_eq!(v["fehlend"], json!([]));
    let d = v["datensaetze"].as_array().unwrap();
    assert_eq!(d.len(), 2);
    assert_eq!((d[0]["zeile"].as_u64(), d[0]["anzahl"].as_u64(), d[0]["druckbar"].as_bool()), (Some(2), Some(2), Some(true)));
    assert_eq!(d[0]["werte"]["Temperatur"], "21,5 °C");
    assert_eq!(d[1]["druckbar"], false, "ungültige EAN: {}", d[1]);
    assert!(!d[1]["fehler"].as_array().unwrap().is_empty());

    // Spalte fehlt, unbekanntes Format
    zeile(&mut s, json!({ "befehl": "tabelle_lesen", "n": 9, "etikett": etikett(), "name": "x.csv", "daten": b64.encode("Temperatur\r\n20\r\n") }));
    assert_eq!(warten(&rx, |v| v["n"] == 9)["fehlend"], json!(["EAN"]));
    // fehlende Spalte und leere Zellen füllt zusatz, die Werte der Tabelle bleiben roh
    let csv = "Temperatur;EAN\r\n20;\r\n21;4006381333931\r\n";
    zeile(&mut s, json!({ "befehl": "tabelle_lesen", "n": 14, "etikett": etikett(), "name": "x.csv", "daten": b64.encode(csv), "zusatz": { "ean": "4006381333931", "Ort": "Lager" } }));
    let v = warten(&rx, |v| v["n"] == 14);
    assert_eq!((v["fehlend"].clone(), v["zusatz"].clone()), (json!([]), json!(["Ort", "ean"])), "{v}");
    let d = v["datensaetze"].as_array().unwrap();
    assert!(d.iter().all(|d| d["druckbar"] == true), "{v}");
    assert_eq!(d[0]["werte"], json!({ "Temperatur": "20", "EAN": "" }));
    assert_eq!(v["spalten"], json!(["Temperatur", "EAN"]), "nur die Spalten der Tabelle");
    zeile(&mut s, json!({ "befehl": "tabelle_lesen", "n": 10, "etikett": etikett(), "name": "x.pages", "daten": "" }));
    assert_eq!(warten(&rx, |v| v["n"] == 10)["meldung"], "fehler");

    zeile(&mut s, json!({ "befehl": "tabelle_vorlage", "n": 11, "etikett": etikett(), "art": "csv" }));
    let v = warten(&rx, |v| v["n"] == 11);
    let text = String::from_utf8(b64.decode(v["daten"].as_str().unwrap()).unwrap()).unwrap();
    assert!(text.contains("Temperatur") && text.contains("EAN"), "{text}");
    zeile(&mut s, json!({ "befehl": "tabelle_vorlage", "n": 12, "etikett": etikett(), "name": "Probe" }));
    let v = warten(&rx, |v| v["n"] == 12);
    assert_eq!(v["art"], "xlsx");
    assert!(b64.decode(v["daten"].as_str().unwrap()).unwrap().starts_with(b"PK"));

    let ohne = json!({ "breite_mm": 50.0, "hoehe_mm": 30.0, "objekte": [{ "art": "text", "x_mm": 1.0, "y_mm": 1.0, "inhalt": "fest" }] });
    zeile(&mut s, json!({ "befehl": "tabelle_vorlage", "n": 13, "etikett": ohne }));
    assert_eq!(warten(&rx, |v| v["n"] == 13)["meldung"], "fehler");
}

#[test]
fn serienmengen_aus_den_texten_des_kerns() {
    use crate::steuerung::serienmengen;
    assert_eq!(serienmengen("Probe: 12 von 12 Datensätzen (24 Etiketten) an den Drucker übertragen"), Some((12, 12, 24)));
    assert_eq!(serienmengen("Probe: abgebrochen – 1 von 3 Datensätzen (1 Etikett) übertragen"), Some((1, 3, 1)));
    assert_eq!(serienmengen("Probe: Datensatz 2 – Papier leer (1 von 3 Datensätzen (2 Etiketten) fertig)"), Some((1, 3, 2)));
    assert_eq!(serienmengen("Probe an den Drucker übertragen"), None);
}

#[test]
fn warnungen_im_auftrag_und_streng_als_fehler() {
    let (mut s, rx, tspl) = aufbau();
    zeile(&mut s, json!({ "befehl": "drucker", "id": "s1", "profil": { "modell": "clabel_s1" }, "adresse": ADRESSE }));
    warten(&rx, |v| v["meldung"] == "drucker");
    // Text passt nicht ins Feld: Warnung, kein Fehler
    let et = json!({
        "breite_mm": 50.0, "hoehe_mm": 30.0, "luecke_mm": 2.0,
        "objekte": [{ "art": "text", "x_mm": 2.0, "y_mm": 2.0, "inhalt": "{Inhalt}", "groesse_pt": 12.0,
            "feld_breite_mm": 8.0, "feld_hoehe_mm": 4.0, "min_groesse_pt": 12.0 }]
    });
    let werte = json!({ "Inhalt": "Ein viel zu langer Text für dieses kleine Feld" });

    zeile(&mut s, json!({ "befehl": "drucken", "n": 20, "id": "s1", "etikett": et, "werte": werte, "streng": true }));
    let v = warten(&rx, |v| v["meldung"] == "druck");
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool()), (Some(20), Some(false)), "{v}");
    assert!(v["text"].as_str().unwrap().contains("passt nicht"), "{v}");
    assert!(tspl.lock().unwrap().is_empty());

    zeile(&mut s, json!({ "befehl": "drucken", "n": 21, "id": "s1", "etikett": et, "werte": werte }));
    let v = warten(&rx, |v| v["meldung"] == "druck");
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool()), (Some(21), Some(true)), "{v}");
    assert!(v["warnungen"][0].as_str().unwrap().contains("passt nicht"), "{v}");

    // Serie: streng prüft alle Datensätze
    let serie = json!([{ "werte": { "Inhalt": "kurz" } }, { "werte": werte, "zeile": 3 }]);
    zeile(&mut s, json!({ "befehl": "drucken", "n": 22, "id": "s1", "etikett": et, "serie": serie, "streng": true }));
    let v = warten(&rx, |v| v["meldung"] == "druck");
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool()), (Some(22), Some(false)), "{v}");
    assert!(v["text"].as_str().unwrap().contains("Zeile 3"), "{v}");
}

/// Spielt die Gegenstelle des Fernwegs (Display mit Durchreiche): beantwortet `fern_*` mit einem Ersatz-S1,
/// bis eine Meldung kommt, auf die `ende` passt. Merkt sich die Meldungen des Fernwegs.
fn fern_pumpen(s: &mut Steuerung, rx: &mpsc::Receiver<Value>, s1: &mut ErsatzS1, weg: &mut Vec<Value>, ende: impl Fn(&Value) -> bool) -> Value {
    use base64::Engine;
    loop {
        let v = rx.recv_timeout(Duration::from_secs(10)).expect("Meldung kommt");
        let antwort = |s: &mut Steuerung| zeile(s, json!({ "befehl": "fern_antwort", "id": v["id"], "anfrage": v["anfrage"], "ok": true }));
        match v["meldung"].as_str().unwrap_or("") {
            "fern_verbinden" => {
                weg.push(v.clone());
                antwort(s);
            }
            "fern_senden" => {
                let t = v["daten"].as_str().unwrap();
                assert!(!t.contains(['=', '+', '/']), "base64url ohne Auffüllung: {t}");
                let daten = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(t).unwrap();
                assert!(daten.len() <= needalabel_kern::fern::HOECHSTENS_JE_BLOCK);
                s1.senden(&daten).unwrap();
                weg.push(json!({ "meldung": "fern_senden", "laenge": daten.len() }));
                antwort(s);
                let zurueck = s1.lesen(Duration::ZERO).unwrap();
                if !zurueck.is_empty() {
                    // herein auch im gewöhnlichen Base64
                    let daten = base64::engine::general_purpose::STANDARD.encode(zurueck);
                    zeile(s, json!({ "befehl": "fern_empfang", "id": v["id"], "daten": daten }));
                }
            }
            "fern_trennen" => weg.push(v.clone()),
            _ if ende(&v) => return v,
            _ => {}
        }
    }
}

#[test]
fn fernweg_abfragen_und_drucken_ueber_die_gegenstelle() {
    let (mut s, rx, direkt) = aufbau();
    let tspl: Arc<Mutex<Vec<u8>>> = Arc::default();
    let mut s1 = ErsatzS1 { tspl: tspl.clone(), ein: Leser::default(), aus: Vec::new() };
    let mut weg = Vec::new();

    zeile(&mut s, json!({ "befehl": "drucker", "id": "s1", "profil": { "modell": "clabel_s1" }, "adresse": ADRESSE, "weg": "funk" }));
    assert!(warten(&rx, |v| v["meldung"] == "fehler")["text"].as_str().unwrap().contains("funk"));
    zeile(&mut s, json!({ "befehl": "drucker", "id": "s1", "profil": { "modell": "clabel_s1" }, "adresse": ADRESSE, "weg": "fern" }));
    assert_eq!(warten(&rx, |v| v["meldung"] == "drucker")["ok"], true);

    zeile(&mut s, json!({ "befehl": "abfragen", "id": "s1" }));
    let v = fern_pumpen(&mut s, &rx, &mut s1, &mut weg, |v| v["meldung"] == "info");
    assert!(v["text"].as_str().unwrap().contains("Akku 80 %"), "{v}");
    let verbinden = &weg[0];
    assert_eq!((verbinden["meldung"].as_str(), verbinden["anfrage"].as_u64()), (Some("fern_verbinden"), Some(1)));
    assert_eq!((verbinden["art"].as_str(), verbinden["modell"].as_str(), verbinden["adresse"].as_str()), (Some("ble"), Some("clabel_s1"), Some(ADRESSE)));
    assert_eq!(verbinden["bevorzugt"][0]["schreiben"], "49535343-8841-43f4-a8d4-ecbe34729bb3");
    assert_eq!(verbinden["bevorzugt"][0]["melden"], "49535343-1e4d-4bd9-ba61-23c647249616");
    assert_eq!(verbinden["abstand_ms"], 20, "S1 über LE mit Pause je Stück");

    zeile(&mut s, json!({ "befehl": "drucken", "n": 7, "id": "s1", "etikett": etikett(), "werte": { "Temperatur": 21.5 } }));
    let v = fern_pumpen(&mut s, &rx, &mut s1, &mut weg, |v| v["meldung"] == "druck");
    assert_eq!((v["n"].as_u64(), v["ok"].as_bool()), (Some(7), Some(true)), "{v}");
    let gesendet = String::from_utf8_lossy(&tspl.lock().unwrap()).into_owned();
    assert!(gesendet.ends_with("PRINT 1,1\r\n"), "{}", &gesendet[gesendet.len().saturating_sub(40)..]);
    // gepackt (BITMAP Modus 3) statt 12 KB roh: über LE wie die Hersteller-App
    assert!(gesendet.contains("BITMAP 0,0,50,80,3,"));
    assert!(tspl.lock().unwrap().len() < 4096, "{} Byte", tspl.lock().unwrap().len());
    // die kurze Verbindung wird nach der Fertig-Meldung getrennt
    if !weg.last().is_some_and(|w| w["meldung"] == "fern_trennen") {
        warten(&rx, |v| v["meldung"] == "fern_trennen");
    }
    // über den direkten Weg ging nichts
    assert!(direkt.lock().unwrap().is_empty());
}

#[test]
fn fernweg_ablehnung_und_wechsel_zurueck() {
    let (mut s, rx, direkt) = aufbau();
    zeile(&mut s, json!({ "befehl": "drucker", "id": "s1", "profil": { "modell": "clabel_s1" }, "adresse": ADRESSE, "weg": "fern" }));
    zeile(&mut s, json!({ "befehl": "abfragen", "id": "s1" }));
    let v = warten(&rx, |v| v["meldung"] == "fern_verbinden");
    // verspätete Nachrichten ohne Bezug stören nicht
    zeile(&mut s, json!({ "befehl": "fern_empfang", "id": "anderer", "daten": "3QA" }));
    zeile(&mut s, json!({ "befehl": "fern_antwort", "id": "s1", "anfrage": v["anfrage"], "ok": false, "fehler": "Gerät nicht kürzlich gefunden, bitte neu suchen" }));
    let v = warten(&rx, |v| v["meldung"] == "zustand" && v["text"].as_str().is_some_and(|t| t.contains("kürzlich")));
    assert_eq!(v["id"], "s1");

    // ohne Adresse geht es nur auf dem Fernweg
    zeile(&mut s, json!({ "befehl": "drucker", "id": "b1", "profil": { "modell": "b1" }, "weg": "fern" }));
    assert_eq!(warten(&rx, |v| v["meldung"] == "drucker")["id"], "b1");
    zeile(&mut s, json!({ "befehl": "drucker", "id": "b2", "profil": { "modell": "b1" } }));
    assert!(warten(&rx, |v| v["meldung"] == "fehler")["text"].as_str().unwrap().contains("Adresse"));

    // zurück auf direkt: der nächste Auftrag nimmt wieder den eigenen Verbinder
    zeile(&mut s, json!({ "befehl": "drucker", "id": "s1", "profil": { "modell": "clabel_s1" }, "adresse": ADRESSE, "weg": "direkt" }));
    zeile(&mut s, json!({ "befehl": "drucken", "n": 1, "id": "s1", "etikett": etikett(), "werte": { "Temperatur": 1 } }));
    assert_eq!(warten(&rx, |v| v["meldung"] == "druck")["ok"], true);
    assert!(!direkt.lock().unwrap().is_empty());
}
