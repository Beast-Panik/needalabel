//! Etikettenrollen der NIIMBOT-Drucker und ihre Maße.
//!
//! Der RFID-Chip einer Rolle nennt Barcode, Seriennummer, Zahl der Etiketten und verbrauchte
//! Etiketten, aber **keine Maße**. Die NIIMBOT-App fragt die Maße mit dem Barcode in der
//! NIIMBOT-Cloud ab und hält sie danach nur zwischengespeichert; eine Datenbank liegt der App
//! nicht bei (am 01.12.2026 in Version 6.6.8 nachgesehen). needalabel kennt deshalb die hier
//! bestätigten Rollen, schlägt unbekannte wie die App in der Cloud nach ([`aus_cloud`]) und
//! merkt sich weitere, sobald jemand ihre Größe angibt.

use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

/// Gemerkte Rollen: Barcode → [Breite quer zum Druckkopf, Länge in Vorschubrichtung] in mm
pub type Gemerkt = BTreeMap<String, [f32; 2]>;

/// Bestätigte Rollen: Barcode, Breite, Länge (mm)
pub const BEKANNT: &[(&str, f32, f32)] = &[
    // B1, weiß, mit Lücke, 276 Etiketten – per Testdruck am 01.12.2026 bestätigt
    ("10262260", 50.0, 30.0),
];

/// Maße einer Rolle: zuerst die gemerkten (lassen sich korrigieren), dann die bestätigten
pub fn groesse(barcode: &str, gemerkt: &Gemerkt) -> Option<(f32, f32)> {
    if let Some([b, h]) = gemerkt.get(barcode) {
        return Some((*b, *h));
    }
    BEKANNT.iter().find(|(c, _, _)| *c == barcode).map(|&(_, b, h)| (b, h))
}

/// Schnittstelle, über die die NIIMBOT-App eine Rolle anhand ihres Barcodes nachschlägt.
/// Inoffiziell: ohne Anmeldung nutzbar (am 01.12.2026 geprüft), kann sich aber ändern.
pub const CLOUD_ADRESSE: &str = "https://print.niimbot.com/api/template/getCloudTemplateByOneCode";

/// Maße einer Rolle laut NIIMBOT-Cloud
#[derive(Clone, Debug, PartialEq)]
pub struct CloudRolle {
    /// quer zum Druckkopf
    pub breite_mm: f32,
    /// in Vorschubrichtung
    pub laenge_mm: f32,
    /// Bezeichnung der Rolle (englisch, sonst die erste), z. B. „T50*30-230WHITE-NM“
    pub name: String,
}

/// Maße einer Rolle in der NIIMBOT-Cloud nachschlagen. Gesendet wird nur der Barcode der Rolle.
/// Blockiert bis zu 10 s; die Oberfläche ruft es in einem eigenen Faden auf.
#[cfg(not(target_arch = "wasm32"))]
pub fn aus_cloud(barcode: &str) -> Result<CloudRolle, String> {
    let barcode = barcode.trim();
    if barcode.is_empty() || barcode.len() > 32 || !barcode.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("„{barcode}“ ist kein Rollen-Barcode"));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .into();
    let anfrage = serde_json::json!({ "oneCode": barcode }).to_string();
    let mut antwort = agent
        .post(CLOUD_ADRESSE)
        .header("Content-Type", "application/json")
        // ohne diese Kennung lehnt der Dienst ab; eine Versionsangabe genügt
        .header("niimbot-user-agent", "AppVersionName/999.0.0")
        .send(anfrage)
        .map_err(|e| format!("NIIMBOT-Cloud nicht erreichbar ({e})"))?;
    if !antwort.status().is_success() {
        return Err(format!("NIIMBOT-Cloud antwortet mit Fehler {}", antwort.status().as_u16()));
    }
    let text = antwort.body_mut().read_to_string().map_err(|e| format!("Antwort der NIIMBOT-Cloud unlesbar ({e})"))?;
    cloud_auswerten(&text)
}

/// Im Browser (WebAssembly) schlägt der Kern nicht selbst nach; das übernimmt dort der Adapter.
#[cfg(target_arch = "wasm32")]
pub fn aus_cloud(_barcode: &str) -> Result<CloudRolle, String> {
    Err("Nachschlagen in der NIIMBOT-Cloud geht hier nicht".to_string())
}

/// Antwort der Cloud lesen. `width`/`height` beschreiben die Vorlage so, wie die App sie zeigt;
/// ist sie um 90° oder 270° gedreht (`rotate`), liegt die Rolle andersherum im Drucker.
/// Beispiel 10262260 (B1, 50 × 30 mm quer zum Druckkopf): width 30, height 50, rotate 270.
pub fn cloud_auswerten(json: &str) -> Result<CloudRolle, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| "Antwort der NIIMBOT-Cloud unverständlich".to_string())?;
    let nicht_gefunden = || "Rolle in der NIIMBOT-Cloud nicht gefunden".to_string();
    let d = v.get("data").filter(|d| d.is_object()).ok_or_else(nicht_gefunden)?;
    let zahl = |k: &str| d.get(k).and_then(|x| x.as_f64().or_else(|| x.as_str()?.trim().parse().ok()));
    let (b, h) = (zahl("width").ok_or_else(nicht_gefunden)?, zahl("height").ok_or_else(nicht_gefunden)?);
    let gedreht = matches!(zahl("rotate").unwrap_or(0.0).round() as i64 % 360, 90 | 270 | -90 | -270);
    let (breite, laenge) = if gedreht { (h, b) } else { (b, h) };
    if !(5.0..=500.0).contains(&breite) || !(5.0..=2000.0).contains(&laenge) {
        return Err(format!("NIIMBOT-Cloud nennt unplausible Maße {breite} × {laenge} mm"));
    }
    let namen = d.get("labelNames").and_then(|n| n.as_array()).cloned().unwrap_or_default();
    let name_in = |sprache: Option<&str>| {
        namen
            .iter()
            .filter(|n| sprache.is_none_or(|s| n.get("languageCode").and_then(|c| c.as_str()) == Some(s)))
            .find_map(|n| n.get("name").and_then(|t| t.as_str()).map(str::to_string))
    };
    let name = name_in(Some("en")).or_else(|| name_in(None)).unwrap_or_default();
    Ok(CloudRolle { breite_mm: breite as f32, laenge_mm: laenge as f32, name })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// gekürzte Antwort der Cloud für die Rolle 10262260 (abgefragt am 01.12.2026)
    const ANTWORT_10262260: &str = r#"{"code":1,"message":"成功","data":{"id":154629949,"barcode":"6971501227941",
        "paperType":1,"consumableType":1,"rotate":270,"canvasRotate":90,"height":50,"width":30,"margin":[0,0,0,0],
        "labelNames":[{"languageCode":"zh-cn","languageName":"简体中文","name":"T50*30-220白色"},
                      {"languageCode":"en","languageName":"English","name":"T50*30-230WHITE-NM"}]}}"#;

    #[test]
    fn cloud_antwort_gedreht_wie_im_drucker() {
        let r = cloud_auswerten(ANTWORT_10262260).unwrap();
        assert_eq!(r, CloudRolle { breite_mm: 50.0, laenge_mm: 30.0, name: "T50*30-230WHITE-NM".into() });
        // ungedreht: Breite bleibt Breite
        let ungedreht = ANTWORT_10262260.replace("\"rotate\":270", "\"rotate\":0");
        assert_eq!(cloud_auswerten(&ungedreht).map(|r| (r.breite_mm, r.laenge_mm)), Ok((30.0, 50.0)));
        assert!(cloud_auswerten(r#"{"code":0,"message":"x","data":null}"#).unwrap_err().contains("nicht gefunden"));
        assert!(cloud_auswerten("<html>").is_err());
        assert!(aus_cloud("12 34").is_err());
    }

    /// echte Abfrage – nur auf Wunsch: cargo test -p needalabel-kern -- --ignored cloud_echt
    #[test]
    #[ignore]
    fn cloud_echt() {
        let r = aus_cloud("10262260").unwrap();
        assert_eq!((r.breite_mm, r.laenge_mm), (50.0, 30.0));
    }

    #[test]
    fn gemerkte_rollen_vor_den_bekannten() {
        let mut g = Gemerkt::new();
        assert_eq!(groesse("10262260", &g), Some((50.0, 30.0)));
        assert_eq!(groesse("99999999", &g), None);
        g.insert("99999999".into(), [40.0, 30.0]);
        g.insert("10262260".into(), [50.0, 25.0]);
        assert_eq!(groesse("99999999", &g), Some((40.0, 30.0)));
        assert_eq!(groesse("10262260", &g), Some((50.0, 25.0)));
    }
}
