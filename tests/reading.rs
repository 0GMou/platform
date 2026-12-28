//! What the learner reads of the certifications: in which language, and what is said when something of
//! them is missing or wrong.

mod common;

use std::sync::Arc;

use common::{start, wait};
use platform::app::App;
use platform::install;
use serde_json::{Value, json};

fn bring(app: &Arc<App>, key: &str) {
    app.install(key).unwrap();
    wait(app);
    assert!(install::read(&app.paths, key).is_some());
}

/// How a certification is seen before installing it.
fn offered(app: &App, key: &str, language: &str) -> Value {
    let catalogs = app.catalogs(language).unwrap();
    let mut cards = catalogs[0]["certifications"].as_array().unwrap().iter();
    cards.find(|card| card["key"] == key).unwrap().clone()
}

#[test]
fn a_certification_is_offered_in_the_language_in_which_it_is_read() {
    let (app, catalog, _) = start("languages");
    let key = catalog.key("many-tongues");
    assert_eq!(offered(&app, &key, "es")["title"], "El barco del correo");
    bring(&app, &key);
    for chosen in [json!(null), json!("ar"), json!("zh-Hant-TW")] {
        app.set_content_language(&key, &chosen).unwrap();
        let read = app.certification(&key, "es").unwrap();
        let seen = offered(&app, &key, "es");
        assert_eq!(seen["title"], read["title"], "{chosen}");
        assert_eq!(seen["description"], read["description"], "{chosen}");
    }
}
