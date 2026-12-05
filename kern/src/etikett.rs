//! Datenmodell eines Etiketts: Format und Objekte, alle Maße in Millimetern.
//!
//! Wird als JSON gespeichert (Vorlage). Koordinaten: Ursprung oben links, y nach unten.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Etikett {
    pub breite_mm: f32,
    pub hoehe_mm: f32,
    /// Lücke zwischen zwei Etiketten auf dem Trägerpapier
    pub luecke_mm: f32,
    pub objekte: Vec<Objekt>,
    /// Beispielwerte der Tabellenspalten (`{Spalte}`) für Editor, Vorschau und neue Tabellen
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub beispielwerte: BTreeMap<String, String>,
    /// Hoch- oder Querformat beim Gestalten; `breite_mm`/`hoehe_mm` bleiben die Maße, wie das
    /// Etikett aus dem Drucker kommt
    #[serde(default, skip_serializing_if = "Lage::ist_hoch")]
    pub lage: Lage,
}

/// Lage beim Gestalten. Gedruckt wird immer so, wie das Etikett aus dem Drucker kommt; ein quer
/// gestaltetes Etikett wird dafür um 90° gedreht.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lage {
    #[default]
    Hoch,
    /// quer, im Uhrzeigersinn gedreht gedruckt: der linke Rand der Gestaltung kommt zuerst heraus
    Quer,
    /// quer, gegen den Uhrzeigersinn gedreht gedruckt: der rechte Rand kommt zuerst heraus
    QuerGegen,
}

impl Lage {
    pub fn ist_hoch(&self) -> bool {
        *self == Lage::Hoch
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ausrichtung {
    #[default]
    Links,
    Mitte,
    Rechts,
}

/// Angaben für die Objektliste, gleich für alle Objektarten
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Merkmale {
    /// eigener Name (leer: die Liste beschreibt das Objekt nach Art und Inhalt)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// weder angezeigt noch gedruckt, bleibt aber erhalten
    #[serde(default, skip_serializing_if = "ist_falsch")]
    pub ausgeblendet: bool,
    /// auf der Fläche nicht anklickbar und nicht verschiebbar (in der Liste weiter wählbar)
    #[serde(default, skip_serializing_if = "ist_falsch")]
    pub gesperrt: bool,
}

impl Merkmale {
    pub fn ist_leer(&self) -> bool {
        *self == Merkmale::default()
    }
}

fn ist_falsch(v: &bool) -> bool {
    !*v
}

/// Text; `x_mm` bezieht sich je nach Ausrichtung auf den linken Rand, die Mitte oder den
/// rechten Rand, `y_mm` auf die Oberkante (Oberlänge) der ersten Zeile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextObjekt {
    pub x_mm: f32,
    pub y_mm: f32,
    pub inhalt: String,
    pub groesse_pt: f32,
    #[serde(default)]
    pub fett: bool,
    #[serde(default)]
    pub ausrichtung: Ausrichtung,
    /// Feste Feldbreite: Dann ist (x, y) die linke obere Ecke des Felds und der Text wird
    /// darin ausgerichtet. Ohne Feld wächst der Text frei ab dem Ankerpunkt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feld_breite_mm: Option<f32>,
    /// Feste Feldhöhe (nur zusammen mit der Breite sinnvoll)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feld_hoehe_mm: Option<f32>,
    /// Was passiert, wenn der Inhalt nicht ins Feld passt
    #[serde(default)]
    pub anpassen: Anpassung,
    /// kleinste Schrift beim Verkleinern
    #[serde(default = "mindestgroesse")]
    pub min_groesse_pt: f32,
    /// Drehung im Uhrzeigersinn um den Ankerpunkt (x, y): 0, 90, 180 oder 270 Grad
    #[serde(default, skip_serializing_if = "ist_null_u16")]
    pub drehung: u16,
    /// Name, Sichtbarkeit und Sperre in der Objektliste
    #[serde(default, skip_serializing_if = "Merkmale::ist_leer")]
    pub merkmale: Merkmale,
}

fn mindestgroesse() -> f32 {
    6.0
}

impl Default for TextObjekt {
    fn default() -> Self {
        TextObjekt {
            x_mm: 0.0,
            y_mm: 0.0,
            inhalt: String::new(),
            groesse_pt: 12.0,
            fett: false,
            ausrichtung: Ausrichtung::Links,
            feld_breite_mm: None,
            feld_hoehe_mm: None,
            anpassen: Anpassung::default(),
            min_groesse_pt: mindestgroesse(),
            drehung: 0,
            merkmale: Merkmale::default(),
        }
    }
}

/// Verhalten bei zu langem Inhalt in einem Textfeld (z. B. aus einer Tabelle)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anpassung {
    /// erst an Wortgrenzen umbrechen, dann bis zur Mindestgröße verkleinern
    #[default]
    UmbrechenUndVerkleinern,
    /// nur verkleinern (Zeilen bleiben, wie sie sind)
    Verkleinern,
    /// nur umbrechen
    Umbrechen,
    /// nichts anpassen, am Feldrand abschneiden
    Abschneiden,
}

impl Anpassung {
    pub const ALLE: [Anpassung; 4] =
        [Anpassung::UmbrechenUndVerkleinern, Anpassung::Verkleinern, Anpassung::Umbrechen, Anpassung::Abschneiden];

    pub fn index(self) -> usize {
        Self::ALLE.iter().position(|a| *a == self).unwrap_or(0)
    }

    pub fn aus_index(i: usize) -> Self {
        Self::ALLE.get(i).copied().unwrap_or_default()
    }

    pub fn umbrechen(self) -> bool {
        matches!(self, Anpassung::UmbrechenUndVerkleinern | Anpassung::Umbrechen)
    }

    pub fn verkleinern(self) -> bool {
        matches!(self, Anpassung::UmbrechenUndVerkleinern | Anpassung::Verkleinern)
    }
}

/// Rechteckiger Rahmen; die Linie liegt innerhalb des Rechtecks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RahmenObjekt {
    pub x_mm: f32,
    pub y_mm: f32,
    pub breite_mm: f32,
    pub hoehe_mm: f32,
    pub staerke_mm: f32,
    /// Name, Sichtbarkeit und Sperre in der Objektliste
    #[serde(default, skip_serializing_if = "Merkmale::ist_leer")]
    pub merkmale: Merkmale,
}

/// Gefüllte Fläche mit Grauwert wie im Bildprogramm (0 = weiß, 100 = schwarz).
/// Wird mit Punktraster und Kennlinie gedruckt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlaechenObjekt {
    pub x_mm: f32,
    pub y_mm: f32,
    pub breite_mm: f32,
    pub hoehe_mm: f32,
    pub grau_prozent: f32,
    /// Name, Sichtbarkeit und Sperre in der Objektliste
    #[serde(default, skip_serializing_if = "Merkmale::ist_leer")]
    pub merkmale: Merkmale,
}

/// Strichcode-Arten
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codeart {
    #[default]
    Code128,
    Ean13,
    Ean8,
    Code39,
}

impl Codeart {
    pub const ALLE: [Codeart; 4] = [Codeart::Code128, Codeart::Ean13, Codeart::Ean8, Codeart::Code39];

    pub fn name(self) -> &'static str {
        match self {
            Codeart::Code128 => "Code 128",
            Codeart::Ean13 => "EAN-13",
            Codeart::Ean8 => "EAN-8",
            Codeart::Code39 => "Code 39",
        }
    }

    pub fn index(self) -> usize {
        Self::ALLE.iter().position(|c| *c == self).unwrap_or(0)
    }

    pub fn aus_index(i: usize) -> Self {
        Self::ALLE.get(i).copied().unwrap_or_default()
    }
}

/// Strichcode. `breite_mm` ist die gewünschte Breite: Die Striche liegen auf ganzen
/// Druckpunkten, die Modulbreite ist die größte Punktzahl, mit der der Code hineinpasst.
/// `hoehe_mm` ist die Strichhöhe; der Klartext kommt darunter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarcodeObjekt {
    pub x_mm: f32,
    pub y_mm: f32,
    pub inhalt: String,
    #[serde(default)]
    pub code: Codeart,
    pub breite_mm: f32,
    pub hoehe_mm: f32,
    #[serde(default = "wahr")]
    pub klartext: bool,
    /// Drehung im Uhrzeigersinn um den Ankerpunkt (x, y): 0, 90, 180 oder 270 Grad
    #[serde(default, skip_serializing_if = "ist_null_u16")]
    pub drehung: u16,
    /// Name, Sichtbarkeit und Sperre in der Objektliste
    #[serde(default, skip_serializing_if = "Merkmale::ist_leer")]
    pub merkmale: Merkmale,
}

fn wahr() -> bool {
    true
}

/// Fehlerkorrektur des QR-Codes: L 7 %, M 15 %, Q 25 %, H 30 % lesbar trotz Schaden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fehlerkorrektur {
    L,
    #[default]
    M,
    Q,
    H,
}

impl Fehlerkorrektur {
    pub const ALLE: [Fehlerkorrektur; 4] = [Fehlerkorrektur::L, Fehlerkorrektur::M, Fehlerkorrektur::Q, Fehlerkorrektur::H];

    pub fn index(self) -> usize {
        Self::ALLE.iter().position(|f| *f == self).unwrap_or(1)
    }

    pub fn aus_index(i: usize) -> Self {
        Self::ALLE.get(i).copied().unwrap_or_default()
    }
}

/// QR-Code. `groesse_mm` ist die gewünschte Kantenlänge; die Module liegen auf ganzen
/// Druckpunkten, der Code wird so groß wie möglich, aber nicht größer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QrObjekt {
    pub x_mm: f32,
    pub y_mm: f32,
    /// fertiger Inhalt (beim Typ „text“ die Quelle, sonst aus den Feldern erzeugt)
    pub inhalt: String,
    pub groesse_mm: f32,
    #[serde(default)]
    pub fehlerkorrektur: Fehlerkorrektur,
    /// Inhaltstyp aus [`crate::qrdaten::TYPEN`], z. B. „wlan“ oder „vcard“
    #[serde(default = "text_typ")]
    pub typ: String,
    /// Eingaben der Maske des Typs
    #[serde(default)]
    pub felder: std::collections::BTreeMap<String, String>,
    /// Drehung im Uhrzeigersinn um den Ankerpunkt (x, y): 0, 90, 180 oder 270 Grad
    #[serde(default, skip_serializing_if = "ist_null_u16")]
    pub drehung: u16,
    /// Name, Sichtbarkeit und Sperre in der Objektliste
    #[serde(default, skip_serializing_if = "Merkmale::ist_leer")]
    pub merkmale: Merkmale,
}

fn text_typ() -> String {
    "text".into()
}

impl QrObjekt {
    /// QR-Code mit freiem Text
    pub fn text(x_mm: f32, y_mm: f32, inhalt: &str, groesse_mm: f32, fehlerkorrektur: Fehlerkorrektur) -> Self {
        QrObjekt {
            x_mm,
            y_mm,
            inhalt: inhalt.into(),
            groesse_mm,
            fehlerkorrektur,
            typ: text_typ(),
            felder: [("text".to_string(), inhalt.to_string())].into(),
            drehung: 0,
            merkmale: Merkmale::default(),
        }
    }
}

/// Wie ein Bild gedruckt wird
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bilddarstellung {
    /// Fotos: Graustufen mit Punktraster und Kennlinie
    #[default]
    Graustufen,
    /// Logos, Zeichnungen: hell/dunkel an der 50-%-Schwelle, gestochen scharf
    Strich,
}

impl Bilddarstellung {
    pub const ALLE: [Bilddarstellung; 2] = [Bilddarstellung::Graustufen, Bilddarstellung::Strich];

    pub fn index(self) -> usize {
        Self::ALLE.iter().position(|d| *d == self).unwrap_or(0)
    }

    pub fn aus_index(i: usize) -> Self {
        Self::ALLE.get(i).copied().unwrap_or_default()
    }
}

/// Bild in einem Feld. Quelle: `datei` (Pfad, im Seriendruck z. B. „{Bild}“ aus der Tabelle),
/// sonst das eingebettete Bild `daten` (PNG oder PDF in Base64, siehe [`crate::bild::einbetten`]).
/// Bei PDFs wird die Seite `seite` gezeigt; `drehung` dreht die Quelle im Uhrzeigersinn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BildObjekt {
    pub x_mm: f32,
    pub y_mm: f32,
    pub breite_mm: f32,
    pub hoehe_mm: f32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub daten: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub datei: String,
    #[serde(default)]
    pub darstellung: Bilddarstellung,
    /// Seitenverhältnis behalten (im Feld zentriert) statt auf das Feld zu strecken
    #[serde(default = "wahr")]
    pub seitenverhaeltnis: bool,
    /// PDF-Seite, ab 0
    #[serde(default, skip_serializing_if = "ist_null")]
    pub seite: u32,
    /// Drehung im Uhrzeigersinn: 0, 90, 180 oder 270 Grad
    #[serde(default, skip_serializing_if = "ist_null_u16")]
    pub drehung: u16,
    /// Name, Sichtbarkeit und Sperre in der Objektliste
    #[serde(default, skip_serializing_if = "Merkmale::ist_leer")]
    pub merkmale: Merkmale,
}

fn ist_null(v: &u32) -> bool {
    *v == 0
}

fn ist_null_u16(v: &u16) -> bool {
    *v == 0
}

impl BildObjekt {
    /// Leeres Bild-Objekt im Feld (Seitenverhältnis behalten, Strich)
    pub fn neu(x_mm: f32, y_mm: f32, breite_mm: f32, hoehe_mm: f32) -> Self {
        BildObjekt {
            x_mm,
            y_mm,
            breite_mm,
            hoehe_mm,
            daten: String::new(),
            datei: String::new(),
            darstellung: Bilddarstellung::Strich,
            seitenverhaeltnis: true,
            seite: 0,
            drehung: 0,
            merkmale: Merkmale::default(),
        }
    }

    /// Um 90° drehen (im Uhrzeigersinn oder dagegen); das Feld dreht um seine Mitte mit.
    pub fn drehen(&mut self, uhrzeigersinn: bool) {
        self.drehung = (self.drehung + if uhrzeigersinn { 90 } else { 270 }) % 360;
        let (cx, cy) = (self.x_mm + self.breite_mm / 2.0, self.y_mm + self.hoehe_mm / 2.0);
        std::mem::swap(&mut self.breite_mm, &mut self.hoehe_mm);
        self.x_mm = cx - self.breite_mm / 2.0;
        self.y_mm = cy - self.hoehe_mm / 2.0;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "art", rename_all = "snake_case")]
pub enum Objekt {
    Text(TextObjekt),
    Rahmen(RahmenObjekt),
    Flaeche(FlaechenObjekt),
    Barcode(BarcodeObjekt),
    QrCode(QrObjekt),
    Bild(BildObjekt),
}

impl Objekt {
    /// Drehung um den Ankerpunkt (die Position), mit der gezeichnet wird (Text, Barcode,
    /// QR-Code). Bilder drehen ihren Inhalt im Feld, Rahmen und Flächen tauschen nur Breite
    /// und Höhe – dort 0.
    pub fn drehung(&self) -> u16 {
        match self {
            Objekt::Text(t) => t.drehung % 360,
            Objekt::Barcode(b) => b.drehung % 360,
            Objekt::QrCode(q) => q.drehung % 360,
            _ => 0,
        }
    }

    /// Drehung für das Zeichnen setzen (nur Text, Barcode, QR-Code)
    pub fn drehung_setzen(&mut self, grad: u16) {
        match self {
            Objekt::Text(t) => t.drehung = grad % 360,
            Objekt::Barcode(b) => b.drehung = grad % 360,
            Objekt::QrCode(q) => q.drehung = grad % 360,
            _ => {}
        }
    }

    /// Um 90° drehen, im Uhrzeigersinn oder dagegen. Rahmen, Flächen und Bilder drehen um ihre
    /// Mitte, Text, Barcode und QR-Code um ihren Ankerpunkt (die Oberfläche rückt sie danach so,
    /// dass die sichtbare Mitte stehen bleibt).
    pub fn drehen(&mut self, uhrzeigersinn: bool) {
        let schritt = if uhrzeigersinn { 90 } else { 270 };
        let tauschen = |x: &mut f32, y: &mut f32, b: &mut f32, h: &mut f32| {
            let (cx, cy) = (*x + *b / 2.0, *y + *h / 2.0);
            std::mem::swap(b, h);
            (*x, *y) = (cx - *b / 2.0, cy - *h / 2.0);
        };
        match self {
            Objekt::Rahmen(r) => tauschen(&mut r.x_mm, &mut r.y_mm, &mut r.breite_mm, &mut r.hoehe_mm),
            Objekt::Flaeche(f) => tauschen(&mut f.x_mm, &mut f.y_mm, &mut f.breite_mm, &mut f.hoehe_mm),
            Objekt::Bild(b) => b.drehen(uhrzeigersinn),
            o => {
                let d = o.drehung();
                o.drehung_setzen(d + schritt);
            }
        }
    }

    pub fn merkmale(&self) -> &Merkmale {
        match self {
            Objekt::Text(t) => &t.merkmale,
            Objekt::Rahmen(r) => &r.merkmale,
            Objekt::Flaeche(f) => &f.merkmale,
            Objekt::Barcode(b) => &b.merkmale,
            Objekt::QrCode(q) => &q.merkmale,
            Objekt::Bild(b) => &b.merkmale,
        }
    }

    pub fn merkmale_mut(&mut self) -> &mut Merkmale {
        match self {
            Objekt::Text(t) => &mut t.merkmale,
            Objekt::Rahmen(r) => &mut r.merkmale,
            Objekt::Flaeche(f) => &mut f.merkmale,
            Objekt::Barcode(b) => &mut b.merkmale,
            Objekt::QrCode(q) => &mut q.merkmale,
            Objekt::Bild(b) => &mut b.merkmale,
        }
    }

    /// weder angezeigt noch gedruckt
    pub fn ausgeblendet(&self) -> bool {
        self.merkmale().ausgeblendet
    }

    /// auf der Fläche nicht anklickbar und nicht verschiebbar
    pub fn gesperrt(&self) -> bool {
        self.merkmale().gesperrt
    }

    /// Art des Objekts („Text“, „Rahmen“ …)
    pub fn name(&self) -> &'static str {
        match self {
            Objekt::Text(_) => "Text",
            Objekt::Rahmen(_) => "Rahmen",
            Objekt::Flaeche(_) => "Fläche",
            Objekt::Barcode(_) => "Barcode",
            Objekt::QrCode(_) => "QR-Code",
            Objekt::Bild(_) => "Bild",
        }
    }

    pub fn position(&self) -> (f32, f32) {
        match self {
            Objekt::Text(t) => (t.x_mm, t.y_mm),
            Objekt::Rahmen(r) => (r.x_mm, r.y_mm),
            Objekt::Flaeche(f) => (f.x_mm, f.y_mm),
            Objekt::Barcode(b) => (b.x_mm, b.y_mm),
            Objekt::QrCode(q) => (q.x_mm, q.y_mm),
            Objekt::Bild(b) => (b.x_mm, b.y_mm),
        }
    }

    pub fn verschieben(&mut self, dx_mm: f32, dy_mm: f32) {
        let (x, y) = match self {
            Objekt::Text(t) => (&mut t.x_mm, &mut t.y_mm),
            Objekt::Rahmen(r) => (&mut r.x_mm, &mut r.y_mm),
            Objekt::Flaeche(f) => (&mut f.x_mm, &mut f.y_mm),
            Objekt::Barcode(b) => (&mut b.x_mm, &mut b.y_mm),
            Objekt::QrCode(q) => (&mut q.x_mm, &mut q.y_mm),
            Objekt::Bild(b) => (&mut b.x_mm, &mut b.y_mm),
        };
        *x += dx_mm;
        *y += dy_mm;
    }
}

impl Etikett {
    pub fn leer(breite_mm: f32, hoehe_mm: f32, luecke_mm: f32) -> Self {
        Etikett { breite_mm, hoehe_mm, luecke_mm, objekte: Vec::new(), beispielwerte: BTreeMap::new(), lage: Lage::Hoch }
    }

    /// Breite und Höhe der Gestaltungsfläche (im Querformat vertauscht)
    pub fn ansicht_mm(&self) -> (f32, f32) {
        if self.lage.ist_hoch() { (self.breite_mm, self.hoehe_mm) } else { (self.hoehe_mm, self.breite_mm) }
    }

    /// Startetikett für den Durchstich: Rahmen, Überschrift, Text, Graufläche.
    pub fn beispiel() -> Self {
        Etikett {
            breite_mm: 100.0,
            hoehe_mm: 150.0,
            luecke_mm: 3.0,
            objekte: vec![
                Objekt::Rahmen(RahmenObjekt {
                    x_mm: 2.0,
                    y_mm: 2.0,
                    breite_mm: 96.0,
                    hoehe_mm: 146.0,
                    staerke_mm: 0.5,
                    merkmale: Default::default(),
                }),
                Objekt::Text(TextObjekt {
                    x_mm: 50.0,
                    y_mm: 8.0,
                    inhalt: "Labelstudio".into(),
                    groesse_pt: 24.0,
                    fett: true,
                    ausrichtung: Ausrichtung::Mitte,
                    ..TextObjekt::default()
                }),
                Objekt::Text(TextObjekt {
                    x_mm: 8.0,
                    y_mm: 25.0,
                    inhalt: "Erster Durchstich\nÄpfel, Öl, Übermaß, Größe".into(),
                    groesse_pt: 12.0,
                    fett: false,
                    ausrichtung: Ausrichtung::Links,
                    ..TextObjekt::default()
                }),
                Objekt::Flaeche(FlaechenObjekt {
                    x_mm: 8.0,
                    y_mm: 45.0,
                    breite_mm: 40.0,
                    hoehe_mm: 20.0,
                    grau_prozent: 30.0,
                    merkmale: Default::default(),
                }),
                Objekt::Flaeche(FlaechenObjekt {
                    x_mm: 52.0,
                    y_mm: 45.0,
                    breite_mm: 40.0,
                    hoehe_mm: 20.0,
                    grau_prozent: 70.0,
                    merkmale: Default::default(),
                }),
            ],
            beispielwerte: BTreeMap::new(),
            lage: Lage::Hoch,
        }
    }

    pub fn als_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("Etikett lässt sich immer als JSON schreiben")
    }

    pub fn aus_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}
