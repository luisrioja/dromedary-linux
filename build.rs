//! Links libmpv, bundles the GResources and turns `i18n/strings.json` into a sorted table that
//! `core::i18n` binary-searches.

use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

const LANGUAGES: [&str; 4] = ["es", "en", "de", "nl"];
const STRINGS: &str = "i18n/strings.json";

fn main() {
    pkg_config::Config::new().atleast_version("2.0").probe("mpv").expect("libmpv (package: mpv)");
    glib_build_tools::compile_resources(&["data"], "data/dromedary.gresource.xml", "dromedary.gresource");

    println!("cargo:rerun-if-changed={STRINGS}");
    let text = std::fs::read_to_string(STRINGS).unwrap_or_else(|error| panic!("{STRINGS}: {error}"));
    let catalog: Value = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{STRINGS}: {error}"));
    let entries = |kind: &str| catalog[kind].as_object().unwrap_or_else(|| panic!("{STRINGS}: {kind}")).clone();
    let text = |value: &Value, key: &str| value.as_str().unwrap_or_else(|| panic!("{STRINGS}: {key}")).to_owned();

    // The key is the Spanish text, so Spanish can be left out.
    let strings: BTreeMap<String, [String; 4]> = entries("strings")
        .into_iter()
        .map(|(key, entry)| {
            let translations = LANGUAGES.map(|language| match &entry[language] {
                Value::Null if language == "es" => key.clone(),
                value => text(value, &key),
            });
            (key, translations)
        })
        .collect();
    // Singular and plural.
    let plurals: BTreeMap<String, [[String; 2]; 4]> = entries("plurals")
        .into_iter()
        .map(|(key, entry)| {
            let translations = LANGUAGES.map(|language| [0, 1].map(|form| text(&entry[language][form], &key)));
            (key, translations)
        })
        .collect();

    let mut out = String::new();
    writeln!(out, "pub static STRINGS: &[(&str, [&str; 4])] = &{:#?};", strings.iter().collect::<Vec<_>>()).unwrap();
    writeln!(out, "pub static PLURALS: &[(&str, [[&str; 2]; 4])] = &{:#?};", plurals.iter().collect::<Vec<_>>()).unwrap();
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("strings.rs"), out).unwrap();
}
