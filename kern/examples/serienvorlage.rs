//! Beispiel-Etikett mit Text-, Code-, QR- und Bildspalte als Excel-/CSV-Vorlage schreiben.
//!
//!   cargo run -p labelstudio-kern --example serienvorlage -- ZIEL.xlsx|ZIEL.csv [ETIKETT.json]
//!
//! Mit ETIKETT.json wird das Etikett zusätzlich als Labelstudio-Datei gespeichert.
use labelstudio_kern::etikett::{
    BarcodeObjekt, BildObjekt, Bilddarstellung, Codeart, Etikett, Fehlerkorrektur, Objekt, QrObjekt, RahmenObjekt,
    TextObjekt,
};
use labelstudio_kern::{serie, tabelle};

fn main() {
    let arg: Vec<String> = std::env::args().skip(1).collect();
    let ziel = arg.first().expect("Aufruf: serienvorlage ZIEL.xlsx|ZIEL.csv [ETIKETT.json]");
    let mut e = Etikett::leer(100.0, 50.0, 3.0);
    e.objekte.push(Objekt::Rahmen(RahmenObjekt { x_mm: 1.5, y_mm: 1.5, breite_mm: 97.0, hoehe_mm: 47.0, staerke_mm: 0.4, merkmale: Default::default() }));
    e.objekte.push(Objekt::Text(TextObjekt {
        x_mm: 4.0,
        y_mm: 4.0,
        inhalt: "Schraube M4 × 20".into(),
        groesse_pt: 16.0,
        fett: true,
        feld_breite_mm: Some(62.0),
        feld_hoehe_mm: Some(14.0),
        ..TextObjekt::default()
    }));
    serie::als_spalte(&mut e, 1, "Artikel");
    e.objekte.push(Objekt::Barcode(BarcodeObjekt {
        x_mm: 4.0,
        y_mm: 30.0,
        inhalt: "4006381333931".into(),
        code: Codeart::Code128,
        breite_mm: 62.0,
        hoehe_mm: 10.0,
        klartext: true,
        drehung: 0,
        merkmale: Default::default(),
    }));
    serie::als_spalte(&mut e, 2, "Nummer");
    let mut q = QrObjekt::text(70.0, 4.0, "", 26.0, Fehlerkorrektur::M);
    q.typ = "url".into();
    q.felder.insert("url".into(), "https://example.org/artikel/4711".into());
    e.objekte.push(Objekt::QrCode(q));
    serie::qr_felder_als_spalten(&mut e, 3);
    e.objekte.push(Objekt::Bild(BildObjekt {
        x_mm: 76.0,
        y_mm: 33.0,
        breite_mm: 14.0,
        hoehe_mm: 14.0,
        daten: String::new(),
        datei: "{Symbol}".into(),
        darstellung: Bilddarstellung::Strich,
        seitenverhaeltnis: true,
        seite: 0,
        drehung: 0,
        merkmale: Default::default(),
    }));
    tabelle::vorlage_schreiben(std::path::Path::new(ziel), &e, "Lager").unwrap();
    if let Some(json) = arg.get(1) {
        std::fs::write(json, e.als_json()).unwrap();
    }
    println!("{ziel}: Spalten {:?}", serie::spalten(&e).iter().map(|c| c.name.clone()).collect::<Vec<_>>());
}
