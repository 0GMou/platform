//! Many things asked at once, as with several pages open or a learner who does not wait.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::machines::bench;
use common::wait;
use platform::labs::lab;
use platform::routes::{HEARTBEAT, Server};
use platform::{exam, paths};
use serde_json::{Value, json};
use web_server::{Body, Request};

#[test]
fn asking_for_everything_at_once_leaves_nothing_wrong() {
    let seconds = std::env::var("CROWD_SECONDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(6);
    static PANICS: AtomicUsize = AtomicUsize::new(0);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        PANICS.fetch_add(1, Ordering::Relaxed);
        usual(info);
    }));
    let bench = bench("crowd");
    let (app, key) = (&bench.app, &bench.key);
    let server = Server {
        app: app.clone(),
        port: 1,
        session: "s".into(),
        heartbeat: HEARTBEAT,
    };
    let cookie = format!("{}=s", server.cookie());
    let ask = |method: &str, path: &str, body: Value| {
        let response = server.respond(&Request {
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
        (
            response.status,
            serde_json::from_slice::<Value>(&content).unwrap(),
        )
    };
    let (asked, done, failed) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    let start = Instant::now();
    thread::scope(|scope| {
        for _ in 0..12 {
            scope.spawn(|| {
                while start.elapsed() < Duration::from_secs(seconds) {
                    let dice = u64::from_le_bytes(paths::random_bytes());
                    let pick = |all: &[&str]| all[(dice >> 8) as usize % all.len()].to_string();
                    let labs = ask("GET", "api/labs", json!({})).1;
                    let lab = labs["labs"][0].clone();
                    let id = lab["id"].as_str().unwrap_or("none").to_string();
                    let point = lab["points"][0]["id"]
                        .as_str()
                        .unwrap_or("none")
                        .to_string();
                    let open = ask("GET", "api/exam", json!({})).1["id"]
                        .as_i64()
                        .unwrap_or(0);
                    let attempt = ask("GET", &format!("api/attempts/{open}"), json!({})).1;
                    let code = &attempt["code"];
                    let exercise =
                        pick(&["create-group", "create-user", "share-folder", "delete-user"]);
                    let position = (dice >> 16) % 4;
                    let (method, path, body) = match dice % 24 {
                        0..=2 => (
                            "POST",
                            format!("api/certifications/{key}/exercises/{exercise}"),
                            json!({}),
                        ),
                        3 => ("POST", format!("api/labs/{id}/grade"), json!({})),
                        4 => (
                            "POST",
                            format!("api/labs/{id}/power"),
                            json!({ "power": pick(&["on", "off", "saved", "restart"]) }),
                        ),
                        5 => (
                            "POST",
                            format!("api/labs/{id}/points"),
                            json!({ "title": "one" }),
                        ),
                        6 => ("POST", format!("api/labs/{id}/points/{point}"), json!({})),
                        7 => ("DELETE", format!("api/labs/{id}/points/{point}"), json!({})),
                        8 => ("DELETE", format!("api/labs/{id}"), json!({})),
                        9 | 10 => (
                            "POST",
                            format!("api/certifications/{key}/exams/accounts"),
                            json!({}),
                        ),
                        11 | 12 => (
                            "POST",
                            format!("api/attempts/{open}/start"),
                            json!({ "extra": 50, "code": code }),
                        ),
                        13..=15 => (
                            "POST",
                            format!("api/attempts/{open}/visit"),
                            json!({ "position": position, "code": code }),
                        ),
                        16 => (
                            "POST",
                            format!("api/attempts/{open}/restore"),
                            json!({ "code": code }),
                        ),
                        17 if dice >> 60 == 0 => (
                            "POST",
                            format!("api/attempts/{open}/finish"),
                            json!({ "code": code }),
                        ),
                        18 => (
                            "DELETE",
                            format!("api/attempts/{open}"),
                            json!({ "code": code }),
                        ),
                        19 => (
                            "POST",
                            "api/cancel".into(),
                            json!({ "place": lab["place"].as_str().unwrap_or("x") }),
                        ),
                        20 => ("GET", format!("api/attempts/{open}"), json!({})),
                        21 => (
                            "GET",
                            format!("api/certifications/{key}/exercises/{exercise}"),
                            json!({}),
                        ),
                        22 => (
                            "POST",
                            format!("api/certifications/{key}/install"),
                            json!({}),
                        ),
                        _ => ("GET", "api/progress".into(), json!({})),
                    };
                    let (status, answer) = ask(method, &path, body);
                    asked.fetch_add(1, Ordering::Relaxed);
                    match status {
                        200 => done.fetch_add(1, Ordering::Relaxed),
                        500.. => {
                            println!("{method} {path}: {status} {answer}");
                            failed.fetch_add(1, Ordering::Relaxed)
                        }
                        _ => 0,
                    };
                }
            });
        }
    });
    wait(app);
    println!("{asked:?} asked, {done:?} done, {failed:?} failed, {PANICS:?} panics");
    let activity = platform::activity::list(&app.store).unwrap();
    let mut problems = std::collections::BTreeMap::<String, usize>::new();
    for task in &activity {
        if task["state"] != "done" {
            *problems
                .entry(format!(
                    "{} {} {}",
                    task["kind"],
                    task["problem"],
                    task["log"].as_str().unwrap().lines().last().unwrap_or("")
                ))
                .or_default() += 1;
        }
    }
    println!("{} operations, {problems:#?}", activity.len());
    // Whatever is left can be ended as always.
    if let Some(open) = exam::open(&app.store).unwrap() {
        match exam::read(&app.store, open.id).unwrap().state.phase {
            exam::Phase::Ready => app.discard_exam(open.id).unwrap(),
            // Even one whose grading was cancelled, which waits for the learner to ask for it again.
            _ => app.hand_in(open.id).unwrap(),
        }
        while exam::open(&app.store).unwrap().is_some() {
            thread::sleep(Duration::from_millis(5));
            assert!(start.elapsed() < Duration::from_secs(seconds + 20));
        }
        wait(app);
    }
    for lab in lab::all(&app.paths).unwrap() {
        app.delete_lab(&lab.id).unwrap();
        wait(app);
    }
    bench.assert_nothing_left();
    assert_eq!(
        (failed.into_inner(), PANICS.load(Ordering::Relaxed)),
        (0, 0)
    );
}
