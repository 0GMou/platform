//! What is of the learner is neither deleted nor lost, and nothing leaves them without a way out.

mod common;

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use common::machines::{bench_with, reopen};
use common::{Catalog, assert_copied, bring, connections, open, start, take, wait, workspace};
use platform::app::App;
use platform::connections::{Connections, Entered};
use platform::error::Code;
use platform::exam::{self, Phase};
use platform::labs::lab;
use platform::labs::provider::Power;
use platform::paths::Paths;
use platform::routes::{HEARTBEAT, Server};
use platform::system::keys::{KeyStore, Secret};
use platform::{activity, backup, install, news, practice, program};
use serde_json::{Value, json};
use web_server::{Body, Request, Response};

fn answer(app: &Arc<App>, method: &str, path: &str) -> Response {
    let server = Server {
        app: app.clone(),
        port: 1,
        session: "s".into(),
        heartbeat: HEARTBEAT,
    };
    let cookie = format!("{}=s", server.cookie());
    let headers = [
        ("Host", "127.0.0.1:1"),
        ("Origin", "http://127.0.0.1:1"),
        ("Cookie", cookie.as_str()),
    ];
    server.respond(&Request {
        method: method.into(),
        path: path.split('/').map(str::to_string).collect(),
        query: Vec::new(),
        headers: headers
            .map(|(name, value)| (name.into(), value.into()))
            .into(),
        content: Vec::new().into(),
    })
}

fn ask(app: &Arc<App>, method: &str, path: &str) -> (u16, Value) {
    let answer = answer(app, method, path);
    let content = match answer.body {
        Body::Whole(content) => serde_json::from_slice(&content).unwrap_or_default(),
        _ => Value::Null,
    };
    (answer.status, content)
}

fn write(place: &Path, content: &str) {
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    fs::write(place, content).unwrap();
}

fn is_done(folder: &Path, option: &str) -> bool {
    let mut program = Command::new(env!("CARGO_BIN_EXE_platform"))
        .args([option, "--folder"])
        .arg(folder)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = program.try_wait().unwrap() {
            return status.success();
        }
        if start.elapsed() > Duration::from_secs(60) {
            program.kill().unwrap();
            program.wait().unwrap();
            panic!("{option} has not ended");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_folder_of_the_learner_is_neither_used_nor_erased() {
    // Names that the application also uses.
    for name in [
        "data/thesis.txt",
        "data/data.sqlite",
        "labs/photos/a.jpg",
        "staging/work/b.txt",
    ] {
        let folder = workspace("care-taken").join("own");
        let own = folder.join(name);
        write(&own, "mine");
        assert!(!is_done(&folder, "--no-browser"), "{name}");
        assert!(!is_done(&folder, "--erase"), "{name}");
        let refused = Paths::create(&folder).err().map(|error| error.code.name());
        assert_eq!(refused, Some("folder-taken"), "{name}");
        assert_eq!(fs::read_to_string(&own).unwrap(), "mine");
        // Nothing is left in it either.
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "{name}");
    }
}

#[test]
fn the_data_say_whose_folder_it_is_without_its_mark() {
    let root = workspace("care-mark");
    let (own, other) = (root.join("own"), root.join("other"));
    let app = open(&own);
    let place = |name: &str| root.join(name).join("data/data.sqlite");
    // What a run that is killed leaves: what is still open is not in the file yet.
    write(&place("killed"), "");
    fs::copy(place("own"), place("killed")).unwrap();
    drop(app);
    for name in ["own", "killed"] {
        fs::write(root.join(name).join("folder"), "damaged").unwrap();
        assert!(Paths::create(&root.join(name)).is_ok(), "{name}");
    }

    // A database of another program, with everything else of someone else.
    fs::create_dir_all(other.join("data")).unwrap();
    let data = other.join("data/data.sqlite");
    let connection = rusqlite::Connection::open(&data).unwrap();
    connection
        .execute_batch("CREATE TABLE photos (id)")
        .unwrap();
    drop(connection);
    write(&other.join("labs/a.jpg"), "mine");
    let before = fs::read(&data).unwrap();
    for option in ["--erase", "--no-browser"] {
        assert!(!is_done(&other, option), "{option}");
    }
    assert_eq!(fs::read(&data).unwrap(), before);
    assert_eq!(fs::read_dir(other.join("data")).unwrap().count(), 1);
    assert!(other.join("labs/a.jpg").is_file());
}

#[test]
fn what_is_not_its_own_inside_its_folder_stays() {
    let folder = workspace("care-inside").join("app");
    drop(open(&folder));
    let others = ["labs/photos/a.jpg", "staging/work/b.txt"];
    let others = others.map(|name| folder.join(name));
    others.iter().for_each(|place| write(place, "mine"));
    let app = open(&folder);
    wait(&app);
    assert!(others.iter().all(|place| place.is_file()));
}

#[test]
fn what_is_done_is_copied_and_comes_back() {
    let folder = workspace("care-copies").join("app");
    let app = open(&folder);
    let paths = app.paths.clone();
    // The one of its start, unless something has changed.
    app.save_copy();
    let before = backup::list(&paths).unwrap().len();
    app.save_copy();
    assert_eq!(backup::list(&paths).unwrap().len(), before);
    app.change_settings(&json!({ "memory-reserve-mib": 777 }))
        .unwrap();
    app.save_copy();
    assert_eq!(backup::list(&paths).unwrap().len(), before + 1);
    assert!(app.warnings().is_empty());
    drop(app);

    fs::write(paths.data.join("data.sqlite"), "this is not a database").unwrap();
    let app = open(&folder);
    assert_eq!(app.settings().unwrap()["memory-reserve-mib"], 777);
    assert_eq!(
        ask(&app, "GET", "api/state").1["warnings"],
        json!(["recovered"])
    );
}

#[test]
fn a_start_copies_what_the_last_run_left() {
    let folder = workspace("care-start").join("app");
    let app = open(&folder);
    app.change_settings(&json!({ "memory-reserve-mib": 777 }))
        .unwrap();
    let before = backup::list(&app.paths).unwrap().len();
    // As if it had been killed.
    drop(app);
    let app = open(&folder);
    assert_eq!(backup::list(&app.paths).unwrap().len(), before + 1);
    let last = backup::list(&app.paths).unwrap()[0];
    let last = backup::read(&app.paths, last).unwrap();
    assert!(last["tables"]["settings"].to_string().contains("777"));
}

#[test]
fn what_is_done_is_copied_while_it_is_open() {
    let folder = workspace("care-while").join("app");
    let app = open(&folder);
    let before = backup::list(&app.paths).unwrap().len();
    app.change_settings(&json!({ "memory-reserve-mib": 777 }))
        .unwrap();
    let learner = app.clone();
    let closed = thread::spawn(move || {
        let start = Instant::now();
        let copies = || backup::list(&learner.paths).unwrap().len();
        while copies() == before && start.elapsed() < Duration::from_secs(60) {
            thread::sleep(Duration::from_millis(20));
        }
        learner.close();
    });
    program::open::wait(&app, true, &folder, Duration::from_millis(500));
    closed.join().unwrap();
    // Only one, because nothing else has changed.
    assert_eq!(backup::list(&app.paths).unwrap().len(), before + 1);
    assert_copied(&app);
}

#[test]
fn a_newer_version_is_said() {
    let folder = workspace("care-news");
    let catalog = Catalog::serve(&folder);
    let app = open(&folder.join("app"));
    let address = format!("{}/latest", catalog.address);
    // Before the first one is published.
    assert_eq!(news::read(&address).unwrap(), None);
    let publish = |name: &str| {
        let said = json!({ "tag_name": name }).to_string();
        fs::write(catalog.folder.join("latest"), said).unwrap();
    };
    for old in ["v0.9.0", env!("CARGO_PKG_VERSION"), "tomorrow"] {
        publish(old);
        assert_eq!(news::read(&address).unwrap(), None, "{old}");
    }
    let said = || ask(&app, "GET", "api/state").1["newer-version"].clone();
    assert_eq!(said(), Value::Null);
    publish("v99.1.0");
    app.look_for_news(address);
    let start = Instant::now();
    while said().is_null() && start.elapsed() < Duration::from_secs(60) {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(said(), "99.1.0");
}

#[test]
#[cfg(windows)]
fn what_is_private_is_only_of_its_user_in_any_folder() {
    let place = workspace("care-private").join("address");
    platform::paths::write_private(&place, b"secret").unwrap();
    assert_eq!(fs::read(&place).unwrap(), b"secret");
    // Without its modules, which are not found if a newer PowerShell started this.
    let order = "[IO.File]::GetAccessControl($env:PLACE).GetSecurityDescriptorSddlForm('Access')";
    let said = Command::new("powershell")
        .args(["-NoProfile", "-Command", order])
        .env("PLACE", &place)
        .output()
        .unwrap();
    let rights = String::from_utf8_lossy(&said.stdout).into_owned();
    // Nothing comes from the folder, and there is no group of users.
    let (_, rights) = rights.split_once("D:").unwrap();
    assert!(rights.starts_with('P'), "{rights}");
    assert_eq!(rights.matches("(A;").count(), 3, "{rights}");
    for everyone in [";WD)", ";BU)", ";AU)"] {
        assert!(!rights.contains(everyone), "{rights}");
    }
}

#[test]
fn a_copy_that_cannot_be_kept_is_said() {
    let app = open(&workspace("care-full").join("app"));
    fs::remove_dir_all(&app.paths.backups).unwrap();
    fs::write(&app.paths.backups, "").unwrap();
    for _ in 0..2 {
        app.change_settings(&json!({ "theme": "light" })).unwrap();
        app.save_copy();
    }
    assert_eq!(app.warnings(), ["no-copy"]);
    // Only once, however many times it is tried.
    let said = activity::list(&app.store).unwrap();
    let said = said.iter().filter(|one| json!(one)["kind"] == "copy");
    assert_eq!(said.count(), 1);
    fs::remove_file(&app.paths.backups).unwrap();
    fs::create_dir(&app.paths.backups).unwrap();
    app.save_copy();
    assert!(app.warnings().is_empty());
}

#[test]
fn a_huge_reserve_is_not_admitted() {
    let app = open(&workspace("care-reserve").join("app"));
    let huge = json!({ "memory-reserve-mib": u64::MAX });
    assert!(app.change_settings(&huge).is_err());
}

#[test]
fn a_damaged_record_of_connections_does_not_forget_them() {
    let folder = workspace("care-connections");
    let kept = connections(&folder);
    let key = || Secret::new("k");
    for name in ["aws", "proxmox"] {
        kept.save(name, json!({ "a": 1 }), &key()).unwrap();
    }
    let data = Paths::create(&folder).unwrap().data;
    let file = data.join("connections.json");
    let good = fs::read(&file).unwrap();
    fs::write(&file, &good[..good.len() / 2]).unwrap();
    assert!(kept.names().is_err());
    assert!(kept.save("cml", json!({ "a": 1 }), &key()).is_err());
    fs::write(&file, &good).unwrap();
    assert_eq!(kept.names().unwrap(), ["aws", "proxmox"]);

    // When it opens, it is set aside.
    fs::write(&file, "[").unwrap();
    let aside = kept.repair().unwrap().unwrap();
    assert_eq!(fs::read_to_string(aside).unwrap(), "[");
    assert!(kept.names().unwrap().is_empty() && kept.repair().unwrap().is_none());
}

/// The store of the system is the same one for every folder.
#[derive(Clone, Default)]
struct Shared(Arc<common::Pocket>);

impl KeyStore for Shared {
    fn check(&self) -> platform::error::Result<()> {
        self.0.check()
    }
    fn read(&self, name: &str) -> platform::error::Result<Option<Secret>> {
        self.0.read(name)
    }
    fn write(&self, name: &str, secret: &Secret) -> platform::error::Result<()> {
        self.0.write(name, secret)
    }
    fn remove(&self, name: &str) -> platform::error::Result<()> {
        self.0.remove(name)
    }
}

#[test]
fn two_folders_do_not_share_their_keys() {
    let folder = workspace("care-keys");
    let store = Shared::default();
    let [one, other] = ["one", "other"].map(|name| {
        let paths = Paths::create(&folder.join(name)).unwrap();
        Connections::new(&paths, Box::new(store.clone()))
    });
    for (connections, key) in [(&one, "first"), (&other, "second")] {
        let settings = json!({ "a": 1 });
        connections
            .save("aws", settings, &Secret::new(key))
            .unwrap();
    }
    other.remove("aws").unwrap();
    let enter = |from: &Connections| {
        let entered = Entered::default();
        from.enter("aws", &entered, |_, key| Ok(key.reveal().to_string()))
    };
    assert_eq!(*enter(&one).unwrap(), "first");
    assert!(enter(&other).is_err());
}

#[test]
fn another_key_for_the_same_server_is_used_at_once() {
    let folder = workspace("care-new-key");
    let paths = Paths::create(&folder).unwrap();
    let connections = Connections::new(&paths, Box::new(Shared::default()));
    let (entered, times) = (Entered::default(), Cell::new(0));
    let save = |key| {
        let settings = json!({ "address": "https://server" });
        connections.save("proxmox", settings, &Secret::new(key))
    };
    let enter = || {
        let used = connections.enter("proxmox", &entered, |_, key| {
            times.set(times.get() + 1);
            Ok(key.reveal().to_string())
        });
        used.unwrap()
    };
    save("first").unwrap();
    assert_eq!((*enter()).as_str(), "first");
    save("second").unwrap();
    assert_eq!((*enter()).as_str(), "second");
    connections.remove("proxmox").unwrap();
    save("third").unwrap();
    assert_eq!((*enter()).as_str(), "third");
    // It does not enter again for each question.
    enter();
    assert_eq!(times.get(), 3);
}

#[test]
fn a_copy_of_any_shape_is_refused() {
    let shapes = [
        "",
        "null",
        "[]",
        r#""x""#,
        r#"{"tables":[]}"#,
        r#"{"tables":{"catalogs":{}}}"#,
        r#"{"tables":{"catalogs":[1]}}"#,
    ];
    let app = open(&workspace("care-shapes").join("app"));
    for text in shapes {
        let copy = backup::from_outside(text.as_bytes());
        let done = copy.and_then(|copy| app.import(&copy));
        let code = done.expect_err(text).code.name();
        assert_eq!(code, "invalid-backup", "{text}");
    }
}

#[test]
fn only_the_files_that_a_text_gives_can_be_downloaded() {
    let place = "certifications/single-server/files";
    let statement = "certifications/single-server/exercises/create-group.toml";
    let files = ["answer.sh", "guide.txt", "after.txt"].map(|name| format!("{place}/{name}"));
    let [answer, guide, after] = files.each_ref().map(|file| (file.as_str(), "", "text"));
    let bench = bench_with(
        "care-files",
        "single-server",
        &[
            answer,
            guide,
            after,
            (
                statement,
                "statement = \"",
                "statement = \"Read the [guide](files/guide.txt), not `files/answer.sh`. ",
            ),
            (
                statement,
                "solution = \"",
                "solution = \"And [this](files/after.txt). ",
            ),
        ],
    );
    let app = &bench.app;
    let status = |name: &str| ask(app, "GET", &format!("content/{}/files/{name}", bench.key)).0;
    let all = || ["answer.sh", "guide.txt", "after.txt"].map(status);
    assert_eq!(all(), [404, 200, 200]);
    let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait(app);
    app.begin_exam(id, false, 0).unwrap();
    wait(app);
    assert_eq!(all(), [404, 200, 404]);
}

#[test]
fn an_attempt_shows_the_files_of_its_version() {
    let (app, catalog, _) = start("care-versions");
    let key = catalog.key("paper-exams");
    let folder = "certifications/paper-exams";
    let [manifest, set] =
        ["certification", "questions/kinds"].map(|name| format!("{folder}/{name}.toml"));
    let [image, notes] =
        ["assets/lights.svg", "files/notes.txt"].map(|name| format!("{folder}/{name}"));
    let publish = |from: &str, to: &str| {
        catalog.publish(
            &manifest,
            &format!("version = \"{from}\""),
            &format!("version = \"{to}\""),
        );
        app.refresh().unwrap();
        wait(&app);
        bring(&app, &key);
        let installed = install::read(&app.paths, &key).unwrap();
        assert_eq!(installed.current.version, to);
    };
    let read = |address: &str| {
        let answer = answer(&app, "GET", address.trim_start_matches('/'));
        match answer.body {
            Body::Whole(content) if answer.status == 200 => {
                Some(String::from_utf8(content.to_vec()).unwrap())
            }
            _ => None,
        }
    };
    // The addresses of the image of an area and of the file that a new attempt has.
    let start = || {
        let content = app.content(&key, "en").unwrap();
        let id = practice::start(&app.store, &content, "kinds").unwrap();
        let view = practice::view(&app.store, id).unwrap();
        let questions = view["questions"].as_array().unwrap();
        let image = questions
            .iter()
            .find_map(|question| question["image"].as_str());
        let text = questions[0]["text"].as_str().unwrap();
        let file = text.split('"').find(|part| part.starts_with("/content/"));
        [image, file].map(|address| address.unwrap_or_default().to_string())
    };
    catalog.change(&notes, "", "first");
    catalog.change(&set, "text = \"", "text = \"[Notes](files/notes.txt). ");
    publish("1.0.0", "1.1.0");
    let first = start();
    let drawn = fs::read_to_string(catalog.folder.join(&image)).unwrap();
    let old = [Some(drawn.clone()), Some("first".to_string())];
    assert_eq!(first.each_ref().map(|address| read(address)), old);

    // The new version has another image, and does not give the file.
    catalog.change(&image, "<svg", "<svg id=\"new\"");
    catalog.change(&set, "[Notes](files/notes.txt). ", "");
    publish("1.1.0", "1.2.0");
    assert_eq!(first.each_ref().map(|address| read(address)), old);
    let [second, _] = start();
    assert_eq!(
        read(&second),
        Some(drawn.replacen("<svg", "<svg id=\"new\"", 1))
    );
    assert_eq!(read(&format!("/content/{key}/files/notes.txt")), None);

    // Only the last two are kept, and another one is never shown in place of the one that is gone.
    publish("1.2.0", "1.3.0");
    assert_eq!(first.each_ref().map(|address| read(address)), [None, None]);
    assert!(read(&second).is_some());
}

/// What it has would be taken for something of nobody.
#[test]
fn nothing_that_a_lab_uses_is_deleted_while_its_record_cannot_be_read() {
    let bench = bench_with("care-unread", "single-server", &[]);
    bench.open("create-group");
    let app = &bench.app;
    let labs = app.labs().unwrap();
    let image = labs["images"][0]["id"].as_str().unwrap();
    let record = app.paths.labs.join(bench.lab()).join("lab.json");
    let taken = take(&record);
    for refused in [app.remove(&bench.key), app.remove_image(image), app.erase()] {
        assert_eq!(refused.unwrap_err().code, Code::Files);
    }
    drop(taken);
    assert_eq!(app.remove(&bench.key).unwrap_err().code, Code::LabsExist);
    assert_eq!(app.remove_image(image).unwrap_err().code, Code::LabsExist);
    // Those of a cloud have no image here that stops it before the keys are deleted.
    fs::remove_dir_all(&app.paths.images).unwrap();
    fs::create_dir(&app.paths.images).unwrap();
    let taken = take(&record);
    assert_eq!(app.erase().unwrap_err().code, Code::Files);
    drop(taken);
    assert_eq!(bench.labs().len(), 1);
}

/// Its versions would be taken for what an installation left halfway.
#[test]
fn a_certification_is_not_deleted_while_its_record_cannot_be_read() {
    let (app, catalog, _) = start("care-unread-certification");
    let key = catalog.key("loose-questions");
    bring(&app, &key);
    catalog.publish_later("loose-questions");
    app.refresh().unwrap();
    wait(&app);
    bring(&app, &key);
    let versions = || {
        let installed = install::read(&app.paths, &key).unwrap();
        (installed.current, installed.previous.unwrap())
    };
    let kept = versions();
    let taken = take(&app.paths.certifications.join(&key).join("state.json"));
    // What is done when starting.
    install::sweep(&app.paths).unwrap();
    // The one before would be lost.
    app.install(&key).unwrap();
    wait(&app);
    let last = activity::list(&app.store).unwrap().remove(0);
    assert_eq!(last["problem"], Code::Files.name(), "{last:#}");
    drop(taken);
    assert_eq!(versions(), kept);
    for version in [kept.0, kept.1] {
        assert!(install::open(&install::folder(&app.paths, &key, &version)).is_ok());
    }
}

/// Its machines would go on, and what is done in the new one could not be reached from its exercise.
#[test]
fn another_lab_is_not_made_while_the_record_of_the_one_there_is_cannot_be_read() {
    let bench = bench_with("care-unread-again", "single-server", &[]);
    bench.open("create-group");
    let taken = take(&bench.app.paths.labs.join(bench.lab()).join("lab.json"));
    let again = |id: &str| bench.app.open_exercise(&bench.key, id, "es", None, false);
    for id in ["create-group", "create-user"] {
        assert_eq!(again(id).unwrap_err().code, Code::Files);
        // It can still be read.
        assert!(bench.exercise(id)["title"].is_string());
    }
    drop(taken);
    assert_eq!(bench.labs().len(), 1);
}

/// Another account would be connected without looking at the labs of the one there is.
#[test]
fn a_connection_that_cannot_be_read_is_not_one_that_does_not_exist() {
    let folder = workspace("care-unread-connection");
    let own = connections(&folder);
    own.save("proxmox", json!({ "address": "one" }), &Secret::new("key"))
        .unwrap();
    let taken = take(&Paths::at(&folder).data.join("connections.json"));
    assert_eq!(own.known("proxmox").unwrap_err().code, Code::Files);
    drop(taken);
    assert_eq!(own.known("proxmox").unwrap().unwrap()["address"], "one");
    assert!(own.known("another").unwrap().is_none());
}

/// An older one would take its place, and its progress would be the only one that is seen from then on.
#[test]
fn the_newest_copy_is_waited_for_while_another_program_has_it() {
    let folder = workspace("care-unread-copy");
    let app = open(&folder);
    for limit in [1, 2] {
        app.change_settings(&json!({ "cloud-limit": limit }))
            .unwrap();
        backup::save(&app.store, &app.paths).unwrap();
    }
    let (data, copies) = (app.paths.data.clone(), app.paths.backups.clone());
    let newest = backup::list(&app.paths).unwrap()[0];
    drop(app);
    fs::remove_dir_all(data).unwrap();
    let newest = copies.join(format!("{newest}.json"));
    let taken = take(&newest);
    // The administrator reads anything, and then there is something else in its place.
    if platform::paths::is_held(&fs::read(&newest).unwrap_err()) {
        let opened = App::open_with(
            &folder,
            Default::default(),
            connections(&folder),
            Box::new(platform::system::Own),
        );
        assert_eq!(opened.err().unwrap().code, Code::Files);
    }
    drop(taken);
    assert_eq!(open(&folder).settings().unwrap()["cloud-limit"], 2);
}

/// Nobody would know that its machines are still on. Closing goes on with the others, and its guard tries it
/// again.
#[test]
fn closing_does_not_end_well_with_a_lab_whose_record_cannot_be_read() {
    let bench = bench_with("care-unread-closing", "single-server", &[]);
    bench.open("create-group");
    let record = bench.app.paths.labs.join(bench.lab()).join("lab.json");
    let power = || bench.fake.state().machine("").power;
    let taken = take(&record);
    assert_eq!(bench.app.stop_labs().unwrap_err().code, Code::Files);
    assert_eq!(power(), Power::On);
    drop(taken);
    bench.app.stop_labs().unwrap();
    assert_eq!(power(), Power::Saved);
}

/// What was halfway would go on without anyone deleting it.
#[test]
fn a_lab_whose_record_cannot_be_read_could_be_halfway() {
    let bench = bench_with("care-unread-halfway", "single-server", &[]);
    bench.open("create-group");
    let app = &bench.app;
    assert!(!app.is_anything_left());
    let mut lab = app.lab(&bench.lab()).unwrap();
    lab.complete = false;
    lab.save(&app.paths).unwrap();
    assert!(app.is_anything_left());
    let taken = take(&lab.folder(&app.paths).join("lab.json"));
    assert!(app.is_anything_left());
    drop(taken);
}

/// What it has in its environment would stay there for ever.
#[test]
fn an_image_is_not_deleted_while_it_cannot_say_where_it_is() {
    let bench = bench_with("care-unread-image", "single-server", &[]);
    let app = &bench.app;
    let files = fs::read_dir(&app.paths.images).unwrap().flatten();
    let is_base = |path: &Path| path.extension().is_some_and(|kind| kind == "base");
    let base = files
        .map(|file| file.path())
        .find(|path| is_base(path))
        .unwrap();
    let details = base.with_extension("json");
    fs::write(&details, r#"{"title":"Small","environment":"hyper-v"}"#).unwrap();
    let id = base.file_stem().unwrap().to_str().unwrap();
    let taken = take(&details);
    assert_eq!(app.remove_image(id).unwrap_err().code, Code::Files);
    drop(taken);
    assert!(base.exists() && bench.fake.state().forgotten.is_empty());
    app.remove_image(id).unwrap();
    assert!(!base.exists());
    assert_eq!(bench.fake.state().forgotten, [base]);
}

#[test]
fn an_exam_that_cannot_be_graded_can_be_ended() {
    let bench = bench_with("care-ungraded", "single-server", &[]);
    let app = &bench.app;
    let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait(app);
    // Before handing it in there is nothing to give up.
    assert!(app.give_up_grading(id).is_err());
    app.begin_exam(id, false, 0).unwrap();
    wait(app);
    assert_eq!(ask(app, "GET", "api/backup").0, 409);
    // Someone deletes its machines from outside.
    bench.fake.state().machines.clear();
    app.hand_in(id).unwrap();
    let start = std::time::Instant::now();
    let has_failed = || {
        let all = activity::list(&app.store).unwrap();
        all.iter()
            .map(|one| json!(one))
            .any(|one| one["kind"] == "exam-grade" && one["state"] == "failed")
    };
    while !has_failed() {
        assert!(start.elapsed().as_secs() < 30);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    wait(app);
    assert_eq!(
        exam::read(&app.store, id).unwrap().state.phase,
        Phase::Grading
    );
    // Its answers are not a secret any more.
    assert_eq!(ask(app, "GET", "api/backup").0, 200);

    app.give_up_grading(id).unwrap();
    wait(app);
    let view = exam::view(&app.store, id).unwrap();
    assert_eq!(view["phase"], "done");
    assert_eq!(view["result"]["partial"], true);
    assert!(view["result"].get("score").is_none(), "{view}");
    assert!(lab::all(&app.paths).unwrap().is_empty());
    let history = exam::history(&app.store, &bench.key).unwrap();
    assert!(history[0]["points"].is_null() && history[0]["passed"].is_null());
    // It does not get in the way of the next one, nor of the next start.
    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    assert!(exam::open(&app.store).unwrap().is_none());
    app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait(&app);
}
