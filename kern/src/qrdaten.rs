//! QR-Inhaltstypen (Kontakt, WLAN, Überweisung …) mit Eingabefeldern, Prüfung und Kodierung.
//!
//! Inhaltlich übernommen aus niimdesk (`render/qrdata.py`, MIT). Formate:
//! vCard 3.0 (RFC 2426), MeCard (NTT Docomo), WLAN (ZXing-Schema „WIFI:“), mailto/tel/geo-URIs,
//! SMSTO, wa.me-Links, iCalendar VEVENT, EPC069-12 „GiroCode“ (SEPA-Überweisung, Version 002).

use std::collections::BTreeMap;

use crate::etikett::Fehlerkorrektur;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Feldart {
    Zeile,
    Mehrzeilig,
    Passwort,
    /// (Anzeige, gespeicherter Wert)
    Auswahl(&'static [(&'static str, &'static str)]),
    /// Wert „1“ oder „0“
    Haken,
    /// „TT.MM.JJJJ HH:MM“ oder ISO
    Zeitpunkt,
}

#[derive(Clone, Copy, Debug)]
pub struct Feld {
    pub schluessel: &'static str,
    pub beschriftung: &'static str,
    pub art: Feldart,
    pub platzhalter: &'static str,
    pub standard: &'static str,
}

const fn f(schluessel: &'static str, beschriftung: &'static str) -> Feld {
    Feld { schluessel, beschriftung, art: Feldart::Zeile, platzhalter: "", standard: "" }
}

const fn fp(schluessel: &'static str, beschriftung: &'static str, platzhalter: &'static str) -> Feld {
    Feld { schluessel, beschriftung, art: Feldart::Zeile, platzhalter, standard: "" }
}

const fn fa(schluessel: &'static str, beschriftung: &'static str, art: Feldart) -> Feld {
    Feld { schluessel, beschriftung, art, platzhalter: "", standard: "" }
}

/// Feldwerte mit Standardwerten, außer mehrzeiligem Text ohne Leerraum am Rand.
pub type Werte = BTreeMap<&'static str, String>;

pub struct QrTyp {
    pub schluessel: &'static str,
    pub titel: &'static str,
    pub felder: &'static [Feld],
    /// Feld für die Kurzbeschreibung in der Objektliste
    pub kurz: &'static str,
    /// vorgeschriebene Fehlerkorrektur (GiroCode: M)
    pub fehlerkorrektur: Option<Fehlerkorrektur>,
    pub hinweis: &'static str,
    pruefen: fn(&Werte) -> Result<(), String>,
    kodieren: fn(&Werte) -> Result<String, String>,
}

impl QrTyp {
    pub fn werte(&self, felder: &BTreeMap<String, String>) -> Werte {
        self.felder
            .iter()
            .map(|f| {
                let w = felder.get(f.schluessel).map(String::as_str).unwrap_or(f.standard);
                let w = if f.art == Feldart::Mehrzeilig { w.to_string() } else { w.trim().to_string() };
                (f.schluessel, w)
            })
            .collect()
    }

    /// Geprüfter Inhalt des QR-Codes.
    pub fn inhalt(&self, felder: &BTreeMap<String, String>) -> Result<String, String> {
        let w = self.werte(felder);
        (self.pruefen)(&w)?;
        (self.kodieren)(&w)
    }
}

fn w<'a>(werte: &'a Werte, k: &str) -> &'a str {
    werte.get(k).map(String::as_str).unwrap_or("")
}

// ------------------------------------------------------------------ Hilfen

fn maskieren(wert: &str, sonder: &str) -> String {
    let mut aus = String::with_capacity(wert.len());
    for c in wert.chars() {
        if c == '\\' || sonder.contains(c) {
            aus.push('\\');
        }
        aus.push(c);
    }
    aus
}

fn vcard_maskieren(wert: &str) -> String {
    maskieren(wert, ",;").replace("\r\n", "\\n").replace('\n', "\\n")
}

/// Prozent-Kodierung wie Pythons `urllib.parse.quote` (sicher: Buchstaben, Ziffern, `_.-~/`).
fn url_kodieren(wert: &str) -> String {
    let mut aus = String::new();
    for b in wert.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~/".contains(&b) {
            aus.push(b as char);
        } else {
            aus.push_str(&format!("%{b:02X}"));
        }
    }
    aus
}

/// Nur Ziffern und ein führendes +.
fn telefon(wert: &str) -> String {
    let ziffern: String = wert.chars().filter(char::is_ascii_digit).collect();
    if wert.trim().starts_with('+') {
        format!("+{ziffern}")
    } else {
        ziffern
    }
}

fn pflicht(werte: &Werte, felder: &[(&str, &str)]) -> Result<(), String> {
    let fehlt: Vec<&str> = felder.iter().filter(|(k, _)| w(werte, k).is_empty()).map(|(_, b)| *b).collect();
    if fehlt.is_empty() {
        Ok(())
    } else {
        Err(format!("Bitte ausfüllen: {}", fehlt.join(", ")))
    }
}

fn mit_schema(url: &str) -> String {
    let hat_schema = url
        .split_once(':')
        .map(|(s, _)| {
            s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        })
        .unwrap_or(false);
    if url.is_empty() || hat_schema {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

// ------------------------------------------------------------------ Kodierer

fn text(v: &Werte) -> Result<String, String> {
    Ok(w(v, "text").to_string())
}

fn text_pruefen(v: &Werte) -> Result<(), String> {
    if w(v, "text").is_empty() {
        Err("QR-Code ist leer".into())
    } else {
        Ok(())
    }
}

fn url(v: &Werte) -> Result<String, String> {
    Ok(mit_schema(w(v, "url")))
}

fn vcard(v: &Werte) -> Result<String, String> {
    let mut z = vec!["BEGIN:VCARD".to_string(), "VERSION:3.0".to_string()];
    let (vor, nach) = (w(v, "vorname"), w(v, "nachname"));
    z.push(format!("N:{};{};;;", vcard_maskieren(nach), vcard_maskieren(vor)));
    let voll = [vor, nach].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
    let voll = if voll.is_empty() { w(v, "firma").to_string() } else { voll };
    z.push(format!("FN:{}", vcard_maskieren(&voll)));
    if !w(v, "firma").is_empty() {
        z.push(format!("ORG:{}", vcard_maskieren(w(v, "firma"))));
    }
    if !w(v, "position").is_empty() {
        z.push(format!("TITLE:{}", vcard_maskieren(w(v, "position"))));
    }
    if !w(v, "telefon").is_empty() {
        z.push(format!("TEL;TYPE=WORK,VOICE:{}", telefon(w(v, "telefon"))));
    }
    if !w(v, "mobil").is_empty() {
        z.push(format!("TEL;TYPE=CELL:{}", telefon(w(v, "mobil"))));
    }
    if !w(v, "email").is_empty() {
        z.push(format!("EMAIL;TYPE=INTERNET:{}", w(v, "email")));
    }
    if !w(v, "webseite").is_empty() {
        z.push(format!("URL:{}", mit_schema(w(v, "webseite"))));
    }
    if ["strasse", "plz", "ort", "land"].iter().any(|k| !w(v, k).is_empty()) {
        let adr: Vec<String> =
            ["strasse", "ort", "bundesland", "plz", "land"].iter().map(|k| vcard_maskieren(w(v, k))).collect();
        z.push(format!("ADR;TYPE=WORK:;;{}", adr.join(";")));
    }
    if !w(v, "notiz").is_empty() {
        z.push(format!("NOTE:{}", vcard_maskieren(w(v, "notiz"))));
    }
    z.push("END:VCARD".into());
    Ok(z.join("\r\n"))
}

fn vcard_pruefen(v: &Werte) -> Result<(), String> {
    if ["vorname", "nachname", "firma"].iter().any(|k| !w(v, k).is_empty()) {
        Ok(())
    } else {
        Err("Bitte Name oder Firma eingeben".into())
    }
}

fn mecard(v: &Werte) -> Result<String, String> {
    let m = |s: &str| maskieren(s, ";,:\"");
    let name: Vec<String> = [w(v, "nachname"), w(v, "vorname")].iter().filter(|s| !s.is_empty()).map(|s| m(s)).collect();
    let mut teile = vec![format!("N:{}", name.join(","))];
    for (k, tag) in [("telefon", "TEL"), ("email", "EMAIL"), ("webseite", "URL"), ("adresse", "ADR"), ("notiz", "NOTE")] {
        let wert = w(v, k);
        if !wert.is_empty() {
            let wert = if k == "telefon" { telefon(wert) } else { wert.to_string() };
            teile.push(format!("{tag}:{}", m(&wert)));
        }
    }
    Ok(format!("MECARD:{};;", teile.join(";")))
}

fn mecard_pruefen(v: &Werte) -> Result<(), String> {
    if w(v, "vorname").is_empty() && w(v, "nachname").is_empty() {
        Err("Bitte einen Namen eingeben".into())
    } else {
        Ok(())
    }
}

fn wlan(v: &Werte) -> Result<String, String> {
    let m = |s: &str| maskieren(s, ";,:\"");
    let sicherheit = w(v, "sicherheit");
    let mut teile = vec![format!("T:{sicherheit}"), format!("S:{}", m(w(v, "ssid")))];
    if sicherheit != "nopass" {
        teile.push(format!("P:{}", m(w(v, "passwort"))));
    }
    if w(v, "versteckt") == "1" {
        teile.push("H:true".into());
    }
    Ok(format!("WIFI:{};;", teile.join(";")))
}

fn wlan_pruefen(v: &Werte) -> Result<(), String> {
    let pw = w(v, "passwort").chars().count();
    if w(v, "ssid").is_empty() {
        Err("Bitte den Netzwerknamen (SSID) eingeben".into())
    } else if w(v, "sicherheit") == "WPA" && !(8..=63).contains(&pw) {
        Err("WPA-Passwörter haben 8 bis 63 Zeichen".into())
    } else if w(v, "sicherheit") == "WEP" && pw == 0 {
        Err("Bitte das WEP-Passwort eingeben".into())
    } else {
        Ok(())
    }
}

fn email(v: &Werte) -> Result<String, String> {
    let mut abfrage = Vec::new();
    if !w(v, "betreff").is_empty() {
        abfrage.push(format!("subject={}", url_kodieren(w(v, "betreff"))));
    }
    if !w(v, "text").is_empty() {
        abfrage.push(format!("body={}", url_kodieren(w(v, "text"))));
    }
    let rest = if abfrage.is_empty() { String::new() } else { format!("?{}", abfrage.join("&")) };
    Ok(format!("mailto:{}{rest}", w(v, "an")))
}

fn email_pruefen(v: &Werte) -> Result<(), String> {
    let a = w(v, "an");
    let gueltig = !a.chars().any(char::is_whitespace)
        && a.split_once('@').is_some_and(|(n, d)| {
            !n.is_empty() && !d.contains('@') && d.split_once('.').is_some_and(|(x, y)| !x.is_empty() && !y.is_empty())
        });
    if gueltig {
        Ok(())
    } else {
        Err("Bitte eine gültige E-Mail-Adresse eingeben".into())
    }
}

fn tel(v: &Werte) -> Result<String, String> {
    Ok(format!("tel:{}", telefon(w(v, "nummer"))))
}

fn sms(v: &Werte) -> Result<String, String> {
    Ok(format!("SMSTO:{}:{}", telefon(w(v, "nummer")), w(v, "nachricht")))
}

fn whatsapp(v: &Werte) -> Result<String, String> {
    let mut ziffern: String = w(v, "nummer").chars().filter(char::is_ascii_digit).collect();
    if let Some(rest) = ziffern.strip_prefix("00") {
        ziffern = rest.to_string();
    }
    let nachricht = w(v, "nachricht");
    let rest = if nachricht.is_empty() { String::new() } else { format!("?text={}", url_kodieren(nachricht)) };
    Ok(format!("https://wa.me/{ziffern}{rest}"))
}

fn nummer_pruefen(v: &Werte) -> Result<(), String> {
    if w(v, "nummer").chars().filter(char::is_ascii_digit).count() < 3 {
        Err("Bitte eine Telefonnummer eingeben".into())
    } else {
        Ok(())
    }
}

fn whatsapp_pruefen(v: &Werte) -> Result<(), String> {
    let n = w(v, "nummer");
    if !(n.starts_with('+') || n.starts_with("00")) {
        return Err("Nummer international eingeben, z. B. +49 170 1234567".into());
    }
    nummer_pruefen(v)
}

fn koordinate(wert: &str) -> Option<f64> {
    wert.replace(',', ".").parse().ok()
}

fn geo(v: &Werte) -> Result<String, String> {
    let zahl = |x: f64| {
        let s = format!("{x:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    let (Some(br), Some(la)) = (koordinate(w(v, "breite")), koordinate(w(v, "laenge"))) else {
        return Err("Breiten- und Längengrad als Zahl eingeben".into());
    };
    Ok(format!("geo:{},{}", zahl(br), zahl(la)))
}

fn geo_pruefen(v: &Werte) -> Result<(), String> {
    match (koordinate(w(v, "breite")), koordinate(w(v, "laenge"))) {
        (Some(br), Some(la)) if (-90.0..=90.0).contains(&br) && (-180.0..=180.0).contains(&la) => Ok(()),
        (Some(_), Some(_)) => Err("Koordinaten außerhalb des gültigen Bereichs".into()),
        _ => Err("Breiten- und Längengrad als Zahl eingeben, z. B. 52.520008 und 13.404954".into()),
    }
}

/// „29.11.2026 18:30“, „29.11.2026“, „2026-11-29T18:30[:00]“ → (J, M, T, h, m, s)
pub fn zeitpunkt(wert: &str) -> Option<(u32, u32, u32, u32, u32, u32)> {
    let wert = wert.trim();
    let (datum, zeit) = match wert.split_once(['T', ' ']) {
        Some((d, z)) => (d.trim(), z.trim()),
        None => (wert, ""),
    };
    let zahlen = |s: &str, trenner: char| -> Option<Vec<u32>> { s.split(trenner).map(|t| t.parse().ok()).collect() };
    let (j, mo, t) = if datum.contains('.') {
        let d = zahlen(datum, '.')?;
        (*d.get(2)?, *d.get(1)?, *d.first()?)
    } else {
        let d = zahlen(datum, '-')?;
        (*d.first()?, *d.get(1)?, *d.get(2)?)
    };
    let (h, mi, s) = if zeit.is_empty() {
        (0, 0, 0)
    } else {
        let z = zahlen(zeit, ':')?;
        (*z.first()?, *z.get(1).unwrap_or(&0), *z.get(2).unwrap_or(&0))
    };
    let schalt = (j % 4 == 0 && j % 100 != 0) || j % 400 == 0;
    let tage = [31, if schalt { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let gueltig = (1000..=9999).contains(&j)
        && (1..=12).contains(&mo)
        && t >= 1
        && t <= tage[(mo - 1) as usize]
        && h < 24
        && mi < 60
        && s < 60;
    gueltig.then_some((j, mo, t, h, mi, s))
}

fn ical_zeit(wert: &str) -> Result<String, String> {
    let (j, mo, t, h, mi, s) = zeitpunkt(wert).ok_or("Ungültiges Datum (z. B. 29.11.2026 18:30)")?;
    Ok(format!("{j:04}{mo:02}{t:02}T{h:02}{mi:02}{s:02}"))
}

fn termin(v: &Werte) -> Result<String, String> {
    let mut z = vec![
        "BEGIN:VEVENT".to_string(),
        format!("SUMMARY:{}", vcard_maskieren(w(v, "titel"))),
        format!("DTSTART:{}", ical_zeit(w(v, "beginn"))?),
    ];
    if !w(v, "ende").is_empty() {
        z.push(format!("DTEND:{}", ical_zeit(w(v, "ende"))?));
    }
    if !w(v, "ort").is_empty() {
        z.push(format!("LOCATION:{}", vcard_maskieren(w(v, "ort"))));
    }
    if !w(v, "beschreibung").is_empty() {
        z.push(format!("DESCRIPTION:{}", vcard_maskieren(w(v, "beschreibung"))));
    }
    z.push("END:VEVENT".into());
    Ok(z.join("\r\n"))
}

fn termin_pruefen(v: &Werte) -> Result<(), String> {
    pflicht(v, &[("titel", "Titel"), ("beginn", "Beginn")])?;
    let beginn = zeitpunkt(w(v, "beginn")).ok_or("Ungültiges Datum beim Beginn (z. B. 29.11.2026 18:30)")?;
    if !w(v, "ende").is_empty() {
        let ende = zeitpunkt(w(v, "ende")).ok_or("Ungültiges Datum beim Ende (z. B. 29.11.2026 20:00)")?;
        if ende < beginn {
            return Err("Das Ende liegt vor dem Beginn".into());
        }
    }
    Ok(())
}

/// IBAN-Prüfung nach ISO 13616 (Modulo 97).
pub fn iban_gueltig(iban: &str) -> bool {
    let iban: String = iban.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    let b = iban.as_bytes();
    let form = (15..=34).contains(&b.len())
        && b[..2].iter().all(u8::is_ascii_uppercase)
        && b[2..4].iter().all(u8::is_ascii_digit)
        && b[4..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if !form {
        return false;
    }
    let mut rest: u32 = 0;
    for c in iban[4..].chars().chain(iban[..4].chars()) {
        let zahl = c.to_digit(36).unwrap_or(0);
        rest = if zahl >= 10 { (rest * 100 + zahl) % 97 } else { (rest * 10 + zahl) % 97 };
    }
    rest == 1
}

/// „12,50“, „1.234,56“, „12.50“, „12 €“ → Some(12.5); leer → None
fn betrag(wert: &str) -> Result<Option<f64>, String> {
    let s: String = wert.chars().filter(|c| *c != '€' && !c.is_whitespace()).collect();
    if s.is_empty() {
        return Ok(None);
    }
    let s = if s.contains(',') { s.replace('.', "").replace(',', ".") } else { s };
    s.parse().map(Some).map_err(|_| "Betrag als Zahl eingeben, z. B. 12,50".to_string())
}

fn giro(v: &Werte) -> Result<String, String> {
    let betrag = betrag(w(v, "betrag"))?.map(|b| format!("EUR{b:.2}")).unwrap_or_default();
    let ohne_leer = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    let zeilen = [
        "BCD".to_string(),
        "002".into(),
        "1".into(),
        "SCT".into(),
        ohne_leer(w(v, "bic")),
        w(v, "empfaenger").to_string(),
        ohne_leer(w(v, "iban")),
        betrag,
        String::new(),
        String::new(),
        w(v, "zweck").to_string(),
    ];
    Ok(zeilen.join("\n").trim_end_matches('\n').to_string())
}

fn giro_pruefen(v: &Werte) -> Result<(), String> {
    pflicht(v, &[("empfaenger", "Empfänger"), ("iban", "IBAN")])?;
    if w(v, "empfaenger").chars().count() > 70 {
        return Err("Empfängername höchstens 70 Zeichen".into());
    }
    if !iban_gueltig(w(v, "iban")) {
        return Err("IBAN ist ungültig (Prüfsumme stimmt nicht)".into());
    }
    let bic: String = w(v, "bic").chars().filter(|c| !c.is_whitespace()).collect();
    let bic_gut = bic.is_empty()
        || ((bic.len() == 8 || bic.len() == 11)
            && bic.chars().take(6).all(|c| c.is_ascii_alphabetic())
            && bic.chars().skip(6).all(|c| c.is_ascii_alphanumeric()));
    if !bic_gut {
        return Err("BIC ist ungültig".into());
    }
    if let Some(b) = betrag(w(v, "betrag"))? {
        if !(0.01..=999_999_999.99).contains(&b) {
            return Err("Betrag zwischen 0,01 und 999.999.999,99 €".into());
        }
    }
    if w(v, "zweck").chars().count() > 140 {
        return Err("Verwendungszweck höchstens 140 Zeichen".into());
    }
    Ok(())
}

// ------------------------------------------------------------------ Verzeichnis

const SICHERHEIT: &[(&str, &str)] =
    &[("WPA / WPA2 / WPA3", "WPA"), ("WEP (veraltet)", "WEP"), ("Offen, ohne Passwort", "nopass")];

pub static TYPEN: &[QrTyp] = &[
    QrTyp {
        schluessel: "text",
        titel: "Text",
        felder: &[fa("text", "Text", Feldart::Mehrzeilig)],
        kurz: "text",
        fehlerkorrektur: None,
        hinweis: "",
        pruefen: text_pruefen,
        kodieren: text,
    },
    QrTyp {
        schluessel: "url",
        titel: "Link / Webseite",
        felder: &[fp("url", "Adresse", "https://example.com")],
        kurz: "url",
        fehlerkorrektur: None,
        hinweis: "",
        pruefen: |v| pflicht(v, &[("url", "Adresse")]),
        kodieren: url,
    },
    QrTyp {
        schluessel: "vcard",
        titel: "Kontakt (vCard)",
        felder: &[
            f("vorname", "Vorname"),
            f("nachname", "Nachname"),
            f("firma", "Firma"),
            f("position", "Position"),
            fp("telefon", "Telefon", "+49 30 1234567"),
            fp("mobil", "Mobil", "+49 170 1234567"),
            f("email", "E-Mail"),
            f("webseite", "Webseite"),
            f("strasse", "Straße"),
            f("plz", "PLZ"),
            f("ort", "Ort"),
            f("bundesland", "Bundesland"),
            f("land", "Land"),
            fa("notiz", "Notiz", Feldart::Mehrzeilig),
        ],
        kurz: "nachname",
        fehlerkorrektur: None,
        hinweis: "Wird beim Scannen als Kontakt gespeichert. Viele Felder machen den Code größer.",
        pruefen: vcard_pruefen,
        kodieren: vcard,
    },
    QrTyp {
        schluessel: "mecard",
        titel: "Kontakt kompakt (MeCard)",
        felder: &[
            f("vorname", "Vorname"),
            f("nachname", "Nachname"),
            f("telefon", "Telefon"),
            f("email", "E-Mail"),
            f("webseite", "Webseite"),
            fp("adresse", "Adresse", "Straße, PLZ Ort"),
            f("notiz", "Notiz"),
        ],
        kurz: "nachname",
        fehlerkorrektur: None,
        hinweis: "Kürzer als vCard, dadurch gröbere Punkte und auf kleinen Etiketten besser lesbar.",
        pruefen: mecard_pruefen,
        kodieren: mecard,
    },
    QrTyp {
        schluessel: "wlan",
        titel: "WLAN-Zugang",
        felder: &[
            f("ssid", "Netzwerkname (SSID)"),
            fa("passwort", "Passwort", Feldart::Passwort),
            Feld {
                schluessel: "sicherheit",
                beschriftung: "Verschlüsselung",
                art: Feldart::Auswahl(SICHERHEIT),
                platzhalter: "",
                standard: "WPA",
            },
            Feld {
                schluessel: "versteckt",
                beschriftung: "Verstecktes Netzwerk",
                art: Feldart::Haken,
                platzhalter: "",
                standard: "0",
            },
        ],
        kurz: "ssid",
        fehlerkorrektur: None,
        hinweis: "Handy-Kamera auf den Code halten, um sich direkt mit dem WLAN zu verbinden.",
        pruefen: wlan_pruefen,
        kodieren: wlan,
    },
    QrTyp {
        schluessel: "email",
        titel: "E-Mail",
        felder: &[fp("an", "An", "name@example.com"), f("betreff", "Betreff"), fa("text", "Text", Feldart::Mehrzeilig)],
        kurz: "an",
        fehlerkorrektur: None,
        hinweis: "",
        pruefen: email_pruefen,
        kodieren: email,
    },
    QrTyp {
        schluessel: "telefon",
        titel: "Telefonnummer",
        felder: &[fp("nummer", "Nummer", "+49 30 1234567")],
        kurz: "nummer",
        fehlerkorrektur: None,
        hinweis: "",
        pruefen: nummer_pruefen,
        kodieren: tel,
    },
    QrTyp {
        schluessel: "sms",
        titel: "SMS",
        felder: &[fp("nummer", "Nummer", "+49 170 1234567"), fa("nachricht", "Nachricht", Feldart::Mehrzeilig)],
        kurz: "nummer",
        fehlerkorrektur: None,
        hinweis: "",
        pruefen: nummer_pruefen,
        kodieren: sms,
    },
    QrTyp {
        schluessel: "whatsapp",
        titel: "WhatsApp-Nachricht",
        felder: &[fp("nummer", "Nummer", "+49 170 1234567"), fa("nachricht", "Nachricht", Feldart::Mehrzeilig)],
        kurz: "nummer",
        fehlerkorrektur: None,
        hinweis: "",
        pruefen: whatsapp_pruefen,
        kodieren: whatsapp,
    },
    QrTyp {
        schluessel: "standort",
        titel: "Standort",
        felder: &[fp("breite", "Breitengrad", "52.520008"), fp("laenge", "Längengrad", "13.404954")],
        kurz: "breite",
        fehlerkorrektur: None,
        hinweis: "Koordinaten z. B. aus Google Maps: Rechtsklick auf den Ort.",
        pruefen: geo_pruefen,
        kodieren: geo,
    },
    QrTyp {
        schluessel: "termin",
        titel: "Kalendertermin",
        felder: &[
            f("titel", "Titel"),
            Feld { schluessel: "beginn", beschriftung: "Beginn", art: Feldart::Zeitpunkt, platzhalter: "29.11.2026 18:30", standard: "" },
            Feld { schluessel: "ende", beschriftung: "Ende", art: Feldart::Zeitpunkt, platzhalter: "29.11.2026 20:00", standard: "" },
            f("ort", "Ort"),
            fa("beschreibung", "Beschreibung", Feldart::Mehrzeilig),
        ],
        kurz: "titel",
        fehlerkorrektur: None,
        hinweis: "",
        pruefen: termin_pruefen,
        kodieren: termin,
    },
    QrTyp {
        schluessel: "girocode",
        titel: "Überweisung (GiroCode)",
        felder: &[
            f("empfaenger", "Empfänger"),
            fp("iban", "IBAN", "DE89 3704 0044 0532 0130 00"),
            f("bic", "BIC (optional)"),
            fp("betrag", "Betrag in €", "optional, z. B. 12,50"),
            f("zweck", "Verwendungszweck"),
        ],
        kurz: "empfaenger",
        fehlerkorrektur: Some(Fehlerkorrektur::M),
        hinweis: "Banking-Apps füllen damit eine SEPA-Überweisung aus (EPC-QR-Code, Fehlerkorrektur M vorgeschrieben).",
        pruefen: giro_pruefen,
        kodieren: giro,
    },
];

pub fn typ(schluessel: &str) -> Option<&'static QrTyp> {
    TYPEN.iter().find(|t| t.schluessel == schluessel)
}

pub fn typ_index(schluessel: &str) -> usize {
    TYPEN.iter().position(|t| t.schluessel == schluessel).unwrap_or(0)
}

/// Inhalt eines QR-Objekts: aus den Feldern seines Typs; ältere Etiketten ohne Felder
/// (nur `inhalt`) gelten als Text.
pub fn inhalt_von(q: &crate::etikett::QrObjekt) -> Result<String, String> {
    let t = typ(&q.typ).unwrap_or(&TYPEN[0]);
    if t.schluessel == "text" && !q.felder.contains_key("text") {
        return if q.inhalt.is_empty() { Err("QR-Code ist leer".into()) } else { Ok(q.inhalt.clone()) };
    }
    t.inhalt(&q.felder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn felder(paare: &[(&str, &str)]) -> BTreeMap<String, String> {
        paare.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn inhalt(t: &str, paare: &[(&str, &str)]) -> Result<String, String> {
        typ(t).unwrap().inhalt(&felder(paare))
    }

    #[test]
    fn iban_pruefsumme() {
        assert!(iban_gueltig("DE89 3704 0044 0532 0130 00"));
        assert!(!iban_gueltig("DE89 3704 0044 0532 0130 01"));
        assert!(iban_gueltig("GB82WEST12345698765432"));
        assert!(!iban_gueltig("DE89"));
    }

    #[test]
    fn zeitpunkte() {
        assert_eq!(ical_zeit("29.11.2026 18:30").unwrap(), "20261129T183000");
        assert_eq!(ical_zeit("2026-11-29T18:30:15").unwrap(), "20261129T183015");
        assert_eq!(ical_zeit("29.02.2028").unwrap(), "20280229T000000");
        assert!(ical_zeit("29.02.2027 10:00").is_err());
        assert!(ical_zeit("morgen").is_err());
    }

    #[test]
    fn pruefungen_melden_fehler() {
        assert_eq!(inhalt("wlan", &[("ssid", "Gast"), ("passwort", "kurz")]).unwrap_err(), "WPA-Passwörter haben 8 bis 63 Zeichen");
        assert!(inhalt("girocode", &[("empfaenger", "X"), ("iban", "DE00 1234")]).is_err());
        assert_eq!(inhalt("whatsapp", &[("nummer", "0170 123")]).unwrap_err(), "Nummer international eingeben, z. B. +49 170 1234567");
        assert_eq!(
            inhalt("termin", &[("titel", "Feier"), ("beginn", "29.11.2026 20:00"), ("ende", "29.11.2026 18:00")]).unwrap_err(),
            "Das Ende liegt vor dem Beginn"
        );
        assert_eq!(inhalt("text", &[]).unwrap_err(), "QR-Code ist leer");
    }
}
