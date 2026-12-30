//! What is left when the application is killed in the worst moment, whichever that is.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::machines::{Bench, Desk, Fake, bench, bench_with, reopen_with};
use common::{PATIENCE, copy, wait};
use platform::app::App;
use platform::exam::{self, Phase};
use platform::labs::environments::Environments;
use platform::labs::lab;
use serde_json::{Value, json};

/// How everything was in a moment.
struct Moment {
    name: String,
    folder: PathBuf,
    fake: Fake,
    /// Points that the learner has to get in the first task, whatever happens.
    points: Option<f64>,
}

/// Keeps how everything is before and after each change in the machines.
#[derive(Clone, Default)]
struct Camera {
    moments: Arc<Mutex<Vec<Moment>>>,
    points: Arc<Mutex<Option<f64>>>,
    step: Arc<Mutex<String>>,
}

impl Camera {
    fn film(&self, bench: &Bench) {
        let (camera, fake) = (self.clone(), bench.fake.clone());
        let (app, folder) = (Arc::downgrade(&bench.app), bench.folder.clone());
        bench.fake.state().moment = Some(Arc::new(move |name| {
            let Some(app) = app.upgrade() else { return };
            // Nobody writes in the data meanwhile.
            let _data = app.store.lock();
            let mut moments = camera.moments.lock().unwrap();
            let number = moments.len();
            let target = folder.join(format!("moment-{number}"));
            copy(&folder.join("app"), &target.join("app"));
            let _ = fs::remove_file(target.join("app/data/data.sqlite-shm"));
            moments.push(Moment {
                name: format!("{number} {} {name}", camera.step.lock().unwrap()),
                folder: target,
                fake: fake.copy(),
                points: *camera.points.lock().unwrap(),
            });
        }));
    }

    fn step(&self, app: &App, name: &str) {
        wait(app);
        *self.step.lock().unwrap() = name.into();
    }

    /// Opens the application again from each of the moments.
    fn check(&self, bench: &Bench) {
        wait(&bench.app);
        bench.fake.state().moment = None;
        let moments = std::mem::take(&mut *self.moments.lock().unwrap());
        assert!(moments.len() > 20, "{}", moments.len());
        let next = AtomicUsize::new(0);
        let wrong = Mutex::new(BTreeMap::new());
        thread::scope(|scope| {
            for _ in 0..16 {
                scope.spawn(|| {
                    while let Some(moment) = moments.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let tried = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            recover(moment, &bench.key)
                        }));
                        if let Err(panic) = tried {
                            let text = panic.downcast_ref::<String>().cloned();
                            let text = text.or_else(|| {
                                panic.downcast_ref::<&str>().map(|text| text.to_string())
                            });
                            wrong.lock().unwrap().insert(moment.name.clone(), text);
                        }
                        let _ = fs::remove_dir_all(&moment.folder);
                    }
                });
            }
        });
        println!("{} moments", moments.len());
        let wrong = wrong.into_inner().unwrap();
        assert!(
            wrong.is_empty(),
            "{} of {}: {wrong:#?}",
            wrong.len(),
            moments.len()
        );
    }
}

fn until(app: &App, mut is_ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_ready() {
        assert!(
            start.elapsed() < PATIENCE,
            "it does not finish: {:?}",
            platform::activity::list(&app.store)
                .unwrap()
                .into_iter()
                .take(2)
                .collect::<Vec<_>>()
        );
        thread::sleep(Duration::from_millis(5));
    }
    wait(app);
}

fn reopen(folder: &Path, fake: &Fake) -> Arc<App> {
    reopen_with(
        folder,
        Environments::new(vec![Arc::new(fake.clone())]),
        &Desk::default(),
    )
}

fn recover(moment: &Moment, key: &str) {
    let fake = &moment.fake;
    let app = reopen(&moment.folder, fake);
    app.finish_labs().unwrap();
    app.go_on_with_exam().unwrap();
    wait(&app);
    let labs = lab::all(&app.paths).unwrap();
    assert!(labs.iter().all(|lab| lab.complete), "a lab is left halfway");
    for name in fake.names() {
        assert!(
            labs.iter().any(|lab| name.starts_with(&lab.prefix())),
            "nobody has {name}"
        );
    }
    for lab in &labs {
        for machine in lab.names() {
            assert!(
                fake.names().iter().any(|name| name == machine),
                "{machine} is missing"
            );
        }
    }
    if let Some(open) = exam::open(&app.store).unwrap() {
        end_exam(&app, open.id, moment);
    }
    for lab in labs.iter().filter(|lab| lab.exam.is_none()) {
        for action in ["grade", "create-group", "create-user", "delete"] {
            match action {
                // Going back to a point before the exercise had already begun.
                "grade" if lab.current.is_none() || lab.unsettled.is_some() => continue,
                "grade" => app.grade(&lab.id).unwrap(),
                "delete" => app.delete_lab(&lab.id).unwrap(),
                id => app.open_exercise(key, id, "es", None, false).unwrap(),
            }
            wait(&app);
            let view = app.exercise(key, "create-group", "es").unwrap();
            assert!(view["problem"].is_null(), "{action}: {}", view["problem"]);
        }
    }
    let left = fake.names();
    assert!(left.is_empty(), "{left:?}");
}

fn end_exam(app: &Arc<App>, id: i64, moment: &Moment) {
    let view = app.exam_attempt(id).unwrap();
    let phase = view["phase"].clone();
    if phase == "ready" {
        app.begin_exam(id, false, 0).unwrap();
        wait(app);
    }
    if phase == "paused" {
        // If its machines were still on, they are being saved by themselves.
        until(app, || app.resume_exam(id).is_ok());
    }
    if phase != "grading" {
        for position in (0..view["total"].as_u64().unwrap() as usize).rev() {
            // Its machines are being turned on by themselves, and meanwhile the clock is stopped.
            until(app, || app.visit_exam(id, position, false).is_ok());
            let view = app.exam_attempt(id).unwrap();
            assert!(view["problem"].is_null(), "{}", view["problem"]);
            assert_eq!(view["phase"], "running");
            assert_eq!(view["task"], view["item"]["id"]);
        }
        app.hand_in(id).unwrap();
    }
    until(app, || {
        let view = app.exam_attempt(id).unwrap();
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view["phase"] == json!(Phase::Done)
    });
    let result = app.exam_attempt(id).unwrap()["result"].clone();
    if let Some(points) = moment.points {
        assert_eq!(
            result["items"][0]["points"], points,
            "{phase}: {}",
            result["items"][0]
        );
    }
}

fn value(app: &App, id: i64, name: &str) -> String {
    let scenarios = exam::read(&app.store, id).unwrap().content["values"].clone();
    let groups = scenarios.as_object().unwrap().values();
    let mut groups = groups.flat_map(|groups| groups.as_object().unwrap().values());
    let group: &Value = groups.find(|group| group[name].is_string()).unwrap();
    group[name].as_str().unwrap().to_string()
}

#[test]
fn practice_goes_on_after_being_killed_in_any_moment() {
    let bench = bench("killed-practice");
    let (app, camera) = (&bench.app, Camera::default());
    camera.film(&bench);
    camera.step(app, "make");
    bench.open("create-group");
    camera.step(app, "grade");
    bench.grade("create-group");
    bench
        .fake
        .learner(&format!("groupadd {}", bench.value("team")));
    bench.grade("create-group");
    let lab = bench.lab();
    camera.step(app, "point");
    app.save_point(&lab, "mine").unwrap();
    camera.step(app, "next");
    bench.open("create-user");
    let point = bench.labs()[0]["points"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    camera.step(app, "back");
    app.restore_point(&lab, &point).unwrap();
    for power in ["saved", "on", "off", "on", "restart"] {
        camera.step(app, power);
        app.change_power(&lab, power).unwrap();
    }
    camera.step(app, "forget point");
    app.remove_point(&lab, &point).unwrap();
    camera.step(app, "again");
    bench.open("create-group");
    camera.step(app, "delete");
    app.delete_lab(&lab).unwrap();
    camera.check(&bench);
}

fn sit(name: &str, certification: &str, exam: &str, changes: &[(&str, &str, &str)]) {
    let bench = bench_with(name, certification, changes);
    let (app, camera) = (&bench.app, Camera::default());
    camera.film(&bench);
    camera.step(app, "prepare");
    let id = app.open_exam(&bench.key, exam, "es", None).unwrap();
    camera.step(app, "begin");
    app.begin_exam(id, false, 0).unwrap();
    wait(app);
    if certification == "single-server" {
        let team = value(app, id, "team");
        bench.fake.learner(&format!("groupadd {team}"));
        *camera.points.lock().unwrap() = Some(1.0);
    }
    for position in [1, 0, 2] {
        camera.step(app, &format!("visit {position}"));
        app.visit_exam(id, position, false).unwrap();
    }
    camera.step(app, "restart");
    app.restart_task(id).unwrap();
    if app.exam_attempt(id).unwrap()["rules"]["pausable"] == true {
        camera.step(app, "pause");
        app.pause_exam(id).unwrap();
        camera.step(app, "resume");
        app.resume_exam(id).unwrap();
    }
    camera.step(app, "hand in");
    app.hand_in(id).unwrap();
    until(app, || {
        let problem = app.exam_attempt(id).unwrap()["problem"].clone();
        assert!(problem.is_null(), "{problem}");
        exam::clock(&app.store, id).unwrap().is_none()
    });
    camera.check(&bench);
}

#[test]
fn an_exam_goes_on_after_being_killed_in_any_moment() {
    sit("killed-exam", "single-server", "accounts", &[]);
}

#[test]
fn an_exam_with_pauses_goes_on_after_being_killed_in_any_moment() {
    let pausable = (
        "certifications/single-server/exams/accounts.toml",
        "feedback = \"full\"",
        "feedback = \"full\"\npausable = true",
    );
    sit("killed-pause", "single-server", "accounts", &[pausable]);
}

#[test]
fn an_exam_of_several_machines_goes_on_after_being_killed_in_any_moment() {
    let published = "certifications/small-network/checks/published.toml";
    // Nobody is going to do what is asked, so there is nothing to wait for.
    let impatient = [
        (
            "certifications/small-network/exercises/name-server.toml",
            ", retry-seconds = 30",
            "",
        ),
        (published, "retry-seconds = 30\n", ""),
        (published, "retry-seconds = 30\n", ""),
    ];
    sit("killed-network", "small-network", "network", &impatient);
}
