//! The application from end to end, with the fictional certifications of their own repository. They
//! are linked as any other catalog is.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::error::Code;
use platform::http::routes::{HEARTBEAT, Server};
use platform::http::{self, Response};
use platform::paths::key;
use platform::{activity, backup, install, practice, progress};
use serde_json::{Value, json};
use standard::catalog::INDEX;

const THEORY: &str = "reading-room";
const LABS: &str = "small-network";

/// Copy of the test catalog, served on this computer.
struct Catalog {
    folder: PathBuf,
    address: String,
    online: Arc<AtomicBool>,
}

impl Catalog {
    fn serve(test: &Path) -> Self {
        let original = env::var_os("TEST_CATALOG").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../mocks"),
            PathBuf::from,
        );
        assert!(
            original.join(INDEX).is_file(),
            "the tests need https://github.com/0GMou/mocks next to this repository, or its path in \
             TEST_CATALOG"
        );
        let folder = test.join("catalog");
        copy(
            &original.join("certifications"),
            &folder.join("certifications"),
        );
        fs::copy(original.join("catalog.toml"), folder.join("catalog.toml")).unwrap();
        fs::copy(original.join(INDEX), folder.join(INDEX)).unwrap();

        let listener = http::bind(0).unwrap();
        let address = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let online = Arc::new(AtomicBool::new(true));
        let (root, is_online) = (folder.clone(), online.clone());
        thread::spawn(move || {
            http::serve(listener, move |request| {
                let failure = |status| Response {
                    status,
                    ..Response::new("text/plain", "")
                };
                if !is_online.load(Ordering::Relaxed) {
                    return failure(503);
                }
                match fs::read(root.join(request.path.join("/"))) {
                    Ok(content) => Response::new("application/octet-stream", content),
                    Err(_) => failure(404),
                }
            })
        });
        Catalog {
            folder,
            address,
            online,
        }
    }

    fn key(&self, id: &str) -> String {
        key(&[&self.address, id])
    }

    /// Changes a text of a file and publishes the catalog again.
    fn publish(&self, file: &str, from: &str, to: &str) {
        self.change(file, from, to);
        let report = standard::catalog::read(&self.folder);
        fs::write(
            self.folder.join(INDEX),
            report.index.expect("a valid catalog"),
        )
        .unwrap();
    }

    fn change(&self, file: &str, from: &str, to: &str) {
        let path = self.folder.join(file);
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains(from), "{file}: {from}");
        fs::write(path, content.replacen(from, to, 1)).unwrap();
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        match entry.path().is_dir() {
            true => copy(&entry.path(), &target),
            false => drop(fs::copy(entry.path(), target).unwrap()),
        }
    }
}

/// An empty folder for one test.
fn workspace(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// Opens the application without the catalogs of the brand, which are on the internet.
fn open(folder: &Path) -> Arc<App> {
    let app = App::open(folder).unwrap();
    app.store
        .lock()
        .execute("DELETE FROM catalogs WHERE address LIKE 'https:%'", [])
        .unwrap();
    app
}

fn start(name: &str) -> (Arc<App>, Catalog, PathBuf) {
    let folder = workspace(name);
    let catalog = Catalog::serve(&folder);
    let app = open(&folder.join("app"));
    app.link(&catalog.address).unwrap();
    (app, catalog, folder)
}

fn wait(app: &App) {
    let start = Instant::now();
    while app.is_busy() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "it does not finish"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn installed(app: &Arc<App>, key: &str) -> Option<String> {
    wait(app);
    install::read(&app.paths, key).map(|installed| installed.current.version)
}

fn bring(app: &Arc<App>, key: &str) {
    app.install(key).unwrap();
    assert!(installed(app, key).is_some(), "{}", last(app));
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
        practice::answer(&app.store, id, position, &right).unwrap();
    }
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
    assert_eq!(catalogs[0]["certifications"].as_array().unwrap().len(), 4);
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
    let index = index.replace("\"standard\": \"0.2\"", "\"standard\": \"0.9\"");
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
    for (copy, code) in [
        (json!({}), Code::InvalidBackup),
        (broken, Code::InvalidBackup),
        (newer, Code::NewerData),
    ] {
        assert_eq!(other.import(&copy).unwrap_err().code, code);
        assert_eq!(other.certification(&key, "es").unwrap()["done"], 6);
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
    fs::create_dir_all(paths.staging.join("half/lessons")).unwrap();
    let orphan = paths.certifications.join(&key).join("2.0.0-orphan");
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
    let listener = http::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let session = "secret".to_string();
    let heartbeat = HEARTBEAT;
    let server = Server {
        app,
        port,
        session,
        heartbeat,
    };
    thread::spawn(move || http::serve(listener, move |request| server.respond(request)));

    let own = format!("127.0.0.1:{port}");
    let ask = |method: &str, path: &str, host: &str, extra: &str| {
        let mut stream = TcpStream::connect(&own).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n"
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    };
    let status = |answer: String| answer.split(' ').nth(1).unwrap().to_string();
    let cookie = "Cookie: other=1; session=secret\r\n";
    let origin = format!("{cookie}Origin: http://{own}\r\n");
    let foreign = format!("{cookie}Origin: https://example.org\r\n");
    let image = format!("/content/{key}/assets/map.svg");

    assert_eq!(status(ask("GET", "/api/state", &own, cookie)), "200");
    assert_eq!(status(ask("GET", &image, &own, cookie)), "200");
    assert!(ask("GET", &image, &own, cookie).contains("sandbox"));
    for (path, host, extra) in [
        ("/api/state", own.as_str(), ""),
        ("/api/state", own.as_str(), "Cookie: session=other\r\n"),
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
    for path in [
        format!("/content/{key}/certification.toml"),
        format!("/content/{key}/assets/..%2fcertification.toml"),
        format!("/content/{key}/assets/%2e%2e/certification.toml"),
        "/content/../assets/map.svg".to_string(),
        "/cards/..%2f..%2fdata/data.sqlite".to_string(),
    ] {
        assert_eq!(status(ask("GET", &path, &own, cookie)), "404", "{path}");
    }
    // The secret is changed for a cookie that other pages cannot send.
    let entry = ask("GET", "/?session=secret", &own, "");
    assert!(entry.contains("Location: /\r\n") && entry.contains("HttpOnly; SameSite=Strict"));
    assert!(!ask("GET", "/?session=wrong", &own, "").contains("Set-Cookie"));
}

#[test]
fn closing_the_last_page_is_noticed_without_any_event() {
    let app = open(&workspace("pages").join("app"));
    let listener = http::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Server {
        app: app.clone(),
        port,
        session: "secret".to_string(),
        heartbeat: Duration::from_millis(20),
    };
    thread::spawn(move || http::serve(listener, move |request| server.respond(request)));
    let page = || {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let host = format!("Host: 127.0.0.1:{port}\r\nCookie: session=secret");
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
    let (first, second) = (page(), page());
    becomes(true);
    drop(first);
    thread::sleep(Duration::from_millis(200));
    assert!(app.events.are_listened());
    drop(second);
    becomes(false);
}
