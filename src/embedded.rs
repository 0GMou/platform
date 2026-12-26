//! Files inside the program: the interface, its languages and the brand.

use std::sync::LazyLock;

use serde_json::Value;

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

const LOCALES: &str = "web/locales/";

/// Name, data folder and first catalogs. The rest of the brand is its logo and its colors.
pub static BRAND: LazyLock<Value> = LazyLock::new(|| {
    let file = file("brand/brand.json").expect("the brand is embedded");
    serde_json::from_slice(file).expect("the brand is JSON")
});

pub fn file(path: &str) -> Option<&'static [u8]> {
    FILES
        .iter()
        .find(|(name, _)| *name == path)
        .map(|(_, content)| *content)
}

/// Languages of the interface: one per file.
pub fn languages() -> impl Iterator<Item = &'static str> {
    FILES
        .iter()
        .filter_map(|(name, _)| name.strip_prefix(LOCALES)?.strip_suffix(".json"))
}

/// A text of the interface, for where there is no page. In English if it is not in that language.
pub fn text(language: &str, name: &str) -> String {
    let read = |language: &str| {
        let texts = file(&format!("{LOCALES}{language}.json"))?;
        let texts: Value = serde_json::from_slice(texts).ok()?;
        Some(texts[name].as_str()?.to_string())
    };
    read(language)
        .or_else(|| read("en"))
        .unwrap_or_else(|| name.to_string())
}
