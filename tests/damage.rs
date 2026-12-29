//! The application opens whatever has happened to its files, and whatever a copy of the data has.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::machines::{ACCOUNT, Bench, Desk, Fake, Space, bench, bench_with, reopen_with};
use common::{copy, wait};
use platform::app::App;
use platform::labs::environments::Environments;
use platform::labs::provider::Provider;
use platform::paths::{DATA, Paths};
use platform::routes::{HEARTBEAT, Server};
use platform::store::VERSION;
use platform::{backup, exam};
use rusqlite::Connection;
use serde_json::{Value, json};
use web_server::{Body, Request};

/// What is left of a file, or nothing if it is gone.
type Damage = fn(&[u8]) -> Option<Vec<u8>>;

fn reopen(folder: &Path, fake: &Fake) -> Arc<App> {
    reopen_with(
        folder,
        Environments::new(vec![Arc::new(fake.clone())]),
        &Desk::default(),
    )
}

fn files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap().flatten() {
        match entry.path().is_dir() {
            true => files(&entry.path(), found),
            false => found.push(entry.path()),
        }
    }
}

fn said(panic: Box<dyn std::any::Any + Send>) -> String {
    let text = panic.downcast_ref::<String>().cloned();
    text.or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
        .unwrap_or_default()
}

/// Asks for every screen, as the page does.
fn look(app: &Arc<App>, key: &str) -> Vec<String> {
    let server = Server {
        app: app.clone(),
        port: 1,
        session: "s".into(),
        heartbeat: HEARTBEAT,
    };
    let cookie = format!("{}=s", server.cookie());
    let ask = |path: &str| {
        let request = Request {
            method: "GET".into(),
            path: path.split('/').map(str::to_string).collect(),
            query: vec![("language".into(), "es".into())],
            headers: vec![
                ("Host".into(), "127.0.0.1:1".into()),
                ("Cookie".into(), cookie.clone()),
            ],
            content: Vec::new().into(),
        };
        let answer = catch_unwind(AssertUnwindSafe(|| server.respond(&request)));
        match answer {
            Ok(response) => {
                let Body::Whole(content) = response.body else {
                    panic!()
                };
                (response.status, String::from_utf8(content).unwrap())
            }
            Err(panic) => (0, said(panic)),
        }
    };
    let mut wrong = Vec::new();
    let mut paths: Vec<String> = [
        "state",
        "activity",
        "catalogs",
        "certifications",
        "exam",
        "connections",
        "labs",
        "own-images",
        "learner-data",
        "progress",
        "backup",
        "backups",
    ]
    .iter()
    .map(|name| format!("api/{name}"))
    .collect();
    paths.push(format!("api/certifications/{key}"));
    paths.push(format!("api/certifications/{key}/exercises/create-group"));
    paths.push(format!("api/certifications/{key}/exams/accounts"));
    for id in 1..8 {
        paths.push(format!("api/attempts/{id}"));
    }
    for path in paths {
        let (status, text) = ask(&path);
        if ![200, 404, 409].contains(&status) {
            wrong.push(format!(
                "{path}: {status} {}",
                text.chars().take(200).collect::<String>()
            ));
        }
    }
    wrong
}

fn used(name: &str) -> Bench {
    let bench = bench(name);
    bench.open("create-group");
    bench.grade("create-group");
    let app = &bench.app;
    let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait(app);
    app.begin_exam(id, false, 0).unwrap();
    wait(app);
    bench
}

/// A copy of the data of an application that goes on. Nobody writes meanwhile, because what is being
/// written cannot be read in Windows.
fn still(bench: &Bench) -> PathBuf {
    let folder = bench.folder.join("still");
    let store = bench.app.store.lock();
    let _ = store.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
    copy(&bench.folder.join("app"), &folder);
    folder
}

#[test]
fn any_damaged_file() {
    let bench = used("damage-files");
    let origin = still(&bench);
    let mut all = Vec::new();
    files(&origin, &mut all);
    let mut all: Vec<_> = all
        .into_iter()
        .map(|file| file.strip_prefix(&origin).unwrap().to_path_buf())
        .collect();
    all.retain(|file| !file.to_string_lossy().ends_with("-shm"));
    // One file of the content of a certification is as good as any other.
    let mut seen = 0;
    all.retain(|file| {
        let is = file.starts_with("certifications") && file.file_name().unwrap() != "state.json";
        seen += usize::from(is);
        !is || seen % 12 == 1
    });
    let damages: [(&str, Damage); 6] = [
        ("empty", |_| Some(Vec::new())),
        ("half", |old| Some(old[..old.len() / 2].to_vec())),
        ("noise", |old| {
            Some(
                old.iter()
                    .enumerate()
                    .map(|(at, byte)| byte ^ (at as u8).wrapping_mul(31))
                    .collect(),
            )
        }),
        ("null", |_| Some(b"null".to_vec())),
        ("zeros", |old| Some(vec![0; old.len()])),
        ("missing", |_| None),
    ];
    let cases: Vec<_> = all
        .iter()
        .flat_map(|file| damages.iter().map(move |damage| (file, damage)))
        .collect();
    let wrong = Mutex::new(BTreeMap::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some((file, (name, damage))) =
                    cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let case = format!("{} {name}", file.display());
                    let folder = bench
                        .folder
                        .join(format!("case-{}", platform::paths::unique()));
                    copy(&origin, &folder.join("app"));
                    let _ = fs::remove_file(folder.join("app/data/data.sqlite-shm"));
                    let target = folder.join("app").join(file);
                    match damage(&fs::read(&target).unwrap()) {
                        Some(content) => fs::write(&target, content).unwrap(),
                        None => fs::remove_file(&target).unwrap(),
                    }
                    let fake = bench.fake.copy();
                    let done = catch_unwind(AssertUnwindSafe(|| {
                        let app = reopen(&folder, &fake);
                        app.go_on_with_exam().unwrap();
                        let mut wrong = look(&app, &bench.key);
                        wait(&app);
                        let labs = platform::labs::lab::all(&app.paths).unwrap();
                        for name in fake.names() {
                            if !labs.iter().any(|lab| name.starts_with(&lab.prefix())) {
                                wrong.push(format!("nobody has {name}"));
                            }
                        }
                        wrong
                    }));
                    let found = match done {
                        Ok(found) if found.is_empty() => None,
                        Ok(found) => Some(found),
                        Err(panic) => Some(vec![said(panic)]),
                    };
                    if let Some(found) = found {
                        wrong.lock().unwrap().insert(case, found);
                    }
                    let _ = fs::remove_dir_all(&folder);
                }
            });
        }
    });
    println!("{} cases", cases.len());
    let wrong = wrong.into_inner().unwrap();
    assert!(
        wrong.is_empty(),
        "{} of {}: {wrong:#?}",
        wrong.len(),
        cases.len()
    );
}

/// A lab with machines in this computer and something of the learner in their account.
struct Both {
    bench: Bench,
    cloud: Fake,
}

impl Both {
    const KIND: &str = "AWS::EC2::VPC";

    fn new(name: &str) -> Self {
        let bench = bench_with(name, "single-server", &ACCOUNT);
        let cloud = Fake::default();
        let mut space = Space::default();
        space.make(Self::KIND, "mine", &Value::Null);
        cloud.state().account = Some(space);
        let mut both = Both { bench, cloud };
        both.reopen();
        both
    }

    fn reopen(&mut self) {
        let all: Vec<Arc<dyn Provider>> = vec![
            Arc::new(self.bench.fake.clone()),
            Arc::new(self.cloud.clone()),
        ];
        let app = reopen_with(&self.bench.folder, Environments::new(all), &self.bench.desk);
        self.bench.app = app;
    }

    /// Makes the lab, and something in the account. Returns the folder of the lab.
    fn begin(&self) -> PathBuf {
        let (app, id) = (&self.bench.app, "create-group");
        app.open_exercise(&self.bench.key, id, "es", None, true)
            .unwrap();
        let view = self.bench.exercise(id);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        let mut state = self.cloud.state();
        let space = state.account.as_mut().unwrap();
        space.make(Self::KIND, "near", &Value::Null);
        app.paths.labs.join(view["lab"]["id"].as_str().unwrap())
    }

    /// The names of everything that there is, with the keys of the labs.
    fn left(&self) -> Vec<String> {
        wait(&self.bench.app);
        let mut left = self.bench.fake.names();
        let state = self.cloud.state();
        let space = state.account.as_ref().unwrap();
        left.extend(space.resources.iter().map(|(name, _)| name.clone()));
        left.extend(space.keys.keys().cloned());
        left
    }
}

#[test]
fn a_lab_without_its_record_is_deleted_wherever_it_has_something() {
    let mut both = Both::new("damage-both");
    fs::remove_file(both.begin().join("lab.json")).unwrap();
    // Until the account answers, nothing of it is forgotten.
    both.cloud.state().is_unreachable = true;
    both.reopen();
    assert!(both.left().contains(&"near".to_string()));
    both.cloud.state().is_unreachable = false;
    both.reopen();
    assert_eq!(both.left(), ["mine"]);
    both.bench.assert_nothing_left();
    // The same with one that another version has written.
    let folder = both.begin();
    let mut record: Value =
        serde_json::from_slice(&fs::read(folder.join("lab.json")).unwrap()).unwrap();
    record["format"] = json!(1000);
    fs::write(folder.join("lab.json"), record.to_string()).unwrap();
    let id = folder.file_name().unwrap().to_str().unwrap();
    both.bench.app.delete_lab(id).unwrap();
    assert_eq!(both.left(), ["mine"]);
    both.bench.assert_nothing_left();
}

#[test]
fn without_the_record_of_the_account_the_learner_is_told() {
    let mut both = Both::new("damage-space");
    let folder = both.begin();
    for name in ["lab.json", "space.json"] {
        fs::write(folder.join(name), "{").unwrap();
    }
    both.reopen();
    let labs = both.bench.labs();
    assert_eq!(labs[0]["problem"]["error"], "damaged-space");
    assert_eq!(labs[0]["complete"], false);
    let key = format!("{}key", common::prefix(labs[0]["id"].as_str().unwrap()));
    assert_eq!(both.left(), ["mine", "near", &key]);
    let is_open = both.cloud.state().account.as_ref().unwrap().keys[&key];
    assert!(!is_open);
    let app = &both.bench.app;
    app.forget_lab(labs[0]["id"].as_str().unwrap()).unwrap();
    assert_eq!(both.bench.labs(), Vec::<Value>::new());
}

#[test]
fn any_copy_of_the_data() {
    let bench = used("damage-copies");
    let app = &bench.app;
    let copy = backup::export(&app.store).unwrap();
    let id = exam::open(&app.store).unwrap().unwrap().id;
    app.hand_in(id).unwrap();
    while exam::open(&app.store).unwrap().is_some() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for lab in bench.labs() {
        app.delete_lab(lab["id"].as_str().unwrap()).unwrap();
    }
    wait(app);
    // Every place of the copy, also inside the texts that are JSON.
    let values = [
        json!(null),
        json!(""),
        json!("x"),
        json!("{}"),
        json!("[]"),
        json!("null"),
        json!(-1),
        json!(0),
        json!(i64::MAX),
        json!(1e300),
        json!("ñ".repeat(9)),
    ];
    let mut cases = Vec::new();
    for (table, rows) in copy["tables"].as_object().unwrap() {
        for (row, cells) in rows.as_array().unwrap().iter().enumerate() {
            for (name, cell) in cells.as_object().unwrap() {
                for value in &values {
                    cases.push((
                        format!("{table}/{row}/{name}"),
                        format!("/tables/{table}/{row}/{name}"),
                        None,
                        value.clone(),
                    ));
                }
                if let Some(Value::Object(inside)) = cell
                    .as_str()
                    .and_then(|text| serde_json::from_str(text).ok())
                {
                    for part in inside.keys() {
                        for value in [
                            json!(null),
                            json!("x"),
                            json!(-1),
                            json!(i64::MAX),
                            json!([]),
                            json!({}),
                            json!([null]),
                            json!({"a": 1}),
                        ] {
                            cases.push((
                                format!("{table}/{row}/{name}.{part}"),
                                format!("/tables/{table}/{row}/{name}"),
                                Some(part.clone()),
                                value,
                            ));
                        }
                    }
                }
            }
        }
    }
    let wrong = Mutex::new(BTreeMap::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let refused = std::sync::atomic::AtomicUsize::new(0);
    let content = still(&bench);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let folder = bench
                    .folder
                    .join(format!("case-{}", platform::paths::unique()));
                common::copy(&content, &folder.join("app"));
                let mut app = Some(reopen(&folder, &Fake::default()));
                while let Some((case, place, part, value)) =
                    cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let mut copy = copy.clone();
                    let cell = copy.pointer_mut(place).unwrap();
                    match part {
                        None => *cell = value.clone(),
                        Some(part) => {
                            let mut inside: Value =
                                serde_json::from_str(cell.as_str().unwrap()).unwrap();
                            inside[part] = value.clone();
                            *cell = json!(inside.to_string());
                        }
                    }
                    let case = format!(
                        "{case} = {}",
                        value.to_string().chars().take(12).collect::<String>()
                    );
                    let own = app.take().unwrap();
                    let done = catch_unwind(AssertUnwindSafe(|| {
                        let mut wrong = Vec::new();
                        if let Some(open) = exam::open(&own.store).unwrap() {
                            exam::forget(&own.store, open.id).unwrap();
                        }
                        let copy = backup::from_outside(copy.to_string().as_bytes()).unwrap();
                        match own.import(&copy) {
                            Ok(()) => {}
                            Err(error) => {
                                refused.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if error.code.status() >= 500 {
                                    wrong.push(format!("import: {error}"));
                                }
                            }
                        }
                        wait(&own);
                        wrong.extend(look(&own, &bench.key));
                        own.close();
                        drop(own);
                        let own = reopen(&folder, &Fake::default());
                        own.go_on_with_exam().unwrap();
                        wrong.extend(look(&own, &bench.key));
                        wrong
                    }));
                    let found = match done {
                        Ok(found) if found.is_empty() => None,
                        Ok(found) => Some(found),
                        Err(panic) => Some(vec![format!("PANIC {}", said(panic))]),
                    };
                    let is_wrong = found.is_some();
                    if let Some(found) = found {
                        wrong.lock().unwrap().insert(case, found);
                    }
                    if is_wrong {
                        let _ = fs::remove_dir_all(&folder);
                        common::copy(&content, &folder.join("app"));
                    }
                    app = Some(reopen(&folder, &Fake::default()));
                }
            });
        }
    });
    println!("{} cases, {} refused", cases.len(), refused.into_inner());
    let wrong = wrong.into_inner().unwrap();
    let mut kinds = BTreeMap::<String, Vec<String>>::new();
    for (case, found) in &wrong {
        let key: String = found[0].chars().take(230).collect();
        kinds.entry(key).or_default().push(case.clone());
    }
    for (kind, cases) in &kinds {
        println!(
            "{} × {kind}\n     {}",
            cases.len(),
            cases
                .iter()
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ")
        );
    }
    assert!(wrong.is_empty(), "{} of {}", wrong.len(), cases.len());
}

#[test]
fn data_of_another_version_is_copied_before_it_changes() {
    let versions = [
        include_str!("../src/store/1.sql"),
        include_str!("../src/store/2.sql"),
        include_str!("../src/store/3.sql"),
    ];
    assert_eq!(versions.len(), VERSION);
    for old in 1..VERSION {
        let folder = common::workspace(&format!("damage-old-{old}"));
        let paths = Paths::create(&folder).unwrap();
        let connection = Connection::open(paths.data.join(DATA)).unwrap();
        for sql in &versions[..old] {
            connection.execute_batch(sql).unwrap();
        }
        connection
            .pragma_update(None, "user_version", old as i64)
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO settings VALUES ('started', '1'), ('theme', '\"light\"');
                 INSERT INTO catalogs (key, address, added_at) VALUES ('k', 'a', 1);
                 INSERT INTO certifications VALUES ('c', 'a', 'one', 'One', NULL, 1);
                 INSERT INTO lessons_read VALUES ('c', 'first', 5);",
            )
            .unwrap();
        drop(connection);
        let app = common::open(&folder);
        assert_eq!(app.settings().unwrap()["theme"], "light");
        let now = backup::export(&app.store).unwrap();
        assert_eq!(now["version"], VERSION);
        assert_eq!(now["tables"]["lessons_read"][0]["read_at"], 5);
        let dates = backup::list(&app.paths).unwrap();
        let before = backup::read(&app.paths, *dates.last().unwrap()).unwrap();
        assert_eq!(before["version"], old);
        assert_eq!(
            before["tables"]["lessons_read"],
            now["tables"]["lessons_read"]
        );
    }
}

#[test]
fn copies_from_the_future_do_not_stop_the_daily_ones() {
    let folder = common::workspace("damage-future");
    let app = common::open(&folder);
    let now = platform::paths::now();
    let year = 365 * 24 * 3600;
    app.save_copy();
    let place = |date: i64| app.paths.backups.join(format!("{date}.json"));
    let own = backup::list(&app.paths).unwrap();
    let content = fs::read_to_string(place(own[0])).unwrap();
    own.iter()
        .for_each(|date| fs::remove_file(place(*date)).unwrap());
    // The newest one is the last that was made.
    for (date, name) in [
        (now - 5 * 24 * 3600, "old"),
        (now + year, "first"),
        (now + 2 * year, "second"),
    ] {
        fs::write(
            place(date),
            content.replacen('{', &format!("{{\"name\": \"{name}\", "), 1),
        )
        .unwrap();
    }
    backup::save_changes(&app.store, &app.paths).unwrap();
    let dates = backup::list(&app.paths).unwrap();
    let names: Vec<_> = dates
        .iter()
        .map(|date| backup::read(&app.paths, *date).unwrap()["name"].clone())
        .collect();
    assert_eq!(json!(names), json!(["second", "first", "old"]));
    assert!(dates[0] - now < 60, "{dates:?} {now}");
}
