//! What the learner reads of the certifications: in which language, and what is said when something of
//! them is missing or wrong.

mod common;

use std::sync::Arc;

use common::{start, wait};
use platform::app::App;
use platform::embedded::FILES;
use platform::{install, practice};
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

/// The code of the page, by file.
fn scripts() -> impl Iterator<Item = (&'static str, &'static str)> {
    let scripts = FILES.iter().filter(|(name, _)| name.ends_with(".js"));
    scripts.map(|(name, content)| (*name, std::str::from_utf8(content).unwrap()))
}

/// What is given to a function in each place that uses it.
fn calls<'a>(content: &'a str, name: &str) -> Vec<&'a str> {
    let begins = |at: &usize| !content[..*at].ends_with(|c: char| c.is_alphanumeric());
    let places = content.match_indices(name).map(|(at, _)| at).filter(begins);
    let given = places.map(|at| {
        let rest = &content[at + name.len()..];
        let mut depth = 1;
        let end = rest.find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        });
        &rest[..end.unwrap()]
    });
    given.collect()
}

#[test]
fn every_text_of_a_certification_says_its_language() {
    for (file, content) in scripts() {
        for call in calls(content, "rich(") {
            // Only what it says is taken from this one.
            assert!(call.contains(", ") || file == "web/js/dom.js", "{file}: rich({call})");
        }
    }
    let (app, catalog, _) = start("tongues");
    let key = catalog.key("many-tongues");
    bring(&app, &key);
    app.set_content_language(&key, &json!("ar")).unwrap();
    let content = app.content(&key, "es").unwrap();
    let set = practice::start(&app.store, &content, "post").unwrap();
    let questions = practice::view(&app.store, set).unwrap()["questions"].clone();
    let mut questions = questions.as_array().unwrap().iter();
    let parcels = questions.position(|question| question["kind"] == "single");
    practice::answer(&app.store, set, parcels.unwrap(), &json!("below")).unwrap();
    // The attempt goes on in the language in which it was begun.
    app.set_content_language(&key, &json!("fr")).unwrap();
    let progress = app.progress("es").unwrap();
    assert_eq!(progress[0]["attempts"][0]["language"], "ar");
    assert_eq!(practice::view(&app.store, set).unwrap()["language"], "ar");
    for view in [&app.library("es").unwrap()[0], &progress[0]] {
        assert_eq!(view["language"], "fr");
    }
    assert_eq!(offered(&app, &key, "es")["shown-in"], "fr");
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
