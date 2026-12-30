//! The application from end to end, with the fictional certifications of their own repository. They
//! are linked as any other catalog is.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use std::{fs, thread};

use common::machines::Desk;
use common::{Catalog, bring, open, open_on, start, wait, workspace};
use platform::app::App;
use platform::error::{Code, Result};
use platform::labs::environments::Environments;
use platform::paths::unique;
use platform::routes::{HEARTBEAT, Server};
use platform::store::{Store, VERSION};
use platform::system::permission;
use platform::{activity, attempts, backup, catalog, install, practice, progress};
use serde_json::{Value, json};
use standard::catalog::INDEX;
use standard::certification::list;
use web_server::Request;

const THEORY: &str = "reading-room";
const LABS: &str = "small-network";

fn installed(app: &Arc<App>, key: &str) -> Option<String> {
    wait(app);
    install::read(&app.paths, key).map(|installed| installed.current.version)
}

fn refresh(app: &Arc<App>) {
    app.refresh().unwrap();
    wait(app);
}

/// Last operation of the record.
fn last(app: &App) -> Value {
    activity::list(&app.store).unwrap().remove(0)
}

/// Answers a whole set with the right answers.
fn pass(app: &App, key: &str, set: &str) -> i64 {
    let content = app.content(key, "es").unwrap();
    let id = practice::start(&app.store, &content, set).unwrap();
    answer_all(app, id);
    id
}

fn answer_all(app: &App, id: i64) {
    let questions = practice::view(&app.store, id).unwrap()["questions"].clone();
    for position in 0..questions.as_array().unwrap().len() {
        answer(app, id, position).unwrap();
    }
}

/// Gives a question its right answer.
fn answer(app: &App, id: i64, position: usize) -> Result<()> {
    let stored: String = app
        .store
        .lock()
        .query_row("SELECT content FROM attempts WHERE id = ?", [id], |row| {
            row.get(0)
        })
        .unwrap();
    let content: Value = serde_json::from_str(&stored).unwrap();
    let question = &content["questions"][position];
    let mut right = platform::engine::questions::right_answer(question);
    if question["kind"] == "text" {
        right = right[0].clone();
    }
    practice::answer(&app.store, id, position, &right)
}

fn states(app: &App, key: &str, block: usize) -> Value {
    app.certification(key, "es").unwrap()["blocks"][block]["sets"][0]["questions"].clone()
}

fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).unwrap().next().is_none()
}

#[test]
fn two_certifications_show_different_modules_without_internet() {
    let (app, catalog, _) = start("offline");
    let (theory, labs) = (catalog.key(THEORY), catalog.key(LABS));
    bring(&app, &theory);
    bring(&app, &labs);
    catalog.online.store(false, Ordering::Relaxed);

    let modules = |key: &str| app.certification(key, "es").unwrap()["modules"].clone();
    assert_eq!(modules(&theory), json!(["exam", "tests", "theory"]));
    let of_labs = modules(&labs);
    let of_labs: Vec<_> = of_labs.as_array().unwrap().iter().collect();
    assert!(of_labs.contains(&&json!("practice")) && !of_labs.contains(&&json!("tests")));

    let content = app.content(&theory, "en").unwrap();
    let lesson = progress::lesson(&app.store, &content, "island").unwrap();
    assert!(
        lesson["html"]
            .as_str()
            .unwrap()
            .contains("The island of Lumen")
    );
    assert_eq!(lesson["next"]["id"], "routes");
    progress::set_read(&app.store, &theory, "island", true).unwrap();
    pass(&app, &theory, "geography");
    let overview = app.certification(&theory, "es").unwrap();
    assert_eq!(
        (&overview["done"], &overview["total"]),
        (&json!(6), &json!(10))
    );

    // The catalog is still seen, with the reason why it cannot be read again.
    refresh(&app);
    assert_eq!(last(&app)["state"], "failed");
    let catalogs = app.catalogs("en").unwrap();
    assert_eq!(catalogs[0]["problem"], "refused");
    let seen = catalogs[0]["certifications"].as_array().unwrap().len();
    assert_eq!(seen, catalog.amount());
}

/// Changes the index of a catalog without touching its certifications.
fn change_index(catalog: &Catalog, change: impl Fn(&mut Value)) {
    let path = catalog.folder.join(INDEX);
    let mut index: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    change(&mut index);
    fs::write(path, index.to_string()).unwrap();
}

#[test]
fn a_wrong_entry_does_not_hide_the_others() {
    let (app, catalog, _) = start("wrong-entry");
    let count = |app: &App| {
        let catalogs = app.catalogs("en").unwrap();
        let amount = catalogs[0]["certifications"].as_array().unwrap().len();
        (amount, catalogs[0]["problem"].clone())
    };
    let all = catalog.amount();
    assert_eq!(count(&app), (all, Value::Null));
    change_index(&catalog, |index| {
        let entries = index["certifications"].as_array_mut().unwrap();
        entries[0]["labs"] = json!("none");
        // The same one twice would be the same certification.
        entries.push(entries[1].clone());
    });
    refresh(&app);
    assert_eq!(count(&app), (all - 1, json!("unreadable-entries")));
    bring(&app, &catalog.key(THEORY));
}

#[test]
fn a_catalog_cannot_hide_what_a_certification_asks_for() {
    let (app, catalog, _) = start("hidden");
    let key = catalog.key(LABS);
    let of_labs = |index: &mut Value, change: &dyn Fn(&mut Value)| {
        let entries = index["certifications"].as_array_mut().unwrap();
        let entry = entries.iter_mut().find(|entry| entry["id"] == LABS);
        change(entry.unwrap());
    };
    let original = fs::read(catalog.folder.join(INDEX)).unwrap();
    let changes: [&dyn Fn(&mut Value); 5] = [
        &|entry| entry["labs"] = json!([]),
        &|entry| {
            let labs = entry["labs"].as_array_mut().unwrap();
            for lab in labs {
                lab["internet"] = json!(lab["internet"] != true);
            }
        },
        &|entry| entry["labs"][0]["memory-mib"]["minimum"] = json!(1),
        &|entry| entry["images"][0]["sources"] = json!([]),
        &|entry| entry["license"] = json!("CC0-1.0"),
    ];
    for change in changes {
        fs::write(catalog.folder.join(INDEX), &original).unwrap();
        change_index(&catalog, |index| of_labs(index, change));
        refresh(&app);
        app.install(&key).unwrap();
        assert_eq!(installed(&app, &key), None);
        assert_eq!(last(&app)["problem"], "changed-content", "{}", last(&app));
    }
    assert!(is_empty(&app.paths.staging));
    fs::write(catalog.folder.join(INDEX), &original).unwrap();
    refresh(&app);
    bring(&app, &key);
}

#[test]
fn what_a_lab_asks_for_is_read_in_the_language_of_the_learner() {
    const CLOUD: &str = "bridge";
    let (app, catalog, _) = start("permissions");
    let key = catalog.key(CLOUD);
    let lab = |language: &str| {
        let catalogs = app.catalogs(language).unwrap();
        let mut cards = list(&catalogs[0]["certifications"]).iter();
        let card = cards.find(|card| card["id"] == CLOUD).unwrap();
        card["labs"][0].clone()
    };
    let (original, translated) = (lab("es"), lab("en"));
    assert_eq!(original["title"], "La oficina y la cuenta");
    assert_eq!(translated["title"], "The office and the account");
    let first = |lab: &Value| lab["cloud"]["permissions"][0].clone();
    assert_eq!(first(&original), "Crear y borrar redes en una sola región");
    assert_eq!(
        first(&translated),
        "Create and delete networks in a single region"
    );

    // What was accepted is what it asks for, in every language.
    let right = fs::read(catalog.folder.join(INDEX)).unwrap();
    change_index(&catalog, |index| {
        let entries = index["certifications"].as_array_mut().unwrap();
        let entry = entries.iter_mut().find(|entry| entry["id"] == CLOUD);
        let labs = &mut entry.unwrap()["translations"]["en"]["labs"];
        labs["office"]["permissions"] = json!(["Nothing"]);
    });
    refresh(&app);
    app.install(&key).unwrap();
    assert_eq!(installed(&app, &key), None);
    assert_eq!(last(&app)["problem"], "changed-content", "{}", last(&app));
    fs::write(catalog.folder.join(INDEX), right).unwrap();
    refresh(&app);
    bring(&app, &key);
}

#[test]
fn an_update_keeps_what_was_passed_and_can_be_undone() {
    let (app, catalog, _) = start("update");
    let key = catalog.key(THEORY);
    bring(&app, &key);
    pass(&app, &key, "geography");
    assert_eq!(states(&app, &key, 0)[0], "passed");

    let folder = format!("certifications/{THEORY}");
    let questions = format!("{folder}/questions/geography.toml");
    catalog.change(
        &questions,
        "id = \"lighthouse\"\nkind",
        "id = \"lighthouse\"\nrevision = 2\nkind",
    );
    catalog.publish(&format!("{folder}/certification.toml"), "1.0.0", "1.1.0");

    // Updates are not automatic until the learner says so.
    refresh(&app);
    assert_eq!(installed(&app, &key).unwrap(), "1.0.0");
    assert_eq!(app.library("es").unwrap()[0]["update"], "1.1.0");
    let copies = backup::list(&app.paths).unwrap().len();
    app.change_settings(&json!({ "automatic-updates": true }))
        .unwrap();
    refresh(&app);
    assert_eq!(installed(&app, &key).unwrap(), "1.1.0");
    assert_eq!(backup::list(&app.paths).unwrap().len(), copies + 1);
    let after = states(&app, &key, 0);
    assert_eq!(
        (&after[0], &after[1]),
        (&json!("changed"), &json!("passed"))
    );

    // A version that was rejected does not come back on its own, but the next one does.
    app.roll_back(&key).unwrap();
    refresh(&app);
    assert_eq!(installed(&app, &key).unwrap(), "1.0.0");
    assert_eq!(states(&app, &key, 0)[0], "passed");
    assert_eq!(
        app.roll_back(&key).unwrap_err().code,
        Code::NoPreviousVersion
    );
    catalog.publish(&format!("{folder}/certification.toml"), "1.1.0", "1.1.1");
    refresh(&app);
    assert_eq!(installed(&app, &key).unwrap(), "1.1.1");
}

#[test]
fn a_download_that_does_not_match_installs_nothing() {
    let (app, catalog, _) = start("tampered");
    let key = catalog.key(THEORY);
    let lesson = format!("certifications/{THEORY}/lessons/island.md");
    catalog.change(&lesson, "Lumen", "Humen");
    app.install(&key).unwrap();
    assert_eq!(installed(&app, &key), None);
    assert_eq!(last(&app)["problem"], "changed-content");
    assert!(is_empty(&app.paths.staging) && is_empty(&app.paths.certifications));

    // The same with an update: the version in use stays.
    catalog.change(&lesson, "Humen", "Lumen");
    bring(&app, &key);
    catalog.publish(
        &format!("certifications/{THEORY}/certification.toml"),
        "1.0.0",
        "1.1.0",
    );
    refresh(&app);
    fs::remove_file(catalog.folder.join(&lesson)).unwrap();
    app.install(&key).unwrap();
    assert_eq!(installed(&app, &key).unwrap(), "1.0.0");
    assert_eq!(last(&app)["problem"], "changed-content");
    assert!(app.certification(&key, "es").is_ok());
}

#[test]
fn a_certification_of_another_standard_is_shown_but_not_installed() {
    let (app, catalog, _) = start("incompatible");
    let index = fs::read_to_string(catalog.folder.join(INDEX)).unwrap();
    let index = index.replace("\"standard\": \"1.", "\"standard\": \"9.");
    fs::write(catalog.folder.join(INDEX), index).unwrap();
    refresh(&app);
    assert_eq!(
        app.catalogs("es").unwrap()[0]["certifications"][0]["compatibility"],
        "newer"
    );
    let error = app.install(&catalog.key(THEORY)).unwrap_err();
    assert_eq!(error.code, Code::IncompatibleStandard);
}

#[test]
fn an_attempt_can_be_resumed_and_repeated_with_the_same_values() {
    let (app, catalog, _) = start("attempts");
    let key = catalog.key(THEORY);
    bring(&app, &key);
    let content = app.content(&key, "es").unwrap();
    let id = practice::start(&app.store, &content, "routes").unwrap();
    let view = |id| practice::view(&app.store, id).unwrap();
    let before = view(id);
    assert!(!before.to_string().contains("{{var."));
    assert!(before["questions"][0].get("result").is_none());

    practice::answer(&app.store, id, 0, &json!("lighthouse")).unwrap();
    assert_eq!(view(id)["questions"][0]["result"]["right"], "coast");
    let again = practice::answer(&app.store, id, 0, &json!("coast"));
    assert_eq!(again.unwrap_err().code, Code::InvalidRequest);
    assert_eq!(
        states_of_open(&app, &key),
        json!({ "id": id, "answered": 1 })
    );

    // It goes on even if the certification is no longer there.
    app.remove(&key).unwrap();
    practice::answer(&app.store, id, 1, &json!("12")).unwrap();
    practice::finish(&app.store, id).unwrap();
    let finished = view(id);
    // One wrong answer with a penalty of 0.5, and one that does not count.
    assert_eq!(
        (&finished["points"], &finished["maximum"]),
        (&json!(0.5), &json!(2.0))
    );

    let repeated = practice::repeat(&app.store, id).unwrap();
    assert_eq!(view(repeated)["introduction"], before["introduction"]);
    assert_eq!(view(repeated)["questions"], before["questions"]);
    let history = app.progress("es").unwrap();
    assert_eq!(history[0]["removed"], true);
    assert_eq!(history[0]["attempts"].as_array().unwrap().len(), 1);
}

/// Two tabs that answer the last two questions, and a disk that fills up just at the end.
#[test]
fn a_set_with_everything_answered_is_never_left_open() {
    let (app, catalog, _) = start("answered");
    let key = catalog.key(THEORY);
    bring(&app, &key);
    let (app, store) = (&app, &app.store);
    let run = |sql: &str| store.lock().execute_batch(sql).unwrap();
    let begin = || {
        let id = practice::start(store, &app.content(&key, "es").unwrap(), "geography").unwrap();
        let view = practice::view(store, id).unwrap();
        let questions = view["questions"].as_array().unwrap().len();
        (id, questions)
    };
    let is_finished = |id| practice::view(store, id).unwrap()["finished"].is_i64();
    for _ in 0..20 {
        let (id, questions) = begin();
        (0..questions - 2).for_each(|position| answer(app, id, position).unwrap());
        thread::scope(|scope| {
            for position in [questions - 2, questions - 1] {
                scope.spawn(move || answer(app, id, position).unwrap());
            }
        });
        assert!(is_finished(id));
    }

    let (id, questions) = begin();
    (0..questions - 1).for_each(|position| answer(app, id, position).unwrap());
    run("CREATE TRIGGER full BEFORE UPDATE ON attempts BEGIN SELECT RAISE(ABORT, 'full'); END");
    assert!(answer(app, id, questions - 1).is_err());
    run("DROP TRIGGER full");
    answer(app, id, questions - 1).unwrap();
    assert!(is_finished(id));

    // Two that were begun at once are both closed by the next one.
    let [blank, answered] = [0; 2].map(|_| attempts::repeat(store, id).unwrap());
    answer(app, answered, 0).unwrap();
    begin();
    assert!(is_finished(answered) && practice::view(store, blank).is_err());
}

fn states_of_open(app: &App, key: &str) -> Value {
    app.certification(key, "es").unwrap()["blocks"][1]["sets"][0]["open"].clone()
}

#[test]
fn a_backup_recovers_everything_on_another_computer() {
    let (app, catalog, folder) = start("backup");
    let key = catalog.key(THEORY);
    bring(&app, &key);
    let id = pass(&app, &key, "geography");
    progress::set_read(&app.store, &key, "island", true).unwrap();
    let copy = backup::export(&app.store).unwrap();

    let other = open(&folder.join("other"));
    other.import(&copy).unwrap();
    let library = other.library("es").unwrap();
    assert_eq!(library[0]["problem"], "missing-content");
    assert_eq!(
        practice::view(&other.store, id).unwrap(),
        practice::view(&app.store, id).unwrap()
    );
    refresh(&other);
    bring(&other, &key);
    assert_eq!(other.certification(&key, "es").unwrap()["done"], 6);

    // A wrong copy changes nothing.
    let mut broken = copy.clone();
    broken["tables"]["answers"][0]["attempt"] = json!(999);
    let mut newer = copy.clone();
    newer["version"] = json!(99);
    // The keys are names of folders that are written and deleted.
    let with_key = |table: &str| {
        let mut copy = copy.clone();
        copy["tables"][table][0]["key"] = json!("../../other");
        copy
    };
    for (copy, code) in [
        (json!({}), Code::InvalidBackup),
        (broken, Code::InvalidBackup),
        (with_key("catalogs"), Code::InvalidBackup),
        (with_key("certifications"), Code::InvalidBackup),
        (newer, Code::NewerData),
    ] {
        assert_eq!(other.import(&copy).unwrap_err().code, code);
        assert_eq!(other.certification(&key, "es").unwrap()["done"], 6);
    }

    // One without settings is not data that was lost.
    let mut bare = copy.clone();
    bare["tables"]["settings"] = json!([]);
    bare["tables"]["answers"] = json!([]);
    other.import(&bare).unwrap();
    drop(other);
    let other = open(&folder.join("other"));
    assert!(other.warnings().is_empty());
    assert_eq!(
        backup::export(&other.store).unwrap()["tables"]["answers"],
        json!([])
    );
}

#[test]
fn a_copy_keeps_every_decimal() {
    for total in 1..=100 {
        let fractions: Vec<f64> = (0..=total).map(|part| part as f64 / total as f64).collect();
        let copy = json!({ "tables": { "answers": fractions } });
        let read = backup::from_outside(copy.to_string().as_bytes()).unwrap();
        assert_eq!(read["tables"]["answers"], copy["tables"]["answers"]);
    }
}

#[test]
fn an_interrupted_run_is_repaired() {
    let (app, catalog, folder) = start("interrupted");
    let key = catalog.key(THEORY);
    bring(&app, &key);
    pass(&app, &key, "geography");
    backup::save(&app.store, &app.paths).unwrap();
    let paths = app.paths.clone();
    let insert = "INSERT INTO activity (kind, subject, state, log, started_at)
                  VALUES ('install', 'x', 'running', '', 0)";
    app.store.lock().execute(insert, []).unwrap();
    drop(app);
    fs::create_dir_all(paths.staging.join(unique()).join("lessons")).unwrap();
    let orphan = format!("2.0.0-{}", unique());
    let orphan = paths.certifications.join(&key).join(orphan);
    fs::create_dir_all(&orphan).unwrap();

    let app = open(&folder.join("app"));
    assert_eq!(last(&app)["problem"], "interrupted");
    assert!(is_empty(&paths.staging) && !orphan.exists());
    assert_eq!(app.certification(&key, "es").unwrap()["done"], 5);
    drop(app);

    // The file of the data is damaged: the last copy takes its place.
    fs::write(
        paths.data.join("data.sqlite"),
        "this is not a database, not at all",
    )
    .unwrap();
    let app = open(&folder.join("app"));
    assert_eq!(last(&app)["kind"], "recover");
    assert_eq!(app.certification(&key, "es").unwrap()["done"], 5);
}

/// Whoever has no room left has to open the application to make some.
#[test]
fn what_could_not_be_written_down_with_the_disk_full_is_in_a_later_start() {
    let (app, catalog, folder) = start("unwritten");
    let key = catalog.key(THEORY);
    bring(&app, &key);
    let run = |app: &App, sql: &str| app.store.lock().execute_batch(sql).unwrap();
    run(
        &app,
        "DELETE FROM certifications;
         CREATE TRIGGER full BEFORE INSERT ON certifications
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
    );
    drop(app);
    let app = open(&folder.join("app"));
    assert!(app.certification(&key, "es").is_err());
    run(&app, "DROP TRIGGER full");
    drop(app);
    let app = open(&folder.join("app"));
    assert_eq!(app.certification(&key, "es").unwrap()["done"], 0);
}

#[test]
fn data_that_is_gone_comes_back_from_the_last_copy() {
    let (app, catalog, folder) = start("gone");
    assert!(app.warnings().is_empty());
    let key = catalog.key(THEORY);
    bring(&app, &key);
    pass(&app, &key, "geography");
    backup::save(&app.store, &app.paths).unwrap();
    let file = app.paths.data.join("data.sqlite");
    drop(app);

    let open = || open(&folder.join("app"));
    for case in ["missing", "empty", "new"] {
        fs::remove_file(&file).unwrap();
        match case {
            "empty" => fs::write(&file, "").unwrap(),
            // The computer went off while the copy was taking its place.
            "new" => Store::open(&file).unwrap().migrate(VERSION).unwrap(),
            _ => {}
        }
        let app = open();
        assert_eq!(app.warnings(), ["recovered"], "{case}");
        assert_eq!(last(&app)["kind"], "recover", "{case}");
        assert_eq!(app.certification(&key, "es").unwrap()["done"], 5, "{case}");
        drop(app);
        assert!(open().warnings().is_empty(), "{case}");
    }
}

#[test]
fn a_download_stops_as_soon_as_it_is_asked() {
    let (app, server, _) = start("stopped");
    let key = server.key(THEORY);
    server.silent.store(true, Ordering::Relaxed);
    let stops = |ask: &dyn Fn()| {
        thread::sleep(Duration::from_secs(1));
        assert!(app.is_busy());
        let start = Instant::now();
        ask();
        wait(&app);
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(last(&app)["problem"], "cancelled");
        assert!(is_empty(&app.paths.staging));
    };
    app.install(&key).unwrap();
    stops(&|| app.cancel(&key));
    assert!(install::read(&app.paths, &key).is_none());

    app.refresh().unwrap();
    stops(&|| {
        app.close();
        app.stop_labs().unwrap();
    });
    // There is nothing wrong in the catalog.
    let known = catalog::list(&app.store).unwrap().remove(0);
    assert!(known.problem.is_none() && catalog::saved(&app.paths, &known).is_some());
}

#[test]
fn nothing_is_left_of_a_catalog_that_is_unlinked() {
    let (app, server, folder) = start("unlinked");
    let key = catalog::list(&app.store).unwrap().remove(0).key;
    let copy = app.paths.cache.join(&key);
    assert!(copy.is_dir());
    // While it is being read.
    server.silent.store(true, Ordering::Relaxed);
    app.refresh().unwrap();
    thread::sleep(Duration::from_secs(1));
    app.unlink(&key).unwrap();
    // Nobody waits for a server that says nothing, and there is nothing wrong in the others.
    let start = Instant::now();
    wait(&app);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(!copy.exists());
    let refresh = &activity::list(&app.store).unwrap()[1];
    assert_eq!(
        (&refresh["kind"], &refresh["state"]),
        (&json!("refresh"), &json!("done"))
    );

    // It is linked again while another page had begun to, and stops.
    server.silent.store(false, Ordering::Relaxed);
    let link = |check| catalog::link(&app.store, &app.paths, &server.address, check);
    let error = link(&|| {
        link(&|| Ok(())).unwrap();
        Err(Code::Cancelled.into())
    });
    assert_eq!(error.unwrap_err().code, Code::Cancelled);
    assert!(copy.is_dir());
    app.unlink(&key).unwrap();
    assert!(!copy.exists());

    // When it could not be deleted then, it is in the next start.
    let other = app.paths.cache.join("other");
    drop(app);
    for folder in [&copy, &other] {
        fs::create_dir(folder).unwrap();
    }
    open(&folder.join("app"));
    assert!(!copy.exists() && other.exists());
}

#[test]
fn a_folder_of_this_computer_is_a_catalog_too() {
    let folder = workspace("folder");
    let catalog = Catalog::serve(&folder);
    // Its author does not need to generate the index.
    fs::remove_file(catalog.folder.join(INDEX)).unwrap();
    let app = open(&folder.join("app"));
    app.link(catalog.folder.to_str().unwrap()).unwrap();
    let catalogs = app.catalogs("es").unwrap();
    let key = catalogs[0]["certifications"][1]["key"].as_str().unwrap();
    bring(&app, key);
    let error = app.link(catalog.folder.to_str().unwrap()).unwrap_err();
    assert_eq!(error.code, Code::AlreadyLinked);
}

#[test]
fn only_the_page_of_the_application_can_use_it() {
    let (app, catalog, _) = start("session");
    let key = catalog.key(THEORY);
    bring(&app, &key);
    let listener = web_server::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let session = "secret".to_string();
    let heartbeat = HEARTBEAT;
    let server = Server {
        app,
        port,
        session,
        heartbeat,
    };
    let (name, address) = (server.cookie(), server.entry());
    thread::spawn(move || web_server::serve(listener, move |request| server.respond(request)));

    let own = format!("127.0.0.1:{port}");
    let ask = |method: &str, path: &str, host: &str, extra: &str| {
        let mut stream = TcpStream::connect(&own).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{extra}\r\n"
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    };
    let status = |answer: String| answer.split(' ').nth(1).unwrap().to_string();
    // Another application of this computer, and another run of this one with its own folder.
    let cookie = format!("Cookie: session=1; {name}1=other; {name}=secret\r\n");
    let cookie = cookie.as_str();
    let origin = format!("{cookie}Origin: http://{own}\r\n");
    let foreign = format!("{cookie}Origin: https://example.org\r\n");
    let image = format!("/content/{key}/assets/map.svg");

    assert_eq!(status(ask("GET", "/api/state", &own, cookie)), "200");
    assert_eq!(status(ask("GET", &image, &own, cookie)), "200");
    let policy =
        "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; sandbox\r\n";
    assert!(ask("GET", &image, &own, cookie).contains(policy));
    let wrong = format!("Cookie: {name}=other\r\n");
    let another = format!("Cookie: {name}1=secret\r\n");
    for (path, host, extra) in [
        ("/api/state", own.as_str(), ""),
        ("/api/state", own.as_str(), another.as_str()),
        ("/api/state", own.as_str(), wrong.as_str()),
        ("/api/state", "example.org", cookie),
        (image.as_str(), own.as_str(), ""),
    ] {
        assert_eq!(
            status(ask("GET", path, host, extra)),
            "403",
            "{path} {host} {extra}"
        );
    }
    assert_eq!(
        status(ask("POST", "/api/catalogs/refresh", &own, cookie)),
        "403"
    );
    assert_eq!(
        status(ask("POST", "/api/catalogs/refresh", &own, &foreign)),
        "403"
    );
    assert_eq!(
        status(ask("POST", "/api/catalogs/refresh", &own, &origin)),
        "200"
    );
    // Another program of the same address is the same site, and its pages do have the cookie.
    for site in ["same-site", "cross-site"] {
        let fetched = format!("{cookie}Sec-Fetch-Site: {site}\r\nSec-Fetch-Mode: no-cors\r\n");
        for path in ["/", "/api/events", image.as_str()] {
            assert_eq!(status(ask("GET", path, &own, &fetched)), "403", "{path}");
        }
        let link = format!("Sec-Fetch-Site: {site}\r\nSec-Fetch-Mode: navigate\r\n");
        assert_eq!(status(ask("GET", "/", &own, &link)), "200");
        assert_eq!(status(ask("GET", "/attempts/1", &own, &link)), "200");
        assert_eq!(status(ask("GET", "/api/events", &own, &link)), "403");
    }
    for path in [
        format!("/content/{key}/certification.toml"),
        format!("/content/{key}/assets/..%2fcertification.toml"),
        format!("/content/{key}/assets/%2e%2e/certification.toml"),
        "/content/../assets/map.svg".to_string(),
        "/cards/..%2f..%2fdata/data.sqlite".to_string(),
    ] {
        assert_eq!(status(ask("GET", &path, &own, cookie)), "404", "{path}");
    }
    // The page speaks before knowing who is there.
    assert!(ask("GET", "/locales", &own, "").ends_with(r#"["en","es"]"#));
    // The secret is changed for a cookie that other pages cannot send.
    let entry = ask("GET", "/?session=secret", &own, "");
    assert!(entry.contains("Location: /\r\n") && entry.contains("HttpOnly; SameSite=Strict"));
    assert_eq!(common::cookie(&address), format!("{name}=secret"));
    assert!(!ask("GET", "/?session=wrong", &own, "").contains("Set-Cookie"));
}

/// Asks for something in a connection that is only kept open if it is admitted, and gives the status of the answer.
fn ask_there(stream: &mut BufReader<TcpStream>, request: &str) -> String {
    stream.get_mut().write_all(request.as_bytes()).unwrap();
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        assert!(
            stream.read_line(&mut head).unwrap() > 0,
            "{request}: {head}"
        );
    }
    let status = head.split(' ').nth(1).unwrap().to_string();
    let next = if status == "200" {
        "keep-alive"
    } else {
        "close"
    };
    let next = format!("\r\nConnection: {next}\r\n");
    assert!(head.contains(&next), "{head}");
    let size = head.split("Content-Length: ").nth(1).unwrap();
    let size = size.lines().next().unwrap().parse().unwrap();
    stream.read_exact(&mut vec![0; size]).unwrap();
    status
}

#[test]
fn each_request_of_a_connection_is_admitted_by_itself() {
    let app = open(&workspace("admitted").join("app"));
    let listener = web_server::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Server {
        app,
        port,
        session: "secret".to_string(),
        heartbeat: HEARTBEAT,
    };
    let name = server.cookie();
    thread::spawn(move || web_server::serve(listener, move |request| server.respond(request)));
    let own = format!("127.0.0.1:{port}");
    let host = format!("Host: {own}\r\n");
    let cookie = format!("Cookie: {name}=secret\r\n");
    let origin = format!("Origin: http://{own}\r\n");
    let state = "GET /api/state";
    let change = "PATCH /api/settings";
    let good = [host.as_str(), &cookie, &origin];
    let ask = |stream: &mut BufReader<TcpStream>, asked: &str, headers: &[&str]| {
        let body = if asked == change {
            r#"{"theme":"dark"}"#
        } else {
            ""
        };
        let (headers, size) = (headers.concat(), body.len());
        let head = format!("{asked} HTTP/1.1\r\n{headers}Content-Length: {size}\r\n\r\n");
        ask_there(stream, &(head + body))
    };
    for (asked, headers) in [
        (state, vec!["Host: example.org\r\n", &cookie, &origin]),
        (state, vec![&host]),
        (state, vec![&host, "Cookie: session=secret\r\n"]),
        (state, vec![&cookie]),
        (
            state,
            vec![&host, &cookie, "Sec-Fetch-Site: cross-site\r\n"],
        ),
        (
            "GET /api/events",
            vec![&host, &cookie, "Sec-Fetch-Site: same-site\r\n"],
        ),
        (change, vec![&host, &cookie]),
        (change, vec![&host, &origin]),
        (
            change,
            vec![&host, &cookie, "Origin: https://example.org\r\n"],
        ),
        (change, vec!["Host: example.org\r\n", &cookie, &origin]),
    ] {
        // What the ones before were allowed to do is not of the next one.
        let mut stream = BufReader::new(TcpStream::connect(&own).unwrap());
        assert_eq!(ask(&mut stream, state, &good), "200");
        assert_eq!(ask(&mut stream, change, &good), "200");
        assert_eq!(
            ask(&mut stream, asked, &headers),
            "403",
            "{asked} {headers:?}"
        );
        assert_eq!(stream.read(&mut [0]).unwrap(), 0);
    }
}

#[test]
fn a_browser_only_keeps_the_last_cookie_of_a_folder() {
    let folder = workspace("cookies");
    let [app, other] = ["app", "other"].map(|name| open(&folder.join(name)));
    // Each run has its own port and its own secret.
    let cookie = |app: &Arc<App>, port| {
        let server = Server {
            app: app.clone(),
            port,
            session: format!("secret-{port}"),
            heartbeat: HEARTBEAT,
        };
        let answer = server.respond(&Request {
            method: "GET".into(),
            path: Vec::new(),
            query: vec![("session".into(), server.session.clone())],
            headers: vec![("Host".into(), format!("127.0.0.1:{port}"))],
            content: Vec::new().into(),
        });
        let mut headers = answer.headers.into_iter();
        let (_, cookie) = headers.find(|(name, _)| *name == "Set-Cookie").unwrap();
        cookie.split('=').next().unwrap().to_string()
    };
    assert_eq!(cookie(&app, 1), cookie(&app, 2));
    assert_ne!(cookie(&app, 1), cookie(&other, 1));
}

#[test]
fn closing_the_last_page_is_noticed_without_any_event() {
    let app = open(&workspace("pages").join("app"));
    let listener = web_server::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Server {
        app: app.clone(),
        port,
        session: "secret".to_string(),
        heartbeat: Duration::from_millis(20),
    };
    let name = server.cookie();
    thread::spawn(move || web_server::serve(listener, move |request| server.respond(request)));
    let page = || {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let host = format!("Host: 127.0.0.1:{port}\r\nCookie: {name}=secret");
        write!(stream, "GET /api/events HTTP/1.1\r\n{host}\r\n\r\n").unwrap();
        stream.read_exact(&mut [0; 12]).unwrap();
        stream
    };
    let becomes = |listened: bool| {
        let start = Instant::now();
        while app.events.are_listened() != listened {
            assert!(start.elapsed() < Duration::from_secs(10), "{listened}");
            thread::sleep(Duration::from_millis(5));
        }
    };
    // The browser keeps some of its connections although no page uses them.
    let mut kept = BufReader::new(TcpStream::connect(("127.0.0.1", port)).unwrap());
    let look = format!("GET /locales HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    assert_eq!(ask_there(&mut kept, &look), "200");
    let (first, second) = (page(), page());
    becomes(true);
    drop(first);
    thread::sleep(Duration::from_millis(200));
    assert!(app.events.are_listened());
    drop(second);
    becomes(false);
    assert_eq!(ask_there(&mut kept, &look), "200");
}

#[test]
fn preparing_hyper_v_says_what_is_left_to_do() {
    let desk = Desk::default();
    let folder = workspace("prepare-hyper-v");
    let app = open_on(&folder, Environments::default(), Box::new(desk.clone()));
    let paths = app.paths.clone();
    let listener = web_server::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Server {
        app,
        port,
        session: "secret".to_string(),
        heartbeat: HEARTBEAT,
    };
    let name = server.cookie();
    thread::spawn(move || web_server::serve(listener, move |request| server.respond(request)));
    let own = format!("127.0.0.1:{port}");
    let prepare = || {
        let mut stream = TcpStream::connect(&own).unwrap();
        let session = format!("Cookie: {name}=secret\r\nOrigin: http://{own}");
        write!(
            stream,
            "POST /api/hyper-v HTTP/1.1\r\nHost: {own}\r\nConnection: close\r\n{session}\r\n\r\n"
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    };
    assert!(!permission::is_given(&paths));
    assert!(prepare().ends_with(r#"{"next":"restart"}"#));
    // It is remembered, to take it back in the end.
    assert!(permission::is_given(&paths));
    // The learner can also say no to Windows.
    desk.refuses.store(true, Ordering::Relaxed);
    let refused = prepare();
    assert!(refused.contains(" 409 ") && refused.contains("hyper-v-not-prepared"));
}

#[test]
fn what_the_learner_chooses_is_kept_only_if_it_is_valid() {
    let app = open(&workspace("settings"));
    let choices = [
        ("theme", json!("light"), json!("blue")),
        ("automatic-updates", json!(true), json!("yes")),
        ("current-certification", json!("abc"), json!(1)),
    ];
    for (name, valid, invalid) in choices {
        app.change_settings(&json!({ name: valid })).unwrap();
        let refused = app.change_settings(&json!({ name: invalid }));
        assert_eq!(refused.unwrap_err().code, Code::InvalidRequest, "{name}");
        assert_eq!(app.settings().unwrap()[name], valid);
    }
}
