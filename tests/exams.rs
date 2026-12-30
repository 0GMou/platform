//! Mock exams from beginning to end, with machines and a desktop that only exist in memory.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::machines::{APPLIED, Bench, SERVER, START, WRITTEN, bench_with, reopen};
use common::{open_on, take, wait};
use platform::activity;
use platform::app::App;
use platform::engine::questions::right_answer;
use platform::error::Code;
use platform::exam::{self, Phase};
use platform::labs::environments::Environments;
use platform::labs::lab;
use platform::labs::provider::Power;
use platform::routes::{HEARTBEAT, Server};
use serde_json::{Value, json};
use web_server::{Body, Request};

const ACCOUNTS: &str = "certifications/single-server/exams/accounts.toml";
const NETWORK: &str = "certifications/small-network/exams/network.toml";
const PARTS: &str = "certifications/paper-exams/exams/parts.toml";
const PAUSABLE: (&str, &str, &str) = (
    ACCOUNTS,
    "duration-minutes = 20",
    "duration-minutes = 20\npausable = true",
);
const TASKS: &str =
    "\"copy-notice\", \"publish-notice\", \"name-server\", \"retire-notice\"]\ncount = 3";

/// An exam that is ready to begin.
struct Sitting {
    bench: Bench,
    exam: &'static str,
    id: i64,
}

fn sit(
    name: &str,
    certification: &str,
    exam: &'static str,
    changes: &[(&str, &str, &str)],
) -> Sitting {
    let bench = bench_with(name, certification, changes);
    let id = bench.app.open_exam(&bench.key, exam, "es", None).unwrap();
    let sitting = Sitting { bench, exam, id };
    wait(sitting.app());
    let before = sitting.app().exam(&sitting.bench.key, exam, "es").unwrap();
    assert!(before["problem"].is_null(), "{}", before["problem"]);
    let view = sitting.view();
    assert_eq!(
        (&view["phase"], &view["problem"]),
        (&json!("ready"), &Value::Null)
    );
    sitting
}

impl Sitting {
    fn app(&self) -> &std::sync::Arc<App> {
        &self.bench.app
    }

    fn view(&self) -> Value {
        wait(self.app());
        self.app().exam_attempt(self.id).unwrap()
    }

    fn begin(&self) -> Value {
        self.app().begin_exam(self.id, false, 0).unwrap();
        self.running()
    }

    fn visit(&self, position: usize) -> Value {
        self.app().visit_exam(self.id, position, false).unwrap();
        self.running()
    }

    fn running(&self) -> Value {
        let view = self.view();
        assert_eq!(
            (&view["phase"], &view["problem"]),
            (&json!("running"), &Value::Null)
        );
        view
    }

    fn answer(&self, position: usize, answer: &Value) {
        self.app().answer_exam(self.id, position, answer).unwrap();
    }

    fn finish(&self) -> Value {
        self.app().hand_in(self.id).unwrap();
        self.done()
    }

    fn done(&self) -> Value {
        wait_until(|| {
            let clock = exam::clock(&self.app().store, self.id).unwrap();
            clock.is_none() || self.view()["problem"].is_object()
        });
        let view = self.view();
        assert_eq!(view["phase"], "done", "{}", view["problem"]);
        view["result"].clone()
    }

    fn content(&self) -> Value {
        exam::read(&self.app().store, self.id).unwrap().content
    }

    /// Value of a variable of the only scenario.
    fn value(&self, name: &str) -> String {
        let scenarios = self.content()["values"].clone();
        let groups = scenarios.as_object().unwrap().values();
        let mut groups = groups.flat_map(|groups| groups.as_object().unwrap().values());
        let group = groups.find(|group| group[name].is_string()).unwrap();
        group[name].as_str().unwrap().to_string()
    }

    /// Moves the end of the time.
    fn leave_seconds(&self, seconds: i64) {
        exam::change(&self.app().store, self.id, |attempt| {
            attempt.state.deadline = Some(platform::paths::now() + seconds);
            Ok(())
        })
        .unwrap();
    }

    fn power(&self) -> BTreeSet<&'static str> {
        let state = self.bench.fake.state();
        let machines = state.machines.values();
        machines.map(|made| made.power.name()).collect()
    }
}

fn wait_until(mut is_ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_ready() {
        assert!(start.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_exam_of_exercises_is_done_from_beginning_to_end() {
    let sitting = sit("exam", "single-server", "accounts", &[]);
    let (bench, app) = (&sitting.bench, sitting.app());
    // Everything is ready, but the clock has not begun and the learner cannot enter.
    let ready = sitting.view();
    assert!(ready["items"].is_null() && ready["lab"].is_null() && ready["deadline"].is_null());
    assert_eq!(sitting.power(), ["saved"].into());
    let lab = bench.lab();
    assert!(app.labs().unwrap()["labs"][0]["machines"][0]["access"].is_null());
    for refused in [
        app.change_power(&lab, "on"),
        app.grade(&lab),
        app.delete_lab(&lab),
        app.save_point(&lab, "mine"),
        app.remove(&bench.key),
        app.open_exercise(&bench.key, "create-user", "es", None, false),
        app.open_exam(&bench.key, "accounts", "es", None).map(drop),
    ] {
        assert_eq!(refused.unwrap_err().code, Code::ExamOpen);
    }
    assert!(app.exercise(&bench.key, "create-user", "es").unwrap()["asks"].is_null());

    let view = sitting.begin();
    let left = view["deadline"].as_i64().unwrap() - platform::paths::now();
    assert!((20 * 60 - 5..=20 * 60).contains(&left), "{left}");
    assert_eq!(view["task"], "create-group");
    let machine = &view["lab"]["machines"][0];
    assert!(machine["access"].is_string() && machine["power"] == "on");
    // Nothing that helps, and nothing that says whether it counts.
    let text = view["item"].to_string();
    let team = sitting.value("team");
    assert!(text.contains(&team) && !text.contains("{{"), "{text}");
    for hidden in ["solution", "hints", "supported"] {
        assert!(view["item"][hidden].is_null(), "{hidden}: {text}");
    }
    let state = bench.fake.state();
    assert!(state.machines.values().all(|made| made.is_offline));
    drop(state);

    // Each exercise begins with what it needs, whatever was done in the others.
    bench.fake.learner("groupadd another");
    let view = sitting.visit(1);
    assert_eq!(view["task"], "create-user");
    let [number, user, folder] = ["number", "user", "folder"].map(|name| sitting.value(name));
    let useradd = format!("useradd -m -u {number} -G {team} {user}");
    bench.fake.learner(&useradd);
    // Coming back, it is as it was left.
    sitting.visit(0);
    let groups = |bench: &Bench| bench.fake.state().machine("").inside.groups.clone();
    assert!(!groups(bench).contains(&team));
    bench.fake.learner(&format!("groupadd {team}"));
    sitting.visit(1);
    let inside = bench.fake.state().machine("").inside.clone();
    assert!(inside.users.contains_key(&user) && inside.groups.contains(&team));
    sitting.visit(2);
    bench
        .fake
        .learner(&format!("install -d -o {user} -g {team} -m 777 {folder}"));

    let result = sitting.finish();
    let item = |position: usize| &result["items"][position];
    let points = |position: usize| {
        (
            item(position)["points"].as_f64(),
            item(position)["maximum"].as_f64(),
        )
    };
    assert_eq!(points(0), (Some(1.0), Some(1.0)));
    assert_eq!(points(1), (Some(4.0), Some(4.0)), "{}", item(1));
    assert_eq!(points(2), (Some(0.0), Some(1.0)));
    let reason = &item(2)["objectives"][0]["result"]["reasons"][0];
    assert_eq!(reason["property"], "output-equals");
    assert!(item(2)["solution"].is_string());
    let score = result["score"].as_f64().unwrap();
    assert!((score - 500.0 / 6.0).abs() < 0.01, "{score}");
    assert_eq!(result["passed"], true);

    // Its lab is not needed anymore, and the exam does not count as practice.
    bench.assert_nothing_left();
    assert_eq!(bench.state("create-user"), "new");
    let done = activity::list(&app.store).unwrap();
    assert!(done.iter().all(|task| task["state"] == "done"), "{done:?}");
    let history = exam::history(&app.store, &bench.key).unwrap();
    assert_eq!(history[0]["passed"], true);
    assert!(app.answer_exam(sitting.id, 0, &json!("late")).is_err());
}

#[test]
fn an_exam_can_ask_for_what_is_found_out() {
    for (name, answer, points) in [("exam-found", "the", 4.0), ("exam-lost", "not the", 3.0)] {
        let sitting = sit(name, "single-server", "accounts", &[WRITTEN]);
        let app = sitting.app();
        sitting.begin();
        let view = sitting.visit(1);
        let asks = |position: usize| view["items"][position]["asks"].clone();
        assert_eq!((asks(0), asks(1)), (json!(false), json!(true)));
        let [number, user, team] = ["number", "user", "team"].map(|name| sitting.value(name));
        assert!(!view.to_string().contains(&format!("the {team}")));
        sitting
            .bench
            .fake
            .learner(&format!("useradd -m -u {number} -G {team} {user}"));
        for wrong in [json!({ "tool": "x" }), json!("x")] {
            assert!(app.answer_exam(sitting.id, 1, &wrong).is_err());
        }
        assert!(
            app.answer_exam(sitting.id, 0, &json!({ "group": "x" }))
                .is_err()
        );
        sitting.answer(1, &json!({ "member": "first" }));
        sitting.answer(1, &json!({ "member": "" }));
        assert_eq!(sitting.running()["items"][1]["answered"], false);
        let given = json!({ "member": format!("{answer} {team}") });
        sitting.answer(1, &given);
        // It says nothing about it, and it is still there when coming back.
        sitting.visit(0);
        let view = sitting.visit(1);
        assert_eq!(view["item"]["given"], given);
        assert_eq!(view["items"][1]["answered"], true);
        assert!(view["item"]["objectives"][1]["accepted"].is_null());

        let result = sitting.finish();
        let item = &result["items"][1];
        assert_eq!((&item["points"], &item["given"]), (&json!(points), &given));
        // At the end there is nothing to hide.
        let accepted = &item["objectives"][1]["accepted"];
        assert_eq!(accepted[1], format!("the {team}"));
    }
}

#[test]
fn an_exam_can_be_about_machines_that_do_not_start() {
    let sitting = sit("exam-console", START, "start", &[]);
    let fake = &sitting.bench.fake;
    let app = sitting.app();
    sitting.begin();
    // They come in any order.
    let mut positions = [0, 1];
    if sitting.visit(0)["task"] == "repair-mounts" {
        positions.reverse();
    }
    let [root, mounts] = positions;

    // One is left as it was, in a start that does not end.
    assert_eq!(sitting.visit(mounts)["task"], "repair-mounts");
    assert!(fake.state().machine("").is_mute);
    app.press_power(&sitting.bench.lab(), "server").unwrap();
    sitting.running();
    let view = sitting.visit(root);
    let machine = &view["lab"]["machines"][0];
    assert!(machine["console"].is_string() && machine["access"].is_null());
    assert_eq!(machine["power"], "on");
    fake.at_console(&format!("echo 'root:{}' | chpasswd", sitting.value("key")));

    let result = sitting.finish();
    let points = |position: usize| result["items"][position]["points"].as_f64();
    assert_eq!(points(root), Some(2.0), "{result}");
    assert_eq!(points(mounts), Some(0.0), "{result}");
    sitting.bench.assert_nothing_left();
}

#[test]
fn the_sections_that_ended_while_the_computer_slept_are_left_behind() {
    let sections = "exercises = [\"create-group\"]\nduration-minutes = 5\nbreak-minutes = 2\n\n\
                    [[sections]]\nid = \"middle\"\ntitle = \"Middle\"\nduration-minutes = 5\n\
                    exercises = [\"create-user\"]\n\n\
                    [[sections]]\nid = \"last\"\ntitle = \"Last\"\nexercises = [\"share-folder\"]";
    let changes = [
        (
            ACCOUNTS,
            "feedback = \"full\"",
            "feedback = \"full\"\nnavigation = \"by-section\"",
        ),
        (
            ACCOUNTS,
            "exercises = [\"create-group\", \"create-user\", \"share-folder\"]",
            sections,
        ),
    ];
    let sitting = sit("exam-asleep", "single-server", "accounts", &changes);
    let (app, id) = (sitting.app(), sitting.id);
    sitting.begin();
    // The rest, the second section and a minute of the last one went by.
    sitting.leave_seconds(-(2 + 5 + 1) * 60);
    let state = || exam::read(&app.store, id).unwrap().state;
    wait_until(|| state().place == 2);
    let view = sitting.running();
    assert_eq!(view["task"], "share-folder");
    let left = view["deadline"].as_i64().unwrap() - platform::paths::now();
    assert!((8 * 60 + 30..=9 * 60).contains(&left), "{left}");
    // Now all of it.
    sitting.leave_seconds(-3600);
    wait_until(|| state().phase == Phase::Done);
    wait_until(|| !app.has_exam_running());
}

#[test]
fn each_section_has_its_time_and_its_rest() {
    let sections = "exercises = [\"create-group\"]\nduration-minutes = 5\nbreak-minutes = 2\n\
                    allowed-material = []\n\n\
                    [[sections]]\nid = \"last\"\ntitle = \"Last\"\n\
                    exercises = [\"create-user\", \"share-folder\"]\nshuffle = false\nminimum = 90\nbreak-minutes = 3";
    let changes = [
        (
            ACCOUNTS,
            "feedback = \"full\"",
            "feedback = \"full\"\nnavigation = \"by-section\"",
        ),
        (
            ACCOUNTS,
            "exercises = [\"create-group\", \"create-user\", \"share-folder\"]",
            sections,
        ),
    ];
    let sitting = sit("exam-sections", "single-server", "accounts", &changes);
    let (app, id) = (sitting.app(), sitting.id);
    let before = app.exam(&sitting.bench.key, "accounts", "es").unwrap();
    let rests = before["sections"].as_array().unwrap().iter();
    let rests: Vec<_> = rests
        .map(|section| section["break-minutes"].clone())
        .collect();
    // There is none after the last one.
    assert_eq!(rests, [json!(2), Value::Null]);
    let left = |view: &Value, name: &str| view[name].as_i64().unwrap() - platform::paths::now();
    // Everything lasts a half more.
    app.begin_exam(id, false, 50).unwrap();
    let view = sitting.running();
    let time = left(&view, "deadline");
    assert!((7 * 60..=7 * 60 + 30).contains(&time), "{time}");
    assert_eq!(view["section"]["timed"], true);
    assert_eq!(view["rules"]["allowed-material"], json!([]));
    // What comes later is not known, and only its beginning can be reached.
    assert!(view["items"][1]["title"].is_null());
    let can_go = |view: &Value| {
        let items = view["items"].as_array().unwrap().iter();
        items.map(|item| item["open"] == true).collect::<Vec<_>>()
    };
    assert_eq!(can_go(&view), [true, true, false]);
    assert!(app.visit_exam(id, 2, false).is_err());
    app.mark_exam(id, 0, true).unwrap();
    assert_eq!(sitting.view()["items"][0]["marked"], true);
    let team = sitting.value("team");
    let fake = &sitting.bench.fake;
    fake.learner(&format!("groupadd {team}"));

    // Its time ends, so the rest begins without anyone asking for it.
    sitting.leave_seconds(1);
    wait_until(|| sitting.view()["phase"] == "resting");
    // Its machines are saved a moment later.
    wait_until(|| sitting.power() == ["saved"].into());
    let view = sitting.view();
    assert!(view["item"].is_null() && view["lab"].is_null() && view["deadline"].is_null());
    assert_eq!(view["next"], "Last");
    assert!((170..=180).contains(&left(&view, "rested")));
    assert!(app.visit_exam(id, 1, false).is_err() && app.pause_exam(id).is_err());

    // What was left of the first section is lost, but not what was left of the exam.
    sitting.bench.fake.state().silent = true;
    app.end_rest(id).unwrap();
    assert_eq!(app.exam_attempt(id).unwrap()["held"], true);
    sitting.bench.fake.state().silent = false;
    let view = sitting.running();
    assert_eq!(view["task"], "create-user");
    let time = left(&view, "deadline");
    assert!((22 * 60..=22 * 60 + 30).contains(&time), "{time}");
    assert_eq!(view["rules"]["allowed-material"][0]["id"], "help");
    assert_eq!(can_go(&view), [false, true, true]);
    assert!(app.visit_exam(id, 0, false).is_err());
    sitting.visit(2);
    let result = sitting.finish();
    assert_eq!(result["items"][0]["points"], 1.0);
    assert_eq!(result["sections"][0]["minimum"], 0.9);
    assert_eq!(result["passed"], false);
    sitting.bench.assert_nothing_left();
}

#[test]
fn the_exercises_of_an_exam_can_share_their_machines() {
    let changes = [(
        ACCOUNTS,
        "feedback = \"full\"",
        "feedback = \"full\"\nshared-machines = true\nreboot = true\npausable = true",
    )];
    let sitting = sit("exam-shared", "single-server", "accounts", &changes);
    let (bench, app) = (&sitting.bench, sitting.app());
    let view = sitting.begin();
    assert_eq!(view["task"], "create-group");
    assert_eq!(view["rules"]["shared-machines"], true);
    let [team, number, user, folder] =
        ["team", "number", "user", "folder"].map(|name| sitting.value(name));
    let has_team = || {
        let mut state = bench.fake.state();
        state.machine("").inside.groups.contains(&team)
    };
    // Nothing of what the exam asks for is already done.
    assert!(!has_team());
    bench.fake.learner(&format!("groupadd {team}"));
    // The next one goes on in the same machines, and going back takes all of them back.
    assert_eq!(sitting.visit(1)["task"], "create-user");
    assert!(has_team());
    app.restart_task(sitting.id).unwrap();
    assert_eq!(sitting.running()["task"], "create-user");
    assert!(!has_team());

    bench.fake.learner(&format!("groupadd {team}"));
    app.pause_exam(sitting.id).unwrap();
    assert_eq!(sitting.view()["phase"], "paused");
    app.resume_exam(sitting.id).unwrap();
    assert_eq!(sitting.running()["task"], "create-user");
    let useradd = format!("useradd -m -u {number} -G {team} {user}");
    bench.fake.learner(&useradd);
    // What was done without opening its exercise counts too.
    let install = format!("install -d -o {user} -g {team} -m 770 {folder}");
    bench.fake.learner(&install);
    let result = sitting.finish();
    for item in result["items"].as_array().unwrap() {
        assert_eq!(item["points"], item["maximum"], "{item}");
    }
    assert_eq!(result["score"].as_f64(), Some(100.0));
    bench.assert_nothing_left();
}

#[test]
fn an_exam_can_be_repeated_with_the_same_values() {
    let sitting = sit("exam-again", "single-server", "accounts", &[]);
    let app = sitting.app();
    sitting.begin();
    let result = sitting.finish();
    // What was not even opened is worth nothing, but it still counts.
    assert_eq!(
        (&result["score"], &result["passed"]),
        (&json!(0.0), &json!(false))
    );
    assert_eq!(result["items"][2]["blank"], true);
    let asked = |sitting: &Sitting| {
        let mut content = sitting.content();
        content.as_object_mut().unwrap().remove("code").unwrap();
        content
    };
    let before = asked(&sitting);

    let id = app.open_exam(&sitting.bench.key, sitting.exam, "es", Some(sitting.id));
    let again = Sitting {
        id: id.unwrap(),
        ..sitting
    };
    assert_eq!(again.view()["phase"], "ready");
    assert_eq!(asked(&again), before);
    again.app().discard_exam(again.id).unwrap();
    again.bench.assert_nothing_left();
    assert!(exam::open(&again.app().store).unwrap().is_none());
}

#[test]
fn an_exam_of_questions_only_goes_forward() {
    let sitting = sit("exam-questions", "reading-room", "general", &[]);
    let app = sitting.app();
    let view = sitting.begin();
    assert_eq!(view["total"], 6);
    assert!(view["items"][1]["kind"].is_null());
    assert!(view["item"]["result"].is_null());
    let content = sitting.content();
    for position in 0..6 {
        let question = &content["items"][position]["question"];
        if position > 0 {
            sitting.visit(position);
        }
        let right = right_answer(question);
        let answer = match question["kind"] == "text" {
            true => &right[0],
            false => &right,
        };
        sitting.answer(position, answer);
        assert_eq!(&sitting.view()["item"]["given"], answer);
    }
    assert!(app.visit_exam(sitting.id, 0, false).is_err());
    assert!(app.answer_exam(sitting.id, 0, &json!("x")).is_err());
    let result = sitting.finish();
    let score = result["score"].as_f64().unwrap();
    assert_eq!(score, 1000.0);
    // It is already in a copy.
    common::assert_copied(app);
    // Only the blocks, as the exam says.
    assert!(result["blocks"].as_array().unwrap().len() > 1);
    assert!(result["items"].is_null());
}

#[test]
fn the_time_ends_even_if_nobody_hands_it_in() {
    let sitting = sit("exam-time", "single-server", "accounts", &[]);
    sitting.begin();
    assert!(sitting.app().has_exam_running());
    let team = sitting.value("team");
    sitting.bench.fake.learner(&format!("groupadd {team}"));
    sitting.leave_seconds(0);
    let result = sitting.done();
    assert_eq!(result["items"][0]["points"], 1.0);
    wait_until(|| !sitting.app().has_exam_running());
    sitting.bench.assert_nothing_left();
}

#[test]
fn an_exam_as_the_real_one_cuts_restarts_and_says_little() {
    let tasks = (NETWORK, TASKS, "\"copy-notice\", \"publish-notice\"]");
    let floating = (
        NETWORK,
        "reboot = true",
        "reboot = true\ntimer = \"floating\"",
    );
    let sitting = sit(
        "exam-network",
        "small-network",
        "network",
        &[tasks, floating],
    );
    let (bench, app) = (&sitting.bench, sitting.app());
    let view = app.exam(&bench.key, "network", "es").unwrap();
    assert_eq!(
        (&view["records"], &view["own"]),
        (&json!(true), &json!(true))
    );

    // Refusing leaves the exam ready, to begin without that cut.
    bench.desk.refuses.store(true, Ordering::Relaxed);
    let refused = app.begin_exam(sitting.id, true, 0).unwrap_err();
    assert_eq!(refused.code, Code::NoCut);
    bench.desk.refuses.store(false, Ordering::Relaxed);
    app.begin_exam(sitting.id, true, 0).unwrap();
    let view = sitting.running();
    assert!(bench.desk.is_cut.load(Ordering::Relaxed));
    assert_eq!(view["rules"]["internet"], "computer-offline");
    assert_eq!(
        view["cut"],
        json!({ "possible": true, "accepted": true, "on": true })
    );
    let read = |desk: &common::machines::Desk| desk.clock.lock().unwrap().as_ref().unwrap()();
    assert!(read(&bench.desk).is_some_and(|left| left > 44 * 60));
    // If the helper is closed, it can be cut again.
    bench.desk.is_cut.store(false, Ordering::Relaxed);
    assert_eq!(sitting.view()["cut"]["on"], false);
    // And two pages that ask for it at once only make one question.
    let asked = bench.desk.asked.load(Ordering::Relaxed);
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| app.cut_again(sitting.id).unwrap());
        }
    });
    assert_eq!(bench.desk.asked.load(Ordering::Relaxed), asked + 1);
    assert_eq!(sitting.view()["cut"]["on"], true);

    // Going back to the start has a limit.
    bench
        .fake
        .learner_in("-web", "echo 'wrong' > /srv/web/notice.txt");
    for _ in 0..2 {
        app.restart_task(sitting.id).unwrap();
        assert!(sitting.running()["restores"].as_u64().unwrap() > 0);
    }
    let files = bench.fake.state().machine("-web").inside.files.clone();
    assert!(!files.contains_key("/srv/web/notice.txt"));
    let refusal = app.restart_task(sitting.id).unwrap_err();
    assert_eq!(refusal.code, Code::InvalidRequest);

    let code = sitting.value("code");
    let copy = format!("echo 'Notice {code}' > /srv/web/notice.txt");
    bench.fake.learner_in("-web", &copy);
    for machine in ["-web", "-client"] {
        bench.fake.learner_in(machine, "tmux");
    }
    sitting.visit(1);
    bench
        .fake
        .learner_in("-web", "systemctl enable --now web.service");
    let result = sitting.finish();
    assert!(!bench.desk.is_cut.load(Ordering::Relaxed));
    assert_eq!(read(&bench.desk), None);
    // Nothing about the score, but the written work and what was not allowed are known.
    for hidden in ["score", "passed", "blocks", "items"] {
        assert!(result[hidden].is_null(), "{hidden}");
    }
    assert_eq!(
        result["breaches"][0]["machines"].as_array().unwrap().len(),
        2
    );
    let until = result["works"][0]["until"].as_i64().unwrap();
    assert!(until > platform::paths::now() + 14 * 60);
    let score = exam::read(&app.store, sitting.id).unwrap().state.score;
    assert!(score["score"].as_f64().unwrap() > 60.0, "{score}");
    let history = exam::history(&app.store, &bench.key).unwrap();
    assert!(history[0]["points"].is_null() && history[0]["passed"].is_null());
    // To write the score so that it is never seen as the mark without reaching it.
    assert_eq!(history[0]["mark"], 66);
    // Nor does the record, which the learner can read.
    let done = activity::list(&app.store).unwrap();
    let graded = done.iter().find(|task| task["kind"] == "exam-grade");
    let log = graded.unwrap()["log"].as_str().unwrap();
    assert!(!log.contains(" / "), "{log}");
    exam::review(&app.store, sitting.id, &json!([[0]])).unwrap();
    assert_eq!(sitting.view()["result"]["works"][0]["checked"], json!([0]));
    bench.assert_nothing_left();
}

#[test]
fn the_time_of_a_written_work_begins_when_it_can_be_seen() {
    let tasks = (NETWORK, TASKS, "\"copy-notice\"]");
    let sitting = sit("exam-work", "small-network", "network", &[tasks]);
    // Without accepting the cut, the conditions do not say that there is one.
    assert_eq!(sitting.view()["rules"]["internet"], "computer-offline");
    assert_eq!(sitting.begin()["rules"]["internet"], "lab-offline");
    let bench = &sitting.bench;
    sitting.app().stop_labs().unwrap();
    wait_until(|| !sitting.app().has_exam_running());
    // It was handed in twenty minutes ago, and the application was closed while it was graded.
    exam::change(&sitting.app().store, sitting.id, |attempt| {
        assert!(attempt.hand_in());
        attempt.state.handed = Some(platform::paths::now() - 20 * 60);
        Ok(())
    })
    .unwrap();
    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    app.go_on_with_exam().unwrap();
    wait_until(|| exam::clock(&app.store, sitting.id).unwrap().is_none());
    let result = app.exam_attempt(sitting.id).unwrap()["result"].clone();
    let left = result["works"][0]["until"].as_i64().unwrap() - platform::paths::now();
    assert!((14 * 60..=15 * 60).contains(&left), "{left}");
}

#[test]
fn a_machine_that_does_not_start_again_is_a_result() {
    let tasks = (NETWORK, TASKS, "\"copy-notice\"]");
    let sitting = sit("exam-broken", "small-network", "network", &[tasks]);
    sitting.begin();
    sitting.bench.fake.state().machine("-web").hangs = 9;
    sitting.finish();
    let attempt = exam::read(&sitting.app().store, sitting.id).unwrap();
    let reason = &attempt.state.results[&0].result["objectives"][0]["reasons"][0];
    assert_eq!(reason["property"], "reboot");
    assert_eq!(attempt.state.phase, Phase::Done);
}

#[test]
fn an_exam_also_checks_in_clean_machines() {
    let watch = "certifications/lighthouse/exams/watch.toml";
    let theory = "[[sections]]
id = \"theory\"
title = \"Before going up\"
questions = [\"lamp\", \"storm\"]
quotas = { lamp = 3 }
minimum = 50
duration-minutes = 15
break-minutes = 5
allowed-material = []

";
    let translated = "certifications/lighthouse/translations/es/exams/watch.toml";
    let file = "certifications/lighthouse/exercises/automate-beacon.toml";
    let panel = "certifications/lighthouse/exercises/publish-panel.toml";
    for (name, shared) in [("exam-clean", false), ("exam-clean-shared", true)] {
        let kind = format!("shared-machines = {shared}\nnavigation = \"free\"");
        let changes = [
            (translated, "theory.title = \"Antes de subir\"\n", ""),
            (watch, theory, ""),
            (watch, "navigation = \"by-section\"", &kind),
            (
                watch,
                "\"automate-beacon\"",
                "\"automate-beacon\", \"publish-panel\"",
            ),
            (file, APPLIED, "groupadd {{var.team}}"),
            (panel, ", retry-seconds = 20", ""),
        ];
        let sitting = sit(name, "lighthouse", "watch", &changes);
        let fake = &sitting.bench.fake;
        let content = sitting.content();
        let [clean, panel] = [0, 1].map(|index| {
            let items = content["items"].as_array().unwrap();
            let id = ["automate-beacon", "publish-panel"][index];
            items.iter().position(|item| item["id"] == id).unwrap()
        });
        sitting.begin();
        sitting.visit(clean);
        fake.learner_in("-beacon", "groupadd by-hand");
        sitting.visit(panel);
        fake.learner_in("-control", "systemctl enable --now panel.service");
        // If its server is not reached while applying, it is not something of the learner.
        fake.state().cut_at = Some(("groupadd".into(), 1));
        sitting.app().hand_in(sitting.id).unwrap();
        wait_until(|| sitting.view()["problem"].is_object());
        let view = sitting.view();
        assert_eq!(
            (&view["phase"], &view["problem"]["error"]),
            (&json!("grading"), &json!("unreachable"))
        );
        sitting.finish();
        let attempt = exam::read(&sitting.app().store, sitting.id).unwrap();
        let achieved = |position: usize, objective: usize| {
            attempt.state.results[&position].result["objectives"][objective]["achieved"].clone()
        };
        assert_eq!(achieved(clean, 0), true, "{name}");
        assert_eq!(achieved(clean, 1), false);
        // What is done in one machine is still there after checking another one clean.
        assert_eq!(achieved(panel, 0), true);
        sitting.bench.assert_nothing_left();
    }
}

#[test]
fn a_pause_stops_the_clock_and_the_machines() {
    let sitting = sit("exam-pause", "single-server", "accounts", &[PAUSABLE]);
    let app = sitting.app();
    sitting.begin();
    sitting.leave_seconds(600);
    app.pause_exam(sitting.id).unwrap();
    let view = sitting.view();
    assert!(view["phase"] == "paused" && view["item"].is_null() && view["lab"].is_null());
    assert!((570..=600).contains(&view["left"].as_i64().unwrap()));
    assert_eq!(sitting.power(), ["saved"].into());
    wait_until(|| !app.has_exam_running());
    app.resume_exam(sitting.id).unwrap();
    assert_eq!(sitting.running()["task"], "create-group");
    assert_eq!(sitting.power(), ["on"].into());

    // Closing the application is also a pause, if the exam allows it.
    app.stop_labs().unwrap();
    let bench = &sitting.bench;
    let again = reopen(&bench.folder, &bench.fake, &bench.desk);
    again.go_on_with_exam().unwrap();
    assert_eq!(again.exam_attempt(sitting.id).unwrap()["phase"], "paused");
}

/// Then nobody closes the application, nor has anyone to do it after it.
#[test]
fn an_exam_that_can_be_paused_does_not_go_on_with_the_computer_off() {
    // Without going off, as when signing out, its machines stay on, or frozen for an operation.
    for (name, power) in [("exam-off", Power::On), ("exam-frozen", Power::Moving)] {
        open_after_going_off(name, power);
    }
}

fn open_after_going_off(name: &str, power: Power) {
    let sitting = sit(name, "single-server", "accounts", &[PAUSABLE]);
    let (bench, app, id) = (&sitting.bench, sitting.app(), sitting.id);
    sitting.begin();
    app.close();
    wait_until(|| !app.has_exam_running());
    exam::change(&app.store, id, |attempt| {
        let state = &mut attempt.state;
        let anchor = state.anchor.as_mut().unwrap();
        anchor.run = "another".into();
        anchor.seen -= 10 * 3600;
        state.deadline = Some(anchor.seen + 600);
        Ok(())
    })
    .unwrap();
    bench.fake.state().machine("").power = power;

    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    app.go_on_with_exam().unwrap();
    let view = app.exam_attempt(id).unwrap();
    assert_eq!(
        (&view["phase"], &view["left"]),
        (&json!("paused"), &json!(600))
    );
    wait_until(|| sitting.power() == ["saved"].into());
    wait(&app);
    app.resume_exam(id).unwrap();
    wait(&app);
    let view = app.exam_attempt(id).unwrap();
    let left = view["deadline"].as_i64().unwrap() - platform::paths::now();
    assert_eq!(view["phase"], "running");
    assert!((595..=600).contains(&left), "{left}");
}

#[test]
fn a_task_that_is_being_got_ready_is_not_paused_halfway() {
    let sitting = sit("exam-pause-busy", "single-server", "accounts", &[PAUSABLE]);
    let (app, bench) = (sitting.app(), &sitting.bench);
    sitting.begin();
    let restoring = slow(bench, "restore_point");
    let turn = restoring.lock().unwrap();
    app.visit_exam(sitting.id, 1, false).unwrap();
    // The one before has been left, and nobody is in the next one yet.
    let labs = || lab::all(&app.paths).unwrap();
    wait_until(|| labs().iter().all(|lab| lab.current.is_none()));
    let asked = app.pause_exam(sitting.id);
    drop(turn);
    assert_eq!(asked.unwrap_err().code, Code::Busy);
    assert_eq!(sitting.running()["task"], "create-user");
}

#[test]
fn an_exam_goes_on_without_what_its_machines_had_in_their_memory() {
    let pausable = (
        ACCOUNTS,
        "duration-minutes = 20",
        "duration-minutes = 20\npausable = true",
    );
    let sitting = sit("exam-memory", "single-server", "accounts", &[pausable]);
    let (app, bench) = (sitting.app(), &sitting.bench);
    sitting.begin();
    bench.fake.state().loses_memory = true;
    app.pause_exam(sitting.id).unwrap();
    wait(app);
    assert_eq!(sitting.power(), ["saved"].into());
    wait_until(|| !app.has_exam_running());
    app.resume_exam(sitting.id).unwrap();
    assert_eq!(sitting.running()["task"], "create-group");
    assert_eq!(sitting.power(), ["on"].into());

    // Nor does it wait for the learner if the application was killed after saving them.
    bench.fake.state().machine("").power = Power::Saved;
    let again = reopen(&bench.folder, &bench.fake, &bench.desk);
    again.go_on_with_exam().unwrap();
    wait_until(|| bench.fake.state().machine("").power == Power::On);
    wait(&again);
}

/// Two tabs, or the learner just when the time ends.
#[test]
fn asking_twice_to_end_a_part_does_not_skip_the_next_one() {
    let changes = [(PARTS, "break-minutes = 3\n", "")];
    let sitting = sit("exam-twice", "paper-exams", "parts", &changes);
    let (app, id) = (sitting.app(), sitting.id);
    let first = sitting.begin();
    let start = exam::read(&app.store, id).unwrap().state;
    let next = first["section"]["next"].as_u64().unwrap() as usize;
    for _ in 0..30 {
        exam::change(&app.store, id, |attempt| {
            attempt.state = start.clone();
            Ok(())
        })
        .unwrap();
        let together = Barrier::new(2);
        let ask = || {
            together.wait();
            let _ = app.visit_exam(id, next, false);
        };
        thread::scope(|scope| {
            scope.spawn(ask);
            scope.spawn(ask);
        });
        assert_eq!(sitting.running()["position"], json!(next));
    }
}

#[test]
fn a_pause_stops_the_break_between_two_parts_too() {
    let sitting = sit("exam-break-pause", "paper-exams", "parts", &[]);
    let (app, bench, id) = (sitting.app(), &sitting.bench, sitting.id);
    sitting.begin();
    let next = sitting.view()["section"]["next"].as_u64().unwrap() as usize;
    app.visit_exam(id, next, false).unwrap();
    let resting = sitting.view();
    assert_eq!(resting["phase"], "resting");
    exam::change(&app.store, id, |attempt| {
        attempt.state.rested = Some(platform::paths::now() + 100);
        Ok(())
    })
    .unwrap();
    app.pause_exam(id).unwrap();
    let paused = sitting.view();
    assert!(paused["phase"] == "paused" && paused["rested"].is_null());
    assert!((80..=100).contains(&paused["rest"].as_i64().unwrap()));
    assert_eq!(paused["left"], resting["left"]);
    wait_until(|| !app.has_exam_running());

    // It goes on where it was, which is not the next part.
    app.resume_exam(id).unwrap();
    let again = sitting.view();
    let rested = again["rested"].as_i64().unwrap() - platform::paths::now();
    assert!(again["phase"] == "resting" && again["left"] == resting["left"]);
    assert!((80..=100).contains(&rested), "{rested}");
    assert!(app.has_exam_running());

    // Closing the application is also a pause.
    app.stop_labs().unwrap();
    let other = reopen(&bench.folder, &bench.fake, &bench.desk);
    other.go_on_with_exam().unwrap();
    assert_eq!(other.exam_attempt(id).unwrap()["phase"], "paused");
    other.resume_exam(id).unwrap();
    other.end_rest(id).unwrap();
    let view = other.exam_attempt(id).unwrap();
    assert_eq!(
        (&view["phase"], &view["position"]),
        (&json!("running"), &json!(next))
    );
}

#[test]
fn the_clock_stops_while_the_machines_are_made_ready() {
    let sitting = sit("exam-held", "single-server", "accounts", &[]);
    let (app, bench) = (sitting.app(), &sitting.bench);
    let look = || app.exam_attempt(sitting.id).unwrap();
    let is_closed = || bench.fake.state().machine("").inside.is_closed;
    sitting.begin();
    assert!(!is_closed());
    for restart in [false, true] {
        sitting.leave_seconds(600);
        // The machine takes a while to answer.
        bench.fake.state().silent = true;
        match restart {
            false => app.visit_exam(sitting.id, 1, false).unwrap(),
            true => app.restart_task(sitting.id).unwrap(),
        }
        // At once, or the learner would see for a moment what they cannot answer yet.
        assert_eq!(look()["held"], true);
        // Until then it went on, which in a busy computer can be some seconds.
        let kept = look()["left"].as_i64().unwrap();
        assert!((560..=600).contains(&kept), "{kept}");
        thread::sleep(Duration::from_secs(3));
        let view = look();
        assert_eq!(
            (&view["phase"], &view["busy"]),
            (&json!("running"), &json!(true))
        );
        assert!(view["deadline"].is_null() && view["left"] == kept);
        assert!(app.has_exam_running());
        // Its machines are already there, without asking how they are.
        assert_eq!(view["task"], view["item"]["id"]);
        let machine = &view["lab"]["machines"][0];
        assert!(machine["power"] == "moving" && machine["access"].is_string());
        assert_eq!(view["lab"]["busy"], true);
        // There is nothing to gain meanwhile.
        assert!(view["item"]["title"].is_string() && view["item"]["statement"].is_null());
        assert!(
            app.visit_exam(sitting.id, 0, false).is_err() && app.pause_exam(sitting.id).is_err()
        );
        let start = Instant::now();
        bench.fake.state().silent = false;
        let view = sitting.running();
        let left = view["deadline"].as_i64().unwrap() - platform::paths::now();
        let passed = start.elapsed().as_secs() as i64;
        assert!((kept - passed - 2..=kept).contains(&left), "{left}");
        assert!(view["left"].is_null() && view["held"] == false);
        assert!(view["item"]["statement"].is_string());
        assert!(!is_closed());
    }

    // Closing the application is not a way of stopping the clock, and neither is killing it.
    bench.fake.state().silent = true;
    app.visit_exam(sitting.id, 2, false).unwrap();
    assert_eq!(look()["held"], true);
    app.stop_labs().unwrap();
    bench.fake.state().silent = false;
    assert!(look()["deadline"].is_i64());
    wait_until(|| !app.has_exam_running());
    let killed = platform::paths::now() - 100;
    exam::change(&app.store, sitting.id, |attempt| {
        attempt.state.deadline = None;
        attempt.state.left = Some(600);
        attempt.state.held = Some(killed);
        Ok(())
    })
    .unwrap();
    let again = reopen(&bench.folder, &bench.fake, &bench.desk);
    let view = again.exam_attempt(sitting.id).unwrap();
    assert_eq!(view["deadline"], killed + 600);
}

#[test]
fn nobody_enters_in_a_machine_that_takes_long_to_be_saved() {
    let sitting = sit("exam-slow", "single-server", "accounts", &[PAUSABLE]);
    let fake = &sitting.bench.fake;
    let is_closed = || fake.state().machine("").inside.is_closed;
    sitting.begin();
    fake.state().saving = Duration::from_secs(25);
    sitting.app().pause_exam(sitting.id).unwrap();
    wait_until(is_closed);
    // It opens by itself after a while.
    fake.state().machine("").inside.is_closed = false;
    wait(sitting.app());
    assert_eq!(sitting.power(), ["saved"].into());
    assert!(is_closed());
}

#[test]
fn an_exam_goes_on_although_its_machine_does_not_answer_after_a_pause() {
    let sitting = sit("exam-mute", "single-server", "accounts", &[PAUSABLE]);
    let app = sitting.app();
    sitting.begin();
    app.pause_exam(sitting.id).unwrap();
    wait(app);
    wait_until(|| !app.has_exam_running());
    // It could not be saved, and what the learner has done in it does not let it start.
    {
        let mut state = sitting.bench.fake.state();
        let made = state.machine("");
        (made.power, made.hangs) = (Power::Off, 9);
    }
    app.resume_exam(sitting.id).unwrap();
    wait_until(|| sitting.view()["phase"] == "running" && sitting.view()["busy"] == false);
    // Going back to how it was is the way out.
    sitting.bench.fake.state().machine("").hangs = 0;
    app.restart_task(sitting.id).unwrap();
    assert_eq!(sitting.running()["task"], "create-group");
}

/// An exam of two machines that can be paused, with its clock running.
fn sit_with_two(name: &str, changes: &[(&str, &str, &str)]) -> Sitting {
    let pausable = (
        NETWORK,
        "duration-minutes = 45",
        "duration-minutes = 45\npausable = true",
    );
    let tasks = (NETWORK, TASKS, "\"copy-notice\", \"publish-notice\"]");
    let sitting = sit(
        name,
        "small-network",
        "network",
        &[&[pausable, tasks], changes].concat(),
    );
    sitting.begin();
    sitting
}

/// What the learner has done in one of the machines does not let it start anymore.
fn break_one(sitting: &Sitting) {
    let mut state = sitting.bench.fake.state();
    let made = state.machine("-client");
    (made.power, made.hangs) = (Power::Off, 9);
}

#[test]
fn the_machines_that_answer_open_although_another_one_does_not() {
    let sitting = sit_with_two("exam-one-mute", &[]);
    let (app, fake) = (sitting.app(), &sitting.bench.fake);
    app.pause_exam(sitting.id).unwrap();
    wait(app);
    assert!(fake.state().machine("-web").inside.is_closed);
    break_one(&sitting);
    app.resume_exam(sitting.id).unwrap();
    assert_eq!(sitting.view()["phase"], "running");
    assert!(!fake.state().machine("-web").inside.is_closed);

    // The same when a task goes back to its start.
    {
        let mut state = fake.state();
        let client = state.machine("-client");
        client.points.values_mut().for_each(|point| point.1 = true);
        client.hangs = 9;
    }
    app.restart_task(sitting.id).unwrap();
    assert_eq!(sitting.view()["phase"], "running");
    assert!(fake.state().machine("-client").is_mute);
    assert!(!fake.state().machine("-web").inside.is_closed);
}

/// How many consoles have the learner out until someone opens them.
fn closed_consoles(app: &App) -> usize {
    let labs = lab::all(&app.paths).unwrap();
    let files = labs.iter().flat_map(|lab| {
        let files = fs::read_dir(lab.folder(&app.paths)).unwrap();
        files.map(|file| file.unwrap().file_name().into_string().unwrap())
    });
    files.filter(|name| name.ends_with(".closed")).count()
}

#[test]
fn the_consoles_open_although_a_machine_does_not_answer() {
    let bare = "initialization = \"none\"\ncredentials = { user = \"root\", password = \"\" }";
    let image = "certifications/small-network/images/debian.toml";
    let bare = (image, "initialization = \"cloud-init\"", bare);
    let sitting = sit_with_two("exam-one-mute-bare", &[bare]);
    let app = sitting.app();
    let closed = || closed_consoles(app);
    assert_eq!(closed(), 0);
    app.pause_exam(sitting.id).unwrap();
    wait(app);
    assert!(closed() > 0);
    break_one(&sitting);
    app.resume_exam(sitting.id).unwrap();
    assert_eq!(sitting.view()["phase"], "running");
    // The one that does not start is only repaired from there.
    assert_eq!(closed(), 0);
    wait_until(|| sitting.view()["busy"] == false);
}

#[test]
fn a_machine_that_only_has_its_console_is_open_in_the_task_that_asks_for_it() {
    let bare = "initialization = \"none\"\ncredentials = { user = \"root\", password = \"\" }";
    let image = "certifications/broken-start/images/debian.toml";
    let changes = [
        (image, "initialization = \"cloud-init\"", bare),
        (
            "certifications/broken-start/exams/start.toml",
            "\"recover-root\", ",
            "",
        ),
    ];
    let sitting = sit("exam-console-bare", START, "start", &changes);
    sitting.begin();
    assert_eq!(closed_consoles(sitting.app()), 0);
}

#[test]
fn a_task_that_cannot_be_left_goes_on_open() {
    let sitting = sit_with_two("exam-not-left", &[]);
    let (app, fake) = (sitting.app(), &sitting.bench.fake);
    fake.state().without_points = true;
    app.visit_exam(sitting.id, 1, false).unwrap();
    let view = sitting.view();
    assert_eq!(view["problem"]["error"], "not-enough-disk", "{view}");
    assert_eq!(view["phase"], "running");
    assert!(!fake.state().machine("-web").inside.is_closed);
}

#[test]
fn nobody_can_work_in_a_break_although_the_task_could_not_be_left() {
    let sections = "exercises = [\"create-group\"]\nbreak-minutes = 2\nduration-minutes = 5\n\n\
                    [[sections]]\nid = \"last\"\ntitle = \"Last\"\nexercises = [\"create-user\"]";
    let tasks = "exercises = [\"create-group\", \"create-user\", \"share-folder\"]";
    let rules = "feedback = \"full\"\nnavigation = \"by-section\"\nshared-machines = true";
    let changes = [
        (ACCOUNTS, "feedback = \"full\"", rules),
        (ACCOUNTS, tasks, sections),
    ];
    let sitting = sit("exam-break-failed", "single-server", "accounts", &changes);
    let (app, fake) = (sitting.app(), &sitting.bench.fake);
    sitting.begin();
    fake.state().without_points = true;
    sitting.leave_seconds(1);
    wait_until(|| sitting.view()["phase"] == "resting");
    wait_until(|| sitting.power() == ["saved"].into());
    // It is still being left for a moment.
    wait(app);
    fake.state().without_points = false;
    app.end_rest(sitting.id).unwrap();
    assert_eq!(sitting.running()["task"], "create-user");
    assert_eq!(sitting.power(), ["on"].into());
    assert!(!fake.state().machine("").inside.is_closed);
}

#[test]
fn nobody_can_work_with_the_clock_stopped_after_cancelling() {
    let sitting = sit_with_two("exam-cancelled", &[]);
    let (app, fake) = (sitting.app(), &sitting.bench.fake);
    let place = || app.labs().unwrap()["labs"][0]["place"].clone();
    app.pause_exam(sitting.id).unwrap();
    wait(app);
    fake.state().silent = true;
    app.resume_exam(sitting.id).unwrap();
    wait_until(|| sitting.power().contains("on"));
    app.cancel(place().as_str().unwrap());
    let view = sitting.view();
    assert_eq!(view["phase"], "paused", "{view}");
    assert_eq!(sitting.power(), ["saved"].into());
    fake.state().silent = false;
    app.resume_exam(sitting.id).unwrap();
    sitting.running();
    assert!(!fake.state().machine("-web").inside.is_closed);
}

#[test]
fn nobody_can_work_before_the_clock_begins() {
    let shared = "feedback = \"full\"\nshared-machines = true";
    begin_twice("exam-not-begun", &[]);
    begin_twice(
        "exam-not-begun-shared",
        &[(ACCOUNTS, "feedback = \"full\"", shared)],
    );
}

fn begin_twice(name: &str, changes: &[(&str, &str, &str)]) {
    let sitting = sit(name, "single-server", "accounts", changes);
    let (app, fake) = (sitting.app(), &sitting.bench.fake);
    fake.state().silent = true;
    app.begin_exam(sitting.id, false, 0).unwrap();
    wait_until(|| sitting.power().contains("on"));
    let place = app.labs().unwrap()["labs"][0]["place"].clone();
    app.cancel(place.as_str().unwrap());
    let view = sitting.view();
    assert_eq!(view["phase"], "ready", "{view}");
    assert_eq!(sitting.power(), ["saved"].into());
    fake.state().silent = false;
    assert_eq!(sitting.begin()["task"], "create-group");
    assert_eq!(sitting.power(), ["on"].into());
    assert!(!fake.state().machine("").inside.is_closed);
}

#[test]
fn no_machine_stays_open_while_another_one_is_waited_for() {
    let tasks = (NETWORK, TASKS, "\"copy-notice\", \"publish-notice\"]");
    let sitting = sit("exam-open", "small-network", "network", &[tasks]);
    let fake = &sitting.bench.fake;
    let is_closed = || fake.state().machine("-web").inside.is_closed;
    sitting.begin();
    // Going back to a point would make it answer. It has to start, and it does not get to the end.
    {
        let mut state = fake.state();
        let client = state.machine("-client");
        client.points.values_mut().for_each(|point| point.1 = true);
        client.hangs = 1;
    }
    sitting.app().visit_exam(sitting.id, 1, false).unwrap();
    wait_until(is_closed);
    // It was already frozen like that, so it is not open either when it goes on.
    let points = fake.state().machine("-web").points.clone();
    assert!(points.values().all(|point| point.0.is_closed));
    fake.state().machine("-client").is_mute = false;
    sitting.running();
    assert!(!is_closed());
}

#[test]
fn a_machine_that_was_held_when_the_application_was_killed_opens_again() {
    let sitting = sit("exam-let-in", "single-server", "accounts", &[]);
    sitting.begin();
    let bench = &sitting.bench;
    let hold = || bench.fake.state().machine("").inside.is_closed = true;
    let is_closed = || bench.fake.state().machine("").inside.is_closed;
    hold();
    // It was still starting.
    bench.fake.state().silent = true;
    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    app.go_on_with_exam().unwrap();
    thread::sleep(Duration::from_secs(1));
    assert!(is_closed());
    bench.fake.state().silent = false;
    wait_until(|| !is_closed());

    // Turning on a lab that was already on opens it too.
    hold();
    let lab = sitting.view()["lab"]["id"].as_str().unwrap().to_string();
    app.change_power(&lab, "on").unwrap();
    wait(&app);
    assert!(!is_closed());
}

#[test]
fn a_task_that_was_going_back_when_the_application_was_killed_ends_before_anyone_enters() {
    let sitting = sit("exam-back", "single-server", "accounts", &[]);
    sitting.begin();
    let bench = &sitting.bench;
    let team = sitting.value("team");
    // The environment ended it by itself.
    let mut lab = lab::all(&sitting.app().paths).unwrap().remove(0);
    let start = lab.current.as_ref().unwrap().start.clone();
    lab.unsettled = Some(start.clone());
    lab.returning = true;
    lab.save(&sitting.app().paths).unwrap();
    {
        let mut state = bench.fake.state();
        let made = state.machine("");
        made.inside = made.points[&start].0.clone();
        made.power = Power::Moving;
        assert!(made.inside.is_closed);
    }
    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    app.go_on_with_exam().unwrap();
    wait(&app);
    assert!(!bench.fake.state().machine("").inside.is_closed);
    // What is done from then on stays, also after going to other tasks.
    bench.fake.learner(&format!("groupadd {team}"));
    for position in [1, 0] {
        app.visit_exam(sitting.id, position, false).unwrap();
        wait(&app);
    }
    app.hand_in(sitting.id).unwrap();
    wait_until(|| exam::clock(&app.store, sitting.id).unwrap().is_none());
    wait(&app);
    let result = app.exam_attempt(sitting.id).unwrap()["result"].clone();
    assert_eq!(result["items"][0]["points"], 1.0);
}

#[test]
fn an_exam_survives_a_sudden_end_of_the_application() {
    let sitting = sit("exam-recovery", "single-server", "accounts", &[]);
    sitting.begin();
    let bench = &sitting.bench;
    let team = sitting.value("team");
    bench.fake.learner(&format!("groupadd {team}"));
    let deadline = sitting.view()["deadline"].clone();
    sitting.app().stop_labs().unwrap();
    wait_until(|| !sitting.app().has_exam_running());

    // The clock only stops while the lab is turned on again, as it was.
    let start = Instant::now();
    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    app.go_on_with_exam().unwrap();
    wait_until(|| sitting.power() == ["on"].into());
    wait(&app);
    let view = app.exam_attempt(sitting.id).unwrap();
    assert_eq!(view["phase"], "running");
    let more = view["deadline"].as_i64().unwrap() - deadline.as_i64().unwrap();
    let most = start.elapsed().as_secs() as i64 + 1;
    assert!((0..=most).contains(&more), "{more} of {most}");
    app.stop_labs().unwrap();
    wait_until(|| !app.has_exam_running());

    // If it ended meanwhile, it is graded with what there was.
    sitting.leave_seconds(-60);
    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    app.go_on_with_exam().unwrap();
    wait_until(|| exam::clock(&app.store, sitting.id).unwrap().is_none());
    wait(&app);
    let result = app.exam_attempt(sitting.id).unwrap()["result"].clone();
    assert_eq!(result["items"][0]["points"], 1.0);
    let attempt = exam::read(&app.store, sitting.id).unwrap();
    assert!(attempt.state.handed.unwrap() <= platform::paths::now() - 60);
}

#[test]
fn an_exam_fits_where_there_is_little_memory() {
    let more = [(SERVER, "ideal = 1024", "ideal = 4096")];
    let bench = bench_with("exam-tight", "single-server", &more);
    let app = &bench.app;
    {
        // The machine takes everything, and then there is a bit less than it had.
        let mut state = bench.fake.state();
        state.used_mib = 300;
        state.memory_mib = Some(1024 + 3000);
        state.eaten_mib = 100;
    }
    let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait(app);
    let before = app.exam(&bench.key, "accounts", "es").unwrap();
    assert!(before["problem"].is_null(), "{}", before["problem"]);
    app.begin_exam(id, false, 0).unwrap();
    wait(app);
    for position in [1, 0, 2] {
        // The learner opens something else each time.
        bench.fake.state().eaten_mib = 200;
        app.visit_exam(id, position, false).unwrap();
        wait(app);
        let view = app.exam_attempt(id).unwrap();
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        // It does not go on with less than what there is for it.
        let state = bench.fake.state();
        let free = state.free_memory();
        assert!((1024..1030).contains(&free), "{free}");
    }
}

#[test]
fn the_machines_of_an_exam_are_turned_on_when_it_goes_on() {
    let sitting = sit("exam-saved", "single-server", "accounts", &[]);
    sitting.begin();
    let bench = &sitting.bench;
    // It was killed after going back to a point, and before turning them on.
    let mut lab = lab::all(&sitting.app().paths).unwrap().remove(0);
    lab.unsettled = Some(lab.current.as_ref().unwrap().start.clone());
    lab.save(&sitting.app().paths).unwrap();
    for power in [Power::Saved, Power::Off] {
        bench.fake.state().machine("").power = power;
        let app = reopen(&bench.folder, &bench.fake, &bench.desk);
        app.go_on_with_exam().unwrap();
        wait_until(|| sitting.power() == ["on"].into());
        wait(&app);
        let is_closed = || bench.fake.state().machine("").inside.is_closed;
        wait_until(|| !is_closed());
        let view = app.exam_attempt(sitting.id).unwrap();
        assert!(view["phase"] == "running" && view["deadline"].is_i64());
    }
}

#[test]
fn an_exam_that_cannot_be_prepared_leaves_nothing() {
    let bench = bench_with("exam-failures", "single-server", &[]);
    let app = &bench.app;
    let problem = || {
        wait(app);
        assert!(exam::open(&app.store).unwrap().is_none());
        app.exam(&bench.key, "accounts", "es").unwrap()["problem"].clone()
    };
    bench.fake.state().memory_mib = Some(1024 + 511);
    app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    assert_eq!(problem()["error"], Code::NotEnoughMemory.name());
    bench.assert_nothing_left();
    bench.fake.state().memory_mib = None;

    // One that was being prepared when the application ended is forgotten too.
    app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait_until(|| !bench.fake.state().machines.is_empty());
    app.stop_labs().unwrap();
    assert!(problem().is_null());
    bench.assert_nothing_left();
    let again = reopen(&bench.folder, &bench.fake, &bench.desk);
    assert!(again.open_exam_summary().unwrap().is_null());
}

/// Another exam, with the lab that is left of one that was discarded when nothing could be deleted. The
/// number of an exam that is forgotten is given to the next one.
fn sit_after_another(name: &str) -> (Sitting, String) {
    let sitting = sit(name, "single-server", "accounts", &[]);
    let (bench, app) = (&sitting.bench, sitting.app());
    let left = bench.lab();
    bench.fake.state().is_unreachable = true;
    app.discard_exam(sitting.id).unwrap();
    wait(app);
    bench.fake.state().is_unreachable = false;
    let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait(app);
    assert_eq!(id, sitting.id);
    (sitting, left)
}

#[test]
fn all_the_labs_of_an_exam_are_deleted_with_everything_else() {
    let sitting = sit("exam-erase", "single-server", "server", &[]);
    assert_eq!(sitting.bench.labs().len(), 3);
    sitting.app().erase().unwrap();
    sitting.bench.assert_nothing_left();
}

#[test]
fn what_is_left_of_a_discarded_exam_is_not_of_the_next_one() {
    let (sitting, left) = sit_after_another("exam-leftover");
    let (bench, app, id) = (&sitting.bench, sitting.app(), sitting.id);
    let view = sitting.begin();
    assert_eq!(view["task"], "create-group");
    let own = view["lab"]["id"].as_str().unwrap();
    assert_ne!(own, left);
    let labs = bench.labs();
    let exam_of = |id: &str| labs.iter().find(|lab| lab["id"] == id).unwrap()["exam"].clone();
    assert_eq!((exam_of(own), exam_of(&left)), (json!(id), Value::Null));

    // Only that of the exam has to wait for it.
    assert_eq!(app.delete_lab(own).unwrap_err().code, Code::ExamOpen);
    app.delete_lab(&left).unwrap();
    let ids = |labs: Vec<Value>| labs.iter().map(|lab| lab["id"].clone()).collect::<Vec<_>>();
    assert_eq!(ids(bench.labs()), [own]);
    sitting.finish();
    bench.assert_nothing_left();
}

#[test]
fn a_grading_that_stopped_halfway_goes_on_with_what_was_handed_in() {
    let sitting = sit("exam-half-graded", "single-server", "accounts", &[]);
    let (bench, app) = (&sitting.bench, sitting.app());
    sitting.begin();
    sitting.visit(1);
    let [number, user, team] = ["number", "user", "team"].map(|name| sitting.value(name));
    bench
        .fake
        .learner(&format!("useradd -m -u {number} -G {team} {user}"));
    // Its machines disappear once they are as they were handed in, to grade the second task.
    let (fake, seen) = (bench.fake.clone(), AtomicUsize::new(0));
    bench.fake.state().moment = Some(Arc::new(move |what| {
        if what == "restore_point" && seen.fetch_add(1, Ordering::Relaxed) == 3 {
            fake.state().is_missing = true;
        }
    }));
    app.hand_in(sitting.id).unwrap();
    let has_failed = |task: &Value| task["kind"] == "exam-grade" && task["state"] == "failed";
    wait_until(|| activity::list(&app.store).unwrap().iter().any(has_failed));
    wait(app);

    // The power was cut, and with it goes what a restart takes away.
    {
        let mut state = bench.fake.state();
        state.is_missing = false;
        let made = state.machine("");
        made.power = Power::Off;
        made.inside.users.clear();
    }
    let result = sitting.finish();
    let item = &result["items"][1];
    assert_eq!(item["points"], item["maximum"], "{item}");
}

/// The rest is graded all the same, and its machines are deleted as soon as they can be.
#[test]
fn an_exam_ends_although_its_machines_cannot_be_deleted() {
    let sitting = sit("exam-undeleted", "single-server", "accounts", &[]);
    let (bench, app) = (&sitting.bench, sitting.app());
    sitting.begin();
    bench
        .fake
        .learner(&format!("groupadd {}", sitting.value("team")));
    bench.fake.state().is_unreachable = true;
    let result = sitting.finish();
    assert_eq!(result["items"][0]["points"], 1.0);
    assert!(result["partial"] == false && result["score"].is_number());
    let left = bench.lab();
    bench.fake.state().is_unreachable = false;
    app.delete_lab(&left).unwrap();
    wait(app);
    bench.assert_nothing_left();
}

fn record_of(app: &App) -> PathBuf {
    app.paths
        .labs
        .join(&lab::all(&app.paths).unwrap()[0].id)
        .join("lab.json")
}

/// It can be for a moment, as with an antivirus, or for as long as the learner takes to see why.
#[test]
fn an_exam_whose_lab_cannot_be_read_is_not_lost_nor_graded_as_blank() {
    let sitting = sit("exam-taken", "single-server", "accounts", &[]);
    let (bench, id) = (&sitting.bench, sitting.id);
    sitting.begin();
    bench
        .fake
        .learner(&format!("groupadd {}", sitting.value("team")));
    sitting.app().stop_labs().unwrap();
    wait_until(|| !sitting.app().has_exam_running());
    let record = record_of(sitting.app());

    let taken = take(&record);
    let app = open_again(bench);
    app.go_on_with_exam().unwrap();
    assert_eq!(app.exam_attempt(id).unwrap()["phase"], "running");
    app.hand_in(id).unwrap();
    wait_until(|| app.exam_attempt(id).unwrap()["problem"].is_object());
    let view = app.exam_attempt(id).unwrap();
    assert_eq!(
        (&view["phase"], &view["problem"]["error"]),
        (&json!("grading"), &json!("files"))
    );
    drop(taken);
    app.hand_in(id).unwrap();
    wait_until(|| exam::clock(&app.store, id).unwrap().is_none());
    wait(&app);
    let result = app.exam_attempt(id).unwrap()["result"].clone();
    assert_eq!(result["items"][0]["points"], 1.0);
    bench.assert_nothing_left();
}

/// Nobody knows how they were left, but nobody could have done anything in what was never opened.
#[test]
fn what_was_in_a_lost_lab_is_not_graded_as_blank() {
    let sitting = sit("exam-lost", "single-server", "accounts", &[]);
    let app = sitting.app();
    sitting.begin();
    let folder = record_of(app).parent().unwrap().to_path_buf();
    fs::remove_dir_all(folder).unwrap();
    let result = sitting.finish();
    assert!(result["partial"] == true && result["score"].is_null());
    let ungraded = |position: usize| &result["items"][position]["ungraded"];
    assert_eq!((ungraded(0), ungraded(1)), (&json!(true), &json!(false)));
}

/// Lets nothing of a kind happen in a machine while its lock is held.
fn slow(bench: &Bench, kind: &'static str) -> Arc<Mutex<()>> {
    let turn = Arc::new(Mutex::new(()));
    let wanted = turn.clone();
    bench.fake.state().moment = Some(Arc::new(move |what| {
        if what == kind {
            drop(wanted.lock());
        }
    }));
    turn
}

/// Another start of the application, without waiting for what it does by itself.
fn open_again(bench: &Bench) -> Arc<App> {
    let environments = Environments::new(vec![Arc::new(bench.fake.clone())]);
    let desk = Box::new(bench.desk.clone());
    open_on(&bench.folder.join("app"), environments, desk)
}

/// It can take minutes in another computer, and nobody chooses when: it is tried again by itself.
#[test]
fn deleting_what_is_left_of_an_exam_does_not_stop_the_next_one() {
    let (sitting, left) = sit_after_another("exam-meanwhile");
    let (bench, app) = (&sitting.bench, sitting.app());
    sitting.begin();
    let deletion = slow(bench, "remove_machine");
    let turn = deletion.lock().unwrap();
    app.delete_lab(&left).unwrap();
    app.visit_exam(sitting.id, 1, false).unwrap();
    let task = || app.exam_attempt(sitting.id).unwrap()["task"].clone();
    wait_until(|| task() == "create-user");
    drop(turn);
    wait(app);
    assert_eq!(bench.labs().len(), 1);
}

#[test]
fn an_exam_goes_on_in_the_start_that_deletes_what_is_left_of_another() {
    let (sitting, left) = sit_after_another("exam-start-meanwhile");
    let bench = &sitting.bench;
    sitting.begin();
    // It was killed while it went back to a point.
    let mut labs = lab::all(&sitting.app().paths).unwrap().into_iter();
    let mut own = labs.find(|lab| lab.id != left).unwrap();
    own.unsettled = Some(own.current.as_ref().unwrap().start.clone());
    own.save(&sitting.app().paths).unwrap();

    let deletion = slow(bench, "remove_machine");
    let turn = deletion.lock().unwrap();
    let app = open_again(bench);
    app.finish_labs().unwrap();
    app.go_on_with_exam().unwrap();
    wait_until(|| app.lab(&own.id).unwrap().unsettled.is_none());
    drop(turn);
    wait(&app);
    assert_eq!(bench.labs().len(), 1);
}

/// Something else can be using them for minutes.
#[test]
fn an_exam_goes_on_as_soon_as_its_machines_are_free() {
    let sitting = sit("exam-start-busy", "single-server", "accounts", &[]);
    let (bench, app) = (&sitting.bench, sitting.app());
    sitting.begin();
    let saving = slow(bench, "save");
    let turn = saving.lock().unwrap();
    app.change_power(&bench.lab(), "saved").unwrap();
    // It was killed while it went back to a point.
    let mut own = lab::all(&app.paths).unwrap().remove(0);
    own.unsettled = Some(own.current.as_ref().unwrap().start.clone());
    own.save(&app.paths).unwrap();

    app.go_on_with_exam().unwrap();
    let is_halfway = || app.lab(&own.id).unwrap().unsettled.is_some();
    assert!(is_halfway());
    drop(turn);
    wait_until(|| !is_halfway());
    assert!(sitting.running()["lab"].is_object());
    assert_eq!(sitting.power(), ["on"].into());
}

/// As when the server in which they were is no longer connected.
#[test]
fn the_machines_of_an_exam_that_nobody_remembers_are_deleted_when_opening_it_again() {
    let sitting = sit("exam-forgotten", "single-server", "accounts", &[]);
    let (bench, app) = (&sitting.bench, sitting.app());
    let left = bench.lab();
    exam::forget(&app.store, sitting.id).unwrap();
    let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    assert_eq!(id, sitting.id);
    let ids = |labs: Vec<Value>| labs.iter().map(|lab| lab["id"].clone()).collect::<Vec<_>>();
    let mut own = ids(bench.labs());
    own.retain(|id| *id != left);
    app.stop_labs().unwrap();

    let again = Sitting {
        bench: Bench {
            app: reopen(&bench.folder, &bench.fake, &bench.desk),
            ..sitting.bench
        },
        ..sitting
    };
    assert_eq!(ids(again.bench.labs()), own);
    assert_eq!(again.begin()["task"], "create-group");
}

#[test]
fn the_limits_of_the_real_machines_are_known_before() {
    let bench = bench_with("exam-before", "single-server", &[]);
    let view = bench.app.exam(&bench.key, "accounts", "es").unwrap();
    assert_eq!(view["needs"]["memory-mib"], 512);
    assert_eq!(view["needs"]["download-mib"], 0);
    assert_eq!(view["sections"][0]["items"], 3);
    assert_eq!(
        (&view["records"], &view["problems"]),
        (&json!(true), &json!([]))
    );
    let power = bench
        .fake
        .state()
        .machines
        .values()
        .any(|made| made.power == Power::On);
    assert!(!power && view["own"] == false);
}

#[test]
fn a_page_can_do_a_whole_exam() {
    let bench = bench_with("exam-page", "reading-room", &[]);
    let server = Server {
        app: bench.app.clone(),
        port: 1,
        session: "secret".into(),
        heartbeat: HEARTBEAT,
    };
    let cookie = format!("{}=secret", server.cookie());
    let try_to = |method: &str, path: &str, body: Value| -> (u16, Value) {
        let headers = [
            ("host", "127.0.0.1:1"),
            ("origin", "http://127.0.0.1:1"),
            ("cookie", cookie.as_str()),
        ];
        let response = server.respond(&Request {
            method: method.into(),
            path: path.split('/').map(str::to_string).collect(),
            query: Vec::new(),
            headers: headers
                .map(|(name, value)| (name.into(), value.into()))
                .into(),
            content: body.to_string().into_bytes().into(),
        });
        let Body::Whole(content) = response.body else {
            panic!("{path}");
        };
        (response.status, serde_json::from_slice(&content).unwrap())
    };
    let ask = |method: &str, path: &str, body: Value| -> Value {
        let (status, answer) = try_to(method, path, body);
        assert_eq!(status, 200, "{path}: {answer}");
        answer
    };
    let set = bench.app.certification(&bench.key, "es").unwrap()["blocks"][0]["sets"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let set = format!("api/certifications/{}/sets/{set}", bench.key);
    let begin = || format!("api/attempts/{}", ask("POST", &set, json!({}))["id"]);
    let practice = begin();
    let code_of = |path: &str| json!({ "code": ask("GET", path, json!({}))["code"] });
    let mut old = code_of(&practice);
    old["position"] = json!(0);
    // Another tab begins it again. The one that was left blank gives its number to the new one.
    assert_eq!(begin(), practice);
    for action in ["answers", "finish", "repeat"] {
        let (_, answer) = try_to("POST", &format!("{practice}/{action}"), old.clone());
        assert_eq!(answer["error"], "not-found", "{action}: {answer}");
    }
    let finish = format!("{practice}/finish");
    assert!(ask("POST", &finish, code_of(&practice))["finished"].is_i64());
    let exam = format!("api/certifications/{}/exams/general", bench.key);
    assert!(ask("GET", "api/exam", json!({})).is_null());
    assert!(ask("GET", &exam, json!({}))["needs"].is_null());
    let id = ask("POST", &exam, json!({}))["id"].clone();
    let attempt = format!("api/attempts/{id}");
    assert_eq!(ask("GET", &attempt, json!({}))["phase"], "ready");
    let code = code_of(&attempt)["code"].clone();
    let act = |action: &str, mut body: Value| {
        body["code"] = code.clone();
        ask("POST", &format!("{attempt}/{action}"), body)
    };
    let started = act("start", json!({}));
    assert_eq!(
        (&started["phase"], &started["position"]),
        (&json!("running"), &json!(0))
    );
    let summary = ask("GET", "api/exam", json!({}));
    assert_eq!(
        (&summary["id"], &summary["deadline"]),
        (&id, &started["deadline"])
    );
    // The tests of the same certification could give away the answers.
    for path in [
        set.clone(),
        format!("{practice}/finish"),
        format!("{practice}/repeat"),
    ] {
        let (_, answer) = try_to("POST", &path, json!({}));
        assert_eq!(answer["error"], "exam-open", "{path}: {answer}");
    }
    assert_eq!(act("visit", json!({ "position": 1 }))["position"], 1);
    act("answers", json!({ "position": 1, "answer": "" }));
    let done = act("finish", json!({}));
    assert_eq!(
        (&done["phase"], &done["result"]["score"]),
        (&json!("done"), &json!(100.0))
    );

    let exams = |app: &App| app.certification(&bench.key, "es").unwrap()["exams"][0].clone();
    let own = exams(&bench.app);
    assert_eq!(
        (&own["attempts"], &own["passed"]),
        (&json!(1), &json!(false))
    );
    let next = ask("POST", &exam, json!({ "attempt": id }))["id"].clone();
    assert_eq!(exams(&bench.app)["open"], next);
    let next = format!("api/attempts/{next}");
    ask("DELETE", &next, code_of(&next));
}

#[test]
fn a_machine_with_an_unknown_password_is_warned_and_does_not_stop_the_exam() {
    let sitting = sit("exam-locked", "single-server", "accounts", &[]);
    let (app, fake) = (sitting.app(), &sitting.bench.fake);
    let is_locked = |is_locked| fake.state().machine("").inside.is_locked = is_locked;
    let task = sitting.begin()["task"].clone();
    is_locked(true);

    // They stay there, and know which one it is.
    app.visit_exam(sitting.id, 1, false).unwrap();
    let view = sitting.view();
    assert_eq!(view["problem"]["error"], "locked");
    let facts = &view["problem"]["facts"];
    let machine = view["lab"]["machines"][0]["id"].clone();
    assert_eq!(facts, &json!({ "machines": [machine], "position": 1 }));
    assert_eq!((&view["position"], &view["task"]), (&json!(0), &task));
    assert_ne!(view["items"][1]["visited"], true);

    // They take it away, or go on as they are.
    is_locked(false);
    assert_eq!(sitting.visit(1)["position"], 1);
    sitting.visit(0);
    is_locked(true);
    app.visit_exam(sitting.id, 1, true).unwrap();
    assert_eq!(sitting.running()["position"], 1);

    let result = sitting.finish();
    let title = &sitting.content()["items"][0]["exercise"]["title"];
    assert_eq!(
        result["locked"],
        json!([{ "title": title, "machines": [] }])
    );
}

#[test]
fn an_exam_says_where_its_facts_come_from_and_not_while_it_lasts() {
    let sitting = sit("exam-sources", "paper-exams", "report", &[]);
    let checked = |view: &Value| view["rules"]["sources"][0]["checked"].clone();
    let before = sitting.app().exam(&sitting.bench.key, "report", "es");
    assert_eq!(checked(&before.unwrap()), "2026-12-28");
    // Only the allowed material can be consulted meanwhile.
    assert!(checked(&sitting.begin()).is_null());
    sitting.finish();
    assert_eq!(checked(&sitting.view()), "2026-12-28");
}

/// Answers everything right but some questions, by their identifier.
fn answer_all(sitting: &Sitting, wrong: &[(&str, Value)]) {
    let content = sitting.content();
    for (position, item) in content["items"].as_array().unwrap().iter().enumerate() {
        let question = &item["question"];
        let other = wrong.iter().find(|(id, _)| question["id"] == **id);
        let answer = other.map_or_else(|| right_answer(question), |(_, answer)| answer.clone());
        sitting.answer(position, &answer);
    }
}

#[test]
fn a_part_below_its_minimum_is_said_even_if_only_the_score_is_shown() {
    let sitting = sit("exam-floor", "paper-exams", "floor", &[]);
    sitting.begin();
    answer_all(&sitting, &[("sides", json!(["red"]))]);
    let result = sitting.finish();
    assert_eq!(
        (&result["score"], &result["passed"]),
        (&json!(90.0), &json!(false))
    );
    let title = &sitting.content()["sections"][1]["title"];
    assert_eq!(result["below"], json!([{ "title": title, "minimum": 0.6 }]));
    // And nothing of how each part went.
    assert!(result["sections"].is_null() && !result.to_string().contains("share"));
}

#[test]
fn an_exam_says_how_many_questions_a_case_can_bring() {
    let bench = bench_with("exam-case", "paper-exams", &[]);
    let part = |exam: &str| {
        let view = bench.app.exam(&bench.key, exam, "es").unwrap();
        let part = &view["sections"][0];
        (
            part["items"].as_u64().unwrap(),
            part["most"].as_u64().unwrap(),
        )
    };
    // Two things, and one of them can be a case of three questions.
    assert_eq!(part("case"), (2, 4));
    assert_eq!((part("mixed"), part("scale")), ((5, 5), (9, 9)));
}

#[test]
fn an_exam_without_machines_does_not_speak_of_them() {
    let sitting = sit("exam-silent", "paper-exams", "silent", &[]);
    let before = sitting.app().exam(&sitting.bench.key, "silent", "es");
    assert_eq!(before.unwrap()["rules"]["machines"], false);
    // Without accepting the cut, there is nothing without internet.
    assert_eq!(sitting.begin()["rules"]["internet"], "not-cut");
}

#[test]
fn a_task_says_what_happens_in_this_exam_with_a_program() {
    let limit = |more: &str| format!("[[tool-limits]]\nprogram = \"tmux\"\n{more}\n");
    let own = |more: &str| {
        (
            "certifications/single-server/exercises/create-group.toml",
            "[[objectives]]",
            limit(more) + "\n[[objectives]]",
        )
    };
    let exam = |more: &str| (ACCOUNTS, "[[sections]]", limit(more) + "\n[[sections]]");
    let warns = "on-breach = \"warn\"";
    // The strictest of the two is the one that counts, and it says of what.
    for (name, changes, is_whole) in [
        ("exam-limit", [exam(""), own(warns)], true),
        ("exam-limit-own", [exam(warns), own("")], false),
    ] {
        let changes = changes
            .each_ref()
            .map(|(file, from, to)| (*file, *from, to.as_str()));
        let sitting = sit(name, "single-server", "accounts", &changes);
        let view = sitting.begin();
        let limits = view["item"]["tool-limits"].as_array().unwrap();
        assert_eq!(limits.len(), 1, "{limits:?}");
        assert_eq!(
            (&limits[0]["on-breach"], &limits[0]["of"]),
            (
                &json!("fail"),
                &json!(if is_whole { "exam" } else { "task" })
            ),
            "{name}"
        );
        // Both tasks are right, and the program has been used in the first one.
        let [number, team, user] = ["number", "team", "user"].map(|name| sitting.value(name));
        let fake = &sitting.bench.fake;
        fake.learner(&format!("groupadd {team}"));
        fake.learner("tmux");
        sitting.visit(1);
        fake.learner(&format!("useradd -m -u {number} -G {team} {user}"));
        let result = sitting.finish();
        let has_points = |value: &Value| value.as_f64().unwrap() > 0.0;
        assert_eq!(has_points(&result["score"]), !is_whole, "{result}");
        let points = &result["items"][0]["points"];
        assert_eq!(has_points(points), is_whole, "{result}");
    }
}

#[test]
fn an_exam_has_no_score_if_nobody_knows_whether_its_limit_was_broken() {
    let limit = "[[tool-limits]]\nprogram = \"tmux\"\n\n[[sections]]";
    let changes = [(ACCOUNTS, "[[sections]]", limit)];
    let sitting = sit("exam-unknown", "single-server", "accounts", &changes);
    sitting.begin();
    let fake = &sitting.bench.fake;
    let recorded = fake.state().machine("").inside.recorded.clone();
    assert!(recorded.contains(&json!("tmux")), "{recorded:?}");
    fake.learner(&format!("groupadd {}", sitting.value("team")));
    fake.state().machine("").inside.gap = json!("audit");
    let result = sitting.finish();
    assert!(
        result["score"].is_null() && result["partial"] == true,
        "{result}"
    );
    assert_eq!(result["breaches"][0]["causes"], json!(["audit"]));
    // The rest is known.
    assert!(
        result["items"][0]["points"].as_f64().unwrap() > 0.0,
        "{result}"
    );
}

#[test]
fn a_task_says_why_it_only_has_the_console_of_another_one() {
    let sitting = sit("exam-console-shared", START, "shared", &[]);
    let view = sitting.begin();
    for position in 0..view["total"].as_u64().unwrap() as usize {
        let view = sitting.visit(position);
        let machine = &view["lab"]["machines"][0];
        assert!(machine["console"].is_string());
        let is_of_another = view["task"] == "leave-notice";
        assert_eq!(machine["console-of-another"], is_of_another, "{machine}");
    }
}
