//! Compiles the interface, with its texts in every language: Slint wants .po
//! files, so they are made from the same data/i18n/*.json the rest uses.

use std::collections::BTreeMap;
use std::path::PathBuf;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("po");
    let from = "../../data/i18n";
    println!("cargo::rerun-if-changed={from}");
    for f in std::fs::read_dir(from).expect("data/i18n").flatten().map(|e| e.path()) {
        let code = f.file_stem().unwrap().to_string_lossy().into_owned();
        let json = std::fs::read_to_string(&f).unwrap();
        let texts: BTreeMap<String, String> = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{code}: {e}"));
        let mut po = String::from("msgid \"\"\nmsgstr \"Content-Type: text/plain; charset=UTF-8\\n\"\n");
        for (k, v) in &texts {
            po += &format!("\nmsgid {}\nmsgstr {}\n", quoted(k), quoted(v));
        }
        // Slint takes "en" for the language of the source, which is Spanish.
        let dir = out.join(format!("dial-{code}")).join("LC_MESSAGES");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("dial.po"), po).unwrap();
    }
    // Dial draws its own widgets; the style only matters for the defaults.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations(out);
    slint_build::compile_with_config("ui/app.slint", config).expect("the interface compiles");
}

fn quoted(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
    )
}
