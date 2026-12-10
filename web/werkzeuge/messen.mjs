// Ladezeit und Zeichenzeit des Kerns als WebAssembly messen (Node, V8 wie in Chrome).
// Aufruf: node werkzeuge/messen.mjs <needalabel_web.wasm>
// Mit AUSGABE=<ordner> schreibt es Etiketten und Bilder für examples/vergleich.rs.
import { readFileSync, writeFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

const datei = process.argv[2];
const bytes = readFileSync(datei);
let t0 = performance.now();
const { instance } = await WebAssembly.instantiate(bytes, {
  // Platzhalter von wasm-bindgen (über zip → getrandom); ohne die CLI von wasm-bindgen genügen Stummel
  __wbindgen_externref_xform__: { __wbindgen_externref_statics_end: () => {}, __wbindgen_externref_table_set_null: () => {}, __wbindgen_externref_table_grow: () => 0 },
  __wbindgen_placeholder__: { __wbindgen_describe: () => {} },
});
const laden = performance.now() - t0;
const w = instance.exports;

function vorschau(etikett, modell) {
  const json = new TextEncoder().encode(JSON.stringify(etikett));
  const z = w.speicher_holen(json.length);
  new Uint8Array(w.memory.buffer, z, json.length).set(json);
  const status = w.vorschau(z, json.length, modell);
  w.speicher_freigeben(z, json.length);
  const daten = new Uint8Array(w.memory.buffer, w.ergebnis_zeiger(), w.ergebnis_laenge());
  if (status !== 0) throw new Error(new TextDecoder().decode(daten));
  return { breite: w.bild_breite(), hoehe: w.bild_hoehe(), schwarz: zaehlen(daten) };
}

function zaehlen(d) {
  let n = 0;
  for (const b of d) for (let i = 0; i < 8; i++) if (!(b & (0x80 >> i))) n++;
  return n;
}

const klein = {
  breite_mm: 50, hoehe_mm: 30, luecke_mm: 2,
  objekte: [
    { art: "rahmen", x_mm: 1, y_mm: 1, breite_mm: 48, hoehe_mm: 28, staerke_mm: 0.4 },
    { art: "text", x_mm: 3, y_mm: 2, inhalt: "Vorratsglas", groesse_pt: 14, fett: true, ausrichtung: "links", anpassen: "umbrechen_und_verkleinern", min_groesse_pt: 6 },
    { art: "text", x_mm: 3, y_mm: 9, inhalt: "abgefüllt 10.12.2026\n21,5 °C", groesse_pt: 9, fett: false, ausrichtung: "links", anpassen: "umbrechen_und_verkleinern", min_groesse_pt: 6 },
    { art: "barcode", x_mm: 3, y_mm: 17, inhalt: "4006381333931", code: "ean13", breite_mm: 28, hoehe_mm: 8, klartext: true },
    { art: "qr_code", x_mm: 34, y_mm: 14, inhalt: "https://example.org/glas/42", groesse_mm: 13 },
  ],
};
const gross = {
  breite_mm: 100, hoehe_mm: 150, luecke_mm: 3,
  objekte: [
    { art: "rahmen", x_mm: 2, y_mm: 2, breite_mm: 96, hoehe_mm: 146, staerke_mm: 0.5 },
    { art: "text", x_mm: 50, y_mm: 8, inhalt: "needalabel", groesse_pt: 24, fett: true, ausrichtung: "mitte", anpassen: "umbrechen_und_verkleinern", min_groesse_pt: 6 },
    { art: "text", x_mm: 8, y_mm: 25, inhalt: "Erster Durchstich\nÄpfel, Öl, Übermaß, Größe", groesse_pt: 12, fett: false, ausrichtung: "links", anpassen: "umbrechen_und_verkleinern", min_groesse_pt: 6 },
    { art: "flaeche", x_mm: 8, y_mm: 45, breite_mm: 40, hoehe_mm: 20, grau_prozent: 30 },
    { art: "flaeche", x_mm: 52, y_mm: 45, breite_mm: 40, hoehe_mm: 20, grau_prozent: 70 },
    { art: "barcode", x_mm: 8, y_mm: 75, inhalt: "NEEDALABEL-2026", code: "code128", breite_mm: 84, hoehe_mm: 20, klartext: true },
    { art: "qr_code", x_mm: 30, y_mm: 105, inhalt: "https://example.org/etikett", groesse_mm: 40 },
  ],
};

const erg = { datei: datei.split("/").pop(), groesse_mb: +(bytes.length / 1e6).toFixed(2), laden_ms: +laden.toFixed(0) };
for (const [name, et, modell] of [["S1 50x30", klein, 3], ["D530 100x150", gross, 0]]) {
  t0 = performance.now();
  const r = vorschau(et, modell);
  writeFileSync(`${process.env.AUSGABE ?? '.'}/${modell}.json`, JSON.stringify(et));
  writeFileSync(`${process.env.AUSGABE ?? '.'}/${modell}.bin`, new Uint8Array(w.memory.buffer, w.ergebnis_zeiger(), w.ergebnis_laenge()));
  const erst = performance.now() - t0;
  const zeiten = [];
  for (let i = 0; i < 20; i++) {
    t0 = performance.now();
    vorschau(et, modell);
    zeiten.push(performance.now() - t0);
  }
  zeiten.sort((a, b) => a - b);
  erg[name] = { bild: `${r.breite}x${r.hoehe}`, schwarz: r.schwarz, erstes_ms: +erst.toFixed(1), median_ms: +zeiten[10].toFixed(1), max_ms: +zeiten[19].toFixed(1) };
}
console.log(JSON.stringify(erg, null, 1));
