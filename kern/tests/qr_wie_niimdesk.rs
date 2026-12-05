//! Abgleich mit niimdesk (`render/qrdata.py`): gleiche Eingaben ergeben denselben QR-Inhalt.
//! Die erwarteten Inhalte in `daten/qr_wie_niimdesk.json` hat die Python-Fassung erzeugt.

use std::collections::BTreeMap;

use labelstudio_kern::qrdaten;

#[test]
fn inhalte_wie_niimdesk() {
    let faelle: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("daten/qr_wie_niimdesk.json")).expect("Testdaten");
    for fall in &faelle {
        let typ = fall["typ"].as_str().unwrap();
        let felder: BTreeMap<String, String> = serde_json::from_value(fall["felder"].clone()).unwrap();
        let erwartet = fall["erwartet"].as_str().unwrap();
        let ist = qrdaten::typ(typ).expect("Typ bekannt").inhalt(&felder);
        assert_eq!(ist.as_deref(), Ok(erwartet), "{typ}: {felder:?}");
    }
    assert_eq!(faelle.len(), 16);
}
