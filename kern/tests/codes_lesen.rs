//! Gegenprobe: Barcodes und QR-Codes so zeichnen und rastern wie für den Druck,
//! dann mit einem unabhängigen Leser (rxing, Nachbau von ZXing) zurücklesen.

use labelstudio_kern::etikett::{BarcodeObjekt, Codeart, Etikett, Fehlerkorrektur, Objekt, QrObjekt};
use rxing::helpers::detect_in_luma;
use rxing::BarcodeFormat;

fn lesen(e: &Etikett, format: BarcodeFormat) -> Result<String, String> {
    let bild = labelstudio_kern::vorschaubild(e, labelstudio_kern::profil::Modell::D530Pro);
    let b = &bild;
    let luma: Vec<u8> = (0..b.hoehe)
        .flat_map(|y| (0..b.breite).map(move |x| if b.ist_schwarz(x, y) { 0 } else { 255 }))
        .collect();
    detect_in_luma(luma, b.breite as u32, b.hoehe as u32, Some(format))
        .map(|r| r.getText().to_string())
        .map_err(|e| format!("{e:?}"))
}

fn strichcode(code: Codeart, inhalt: &str, breite_mm: f32) -> Etikett {
    let mut e = Etikett::leer(breite_mm + 30.0, 40.0, 3.0);
    e.objekte.push(Objekt::Barcode(BarcodeObjekt {
        x_mm: 15.0,
        y_mm: 8.0,
        inhalt: inhalt.into(),
        code,
        breite_mm,
        hoehe_mm: 15.0,
        klartext: true,
        drehung: 0,
        merkmale: Default::default(),
    }));
    e
}

fn qr(inhalt: &str, groesse_mm: f32, fehlerkorrektur: Fehlerkorrektur) -> Etikett {
    let mut e = Etikett::leer(groesse_mm + 20.0, groesse_mm + 20.0, 3.0);
    e.objekte.push(Objekt::QrCode(QrObjekt::text(10.0, 10.0, inhalt, groesse_mm, fehlerkorrektur)));
    e
}

#[test]
fn code128_wird_gelesen() {
    for (inhalt, breite) in [
        ("LABELSTUDIO", 60.0),
        ("Versand 2026-11-29 / Kiste 7", 90.0),
        ("1234567890", 40.0),
        ("Ab-12345678x", 60.0),
        ("12345", 30.0),
    ] {
        let e = strichcode(Codeart::Code128, inhalt, breite);
        assert_eq!(lesen(&e, BarcodeFormat::CODE_128).as_deref(), Ok(inhalt), "{inhalt}");
    }
}

#[test]
fn ean_und_code39_werden_gelesen() {
    let e = strichcode(Codeart::Ean13, "400638133393", 40.0);
    assert_eq!(lesen(&e, BarcodeFormat::EAN_13).as_deref(), Ok("4006381333931"));
    let e = strichcode(Codeart::Ean13, "4006381333931", 40.0);
    assert_eq!(lesen(&e, BarcodeFormat::EAN_13).as_deref(), Ok("4006381333931"));
    let e = strichcode(Codeart::Ean8, "9638507", 30.0);
    assert_eq!(lesen(&e, BarcodeFormat::EAN_8).as_deref(), Ok("96385074"));
    let e = strichcode(Codeart::Code39, "LABEL-39", 60.0);
    assert_eq!(lesen(&e, BarcodeFormat::CODE_39).as_deref(), Ok("LABEL-39"));
}

#[test]
fn qr_wird_gelesen() {
    for (inhalt, groesse, fk) in [
        ("Labelstudio", 20.0, Fehlerkorrektur::M),
        ("https://example.org/etikett?nr=42", 25.0, Fehlerkorrektur::Q),
        ("Äpfel, Öl, Übermaß, Größe", 25.0, Fehlerkorrektur::M),
        ("WIFI:T:WPA;S:Gast;P:geheim123;;", 15.0, Fehlerkorrektur::L),
        ("BEGIN:VCARD\nVERSION:3.0\nN:Muster;Erika\nTEL:+49301234567\nEND:VCARD", 30.0, Fehlerkorrektur::H),
    ] {
        let e = qr(inhalt, groesse, fk);
        assert_eq!(lesen(&e, BarcodeFormat::QR_CODE).as_deref(), Ok(inhalt), "{inhalt}");
    }
}

#[test]
fn qr_mit_inhaltstyp_wird_gelesen() {
    for (typ, paare) in [
        ("wlan", vec![("ssid", "Gäste;Netz"), ("passwort", "geheim:12345"), ("sicherheit", "WPA")]),
        ("girocode", vec![("empfaenger", "Jürgen Müller"), ("iban", "DE89 3704 0044 0532 0130 00"), ("betrag", "12,50"), ("zweck", "Rechnung 42")]),
        ("termin", vec![("titel", "Feier"), ("beginn", "24.12.2026 18:30"), ("ort", "Berlin, Mitte")]),
    ] {
        let mut q = QrObjekt::text(10.0, 10.0, "", 30.0, Fehlerkorrektur::M);
        q.typ = typ.into();
        q.felder = paare.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let erwartet = labelstudio_kern::qrdaten::inhalt_von(&q).expect("gültige Eingaben");
        let mut e = Etikett::leer(50.0, 50.0, 3.0);
        e.objekte.push(Objekt::QrCode(q));
        assert_eq!(lesen(&e, BarcodeFormat::QR_CODE), Ok(erwartet), "{typ}");
    }
}
