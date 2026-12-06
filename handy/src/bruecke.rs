//! Brücke zu den Java-Schnittstellen von Android: Bluetooth SPP (klassisch), Bluetooth LE (GATT),
//! Gerätesuche, Berechtigungen, Links und die System-Dateiauswahl. Die Java-Seite liegt in
//! `handy/java/de/needanapp/needalabel/`.
//!
//! Die App-Klassen lädt nur der ClassLoader der Activity; aus fremden Fäden (Druckerdienst)
//! findet `FindClass` sie nicht. Darum werden sie beim Start einmal geladen und global gehalten.
//! Jeder Aufruf läuft in einem eigenen lokalen Rahmen, damit sich in den dauerhaft
//! angehängten Fäden keine lokalen Referenzen ansammeln.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JObjectArray, JString, JValue};
use jni::{JNIEnv, JavaVM};
use needalabel_kern::anschluss::Anschluss;
use needalabel_kern::profil::Geraeteprofil;
use needalabel_kern::transport::Verbindung;

use crate::plattform::{Dateiergebnis, Geraet};

struct Bruecke {
    vm: JavaVM,
    aktivitaet: GlobalRef,
    spp: GlobalRef,
    le: GlobalRef,
    helfer: GlobalRef,
    dateien: GlobalRef,
}

static BRUECKE: OnceLock<Bruecke> = OnceLock::new();

/// Text einer Java-Ausnahme (und die Ausnahme löschen)
fn ausnahme(env: &mut JNIEnv, e: jni::errors::Error) -> String {
    if !matches!(e, jni::errors::Error::JavaException) {
        return e.to_string();
    }
    let Ok(t) = env.exception_occurred() else { return "Java-Fehler".into() };
    let _ = env.exception_clear();
    let text = env
        .call_method(&t, "getMessage", "()Ljava/lang/String;", &[])
        .and_then(|v| v.l())
        .ok()
        .filter(|o| !o.is_null())
        .and_then(|o| env.get_string(&JString::from(o)).ok().map(String::from));
    let _ = env.exception_clear();
    text.unwrap_or_else(|| "Java-Fehler ohne Text".into())
}

pub fn einrichten(app: &slint::android::AndroidApp) -> Result<(), String> {
    // SAFETY: Zeiger auf JavaVM und Activity stammen von android-activity und bleiben gültig
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr() as *mut _) }.map_err(|e| e.to_string())?;
    let aktivitaet = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
    let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    let r = (|| -> jni::errors::Result<(GlobalRef, GlobalRef, GlobalRef, GlobalRef, GlobalRef)> {
        let akt = env.new_global_ref(&aktivitaet)?;
        let lader = env.call_method(&aktivitaet, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
        let mut laden = |name: &str| -> jni::errors::Result<GlobalRef> {
            let n = env.new_string(name)?;
            let k = env.call_method(&lader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&n)])?.l()?;
            env.new_global_ref(k)
        };
        Ok((
            akt,
            laden("de.needanapp.needalabel.BtSpp")?,
            laden("de.needanapp.needalabel.BtLe")?,
            laden("de.needanapp.needalabel.Bruecke")?,
            laden("de.needanapp.needalabel.Dateien")?,
        ))
    })();
    let (aktivitaet, spp, le, helfer, dateien) = r.map_err(|e| ausnahme(&mut env, e))?;
    drop(env);
    BRUECKE.set(Bruecke { vm, aktivitaet, spp, le, helfer, dateien }).map_err(|_| "Brücke schon eingerichtet".to_string())
}

/// `f` mit angehängtem Faden und eigenem lokalen Rahmen ausführen
fn mit_java<T>(f: impl FnOnce(&mut JNIEnv, &Bruecke) -> jni::errors::Result<T>) -> Result<T, String> {
    let b = BRUECKE.get().ok_or("Java-Brücke fehlt")?;
    let mut env = b.vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    // Der Rahmen selbst kann nur mit einem JNI-Fehler scheitern; der Fehler von `f` steckt innen
    env.with_local_frame(32, |env| -> jni::errors::Result<Result<T, String>> {
        Ok(f(env, b).map_err(|e| ausnahme(env, e)))
    })
    .map_err(|e| e.to_string())?
}

fn klasse(g: &GlobalRef) -> &JClass<'static> {
    <&JClass>::from(g.as_obj())
}

// ---------------------------------------------------------------- Bluetooth SPP

/// Klassische Bluetooth-Verbindung (RFCOMM) über `BluetoothSocket`
pub struct SppAndroid {
    objekt: GlobalRef,
}

impl SppAndroid {
    pub fn verbinden(a: &Anschluss) -> io::Result<SppAndroid> {
        let mac = a.bluetooth_mac.clone();
        let kanal = a.spp_kanal as i32;
        mit_java(|env, b| {
            let m = env.new_string(&mac)?;
            let o = env
                .call_static_method(
                    klasse(&b.spp),
                    "verbinden",
                    "(Landroid/content/Context;Ljava/lang/String;I)Lde/needanapp/needalabel/BtSpp;",
                    &[JValue::Object(b.aktivitaet.as_obj()), JValue::Object(&m), JValue::Int(kanal)],
                )?
                .l()?;
            env.new_global_ref(o)
        })
        .map(|objekt| SppAndroid { objekt })
        .map_err(io::Error::other)
    }
}

/// Ein Java-Verbindungsobjekt (BtSpp oder BtLe) mit gleichen Methoden
fn java_senden(objekt: &GlobalRef, daten: &[u8]) -> io::Result<()> {
    mit_java(|env, _| {
        let feld = env.byte_array_from_slice(daten)?;
        env.call_method(objekt.as_obj(), "senden", "([B)V", &[JValue::Object(&feld)])?;
        Ok(())
    })
    .map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e))
}

fn java_lesen(objekt: &GlobalRef, warten: Duration) -> io::Result<Vec<u8>> {
    let ms = warten.as_millis().min(i32::MAX as u128) as i32;
    mit_java(|env, _| {
        let o = env.call_method(objekt.as_obj(), "lesen", "(I)[B", &[JValue::Int(ms)])?.l()?;
        env.convert_byte_array(JByteArray::from(o))
    })
    .map_err(|e| io::Error::new(io::ErrorKind::ConnectionAborted, e))
}

fn java_abwarten(objekt: &GlobalRef, hoechstens: Duration) -> io::Result<()> {
    let ms = hoechstens.as_millis().min(i32::MAX as u128) as i32;
    mit_java(|env, _| {
        env.call_method(objekt.as_obj(), "abwarten", "(I)V", &[JValue::Int(ms)])?;
        Ok(())
    })
    .map_err(io::Error::other)
}

fn java_schliessen(objekt: &GlobalRef) {
    let _ = mit_java(|env, _| {
        env.call_method(objekt.as_obj(), "schliessen", "()V", &[])?;
        Ok(())
    });
}

impl Verbindung for SppAndroid {
    fn senden(&mut self, daten: &[u8]) -> io::Result<()> {
        java_senden(&self.objekt, daten)
    }

    fn lesen(&mut self, warten: Duration) -> io::Result<Vec<u8>> {
        java_lesen(&self.objekt, warten)
    }

    fn ausstehend_abwarten(&mut self, hoechstens: Duration) -> io::Result<()> {
        java_abwarten(&self.objekt, hoechstens)
    }
}

impl Drop for SppAndroid {
    fn drop(&mut self) {
        java_schliessen(&self.objekt);
    }
}

// ---------------------------------------------------------------- Bluetooth LE

/// So lange wird vor dem Verbinden nach dem Drucker gesucht
const LE_SUCHEN_MS: i32 = 8000;

/// Bluetooth-LE-Verbindung (GATT) zu einem NIIMBOT-Drucker
pub struct LeAndroid {
    objekt: GlobalRef,
}

impl LeAndroid {
    pub fn verbinden(a: &Anschluss) -> io::Result<LeAndroid> {
        let mac = a.bluetooth_mac.clone();
        mit_java(|env, b| {
            let m = env.new_string(&mac)?;
            let o = env
                .call_static_method(
                    klasse(&b.le),
                    "verbinden",
                    "(Landroid/content/Context;Ljava/lang/String;I)Lde/needanapp/needalabel/BtLe;",
                    &[JValue::Object(b.aktivitaet.as_obj()), JValue::Object(&m), JValue::Int(LE_SUCHEN_MS)],
                )?
                .l()?;
            env.new_global_ref(o)
        })
        .map(|objekt| LeAndroid { objekt })
        .map_err(io::Error::other)
    }
}

impl Verbindung for LeAndroid {
    fn senden(&mut self, daten: &[u8]) -> io::Result<()> {
        java_senden(&self.objekt, daten)
    }

    fn lesen(&mut self, warten: Duration) -> io::Result<Vec<u8>> {
        java_lesen(&self.objekt, warten)
    }

    fn ausstehend_abwarten(&mut self, hoechstens: Duration) -> io::Result<()> {
        java_abwarten(&self.objekt, hoechstens)
    }
}

impl Drop for LeAndroid {
    fn drop(&mut self) {
        java_schliessen(&self.objekt);
    }
}

/// Verbinder für den Druckerdienst: je nach Modell klassisches Bluetooth oder Bluetooth LE
pub fn verbinden(p: &Geraeteprofil) -> io::Result<Box<dyn Verbindung>> {
    if p.modell.bluetooth_le() {
        return Ok(Box::new(LeAndroid::verbinden(&p.anschluss)?));
    }
    Ok(Box::new(SppAndroid::verbinden(&p.anschluss)?))
}

// ---------------------------------------------------------------- Suche und Berechtigungen

pub fn berechtigungen_anfragen() {
    let _ = mit_java(|env, b| {
        env.call_static_method(
            klasse(&b.helfer),
            "anfragen",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(b.aktivitaet.as_obj())],
        )?;
        Ok(())
    });
}

/// Web-Adresse im Browser öffnen
pub fn link_oeffnen(url: &str) {
    let r = mit_java(|env, b| {
        let u = env.new_string(url)?;
        env.call_static_method(
            klasse(&b.helfer),
            "oeffnen",
            "(Landroid/app/Activity;Ljava/lang/String;)V",
            &[JValue::Object(b.aktivitaet.as_obj()), JValue::Object(&u)],
        )?;
        Ok(())
    });
    if let Err(e) = r {
        eprintln!("{url} lässt sich nicht öffnen: {e}");
    }
}

/// Mit `le` nach Bluetooth-LE-Druckern suchen, sonst nach klassischen
pub fn suche_starten(le: bool) -> Result<(), String> {
    let fehler = mit_java(|env, b| {
        let t = env
            .call_static_method(
                klasse(&b.helfer),
                "sucheStarten",
                "(Landroid/app/Activity;Z)Ljava/lang/String;",
                &[JValue::Object(b.aktivitaet.as_obj()), JValue::Bool(le.into())],
            )?
            .l()?;
        Ok(env.get_string(&JString::from(t))?.into())
    })?;
    let fehler: String = fehler;
    if fehler.is_empty() { Ok(()) } else { Err(fehler) }
}

pub fn suche_ergebnisse() -> Vec<Geraet> {
    mit_java(|env, b| {
        let feld = JObjectArray::from(env.call_static_method(klasse(&b.helfer), "ergebnisse", "()[Ljava/lang/String;", &[])?.l()?);
        let n = env.get_array_length(&feld)?;
        let mut r = Vec::new();
        for i in 0..n {
            let e = env.get_object_array_element(&feld, i)?;
            let t: String = env.get_string(&JString::from(e))?.into();
            if let Some((name, adresse)) = t.split_once('\t') {
                let name = if name.trim().is_empty() { adresse.to_string() } else { name.trim().to_string() };
                r.push(Geraet { name, adresse: adresse.trim().to_string() });
            }
        }
        Ok(r)
    })
    .unwrap_or_default()
}

pub fn suche_laeuft() -> bool {
    mit_java(|env, b| env.call_static_method(klasse(&b.helfer), "laeuft", "()Z", &[])?.z()).unwrap_or(false)
}

pub fn suche_beenden() {
    let _ = mit_java(|env, b| {
        env.call_static_method(
            klasse(&b.helfer),
            "sucheBeenden",
            "(Landroid/content/Context;)V",
            &[JValue::Object(b.aktivitaet.as_obj())],
        )?;
        Ok(())
    });
}

// ---------------------------------------------------------------- Dateien

/// Datei wählen lassen (`arten`: MIME-Typen); das Ergebnis liefert [`datei_ergebnis`].
pub fn datei_oeffnen(arten: &[&str]) -> Result<(), String> {
    mit_java(|env, b| {
        let feld = env.new_object_array(arten.len() as i32, "java/lang/String", JObject::null())?;
        for (i, a) in arten.iter().enumerate() {
            let s = env.new_string(a)?;
            env.set_object_array_element(&feld, i as i32, s)?;
        }
        env.call_static_method(
            klasse(&b.dateien),
            "oeffnen",
            "(Landroid/app/Activity;[Ljava/lang/String;)V",
            &[JValue::Object(b.aktivitaet.as_obj()), JValue::Object(&feld)],
        )?;
        Ok(())
    })
}

/// Die fertige Datei `quelle` unter einem gewählten Namen ablegen lassen.
pub fn datei_speichern(quelle: &Path, vorschlag: &str, art: &str) -> Result<(), String> {
    let q = quelle.to_string_lossy().to_string();
    mit_java(|env, b| {
        let q = env.new_string(&q)?;
        let v = env.new_string(vorschlag)?;
        let a = env.new_string(art)?;
        env.call_static_method(
            klasse(&b.dateien),
            "speichern",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(b.aktivitaet.as_obj()), JValue::Object(&q), JValue::Object(&v), JValue::Object(&a)],
        )?;
        Ok(())
    })
}

/// Ergebnis der Dateiauswahl; `None`, solange sie läuft.
pub fn datei_ergebnis() -> Option<Dateiergebnis> {
    let teile = mit_java(|env, b| {
        let o = env.call_static_method(klasse(&b.dateien), "ergebnis", "()[Ljava/lang/String;", &[])?.l()?;
        if o.is_null() {
            return Ok(None);
        }
        let feld = JObjectArray::from(o);
        let mut r = Vec::new();
        for i in 0..env.get_array_length(&feld)? {
            let e = env.get_object_array_element(&feld, i)?;
            r.push(String::from(env.get_string(&JString::from(e))?));
        }
        Ok(Some(r))
    });
    let teile = match teile {
        Ok(t) => t?,
        Err(e) => return Some(Dateiergebnis::Fehler(e)),
    };
    let feld = |i: usize| teile.get(i).cloned().unwrap_or_default();
    Some(match feld(0).as_str() {
        "fertig" => Dateiergebnis::Fertig { pfad: PathBuf::from(feld(1)), name: feld(2), adresse: feld(3) },
        "abbruch" => Dateiergebnis::Abbruch,
        "fehler" => Dateiergebnis::Fehler(feld(4)),
        _ => Dateiergebnis::Nichts,
    })
}

/// Eine schon gewählte Datei (content-Adresse) erneut holen; liefert den Pfad der Kopie.
pub fn datei_holen(adresse: &str, name: &str) -> Result<PathBuf, String> {
    let p: String = mit_java(|env, b| {
        let a = env.new_string(adresse)?;
        let n = env.new_string(name)?;
        let t = env
            .call_static_method(
                klasse(&b.dateien),
                "holen",
                "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(b.aktivitaet.as_obj()), JValue::Object(&a), JValue::Object(&n)],
            )?
            .l()?;
        Ok(env.get_string(&JString::from(t))?.into())
    })?;
    Ok(PathBuf::from(p))
}

/// Datei mit einer anderen App öffnen (Tabellenprogramm)
pub fn datei_anzeigen(adresse: &str, art: &str) {
    let r = mit_java(|env, b| {
        let a = env.new_string(adresse)?;
        let t = env.new_string(art)?;
        env.call_static_method(
            klasse(&b.dateien),
            "anzeigen",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(b.aktivitaet.as_obj()), JValue::Object(&a), JValue::Object(&t)],
        )?;
        Ok(())
    });
    if let Err(e) = r {
        eprintln!("{adresse} lässt sich nicht öffnen: {e}");
    }
}
