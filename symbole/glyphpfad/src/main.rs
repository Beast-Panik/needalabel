// Text als SVG-Pfad: glyphpfad <schrift.ttf> <text> <groesse_px> <mitte_x> <grundlinie_y>
use ab_glyph::{Font, FontRef, OutlineCurve, PxScale, ScaleFont};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let daten = std::fs::read(&a[1]).unwrap();
    let font = FontRef::try_from_slice(&daten).unwrap();
    let groesse: f32 = a[3].parse().unwrap();
    let (mx, gy): (f32, f32) = (a[4].parse().unwrap(), a[5].parse().unwrap());
    let skala = PxScale::from(groesse);
    let sf = font.as_scaled(skala);
    let f = sf.scale_factor();
    // Gesamtbreite
    let mut breite = 0.0;
    let mut vorher = None;
    for c in a[2].chars() {
        let id = font.glyph_id(c);
        if let Some(v) = vorher { breite += sf.kern(v, id); }
        breite += sf.h_advance(id);
        vorher = Some(id);
    }
    let mut x = mx - breite / 2.0;
    let mut d = String::new();
    let mut vorher = None;
    let r = |v: f32| (v * 100.0).round() / 100.0;
    for c in a[2].chars() {
        let id = font.glyph_id(c);
        if let Some(v) = vorher { x += sf.kern(v, id); }
        if let Some(o) = font.outline(id) {
            let p = |pt: ab_glyph::Point| (r(x + pt.x * f.horizontal), r(gy - pt.y * f.vertical));
            let mut letzter: Option<(f32, f32)> = None;
            for k in &o.curves {
                let (start, rest) = match k {
                    OutlineCurve::Line(s, e) => (*s, format!("L{} {}", p(*e).0, p(*e).1)),
                    OutlineCurve::Quad(s, c1, e) => (*s, format!("Q{} {} {} {}", p(*c1).0, p(*c1).1, p(*e).0, p(*e).1)),
                    OutlineCurve::Cubic(s, c1, c2, e) => (*s, format!("C{} {} {} {} {} {}", p(*c1).0, p(*c1).1, p(*c2).0, p(*c2).1, p(*e).0, p(*e).1)),
                };
                let ende = match k { OutlineCurve::Line(_, e) | OutlineCurve::Quad(_, _, e) | OutlineCurve::Cubic(_, _, _, e) => p(*e) };
                if letzter != Some(p(start)) {
                    if letzter.is_some() { d.push('Z'); }
                    d.push_str(&format!("M{} {}", p(start).0, p(start).1));
                }
                d.push_str(&rest);
                letzter = Some(ende);
            }
            if letzter.is_some() { d.push('Z'); }
        }
        x += sf.h_advance(id);
        vorher = Some(id);
    }
    println!("{d}");
}
