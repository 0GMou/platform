//! What a learner could try to get more time or a better score in a mock exam.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::machines::{Bench, bench, bench_with, reopen};
use common::wait;
use platform::activity::Task;
use platform::app::App;
use platform::error::Code;
use platform::exam::{self, Attempt, Phase};
use platform::paths::now;
use platform::routes::{HEARTBEAT, Server};
use serde_json::{Value, json};
use web_server::{Body, Request};

const HOUR: i64 = 3600;
const OFFLINE: (&str, &str, &str) = (
    "certifications/single-server/exams/accounts.toml",
    "\"lab-offline\"",
    "\"computer-offline\"",
);

fn sit(name: &str, changes: &[(&str, &str, &str)]) -> (Bench, i64) {
    let bench = match changes {
        [] => bench(name),
        _ => bench_with(name, "single-server", changes),
    };
    let id = bench
        .app
        .open_exam(&bench.key, "accounts", "es", None)
        .unwrap();
    wait(&bench.app);
    bench.app.begin_exam(id, false, 0).unwrap();
    wait(&bench.app);
    (bench, id)
}

/// As if someone had moved the clock of the system since the last time that it was looked at.
fn move_clock(app: &App, id: i64, seconds: i64) {
    exam::change(&app.store, id, |attempt| {
        attempt.state.anchor.as_mut().unwrap().offset -= seconds * 1000;
        Ok(())
    })
    .unwrap();
}

fn deadline(app: &App, id: i64) -> i64 {
    let clock = exam::clock(&app.store, id).unwrap().unwrap();
    clock.deadline.unwrap()
}

/// As with the disk full: these tables cannot be written, not even by whoever opens the data again.
fn fill(app: &App, tables: &[&str]) {
    for table in tables {
        for change in ["INSERT", "UPDATE", "DELETE"] {
            let full = format!(
                "CREATE TRIGGER full_{table}_{change} BEFORE {change} ON {table}
                 BEGIN SELECT RAISE(ABORT, 'the disk is full'); END"
            );
            app.store.lock().execute_batch(&full).unwrap();
        }
    }
}

fn make_room(app: &App, tables: &[&str]) {
    for table in tables {
        for change in ["INSERT", "UPDATE", "DELETE"] {
            let room = format!("DROP TRIGGER full_{table}_{change}");
            app.store.lock().execute_batch(&room).unwrap();
        }
    }
}

fn until(mut is_ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_ready() {
        assert!(start.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn changing_the_clock_gives_no_time_and_takes_none() {
    let (bench, id) = sit("trick-clock", &[]);
    // Here only the difference moves, and not the clock: whoever watches the time would see its end.
    bench.app.stop_labs().unwrap();
    until(|| !bench.app.has_exam_running());
    for hours in [-24, 24, -1, 1, 24 * 365, -24 * 365] {
        let end = deadline(&bench.app, id);
        move_clock(&bench.app, id, hours * HOUR);
        // The end goes with the clock: what is stored is moved, and what is left in truth is not.
        let moved = deadline(&bench.app, id) - end;
        assert!((moved - hours * HOUR).abs() <= 1, "{moved}");
        move_clock(&bench.app, id, -hours * HOUR);
        assert!((deadline(&bench.app, id) - end).abs() <= 1);
    }
    // Many small steps do not add anything up.
    let before = deadline(&bench.app, id);
    for _ in 0..50 {
        exam::change(&bench.app.store, id, |attempt| {
            attempt.state.anchor.as_mut().unwrap().offset += 900;
            Ok(())
        })
        .unwrap();
        exam::change(&bench.app.store, id, |attempt| {
            attempt.state.anchor.as_mut().unwrap().offset -= 900;
            Ok(())
        })
        .unwrap();
    }
    assert!(
        (deadline(&bench.app, id) - before).abs() <= 3,
        "{} {before}",
        deadline(&bench.app, id)
    );
}
/// The clock goes back while the application is closed.
#[test]
fn the_time_does_not_go_back_while_it_is_closed() {
    let (bench, id) = sit("trick-closed", &[]);
    exam::change(&bench.app.store, id, |attempt| {
        let anchor = attempt.state.anchor.as_mut().unwrap();
        anchor.run = "another".into();
        // Seen for the last time an hour later than now.
        anchor.seen += HOUR;
        attempt.state.deadline = Some(now() + HOUR + 600);
        Ok(())
    })
    .unwrap();
    let left = deadline(&bench.app, id) - now();
    assert!((590..=600).contains(&left), "{left}");
}

#[test]
fn an_exam_ends_when_the_disk_has_room_again() {
    let (bench, id) = sit("trick-full", &[]);
    let app = &bench.app;
    exam::change(&app.store, id, |attempt| {
        attempt.state.deadline = Some(now() + 1);
        Ok(())
    })
    .unwrap();
    app.store
        .lock()
        .execute_batch("PRAGMA query_only = 1")
        .unwrap();
    thread::sleep(Duration::from_secs(3));
    assert!(app.has_exam_running());
    app.store
        .lock()
        .execute_batch("PRAGMA query_only = 0")
        .unwrap();
    until(|| exam::clock(&app.store, id).unwrap().is_none());
    wait(app);
}

/// Whoever has no room left has to open the application to make some.
#[test]
fn a_full_disk_does_not_keep_the_application_closed() {
    let (bench, id) = sit("trick-full-closed", &[]);
    let tables = ["attempts", "activity"];
    let mut app = bench.app.clone();
    // However the exam was, and in the middle of something.
    for phase in [
        Phase::Ready,
        Phase::Paused,
        Phase::Resting,
        Phase::Running,
        Phase::Grading,
    ] {
        app.stop_labs().unwrap();
        until(|| !app.has_exam_running());
        exam::change(&app.store, id, |attempt| {
            let state = &mut attempt.state;
            state.phase = phase;
            state.deadline = None;
            state.left = Some(600);
            state.rested = (phase == Phase::Resting).then(|| now() + 600);
            // It waited for its machines.
            state.held = (phase == Phase::Running).then(now);
            Ok(())
        })
        .unwrap();
        Task::start(&app.store, &app.events, "refresh", "");
        fill(&app, &tables);
        app = reopen(&bench.folder, &bench.fake, &bench.desk);
        app.go_on_with_exam().unwrap();
        wait(&app);
        let clock = || exam::clock(&app.store, id).unwrap().unwrap();
        assert_eq!(clock().phase, phase);
        make_room(&app, &tables);
        // Once there is room, the clock goes on by itself.
        until(|| clock().held.is_none());
    }
    app.hand_in(id).unwrap();
    until(|| exam::clock(&app.store, id).unwrap().is_none());
    wait(&app);
}

/// The disk fills up while a machine is got ready, and nothing can be done until there is room.
#[test]
fn a_full_disk_takes_no_time_from_the_clock_that_it_stopped() {
    let (bench, id) = sit("trick-full-held", &[]);
    let app = &bench.app;
    let look = || exam::clock(&app.store, id).unwrap().unwrap();
    let left = deadline(app, id) - now();
    bench.fake.state().silent = true;
    app.restart_task(id).unwrap();
    until(|| look().held.is_some() && look().deadline.is_none());
    fill(app, &["attempts"]);
    bench.fake.state().silent = false;
    until(|| !app.is_busy());
    thread::sleep(Duration::from_secs(6));
    assert!(look().held.is_some());
    make_room(app, &["attempts"]);
    until(|| look().held.is_none());
    let lost = left - (deadline(app, id) - now());
    assert!((0..=3).contains(&lost), "{lost}");
}

#[test]
fn an_exam_that_a_full_disk_did_not_let_forget_can_be_discarded() {
    let bench = bench("trick-full-preparing");
    let id = bench
        .app
        .open_exam(&bench.key, "accounts", "es", None)
        .unwrap();
    wait(&bench.app);
    bench.app.stop_labs().unwrap();
    // The disk filled up with its machines.
    exam::change(&bench.app.store, id, |attempt| {
        attempt.state.phase = Phase::Preparing;
        Ok(())
    })
    .unwrap();
    let tables = ["attempts", "activity"];
    fill(&bench.app, &tables);
    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    app.go_on_with_exam().unwrap();
    assert!(exam::open(&app.store).unwrap().is_some());
    make_room(&app, &tables);
    app.discard_exam(id).unwrap();
    wait(&app);
    assert!(exam::open(&app.store).unwrap().is_none());
    assert!(bench.fake.state().machines.is_empty());
}

#[test]
fn an_exam_that_is_discarded_while_it_is_looked_at_is_not_an_error() {
    let bench = bench_with("trick-discard-seen", "paper-exams", &[]);
    let (app, key) = (&bench.app, &bench.key);
    let is_over = AtomicBool::new(false);
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !is_over.load(Ordering::Relaxed) {
                    app.exam(key, "review", "en").unwrap();
                    app.open_exam_summary().unwrap();
                }
            });
        }
        for _ in 0..100 {
            let id = app.open_exam(key, "review", "en", None).unwrap();
            app.discard_exam(id).unwrap();
            wait(app);
        }
        is_over.store(true, Ordering::Relaxed);
    });
}

struct Page(Server);

impl Page {
    fn of(app: &Arc<App>) -> Self {
        Page(Server {
            app: app.clone(),
            port: 1,
            session: "s".into(),
            heartbeat: HEARTBEAT,
        })
    }

    fn ask(&self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let cookie = format!("{}=s", self.0.cookie());
        let response = self.0.respond(&Request {
            method: method.into(),
            path: path.split('/').map(str::to_string).collect(),
            query: vec![("language".into(), "es".into())],
            headers: [
                ("Host", "127.0.0.1:1"),
                ("Origin", "http://127.0.0.1:1"),
                ("Cookie", cookie.as_str()),
            ]
            .map(|(a, b)| (a.into(), b.into()))
            .to_vec(),
            content: body.to_string().into_bytes().into(),
        });
        let Body::Whole(content) = response.body else {
            panic!()
        };
        (response.status, serde_json::from_slice(&content).unwrap())
    }
}

#[test]
fn the_answers_cannot_be_looked_up_during_the_exam() {
    let bench = bench("trick-answers");
    bench.open("create-group");
    let practice = bench.grade("create-group")["id"].as_i64().unwrap();
    let app = &bench.app;
    let sit = || {
        let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
        wait(app);
        app.begin_exam(id, false, 0).unwrap();
        wait(app);
        id
    };
    let first = sit();
    app.hand_in(first).unwrap();
    until(|| exam::clock(&app.store, first).unwrap().is_none());
    wait(app);
    let page = Page::of(app);
    let paths = [
        format!("api/attempts/{practice}"),
        format!("api/attempts/{first}"),
        "api/backup".to_string(),
    ];
    for path in &paths {
        assert_eq!(page.ask("GET", path, &Value::Null).0, 200, "{path}");
    }
    let second = sit();
    for path in &paths {
        assert_eq!(
            page.ask("GET", path, &Value::Null).1["error"],
            "exam-open",
            "{path}"
        );
    }
    let own = page.ask("GET", &format!("api/attempts/{second}"), &Value::Null);
    assert_eq!((own.0, &own.1["phase"]), (200, &json!("running")));
    let text = own.1["item"].to_string();
    assert!(
        !text.contains("solution") && !text.contains("hints"),
        "{text}"
    );
    // The page of the exercise also has what was corrected in its lab.
    let exercise = format!("api/certifications/{}/exercises/create-group", bench.key);
    let shown = page.ask("GET", &exercise, &Value::Null);
    assert_eq!((shown.0, &shown.1["attempt"]), (200, &Value::Null));
    let lab = shown.1["lab"]["id"].as_str().unwrap();
    assert_eq!(app.grade(lab).unwrap_err().code, Code::ExamOpen);
}

/// The number of an attempt that is forgotten is given to the next one, with its page still open.
#[test]
fn a_page_does_nothing_to_the_attempt_that_took_its_number() {
    let bench = bench("trick-number");
    let page = Page::of(&bench.app);
    let shown = |path: &str| {
        let (status, view) = page.ask("GET", path, &Value::Null);
        assert_eq!(status, 200, "{path}: {view}");
        view
    };
    let refused = |old: &Value, method: &str, action: &str, body: Value| {
        let mut body = body;
        body["code"] = old["code"].clone();
        let path = format!("api/attempts/{}{action}", old["id"]);
        let (_, answer) = page.ask(method, &path, &body);
        assert_eq!(answer["error"], "not-found", "{method} {action}: {answer}");
    };
    let sent = |view: &Value| {
        (
            view["id"].clone(),
            view["code"].as_str().unwrap().to_string(),
        )
    };

    let exercise = format!("api/certifications/{}/exercises/create-group", bench.key);
    bench.open("create-group");
    let old = shown(&exercise)["attempt"].clone();
    bench.open("create-group");
    let new = shown(&exercise)["attempt"].clone();
    assert!(
        old["id"] == new["id"] && sent(&old) != sent(&new),
        "{old} {new}"
    );
    refused(&old, "POST", "/hint", json!({}));
    refused(&old, "POST", "/answers", json!({ "answer": { "a": "b" } }));
    refused(&old, "POST", "/review", json!({ "checked": [] }));
    let answers = json!({ "answer": {}, "code": new["code"] });
    let path = format!("api/attempts/{}/answers", new["id"]);
    assert_eq!(page.ask("POST", &path, &answers).0, 200);

    let exam = format!("api/certifications/{}/exams/accounts", bench.key);
    let prepare = || {
        page.ask("POST", &exam, &json!({}));
        wait(&bench.app);
        shown(&exam)["open"].clone()
    };
    let old = prepare();
    let path = format!("api/attempts/{}", old["id"]);
    let discarded = page.ask("DELETE", &path, &json!({ "code": old["code"] }));
    assert_eq!(discarded.0, 200, "{}", discarded.1);
    wait(&bench.app);
    let new = prepare();
    assert!(
        old["id"] == new["id"] && sent(&old) != sent(&new),
        "{old} {new}"
    );
    refused(&old, "DELETE", "", json!({}));
    refused(&old, "POST", "/start", json!({}));
    let start = json!({ "code": new["code"] });
    assert_eq!(page.ask("POST", &format!("{path}/start"), &start).0, 200);
    wait(&bench.app);
    for action in [
        "cut", "visit", "answers", "marks", "go-on", "restore", "pause", "resume", "finish",
        "give-up", "review",
    ] {
        refused(
            &old,
            "POST",
            &format!("/{action}"),
            json!({ "position": 1 }),
        );
    }
    let view = shown(&path);
    assert_eq!(sent(&view), sent(&new));
    assert_eq!(
        (&view["phase"], &view["position"]),
        (&json!("running"), &json!(0))
    );
}

#[test]
fn beginning_twice_changes_nothing() {
    let bench = bench_with("trick-twice", "single-server", &[OFFLINE]);
    let app = &bench.app;
    let id = app.open_exam(&bench.key, "accounts", "es", None).unwrap();
    wait(app);
    let has_begun = || app.exam(&bench.key, "accounts", "es").unwrap()["begun"].clone();
    assert_eq!(has_begun(), false);
    app.begin_exam(id, true, 0).unwrap();
    // While the first task is being opened.
    let again = app.begin_exam(id, false, 100);
    assert!(again.is_err());
    wait(app);
    assert!(app.begin_exam(id, false, 100).is_err());
    let state = exam::read(&app.store, id).unwrap().state;
    assert!(state.whole_computer && state.extra == 0);
    // Its page does not offer it.
    assert_eq!(has_begun(), true);
    assert!(bench.desk.is_cut.load(Ordering::Relaxed));
    app.hand_in(id).unwrap();
    assert!(!bench.desk.is_cut.load(Ordering::Relaxed));
    until(|| exam::clock(&app.store, id).unwrap().is_none());
    wait(app);
}

fn offline(name: &str) -> (Bench, i64) {
    let bench = bench_with(name, "single-server", &[OFFLINE]);
    let id = bench
        .app
        .open_exam(&bench.key, "accounts", "es", None)
        .unwrap();
    wait(&bench.app);
    (bench, id)
}

/// The question of the system can stay open for minutes, and the time goes on.
#[test]
fn internet_is_not_cut_for_an_exam_that_ends_while_it_is_asked() {
    let (bench, id) = offline("trick-cut-late");
    let (app, desk) = (&bench.app, &bench.desk);
    app.begin_exam(id, true, 0).unwrap();
    wait(app);
    // As when the application is opened again, without what cut it.
    desk.is_cut.store(false, Ordering::Relaxed);
    let asked = desk.asked.load(Ordering::Relaxed);
    thread::scope(|scope| {
        let cut = scope.spawn(|| app.cut_again(id));
        until(|| desk.asked.load(Ordering::Relaxed) > asked);
        app.hand_in(id).unwrap();
        assert_eq!(cut.join().unwrap().unwrap_err().code, Code::NotFound);
    });
    assert!(!desk.is_cut.load(Ordering::Relaxed));
    until(|| exam::clock(&app.store, id).unwrap().is_none());
    wait(app);
}

/// A task that is being got ready stops the clock, but the exam goes on.
#[test]
fn internet_is_cut_although_the_clock_is_stopped_meanwhile() {
    let (bench, id) = offline("trick-cut-held");
    let (app, desk) = (&bench.app, &bench.desk);
    app.begin_exam(id, true, 0).unwrap();
    wait(app);
    desk.is_cut.store(false, Ordering::Relaxed);
    let asked = desk.asked.load(Ordering::Relaxed);
    thread::scope(|scope| {
        let cut = scope.spawn(|| app.cut_again(id));
        until(|| desk.asked.load(Ordering::Relaxed) > asked);
        exam::change(&app.store, id, Attempt::hold).unwrap();
        cut.join().unwrap().unwrap();
    });
    assert!(desk.is_cut.load(Ordering::Relaxed));
}

#[test]
fn an_exam_that_does_not_get_to_begin_gives_internet_back() {
    let (bench, id) = offline("trick-cut-early");
    let (app, desk) = (&bench.app, &bench.desk);
    let asked = desk.asked.load(Ordering::Relaxed);
    fill(app, &["attempts"]);
    let _ = app.begin_exam(id, true, 0);
    wait(app);
    assert_eq!(desk.asked.load(Ordering::Relaxed), asked + 1);
    assert!(!desk.is_cut.load(Ordering::Relaxed));
    make_room(app, &["attempts"]);
    // From another page it is discarded while the learner is asked.
    let asked = desk.asked.load(Ordering::Relaxed);
    thread::scope(|scope| {
        let begun = scope.spawn(|| app.begin_exam(id, true, 0));
        until(|| desk.asked.load(Ordering::Relaxed) > asked);
        app.discard_exam(id).unwrap();
        assert!(begun.join().unwrap().is_err());
    });
    wait(app);
    assert!(!desk.is_cut.load(Ordering::Relaxed));
    assert!(exam::open(&app.store).unwrap().is_none());
    bench.assert_nothing_left();
}

/// Everything that a page can ask, with anything inside, in each phase.
#[test]
fn no_request_breaks_an_exam() {
    let (bench, id) = sit(
        "trick-requests",
        &[(
            "certifications/single-server/exams/accounts.toml",
            "feedback = \"full\"",
            "feedback = \"full\"\nnavigation = \"forward-only\"",
        )],
    );
    let page = Page::of(&bench.app);
    let code = bench.app.exam_attempt(id).unwrap()["code"].clone();
    let odd = [
        json!(null),
        json!(-1),
        json!(0),
        json!(1),
        json!(3),
        json!(u64::MAX),
        json!(1.5),
        json!("0"),
        json!([]),
        json!({}),
    ];
    let mut asked = 0;
    for action in [
        "start", "cut", "visit", "answers", "marks", "go-on", "pause", "resume", "review",
        "nothing", "a/b",
    ] {
        for value in &odd {
            for body in [
                value.clone(),
                json!({ "position": value }),
                json!({ "position": value, "answer": value, "marked": true }),
                json!({ "checked": value }),
                json!({ "extra": value, "whole-computer": value }),
            ] {
                // Going on for real is what the rest of the tests do.
                if action == "visit" && body["position"] == 1 {
                    continue;
                }
                let mut body = body;
                if body.is_object() {
                    body["code"] = code.clone();
                }
                let (status, answer) =
                    page.ask("POST", &format!("api/attempts/{id}/{action}"), &body);
                assert!(status < 500, "{action} {body}: {status} {answer}");
                asked += 1;
            }
        }
    }
    for other in ["-1", "0", "99999", "x", "99999999999999999999"] {
        for method in ["GET", "POST", "PUT", "DELETE", "PATCH", ""] {
            for path in [
                format!("api/attempts/{other}"),
                format!("api/labs/{other}"),
                format!("api/images/{other}"),
                format!("api/certifications/{other}"),
                format!("api/backups/{other}"),
                format!("api/connections/{other}"),
            ] {
                let (status, answer) = page.ask(method, &path, &json!({}));
                assert!(status < 500, "{method} {path}: {status} {answer}");
                asked += 1;
            }
        }
    }
    println!("{asked} requests");
    let view = bench.app.exam_attempt(id).unwrap();
    assert_eq!(
        (&view["phase"], &view["position"]),
        (&json!("running"), &json!(0))
    );
    bench.app.hand_in(id).unwrap();
    until(|| exam::clock(&bench.app.store, id).unwrap().is_none());
    wait(&bench.app);
}
