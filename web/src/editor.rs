//! Befehle für den Etiketten-Editor im Browser: JSON hinein, JSON und bei Bedarf ein Bild heraus.
//! Alles Zeichnen und alle Bearbeitungsregeln kommen aus dem Kern, damit der Editor genau das zeigt
//! und tut, was App und Programm zeigen und tun.
//!
//! Jeder Aufruf ist ein Objekt mit `befehl`; die Antwort ist ein Objekt, ein Fehler ein Text.
//!
//! | Befehl | Eingabe | Antwort |
//! |---|---|---|
//! | `zeichnen` | `etikett`, `modell`, `werte?`, `ohne?` (Index), `nur?` (Index) | `breite`, `hoehe`, `punkte_je_mm`, Prüfmeldungen, bei `nur` der `umriss`; Bild |
//! | `umrisse` | `etikett`, `modell`, `werte?` | `objekte`: Umriss, Drehung, Art, Name, ausgeblendet, gesperrt |
//! | `neu` | `etikett`, `art` (text, rahmen, flaeche, barcode, qr) | `objekt` |
//! | `verschieben` | `etikett`, `i`, `dx`, `dy`, `raster` | `objekt` |
//! | `groesse` | `etikett`, `i`, `objekt` (beim Anfassen), `nr`, `start`, `rahmen`, `x`, `y`, `raster`, `frei` | `objekt` |
//! | `drehen` | `etikett`, `i`, `uhrzeigersinn` | `etikett`, `text` |
//! | `anordnen` | `etikett`, `i`, `aktion` | `etikett`, `i` |
//! | `ausrichten` | `etikett`, `i`, `aktion` | `etikett` |
//! | `lage` | `etikett`, `lage` | `etikett`, `text` |
//! | `alle_ans_raster` | `etikett`, `raster` | `etikett`, `anzahl` |
//! | `formate` | `modell` | `formate` (Breite, Höhe, Lücke), `grenzen` (Breite min/max, Höhe min/max) |
//! | `einlesen` | `text` (needalabel-JSON aus App oder Programm) | `etikett` |
//! | `qr_typen` | – | `typen`: Schlüssel, Titel, Felder, Hinweis, vorgeschriebene Fehlerkorrektur |
//! | `qr_typ` | `objekt` (QR), `typ` | `objekt` mit neuem Typ, wie in der Desktop-App |
//! | `qr_feld` | `objekt` (QR), `schluessel`, `wert` | `objekt`, `pruefung` („ok“, „tabelle“ oder Fehlertext) |
//! | `bild_laden` | `etikett`, `daten` (Datei in Base64), `name`, `objekt`? (Bild zum Ersetzen) | `objekt`, `info` |
//! | `bild_info` | `objekt` (Bild) | `art` (pdf, svg, raster, leer, fehler), `px`, `seiten`, `original_mm`, `massstab`, `datei`, `tabelle` |
//! | `symbole_suchen` | `anfrage`, `bereich`? (0–4), `umriss`, `ab`, `anzahl` | `treffer` (kennung, name, bereich, hat_umriss, svg), `gesamt`, `bereiche`, `geladen` |
//! | `symbol_objekt` | `kennung`, `umriss`, `etikett`, `an`? ([x, y] mm) | `objekt` (Bild mit der SVG-Grafik) |
//! | `bild_aendern` | `objekt` (Bild), `etikett`, `was` (seite, seitenverhaeltnis, einpassen, massstab, breite, hoehe), `wert` | `objekt` |
//!
//! `zeichnen` liefert außerdem `rand` wie die Desktop-App: was der Druckkopf quer nicht erreicht
//! (`mm`, rötlich), den unbedruckten Vorschub bei Bändern (`vorschub_mm`, grau), ob beides quer
//! liegt (`quer`), und die Formatzeile (`text`).
//!
//! `werte` füllen die Platzhalter wie beim Druck (Live-Werte); ohne `werte` gelten die
//! Beispielwerte des Etiketts. Platzhalter ohne Wert bleiben als `{Name}` sichtbar.

use std::collections::HashMap;

use needalabel_kern::bearbeiten::{self, Griffzug};
use needalabel_kern::bild;
use needalabel_kern::etikett::{
    Ausrichtung, BarcodeObjekt, BildObjekt, Bilddarstellung, Codeart, Etikett, Fehlerkorrektur,
    FlaechenObjekt, Lage, Objekt, QrObjekt, RahmenObjekt, TextObjekt,
};
use needalabel_kern::profil::Modell;
use needalabel_kern::qrdaten::{self, Feldart};
use needalabel_kern::raster::Bild1Bit;
use needalabel_kern::{serie, symbole, zeichnen};
use serde_json::{json, Value};

pub type Antwort = Result<(Value, Option<Bild1Bit>), String>;

pub fn aufruf(e: &Value) -> Antwort {
    let ohne_bild = |v: Value| Ok((v, None));
    match e["befehl"].as_str().unwrap_or("") {
        "zeichnen" => zeichnen_befehl(e),
        "umrisse" => ohne_bild(umrisse(e)?),
        "neu" => ohne_bild(
            json!({ "objekt": neues_objekt(e["art"].as_str().unwrap_or("text"), &etikett(e)?) }),
        ),
        "verschieben" => {
            let et = etikett(e)?;
            let mut o = objekt_an(&et, e)?.clone();
            o.verschieben(zahl(e, "dx"), zahl(e, "dy"));
            let r = zahl(e, "raster");
            if r > 0.0 {
                bearbeiten::an_raster_legen(&et, &mut o, r);
            }
            ohne_bild(json!({ "objekt": o }))
        }
        "groesse" => {
            let et = etikett(e)?;
            let objekt: Objekt = serde_json::from_value(e["objekt"].clone())
                .map_err(|f| format!("Objekt unlesbar: {f}"))?;
            let g = Griffzug {
                nr: e["nr"].as_i64().unwrap_or(4) as i32,
                start: paar(&e["start"]),
                rahmen: rechteck(&e["rahmen"]),
                objekt,
            };
            let o = mit_dpi(e, || {
                bearbeiten::groesse_aendern(
                    &et,
                    &g,
                    zahl(e, "x"),
                    zahl(e, "y"),
                    zahl(e, "raster"),
                    e["frei"] == true,
                )
            });
            ohne_bild(json!({ "objekt": o }))
        }
        "drehen" => {
            let mut et = etikett(e)?;
            let i = index(&et, e)?;
            let text = mit_dpi(e, || {
                bearbeiten::drehen_um_mitte(&mut et, i, e["uhrzeigersinn"] != false)
            });
            ohne_bild(json!({ "etikett": et, "text": text }))
        }
        "anordnen" => {
            let mut et = etikett(e)?;
            let i = index(&et, e)?;
            let neu = bearbeiten::anordnen(&mut et, i, e["aktion"].as_str().unwrap_or(""));
            ohne_bild(json!({ "etikett": et, "i": neu }))
        }
        "ausrichten" => {
            let mut et = etikett(e)?;
            let i = index(&et, e)?;
            mit_dpi(e, || {
                bearbeiten::ausrichten(&mut et, i, e["aktion"].as_str().unwrap_or(""))
            });
            ohne_bild(json!({ "etikett": et }))
        }
        "lage" => {
            let mut et = etikett(e)?;
            let lage: Lage = serde_json::from_value(e["lage"].clone())
                .map_err(|_| "unbekannte Lage".to_string())?;
            let text = bearbeiten::lage_setzen(&mut et, lage);
            ohne_bild(json!({ "etikett": et, "text": text }))
        }
        "alle_ans_raster" => {
            let mut et = etikett(e)?;
            let r = zahl(e, "raster");
            if r <= 0.0 {
                return Err("Raster fehlt".into());
            }
            let anzahl = mit_dpi(e, || bearbeiten::alle_ans_raster(&mut et, r));
            ohne_bild(json!({ "etikett": et, "anzahl": anzahl }))
        }
        "formate" => {
            let m = modell(e);
            let formate: Vec<[f32; 3]> = m.formate().iter().map(|&(b, h, l)| [b, h, l]).collect();
            ohne_bild(json!({ "formate": formate, "grenzen": m.formatgrenzen() }))
        }
        "einlesen" => {
            let text = e["text"].as_str().ok_or("Text fehlt")?;
            let et = Etikett::aus_json(text).map_err(|f| format!("keine needalabel-Datei: {f}"))?;
            ohne_bild(json!({ "etikett": et }))
        }
        "qr_typen" => ohne_bild(json!({ "typen": qr_typen() })),
        "qr_typ" => {
            let mut q = qr_objekt(e)?;
            let t = qrdaten::typ(e["typ"].as_str().unwrap_or("")).ok_or("unbekannter QR-Typ")?;
            if t.schluessel != q.typ {
                // freier Text bleibt erhalten, wenn man wieder auf „Text“ geht
                if q.typ == "text" {
                    q.felder
                        .entry("text".into())
                        .or_insert_with(|| q.inhalt.clone());
                }
                q.typ = t.schluessel.into();
                if let Some(fk) = t.fehlerkorrektur {
                    q.fehlerkorrektur = fk;
                }
                q.inhalt = qrdaten::inhalt_von(&q).unwrap_or_default();
            }
            ohne_bild(json!({ "objekt": Objekt::QrCode(q) }))
        }
        "qr_feld" => {
            let mut q = qr_objekt(e)?;
            let schluessel = e["schluessel"].as_str().ok_or("schluessel fehlt")?;
            q.felder
                .insert(schluessel.into(), e["wert"].as_str().unwrap_or("").into());
            let pruefung = qrdaten::inhalt_von(&q);
            q.inhalt = pruefung.clone().unwrap_or_default();
            let mit_tabelle = q.felder.values().any(|w| serie::hat_platzhalter(w));
            let pruefung = match pruefung {
                _ if mit_tabelle => "tabelle".to_string(),
                Ok(_) => "ok".to_string(),
                Err(f) => f,
            };
            ohne_bild(json!({ "objekt": Objekt::QrCode(q), "pruefung": pruefung }))
        }
        "bild_laden" => {
            let et = etikett(e)?;
            let alt = match serde_json::from_value::<Objekt>(e["objekt"].clone()) {
                Ok(Objekt::Bild(b)) => Some(b),
                _ => None,
            };
            let (b, info) = bild_laden(
                &et,
                e["daten"].as_str().ok_or("daten fehlt")?,
                e["name"].as_str().unwrap_or(""),
                alt,
            )?;
            ohne_bild(json!({ "objekt": Objekt::Bild(b), "info": info }))
        }
        "bild_info" => ohne_bild(bild_info(&bild_objekt(e)?)),
        "symbole_suchen" => {
            let bereich = e["bereich"]
                .as_u64()
                .map(|b| b as u8)
                .filter(|&b| (b as usize) < symbole::BEREICHE.len());
            let umriss = e["umriss"] == true;
            let alle = symbole::suchen(e["anfrage"].as_str().unwrap_or(""), bereich);
            let ab = e["ab"].as_u64().unwrap_or(0) as usize;
            let anzahl = e["anzahl"].as_u64().unwrap_or(60) as usize;
            let treffer: Vec<Value> = alle
                .iter()
                .skip(ab)
                .take(anzahl)
                .map(|s| {
                    json!({
                        "kennung": s.kennung,
                        "name": s.name,
                        "bereich": s.bereich,
                        "hat_umriss": s.hat_umriss(),
                        "svg": s.svg(umriss),
                    })
                })
                .collect();
            ohne_bild(json!({
                "treffer": treffer,
                "gesamt": alle.len(),
                "bereiche": symbole::BEREICHE,
                "geladen": symbole::verfuegbar(),
            }))
        }
        "symbol_objekt" => {
            let et = etikett(e)?;
            let kennung = e["kennung"].as_str().unwrap_or("");
            let s = symbole::finden(kennung)
                .ok_or_else(|| format!("Symbol „{kennung}“ nicht gefunden"))?;
            let umriss = e["umriss"] == true;
            let b = match e["an"]
                .as_array()
                .map(|a| (a[0].as_f64(), a.get(1).and_then(Value::as_f64)))
            {
                Some((Some(x), Some(y))) => {
                    let (w, h) = et.ansicht_mm();
                    let kante = (w.min(h) * 0.5).clamp(5.0, 40.0).round();
                    // die linke obere Ecke an die Stelle wie bei den anderen Objekten, aber ganz aufs Etikett
                    let x = (x as f32).min(w - kante).max(0.0);
                    let y = (y as f32).min(h - kante).max(0.0);
                    symbole::objekt(s, umriss, x + kante / 2.0, y + kante / 2.0, kante)?
                }
                _ => symbole::objekt_mittig(s, umriss, et.ansicht_mm())?,
            };
            ohne_bild(json!({ "objekt": Objekt::Bild(b) }))
        }
        "bild_aendern" => {
            let mut b = bild_objekt(e)?;
            let w = &e["wert"];
            let mm = || w.as_f64().map(|v| v as f32).ok_or("wert fehlt");
            match e["was"].as_str().unwrap_or("") {
                "seite" => {
                    bearbeiten::bild_seite_setzen(&mut b, w.as_u64().unwrap_or(0) as u32);
                }
                "seitenverhaeltnis" => bearbeiten::bild_seitenverhaeltnis_setzen(&mut b, w == true),
                "einpassen" => bearbeiten::bild_einpassen(&mut b, etikett(e)?.ansicht_mm()),
                "massstab" => {
                    bearbeiten::massstab_setzen(&mut b, mm()?);
                }
                "breite" => bearbeiten::bild_groesse_setzen(&mut b, Some(mm()?.max(0.5)), None),
                "hoehe" => bearbeiten::bild_groesse_setzen(&mut b, None, Some(mm()?.max(0.5))),
                anders => return Err(format!("unbekannte Bildänderung „{anders}“")),
            }
            ohne_bild(json!({ "objekt": Objekt::Bild(b) }))
        }
        anders => Err(format!("unbekannter Befehl „{anders}“")),
    }
}

fn etikett(e: &Value) -> Result<Etikett, String> {
    serde_json::from_value(e["etikett"].clone()).map_err(|f| format!("Etikett unlesbar: {f}"))
}

fn modell(e: &Value) -> Modell {
    serde_json::from_value(e["modell"].clone()).unwrap_or_default()
}

/// Auflösung des Modells, außer `dpi` ist angegeben
fn dpi(e: &Value) -> f32 {
    e["dpi"]
        .as_f64()
        .map(|d| d as f32)
        .unwrap_or_else(|| modell(e).standardprofil().dpi as f32)
}

fn mit_dpi<R>(e: &Value, f: impl FnOnce() -> R) -> R {
    zeichnen::mit_dpi(dpi(e), f)
}

fn zahl(e: &Value, feld: &str) -> f32 {
    e[feld].as_f64().unwrap_or(0.0) as f32
}

fn paar(v: &Value) -> (f32, f32) {
    let z = |i: usize| v[i].as_f64().unwrap_or(0.0) as f32;
    (z(0), z(1))
}

fn rechteck(v: &Value) -> (f32, f32, f32, f32) {
    let z = |i: usize| v[i].as_f64().unwrap_or(0.0) as f32;
    (z(0), z(1), z(2), z(3))
}

fn index(et: &Etikett, e: &Value) -> Result<usize, String> {
    let i = e["i"].as_u64().ok_or("Objektnummer i fehlt")? as usize;
    if i >= et.objekte.len() {
        return Err(format!("kein Objekt Nr. {i}"));
    }
    Ok(i)
}

fn objekt_an<'a>(et: &'a Etikett, e: &Value) -> Result<&'a Objekt, String> {
    Ok(&et.objekte[index(et, e)?])
}

/// Etikett, wie es gezeigt wird: Beispielwerte, darüber die übergebenen Werte; dazu die Meldungen
/// der Prüfung wie beim Druck
fn gezeigt(et: &Etikett, werte: &Value) -> serie::Gefuellt {
    let mut w: HashMap<String, String> = et
        .beispielwerte
        .iter()
        .map(|(k, v)| (serie::schluessel(k), v.clone()))
        .collect();
    if let Some(o) = werte.as_object() {
        for (k, v) in o {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                anders => anders.to_string(),
            };
            w.insert(serie::schluessel(k), text);
        }
    }
    let mut g = serie::fuellen(et, &w, None);
    for f in &mut g.fehler {
        if let Some(name) = f
            .strip_prefix("Spalte „")
            .and_then(|r| r.strip_suffix("“ fehlt in der Tabelle"))
        {
            *f = format!("kein Wert für {{{name}}}");
        }
    }
    g
}

fn zeichnen_befehl(e: &Value) -> Antwort {
    let et = etikett(e)?;
    let m = modell(e);
    let g = gezeigt(&et, &e["werte"]);
    let mut bild_etikett = g.etikett.clone();
    let mut umriss = Value::Null;
    if let Some(i) = e["ohne"]
        .as_u64()
        .map(|i| i as usize)
        .filter(|&i| i < bild_etikett.objekte.len())
    {
        bild_etikett.objekte.remove(i);
    }
    let bild = mit_dpi(e, || {
        if let Some(i) = e["nur"]
            .as_u64()
            .map(|i| i as usize)
            .filter(|&i| i < bild_etikett.objekte.len())
        {
            // das Objekt allein auf einem Etikett in der Größe seines Umrisses (zum Schweben beim Ziehen)
            let mut o = bild_etikett.objekte[i].clone();
            let (ux, uy, ub, uh) = zeichnen::umriss(&o);
            umriss = json!([ux, uy, ub, uh]);
            o.verschieben(-ux, -uy);
            bild_etikett = Etikett {
                objekte: vec![o],
                ..Etikett::leer(ub.max(0.5), uh.max(0.5), 0.0)
            };
        }
        needalabel_kern::vorschaubild(&bild_etikett, m)
    });
    let (ab, ah) = et.ansicht_mm();
    Ok((
        json!({
            "rand": rand(&et, m),
            "breite": bild.breite,
            "hoehe": bild.hoehe,
            "punkte_je_mm": mit_dpi(e, zeichnen::punkte_je_mm),
            "ansicht_mm": [ab, ah],
            "umriss": umriss,
            "fehler": g.fehler,
            "warnungen": g.warnungen,
            "hinweise": g.hinweise,
        }),
        Some(bild),
    ))
}

/// Nicht bedruckbare Ränder und Formatzeile wie in der Desktop-App (`vorschau_setzen`)
fn rand(et: &Etikett, m: Modell) -> Value {
    let p = m.standardprofil();
    let band = m.ist_band();
    let druckbar = m.druckbar_mm(et.breite_mm);
    let rand = druckbar.map_or(0.0, |k| ((et.breite_mm - k) / 2.0).max(0.0));
    let rand = if rand > 0.05 { rand } else { 0.0 };
    let vorschub = if band {
        p.band.rand_mm.max(needalabel_kern::ptouch::MIN_RAND_MM)
    } else {
        0.0
    };
    let kurz = bearbeiten::kurz;
    let mut text = if band {
        format!(
            "Band {} mm · {} mm lang",
            kurz(et.breite_mm),
            kurz(et.hoehe_mm)
        )
    } else {
        format!("Etikett {} × {} mm", kurz(et.breite_mm), kurz(et.hoehe_mm))
    };
    match (band, et.lage.ist_hoch()) {
        (false, false) => text += " · um 90° gedreht gestaltet",
        (true, true) => text += " · hochkant gestaltet",
        _ => {}
    }
    if let (Some(k), true) = (druckbar, rand > 0.0) {
        text += &format!(" · druckbar {} mm breit", kurz(k));
    }
    if vorschub > 0.0 {
        text += &format!(" · Rand {} mm", kurz(vorschub));
    }
    json!({ "mm": rand, "vorschub_mm": vorschub, "quer": !et.lage.ist_hoch(), "text": text })
}

fn bild_objekt(e: &Value) -> Result<BildObjekt, String> {
    match serde_json::from_value::<Objekt>(e["objekt"].clone()) {
        Ok(Objekt::Bild(b)) => Ok(b),
        Ok(_) => Err("kein Bild".into()),
        Err(f) => Err(format!("Objekt unlesbar: {f}")),
    }
}

/// Bild-, SVG- oder PDF-Datei einbetten wie im Handy: neu aufs Etikett (PDF eingepasst, sonst
/// höchstens 40 mm mit Rand) oder an Stelle des Bilds `alt`. `info` beschreibt, was geladen wurde.
fn bild_laden(
    et: &Etikett,
    daten: &str,
    name: &str,
    alt: Option<BildObjekt>,
) -> Result<(BildObjekt, Value), String> {
    let roh = bild::rohdaten_eingebettet(daten.trim())?;
    let bytes = roh.bytes.as_slice();
    let stamm = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let stamm: String = stamm
        .chars()
        .take(40)
        .collect::<String>()
        .trim()
        .to_string();
    let ansicht = et.ansicht_mm();
    let ersetzen = |mut b: BildObjekt, daten: String| {
        b.daten = daten;
        if !serie::hat_platzhalter(&b.datei) {
            b.datei.clear();
        }
        b.seite = 0;
        b
    };
    let neu = |daten: String, darstellung: Bilddarstellung, (b, h): (f32, f32)| {
        let mut o = BildObjekt {
            daten,
            darstellung,
            ..BildObjekt::neu(0.0, 0.0, b, h)
        };
        o.merkmale.name = stamm.clone();
        o
    };
    if bild::ist_pdf(bytes) {
        let (daten, seiten) = bild::pdf_einbetten(bytes)?;
        let &(sb, sh) = seiten.first().ok_or("Das PDF hat keine Seiten")?;
        let info = json!({ "art": "pdf", "seiten": seiten.len(), "mm": [sb, sh] });
        if let Some(alt) = alt {
            let mut b = ersetzen(alt, daten);
            (b.drehung, b.seitenverhaeltnis, b.darstellung) = (0, true, Bilddarstellung::Strich);
            b.hoehe_mm = b.breite_mm * sh / sb;
            return Ok((b, info));
        }
        let mut b = neu(daten, Bilddarstellung::Strich, (sb, sh));
        bearbeiten::bild_einpassen(&mut b, ansicht);
        return Ok((b, info));
    }
    let (daten, groesse, strich, info) = if bild::ist_svg(bytes) {
        let (daten, (b, h)) = bild::svg_einbetten(bytes)?;
        let strich = bild::rohdaten_eingebettet(&daten)
            .and_then(|r| bild::graubild(&r, 0, 0, (256.0, 256.0)))
            .map(|g| bild::strichbild(&g))
            .unwrap_or(true);
        (
            daten,
            (b, h),
            strich,
            json!({ "art": "svg", "strich": strich }),
        )
    } else {
        let (daten, pb, ph) = bild::einbetten(bytes)?;
        let strich = bild::aus_daten(&daten)
            .map(|g| bild::strichbild(&g))
            .unwrap_or(false);
        let info = json!({ "art": "raster", "px": [pb, ph], "strich": strich });
        (daten, (pb as f32, ph as f32), strich, info)
    };
    let darstellung = if strich {
        Bilddarstellung::Strich
    } else {
        Bilddarstellung::Graustufen
    };
    if let Some(alt) = alt {
        let mut b = ersetzen(alt, daten);
        b.darstellung = darstellung;
        if let Some(a) = zeichnen::bild_seitenverhaeltnis(&b).filter(|_| b.seitenverhaeltnis) {
            b.hoehe_mm = b.breite_mm / a;
        }
        return Ok((b, info));
    }
    // wie am Rechner: höchstens 40 mm, mit Rand zum Etikett
    let mut b = neu(daten, darstellung, groesse);
    let (pb, ph) = groesse;
    let (eb, eh) = ansicht;
    let rand = 10.0_f32.min(eb / 5.0).min(eh / 5.0);
    let f = ((eb - 2.0 * rand).clamp(5.0, 40.0) / pb).min((eh - 2.0 * rand).clamp(5.0, 40.0) / ph);
    let runden = |v: f32| ((v * 2.0).round() / 2.0).max(2.0);
    (b.x_mm, b.y_mm, b.breite_mm, b.hoehe_mm) = (rand, rand, runden(pb * f), runden(ph * f));
    Ok((b, info))
}

/// Was im Bild-Objekt steckt, für die Eigenschaften
fn bild_info(b: &BildObjekt) -> Value {
    let pdf = bearbeiten::ist_pdf_bild(b);
    let svg = !b.daten.is_empty()
        && bild::rohdaten_eingebettet(&b.daten).is_ok_and(|r| bild::ist_svg(&r.bytes));
    let px = if pdf || svg || b.daten.is_empty() {
        Value::Null
    } else {
        bild::aus_daten(&b.daten)
            .map(|g| json!([g.width(), g.height()]))
            .unwrap_or(Value::Null)
    };
    let art = match () {
        _ if b.daten.is_empty() => "leer",
        _ if pdf => "pdf",
        _ if svg => "svg",
        _ if px.is_null() => "fehler",
        _ => "raster",
    };
    json!({
        "art": art,
        "px": px,
        "seiten": zeichnen::bild_pdf_seiten(b),
        "original_mm": zeichnen::bild_originalgroesse(&BildObjekt { drehung: 0, ..b.clone() }),
        "massstab": bearbeiten::massstab(b),
        "datei": b.datei,
        "tabelle": serie::hat_platzhalter(&b.datei),
    })
}

fn qr_objekt(e: &Value) -> Result<QrObjekt, String> {
    match serde_json::from_value::<Objekt>(e["objekt"].clone()) {
        Ok(Objekt::QrCode(q)) => Ok(q),
        Ok(_) => Err("kein QR-Code".into()),
        Err(f) => Err(format!("Objekt unlesbar: {f}")),
    }
}

/// QR-Typen mit ihren Eingabefeldern für die Maske im Editor
fn qr_typen() -> Value {
    let felder = |t: &qrdaten::QrTyp| -> Vec<Value> {
        t.felder
            .iter()
            .map(|f| {
                let (art, auswahl) = match f.art {
                    Feldart::Zeile => ("zeile", Value::Null),
                    Feldart::Mehrzeilig => ("mehrzeilig", Value::Null),
                    Feldart::Passwort => ("passwort", Value::Null),
                    Feldart::Haken => ("haken", Value::Null),
                    Feldart::Zeitpunkt => ("zeitpunkt", Value::Null),
                    Feldart::Auswahl(l) => (
                        "auswahl",
                        json!(l.iter().map(|(a, w)| [a, w]).collect::<Vec<_>>()),
                    ),
                };
                json!({
                    "schluessel": f.schluessel,
                    "beschriftung": f.beschriftung,
                    "art": art,
                    "auswahl": auswahl,
                    "platzhalter": f.platzhalter,
                    "standard": f.standard,
                })
            })
            .collect()
    };
    json!(qrdaten::TYPEN
        .iter()
        .map(|t| json!({
            "schluessel": t.schluessel,
            "titel": t.titel,
            "felder": felder(t),
            "hinweis": t.hinweis,
            "fehlerkorrektur": t.fehlerkorrektur,
        }))
        .collect::<Vec<_>>())
}

fn umrisse(e: &Value) -> Result<Value, String> {
    let et = etikett(e)?;
    let g = gezeigt(&et, &e["werte"]);
    let objekte: Vec<Value> = mit_dpi(e, || {
        et.objekte
            .iter()
            .zip(&g.etikett.objekte)
            .map(|(o, gz)| {
                let (x, y, b, h) = zeichnen::umriss(gz);
                let art = serde_json::to_value(o)
                    .ok()
                    .and_then(|v| v["art"].as_str().map(str::to_string))
                    .unwrap_or_default();
                json!({
                    "umriss": [x, y, b, h],
                    "drehung": o.drehung(),
                    "art": art,
                    "name": bearbeiten::listenname(o),
                    "ausgeblendet": o.ausgeblendet(),
                    "gesperrt": o.gesperrt(),
                })
            })
            .collect()
    });
    let (ab, ah) = et.ansicht_mm();
    Ok(json!({ "objekte": objekte, "ansicht_mm": [ab, ah] }))
}

/// Neues Objekt passend zur Etikettgröße (wie in der Handy-App)
pub fn neues_objekt(art: &str, e: &Etikett) -> Objekt {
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
            breite_mm: (w - 2.0 * rand).clamp(10.0, 60.0),
            hoehe_mm: (h / 4.0).round().clamp(4.0, 15.0),
            klartext: true,
            drehung: 0,
            merkmale: Default::default(),
        }),
        "qr" => {
            let g = (w.min(h) - 2.0 * rand).clamp(8.0, 25.0).round();
            Objekt::QrCode(QrObjekt::text(
                w - g - rand,
                rand,
                "https://example.org",
                g,
                Fehlerkorrektur::M,
            ))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn etikett_json() -> Value {
        json!({
            "breite_mm": 50.0, "hoehe_mm": 30.0, "luecke_mm": 2.0,
            "objekte": [
                { "art": "rahmen", "x_mm": 1.0, "y_mm": 1.0, "breite_mm": 20.0, "hoehe_mm": 10.0, "staerke_mm": 0.5 },
                { "art": "text", "x_mm": 2.0, "y_mm": 15.0, "inhalt": "Wert {Wert}", "groesse_pt": 10.0 }
            ],
            "beispielwerte": { "Wert": "42" }
        })
    }

    fn rufe(v: Value) -> (Value, Option<Bild1Bit>) {
        aufruf(&v).unwrap_or_else(|f| panic!("{f}"))
    }

    #[test]
    fn zeichnen_wie_der_druck() {
        let (a, bild) =
            rufe(json!({ "befehl": "zeichnen", "etikett": etikett_json(), "modell": "clabel_s1" }));
        let bild = bild.unwrap();
        assert_eq!(
            (a["breite"].as_u64(), a["hoehe"].as_u64()),
            (Some(400), Some(240))
        );
        assert_eq!((bild.breite, bild.hoehe), (400, 240));
        assert_eq!(a["fehler"], json!([]));
        let et: Etikett = serde_json::from_value(etikett_json()).unwrap();
        let druck = zeichnen::mit_dpi(203.0, || {
            needalabel_kern::vorschaubild(&serie::mit_beispielen(&et), Modell::S1)
        });
        assert_eq!(
            bild.daten, druck.daten,
            "Bild wie die Vorschau mit Beispielwerten"
        );
    }

    #[test]
    fn live_werte_und_fehlende_werte() {
        let mut e = etikett_json();
        e["beispielwerte"] = json!({});
        let (a, _) = rufe(json!({ "befehl": "zeichnen", "etikett": e, "modell": "clabel_s1" }));
        assert_eq!(a["fehler"], json!(["kein Wert für {Wert}"]));
        let (a, _) = rufe(
            json!({ "befehl": "zeichnen", "etikett": e, "modell": "clabel_s1", "werte": { "Wert": 7 } }),
        );
        assert_eq!(a["fehler"], json!([]));
    }

    #[test]
    fn objekt_allein_und_ohne() {
        let (a, bild) = rufe(
            json!({ "befehl": "zeichnen", "etikett": etikett_json(), "modell": "clabel_s1", "nur": 0 }),
        );
        let u = a["umriss"].as_array().unwrap();
        assert!((u[2].as_f64().unwrap() - 20.0).abs() < 0.6, "{a}");
        assert!(bild.unwrap().breite < 400);
        let (_, ohne) = rufe(
            json!({ "befehl": "zeichnen", "etikett": etikett_json(), "modell": "clabel_s1", "ohne": 0 }),
        );
        let (_, mit) =
            rufe(json!({ "befehl": "zeichnen", "etikett": etikett_json(), "modell": "clabel_s1" }));
        assert_ne!(ohne.unwrap().daten, mit.unwrap().daten);
    }

    #[test]
    fn umrisse_mit_namen() {
        let (a, _) =
            rufe(json!({ "befehl": "umrisse", "etikett": etikett_json(), "modell": "clabel_s1" }));
        let o = a["objekte"].as_array().unwrap();
        assert_eq!(o.len(), 2);
        assert_eq!(o[0]["art"], "rahmen");
        assert_eq!(o[1]["art"], "text");
        assert!(o[1]["name"].as_str().unwrap().contains("Wert"), "{}", o[1]);
        assert_eq!(a["ansicht_mm"], json!([50.0, 30.0]));
    }

    #[test]
    fn verschieben_mit_raster_und_groesse() {
        let (a, _) = rufe(
            json!({ "befehl": "verschieben", "etikett": etikett_json(), "i": 0, "dx": 3.3, "dy": 0.2, "raster": 1.0 }),
        );
        let x = a["objekt"]["x_mm"].as_f64().unwrap();
        assert!((x - 4.0).abs() < 0.3, "{a}");
        let (a, _) = rufe(json!({
            "befehl": "groesse", "etikett": etikett_json(), "i": 0,
            "objekt": etikett_json()["objekte"][0], "nr": 4, "start": [21.0, 11.0], "rahmen": [1.0, 1.0, 20.0, 10.0],
            "x": 31.0, "y": 11.0, "raster": 0.0, "frei": true, "modell": "clabel_s1"
        }));
        assert!(
            (a["objekt"]["breite_mm"].as_f64().unwrap() - 30.0).abs() < 0.01,
            "{a}"
        );
    }

    #[test]
    fn neu_drehen_anordnen_ausrichten_lage() {
        let (a, _) = rufe(json!({ "befehl": "neu", "etikett": etikett_json(), "art": "barcode" }));
        assert_eq!(a["objekt"]["art"], "barcode");
        let (a, _) = rufe(
            json!({ "befehl": "drehen", "etikett": etikett_json(), "i": 1, "modell": "clabel_s1" }),
        );
        assert_eq!(a["etikett"]["objekte"][1]["drehung"], 90);
        let (a, _) = rufe(
            json!({ "befehl": "anordnen", "etikett": etikett_json(), "i": 0, "aktion": "ganz_vorn" }),
        );
        assert_eq!(
            (a["i"].as_u64(), a["etikett"]["objekte"][1]["art"].as_str()),
            (Some(1), Some("rahmen"))
        );
        let (a, _) = rufe(
            json!({ "befehl": "ausrichten", "etikett": etikett_json(), "i": 0, "aktion": "rand_rechts", "modell": "clabel_s1" }),
        );
        assert!(
            a["etikett"]["objekte"][0]["x_mm"].as_f64().unwrap() > 25.0,
            "{a}"
        );
        let (a, _) = rufe(json!({ "befehl": "lage", "etikett": etikett_json(), "lage": "quer" }));
        assert_eq!(a["etikett"]["lage"], "quer");
        assert!(aufruf(&json!({ "befehl": "drehen", "etikett": etikett_json(), "i": 9 })).is_err());
    }
    #[test]
    fn rand_und_raster() {
        // B1: 48-mm-Druckkopf, auf 50 mm also knapp 1 mm je Seite nicht bedruckbar
        let (v, _) =
            aufruf(&json!({ "befehl": "zeichnen", "etikett": etikett_json(), "modell": "b1" }))
                .unwrap();
        let r = v["rand"]["mm"].as_f64().unwrap();
        assert!(r > 0.9 && r < 1.0, "{r}");
        assert!(v["rand"]["text"].as_str().unwrap().contains("druckbar"));
        // D530 Pro erreicht die ganze Breite
        let (v, _) = aufruf(
            &json!({ "befehl": "zeichnen", "etikett": etikett_json(), "modell": "d530_pro" }),
        )
        .unwrap();
        assert_eq!(v["rand"]["mm"], 0.0);
        // Alle ans Raster: der Text liegt bei y = 15, der Rahmen bei 1
        let mut e = etikett_json();
        e["objekte"][1]["x_mm"] = json!(2.3);
        let (v, _) = aufruf(&json!({ "befehl": "alle_ans_raster", "etikett": e, "raster": 1.0, "modell": "clabel_s1" })).unwrap();
        assert!(v["anzahl"].as_u64().unwrap() >= 1);
        assert_eq!(v["etikett"]["objekte"][1]["x_mm"], 2.0);
    }
    #[test]
    fn formate_und_einlesen() {
        let (v, _) = aufruf(&json!({ "befehl": "formate", "modell": "clabel_s1" })).unwrap();
        assert_eq!(v["formate"][0], json!([50.0, 30.0, 2.0]));
        assert_eq!(v["grenzen"], json!([20.0, 75.0, 15.0, 200.0]));
        let text = etikett_json().to_string();
        let (v, _) = aufruf(&json!({ "befehl": "einlesen", "text": text })).unwrap();
        assert_eq!(v["etikett"]["breite_mm"], 50.0);
        assert!(aufruf(&json!({ "befehl": "einlesen", "text": "{kein json" })).is_err());
    }
    #[test]
    fn qr_typen_und_felder() {
        let (v, _) = aufruf(&json!({ "befehl": "qr_typen" })).unwrap();
        let typen = v["typen"].as_array().unwrap();
        assert!(typen.len() >= 12, "{}", typen.len());
        assert!(typen.iter().any(|t| t["schluessel"] == "wlan"));
        // Text → WLAN: der freie Text bleibt in den Feldern
        let q = json!({ "art": "qr_code", "x_mm": 1.0, "y_mm": 1.0, "inhalt": "Hallo", "groesse_mm": 20.0 });
        let (v, _) = aufruf(&json!({ "befehl": "qr_typ", "objekt": q, "typ": "wlan" })).unwrap();
        assert_eq!(v["objekt"]["typ"], "wlan");
        assert_eq!(v["objekt"]["felder"]["text"], "Hallo");
        // ohne Passwort meldet die Prüfung einen Fehler, der Inhalt bleibt leer
        let (v, _) = aufruf(&json!({ "befehl": "qr_feld", "objekt": v["objekt"], "schluessel": "ssid", "wert": "Gast" })).unwrap();
        assert_ne!(v["pruefung"], "ok");
        assert_eq!(v["objekt"]["inhalt"], "");
        let (v, _) = aufruf(&json!({ "befehl": "qr_feld", "objekt": v["objekt"], "schluessel": "passwort", "wert": "geheim123" })).unwrap();
        assert!(
            v["objekt"]["inhalt"].as_str().unwrap().starts_with("WIFI:"),
            "{}",
            v["objekt"]["inhalt"]
        );
        assert_eq!(v["pruefung"], "ok");
        let (v, _) = aufruf(&json!({ "befehl": "qr_feld", "objekt": v["objekt"], "schluessel": "ssid", "wert": "{Netz}" })).unwrap();
        assert_eq!(v["pruefung"], "tabelle");
    }
    const SVG: &str = "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIyMCIgaGVpZ2h0PSIxMCI+PHJlY3Qgd2lkdGg9IjIwIiBoZWlnaHQ9IjEwIi8+PC9zdmc+";
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAACgAAAAUCAAAAADaLSBnAAAAEElEQVR4nGNgGAWjYBSQAgADNAABbnWNbAAAAABJRU5ErkJggg==";

    #[test]
    fn bilder_laden_und_aendern() {
        let et = json!({ "breite_mm": 50.0, "hoehe_mm": 30.0, "luecke_mm": 2.0, "objekte": [] });
        // Rasterbild 40 × 20 Pixel, schwarz: Strich, höchstens 40 mm mit Rand
        let (v, _) = aufruf(
            &json!({ "befehl": "bild_laden", "etikett": et, "daten": PNG, "name": "Logo.png" }),
        )
        .unwrap();
        assert_eq!(v["info"]["art"], "raster");
        assert_eq!(v["info"]["px"], json!([40, 20]));
        let o = &v["objekt"];
        assert_eq!(o["art"], "bild");
        assert_eq!(o["merkmale"]["name"], "Logo");
        assert_eq!(o["darstellung"], "strich");
        let (b, h) = (
            o["breite_mm"].as_f64().unwrap(),
            o["hoehe_mm"].as_f64().unwrap(),
        );
        assert!((b / h - 2.0).abs() < 0.1 && b <= 40.0, "{b} × {h}");
        let (i, _) = aufruf(&json!({ "befehl": "bild_info", "objekt": o })).unwrap();
        assert_eq!(i["art"], "raster");
        // durch eine SVG-Grafik ersetzen: Lage bleibt, Name auch
        let (v, _) = aufruf(&json!({ "befehl": "bild_laden", "etikett": et, "daten": SVG, "name": "x.svg", "objekt": o })).unwrap();
        assert_eq!(v["info"]["art"], "svg");
        assert_eq!(v["objekt"]["x_mm"], o["x_mm"]);
        assert_eq!(v["objekt"]["merkmale"]["name"], "Logo");
        let (i, _) = aufruf(&json!({ "befehl": "bild_info", "objekt": v["objekt"] })).unwrap();
        assert_eq!(i["art"], "svg");
        // Breite setzen, Seitenverhältnis 2:1 bleibt; einpassen füllt das Etikett
        let (v, _) = aufruf(&json!({ "befehl": "bild_aendern", "objekt": v["objekt"], "etikett": et, "was": "breite", "wert": 30.0 })).unwrap();
        assert_eq!(v["objekt"]["hoehe_mm"], 15.0);
        let (v, _) = aufruf(&json!({ "befehl": "bild_aendern", "objekt": v["objekt"], "etikett": et, "was": "einpassen" })).unwrap();
        assert_eq!(v["objekt"]["breite_mm"], 50.0);
        assert_eq!(v["objekt"]["hoehe_mm"], 25.0);
        assert!(aufruf(
            &json!({ "befehl": "bild_laden", "etikett": et, "daten": "a2FwdXR0", "name": "k.png" })
        )
        .is_err());
    }
    #[test]
    fn symbole_nachgereicht() {
        let et = json!({ "breite_mm": 50.0, "hoehe_mm": 30.0, "luecke_mm": 2.0, "objekte": [] });
        let datei = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../kern/assets/symbole.bin"
        ))
        .unwrap();
        needalabel_kern::symbole::daten_setzen(datei);
        let (v, _) =
            aufruf(&json!({ "befehl": "symbole_suchen", "anfrage": "zerbrechlich", "anzahl": 5 }))
                .unwrap();
        assert_eq!(v["geladen"], true);
        assert!(v["gesamt"].as_u64().unwrap() >= 1);
        let erster = &v["treffer"][0];
        assert!(erster["svg"].as_str().unwrap().starts_with("<svg"));
        assert_eq!(v["bereiche"][0], "Kennzeichnung");
        // englisch, nur ein Bereich
        let (v, _) =
            aufruf(&json!({ "befehl": "symbole_suchen", "anfrage": "fragile", "bereich": 0 }))
                .unwrap();
        assert!(v["treffer"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["bereich"] == 0));
        // mittig: halb so groß wie die kürzere Seite (15 mm), Strich, Name des Symbols
        let k = erster["kennung"].clone();
        let (o, _) =
            aufruf(&json!({ "befehl": "symbol_objekt", "kennung": k, "etikett": et })).unwrap();
        let o = &o["objekt"];
        assert_eq!(o["art"], "bild");
        assert_eq!(o["darstellung"], "strich");
        assert_eq!(o["merkmale"]["name"], erster["name"]);
        assert!(
            (o["breite_mm"]
                .as_f64()
                .unwrap()
                .max(o["hoehe_mm"].as_f64().unwrap())
                - 15.0)
                .abs()
                < 0.01
        );
        // an einer Stelle: linke obere Ecke dort
        let (o, _) = aufruf(
            &json!({ "befehl": "symbol_objekt", "kennung": k, "etikett": et, "an": [4.0, 6.0] }),
        )
        .unwrap();
        assert!(o["objekt"]["x_mm"].as_f64().unwrap() >= 4.0 - 0.01);
        // nicht über den Rand hinaus
        let (o, _) = aufruf(
            &json!({ "befehl": "symbol_objekt", "kennung": k, "etikett": et, "an": [4.0, 26.0] }),
        )
        .unwrap();
        let o = &o["objekt"];
        assert!(
            o["y_mm"].as_f64().unwrap() + o["hoehe_mm"].as_f64().unwrap() <= 30.0 + 0.01,
            "{o}"
        );
        assert!(aufruf(
            &json!({ "befehl": "symbol_objekt", "kennung": "gibt:esnicht", "etikett": et })
        )
        .is_err());
    }
}
