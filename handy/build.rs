fn main() {
    // Material-Stil in Dunkel, passend zur Oberfläche; Symbole fest eingebaut (Android hat
    // keinen Zugriff auf die Quelldateien)
    let config = slint_build::CompilerConfiguration::new()
        .with_style("material-dark".into())
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/handy.slint", config).expect("Oberfläche übersetzen");

    info_angaben();

    // Unter Android fehlt der C++-Laufzeit des NDK eine Funktion, die Skia braucht
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rerun-if-changed=android/hash_memory.cpp");
        cc::Build::new()
            .cpp(true)
            .std("c++17")
            .cpp_link_stdlib(None)
            .cargo_metadata(false)
            .file("android/hash_memory.cpp")
            .compile("needalabel_cxx");
        // ganz einbinden: sonst nimmt der Linker das Stück nicht, weil Skia erst danach kommt
        println!("cargo:rustc-link-search=native={}", std::env::var("OUT_DIR").unwrap());
        println!("cargo:rustc-link-lib=static:+whole-archive=needalabel_cxx");
    }
}

/// Für die Info-Seite: Stand im Git (Build-Abzeichen) und die Versionen der genannten
/// Bibliotheken aus Cargo.lock, als Umgebungsvariablen NEEDALABEL_BUILD und NL_V_<name>.
fn info_angaben() {
    let wurzel = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    println!("cargo:rerun-if-changed={}", wurzel.join("Cargo.lock").display());
    let git = |args: &[&str]| -> String {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&wurzel)
            .args(args)
            .output()
            .ok()
            .filter(|a| a.status.success())
            .map(|a| String::from_utf8_lossy(&a.stdout).trim().to_string())
            .unwrap_or_default()
    };
    // Im Worktree ist `.git` eine Datei; HEAD liegt dann im eigenen, die Zweige im gemeinsamen Ordner
    for (ordner, dateien) in [("--git-dir", &["HEAD"][..]), ("--git-common-dir", &["refs/heads", "packed-refs"][..])] {
        let o = git(&["rev-parse", "--path-format=absolute", ordner]);
        if o.is_empty() {
            continue;
        }
        for d in dateien {
            let p = std::path::Path::new(&o).join(d);
            if p.exists() {
                println!("cargo:rerun-if-changed={}", p.display());
            }
        }
    }
    println!("cargo:rustc-env=NEEDALABEL_BUILD={}", git(&["rev-parse", "--short=7", "HEAD"]));

    // Cargo.lock: [[package]] name = "…" version = "…"; je Name gilt die letzte (höchste) Version.
    // Steht eine Bibliothek in mehreren Versionen drin, nennt die Abhängigkeitsliste der App bzw.
    // des Kerns die benutzte als „name version“ (z. B. jni 0.21.1 neben 0.22.4).
    let sperre = std::fs::read_to_string(wurzel.join("Cargo.lock")).unwrap_or_default();
    let mut letzte = std::collections::HashMap::new();
    let mut fest = std::collections::HashMap::new();
    let mut name = String::new();
    for zeile in sperre.lines() {
        let z = zeile.trim();
        if let Some(n) = z.strip_prefix("name = ") {
            name = n.trim_matches('"').to_string();
        } else if let Some(v) = z.strip_prefix("version = ") {
            letzte.insert(name.clone(), v.trim_matches('"').to_string());
        } else if (name == "needalabel-handy" || name == "needalabel-kern") && z.starts_with('"') {
            if let Some((n, v)) = z.trim_end_matches(',').trim_matches('"').split_once(' ') {
                fest.insert(n.to_string(), v.to_string());
            }
        }
    }
    for kiste in ["slint", "jni", "image", "hayro", "resvg", "flate2", "ab_glyph", "qrcode", "barcoders", "lzokay-native"] {
        let v = fest.get(kiste).or(letzte.get(kiste)).cloned().unwrap_or_default();
        println!("cargo:rustc-env=NL_V_{}={v}", kiste.replace('-', "_").to_uppercase());
    }
}
