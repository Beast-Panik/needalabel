fn main() {
    // Fluent-Stil (Windows 11 / Office), folgt Hell- und Dunkelmodus des Systems
    let einstellungen = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/haupt.slint", einstellungen).expect("Oberfläche übersetzen");

    // Windows: Programmsymbol und Dateiangaben in die .exe (beim Querbau über MinGW-windres)
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=symbol/labelstudio.ico");
        let mut r = winresource::WindowsResource::new();
        r.set_icon("symbol/labelstudio.ico")
            .set("ProductName", "Labelstudio")
            .set("FileDescription", "Labelstudio – Etiketten gestalten und direkt drucken")
            .set_language(0x0407); // Deutsch (Deutschland)
        r.compile().expect("Windows-Ressourcen (Symbol) einbinden");
    }
}
