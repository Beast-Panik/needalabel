fn main() {
    // Fluent-Stil (Windows 11 / Office), folgt Hell- und Dunkelmodus des Systems
    let einstellungen = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/haupt.slint", einstellungen).expect("Oberfläche übersetzen");

    info_angaben();

    // Windows: Programmsymbol und Dateiangaben in die .exe (beim Querbau über MinGW-windres)
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=symbol/needalabel.ico");
        let mut r = winresource::WindowsResource::new();
        r.set_icon("symbol/needalabel.ico")
            .set("ProductName", "needalabel")
            .set("FileDescription", "needalabel – Etiketten gestalten und direkt drucken")
            .set_language(0x0407); // Deutsch (Deutschland)
        r.compile().expect("Windows-Ressourcen (Symbol) einbinden");
    }
}

/// Für den Info-Dialog: Stand im Git (Build-Abzeichen) und die Versionen der genannten
/// Bibliotheken aus Cargo.lock, als Umgebungsvariablen NEEDALABEL_BUILD und NL_V_<name>.
fn info_angaben() {
    let wurzel = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for p in [".git/HEAD", ".git/refs/heads", ".git/packed-refs", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={}", wurzel.join(p).display());
    }
    let stand = std::process::Command::new("git")
        .arg("-C")
        .arg(&wurzel)
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .filter(|a| a.status.success())
        .map(|a| String::from_utf8_lossy(&a.stdout).trim().to_string())
        .unwrap_or_default();
    println!("cargo:rustc-env=NEEDALABEL_BUILD={stand}");

    // Cargo.lock: [[package]] name = "…" version = "…"; je Name gilt die letzte (höchste) Version
    let sperre = std::fs::read_to_string(wurzel.join("Cargo.lock")).unwrap_or_default();
    let mut versionen = std::collections::HashMap::new();
    let mut name = String::new();
    for zeile in sperre.lines() {
        if let Some(n) = zeile.strip_prefix("name = ") {
            name = n.trim_matches('"').to_string();
        } else if let Some(v) = zeile.strip_prefix("version = ") {
            versionen.insert(name.clone(), v.trim_matches('"').to_string());
        }
    }
    for kiste in [
        "slint", "btleplug", "image", "qrcode", "barcoders", "ab_glyph", "hayro", "calamine",
        "rust_xlsxwriter", "csv", "rfd", "ureq", "lzokay-native", "webpki-roots", "resvg", "flate2",
    ] {
        let v = versionen.get(kiste).cloned().unwrap_or_default();
        println!("cargo:rustc-env=NL_V_{}={v}", kiste.replace('-', "_").to_uppercase());
    }
}
