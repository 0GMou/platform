//! What the author of a certification has while writing it in a folder of the computer.

mod common;

use std::time::{Duration, Instant};

use common::machines::{Bench, SERVER, START, WRITTEN, bench, draft, follow};
use common::{bring, wait};
use platform::error::Code;
use platform::install;
use platform::paths::key;
use serde_json::{Value, json};

const EXERCISES: &str = "certifications/single-server/exercises";

fn attempt(bench: &Bench, id: &str) -> Value {
    let started = bench.app.try_exercise(&bench.key, id, "es", None);
    started.unwrap();
    let view = bench.exercise(id);
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    view["trial"].clone()
}

/// An antivirus looks at what has just been written, and it is installed again each time that it is saved.
#[test]
fn a_lab_is_not_made_again_because_a_file_cannot_be_read_now() {
    let bench = draft("trial-held", "lighthouse");
    bench.open("automate-beacon");
    let lab = bench.lab();
    bench.app.save_point(&lab, "Mine").unwrap();
    wait(&bench.app);
    let (paths, key) = (&bench.app.paths, &bench.key);
    let installed = install::read(paths, key).unwrap().current;
    let taken = common::take(&install::folder(paths, key, &installed).join("files/panel.service"));
    bench.ask("publish-panel", None);
    let view = bench.exercise("publish-panel");
    assert_eq!(view["problem"]["error"], "files", "{view}");
    drop(taken);
    let has_point = || {
        let points = bench.app.lab(&lab).unwrap().points;
        points
            .iter()
            .any(|point| point.title.as_deref() == Some("Mine"))
    };
    assert!(has_point());
    bench.open("publish-panel");
    assert!(bench.lab() == lab && has_point());
}

#[test]
fn an_exercise_is_tried_before_and_after_its_solution() {
    let bench = draft("trial", "single-server");
    let trial = attempt(&bench, "create-user");
    assert_eq!(trial["state"], "passed", "{trial}");
    let objectives = trial["objectives"].as_array().unwrap();
    assert_eq!(objectives[0]["before"], false);
    assert_eq!(objectives[0]["result"]["achieved"], true);
    // Only a person uses programs.
    assert_eq!(objectives[2]["supported"], false);
    // Nothing of it counts as done.
    let view = bench.exercise("create-user");
    assert!(view["attempt"].is_null());
    assert_eq!(view["lab"]["done"], json!(["Crear un grupo"]));
    assert_eq!(bench.state("create-user"), "new");
    assert!(bench.fake.state().machine("").inside.users.is_empty());

    let file = format!("{EXERCISES}/create-user.toml");
    let right = "run = \"useradd -m -u {{var.number}}";
    bench
        .catalog
        .change(&file, right, "run = \"useradd -m -u 1");
    follow(&bench);
    let lab = bench.lab();
    assert!(bench.exercise("create-user")["trial"].is_null());
    let trial = attempt(&bench, "create-user");
    assert_eq!(trial["state"], "failed");
    let result = &trial["objectives"][0]["result"];
    assert_eq!(result["reasons"][0]["property"], "uid", "{result}");
    // The machines are the same, because nothing that they already had has changed.
    assert_eq!(bench.lab(), lab);

    bench
        .catalog
        .change(SERVER, "minimum = 512", "minimum = 600");
    follow(&bench);
    attempt(&bench, "create-user");
    assert_ne!(bench.lab(), lab);
}

#[test]
fn what_is_found_out_is_tried_with_its_answer() {
    let bench = draft("trial-written", "single-server");
    let (file, from, to) = WRITTEN;
    bench.catalog.change(file, from, to);
    follow(&bench);
    let trial = attempt(&bench, "create-user");
    assert_eq!(trial["state"], "passed", "{trial}");
    let member = &trial["objectives"][1];
    assert_eq!(
        (&member["asks"], &member["before"]),
        (&json!(true), &json!(false))
    );

    // One that is only answered needs no steps that solve it.
    let checks = "checks = [{ kind = \"group\"";
    let file = format!("{EXERCISES}/create-group.toml");
    let whole = std::fs::read_to_string(bench.catalog.folder.join(&file)).unwrap();
    let end = whole.find("[[objectives]]").unwrap();
    assert!(whole[end..].contains(checks), "{whole}");
    let answered =
        "[[objectives]]\nid = \"team\"\ntitle = \"Name\"\naccepted = [\"{{var.team}}\"]\n";
    bench.catalog.change(&file, &whole[end..], answered);
    follow(&bench);
    let trial = attempt(&bench, "create-group");
    assert_eq!(trial["state"], "passed", "{trial}");
}

#[test]
fn one_about_the_start_is_tried_too() {
    let bench = draft("trial-start", START);
    for id in ["recover-root", "repair-mounts"] {
        let trial = attempt(&bench, id);
        assert_eq!(trial["state"], "passed", "{trial}");
        assert!(!bench.fake.state().machine("").inside.is_closed);
    }
}

#[test]
fn what_is_saved_is_seen_at_once() {
    let bench = draft("follow", "single-server");
    let title = || bench.app.certification(&bench.key, "es").unwrap()["title"].clone();
    let problems =
        || bench.app.certification(&bench.key, "es").unwrap()["draft"]["problems"].clone();
    let file = "certifications/single-server/certification.toml";
    let old = title();
    let line = format!("title = {old}");
    bench.catalog.change(file, &line, "title = \"Another\"");
    follow(&bench);
    assert_eq!(title(), "Another");
    // The same version, so there is nothing to go back to.
    let installed = platform::install::read(&bench.app.paths, &bench.key).unwrap();
    assert!(installed.previous.is_none());

    // With an error, the last one that was right stays.
    bench
        .catalog
        .change(file, "title = \"Another\"", "titel = \"Wrong\"");
    follow(&bench);
    assert_eq!(title(), "Another");
    let found = problems();
    assert_eq!(found[0]["is-error"], true, "{found}");
    assert_eq!(found[0]["file"], file);
    bench.catalog.change(file, "titel = \"Wrong\"", &line);
    follow(&bench);
    assert_eq!(title(), old);
    let found = problems();
    let errors = found.as_array().unwrap().iter();
    assert_eq!(errors.filter(|one| one["is-error"] == true).count(), 0);
    // The warnings of other certifications are told in theirs.
    let mut files = found.as_array().unwrap().iter().map(|one| &one["file"]);
    let own = "certifications/single-server/";
    assert!(
        files.all(|file| file.as_str().unwrap().starts_with(own)),
        "{found}"
    );
}

#[test]
fn an_open_exam_only_makes_its_own_certification_wait() {
    let bench = draft("follow-exam", "single-server");
    let app = &bench.app;
    let later = "small-network";
    let other = key(&[bench.catalog.folder.to_str().unwrap(), later]);
    bring(app, &other);
    let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait(app);
    for name in ["single-server", later] {
        let file = format!("certifications/{name}/certification.toml");
        bench.catalog.change(&file, "title = \"", "title = \"New ");
    }
    let is_new = |key: &str| {
        let installed = platform::install::read(&app.paths, key);
        installed.unwrap().title.starts_with("New ")
    };
    let until = |key: &str| {
        let start = Instant::now();
        while !is_new(key) {
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "{key} is not read"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let _page = app.events.listen();
    app.watch_folders();
    until(&other);
    assert!(!is_new(&bench.key));
    // What waits does not make everything be read again.
    wait(app);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        assert!(!app.is_busy());
        std::thread::sleep(Duration::from_millis(20));
    }

    app.discard_exam(id).unwrap();
    until(&bench.key);
}

#[test]
fn all_the_exercises_of_a_folder_are_tried() {
    let bench = draft("try-all", "single-server");
    let run = |wanted: &str| {
        let mut said = Vec::new();
        let folder = &bench.catalog.folder;
        let result = bench
            .app
            .try_all(folder, Some(wanted), |line| said.push(line.to_string()));
        (result, said)
    };
    let (result, said) = run("single-server/create-user");
    assert!(result.unwrap(), "{said:?}");
    assert_eq!(
        said,
        ["passed    single-server/create-user", "1 tried, 0 failed"]
    );
    bench.assert_nothing_left();
    let (result, _) = run("single-server/none");
    assert_eq!(result.unwrap_err().code, Code::NotFound);
    // What cannot be tried here is not a mistake of the author.
    let (result, said) = run("network-devices");
    assert!(result.unwrap(), "{said:?}");
    assert!(
        said[0].starts_with("skipped   network-devices/"),
        "{said:?}"
    );
    assert_eq!(said.last().unwrap(), "0 tried, 0 failed");

    let file = format!("{EXERCISES}/create-group.toml");
    let right = "run = \"groupadd {{var.team}}\"";
    bench.catalog.change(&file, right, "run = \"true\"");
    let (result, said) = run("single-server/create-group");
    assert!(!result.unwrap());
    assert_eq!(said[0], "failed    single-server/create-group");
    assert!(said[1].starts_with("     not achieved by its solution"));
}

#[test]
fn an_exercise_is_tried_after_each_one_that_can_go_before_it() {
    let bench = draft("try-ways", "night-shift");
    bench.place_image_of(&bench.key, "debian");
    let run = || {
        let mut said = Vec::new();
        let folder = &bench.catalog.folder;
        let result = bench
            .app
            .try_all(folder, Some("night-shift/forbid"), |line| {
                said.push(line.to_string())
            });
        (result.unwrap(), said)
    };
    let (is_right, said) = run();
    assert!(is_right, "{said:?}");
    let expected = [
        "passed    night-shift/forbid",
        "passed    night-shift/forbid, after allow-by-group",
        "1 tried, 0 failed",
    ];
    assert_eq!(said, expected);

    // It forgets one of the ways in which the permission can have been given.
    let file = "certifications/night-shift/exercises/forbid.toml";
    bench.catalog.change(file, "gpasswd -d", "true");
    let (is_right, said) = run();
    assert!(!is_right);
    assert_eq!(said[0], "passed    night-shift/forbid");
    assert_eq!(
        said[1],
        "failed    night-shift/forbid, after allow-by-group"
    );
    assert_eq!(said.last().unwrap(), "1 tried, 1 failed");
}

/// Its three scenarios have one machine each, of 8 GiB.
#[test]
fn all_of_a_certification_fit_where_only_one_lab_does() {
    let bench = draft("try-in-little", "night-shift");
    bench.place_image_of(&bench.key, "debian");
    bench.fake.state().disk_mib = Some(12 * 1024);
    let mut said = Vec::new();
    let say = |line: &str| said.push(line.to_string());
    let result = bench
        .app
        .try_all(&bench.catalog.folder, Some("night-shift"), say);
    result.unwrap();
    assert!(said.iter().any(|line| line.contains("night-shift/")));
    let refused = said.iter().find(|line| line.contains("not-enough"));
    assert_eq!(refused, None);
    bench.assert_nothing_left();
}

#[test]
fn only_those_of_a_folder_are_tried() {
    let bench = bench("trial-web");
    let tried = bench
        .app
        .try_exercise(&bench.key, "create-user", "es", None);
    assert_eq!(tried.unwrap_err().code, Code::InvalidRequest);
    wait(&bench.app);
    let view = bench.app.certification(&bench.key, "es").unwrap();
    assert!(view["draft"].is_null());
}
