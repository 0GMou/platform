//! What the learner reads of the certifications: in which language, and what is said when something of
//! them is missing or wrong.

mod common;

use std::fs;
use std::sync::Arc;

use common::machines::{SERVER, bench_with};
use common::{Catalog, open, start, wait, workspace};
use platform::app::App;
use platform::embedded::FILES;
use platform::{activity, install, library, practice};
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
fn a_broken_certification_does_not_hide_the_others_of_its_folder() {
    let folder = workspace("broken-one");
    let catalog = Catalog::serve(&folder);
    let app = open(&folder);
    let file = "certifications/many-tongues/certification.toml";
    catalog.change(file, "title = ", "titel = ");
    app.link(catalog.folder.to_str().unwrap()).unwrap();
    let linked = &app.catalogs("es").unwrap()[0];
    let offered = linked["certifications"].as_array().unwrap();
    assert_eq!(offered.len(), catalog.amount() - 1);
    assert_eq!(linked["problem"], "unreadable-entries");
    let broken = &linked["unreadable"];
    assert_eq!(broken.as_array().unwrap().len(), 1);
    assert_eq!(broken[0]["id"], "many-tongues");
    let texts = broken[0]["problems"].as_array().unwrap().iter();
    let mut texts = texts.map(|problem| (&problem["file"], &problem["text"]));
    assert!(texts.any(|problem| problem == (&json!(file), &json!("`titel` no existe aquí."))));

    let key = platform::paths::key(&[linked["address"].as_str().unwrap(), "loose-questions"]);
    bring(&app, &key);
    // What is wrong in another one is not of this one.
    let catalogs = platform::catalog::list(&app.store).unwrap();
    app.follow(&catalogs[0], &catalog.folder).unwrap();
    let draft = app.certification(&key, "es").unwrap()["draft"].clone();
    let problems = draft["problems"].as_array().unwrap();
    assert!(
        problems.iter().all(|problem| problem["is-error"] == false),
        "{draft}"
    );
    // Nor does it stop what is saved in this one.
    let own = "certifications/loose-questions/certification.toml";
    let title = app.certification(&key, "es").unwrap()["title"].clone();
    catalog.change(own, &format!("title = {title}"), "title = \"Otro\"");
    app.follow(&catalogs[0], &catalog.folder).unwrap();
    assert_eq!(app.certification(&key, "es").unwrap()["title"], "Otro");
}

#[test]
fn the_record_names_a_certification_as_the_learner_reads_it() {
    let (app, catalog, _) = start("named");
    let key = catalog.key("many-tongues");
    let last = || {
        let last = activity::list(&app.store).unwrap().remove(0);
        (last["kind"].clone(), last["subject"].clone())
    };
    app.speak("es");
    bring(&app, &key);
    assert_eq!(last(), (json!("install"), json!("El barco del correo")));
    app.set_content_language(&key, &json!("fr")).unwrap();
    bring(&app, &key);
    let title = app.certification(&key, "es").unwrap()["title"].clone();
    assert_ne!(title, "El barco del correo");
    assert_eq!(last(), (json!("update"), title.clone()));
    app.remove(&key).unwrap();
    assert_eq!(last(), (json!("remove"), title.clone()));
    // What was done in it is seen with the same name.
    assert_eq!(library::record(&app.store, &key).unwrap().title, title);
}

#[test]
fn only_windows_is_said_to_turn_itself_off() {
    let bench = bench_with("one-day", "rough-sea", &[]);
    bench.place_image_of(&bench.key, "one-day-debian");
    bench.open("one-day-bread");
    let lab = bench.labs()[0].clone();
    let day = 24 * 60 * 60;
    let created = lab["created"].as_i64().unwrap();
    assert_eq!(lab["expires"], created + day);
    assert_eq!(lab["turns-off"], false);
}

#[test]
fn what_is_said_before_starting_is_what_starting_asks_for() {
    let processors = "cpus = { minimum = 1, ideal = 2 }";
    let more = "cpus = { minimum = 9, ideal = 9 }";
    let bench = bench_with("room-said", "single-server", &[(SERVER, processors, more)]);
    fs::remove_dir_all(&bench.app.paths.images).unwrap();
    fs::create_dir_all(&bench.app.paths.images).unwrap();
    let needs = bench.exercise("create-user")["needs"].clone();
    let first = needs["first-disk-mib"].as_u64().unwrap();
    assert!(first > needs["disk-mib"].as_u64().unwrap(), "{needs}");
    let exam = bench.app.exam(&bench.key, "accounts", "es").unwrap();
    assert_eq!(
        (&needs["processors"], &exam["needs"]["processors"]),
        (&json!(9), &json!(9))
    );
    let start = |free: u64| {
        bench.fake.state().disk_mib = Some(free);
        bench.ask("create-user", None);
        bench.exercise("create-user")["problem"].clone()
    };
    let problem = start(first - 1);
    assert_eq!(problem["error"], "not-enough-processors");
    assert_eq!(problem["facts"], json!({ "needed": 9, "free": 8 }));
    bench.catalog.publish(SERVER, more, processors);
    bench.catalog.publish_later("single-server");
    bench.app.refresh().unwrap();
    wait(&bench.app);
    bench.app.install(&bench.key).unwrap();
    wait(&bench.app);
    let problem = start(first - 1);
    assert_eq!(problem["error"], "not-enough-disk");
    assert_eq!(
        problem["facts"],
        json!({ "needed": first, "free": first - 1 })
    );
    // With that room, what fails is the download, which is not possible in the tests.
    assert_ne!(start(first)["error"], "not-enough-disk");
    bench.place_image();
    let needs = bench.exercise("create-user")["needs"].clone();
    assert_eq!(needs["first-disk-mib"], needs["disk-mib"]);
}

#[test]
fn each_way_of_giving_an_image_is_shown() {
    let (app, catalog, _) = start("options");
    let options = |id: &str, image: &str| {
        let key = catalog.key(id);
        bring(&app, &key);
        let all = app.own_images("es").unwrap();
        let mut all = all.as_array().unwrap().iter();
        let is_it = |one: &&Value| one["certification"] == *key && one["id"] == image;
        all.find(is_it).unwrap()["options"]
            .as_array()
            .unwrap()
            .clone()
    };
    let disks = options("mixed-office", "server-disk");
    let where_each = disks.iter().map(|one| (&one["format"], &one["providers"]));
    let expected = [
        (&json!("vhdx"), &json!(["hyper-v", "kvm"])),
        (&json!("qcow2"), &json!(["proxmox"])),
    ];
    assert_eq!(where_each.collect::<Vec<_>>(), expected);
    assert_ne!(disks[0]["instructions"], disks[1]["instructions"]);
    // The files that are admitted are only those of each one.
    let hat = options("own-system", "own-hat");
    let admitted = hat
        .iter()
        .map(|one| one["admitted"].as_array().unwrap().len());
    assert_eq!(admitted.collect::<Vec<_>>(), [2, 1]);
    assert!(hat.iter().all(|one| one["url"].is_string()));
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
            assert!(
                call.contains(", ") || file == "web/js/dom.js",
                "{file}: rich({call})"
            );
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
