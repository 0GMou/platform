//! The labs with machines that only exist in memory, so that they can be tested on any computer.
//! `real.rs` does it with real ones.

mod common;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

use common::machines::{
    ACCOUNT, APPLIED, Bench, Fake, IMAGE, Inside, Lag, NETWORK, ROUTER, SERVER, START, Space,
    WRITTEN, bench, bench_with, bench_with_account, bench_with_routers, bench_with_windows, disc,
    reopen, reopen_with, small_disk,
};
use common::{bring, wait};
use platform::app::App;
use platform::error::Code;
use platform::labs::cml::{self, Cml};
use platform::labs::environments::Environments;
use platform::labs::images;
use platform::labs::lab::{Card, Lab};
use platform::labs::provider::{Power, Provider};
use platform::paths::Paths;
use platform::program::guard;
use platform::system::keys::Secret;
use platform::{activity, backup, exercise, install};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[test]
fn an_exercise_is_made_solved_graded_and_deleted() {
    let bench = bench("exercise");
    let before = bench.exercise("create-user");
    assert_eq!(before["plan"]["apply"], json!(["Crear un grupo"]));
    assert_eq!(before["needs"]["memory-mib"], 512);
    assert_eq!(before["needs"]["download-mib"], 0);
    assert!(before["attempt"].is_null() && before["lab"].is_null());
    // What it asks can already be read, without what nobody knows yet.
    let asks = |view: &Value| view["asks"]["statement"].as_str().unwrap().to_string();
    assert!(asks(&before).contains("…") && !asks(&before).contains("{{"));
    assert_eq!(before["asks"]["whole"], false);

    let view = bench.open("create-user");
    assert!(view["asks"].is_null());
    let other = bench.exercise("create-group");
    assert!(asks(&other).contains(&bench.value("team")) && other["asks"]["whole"] == true);
    let statement = view["attempt"]["statement"].as_str().unwrap();
    assert!(statement.contains(&bench.value("user")) && !statement.contains("{{"));
    assert_eq!(view["lab"]["machines"][0]["power"], "on");
    assert_eq!(view["lab"]["done"], json!(["Crear un grupo"]));
    // The hints come one by one, and the solution after them.
    let attempt = view["attempt"]["id"].as_i64().unwrap();
    assert_eq!(view["attempt"]["hints"], json!([]));
    for (hints, has_solution) in [(1, false), (2, false), (2, true)] {
        platform::exercise::hint(&bench.app.store, attempt).unwrap();
        let view = bench.exercise("create-user")["attempt"].clone();
        assert_eq!(view["hints"].as_array().unwrap().len(), hints);
        assert_eq!(view["solution"].is_string(), has_solution);
    }

    assert_eq!(bench.state("create-user"), "new");
    let failed = bench.grade("create-user");
    assert_eq!(failed["points"], 0.0);
    assert_eq!(
        failed["objectives"][0]["result"]["reasons"][0]["property"],
        "exists"
    );
    assert_eq!(bench.state("create-user"), "failed");
    bench.create_user();
    let passed = bench.grade("create-user");
    // One of the points is for using the program that the exercise asks for.
    assert_eq!(
        (&passed["points"], &passed["maximum"]),
        (&json!(4.0), &json!(4.0))
    );
    assert_eq!(bench.state("create-user"), "passed");

    let done = activity::list(&bench.app.store).unwrap();
    assert!(done.iter().all(|task| task["state"] == "done"), "{done:?}");
    bench.app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
    assert_eq!(bench.state("create-user"), "passed");
    let image = bench.app.labs().unwrap()["images"][0].clone();
    assert_eq!(
        (&image["title"], &image["used"], &image["is-own"]),
        (&json!("Small"), &json!(false), &json!(false))
    );
    bench.remove_image();
    assert_eq!(bench.app.labs().unwrap()["images"], json!([]));
}

#[test]
fn what_is_found_out_is_written_and_graded_with_the_machines() {
    let bench = bench_with("written", "single-server", &[WRITTEN]);
    let view = bench.open("create-user");
    let asks = |view: &Value| -> Vec<_> {
        let objectives = view["objectives"].as_array().unwrap().iter();
        objectives.map(|one| one["asks"] == true).collect()
    };
    assert_eq!(asks(&view["attempt"]), [false, true, false]);
    let id = view["attempt"]["id"].as_i64().unwrap();
    let write = |answer: Value| exercise::answer(&bench.app.store, id, &answer);
    for wrong in [json!({ "user": "x" }), json!({ "member": 1 }), json!("x")] {
        assert_eq!(write(wrong).unwrap_err().code, Code::InvalidRequest);
    }

    // Everything is done in the machine, but nothing is written.
    bench.create_user();
    let reasons = |view: &Value| view["objectives"][1]["result"]["reasons"].clone();
    let blank = bench.grade("create-user");
    assert_eq!(blank["points"], 3.0);
    assert_eq!(reasons(&blank)[0]["property"], "unwritten");
    write(json!({ "member": "nobody" })).unwrap();
    let failed = bench.grade("create-user");
    assert_eq!(
        (&failed["points"], &failed["given"]["member"]),
        (&json!(3.0), &json!("nobody"))
    );
    let reason = &reasons(&failed)[0];
    assert_eq!(
        (&reason["property"], &reason["found"], &reason["expected"]),
        (&json!("written"), &json!("nobody"), &json!(""))
    );
    // What was expected is not in anything that the page receives.
    let team = bench.value("team");
    assert!(!failed.to_string().contains(&format!("the {team}")));

    write(json!({ "member": format!("  The  {} ", team.to_uppercase()) })).unwrap();
    assert_eq!(bench.grade("create-user")["points"], 4.0);
    // A page can still show it as it was before it ended.
    let late = write(json!({ "member": "late" }));
    assert_eq!(late.unwrap_err().code, Code::NotFound);
}

#[test]
fn what_an_old_machine_did_not_record_does_not_count() {
    let bench = bench("old");
    bench.open("create-user");
    bench.fake.state().is_old = true;
    bench.create_user();
    let passed = bench.grade("create-user");
    assert_eq!(
        (&passed["points"], &passed["maximum"]),
        (&json!(3.0), &json!(3.0))
    );
    let objectives = passed["objectives"].as_array().unwrap();
    let unknown = objectives.iter().filter(|one| one["supported"] == false);
    let unknown: Vec<_> = unknown.map(|one| &one["result"]).collect();
    assert_eq!(unknown, [&Value::Null]);
    assert_eq!(bench.state("create-user"), "passed");
}

#[test]
fn only_the_programs_that_an_exercise_asks_for_are_recorded() {
    let bench = bench("recorded");
    let recorded = || bench.fake.state().machine("").inside.recorded.clone();
    bench.open("create-group");
    assert_eq!(recorded(), Vec::<Value>::new());
    // A machine that has just started can be slow.
    bench.fake.state().slowness = 60;
    bench.open("create-user");
    assert_eq!(recorded(), ["useradd"]);
}

#[test]
fn what_a_record_does_not_know_is_only_a_failure_of_its_objective() {
    let bench = bench("gap");
    let grade = |has_used: bool, change: &dyn Fn(&mut common::machines::Inside)| {
        bench.open("create-user");
        bench.create_user();
        {
            let mut state = bench.fake.state();
            let inside = &mut state.machine("").inside;
            if !has_used {
                inside.record = Some(Vec::new());
            }
            change(inside);
        }
        let graded = bench.grade("create-user");
        let reason = graded["objectives"][2]["result"]["reasons"][0].clone();
        assert_eq!(graded["maximum"], 4.0, "{graded}");
        (graded["points"].as_f64().unwrap(), reason)
    };
    let turned_off = |inside: &mut common::machines::Inside| inside.gap = json!("audit");
    let (points, reason) = grade(false, &turned_off);
    assert_eq!(points, 3.0);
    assert_eq!(
        (&reason["property"], &reason["found"]),
        (&json!("unrecorded"), &json!("audit"))
    );
    // What is there is enough.
    assert_eq!(grade(true, &turned_off), (4.0, Value::Null));
    // It cannot even say what it knows.
    let (points, reason) = grade(true, &|inside| inside.record = None);
    assert_eq!(points, 3.0);
    assert_eq!(
        (&reason["property"], &reason["found"]),
        (&json!("unrecorded"), &json!("server: there is no record"))
    );
}

#[test]
fn a_program_that_starts_again_while_it_is_asked_is_asked_again() {
    let bench = bench("ended");
    // Beginning its record asks it too.
    bench.fake.state().ends_at = Some("hello");
    bench.open("create-user");
    assert_eq!(bench.fake.state().machine("").inside.recorded, ["useradd"]);
    for asked in ["procedure", "user", "file"] {
        bench.open("create-user");
        bench.create_user();
        bench.fake.state().ends_at = Some(asked);
        let graded = bench.grade("create-user");
        assert!(bench.fake.state().ends_at.is_none(), "{asked}");
        assert_eq!(graded["points"], 4.0, "{asked}: {graded}");
    }
}

#[test]
fn a_server_that_cannot_be_reached_for_a_moment_is_not_a_wrong_answer() {
    let bench = bench("graded-cut");
    for asked in ["procedure", "user", "file"] {
        bench.open("create-user");
        bench.create_user();
        let cut = |times: usize| bench.fake.state().cut_at = Some((asked.into(), times));
        cut(2);
        bench.app.grade(&bench.lab()).unwrap();
        let view = bench.exercise("create-user");
        assert_eq!(view["problem"]["error"], "unreachable", "{asked}: {view}");
        cut(1);
        let graded = bench.grade("create-user");
        assert_eq!(graded["points"], 4.0, "{asked}: {graded}");
    }
}

#[test]
fn a_machine_that_goes_off_while_it_is_graded_is_not_waited_for() {
    let bench = bench("ends-off");
    for asked in ["procedure", "user"] {
        bench.open("create-user");
        {
            let mut state = bench.fake.state();
            (state.ends_at, state.ends_off) = (Some(asked), true);
        }
        let start = Instant::now();
        bench.app.grade(&bench.lab()).unwrap();
        let view = bench.exercise("create-user");
        assert_eq!(view["problem"]["error"], "no-answer", "{asked}: {view}");
        assert!(start.elapsed() < Duration::from_secs(20), "{asked}");
        // The next time it is turned on.
        assert!(bench.grade("create-user")["points"].is_number(), "{asked}");
    }
}

#[test]
fn waiting_for_a_machine_that_does_not_answer_can_be_cancelled() {
    let bench = bench("ends-mute");
    for asked in ["procedure", "user"] {
        bench.open("create-user");
        bench.fake.state().ends_at = Some(asked);
        bench.app.grade(&bench.lab()).unwrap();
        while bench.fake.state().ends_at.is_some() {
            thread::sleep(Duration::from_millis(5));
        }
        bench.fake.state().silent = true;
        let start = Instant::now();
        let place = bench.app.labs().unwrap()["labs"][0]["place"].clone();
        bench.app.cancel(place.as_str().unwrap());
        assert!(
            bench.exercise("create-user")["problem"].is_null(),
            "{asked}"
        );
        assert!(start.elapsed() < Duration::from_secs(10), "{asked}");
        let last = activity::list(&bench.app.store).unwrap().remove(0);
        assert_eq!(last["problem"], "cancelled", "{asked}");
        bench.fake.state().silent = false;
    }
}

#[test]
fn a_limit_that_may_have_been_broken_gives_no_points() {
    let bench = bench_with("limit-gap", "small-network", &[]);
    let grade = || {
        let view = bench.open("name-server");
        let web = view["lab"]["machines"][1]["addresses"]["front"].as_str();
        let host = &bench.app.lab(&bench.lab()).unwrap().values["notice"]["host"];
        let name = format!("echo '{} {host}' >> /etc/hosts", web.unwrap());
        bench.fake.learner_in("-client", &name);
        bench.fake.state().machine("-client").inside.gap = json!("log");
        bench.grade("name-server")
    };
    let unknown = grade();
    assert_eq!(unknown["points"], 0.0, "{unknown}");
    let breach = &unknown["breaches"][0];
    assert_eq!(
        (&breach["machines"], &breach["causes"]),
        (&json!(["client"]), &json!(["log"]))
    );
    assert_eq!(
        unknown["objectives"][0]["result"]["achieved"], true,
        "{unknown}"
    );
}

#[test]
fn what_cannot_be_looked_at_is_only_a_failure_of_its_objective() {
    let bench = bench("endless");
    bench.open("create-user");
    bench.create_user();
    let home = format!("/home/{}", bench.value("user"));
    bench.fake.state().endless = Some(home);
    let failed = bench.grade("create-user");
    // The one with the folder gives two points, and the others are right.
    assert_eq!(
        (&failed["points"], &failed["maximum"]),
        (&json!(2.0), &json!(4.0))
    );
    let reasons = &failed["objectives"][0]["result"]["reasons"];
    assert_eq!(
        (reasons.as_array().unwrap().len(), &reasons[0]["property"]),
        (1, &json!("answer"))
    );
}

#[test]
fn the_exercises_of_a_scenario_follow_their_order() {
    let bench = bench("order");
    let first = bench.open("create-user");
    let lab = bench.lab();
    let statement = first["attempt"]["statement"].clone();
    // What is not finished is taken back before another one.
    bench.create_user();
    let plan = bench.exercise("delete-user")["plan"].clone();
    assert_eq!(plan["abandons"], "Crear un usuario");
    bench.open("delete-user");
    assert_eq!(bench.lab(), lab);
    bench
        .fake
        .learner(&format!("userdel -r {}", bench.value("user")));
    let attempt = bench.grade("delete-user");
    assert_eq!(attempt["points"], attempt["maximum"]);

    // The user existed before, so the lab starts from the beginning with the same values.
    assert_eq!(bench.exercise("create-user")["plan"]["again"], true);
    let again = bench.open("create-user");
    assert_ne!(bench.lab(), lab);
    assert_eq!(again["attempt"]["statement"], statement);
    assert_eq!(bench.fake.state().machines.len(), 1);

    // An old attempt can be repeated with its values, but not in another version.
    bench.grade("create-user");
    let id = again["attempt"]["id"].as_i64().unwrap();
    bench.app.delete_lab(&bench.lab()).unwrap();
    wait(&bench.app);
    bench.ask("create-user", Some(id));
    assert_eq!(
        bench.exercise("create-user")["attempt"]["statement"],
        statement
    );
    bench.catalog.publish_later("single-server");
    bench.app.refresh().unwrap();
    wait(&bench.app);
    bring(&bench.app, &bench.key);
    let other = bench
        .app
        .open_exercise(&bench.key, "create-user", "es", Some(id), false);
    assert_eq!(other.unwrap_err().code, Code::OtherVersion);
}

/// As in Oracle, where it would be waited for until the time ended.
#[test]
fn a_machine_that_only_seems_to_be_on_is_turned_off_and_on() {
    let bench = bench("lost");
    bench.open("create-user");
    bench.create_user();
    let starts = {
        let mut state = bench.fake.state();
        state.without_own_stop = true;
        let machine = state.machine("");
        machine.is_mute = true;
        machine.starts
    };
    assert_eq!(bench.grade("create-user")["points"], 4.0);
    assert_eq!(bench.fake.state().machine("").starts, starts + 1);
}

#[test]
fn a_lab_goes_back_to_its_points() {
    let bench = bench("points");
    let view = bench.open("create-user");
    let (lab, attempt) = (bench.lab(), &view["attempt"]["id"]);
    bench.app.save_point(&lab, "Before").unwrap();
    bench.create_user();
    assert_eq!(bench.grade("create-user")["points"], 4.0);
    let point = bench.labs()[0]["points"][0].clone();
    assert_eq!(point["title"], "Before");
    let id = point["id"].as_str().unwrap();
    bench.app.restore_point(&lab, id).unwrap();
    // The attempt that was right has ended, and this goes on in another one.
    let view = bench.exercise("create-user");
    assert_ne!(&view["attempt"]["id"], attempt);
    assert_eq!(bench.grade("create-user")["points"], 0.0);
    let kept = || {
        let state = bench.fake.state();
        state.machines.values().next().unwrap().points.len()
    };
    // Its own start is used again, which that point needs too: an environment can admit few of them.
    bench.open("create-user");
    assert_eq!(kept(), 2);
    bench.app.remove_point(&lab, id).unwrap();
    assert_eq!(bench.labs()[0]["points"], json!([]));

    // Starting again also goes back, and does not gather points that nobody will use.
    for _ in 0..3 {
        bench.create_user();
        bench.open("create-user");
        assert_eq!(bench.grade("create-user")["points"], 0.0);
    }
    assert_eq!(kept(), 1);
}

#[test]
fn machines_without_room_for_their_disks_say_so_and_go_on_when_there_is() {
    let bench = bench("full-disk");
    bench.open("create-user");
    bench.create_user();
    let lab = bench.lab();
    let starts = || bench.fake.state().machine("").starts;
    let before = starts();
    let change = |wanted: &str| {
        bench.app.change_power(&lab, wanted).unwrap();
        bench.labs()[0]["problem"]["error"].clone()
    };
    assert!(change("saved").is_null());
    bench.fake.state().is_full = true;
    let start = Instant::now();
    assert_eq!(change("on"), "not-enough-disk");
    assert!(start.elapsed() < Duration::from_secs(30));

    // Its clock stopped with it.
    let clocks = || bench.fake.state().machine("").inside.clocks;
    assert_eq!(clocks(), 0);
    bench.fake.state().is_full = false;
    assert!(change("on").is_null());
    assert_eq!((starts(), clocks()), (before, 1));
    assert_eq!(bench.grade("create-user")["points"], 4.0);

    // Turning it off would lose what it has in its memory, also when it is asked again.
    assert!(change("saved").is_null());
    bench.fake.state().is_full = true;
    let power = || bench.fake.state().machine("").power;
    for _ in 0..2 {
        assert_eq!(change("off"), "not-enough-disk");
        assert_eq!(power(), Power::Moving);
    }
    bench.fake.state().is_full = false;
    assert!(change("off").is_null());
    assert_eq!((power(), starts()), (Power::Off, before));
}

#[test]
fn going_back_that_is_refused_is_not_done_later() {
    let bench = bench("held-point");
    bench.open("create-user");
    let lab = bench.lab();
    bench.app.save_point(&lab, "Before").unwrap();
    bench.create_user();
    let point = bench.labs()[0]["points"][0]["id"].clone();
    bench.fake.state().is_held = true;
    let problem = || bench.labs()[0]["problem"]["error"].clone();
    bench
        .app
        .restore_point(&lab, point.as_str().unwrap())
        .unwrap();
    assert_eq!(problem(), "disk-in-use");
    bench.fake.state().is_held = false;
    for wanted in ["off", "on"] {
        bench.app.change_power(&lab, wanted).unwrap();
        assert!(problem().is_null());
    }
    assert_eq!(bench.labs()[0]["points"].as_array().unwrap().len(), 1);
    assert_eq!(bench.grade("create-user")["points"], 4.0);
}

#[test]
fn machines_whose_memory_cannot_come_back_go_on_from_their_disks() {
    let bench = bench("lost-memory");
    bench.open("create-user");
    bench.create_user();
    let lab = bench.lab();
    bench.app.save_point(&lab, "Done").unwrap();
    let point = bench.labs()[0]["points"][0]["id"].clone();
    let after = |power: Power| {
        let view = bench.labs().remove(0);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        assert_eq!(bench.fake.state().machine("").power, power);
    };
    let change = |wanted: &str| bench.app.change_power(&lab, wanted).unwrap();
    let go_back = || {
        let point = point.as_str().unwrap();
        bench.app.restore_point(&lab, point).unwrap();
    };
    let problem = || bench.labs()[0]["problem"]["error"].clone();

    // Something else that fails now can go well later, and then nothing is lost.
    let starts = || bench.fake.state().machine("").starts;
    let before = starts();
    bench.fake.state().is_copying = true;
    go_back();
    assert_eq!(problem(), "hypervisor");
    bench.fake.state().is_copying = false;
    change("on");
    after(Power::On);
    assert_eq!(starts(), before);
    bench.fake.state().loses_memory = true;

    // Only the learner decides to lose what was not written yet.
    change("saved");
    after(Power::Saved);
    change("on");
    assert_eq!(problem(), "lost-memory");
    change("off");
    after(Power::Off);
    change("on");
    after(Power::On);
    change("saved");
    after(Power::Saved);
    change("restart");
    after(Power::On);

    // Nor is there another way out if nobody knows why it fails.
    change("saved");
    after(Power::Saved);
    bench.fake.state().is_copying = true;
    change("off");
    after(Power::Off);
    bench.fake.state().is_copying = false;
    change("on");
    after(Power::On);

    // A point also has what there was in their memory.
    go_back();
    after(Power::On);
    let last = activity::list(&bench.app.store).unwrap().remove(0);
    assert!(last["log"].as_str().unwrap().contains("from its disk"));
    assert_eq!(bench.grade("create-user")["points"], 4.0);
    bench.open("create-user");
    after(Power::On);
    assert_eq!(bench.grade("create-user")["points"], 0.0);
}

/// The number of an attempt that is forgotten is given to the next one.
#[test]
fn a_point_does_not_take_the_attempt_of_another_exercise() {
    let bench = bench("points-another");
    let first = bench.open("create-group")["attempt"].clone();
    let lab = bench.lab();
    bench.app.save_point(&lab, "First").unwrap();
    let point = bench.labs()[0]["points"][0]["id"].clone();
    let second = bench.open("create-user")["attempt"].clone();
    assert_eq!(first["id"], second["id"]);

    bench
        .app
        .restore_point(&lab, point.as_str().unwrap())
        .unwrap();
    let view = bench.exercise("create-group");
    assert_eq!(view["attempt"]["title"], first["title"]);
    let groupadd = format!("groupadd {}", bench.value("team"));
    bench.fake.learner(&groupadd);
    assert!(bench.grade("create-group")["finished"].is_i64());
    let states = ["create-group", "create-user"].map(|id| bench.state(id));
    assert_eq!(states, ["passed", "new"]);
}

/// The labs are not in the copies, so they refer to attempts that are no longer there.
#[test]
fn a_lab_does_not_take_the_attempt_of_another_one_after_restoring_a_copy() {
    let bench = bench("copy-another");
    let copy = backup::export(&bench.app.store).unwrap();
    let attempt = |id: &str| bench.exercise(id)["attempt"].clone();
    let open = |id: &str| bench.open(id)["lab"]["id"].as_str().unwrap().to_string();
    for is_deleted in [true, false] {
        let lab = open("create-group");
        let number = attempt("create-group")["id"].clone();
        bench.app.import(&copy).unwrap();
        let other = open("mount-disk");
        let own = attempt("mount-disk");
        assert_eq!(own["id"], number);

        // Nothing is shown, graded nor closed in the attempt of the other lab.
        assert!(attempt("create-group").is_null());
        match is_deleted {
            true => bench.app.delete_lab(&lab).unwrap(),
            false => {
                bench.app.grade(&lab).unwrap();
                let graded = attempt("create-group");
                assert!(graded["graded"].is_i64() && graded["id"] != number);
                bench.open("create-group");
            }
        }
        assert_eq!(attempt("mount-disk"), own);
        assert_eq!(bench.state("mount-disk"), "new");
        bench.app.delete_lab(&other).unwrap();
        wait(&bench.app);
    }
}

#[test]
fn what_was_written_at_a_point_comes_back_with_it() {
    let bench = bench_with("points-written", "single-server", &[WRITTEN]);
    let id = |view: &Value| view["attempt"]["id"].as_i64().unwrap();
    let write = |view: &Value, text: &str| {
        let answers = json!({ "member": text });
        exercise::answer(&bench.app.store, id(view), &answers).unwrap();
    };
    let before = bench.open("create-user");
    let found = format!("the {}", bench.value("team"));
    write(&before, &found);
    bench.create_user();
    let lab = bench.lab();
    bench.app.save_point(&lab, "Written").unwrap();
    let point = bench.labs()[0]["points"][0]["id"].clone();
    let go_back = || {
        let point = point.as_str().unwrap();
        bench.app.restore_point(&lab, point).unwrap();
        let view = bench.exercise("create-user");
        (view["attempt"]["given"]["member"].clone(), view)
    };

    // The attempt ends, so it goes on in another one.
    assert_eq!(bench.grade("create-user")["points"], 4.0);
    let (written, after) = go_back();
    assert_ne!(id(&before), id(&after));
    assert_eq!(written, json!(found));
    // It is not that of the last attempt, but what there was then.
    write(&after, "nobody");
    bench.open("share-folder");
    assert_eq!(go_back().0, json!(found));

    // A copy without the attempt, restored in the meantime.
    write(&go_back().1, "nobody");
    let forget = "DELETE FROM attempts";
    bench.app.store.lock().execute(forget, ()).unwrap();
    assert_eq!(go_back().0, json!(found));

    // The application is killed while it goes back, and ends it in the next start.
    bench.app.store.lock().execute(forget, ()).unwrap();
    go_back_alone(&bench);
    bench.app.finish_labs().unwrap();
    let view = bench.exercise("create-user");
    assert_eq!(view["attempt"]["given"]["member"], json!(found));
}

#[test]
fn what_fails_leaves_nothing() {
    let bench = bench("failures");
    let fails = |expected: Code| {
        bench.ask("create-user", None);
        let view = bench.exercise("create-user");
        let problem = &view["problem"];
        assert_eq!(problem["error"], expected.name(), "{problem}");
        assert!(view["asks"]["statement"].is_string());
        bench.assert_nothing_left();
    };
    // Less than the declared minimum and what the computer needs.
    bench.fake.state().memory_mib = Some(1024 + 511);
    fails(Code::NotEnoughMemory);
    bench.fake.state().memory_mib = None;
    bench.remove_image();
    fails(Code::Offline);
    bench.place_image();

    bench.fake.state().silent = true;
    bench.ask("create-user", None);
    while bench.fake.state().machines.is_empty() {
        thread::sleep(Duration::from_millis(5));
    }
    let place = bench.app.labs().unwrap()["labs"][0]["place"].clone();
    bench.app.cancel(place.as_str().unwrap());
    // The learner has asked for it, so it is not shown as a problem.
    assert!(bench.exercise("create-user")["problem"].is_null());
    let last = activity::list(&bench.app.store).unwrap().remove(0);
    assert_eq!(last["problem"], "cancelled");
    bench.assert_nothing_left();
}

#[test]
fn erasing_leaves_no_labs_and_no_images() {
    let bench = bench("erase");
    bench.open("create-user");
    assert!(!bench.fake.names().is_empty());
    bench.app.erase().unwrap();
    bench.assert_nothing_left();
    assert_eq!(bench.app.labs().unwrap()["images"], json!([]));
}

#[test]
fn what_cannot_be_deleted_is_not_forgotten_when_erasing() {
    let bench = bench("erase-fails");
    bench.open("create-user");
    bench.fake.state().is_unreachable = true;
    let failed = bench.app.erase().unwrap_err();
    assert_eq!(failed.code, Code::LabsExist);
    assert_ne!(bench.app.labs().unwrap()["images"], json!([]));
    bench.fake.state().is_unreachable = false;
    bench.app.erase().unwrap();
    bench.assert_nothing_left();
}

/// One that has lost its record says nowhere what it has.
#[test]
fn nothing_is_erased_while_nobody_answers_for_a_lab_without_a_record() {
    let losses: [fn(&Path); 2] = [
        |record| fs::write(record, "{").unwrap(),
        |record| fs::remove_file(record).unwrap(),
    ];
    for (name, lose) in ["erase-damaged", "erase-without"].iter().zip(losses) {
        let mut bench = bench(name);
        bench.open("create-user");
        lose(&bench.app.paths.labs.join(bench.lab()).join("lab.json"));
        bench.fake.state().is_missing = true;
        bench.app = reopen(&bench.folder, &bench.fake, &bench.desk);
        assert_eq!(bench.labs(), Vec::<Value>::new());
        assert_eq!(bench.app.erase().unwrap_err().code, Code::Unreachable);
        assert_ne!(bench.app.labs().unwrap()["images"], json!([]));
        bench.fake.state().is_missing = false;
        bench.app.erase().unwrap();
        bench.assert_nothing_left();
    }
}

#[test]
fn a_lab_is_deleted_although_there_is_no_answer_at_first() {
    let bench = bench("delete-late");
    let delete = |misses: usize| {
        let lab = bench.lab();
        bench.fake.state().misses = misses;
        bench.app.delete_lab(&lab).unwrap();
        wait(&bench.app);
    };
    bench.open("create-user");
    delete(2);
    bench.assert_nothing_left();
    // Nothing is waited for from who never answers.
    bench.open("create-user");
    delete(usize::MAX);
    assert_eq!(bench.labs()[0]["problem"]["error"], "unreachable");
    delete(0);
    bench.assert_nothing_left();
    // Nor for whoever has the server to take a lock away.
    bench.open("create-user");
    bench.fake.state().is_locked = true;
    let start = Instant::now();
    delete(0);
    assert!(start.elapsed() < Duration::from_secs(20));
    assert_eq!(bench.labs()[0]["problem"]["error"], "proxmox-lock");
    bench.fake.state().is_locked = false;
    delete(0);
    bench.assert_nothing_left();
}

#[test]
fn a_lab_is_deleted_although_there_is_no_room_to_write() {
    let bench = bench("delete-full");
    bench.open("create-user");
    let lab = bench.lab();
    // Its record is written there before taking the place of the one that there is.
    let folder = bench.folder.join("app/labs").join(&lab);
    fs::create_dir(folder.join("lab.partial")).unwrap();
    let full =
        "CREATE TRIGGER full BEFORE INSERT ON activity BEGIN SELECT RAISE(ABORT, 'full'); END";
    bench.app.store.lock().execute_batch(full).unwrap();
    bench.app.delete_lab(&lab).unwrap();
    bench.assert_nothing_left();
}

#[test]
fn an_operation_ends_although_the_old_ones_cannot_be_forgotten() {
    let bench = bench("activity-full");
    let store = &bench.app.store;
    let full = "
        INSERT INTO activity (kind, subject, state, log, started_at)
            WITH RECURSIVE number(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM number WHERE n < 300)
            SELECT 'refresh', '', 'done', '', 0 FROM number;
        CREATE TRIGGER full BEFORE DELETE ON activity BEGIN SELECT RAISE(ABORT, 'full'); END";
    store.lock().execute_batch(full).unwrap();
    activity::Task::start(store, &bench.app.events, "refresh", "").finish(&Ok(()));
    let all = activity::list(store).unwrap();
    assert!(all.iter().all(|task| task["state"] == "done"));
}

#[test]
fn a_new_machine_that_does_not_answer_is_made_again() {
    let bench = bench("mute");
    bench.fake.state().mute = 1;
    let view = bench.open("create-user");
    let lab = &view["lab"];
    assert_eq!(
        (&lab["complete"], &view["problem"]),
        (&json!(true), &Value::Null)
    );
    let labs = bench.app.labs().unwrap()["labs"].clone();
    assert_eq!(labs.as_array().unwrap().len(), 1);
    assert_eq!(bench.fake.state().machines.len(), 1);
    // It says that it happened, and what the machine said of that start.
    let last = activity::list(&bench.app.store).unwrap().remove(0);
    let log = last["log"].as_str().unwrap();
    assert!(
        log.contains("the first start") && log.contains("id of"),
        "{log}"
    );

    // The machines of the learner are never made again.
    let id = lab["id"].clone();
    bench.app.change_power(id.as_str().unwrap(), "off").unwrap();
    wait(&bench.app);
    bench.fake.state().silent = true;
    bench.app.change_power(id.as_str().unwrap(), "on").unwrap();
    thread::sleep(Duration::from_secs(3));
    bench.fake.state().silent = false;
    wait(&bench.app);
    assert_eq!(bench.app.labs().unwrap()["labs"][0]["id"], id);
}

#[test]
fn a_value_is_read_as_it_is_wherever_a_statement_has_it() {
    let bench = bench_with("signs", "rigging", &[]);
    let view = bench.open("copy-signs");
    let statement = view["attempt"]["statement"].as_str().unwrap();
    let shown = [
        "a*b*c",
        "_d_ __e__",
        "x|y",
        "&lt;b&gt;z&lt;/b&gt;",
        "p&amp;q &amp;amp;",
        "f`g",
    ];
    for value in shown {
        assert!(statement.contains(&format!("<td>{value}</td>")), "{value}");
        let code = format!("<code>{value}</code>");
        assert!(statement.contains(&code), "{value}");
        // In the sentence and in the block too.
        assert_eq!(statement.matches(value).count(), 4, "{value}");
    }
    let block = format!("{}\n</code></pre>", shown.join("\n"));
    assert!(statement.contains(&block), "{statement}");
}

#[test]
fn a_start_that_does_not_end_is_tried_once_more_without_losing_anything() {
    let bench = bench_with("hangs", "small-network", &[]);
    bench.open("publish-notice");
    let log = || activity::list(&bench.app.store).unwrap()[0]["log"].to_string();
    bench
        .fake
        .learner_in("-web", "systemctl enable --now web.service");

    // By itself, when restarting to grade.
    bench.fake.state().machine("-web").hangs = 1;
    let passed = bench.grade("publish-notice");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    assert!(log().contains("turned off and on") && log().contains("the first start"));

    // Because of what the learner has done: it does not come back the second time either.
    bench.fake.state().machine("-web").hangs = 2;
    let lost = bench.grade("publish-notice");
    let reason = &lost["objectives"][0]["result"]["reasons"][0];
    assert_eq!(reason["machine"], "web", "{lost}");
    assert_eq!(reason["property"], "reboot", "{lost}");
    bench.fake.state().machine("-web").is_mute = false;

    // Also when turning it on. One that was saved keeps its memory, whatever happens.
    let lab = bench.app.labs().unwrap()["labs"][0]["id"].clone();
    let power = |wanted: &str| {
        bench
            .app
            .change_power(lab.as_str().unwrap(), wanted)
            .unwrap();
        wait(&bench.app);
        assert!(bench.exercise("publish-notice")["problem"].is_null());
    };
    power("off");
    bench.fake.state().machine("-web").hangs = 1;
    power("on");
    assert!(log().contains("turned off and on"));
    power("saved");
    let starts = bench.fake.state().machine("-web").starts;
    bench.fake.state().silent = true;
    bench.app.change_power(lab.as_str().unwrap(), "on").unwrap();
    thread::sleep(Duration::from_secs(3));
    bench.fake.state().silent = false;
    wait(&bench.app);
    assert_eq!(bench.fake.state().machine("-web").starts, starts);
}

#[test]
fn those_that_do_not_start_are_waited_for_at_once() {
    let bench = bench_with("pair", START, &[]);
    bench.open("repair-pair");
    for machine in ["-server", "-backup"] {
        bench.fake.state().machine(machine).hangs = 9;
    }
    let failed = bench.grade("repair-pair");
    assert_eq!(failed["points"], 0.0, "{failed}");
    for (index, machine) in ["server", "backup"].into_iter().enumerate() {
        let reason = &failed["objectives"][index]["result"]["reasons"][0];
        assert_eq!(reason["machine"], machine, "{failed}");
    }
    // Both were turned on for the last time at once, not one after the other was given up.
    let mut state = bench.fake.state();
    let [server, backup] = ["-server", "-backup"].map(|name| state.machine(name).started);
    let apart = server.max(backup) - server.min(backup);
    assert!(apart < Duration::from_secs(2), "{apart:?}");
}

#[test]
fn a_start_is_repaired_with_only_the_console() {
    let bench = bench_with("console", START, &[]);
    let machine = |view: &Value| view["lab"]["machines"][0].clone();
    let view = bench.open("recover-root");
    let key = bench.app.lab(&bench.lab()).unwrap().values["keys"]["key"].clone();
    let shown = machine(&view);
    // Nobody enters in another way.
    assert!(shown["console"].as_str().unwrap().contains("--console"));
    assert!(shown["access"].is_null(), "{shown}");
    assert_eq!(shown["power"], "on");
    assert!(bench.fake.state().machine("").inside.is_closed);
    assert_eq!(bench.grade("recover-root")["points"], 0.0);

    // The button of the machine, in the middle of what it was doing.
    let starts = bench.fake.state().machine("").starts;
    let press = |id: &str| bench.app.press_power(&bench.lab(), id);
    press("server").unwrap();
    assert!(bench.exercise("recover-root")["problem"].is_null());
    assert_eq!(bench.fake.state().machine("").starts, starts + 1);
    assert_eq!(press("other").unwrap_err().code, Code::InvalidRequest);

    // Once it is repaired, it is a machine as any other.
    bench
        .fake
        .at_console(&format!("echo 'root:{key}' | chpasswd"));
    let passed = bench.grade("recover-root");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    assert!(!bench.fake.state().machine("").inside.is_closed);
    let shown = machine(&bench.exercise("recover-root"));
    assert!(shown["console"].is_null() && shown["access"].is_string());
    assert_eq!(press("server").unwrap_err().code, Code::InvalidRequest);

    // One that does not start is what the exercise leaves, and is not a failure of the application.
    bench.open("repair-mounts");
    assert!(bench.fake.state().machine("").is_mute);
    let failed = bench.grade("repair-mounts");
    assert_eq!(failed["points"], 0.0, "{failed}");
    bench.fake.at_console("sed -i '/archive/d' /etc/fstab");
    // A start can also not end by itself, and that is not because of the learner.
    bench.fake.state().machine("").hangs = 1;
    let passed = bench.grade("repair-mounts");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");

    let other = bench_with("no-console", START, &[]);
    other.fake.state().without_console = true;
    let view = other
        .app
        .exercise(&other.key, "recover-root", "es")
        .unwrap();
    assert_eq!(view["problems"], json!(["console"]));
}

#[test]
fn a_machine_is_entered_from_a_folder_with_any_name() {
    let bench = bench("access at 50% off");
    bench.open("create-user");
    let folder = bench.app.paths.labs.join(bench.lab());
    let output = Command::new("ssh")
        .arg("-F")
        .arg(folder.join("ssh"))
        .args(["-o", "ProxyCommand=none", "-o", "HostName=127.0.0.1"])
        .args(["-p", "1", "server"])
        .output()
        .unwrap();
    // It has understood its settings, but nobody listens there.
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("connect to host"), "{said}");
}

#[test]
fn opening_it_again_ends_what_was_halfway_and_touches_nothing_else() {
    let bench = bench("recovery");
    bench.open("create-user");
    // Those of another program, and those of another copy of this one.
    let prefix = bench.fake.names()[0].split('-').next().unwrap().to_string();
    for name in ["other", &format!("{prefix}-machine")] {
        bench.fake.state().networks.insert(name.into());
    }
    let labs = bench.folder.join("app/labs");
    let record = labs.join(bench.lab()).join("lab.json");
    bench.app.stop_labs().unwrap();
    let power = |fake: &Fake| fake.state().machines.values().next().unwrap().power;
    assert_eq!(power(&bench.fake), Power::Saved);

    let again = reopen(&bench.folder, &bench.fake, &bench.desk);
    assert_eq!(again.labs().unwrap()["labs"].as_array().unwrap().len(), 1);
    again
        .change_settings(&json!({ "labs-on-close": "keep" }))
        .unwrap();
    let lab = again.labs().unwrap()["labs"][0]["id"].clone();
    again.change_power(lab.as_str().unwrap(), "on").unwrap();
    wait(&again);
    again.stop_labs().unwrap();
    assert_eq!(power(&bench.fake), Power::On);

    let text = fs::read_to_string(&record).unwrap();
    let mut content: Value = serde_json::from_str(&text).unwrap();
    content["complete"] = json!(false);
    fs::write(&record, content.to_string()).unwrap();
    let again = reopen(&bench.folder, &bench.fake, &bench.desk);
    assert_eq!(again.labs().unwrap()["labs"], json!([]));
    assert_eq!(bench.fake.names().len(), 2);
}

#[test]
fn the_guard_stops_the_labs_of_a_killed_run() {
    let bench = bench("guard");
    bench.open("create-user");
    let root = bench.folder.join("app");
    let is = |power: Power| {
        let state = bench.fake.state();
        state.machines.values().all(|made| made.power == power)
    };
    let watch = |heard: &[u8]| {
        let open = |_: &Path| Ok(reopen(&bench.folder, &bench.fake, &bench.desk));
        guard::watch(&root, heard, open).unwrap()
    };
    // One that ended well has already done it, or the learner wanted them on.
    assert!(watch(guard::GOODBYE).contains("ended well"));
    assert!(is(Power::On));
    let end = watch(b"");
    assert!(end.starts_with("done"), "{end}");
    assert!(is(Power::Saved));
}

/// Nobody else would do it until the learner opens the application.
#[test]
fn the_guard_tries_again_when_the_data_cannot_be_opened() {
    let bench = bench("guard-held");
    bench.open("create-user");
    let is_held = Cell::new(true);
    let open = |_: &Path| match is_held.replace(false) {
        true => Err(Code::Files.into()),
        false => Ok(reopen(&bench.folder, &bench.fake, &bench.desk)),
    };
    let end = guard::watch(&bench.folder.join("app"), &b""[..], open).unwrap();
    assert!(end.starts_with("done"), "{end}");
    assert_eq!(bench.fake.state().machine("").power, Power::Saved);
}

#[test]
fn what_this_version_cannot_do_is_known_before() {
    let bench = bench("limits");
    let key = bench.catalog.key("other-environments");
    bring(&bench.app, &key);
    let view = bench.app.certification(&key, "es").unwrap();
    let blocks = view["blocks"].as_array().unwrap().iter();
    let exercises = blocks.flat_map(|block| block["exercises"].as_array().unwrap());
    let mut problems = exercises.flat_map(|exercise| exercise["problems"].as_array().unwrap());
    assert!(problems.any(|problem| problem == "image"));
    let alone = common::open_with(&bench.folder.join("app"), Default::default());
    let view = alone.exercise(&bench.key, "create-user", "es").unwrap();
    assert_eq!(view["problems"], json!(["environment"]));
    let refused = alone.open_exercise(&bench.key, "create-user", "es", None, false);
    let code = refused.map_or_else(
        |error| error.code.name().to_string(),
        |()| {
            wait(&alone);
            let view = alone.exercise(&bench.key, "create-user", "es").unwrap();
            view["problem"]["error"].as_str().unwrap().to_string()
        },
    );
    assert_eq!(code, "not-supported");
}

/// Each lab goes to the first environment that can have it, and stays there.
#[test]
fn several_environments_share_the_work() {
    let mut bench = bench("environments");
    let key = bench.catalog.key("other-environments");
    bench.app.install(&key).unwrap();
    bench.place_image_of(&key, "debian-container");
    let containers = Fake::default();
    containers.state().is_container = true;
    let open = |bench: &mut Bench| {
        let environments: Vec<Arc<dyn Provider>> =
            vec![Arc::new(bench.fake.clone()), Arc::new(containers.clone())];
        bench.app = reopen_with(&bench.folder, Environments::new(environments), &bench.desk);
    };
    open(&mut bench);
    let problems = |bench: &Bench, key: &str, exercise: &str| {
        bench.app.exercise(key, exercise, "es").unwrap()["problems"].clone()
    };
    assert_eq!(problems(&bench, &bench.key, "create-user"), json!([]));
    assert_eq!(problems(&bench, &key, "write-note"), json!([]));
    let exam = bench.app.exam(&key, "note", "es").unwrap();
    assert_eq!(exam["problems"], json!(["exam"]));

    // A computer of its own is preferred, and what only exists as a container goes to the other one.
    let view = bench.open("create-user");
    let first = view["lab"]["id"].as_str().unwrap().to_string();
    assert_eq!(bench.fake.names().len(), 2);
    assert_eq!(containers.names(), Vec::<String>::new());
    bench
        .app
        .open_exercise(&key, "write-note", "es", None, false)
        .unwrap();
    wait(&bench.app);
    let view = bench.app.exercise(&key, "write-note", "es").unwrap();
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    assert_eq!(containers.names().len(), 1);
    let machine = &view["lab"]["machines"][0];
    assert_eq!(machine["access"], "enter it");
    let second = view["lab"]["id"].as_str().unwrap().to_string();
    containers.learner("echo 'Lumen' > /srv/note");
    bench.app.grade(&second).unwrap();
    wait(&bench.app);
    let view = bench.app.exercise(&key, "write-note", "es").unwrap();
    assert_eq!(view["attempt"]["points"], view["attempt"]["maximum"]);

    // One that is not ready does not disturb the others.
    open(&mut bench);
    containers.state().is_missing = true;
    let lab = bench.app.lab(&first).unwrap();
    assert_eq!(lab.environment, "hyper-v");
    assert_eq!(bench.app.lab(&second).unwrap().environment, "container");
    bench.app.change_power(&first, "off").unwrap();
    wait(&bench.app);
    let view = bench.exercise("create-user");
    assert_eq!(view["lab"]["machines"][0]["power"], "off");
    let labs = bench.labs();
    let silent = labs.iter().find(|lab| lab["id"] == *second).unwrap();
    assert_eq!(silent["machines"][0]["power"], "silent");
    containers.state().is_missing = false;
    for lab in [&first, &second] {
        bench.app.delete_lab(lab).unwrap();
        wait(&bench.app);
    }
    assert_eq!(containers.names(), Vec::<String>::new());
    bench.assert_nothing_left();

    // A container has no services nor record, and an exam needs that everything stays as it was.
    let only = Environments::new(vec![Arc::new(containers.clone())]);
    bench.app = reopen_with(&bench.folder, only, &bench.desk);
    assert_eq!(problems(&bench, &key, "write-note"), json!([]));
    assert_ne!(problems(&bench, &bench.key, "create-user"), json!([]));
}

/// An exercise can need another environment. The lab of before stays until there is where to make the
/// new one, and until the learner knows what it costs.
#[test]
fn a_lab_is_not_deleted_for_another_that_cannot_be_made() {
    let mut bench = bench("elsewhere");
    let key = bench.catalog.key("far-harbour");
    bring(&bench.app, &key);
    let content = bench.app.content(&key, "es").unwrap();
    let sources = content.resolved["images"]["anywhere"]["sources"].clone();
    for source in sources.as_array().unwrap() {
        let image = bench.app.paths.images.join(images::id(source, "hyper-v"));
        fs::write(image.with_extension("base"), "disk").unwrap();
        fs::write(image.with_extension("json"), r#"{"title":"Small"}"#).unwrap();
    }
    let containers = Fake::default();
    containers.state().is_container = true;
    let both: Vec<Arc<dyn Provider>> =
        vec![Arc::new(bench.fake.clone()), Arc::new(containers.clone())];
    bench.app = reopen_with(&bench.folder, Environments::new(both), &bench.desk);
    let preferred = json!({ "environment": "container" });
    bench.app.change_settings(&preferred).unwrap();
    let ask = |id: &str| {
        let opened = bench.app.open_exercise(&key, id, "es", None, false);
        opened.unwrap();
        wait(&bench.app);
        bench.app.exercise(&key, id, "es").unwrap()
    };
    let view = ask("hang-notice");
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    assert_eq!(view["lab"]["environment"], "container");
    // The next one cannot go on in it.
    assert_eq!(view["next"], Value::Null);
    let refused = |code: &str| {
        let problem = ask("sound-horn")["problem"].clone();
        assert_eq!(problem["error"], code);
        let now = bench.app.exercise(&key, "hang-notice", "es").unwrap();
        assert_eq!(now["lab"]["id"], view["lab"]["id"]);
        assert_eq!(now["attempt"]["id"], view["attempt"]["id"]);
        assert_eq!(containers.names().len(), 1);
        problem["facts"].clone()
    };

    bench.fake.state().is_missing = true;
    refused("no-containers");
    bench.fake.state().is_missing = false;
    bench.fake.state().account = Some(Space::default());
    let facts = refused("cost-not-accepted");
    // What there was did not cost anything, so nothing has changed.
    assert_eq!(facts["changed"], false);
    bench.fake.state().account = None;
    let view = ask("sound-horn");
    assert_eq!(view["lab"]["environment"], "hyper-v");
    assert_eq!(containers.names(), Vec::<String>::new());
}

#[test]
fn a_lab_is_seen_and_deleted_without_what_made_it() {
    let bench = bench("silent");
    bench.open("create-user");
    let id = bench.lab();
    bench.fake.state().is_missing = true;
    let power = |lab: &Value| lab["machines"][0]["power"].clone();
    assert_eq!(power(&bench.labs()[0]), "silent");
    assert_eq!(power(&bench.exercise("create-user")["lab"]), "silent");
    // The other labs are also asked for to show what has gone wrong.
    bench.app.change_power(&id, "off").unwrap();
    wait(&bench.app);
    let view = bench.exercise("create-user");
    assert_eq!(view["problem"]["error"], Code::NoContainers.name());
    assert_eq!(power(&view["lab"]), "silent");
    // It is no longer installed, so nobody is going to answer.
    bench.fake.state().is_absent = true;
    bench.app.delete_lab(&id).unwrap();
    assert_eq!(bench.labs(), Vec::<Value>::new());
    assert!(!bench.app.paths.labs.join(&id).exists());
}

#[test]
fn it_is_said_whose_processor_cannot_run_a_system() {
    let other = |own: &str, other: &str| {
        let changes = [(IMAGE, own, other)];
        bench_with("processor", "single-server", &changes)
    };
    let bench = other("architecture = \"x86-64\"", "architecture = \"arm64\"");
    let problems = || bench.exercise("create-user")["problems"].clone();
    if cfg!(target_arch = "x86_64") {
        assert_eq!(problems(), json!(["processor"]));
    }
    bench.fake.state().server = Some(1 << 20);
    assert_eq!(problems(), json!(["server-processor"]));
}

#[test]
fn several_machines_are_prepared_restored_and_graded_together() {
    let bench = bench_with("machines", "small-network", &[]);
    let view = bench.open("copy-notice");
    let lab = bench.app.lab(&bench.lab()).unwrap();
    let machines = view["lab"]["machines"].as_array().unwrap();
    let of = |name: &str| -> Vec<Value> {
        machines
            .iter()
            .map(|machine| machine[name].clone())
            .collect()
    };
    assert_eq!(of("id"), ["client", "web", "storage"]);
    assert!(of("power").iter().all(|power| power == "on"));
    assert!(of("internet").iter().all(|internet| internet == false));
    // The learner cannot enter in the last one.
    assert_eq!(
        of("access").iter().map(Value::is_null).collect::<Vec<_>>(),
        [false, false, true]
    );
    let address = |machine: usize, network: &str| machines[machine]["addresses"][network].clone();
    assert_eq!(address(0, "front"), lab.address("client").unwrap());
    assert!(address(0, "back").is_null());
    assert!(address(1, "front").is_string() && address(1, "back").is_string());
    let networks = view["lab"]["networks"].as_array().unwrap();
    let range = networks[0]["cidr"].as_str().unwrap();
    assert!(networks.len() == 2 && range.ends_with("/24"), "{range}");

    let code = lab.values["notice"]["code"].clone();
    let copy = format!("echo 'Notice {code}' > /srv/web/notice.txt");
    bench.fake.learner_in("-web", &copy);
    let passed = bench.grade("copy-notice");
    assert_eq!(passed["points"], passed["maximum"]);
    let view = bench.exercise("copy-notice");
    assert_eq!(view["next"]["id"], "publish-notice");

    // It restarts all of them, and what is lost is only what needs the one that does not come back.
    bench.open("publish-notice");
    bench.fake.state().machine("-web").hangs = 9;
    let lost = bench.grade("publish-notice");
    let reason = &lost["objectives"][0]["result"]["reasons"][0];
    assert_eq!(
        (&lost["points"], &reason["property"]),
        (&json!(0.0), &json!("reboot"))
    );
    {
        let mut state = bench.fake.state();
        let web = state.machine("-web");
        (web.hangs, web.is_mute) = (0, false);
    }
    bench
        .fake
        .learner_in("-web", "systemctl enable --now web.service");
    let passed = bench.grade("publish-notice");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    let reached = bench.fake.state().reached.pop().unwrap();
    assert!(reached.0.ends_with("-client"));
    assert_eq!(reached.1, address(1, "front").as_str().unwrap());

    // They go back together.
    bench.open("name-server");
    let host = &lab.values["notice"]["host"];
    let name = format!("echo '{} {host}' >> /etc/hosts", reached.1);
    bench.fake.learner_in("-client", &name);
    let passed = bench.grade("name-server");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    bench.open("name-server");
    let mut state = bench.fake.state();
    assert_eq!(state.machine("-client").inside.hosts(), "");
    assert!(state.machine("-web").inside.services.contains("web"));
    let points: BTreeSet<_> = state
        .machines
        .values()
        .map(|made| made.points.keys().cloned().collect::<Vec<_>>())
        .collect();
    assert_eq!(points.len(), 1, "{points:?}");
    drop(state);

    bench.app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
    // One in the middle is ready with everything it needs before.
    let view = bench.open("name-server");
    assert_eq!(view["lab"]["done"].as_array().unwrap().len(), 2);
}

const AUTOMATE: &str = "certifications/lighthouse/exercises/automate-beacon.toml";

#[test]
fn what_is_done_by_hand_does_not_count_in_a_clean_machine() {
    let applying =
        |name: &str, command: &str| bench_with(name, "lighthouse", &[(AUTOMATE, APPLIED, command)]);
    let by_hand = |bench: &Bench| {
        let lab = bench.app.lab(&bench.lab()).unwrap();
        let team = lab.values["tower"]["team"].clone();
        bench
            .fake
            .learner_in("-beacon", &format!("groupadd {team}"));
        team
    };
    let bench = applying("clean", "true");
    let view = bench.open("automate-beacon");
    assert_eq!(view["attempt"]["clean"], json!(["beacon"]));
    let team = by_hand(&bench);
    let failed = bench.grade("automate-beacon");
    assert_eq!(failed["points"], 0.0, "{failed}");
    let first = &failed["objectives"][0];
    assert_eq!(first["result"]["reasons"][0]["property"], "exists");
    assert_eq!(first["result"]["reasons"][0]["machine"], "beacon");
    // The advice leads to the lesson.
    assert!(first["advice"].as_str().unwrap().contains("/lessons/lamp"));
    // The learner finds it as it was, and turned on.
    {
        let mut state = bench.fake.state();
        let beacon = state.machine("-beacon");
        assert!(beacon.inside.groups.contains(&team));
        assert_eq!((beacon.power, beacon.points.len()), (Power::On, 1));
    }

    let bench = applying("clean-applied", "groupadd {{var.team}}");
    bench.open("automate-beacon");
    // It would fail in the machine of the learner, where the group is already there.
    by_hand(&bench);
    let graded = bench.grade("automate-beacon");
    assert_eq!(graded["points"], 1.0, "{graded}");

    let bench = applying("clean-failed", "userdel -r nobody");
    bench.open("automate-beacon");
    let failed = bench.grade("automate-beacon");
    for objective in failed["objectives"].as_array().unwrap() {
        let reason = &objective["result"]["reasons"][0];
        assert_eq!(reason["property"], "apply-silent", "{failed}");
        // What went wrong is for the learner, and the command of the author only for the activity.
        assert_eq!(
            (&reason["expected"], &reason["found"]),
            (&json!("0"), &json!("1"))
        );
    }
    let log = activity::list(&bench.app.store).unwrap()[0]["log"].to_string();
    assert!(log.contains("userdel -r nobody"), "{log}");
}

/// The one of the lab can be missing, after restoring a copy.
#[test]
fn grading_in_clean_machines_opens_one_attempt_only() {
    let changes = [(AUTOMATE, APPLIED, "true")];
    let bench = bench_with("clean-attempt", "lighthouse", &changes);
    let count = |sql: &str| -> i64 {
        let connection = bench.app.store.lock();
        connection.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    bench.open("automate-beacon");
    let forget = "DELETE FROM attempts RETURNING id";
    assert!(count(forget) > 0);
    assert!(bench.grade("automate-beacon")["graded"].is_i64());
    assert_eq!(count("SELECT count(*) FROM attempts"), 1);
}

#[test]
fn only_the_clean_machines_go_back_where_that_stops_what_is_running() {
    let clean = "clean = [\"beacon\"]\n";
    let graded = |name: &str, changes: &[(&str, &str, &str)]| {
        let bench = bench_with(name, "lighthouse", changes);
        bench.fake.state().is_forgetful = true;
        let view = bench.open("automate-beacon");
        assert_eq!(view["lab"]["keeps-work"], false);
        // How many points each machine has had, also those that are no longer there.
        let had = |machine: &str| {
            let state = bench.fake.state();
            let names = state.sizes.keys().map(|(name, _)| name);
            names.filter(|name| name.ends_with(machine)).count()
        };
        let before = (had("-control"), had("-beacon"));
        let attempt = bench.grade("automate-beacon");
        assert_eq!(attempt["points"], 1.0, "{attempt}");
        let after = (had("-control"), had("-beacon"));
        let lab = bench.app.lab(&bench.lab()).unwrap();
        assert!(lab.unsettled.is_none());
        let team = lab.values["tower"]["team"].clone();
        let mut state = bench.fake.state();
        for name in ["-control", "-beacon"] {
            assert_eq!(state.machine(name).power, Power::On);
        }
        let is_applied = state.machine("-beacon").inside.groups.contains(&team);
        (after.0 - before.0, after.1 - before.1, is_applied)
    };
    let applied = (AUTOMATE, APPLIED, "groupadd {{var.team}}");
    assert_eq!(graded("clean-running", &[applied]), (0, 1, false));
    // Without any, nothing goes back and what was applied stays.
    let without = [applied, (AUTOMATE, clean, "")];
    assert_eq!(graded("apply-running", &without), (0, 0, true));
}

#[test]
fn a_file_copied_as_the_learner_belongs_to_them() {
    let scenario = "certifications/lighthouse/scenarios/tower.toml";
    let copied = "to = \"/srv/setup/signatures.txt\"";
    let copy = |path: &str, more: &str| {
        let step = "[[prepare]]\nmachine = \"control\"\nfile = \"files/signatures.txt\"";
        format!("{step}\nto = \"{path}\"\n{more}\n")
    };
    let steps = [
        copied.to_string(),
        copy("/srv/own", "as-learner = true"),
        copy("/srv/other", "as-learner = true\nowner = \"daemon\""),
    ];
    let bench = bench_with(
        "copied",
        "lighthouse",
        &[(scenario, copied, &steps.join("\n"))],
    );
    bench.open("automate-beacon");
    let lab = bench.app.lab(&bench.lab()).unwrap();
    let mut state = bench.fake.state();
    let owners = &state.machine("-control").inside.owners;
    assert_eq!(owners["/srv/setup/signatures.txt"], Value::Null);
    assert_eq!(owners["/srv/own"], lab.machines[0].learner);
    assert_eq!(owners["/srv/other"], "daemon");
}

#[test]
fn the_activity_does_not_say_the_values_of_an_exercise() {
    let bench = bench("quiet");
    bench.open("create-user");
    let lab = bench.app.lab(&bench.lab()).unwrap();
    let values = lab.values_for(None);
    assert!(!values.is_empty());
    let log = activity::list(&bench.app.store).unwrap()[0]["log"].to_string();
    for (name, value) in &values {
        assert!(!log.contains(&format!("{name} = {value}")), "{log}");
    }
}

#[test]
fn the_pages_of_a_machine_are_only_of_whoever_can_enter() {
    let bench = bench_with("pages", "lighthouse", &[]);
    let view = bench.open("publish-panel");
    let port = bench.app.lab(&bench.lab()).unwrap().values["tower"]["panel-port"].clone();
    let machines = view["lab"]["machines"].as_array().unwrap();
    assert_eq!(machines[0]["pages"][0]["title"], "El panel");
    assert_eq!(machines[0]["pages"][0]["port"], json!(port));
    assert_eq!(machines[1]["pages"], json!([]));
    let open = |machine: &str, page: &str| bench.app.open_page(&bench.lab(), machine, page);
    let address = open("control", "panel").unwrap()["address"].clone();
    // Not the name with which the application is opened, so its cookies stay out.
    assert!(address.as_str().unwrap().starts_with("http://localhost:"));
    // Nor is it in the other address, to which the page could send the browser.
    let own = address.as_str().unwrap().split([':', '/']).nth(4).unwrap();
    let own = own.parse().unwrap();
    let is_there = |address: IpAddr| TcpStream::connect((address, own)).is_ok();
    if TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok() {
        assert!(is_there(Ipv6Addr::LOCALHOST.into()) && !is_there(Ipv4Addr::LOCALHOST.into()));
    }
    assert_eq!(open("control", "panel").unwrap()["address"], address);
    assert_eq!(open("control", "other").unwrap_err().code, Code::NotFound);
    assert!(open("other", "panel").is_err());
    // Its port does not outlive it.
    bench.app.delete_lab(&bench.lab()).unwrap();
    wait(&bench.app);
    let start = Instant::now();
    while is_there(Ipv6Addr::LOCALHOST.into()) || is_there(Ipv4Addr::LOCALHOST.into()) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "it is still open"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn two_labs_share_the_memory_and_none_goes_below_its_minimum() {
    let more = ("ideal = 1024", "ideal = 4096");
    let bench = bench_with("memory", "single-server", &[(SERVER, more.0, more.1)]);
    let other = bench.catalog.key("small-network");
    bring(&bench.app, &other);
    let memory = |lab: usize| {
        bench.labs()[lab]["machines"][0]["memory-mib"]
            .as_u64()
            .unwrap()
    };
    let total = |bench: &Bench| -> u64 {
        let state = bench.fake.state();
        state.machines.values().map(|made| made.memory_mib).sum()
    };
    bench.fake.state().used_mib = 300;

    // Alone it has the most that it takes. The other one receives what it needs, and not less.
    bench.fake.state().memory_mib = Some(1024 + 4096 + 100);
    bench.open("create-user");
    assert_eq!(memory(0), 4096);
    bench.open("mount-disk");
    assert_eq!(bench.labs().len(), 2);
    assert_eq!(total(&bench), 4096 + 100);
    assert!(
        bench
            .fake
            .state()
            .machines
            .values()
            .all(|made| made.least_mib >= 512)
    );

    // One that uses it does not give it up. Nothing changes, and it says what is missing.
    bench.fake.state().used_mib = 3000;
    let open = || {
        let asked = bench
            .app
            .open_exercise(&other, "copy-notice", "es", None, false);
        asked.unwrap();
        wait(&bench.app);
        bench.app.exercise(&other, "copy-notice", "es").unwrap()
    };
    let view = open();
    let problem = &view["problem"];
    assert_eq!(problem["error"], "not-enough-memory");
    assert_eq!(problem["facts"]["needed"], 3 * 512);
    assert!(problem["facts"]["free"].as_u64().unwrap() < 3 * 512);
    let on = problem["labs"].as_array().unwrap();
    assert_eq!(on.len(), 2);
    assert_eq!((bench.labs().len(), total(&bench)), (2, 4096 + 100));

    // Saving one leaves room, and the problem is no longer true.
    let large = on.iter().max_by_key(|lab| lab["memory-mib"].as_u64());
    let large = large.unwrap()["id"].as_str().unwrap();
    bench.fake.state().used_mib = 300;
    bench.app.change_power(large, "saved").unwrap();
    wait(&bench.app);
    let view = bench.app.exercise(&other, "copy-notice", "es").unwrap();
    assert!(view["problem"].is_null());
    let view = open();
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    // The saved one has kept only what it needs, but now nobody has it.
    bench.fake.state().used_mib = 3000;
    bench.app.change_power(large, "on").unwrap();
    let labs = bench.labs();
    let saved = labs.iter().find(|lab| lab["id"] == large).unwrap();
    assert_eq!(saved["problem"]["error"], "not-enough-memory");
    assert_eq!(saved["machines"][0]["power"], "saved");
    assert_eq!(saved["machines"][0]["memory-mib"], 512);
    bench.fake.state().used_mib = 0;
    bench.app.change_power(large, "on").unwrap();
    for lab in bench.labs() {
        assert!(lab["problem"].is_null(), "{}", lab["problem"]);
        let mut machines = lab["machines"].as_array().unwrap().iter();
        assert!(machines.all(|machine| machine["power"] == "on"));
    }
    let state = bench.fake.state();
    assert_eq!(state.machines.len(), 5);
    assert!(state.machines.values().all(|made| made.least_mib >= 512));
}

#[test]
fn an_environment_with_its_own_memory_only_shares_that_one() {
    let mut bench = bench("own-memory");
    let key = bench.catalog.key("other-environments");
    bench.app.install(&key).unwrap();
    bench.place_image_of(&key, "debian-container");
    let containers = Fake::default();
    // Less than what is left for the other programs of the computer and what the lab needs.
    containers.state().is_container = true;
    containers.state().own_mib = Some(1024);
    let environments: Vec<Arc<dyn Provider>> =
        vec![Arc::new(bench.fake.clone()), Arc::new(containers.clone())];
    bench.app = reopen_with(&bench.folder, Environments::new(environments), &bench.desk);
    bench.open("create-user");
    let open = || {
        let asked = bench
            .app
            .open_exercise(&key, "write-note", "es", None, false);
        asked.unwrap();
        wait(&bench.app);
        bench.app.exercise(&key, "write-note", "es").unwrap()
    };
    let view = open();
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    let lab = view["lab"]["id"].as_str().unwrap();
    bench.app.delete_lab(lab).unwrap();
    wait(&bench.app);

    // What the machines of another one have does not help it.
    containers.state().own_mib = Some(100);
    let before = bench.fake.state().free_memory();
    let view = open();
    assert_eq!(view["problem"]["error"], "not-enough-memory");
    let facts = json!({ "needed": 128, "free": 100, "own": "container" });
    assert_eq!(view["problem"]["facts"], facts);
    // So the learner is not asked to save one of those.
    assert_eq!(view["problem"]["labs"], json!([]));
    assert_eq!(bench.fake.state().free_memory(), before);
}

#[test]
fn a_machine_with_others_inside_is_turned_off_where_its_memory_cannot_be_kept() {
    let nested = "id = \"client\"\nnested-virtualization = true";
    let changes = [(NETWORK, "id = \"client\"", nested)];
    let bench = bench_with("nested", "small-network", &changes);
    let (fake, app) = (&bench.fake, &bench.app);
    let powers = || -> Vec<Value> {
        let labs = bench.labs();
        let machines = labs[0]["machines"].as_array().unwrap().iter();
        machines.map(|machine| machine["power"].clone()).collect()
    };
    // The one that has nothing inside is as it was, and the point does not leave the other one off.
    fake.state().server = Some(1);
    bench.place_image();
    bench.open("copy-notice");
    assert_eq!(powers(), ["on", "on", "on"]);
    let id = bench.lab();
    app.save_point(&id, "Mine").unwrap();
    wait(app);
    assert_eq!(powers(), ["on", "on", "on"]);
    app.change_power(&id, "saved").unwrap();
    wait(app);
    assert_eq!(powers(), ["off", "saved", "saved"]);
    app.change_power(&id, "on").unwrap();
    wait(app);
    assert_eq!(powers(), ["on", "on", "on"]);
    let point = bench.labs()[0]["points"][0]["id"].clone();
    app.restore_point(&id, point.as_str().unwrap()).unwrap();
    wait(app);
    assert_eq!(powers(), ["on", "on", "on"]);
    assert_eq!(bench.labs()[0]["problem"], Value::Null);

    // Hyper-V can keep it.
    app.delete_lab(&id).unwrap();
    bench.assert_nothing_left();
    fake.state().server = None;
    bench.open("copy-notice");
    app.change_power(&bench.lab(), "saved").unwrap();
    wait(app);
    assert_eq!(powers(), ["saved", "saved", "saved"]);
}

#[test]
fn a_huge_ideal_memory_leaves_the_computer_comfortable() {
    let change = ("ideal = 1024", "ideal = 1048576");
    let bench = bench_with("huge", "single-server", &[(SERVER, change.0, change.1)]);
    let opened = |free: u64| {
        bench.fake.state().memory_mib = Some(free);
        bench.fake.state().whole_mib = Some(32 * 1024);
        bench.open("create-user");
        let (memory, limit) = {
            let mut state = bench.fake.state();
            let made = state.machine("");
            (made.memory_mib, made.limit_mib)
        };
        bench.app.delete_lab(&bench.lab()).unwrap();
        bench.assert_nothing_left();
        (memory, limit)
    };
    // A quarter of its memory is always left for the other programs of the learner.
    assert_eq!(opened(20 * 1024).0, 12 * 1024);
    // What the lab cannot go without does not wait for that.
    assert_eq!(opened(1024 + 600).0, 512);

    // Where a system sees from its start all that it could have, it is never more than what it can keep
    // account of, nor than what the computer has.
    bench.fake.state().shows_limit = true;
    assert_eq!(opened(20 * 1024), (16 * 512, 16 * 512));
}

#[test]
fn only_a_network_that_asks_for_it_has_internet() {
    let internet = (
        "cidr = \"10.30.0.0/24\"",
        "cidr = \"10.30.0.0/24\"\ninternet = true",
    );
    let bench = bench_with(
        "internet",
        "single-server",
        &[(SERVER, internet.0, internet.1)],
    );
    bench.fake.state().without_internet = true;
    bench.ask("create-user", None);
    let problem = bench.exercise("create-user")["problem"].clone();
    assert_eq!(problem["error"], "no-internet");
    bench.assert_nothing_left();
    bench.fake.state().without_internet = false;
    let view = bench.open("create-user");
    assert_eq!(view["lab"]["machines"][0]["internet"], true);
    assert!(bench.fake.state().machine("").has_internet);
}

#[test]
fn a_router_has_no_more_time_to_start_than_its_image_says() {
    let hurried = (ROUTER, "start-seconds = 180", "start-seconds = 1");
    let bench = bench_with_routers("hurried-router", &[hurried]);
    bench.fake.state().routers = Some(Duration::from_secs(4));
    bench.ask("clear-note", None);
    let problem = bench.exercise("clear-note")["problem"].clone();
    assert_eq!(problem["error"], "no-answer");
    bench.assert_nothing_left();
    // One that starts in time is waited for.
    bench.fake.state().routers = Some(Duration::from_millis(200));
    let view = bench.open("clear-note");
    assert_eq!(view["lab"]["machines"][0]["power"], "on");
}

#[test]
fn a_link_joins_machines_and_gives_them_no_address() {
    let card = "interfaces = [{ network = \"office\", address = \"10.30.0.10\" }]";
    let cards = "interfaces = [{ network = \"cable\" }, { network = \"office\", address = \"10.30.0.10\" }]\n\n[[networks]]\nid = \"cable\"\nkind = \"link\"";
    let bench = bench_with("link", "single-server", &[(SERVER, card, cards)]);
    let view = bench.open("create-user");
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    let machine = &view["lab"]["machines"][0];
    let addresses = json!({ "cable": null, "office": "10.30.0.10" });
    assert_eq!(machine["addresses"], addresses);
    assert_eq!(bench.fake.state().networks.len(), 2);

    // An environment that decides the addresses cannot make it.
    bench.fake.state().is_container = true;
    let problems = bench.exercise("create-user")["problems"].clone();
    let mut problems = problems.as_array().unwrap().iter();
    assert!(problems.any(|problem| problem == "link"));
}

#[test]
fn a_network_of_ipv6_is_only_for_an_environment_that_can_make_it() {
    let changes = [
        (", address = \"10.30.0.10\"", ""),
        ("cidr = \"10.30.0.0/24\"", "cidr = \"fd00:30::/64\""),
    ];
    let changes = changes.map(|(from, to)| (SERVER, from, to));
    let bench = bench_with("ipv6", "single-server", &changes);
    let view = bench.open("create-user");
    let addresses = json!({ "office": "fd00:30::a" });
    assert_eq!(view["lab"]["machines"][0]["addresses"], addresses);

    bench.fake.state().without_ipv6 = true;
    let problems = bench.exercise("create-user")["problems"].clone();
    assert_eq!(problems, json!(["ipv6"]));
}

#[test]
fn a_point_that_was_interrupted_is_forgotten() {
    let bench = bench("pending");
    bench.open("create-user");
    bench.app.save_point(&bench.lab(), "Whole").unwrap();
    wait(&bench.app);
    let record = bench
        .folder
        .join("app/labs")
        .join(bench.lab())
        .join("lab.json");
    let mut content: Value = serde_json::from_str(&fs::read_to_string(&record).unwrap()).unwrap();
    let points = content["points"].as_array_mut().unwrap();
    let mut halfway = points.last().unwrap().clone();
    halfway["id"] = json!("halfway");
    halfway["pending"] = json!(true);
    points.push(halfway);
    fs::write(&record, content.to_string()).unwrap();
    bench
        .fake
        .state()
        .machine("")
        .points
        .insert("halfway".into(), (Inside::default(), false));
    assert_eq!(bench.labs()[0]["points"].as_array().unwrap().len(), 1);
    bench.grade("create-user");
    assert!(
        !bench
            .fake
            .state()
            .machine("")
            .points
            .contains_key("halfway")
    );
    assert_eq!(bench.app.lab(&bench.lab()).unwrap().points.len(), 2);
}

#[test]
fn a_disk_of_the_learner_takes_the_place_of_the_download() {
    let bench = bench("own-image");
    let (app, key) = (&bench.app, &bench.key);
    let own = || {
        wait(app);
        let all = app.own_images("es").unwrap();
        let mut all = all.as_array().unwrap().clone().into_iter();
        all.find(|image| image["certification"] == **key).unwrap()
    };
    let before = own();
    assert_eq!(
        (&before["id"], &before["needed"]),
        (&json!("debian"), &json!(false))
    );
    assert!(before["own"].is_null());
    let named = |file: &str| format!("{} · {file}", before["title"].as_str().unwrap());

    let path = bench.folder.join("mine.raw");
    let choose = || app.choose_image(key, "debian", path.to_str().unwrap());
    assert_eq!(choose().unwrap_err().code, Code::NoPath);
    let mut installer = small_disk(0);
    installer[32769..32774].copy_from_slice(b"CD001");
    fs::write(&path, installer).unwrap();
    assert_eq!(choose().unwrap_err().code, Code::InstallerImage);
    assert_eq!(
        app.choose_image(key, "debian", "mine.raw")
            .unwrap_err()
            .code,
        Code::NoPath
    );

    fs::write(&path, small_disk(1)).unwrap();
    choose().unwrap();
    assert_eq!(own()["own"]["path"], path.to_str().unwrap());
    assert_eq!(bench.exercise("create-user")["needs"]["download-mib"], 0);
    // It is checked again when it is used.
    fs::write(&path, small_disk(2)).unwrap();
    bench.ask("create-user", None);
    let failed = bench.exercise("create-user");
    assert_eq!(failed["problem"]["error"], "changed-image");
    choose().unwrap();
    assert!(own()["problem"].is_null());
    bench.open("create-user");
    let titles = || {
        let images = app.labs().unwrap()["images"].clone();
        let used = images.as_array().unwrap().iter();
        used.filter(|image| image["used"] == true)
            .map(|image| image["title"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(), [named("mine.raw")]);

    // The lab that exists goes on with it, and it is not needed anymore.
    app.leave_image(key, "debian").unwrap();
    assert!(own()["own"].is_null());
    fs::remove_file(&path).unwrap();
    assert_eq!(titles(), [named("mine.raw")]);
    app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
}

#[test]
fn the_disk_of_an_image_counts_when_it_is_larger_than_what_the_lab_declares() {
    const GIB: u64 = 1024;
    let bench = bench("large-image");
    let app = &bench.app;
    let needed = || bench.exercise("create-user")["needs"]["disk-mib"].clone();
    // With its other disk and the memory that it can leave written.
    let with = |system: u64| json!((system + 1) * GIB + 512);
    assert_eq!(needed(), with(8));

    // An empty one of QEMU, whose tables do not take what they describe.
    let mut disk = vec![0; 128 * 1024];
    disk[..4].copy_from_slice(b"QFI\xfb");
    disk[4..8].copy_from_slice(&3u32.to_be_bytes());
    disk[20..24].copy_from_slice(&16u32.to_be_bytes());
    disk[24..32].copy_from_slice(&(40u64 << 30).to_be_bytes());
    disk[40..48].copy_from_slice(&(64u64 << 10).to_be_bytes());
    let path = bench.folder.join("mine.qcow2");
    fs::write(&path, disk).unwrap();
    app.choose_image(&bench.key, "debian", path.to_str().unwrap())
        .unwrap();
    wait(app);
    assert_eq!(needed(), with(40));
    bench.fake.state().disk_mib = Some(30 * GIB);
    bench.ask("create-user", None);
    let refused = bench.exercise("create-user");
    assert_eq!(refused["problem"]["error"], "not-enough-disk");
    // For a while, its image takes as much.
    bench.fake.state().disk_mib = Some(90 * GIB);
    bench.open("create-user");
    // One that is downloaded says it when it is here.
    let other = bench.catalog.key("night-shift");
    app.install(&other).unwrap();
    bench.place_image_of(&other, "debian");
    wait(app);
    for file in fs::read_dir(&app.paths.images).unwrap().flatten() {
        if file.path().extension().is_some_and(|kind| kind == "json") {
            fs::write(file.path(), r#"{ "disk-mib": 20480 }"#).unwrap();
        }
    }
    let view = app.exercise(&other, "leave-note", "es").unwrap();
    assert_eq!(view["needs"]["disk-mib"], 20 * GIB + 512);
    // The next one cannot take what this one can still fill.
    bench.fake.state().disk_mib = Some(45 * GIB);
    app.open_exercise(&other, "leave-note", "es", None, false)
        .unwrap();
    wait(app);
    let refused = app.exercise(&other, "leave-note", "es").unwrap();
    assert_eq!(refused["problem"]["error"], "not-enough-disk");
}

#[test]
fn a_disk_of_hyper_v_is_of_use_in_a_server_that_only_admits_those_of_qemu() {
    let bench = bench("other-format");
    bench.fake.state().server = Some(1);
    let mut disk = small_disk(1);
    let mut end = [0; 512];
    end[..8].copy_from_slice(b"conectix");
    end[48..56].copy_from_slice(&(disk.len() as u64).to_be_bytes());
    end[63] = 2;
    disk.extend(end);
    let path = bench.folder.join("mine.vhd");
    fs::write(&path, disk).unwrap();
    let path = path.to_str().unwrap();
    bench.app.choose_image(&bench.key, "debian", path).unwrap();
    assert_eq!(bench.exercise("create-user")["problems"], json!([]));
    let view = bench.open("create-user");
    assert_eq!(view["lab"]["environment"], "proxmox");
    bench.app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
}

/// What says which one it is also says where to delete it, so it goes first: a power cut can come between
/// the two.
#[test]
fn an_image_is_not_ready_without_what_says_which_one_it_is() {
    let bench = bench("unnamed-image");
    let path = bench.folder.join("mine.raw");
    fs::write(&path, small_disk(1)).unwrap();
    let sum = codes::hexadecimal(&Sha256::digest(small_disk(1)));
    let source = json!({ "checksum": format!("sha256:{sum}") });
    let image = bench.app.paths.images.join(images::id(&source, "hyper-v"));
    let details = image.with_extension("json");
    fs::create_dir(&details).unwrap();
    let path = path.to_str().unwrap();
    bench.app.choose_image(&bench.key, "debian", path).unwrap();
    wait(&bench.app);
    bench.ask("create-user", None);
    let refused = bench.exercise("create-user");
    assert_eq!(refused["problem"]["error"], "files");
    assert!(!image.with_extension("base").exists());

    fs::remove_dir(&details).unwrap();
    bench.open("create-user");
    let images = bench.app.labs().unwrap()["images"].clone();
    let mut images = images.as_array().unwrap().iter();
    let title = &images.find(|image| image["used"] == true).unwrap()["title"];
    assert!(title.as_str().unwrap().ends_with(" · mine.raw"), "{title}");
}

#[test]
fn only_the_files_that_the_certification_admits_are_used() {
    let admitted = codes::hexadecimal(&Sha256::digest(small_disk(1)));
    let source = format!(
        "[[sources]]\nkind = \"learner\"\nid = \"official\"\nproviders = [\"hyper-v\"]\n\
         url = \"https://example.com/\"\nformat = \"qcow2\"\ninstructions = \"Sign in.\"\n\
         admitted = [{{ name = \"official-1.raw\", checksum = \"sha256:{admitted}\" }}]\n\n[[sources]]"
    );
    let changes = [
        (IMAGE, "[[sources]]", source.as_str()),
        (IMAGE, "\"hyper-v\", \"kvm\"", "\"kvm\""),
    ];
    let bench = bench_with("admitted-image", "single-server", &changes);
    let (app, key) = (&bench.app, &bench.key);
    assert_eq!(
        bench.exercise("create-user")["problems"],
        json!(["own-image"])
    );

    let path = bench.folder.join("mine.raw");
    let choose = |seal| {
        fs::write(&path, small_disk(seal)).unwrap();
        app.choose_image(key, "debian", path.to_str().unwrap())
            .unwrap();
        wait(app);
        let all = app.own_images("es").unwrap();
        let mut all = all.as_array().unwrap().clone().into_iter();
        all.find(|image| image["certification"] == **key).unwrap()
    };
    let refused = choose(2);
    assert_eq!(refused["problem"]["error"], "not-admitted");
    assert_eq!(
        refused["problem"]["facts"]["names"],
        json!(["official-1.raw"])
    );
    assert!(refused["own"].is_null());
    let accepted = choose(1);
    assert!(accepted["problem"].is_null());
    assert_eq!(accepted["own"]["admitted"], true);
    bench.open("create-user");
}

/// A certification that says how to install its system, and the installer of the learner.
fn bench_with_installer(name: &str) -> (Bench, String) {
    let source = "[[sources]]\nkind = \"learner\"\nid = \"official\"\nproviders = [\"hyper-v\"]\n\
         url = \"https://example.com/\"\nformat = \"iso\"\ninstructions = \"Sign in.\"\n\
         installation = { kickstart = \"files/system.ks\", disk-gib = 8 }\n\n[[sources]]";
    let changes = [
        (
            "certifications/single-server/files/system.ks",
            "",
            "autopart --type=lvm\nreboot\n",
        ),
        (IMAGE, "[[sources]]", source),
        (IMAGE, "\"hyper-v\", \"kvm\"", "\"kvm\""),
    ];
    let bench = bench_with(name, "single-server", &changes);
    bench.remove_image();
    let path = bench.folder.join("system.iso");
    let choose = |installer: Vec<u8>| {
        fs::write(&path, installer).unwrap();
        let path = path.to_str().unwrap();
        bench.app.choose_image(&bench.key, "debian", path)
    };
    // One of another family, one for another processor, and one without the system.
    let right = ["BASEOS", "IMAGES", "PXEBOOT", "EFI", "BOOT", "BOOTX64.EFI"];
    for wrong in [&right[3..], &right[..5], &right[1..]] {
        assert_eq!(
            choose(disc(wrong)).unwrap_err().code,
            Code::ForeignInstaller
        );
    }
    choose(disc(&right)).unwrap();
    let path = path.to_str().unwrap().to_string();
    assert!(bench.exercise("create-user")["problems"] == json!([]));
    (bench, path)
}

#[test]
fn a_system_is_installed_once_from_the_disc_of_the_learner() {
    let (bench, _) = bench_with_installer("installer");
    let own = bench.app.own_images("es").unwrap()[0].clone();
    assert_eq!(
        (&own["installs"], &own["os"]),
        (&json!(true), &json!("linux"))
    );
    bench.fake.state().said =
        Some("installation: begun\nInstalling one (1/2)\ninstallation: done\n".into());
    // While what it is told cannot be read, no other system is put in its place.
    let (app, key) = (&bench.app, &bench.key);
    let installed = install::read(&app.paths, key).unwrap().current;
    let answers = install::folder(&app.paths, key, &installed).join("files/system.ks");
    let taken = common::take(&answers);
    let refused = app.open_exercise(key, "create-user", "es", None, false);
    assert_eq!(refused.unwrap_err().code, Code::Files);
    drop(taken);
    // There is room for the lab and not for its installer, which is known before anything is made.
    bench.fake.state().memory_mib = Some(1024 + 3071);
    bench.ask("create-user", None);
    let problem = bench.exercise("create-user")["problem"].clone();
    assert_eq!(problem["error"], Code::NotEnoughMemory.name(), "{problem}");
    assert!(bench.fake.state().answers.is_empty());
    bench.fake.state().memory_mib = None;
    // It is already off when what it said arrives.
    bench.fake.state().lag = Duration::from_millis(3500);
    bench.open("create-user");
    {
        let state = bench.fake.state();
        let answers = &state.answers[0];
        // What the application needs goes last, so it wins.
        let places = ["autopart --type=lvm", "\nreboot\n", "\npoweroff\n"];
        let places = places.map(|text| answers.find(text).unwrap());
        assert!(places.is_sorted());
        assert_eq!(state.machines.len(), 1);
    }
    let images = bench.app.labs().unwrap()["images"].clone();
    // It says which system it is, and from which file it comes.
    let system = own["title"].as_str().unwrap();
    assert_eq!(images[0]["title"], format!("{system} · system.iso"));
    assert_eq!(
        (&images[0]["used"], &images[0]["is-own"]),
        (&json!(true), &json!(true))
    );

    // The next lab does not install it again.
    bench.app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
    bench.open("create-user");
    assert_eq!(bench.fake.state().answers.len(), 1);
}

#[cfg(windows)]
#[test]
fn a_disc_that_another_program_has_does_not_undo_what_was_prepared() {
    use std::collections::BTreeMap;
    use std::os::windows::fs::OpenOptionsExt;
    // The others can read it, but not delete it.
    const FILE_SHARE_READ: u32 = 1;
    let (bench, _) = bench_with_installer("held-discs");
    bench.fake.state().said = Some("installation: begun\ninstallation: done\n".into());
    // An antivirus looks at each new disc.
    let held = Arc::new(Mutex::new(BTreeMap::new()));
    let (antivirus, labs) = (held.clone(), bench.app.paths.labs.clone());
    bench.fake.state().moment = Some(Arc::new(move |_| {
        let folders = fs::read_dir(&labs).unwrap().flatten();
        let files = folders.flat_map(|lab| fs::read_dir(lab.path()).unwrap().flatten());
        for path in files.map(|file| file.path()) {
            if path.extension().is_some_and(|kind| kind == "iso") {
                antivirus
                    .lock()
                    .unwrap()
                    .entry(path)
                    .or_insert_with_key(|path| {
                        let mut options = fs::File::options();
                        options.read(true).share_mode(FILE_SHARE_READ);
                        options.open(path).unwrap()
                    });
            }
        }
    }));
    bench.open("create-user");
    // That of its installation and that of the machine.
    assert_eq!(held.lock().unwrap().len(), 2);
    bench.fake.state().moment = None;
    held.lock().unwrap().clear();
    bench.app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
}

#[test]
fn a_lab_only_waits_for_whoever_prepares_its_own_image() {
    let (bench, _) = bench_with_installer("turns");
    let app = &bench.app;
    let other = bench.catalog.key("night-shift");
    app.install(&other).unwrap();
    bench.place_image_of(&other, "debian");
    let until = |key: &str, id: &str, is_so: &dyn Fn(&Value) -> bool| {
        let start = Instant::now();
        loop {
            let view = app.exercise(key, id, "es").unwrap();
            if is_so(&view) {
                break view;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{view}");
            thread::sleep(Duration::from_millis(20));
        }
    };

    // An installation that does not end.
    bench.fake.state().said = None;
    bench.ask("create-user", None);
    let installs = |view: &Value| view["stage"]["name"] == "install";
    let first = until(&bench.key, "create-user", &installs);

    // Another lab with the same system says that it waits, and can stop waiting.
    bench.ask("mount-disk", None);
    let waits = |view: &Value| view["stage"]["name"] == "wait";
    let second = until(&bench.key, "mount-disk", &waits);
    app.cancel(second["place"].as_str().unwrap());
    let rests = |view: &Value| view["busy"] == false;
    let second = until(&bench.key, "mount-disk", &rests);
    assert!(second["problem"].is_null(), "{second}");

    // One with another system does not wait.
    app.open_exercise(&other, "leave-note", "es", None, false)
        .unwrap();
    let ready = until(&other, "leave-note", &rests);
    assert!(ready["problem"].is_null(), "{ready}");
    assert!(ready["attempt"].is_object(), "{ready}");

    until(&bench.key, "create-user", &installs);
    app.cancel(first["place"].as_str().unwrap());
    until(&bench.key, "create-user", &rests);
}

#[test]
fn an_installation_that_does_not_end_well_leaves_nothing() {
    let (bench, path) = bench_with_installer("failed-installer");
    for (said, error) in [
        ("Welcome\n", "ignored-answers"),
        (
            "installation: begun\nno package\ninstallation: failed\n",
            "failed-installation",
        ),
    ] {
        bench.fake.state().said = Some(said.into());
        bench.ask("create-user", None);
        assert_eq!(bench.exercise("create-user")["problem"]["error"], error);
        bench.assert_nothing_left();
        assert_eq!(bench.app.labs().unwrap()["images"], json!([]));
    }

    // One that never ends can be cancelled.
    bench.fake.state().said = None;
    bench.ask("create-user", None);
    let place = loop {
        let view = bench.app.exercise(&bench.key, "create-user", "es").unwrap();
        if view["stage"]["name"] == "install" && !bench.fake.names().is_empty() {
            break view["place"].as_str().unwrap().to_string();
        }
        thread::sleep(Duration::from_millis(20));
    };
    bench.app.cancel(&place);
    let cancelled = bench.exercise("create-user");
    assert!(cancelled["problem"].is_null() || cancelled["problem"]["error"] == "cancelled");
    bench.assert_nothing_left();

    // It is another file.
    fs::write(&path, "changed").unwrap();
    bench.ask("create-user", None);
    let changed = bench.exercise("create-user");
    assert_eq!(changed["problem"]["error"], "changed-image");
    bench.assert_nothing_left();
}

#[test]
fn an_installation_cut_with_the_application_begins_again() {
    let (bench, _) = bench_with_installer("cut-installer");
    let mut state = bench.fake.state();
    state.said = Some("installation: begun\ninstallation: done\n".into());
    drop(state);
    // What an application that was killed left halfway.
    bench.open("create-user");
    let id = bench.lab();
    let record = bench.app.paths.labs.join(&id).join("lab.json");
    let mut lab: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    lab["complete"] = json!(false);
    fs::write(&record, lab.to_string()).unwrap();
    let machine = platform::labs::provider::Installer {
        name: &format!("{}{id}--installer", platform::labs::lab::mark()),
        folder: &bench.app.paths.labs.join(&id),
        disc: &record,
        seed: &record,
        memory_mib: 1024,
        processors: 1,
        disk_gib: 1,
        is_windows: false,
    };
    bench
        .fake
        .create_installer(&machine, &mut |_, _| Ok(()))
        .unwrap();
    let app = reopen(&bench.folder, &bench.fake, &bench.desk);
    wait(&app);
    assert_eq!(bench.fake.names(), Vec::<String>::new());
}

#[test]
fn a_domain_with_windows_is_installed_restarted_and_entered() {
    let bench = bench_with_windows("windows", &[]);
    assert_eq!(bench.exercise("create-account")["problems"], json!([]));
    let view = bench.open("create-account");
    {
        let mut state = bench.fake.state();
        // Each edition, once, in the same place, and someone has to press a key for its disc to start.
        assert_eq!((state.answers.len(), state.keys.len()), (2, 1));
        let answers = &state.answers[0];
        assert!(answers.contains("in (\"Windows ") && !answers.contains("@editions@"));
        // The first start, and the one that its preparation asks for.
        for machine in ["dc1", "desk"] {
            assert_eq!(state.machine(machine).starts, 2, "{machine}");
            assert!(!state.machine(machine).inside.is_closed);
        }
    }
    let machines = view["lab"]["machines"].as_array().unwrap();
    let password = machines[0]["password"].as_str().unwrap();
    assert_eq!(password.len(), 12);
    assert_eq!(machines[1]["password"], password);
    assert_eq!(machines[0]["screen"], true);
    let lab = bench.labs()[0].clone();
    assert_eq!(lab["expires"], 2_000_000_000);
    assert_eq!(lab["turns-off"], true);

    let id = bench.lab();
    bench.app.show_screen(&id, "desk").unwrap();
    assert!(bench.fake.state().screens[0].ends_with("desk"));
    assert!(bench.app.show_screen(&id, "other").is_err());

    bench.app.save_point(&id, "Before").unwrap();
    wait(&bench.app);
    for power in ["restart", "saved", "on", "off", "on"] {
        bench.app.change_power(&id, power).unwrap();
        let lab = bench.labs()[0].clone();
        assert!(lab["problem"].is_null(), "{power}: {}", lab["problem"]);
    }
    // It is asked again in each start, because it can have been activated.
    for (end, powers) in [
        (1_950_000_000, &["restart"][..]),
        (1_900_000_000, &["off", "on"]),
    ] {
        bench.fake.state().machine("desk").inside.end = Some(end);
        for power in powers {
            bench.app.change_power(&id, power).unwrap();
            wait(&bench.app);
        }
        assert_eq!(bench.labs()[0]["expires"], end);
    }
    let point = bench.labs()[0]["points"][0]["id"].clone();
    bench
        .app
        .restore_point(&id, point.as_str().unwrap())
        .unwrap();
    let lab = bench.labs()[0].clone();
    assert!(lab["problem"].is_null());
    assert_eq!(lab["expires"], 2_000_000_000);
    let passed = bench.grade("create-account");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    bench.app.delete_lab(&id).unwrap();
    bench.assert_nothing_left();
}

#[test]
fn an_evaluation_of_windows_that_is_activated_says_its_new_end() {
    let bench = bench_with_windows("windows-activated", &[]);
    bench.open("create-user");
    assert_eq!(bench.labs()[0]["expires"], 2_000_000_000);
    // It does it by itself, without any restart.
    bench.fake.state().machine("server").inside.end = Some(2_010_000_000);
    bench.grade("create-user");
    assert_eq!(bench.labs()[0]["expires"], 2_010_000_000);
}

#[test]
fn a_machine_with_windows_that_nobody_enters_does_not_receive_the_server() {
    let closed = (
        "certifications/windows-office/labs/domain.toml",
        "id = \"dc1\"\n",
        "id = \"dc1\"\nlearner-access = false\n",
    );
    let bench = bench_with_windows("windows-closed", &[closed]);
    bench.open("create-account");
    let lab = bench.app.lab(&bench.lab()).unwrap();
    // It would look for its keys, which are not there, and its first start would stop halfway.
    for (machine, enters) in lab.machines.iter().zip([false, true]) {
        let programs = platform::labs::windows::programs(&lab, machine, Some(b"ssh"));
        let names: Vec<_> = programs.iter().map(|(name, _)| *name).collect();
        assert!(names.contains(&"agent.exe"));
        assert_eq!(names.contains(&"ssh.zip"), enters, "{}", machine.id);
    }
}

#[test]
fn a_lab_with_windows_is_prepared_each_time() {
    let lab = "certifications/windows-office/labs/server.toml";
    let step = "[[prepare]]\nrun = \"groupadd keepers\"\n\n[[machines]]";
    let changes = [
        (lab, "[[machines]]", step),
        (lab, "title =", "keep-prepared = true\ntitle ="),
    ];
    let bench = bench_with_windows("windows-not-kept", &changes);
    for _ in 0..2 {
        bench.open("create-user");
        let id = bench.lab();
        assert!(bench.app.lab(&id).unwrap().kept.is_none());
        assert!(bench.fake.state().kept.is_empty());
        bench.app.delete_lab(&id).unwrap();
        bench.assert_nothing_left();
    }
}

#[test]
fn only_windows_has_a_screen_and_a_password() {
    let bench = bench("no-screen");
    bench.open("create-user");
    let machine = bench.labs()[0]["machines"][0].clone();
    assert_eq!(machine["screen"], false);
    assert!(machine["password"].is_null());
    let refused = bench.app.show_screen(&bench.lab(), "server").unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
}

/// A lab that is kept when it has been prepared.
fn bench_that_keeps(name: &str) -> Bench {
    let last = r#"interfaces = [{ network = "back", address = "{{var.storage-address}}" }]"#;
    let steps = "[[prepare]]\nmachine = \"web\"\nrun = \"groupadd keepers\"";
    bench_with(
        name,
        "small-network",
        &[
            (NETWORK, last, &format!("{last}\n\n{steps}")),
            (NETWORK, "variables =", "keep-prepared = true\nvariables ="),
        ],
    )
}

/// In Linux the copy ends with the program that makes it.
#[cfg(windows)]
#[test]
fn a_lab_goes_on_when_its_copy_leaves_the_disks() {
    let bench = bench_that_keeps("late-copy");
    bench.fake.state().late_copy = Some(Duration::from_secs(8));
    bench.open("copy-notice");
    let machines = bench.fake.state().machines.clone();
    assert!(machines.values().all(|made| made.power == Power::On));
    let left = fs::read_dir(&bench.app.paths.staging).unwrap();
    assert_eq!(left.count(), 0);
}

#[test]
fn what_takes_long_to_prepare_is_done_once() {
    let bench = bench_that_keeps("kept");
    let kept = || {
        let images = bench.app.labs().unwrap()["images"].clone();
        let mut kept = images.as_array().unwrap().clone();
        kept.retain(|image| image["is-lab"] == true);
        kept
    };
    let delete = |id: &str| {
        bench.app.delete_lab(id).unwrap();
        bench.assert_nothing_left();
    };
    bench.open("copy-notice");
    assert_eq!(bench.fake.state().machine("-web").starts, 2);
    let first = bench.app.lab(&bench.lab()).unwrap();
    assert!(first.kept.is_none() && kept()[0]["used"] == false);
    delete(&first.id);

    // A second time, the group would already exist. It does not need the image of the system.
    bench.remove_image();
    bench.open("copy-notice");
    let second = bench.app.lab(&bench.lab()).unwrap();
    assert!(second.kept.is_some());
    assert_eq!(second.values["network"], first.values["network"]);
    assert_eq!(second.address("storage"), first.address("storage"));
    for (own, old) in second.machines.iter().zip(&first.machines) {
        assert_ne!(own.secret, old.secret);
        assert_ne!(own.cards[0].hardware, old.cards[0].hardware);
    }
    let state = |machine: &str| bench.fake.state().machine(machine).inside.clone();
    assert!(
        state("-web").groups.contains("keepers") && !state("-client").groups.contains("keepers")
    );
    assert_eq!(kept()[0]["used"], true);
    let id = kept()[0]["id"].as_str().unwrap().to_string();
    let error = bench.app.remove_image(&id).unwrap_err();
    assert_eq!(error.code, Code::LabsExist);
    delete(&second.id);

    // What was kept before the change goes away.
    bench.place_image_of(&bench.key, "debian");
    bench
        .catalog
        .publish(NETWORK, "groupadd keepers", "groupadd guards");
    bench.catalog.publish_later("small-network");
    bench.app.refresh().unwrap();
    wait(&bench.app);
    bring(&bench.app, &bench.key);
    bench.open("copy-notice");
    assert!(state("-web").groups.contains("guards"));
    let now = kept();
    assert!(now.len() == 1 && now[0]["id"] != *id);
    delete(&bench.lab());
    bench
        .app
        .remove_image(now[0]["id"].as_str().unwrap())
        .unwrap();
    assert!(kept().is_empty());
}

/// Two scenarios can be in the same lab, and what each one kept of it has the same name.
#[test]
fn what_was_kept_stays_while_another_lab_needs_it() {
    let bench = bench_that_keeps("kept-needed");
    let app = &bench.app;
    bench.open("copy-notice");
    app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
    bench.open("copy-notice");
    let mut first = app.lab(&bench.lab()).unwrap();
    let kept = app.paths.images.join(first.kept.clone().unwrap());
    (first.scenario, first.current) = ("another".into(), None);
    first.content["exercises"] = json!({});
    first.save(&app.paths).unwrap();
    // It is prepared again if what was kept cannot be read, and its place is already taken.
    fs::write(kept.join("mark"), "").unwrap();
    let taken = common::take(&kept.join("lab.json"));
    bench.open("copy-notice");
    drop(taken);
    let labs = bench.labs();
    assert_eq!(labs.len(), 2);
    let second = labs.iter().find(|lab| lab["id"] != *first.id).unwrap();
    let second = app.lab(second["id"].as_str().unwrap()).unwrap();
    assert!(second.kept.is_none() && kept.join("mark").exists());
}

/// The lab has just been prepared, and it can go on without deleting what was kept before.
#[test]
fn what_was_kept_before_does_not_stop_a_lab_that_is_new() {
    let bench = bench_that_keeps("kept-old-held");
    let app = &bench.app;
    let kept = || {
        let entries = fs::read_dir(&app.paths.images).unwrap().flatten();
        let mut kept: Vec<_> = entries.map(|entry| entry.path()).collect();
        kept.retain(|path| path.is_dir());
        kept
    };
    bench.open("copy-notice");
    app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
    let old = kept().remove(0);
    // Nobody can delete it as a disk.
    fs::create_dir(old.join("held")).unwrap();
    let catalog = &bench.catalog;
    catalog.publish(NETWORK, "groupadd keepers", "groupadd guards");
    catalog.publish_later("small-network");
    app.refresh().unwrap();
    wait(app);
    bring(app, &bench.key);
    bench.open("copy-notice");
    let machines = bench.fake.state().machines.clone();
    assert!(machines.values().all(|made| made.power == Power::On));
    assert_eq!((bench.labs().len(), kept().len()), (1, 2));
    assert!(old.exists());
}

/// One whose lab asks for something that only the learner has. `more` goes in the lab.
fn bench_with_data(name: &str, more: &str) -> Bench {
    let about = "certifications/small-network/certification.toml";
    let last = r#"interfaces = [{ network = "back", address = "{{var.storage-address}}" }]"#;
    let steps = r#"
[[prepare]]
machine = "web"
run = "registration-tool"

[[release]]
machine = "web"
run = "registration-tool --remove"
timeout-seconds = 3600
"#;
    let datum = r#"
[[learner-data]]
id = "activation-key"
title = "Activation key"
instructions = "Get **one**."
pattern = "[A-Z]+-[0-9]+"

[[blocks]]"#;
    bench_with(
        name,
        "small-network",
        &[
            (about, "[[blocks]]", datum),
            (NETWORK, last, &format!("{last}\n{steps}")),
            (
                NETWORK,
                "variables =",
                &format!("learner-data = [\"activation-key\"]\n{more}\nvariables ="),
            ),
        ],
    )
}

#[test]
fn what_only_the_learner_has_reaches_the_steps_and_nothing_else() {
    let bench = bench_with_data("given", "");
    let (app, key, id) = (&bench.app, bench.key.as_str(), "activation-key");
    assert_eq!(
        bench.exercise("copy-notice")["problems"],
        json!(["learner-data"])
    );
    let view = &app.learner_data("es").unwrap()[0];
    assert!(view["given"] == false && view["secret"] == true);
    assert_eq!(view["instructions"], "<p>Get <strong>one</strong>.</p>\n");
    for wrong in [
        "",
        "key-1",
        "KEY-1 and more",
        &format!("K-{}", "1".repeat(2000)),
    ] {
        let error = app.give_data(key, id, wrong).unwrap_err();
        assert!(error.code == Code::InvalidData && error.detail == id);
    }
    app.give_data(key, id, " KEY-1234 ").unwrap();
    assert_eq!(app.learner_data("es").unwrap()[0]["given"], true);

    bench.open("copy-notice");
    let command = |text: &str| (text.to_string(), json!("KEY-1234"));
    assert_eq!(bench.fake.state().given, [command("registration-tool")]);
    let error = app.forget_data(key, id).unwrap_err();
    assert_eq!(error.code, Code::LabsExist);
    let lab = bench.lab();
    let record = bench.folder.join("app/labs").join(&lab).join("lab.json");
    assert!(!fs::read_to_string(record).unwrap().contains("KEY-1234"));
    // It is on again only to give back what it had.
    app.change_power(&lab, "saved").unwrap();
    wait(app);
    app.delete_lab(&lab).unwrap();
    bench.assert_nothing_left();
    let given = bench.fake.state().given.clone();
    assert_eq!(given[1..], [command("registration-tool --remove")]);
    // The certification asks for an hour, and nobody could delete the lab meanwhile.
    assert!((1..=600).contains(&bench.fake.state().last_limit));

    // What a machine repeats does not stay in the record.
    bench.fake.state().fails = Some("registration-tool".into());
    bench.ask("copy-notice", None);
    let problem = bench.exercise("copy-notice")["problem"].clone();
    assert_eq!(problem["error"], "step-failed");
    // What it had outside could not be given back either, and only the learner can do it now.
    assert_eq!(problem["facts"]["not-released"], true);
    assert_eq!(problem["detail"].to_string().matches("wrong").count(), 2);
    let log = activity::list(&app.store).unwrap()[0]["log"].to_string();
    for text in [&problem.to_string(), &log] {
        assert!(text.contains("•••") && !text.contains("KEY-1234"), "{text}");
    }
    bench.assert_nothing_left();
    assert_eq!(bench.fake.state().given.len(), 4);

    // The lab is deleted although it cannot be done.
    bench.fake.state().fails = Some("--remove".into());
    bench.open("copy-notice");
    let deleted = bench.lab();
    app.delete_lab(&deleted).unwrap();
    bench.assert_nothing_left();
    let problem = bench.exercise("copy-notice")["problem"].clone();
    assert_eq!(problem["error"], "not-released");
    // The learner is told where they deleted it, until something else is done with that lab.
    let unreturned = || app.labs().unwrap()["unreturned"].clone();
    assert_eq!(unreturned()[0]["facts"]["lab"], json!(deleted));
    assert!(unreturned()[0]["facts"]["title"].is_string());

    // Nor is it silent when the lab is made again, although the exercise can be done.
    bench.open("copy-notice");
    let record = bench
        .folder
        .join("app/labs")
        .join(bench.lab())
        .join("lab.json");
    let written = fs::read_to_string(&record).unwrap();
    let halfway = written.replacen("\"complete\": true", "\"complete\": false", 1);
    assert_ne!(halfway, written);
    fs::write(&record, halfway).unwrap();
    bench.ask("copy-notice", None);
    let again = bench.exercise("copy-notice");
    assert_eq!(again["problem"]["error"], "not-released");
    assert_eq!(unreturned(), json!([]));
    assert!(again["attempt"].is_object());
    app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();

    app.forget_data(key, id).unwrap();
    assert_eq!(
        bench.exercise("copy-notice")["problems"],
        json!(["learner-data"])
    );
    app.give_data(key, id, "KEY-1").unwrap();
    app.remove(key).unwrap();
    bring(app, key);
    assert_eq!(app.learner_data("es").unwrap()[0]["given"], false);
}

/// Whoever writes a certification saves it while a lab of it is being made, and whoever follows it can
/// update it.
#[test]
fn a_certification_can_be_updated_while_its_lab_is_made() {
    let bench = bench("update-meanwhile");
    let (app, key) = (bench.app.clone(), bench.key.clone());
    let refused = Arc::new(Mutex::new(None));
    let answer = refused.clone();
    bench.fake.state().moment = Some(Arc::new(move |what| {
        if what != "create_network" || answer.lock().unwrap().is_some() {
            return;
        }
        // The version with which it began is no longer the one before.
        for _ in 0..2 {
            app.install(&key).unwrap();
            while app.certification(&key, "es").unwrap()["busy"] == true {
                thread::sleep(Duration::from_millis(5));
            }
        }
        *answer.lock().unwrap() = Some(app.remove(&key).unwrap_err().code);
    }));
    bench.open("create-user");
    assert_eq!(*refused.lock().unwrap(), Some(Code::Busy));
    bench.fake.state().moment = None;

    // What it was reading is deleted when nobody needs it.
    let folder = bench.app.paths.certifications.join(&bench.key);
    let versions = || {
        let entries = fs::read_dir(&folder).unwrap().flatten();
        entries.filter(|entry| entry.path().is_dir()).count()
    };
    assert!(versions() > 1);
    bring(&bench.app, &bench.key);
    assert_eq!(versions(), 1);
}

/// Cancels what a machine is doing in a command that does not end, and returns how the exercise is left.
fn cancel_in(bench: &Bench, command: &str, ask: impl FnOnce()) -> Value {
    let times = |bench: &Bench| {
        let given = bench.fake.state().given.clone();
        given.iter().filter(|(own, _)| own == command).count()
    };
    let before = times(bench);
    bench.fake.state().stuck = Some(command.into());
    ask();
    while times(bench) == before {
        thread::sleep(Duration::from_millis(5));
    }
    let look = || {
        let view = bench.app.exercise(&bench.key, "copy-notice", "es");
        view.unwrap()
    };
    let start = Instant::now();
    bench.app.cancel(look()["place"].as_str().unwrap());
    let seen = look();
    if seen["busy"] == true {
        assert_eq!(seen["stage"]["cancelled"], true);
        let name = seen["stage"]["name"].as_str().unwrap();
        assert!(["cancel", "release", "delete", "restore"].contains(&name));
    }
    let view = bench.exercise("copy-notice");
    assert!(start.elapsed() < Duration::from_secs(45));
    bench.fake.state().stuck = None;
    view
}

#[test]
fn cancelling_does_not_wait_for_what_a_machine_is_doing() {
    let bench = bench_with_data("cancel-creation", "");
    bench
        .app
        .give_data(&bench.key, "activation-key", "KEY-1")
        .unwrap();
    let starts = Arc::new(AtomicUsize::new(0));
    let counted = starts.clone();
    bench.fake.state().moment = Some(Arc::new(move |what| {
        counted.fetch_add(usize::from(what == "start"), Ordering::Relaxed);
    }));
    let view = cancel_in(&bench, "registration-tool", || {
        bench.ask("copy-notice", None);
    });
    assert!(view["problem"].is_null(), "{view}");
    let given = bench.fake.state().given.clone();
    assert_eq!(given.last().unwrap().0, "registration-tool --remove");
    // What was halfway does not get in the way of giving back what there was: the three have started again.
    assert_eq!(starts.load(Ordering::Relaxed), 2 * (3 + 3));
    bench.assert_nothing_left();
}

#[test]
fn an_exercise_that_is_cancelled_halfway_leaves_its_lab_as_it_was() {
    let exercise = "certifications/small-network/exercises/copy-notice.toml";
    let steps = r#"
[[prepare]]
machine = "web"
run = "registration-tool --lend"

[[apply]]
machine = "web"
run = "registration-tool --apply"

[[solve]]"#;
    let bench = bench_with(
        "cancel-exercise",
        "small-network",
        &[(exercise, "\n[[solve]]", steps)],
    );
    bench.open("copy-notice");
    let lab = bench.lab();
    let attempt = |view: &Value| view["attempt"]["id"].as_i64();
    let is_on = || {
        let state = bench.fake.state();
        state.machines.values().all(|made| made.power == Power::On)
    };

    // While it is corrected, what the learner has made comes back.
    let command = "mkdir -p /srv/web && echo 'Notice' > /srv/web/notice.txt";
    bench.fake.learner_in("-web", command);
    let open = attempt(&bench.exercise("copy-notice")).unwrap();
    let view = cancel_in(&bench, "registration-tool --apply", || {
        bench.app.grade(&lab).unwrap();
    });
    assert!(view["problem"].is_null() && attempt(&view) == Some(open));
    let written = |bench: &Bench| {
        let mut state = bench.fake.state();
        let files = &state.machine("-web").inside.files;
        files.contains_key("/srv/web/notice.txt")
    };
    assert!(written(&bench) && is_on());

    let view = cancel_in(&bench, "registration-tool --lend", || {
        bench.ask("copy-notice", None);
    });
    assert!(view["problem"].is_null() && view["attempt"].is_null());
    assert!(bench.lab() == lab && !written(&bench));
    bench.open("copy-notice");
    assert!(bench.lab() == lab && is_on());
}

#[test]
fn it_is_said_before_starting_that_a_router_does_not_write_down_its_programs() {
    let exercise = "certifications/many-disks/exercises/reach-router.toml";
    let limit = "[[tool-limits]]\nprogram = \"vi\"\n\n[[solve]]";
    let bench = bench_with_routers("unwritten", &[(exercise, "[[solve]]", limit)]);
    let said = |view: &Value| (view["records"].clone(), view["unrecorded"].clone());
    // The server next to it does write them down.
    let limited = (json!(true), json!(["wrt"]));
    assert_eq!(said(&bench.exercise("reach-router")), limited);
    let view = bench.open("reach-router");
    assert_eq!(said(&view["attempt"]), limited);
    // Nothing is said of one that asks for nothing about them.
    let free = (json!(false), json!([]));
    assert_eq!(said(&bench.exercise("close-router")), free);
}

#[test]
fn the_page_of_a_router_opens_through_a_neighbour() {
    let bench = bench_with_routers("router-page", &[]);
    let view = bench.open("reach-router");
    let router = &view["lab"]["machines"][0];
    assert_eq!(router["pages"][0]["id"], "luci");
    let neighbour = json!({ "machine": "desk", "address": "10.82.0.1" });
    assert_eq!(router["reach"], neighbour);
    assert!(view["lab"]["machines"][1]["reach"].is_null());
    let opened = bench.app.open_page(&bench.lab(), "wrt", "luci").unwrap();
    assert!(opened["address"].as_str().unwrap().starts_with("http://"));
}

#[test]
fn the_page_of_a_router_without_neighbours_says_that_it_cannot_be_opened() {
    let closed = (
        "certifications/many-disks/labs/gateway.toml",
        "interfaces = [{ network = \"cable\" }, { network = \"office\" }]",
        "interfaces = [{ network = \"cable\" }, { network = \"office\" }]\nlearner-access = false",
    );
    let bench = bench_with_routers("lone-page", &[closed]);
    let view = bench.open("reach-router");
    let router = &view["lab"]["machines"][0];
    assert_eq!(router["reach"], json!({ "machine": null, "address": null }));
    let opened = bench.app.open_page(&bench.lab(), "wrt", "luci");
    assert_eq!(opened.unwrap_err().code, Code::InvalidRequest);
}

#[test]
fn a_machine_that_nobody_knows_how_to_talk_with_is_only_for_the_learner() {
    let silent = "certifications/many-disks/images/openwrt-silent.toml";
    let source = "https://downloads.openwrt.org";
    let limit = "[[tool-limits]]\nprogram = \"vi\"\n\n[[objectives]]\nid = \"desk\"";
    let bench = bench_with_routers(
        "silent-router",
        &[
            (silent, source, "https://127.0.0.1:1"),
            (
                "certifications/many-disks/exercises/silent-neighbour.toml",
                "[[objectives]]\nid = \"desk\"",
                limit,
            ),
        ],
    );
    let (fake, app) = (&bench.fake, &bench.app);
    bench.place_image_of(&bench.key, "openwrt-silent");
    // Nobody waits for it, however long it takes.
    fake.state().routers = Some(Duration::from_secs(3600));
    let before = bench.exercise("silent-neighbour");
    assert_eq!(before["problems"], json!([]));
    assert_eq!(before["unrecorded"], json!(["mute"]));
    let view = bench.open("silent-neighbour");
    let mute = &view["lab"]["machines"][0];
    assert_eq!(
        (&mute["id"], &mute["power"]),
        (&json!("mute"), &json!("on"))
    );
    assert!(mute["access"].as_str().unwrap().contains(" --console "));

    // The other one is graded.
    let graded = bench.grade("silent-neighbour");
    assert_eq!(graded["problem"], Value::Null);
    let id = bench.lab();
    let pressed = fake.state().machine("-mute").pressed;
    app.change_power(&id, "off").unwrap();
    wait(app);
    assert_eq!(fake.state().machine("-mute").pressed, pressed + 1);
    app.change_power(&id, "on").unwrap();
    wait(app);
    app.save_point(&id, "Antes de seguir").unwrap();
    wait(app);
    assert_eq!(app.lab(&id).unwrap().points.len(), 2);
    assert_eq!(fake.state().typed, Vec::<String>::new());
    app.delete_lab(&id).unwrap();
    bench.assert_nothing_left();
}

/// Leaves a lab with two routers, `fence` and `gate`, that lose what they have when they are turned off.
fn open_two_routers(bench: &Bench) -> String {
    let fake = &bench.fake;
    fake.state().is_forgetful = true;
    bench.open("clear-note");
    let id = bench.lab();
    // Another one like it, before it.
    let mut own = bench.app.lab(&id).unwrap();
    let mut fence = own.machines[0].clone();
    let gate = std::mem::replace(&mut fence.name, format!("{}fence", own.prefix()));
    let made = fake.state().machines[&gate].clone();
    fake.state().machines.insert(fence.name.clone(), made);
    fence.id = "fence".into();
    own.machines.insert(0, fence);
    let declared = own.content["lab"]["machines"].as_array_mut().unwrap();
    let mut another = declared[0].clone();
    another["id"] = json!("fence");
    declared.push(another);
    own.save(&bench.app.paths).unwrap();
    id
}

/// The application gives it back what it had, because the learner has no way to save it.
#[test]
fn a_device_that_is_not_given_back_what_it_had_does_not_leave_the_others_without_it() {
    let save = r#"save = ["uci commit", "sync"]"#;
    let bench = bench_with_routers("unreturned", &[(ROUTER, save, "")]);
    let id = open_two_routers(&bench);
    bench.fake.state().unreturned = 1;
    bench.app.change_power(&id, "saved").unwrap();
    wait(&bench.app);
    assert_eq!(bench.labs()[0]["problem"]["error"], "unreachable");
    let returned = bench.fake.state().returned.clone();
    assert_eq!(returned.len(), 1);
    assert!(returned[0].ends_with("-gate"));
}

/// Its devices could be on, with what nobody has kept in their memory.
#[test]
fn a_simulator_that_does_not_answer_is_not_one_that_is_off() {
    let bench = bench("silent-simulator");
    let (paths, fake) = (&bench.app.paths, &bench.fake);
    bench.open("create-user");
    let mut simulator = bench.app.lab(&bench.lab()).unwrap();
    (simulator.certification, simulator.current) = (String::new(), None);
    simulator.save(paths).unwrap();
    let mut routers = Lab::lost("51312111", cml::NAME, &["router".into()]);
    routers.machines[0].name = format!("{}router", routers.prefix());
    routers.content = json!({ "lab": { "machines": [{ "id": "router" }] } });
    (routers.certification, routers.complete) = (bench.key.clone(), true);
    routers.save(paths).unwrap();
    let connections = common::connections(paths.root());
    let settings = json!({ "lab": simulator.id, "user": "one", "fingerprint": "ab".repeat(32) });
    let key = Secret::new("a password");
    connections.save(cml::NAME, settings, &key).unwrap();
    let cml = Arc::new(Cml::new(paths, connections, vec![Arc::new(fake.clone())]));
    fake.state().simulator = Some("127.0.0.1:1".into());
    let all: Vec<Arc<dyn Provider>> = vec![Arc::new(fake.clone()), cml.clone()];
    let app = reopen_with(&bench.folder, Environments::new(all), &bench.desk);
    let power = || fake.state().machine("").power;

    for (home, wanted) in [
        (Power::Off, Some(Power::Off)),
        (Power::Saved, Some(Power::Saved)),
        (Power::Moving, None),
        (Power::On, None),
    ] {
        fake.state().machine("").power = home;
        match (cml.list(&routers.prefix()), wanted) {
            (Ok(found), Some(wanted)) => assert_eq!(found.machines[0].power, wanted),
            (Err(error), None) => assert_eq!(error.code, Code::Unreachable),
            (found, _) => panic!("{home:?} {found:?}"),
        }
    }
    app.change_power(&simulator.id, "off").unwrap();
    wait(&app);
    assert_eq!(power(), Power::On);

    // One that is saved has everything as it was.
    fake.state().machine("").power = Power::Saved;
    app.stop_labs().unwrap();
    assert_eq!(power(), Power::Saved);
    fake.state().machine("").power = Power::On;
    let taken = common::take(&routers.folder(paths).join("lab.json"));
    assert_eq!(app.stop_labs().unwrap_err().code, Code::Files);
    assert_eq!(power(), Power::On);
    drop(taken);
    // It is turned off with the application in any case, and the learner is told.
    assert_eq!(app.stop_labs().unwrap_err().code, Code::Unreachable);
    assert_eq!(power(), Power::Off);
    assert_eq!(app.lab(&routers.id).unwrap().lost.len(), 1);
}

#[test]
fn a_device_that_cannot_be_kept_does_not_take_the_others_with_it() {
    let bench = bench_with_routers("kept-routers", &[]);
    let fake = bench.fake.clone();
    let id = open_two_routers(&bench);
    let kept = || -> Vec<String> {
        let mut state = fake.state();
        let names = std::mem::take(&mut state.configurations).into_keys();
        names
            .map(|name| name.rsplit('-').next().unwrap().to_string())
            .collect()
    };
    // The first one cannot be entered.
    fake.state().machine("-fence").inside.is_locked = true;
    kept();
    fake.state().typed.clear();
    bench.app.change_power(&id, "saved").unwrap();
    wait(&bench.app);
    // Until it says the same twice, a notice could be in the middle of it.
    let mut typed = fake.state().typed.clone();
    typed.retain(|line| line == "uci export");
    assert_eq!(typed.len(), 2);
    let problem = |app: &App| {
        let labs = app.labs().unwrap()["labs"].clone();
        let mut labs = labs.as_array().unwrap().iter();
        labs.find(|lab| lab["id"] == *id).unwrap()["problem"].clone()
    };
    let left = problem(&bench.app);
    assert_eq!(left["error"], "locked");
    assert_eq!(left["facts"]["machines"], json!(["fence"]));
    assert_eq!(kept(), ["gate"]);
    assert_eq!(fake.state().machine("-fence").power, Power::On);
    assert_eq!(fake.state().machine("-gate").power, Power::Saved);

    // Where they are is turned off with the application, so what that one had is lost.
    bench.app.change_power(&id, "on").unwrap();
    wait(&bench.app);
    let simulator = Lab {
        content: json!({ "lab": {} }),
        complete: true,
        ..Lab::lost("51312111", "hyper-v", &[])
    };
    simulator.save(&bench.app.paths).unwrap();
    let mut own = bench.app.lab(&id).unwrap();
    own.environment = cml::NAME.to_string();
    own.save(&bench.app.paths).unwrap();
    fake.state().renamed = Some(cml::NAME);
    let reopen = || {
        let all: Vec<Arc<dyn Provider>> = vec![Arc::new(Fake::default()), Arc::new(fake.clone())];
        reopen_with(&bench.folder, Environments::new(all), &bench.desk)
    };
    let app = reopen();
    assert_eq!(app.stop_labs().unwrap_err().code, Code::Locked);
    assert_eq!(kept(), ["gate"]);
    for name in ["-fence", "-gate"] {
        fake.state().machine(name).power = Power::Off;
    }
    for _ in 0..2 {
        let told = problem(&reopen());
        assert_eq!(told["error"], "not-kept");
        assert_eq!(told["facts"]["machines"], json!(["fence"]));
        assert_eq!(told["facts"]["why"][0]["error"], "locked");
    }
    // Once it is on again, it is known. Trying it is not enough.
    own = bench.app.lab(&id).unwrap();
    own.environment = "hyper-v".to_string();
    own.save(&bench.app.paths).unwrap();
    fake.state().renamed = None;
    for (memory, wanted) in [(Some(0), json!("not-kept")), (None, Value::Null)] {
        fake.state().memory_mib = memory;
        bench.app.change_power(&id, "on").unwrap();
        wait(&bench.app);
        let all = Environments::new(vec![Arc::new(fake.clone())]);
        let app = reopen_with(&bench.folder, all, &bench.desk);
        assert_eq!(problem(&app)["error"], wanted);
    }
}

#[test]
fn a_router_is_only_told_what_the_author_wrote() {
    let about = "certifications/many-disks/certification.toml";
    let datum = "[[learner-data]]\nid = \"activation-key\"\ntitle = \"Activation key\"\ninstructions = \"Get one.\"\n\n[[blocks]]";
    let lab = "certifications/many-disks/labs/lone.toml";
    let exercise = "certifications/many-disks/exercises/clear-note.toml";
    let bench = bench_with_routers(
        "told-router",
        &[
            (about, "[[blocks]]", datum),
            (
                lab,
                "title =",
                "learner-data = [\"activation-key\"]\ntitle =",
            ),
            (exercise, "sync\n", "echo $LEARNER_ACTIVATION_KEY\n"),
        ],
    );
    let given = bench
        .app
        .give_data(&bench.key, "activation-key", "KEY-1234");
    given.unwrap();
    bench.open("clear-note");
    // It has no variables where what the learner gave could be.
    let content = bench.app.content(&bench.key, "es").unwrap();
    let step = &content.resolved["exercises"]["clear-note"]["prepare"][0];
    let written: Vec<_> = step["run"].as_str().unwrap().lines().collect();
    assert!(written.contains(&"echo $LEARNER_ACTIVATION_KEY"));
    assert_eq!(bench.fake.state().typed, written);
}

#[test]
fn what_was_prepared_with_the_data_of_the_learner_goes_away_with_it() {
    let bench = bench_with_data("given-kept", "keep-prepared = true");
    let (app, key, id) = (&bench.app, bench.key.as_str(), "activation-key");
    let kept = || {
        let images = app.labs().unwrap()["images"].clone();
        let kept = images.as_array().unwrap().iter();
        kept.filter(|image| image["is-lab"] == true).count()
    };
    let open = || {
        bench.open("copy-notice");
        app.lab(&bench.lab()).unwrap()
    };
    app.give_data(key, id, "KEY-1").unwrap();
    app.delete_lab(&open().id).unwrap();
    bench.assert_nothing_left();
    assert_eq!(kept(), 1);
    app.give_data(key, id, "KEY-2").unwrap();
    assert_eq!(kept(), 0);

    app.delete_lab(&open().id).unwrap();
    bench.assert_nothing_left();
    let lab = open();
    assert!(lab.kept.is_some());
    // This one still needs it, but the next ones do not begin from there.
    app.give_data(key, id, "KEY-3").unwrap();
    assert_eq!(kept(), 1);
    app.delete_lab(&lab.id).unwrap();
    bench.assert_nothing_left();
    let lab = open();
    assert!(lab.kept.is_none() && kept() == 1);
    app.delete_lab(&lab.id).unwrap();
    bench.assert_nothing_left();

    // It would stay in the disks without anyone saying it.
    let mut folders = fs::read_dir(&app.paths.images).unwrap().flatten();
    let folder = folders.find(|one| one.path().is_dir()).unwrap().path();
    let taken = common::take(&folder.join("lab.json"));
    assert_eq!(app.forget_data(key, id).unwrap_err().code, Code::Files);
    drop(taken);
    app.forget_data(key, id).unwrap();
    assert_eq!(kept(), 0);
    app.give_data(key, id, "KEY-4").unwrap();
    app.delete_lab(&open().id).unwrap();
    bench.assert_nothing_left();
    assert_eq!(kept(), 1);
    app.remove(key).unwrap();
    assert_eq!(kept(), 0);
}

#[test]
fn machines_and_the_account_go_together() {
    let folder = "certifications/single-server";
    let mut bench = bench_with(
        "bridge",
        "single-server",
        &[
            ACCOUNT[0],
            ACCOUNT[1],
            ACCOUNT[2],
            (
                SERVER,
                "[[machines]]",
                "[[prepare]]\nrun = \"groupadd helpers\"\n\n[[machines]]",
            ),
            (
                &format!("{folder}/scenarios/crew.toml"),
                "variables = [\"crew\"]",
                r#"variables = ["crew"]

[[prepare]]
resource = "AWS::EC2::VPC"
id = "far"
name = "far"

[[prepare]]
run = "echo '{{resource.far}}' > /far""#,
            ),
            (
                &format!("{folder}/exercises/create-group.toml"),
                "checks = [{",
                "checks = [{ kind = \"cloud-resource\", resource = \"AWS::EC2::VPC\", name = \"near\" }, {",
            ),
            (
                &format!("{folder}/exercises/create-group.toml"),
                "[[solve]]",
                "[[solve]]\nresource = \"AWS::EC2::VPC\"\nname = \"near\"\n\n[[solve]]",
            ),
        ],
    );
    let id = "create-group";
    assert_eq!(bench.exercise(id)["problems"], json!(["cloud"]));
    // Connecting the account would not be enough for an exam.
    let exam = bench.app.exam(&bench.key, "accounts", "es").unwrap();
    assert_eq!(exam["problems"], json!(["exam-account"]));
    let cloud = Fake::default();
    let mut space = Space::default();
    let mine = space.make("AWS::EC2::VPC", "near", &Value::Null);
    cloud.state().account = Some(space);
    let both = Environments::new(vec![Arc::new(bench.fake.clone()), Arc::new(cloud.clone())]);
    let fake = bench.fake.clone();
    bench.app = reopen_with(&bench.folder, both, &bench.desk);
    let resources = || {
        let state = cloud.state();
        let all = state.account.as_ref().unwrap().resources.iter();
        all.map(|(_, one)| one.id.clone()).collect::<Vec<_>>()
    };
    let inside = || fake.state().machine("-server").inside.clone();

    // The account does not wait while an exam is paused.
    let exam = bench.app.exam(&bench.key, "accounts", "es").unwrap();
    assert_eq!(exam["problems"], json!(["exam-account"]));
    // The machine is free, and what is made in the account is not known.
    bench.ask(id, None);
    let problem = bench.exercise(id)["problem"].clone();
    assert_eq!(problem["error"], "cost-not-accepted");
    assert_eq!(problem["facts"]["environment"], Value::Null);
    assert_eq!(problem["facts"]["account"], "cloud:aws");
    // What the certification makes by itself is also seen before.
    let made = problem["facts"]["made"].as_array().unwrap().iter();
    let made: Vec<_> = made.map(|one| one["name"].as_str().unwrap()).collect();
    assert_eq!(made, ["far", "near"]);
    assert_eq!(fake.names(), Vec::<String>::new());

    // Without a key for what it asks, the machine is not made either.
    let refuse = |is_refused: bool, is_hidden: bool| {
        let mut state = cloud.state();
        let space = state.account.as_mut().unwrap();
        (space.is_refused, space.is_hidden) = (is_refused, is_hidden);
    };
    for (is_refused, is_hidden, error) in [
        (true, false, "refused-kind"),
        // Without looking, nobody could delete it either.
        (false, true, "no-cloud-permission"),
    ] {
        refuse(is_refused, is_hidden);
        let opened = bench.app.open_exercise(&bench.key, id, "es", None, true);
        opened.unwrap();
        let refused = bench.exercise(id);
        assert_eq!(refused["problem"]["error"], error);
        assert_eq!(refused["lab"], Value::Null);
        assert_eq!(fake.names(), Vec::<String>::new());
    }
    refuse(false, false);

    let begin = |id: &str| {
        let opened = bench.app.open_exercise(&bench.key, id, "es", None, true);
        opened.unwrap();
        let view = bench.exercise(id);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view
    };
    let view = begin(id);
    assert_eq!(view["lab"]["environment"], "hyper-v");
    assert_eq!(inside().files["/far"], "far-2");
    assert_eq!(resources(), [&mine, "far-2"]);
    fake.learner(&format!("groupadd {}", bench.value("team")));
    assert_eq!(bench.grade(id)["points"], 0.0);
    let make = |name: &str| {
        let mut state = cloud.state();
        let space = state.account.as_mut().unwrap();
        space.make("AWS::EC2::VPC", name, &Value::Null)
    };
    make("near");
    assert_eq!(bench.grade(id)["points"], 1.0);

    // The next one goes on from both.
    begin("create-user");
    assert_eq!(resources(), [&mine, "far-2", "near-3"]);
    // Again, everything is prepared from the beginning, except what the lab itself had in the machine.
    begin("create-user");
    assert_eq!(resources(), [&mine, "far-4", "near-5"]);
    assert_eq!(inside().files["/far"], "far-4");
    assert!(inside().groups.contains(&bench.value("team")));
    bench.create_user();
    assert_eq!(bench.grade("create-user")["points"], 4.0);
    // There is only the point of the beginning, and the learner cannot make others.
    assert_eq!(fake.state().machine("-server").points.len(), 1);
    let refused = bench.app.save_point(&bench.lab(), "one").unwrap_err();
    assert_eq!(refused.code, Code::NotSupported);

    // To begin with the values of another attempt, everything is made again. What was accepted is not
    // asked again, and what was not, is asked before deleting anything.
    bench.ask(id, None);
    let attempt = bench.exercise(id)["attempt"]["id"].as_i64();
    let lab = bench.lab();
    let change = |offer: bool| {
        let mut kept = bench.app.lab(&bench.lab()).unwrap();
        kept.values.clear();
        kept.offer = kept.offer.filter(|_| offer);
        kept.save(&bench.app.paths).unwrap();
    };
    change(false);
    bench.ask(id, attempt);
    let problem = bench.exercise(id)["problem"].clone();
    assert_eq!(problem["error"], "cost-not-accepted");
    assert_eq!(problem["facts"]["changed"], true);
    assert_eq!((bench.lab(), resources().len()), (lab.clone(), 2));
    let opened = bench.app.open_exercise(&bench.key, id, "es", attempt, true);
    opened.unwrap();
    assert!(bench.exercise(id)["problem"].is_null());
    assert_ne!(bench.lab(), lab);
    let lab = bench.lab();
    change(true);
    bench.ask(id, bench.exercise(id)["attempt"]["id"].as_i64());
    assert!(bench.exercise(id)["problem"].is_null());
    assert_ne!(bench.lab(), lab);
    begin("create-user");

    // What it costs is counted, and once it is the limit nothing paid goes on.
    let app = &bench.app;
    let mut kept = app.lab(&bench.lab()).unwrap();
    kept.created -= 3600;
    kept.cost = Some(platform::labs::provider::Cost {
        on_hour: 9.0,
        ..Default::default()
    });
    kept.save(&app.paths).unwrap();
    let power = || bench.labs()[0]["machines"][0]["power"].clone();
    // The machines turn themselves off half an hour after nobody looks at them.
    app.count_spending().unwrap();
    assert_eq!((app.warnings(), power()), (vec!["cloud-near"], json!("on")));
    // What was already counted of one that cannot be read for a moment is not counted again.
    let taken = common::take(&app.paths.labs.join(bench.lab()).join("lab.json"));
    app.count_spending().unwrap();
    drop(taken);
    app.count_spending().unwrap();
    assert_eq!((app.warnings(), power()), (vec!["cloud-near"], json!("on")));
    app.change_settings(&json!({ "cloud-limit": 4 })).unwrap();
    assert_eq!(app.warnings(), ["cloud-reached"]);
    app.count_spending().unwrap();
    common::wait(app);
    assert_eq!(power(), "saved");
    bench.ask("create-user", None);
    let problem = bench.exercise("create-user")["problem"].clone();
    assert_eq!(problem["error"], "spending-limit");
    // Nor when what has been spent cannot be read.
    let taken = common::take(&app.paths.data.join("spent.json"));
    bench.ask("create-user", None);
    assert_eq!(bench.exercise("create-user")["problem"]["error"], "files");
    assert_eq!(app.count_spending().unwrap_err().code, Code::Files);
    drop(taken);
    assert_eq!(power(), "saved");
    app.change_power(&bench.lab(), "on").unwrap();
    common::wait(app);
    assert_eq!(power(), "saved");
    app.change_settings(&json!({ "cloud-limit": 0 })).unwrap();
    assert!(app.warnings().is_empty());
    begin("create-user");
    assert_eq!(power(), "on");

    // Without a connection, what is in this computer is deleted, and the rest later.
    let lab = bench.lab();
    let known = bench.app.connections().unwrap();
    let mut known = known.as_array().unwrap().iter();
    let account = known.find(|one| one["name"] == "cloud:aws").unwrap();
    assert_eq!(account["labs"], 1);
    cloud.state().is_unreachable = true;
    bench.app.delete_lab(&lab).unwrap();
    let left = bench.labs()[0].clone();
    assert_eq!(left["problem"]["error"], "unreachable");
    assert_eq!((fake.names().len(), resources().len()), (0, 3));
    cloud.state().is_unreachable = false;
    bench.app.delete_lab(&lab).unwrap();
    bench.assert_nothing_left();
    assert_eq!(resources(), [mine]);
}

/// The names of what a lab says that it has in the account, and whether its key is closed because of another
/// one.
fn in_account(app: &Arc<App>, lab: &str) -> (Vec<String>, bool) {
    wait(app);
    let labs = app.labs().unwrap()["labs"].clone();
    let mut labs = labs.as_array().unwrap().iter();
    let space = &labs.find(|one| one["id"] == lab).unwrap()["space"];
    assert_eq!(space["unclear"], json!([]));
    let own = space["own"].as_array().unwrap().iter();
    let own = own.map(|one| one["id"].as_str().unwrap().to_string());
    (own.collect(), space["displaced"] == true)
}

/// Begins an exercise that can cost money. The answer is its lab.
fn begin(bench: &Bench, id: &str) -> String {
    let opened = bench.app.open_exercise(&bench.key, id, "es", None, true);
    opened.unwrap();
    let view = bench.exercise(id);
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    view["lab"]["id"].as_str().unwrap().to_string()
}

#[test]
fn only_the_labs_that_make_the_same_things_wait_for_each_other() {
    let part = |file: &str| format!("certifications/other-environments/{file}.toml");
    let (lab, scenario) = (part("labs/clock"), part("scenarios/clock"));
    let exercise = part("exercises/set-clock");
    let (bench, cloud) = bench_with_account(
        "turns-in-account",
        &[
            (
                &lab,
                "",
                "title = \"The time\"\n\n[cloud]\nservice = \"aws\"\n\
                 permissions = [\"Create and delete the options of the time\"]\n\
                 resources = [\"AWS::EC2::DHCPOptions\"]\n",
            ),
            (&scenario, "", "title = \"The time\"\nlab = \"clock\"\n"),
            (&exercise, "scenario = \"door\"", "scenario = \"clock\""),
        ],
    );
    let app = &bench.app;
    let first = begin(&bench, "create-network");
    let stuck = |name: Option<&str>| {
        let mut state = cloud.state();
        state.account.as_mut().unwrap().stuck = name.map(str::to_string);
    };
    // What another one is making takes minutes.
    stuck(Some("annex"));
    let open = |id: &str| app.open_exercise(&bench.key, id, "es", None, true);
    open("add-room").unwrap();
    open("set-clock").unwrap();
    let busy = |id: &str| app.exercise(&bench.key, id, "es").unwrap()["busy"] == true;
    // Until it is being made, the turn is still free.
    let is_made = || cloud.state().account.as_ref().unwrap().is_waited;
    let start = Instant::now();
    while (busy("set-clock") || !is_made()) && start.elapsed() < Duration::from_secs(30) {
        thread::sleep(Duration::from_millis(5));
    }
    let waited = (busy("set-clock"), busy("add-room"));
    // Whoever waits can give up.
    let place = app.lab(&first).unwrap().place();
    let entered = thread::scope(|scope| {
        let entered = scope.spawn(|| app.enter_space(&first));
        while !busy("create-network") {
            thread::sleep(Duration::from_millis(5));
        }
        app.cancel(&place);
        let start = Instant::now();
        while !entered.is_finished() && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(5));
        }
        stuck(None);
        entered.join().unwrap()
    });
    assert_eq!(waited, (false, true));
    assert_eq!(entered.err().unwrap().code, Code::Cancelled);
    for id in ["add-room", "set-clock"] {
        assert!(bench.exercise(id)["problem"].is_null());
    }
}

#[test]
fn a_page_knows_while_a_lab_is_entered_and_when_it_ends() {
    let (bench, cloud) = bench_with_account("events-in-account", &[]);
    let app = &bench.app;
    let lab = begin(&bench, "create-network");
    let stuck = |name: Option<&str>| {
        let mut state = cloud.state();
        state.account.as_mut().unwrap().stuck = name.map(str::to_string);
    };
    let page = app.events.listen();
    // How the lab is once a page has been told of everything that has changed.
    let told = || {
        let is_told = page.next(Duration::from_secs(5)).is_ok();
        while page.next(Duration::from_millis(200)).is_ok() {}
        let labs = app.labs().unwrap()["labs"].clone();
        is_told.then(|| labs[0]["busy"] == true)
    };
    stuck(Some("key"));
    thread::scope(|scope| {
        let entered = scope.spawn(|| app.enter_space(&lab).map(drop));
        let during = told();
        stuck(None);
        entered.join().unwrap().unwrap();
        assert_eq!((during, told()), (Some(true), Some(false)));
    });
}

#[test]
fn what_the_account_shows_late_is_told_although_nobody_had_its_key() {
    let (bench, cloud) = bench_with_account("late-in-account", &[]);
    // The connection is lost once it is made, and the list does not have it yet when its lab is deleted.
    let lag = vec![Lag::Cut, Lag::Late, Lag::Late, Lag::Late];
    cloud.state().account.as_mut().unwrap().lag = lag;
    let id = "create-network";
    let opened = bench.app.open_exercise(&bench.key, id, "es", None, true);
    opened.unwrap();
    assert_eq!(bench.exercise(id)["problem"]["error"], "unreachable");
    let made = json!([{ "kind": "AWS::EC2::VPC", "id": "warehouse-2" }]);
    assert_eq!(bench.labs()[0]["space"]["unclear"], made);
}

/// Its key is of no use since then. If it went on written down as open, what the learner makes later by other means
/// would be of the lab, and it would be deleted with it.
#[test]
fn a_lab_is_closed_although_nobody_can_look_at_what_it_made() {
    let (bench, cloud) = bench_with_account("closed-unread", &[]);
    let app = &bench.app;
    let first = begin(&bench, "create-network");
    let second = begin(&bench, "add-room");
    let space = |lab: &str| app.paths.labs.join(lab).join("space.json");
    let taken = common::take(&space(&first));
    assert_eq!(app.stop_labs().unwrap_err().code, Code::Files);
    drop(taken);
    let written: Value = serde_json::from_slice(&fs::read(space(&second)).unwrap()).unwrap();
    assert!(written["sealed"].is_number());
    let mut all: Vec<Arc<dyn Provider>> = vec![Arc::new(bench.fake.clone())];
    all.push(Arc::new(cloud.clone()));
    let app = reopen_with(&bench.folder, Environments::new(all), &bench.desk);
    let mut state = cloud.state();
    let account = state.account.as_mut().unwrap();
    assert!(account.keys.values().all(|is_open| !is_open));
    let own = account.make("AWS::EC2::VPC", "by-hand", &Value::Null);
    drop(state);
    app.grade(&second).unwrap();
    assert!(!in_account(&app, &second).0.contains(&own));
    // Its key can be used again.
    let again = app.open_exercise(&bench.key, "add-room", "es", None, true);
    again.unwrap();
    wait(&app);
    let view = app.exercise(&bench.key, "add-room", "es").unwrap();
    assert_eq!(view["problem"], Value::Null);
}

/// What it has in the account is in another file, and the rest could cost money for as long as it cannot be read.
#[test]
fn a_lab_in_the_account_is_deleted_although_the_record_of_another_one_cannot_be_read() {
    let (bench, cloud) = bench_with_account("unread-neighbour", &[]);
    let app = &bench.app;
    let first = begin(&bench, "create-network");
    let second = begin(&bench, "add-room");
    let of_second = in_account(app, &second);
    let is_open = |lab: &str| {
        let state = cloud.state();
        let mut keys = state.account.as_ref().unwrap().keys.iter();
        *keys.find(|(name, _)| name.contains(lab)).unwrap().1
    };
    let taken = common::take(&app.paths.labs.join(&second).join("lab.json"));
    assert_eq!(begin(&bench, "create-network"), first);
    assert_eq!((is_open(&first), is_open(&second)), (true, false));
    app.delete_lab(&first).unwrap();
    wait(app);
    assert!(!app.paths.labs.join(&first).exists());
    drop(taken);
    assert_eq!(in_account(app, &second), (of_second.0, true));
}

#[test]
fn what_a_lab_has_in_the_account_is_not_of_another_one() {
    let (bench, cloud) = bench_with_account("two-in-account", &[]);
    let app = &bench.app;
    let begin = |id: &str| begin(&bench, id);
    let make = |name: &str| {
        let mut state = cloud.state();
        let space = state.account.as_mut().unwrap();
        space.make("AWS::EC2::VPC", name, &Value::Null)
    };
    let there = || {
        let state = cloud.state();
        let all = state.account.as_ref().unwrap().resources.iter();
        all.map(|(_, one)| one.id.clone()).collect::<Vec<_>>()
    };
    let is_open = |lab: &str| {
        let state = cloud.state();
        let mut keys = state.account.as_ref().unwrap().keys.iter();
        *keys.find(|(name, _)| name.contains(lab)).unwrap().1
    };

    let first = begin("create-network");
    make("lumen");
    let second = begin("add-room");
    assert_ne!(first, second);
    assert_eq!((is_open(&first), is_open(&second)), (false, true));
    let own = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    assert_eq!(
        in_account(app, &first),
        (own(&["lumen-3", "warehouse-2"]), true)
    );
    assert_eq!(
        in_account(app, &second),
        (own(&["cellar-5", "annex-4"]), false)
    );

    // The learner begins the first one again, and what they had just made in the second one stays there.
    make("attic");
    begin("create-network");
    assert_eq!((is_open(&first), is_open(&second)), (true, false));
    assert_eq!(in_account(app, &first), (own(&["warehouse-7"]), false));
    let of_second = (own(&["cellar-5", "annex-4", "attic-6"]), true);
    assert_eq!(in_account(app, &second), of_second);
    // Nor while it cannot be known what the other one has.
    for record in ["lab.json", "space.json"] {
        let taken = common::take(&app.paths.labs.join(&second).join(record));
        app.grade(&first).unwrap();
        wait(app);
        drop(taken);
        assert_eq!(in_account(app, &first), (own(&["warehouse-7"]), false));
    }
    // What is said not to be of a lab is not taken by the other one without asking.
    let kept = [("AWS::EC2::VPC".to_string(), "attic-6".to_string())];
    app.claim_resources(&second, &kept, false).unwrap();
    let unclear = app
        .lab(&first)
        .unwrap()
        .folder(&app.paths)
        .join("space.json");
    let unclear: Value = serde_json::from_slice(&fs::read(unclear).unwrap()).unwrap();
    assert_eq!(unclear["unclear"], json!(kept));
    app.claim_resources(&first, &kept, false).unwrap();
    app.delete_lab(&second).unwrap();
    wait(app);
    app.grade(&first).unwrap();
    assert_eq!(in_account(app, &first).0, ["warehouse-7"]);
    assert_eq!(there(), ["mine-1", "attic-6", "warehouse-7"]);

    // The one that is closed is deleted without touching the other one.
    let second = begin("add-room");
    app.delete_lab(&first).unwrap();
    wait(app);
    let of_second = own(&["cellar-9", "annex-8"]);
    assert_eq!(in_account(app, &second), (of_second.clone(), false));
    assert_eq!(there(), ["mine-1", "attic-6", "annex-8", "cellar-9"]);

    // The learner deletes in one what the other one had, and makes it again.
    let first = begin("create-network");
    assert_eq!(in_account(app, &second), (of_second, true));
    let look = || {
        app.grade(&first).unwrap();
        in_account(app, &first).0
    };
    let take = |name: &str| {
        let mut state = cloud.state();
        let all = &mut state.account.as_mut().unwrap().resources;
        let place = all.iter().position(|(known, _)| known == name);
        all.remove(place.unwrap())
    };
    let annex = take("annex");
    assert_eq!(look(), ["warehouse-10"]);
    let state = || cloud.state();
    state().account.as_mut().unwrap().resources.push(annex);
    assert_eq!(look(), ["annex-8", "warehouse-10"]);
    assert_eq!(in_account(app, &second), (own(&["cellar-9"]), true));

    // Whoever can change what works with a role acts as it, although it is of another lab.
    make("role");
    look();
    let opened = app.open_exercise(&bench.key, "add-room", "es", None, true);
    opened.unwrap();
    let refused = bench.exercise("add-room")["problem"].clone();
    assert_eq!(refused["error"], "roles-in-account");
    assert_eq!((is_open(&first), is_open(&second)), (false, false));
    take("role");

    // Entering is enough to open one again.
    app.enter_space(&second).unwrap();
    assert_eq!((is_open(&first), is_open(&second)), (false, true));
    assert!(!in_account(app, &second).1);
    assert!(in_account(app, &first).1);
}

#[test]
fn an_empty_machine_is_only_for_the_learner() {
    let folder = "certifications/small-network";
    let lab = format!("{folder}/labs/network.toml");
    let exercise = format!("{folder}/exercises/copy-notice.toml");
    let last = r#"interfaces = [{ network = "back", address = "{{var.storage-address}}" }]"#;
    let blank = r#"
[[machines]]
id = "blank"
empty = true
cpus = { minimum = 1, ideal = 2 }
memory-mib = { minimum = 1024, ideal = 4096 }
disk-gib = 8
interfaces = [{ network = "back" }]

[[prepare]]
machine = "web"
run = "groupadd net-{{machine.blank.mac}}"
"#;
    let objective = r#"
[[objectives]]
id = "installed"
title = "Está instalada"
checks = [{ kind = "port", machine = "blank", from = "storage", port = 22 }]
"#;
    let bench = bench_with(
        "empty",
        "small-network",
        &[
            (&lab, last, &format!("{last}\n{blank}")),
            (&lab, "variables =", "keep-prepared = true\nvariables ="),
            (
                &exercise,
                "\n[[objectives]]",
                &format!("{objective}\n[[objectives]]"),
            ),
        ],
    );
    let (fake, app) = (&bench.fake, &bench.app);
    let view = bench.open("copy-notice");
    let machine = |view: &Value| {
        let machines = view["lab"]["machines"].as_array().unwrap().iter();
        let mut machines = machines.filter(|machine| machine["empty"] == true);
        machines.next().unwrap().clone()
    };
    let shown = machine(&view);
    assert!(shown["access"].is_null() && shown["console"].is_string());
    assert!(shown["internet"] == false && shown["memory-mib"] == 1024);
    let hardware = shown["addresses"]["back"].as_str().unwrap().to_string();
    assert_eq!(hardware.len(), 17);
    let expected = format!("net-{hardware}");
    let knows = || {
        fake.state()
            .machine("-web")
            .inside
            .groups
            .contains(&expected)
    };
    assert!(knows());
    let first = app.lab(&bench.lab()).unwrap();
    let access = fs::read_to_string(first.folder(&app.paths).join("ssh")).unwrap();
    assert!(access.contains("Host web") && !access.contains("Host blank"));

    // The machine that reaches it knows the address that it should have.
    bench.grade("copy-notice");
    let address = first.address("blank").unwrap();
    let reached = fake.state().reached.clone();
    assert!(
        reached
            .iter()
            .any(|(from, to)| from.ends_with("-storage") && *to == address)
    );

    // Its button is pressed, because there is nothing to ask it, and the learner can also do it.
    let pressed = fake.state().machine("-blank").pressed;
    app.change_power(&first.id, "off").unwrap();
    wait(app);
    assert_eq!(fake.state().machine("-blank").pressed, pressed + 1);
    app.change_power(&first.id, "on").unwrap();
    wait(app);
    let starts = |machine: &str| fake.state().machine(machine).starts;
    let before = (starts("-blank"), starts("-web"));
    app.press_power(&first.id, "blank").unwrap();
    wait(app);
    assert_eq!((starts("-blank"), starts("-web")), (before.0 + 1, before.1));
    assert!(app.press_power(&first.id, "web").is_err());
    app.save_point(&first.id, "Antes de instalar").unwrap();
    wait(app);

    // What was kept already knows its card.
    app.delete_lab(&first.id).unwrap();
    bench.assert_nothing_left();
    let view = bench.open("copy-notice");
    assert!(app.lab(&bench.lab()).unwrap().kept.is_some());
    assert_eq!(machine(&view)["addresses"]["back"], hardware);
    assert!(knows());
    app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();

    fake.state().without_network_start = true;
    let problems = bench.exercise("copy-notice")["problems"].clone();
    assert_eq!(problems, json!(["network-start"]));
}

#[test]
fn a_linux_that_nobody_prepares_is_entered_by_its_console() {
    let bare = "initialization = \"none\"\ncredentials = { user = \"root\", password = \"\" }";
    let page = "disk-gib = 8\npages = [{ id = \"panel\", title = \"Panel\", port = 80 }]";
    let changes = [
        (IMAGE, "initialization = \"cloud-init\"", bare),
        (SERVER, "disk-gib = 8", page),
    ];
    let bench = bench_with("plain", "single-server", &changes);
    let (fake, app) = (&bench.fake, &bench.app);
    assert_eq!(bench.exercise("create-user")["problems"], json!([]));
    let view = bench.open("create-user");
    let shown = view["lab"]["machines"][0].clone();
    assert!(shown["access"].as_str().unwrap().contains("--console"));
    assert_eq!(
        (&shown["user"], &shown["password"]),
        (&json!("root"), &json!(""))
    );
    // No other machine can reach its page, and that is said before trying.
    assert_eq!(
        (&shown["reach"], &shown["pages"][0]["id"]),
        (
            &json!({ "machine": null, "address": null }),
            &json!("panel")
        )
    );
    let refused = app.open_page(&bench.lab(), "server", "panel").unwrap_err();
    assert_eq!(refused.code, Code::InvalidRequest);
    // The application has left the console as it was, for whoever comes next.
    assert_eq!(fake.state().machine("").user, None);
    let lab = app.lab(&bench.lab()).unwrap();
    let access = fs::read_to_string(lab.folder(&app.paths).join("ssh")).unwrap();
    assert_eq!(access, "");

    // The rest is as in any other.
    bench.create_user();
    let passed = bench.grade("create-user");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    app.change_power(&lab.id, "off").unwrap();
    wait(app);
    bench.open("create-user");
    app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();

    fake.state().without_console = true;
    assert_eq!(bench.exercise("create-user")["problems"], json!(["image"]));
}

/// A device of which nobody has said how to talk with it.
const MUTE: &str = r#"title = "Un equipo callado"
os = "other"
architecture = "x86-64"
credentials = { user = "root", password = "" }

[[sources]]
kind = "disk"
providers = ["hyper-v", "kvm", "proxmox"]
url = "https://127.0.0.1:1/mute.raw"
format = "raw"
checksum = "sha256:0000000000000000000000000000000000000000000000000000000000000000"
size-mib = 1
"#;

#[test]
fn a_device_that_only_the_learner_understands_can_be_in_a_lab() {
    let folder = "certifications/small-network";
    let place = |file: &str| format!("{folder}/{file}.toml");
    let last = r#"interfaces = [{ network = "back", address = "{{var.storage-address}}" }]"#;
    let machine = r#"
[[machines]]
id = "mute"
image = "mute"
cpus = { minimum = 1, ideal = 1 }
memory-mib = { minimum = 256, ideal = 256 }
disk-gib = 1
interfaces = [{ network = "back" }]
"#;
    let bench = bench_with(
        "mute-device",
        "small-network",
        &[
            (&place("images/mute"), "", MUTE),
            (&place("labs/network"), last, &format!("{last}\n{machine}")),
        ],
    );
    let (fake, app) = (&bench.fake, &bench.app);
    assert_eq!(bench.exercise("copy-notice")["problems"], json!([]));

    bench.place_image_of(&bench.key, "mute");
    let view = bench.open("copy-notice");
    let machines = view["lab"]["machines"].as_array().unwrap().iter();
    let shown = machines.clone().find(|one| one["id"] == "mute").unwrap();
    let access = shown["access"].as_str().unwrap();
    assert!(access.contains("--console") && access.contains("mute"));

    // The others are graded.
    let graded = bench.grade("copy-notice");
    assert_eq!(graded["objectives"][0]["result"]["achieved"], false);

    // It goes with the others in all that is done with the lab.
    let id = bench.lab();
    let power = || fake.state().machine("-mute").power;
    for (how, expected) in [
        ("saved", Power::Saved),
        ("on", Power::On),
        ("off", Power::Off),
        ("on", Power::On),
    ] {
        app.change_power(&id, how).unwrap();
        wait(app);
        assert_eq!(bench.labs()[0]["problem"], Value::Null);
        assert!(power() == expected, "{how}");
    }
    app.save_point(&id, "Antes de tocarlo").unwrap();
    wait(app);
    bench.open("copy-notice");
    assert!(power() == Power::On);
    app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();

    fake.state().without_console = true;
    assert_eq!(bench.exercise("copy-notice")["problems"], json!(["image"]));
}

#[test]
fn a_lab_of_another_version_can_only_be_deleted() {
    let bench = bench("foreign");
    // One says that it is of a later version, and the other one only has something else.
    let changes: [fn(&mut Value); 2] = [
        |record| record["format"] = json!(1000),
        |record| record["machines"] = json!({ "server": "other" }),
    ];
    let foreign = |change: fn(&mut Value)| {
        bench.open("create-user");
        let id = bench.lab();
        let file = bench.app.paths.labs.join(&id).join("lab.json");
        let made = bench.fake.names();
        let mut record = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        change(&mut record);
        fs::write(&file, record.to_string()).unwrap();
        let labs = bench.app.labs().unwrap();
        assert_eq!(labs["labs"], json!([]));
        assert_eq!(labs["foreign"][0]["id"], json!(id));
        assert!(labs["foreign"][0]["title"].is_string());
        // A start does not touch it.
        let again = reopen(&bench.folder, &bench.fake, &bench.desk);
        wait(&again);
        assert_eq!(bench.fake.names(), made);
        id
    };
    for change in changes {
        let id = foreign(change);
        // Without an answer, nothing of it is forgotten.
        bench.fake.state().is_missing = true;
        assert!(bench.app.delete_lab(&id).is_err());
        assert_eq!(bench.app.labs().unwrap()["foreign"][0]["id"], json!(id));
        bench.fake.state().is_missing = false;
        bench.app.delete_lab(&id).unwrap();
        wait(&bench.app);
        bench.assert_nothing_left();
    }
    foreign(changes[0]);
    bench.app.erase().unwrap();
    bench.assert_nothing_left();
}

/// What the learner has not connected now answers nothing, and it goes on being paid.
#[test]
fn a_lab_of_another_version_is_not_deleted_without_its_server() {
    for is_gone in [false, true] {
        let mut bench = bench(&format!("foreign-server-{is_gone}"));
        let server = bench.fake.clone();
        server.state().server = Some(1);
        bench.place_image();
        bench.open("create-user");
        let (id, made) = (bench.lab(), server.names());
        let both: [Arc<dyn Provider>; 2] = [Arc::new(Fake::default()), Arc::new(server.clone())];
        bench.app = reopen_with(&bench.folder, Environments::new(both.into()), &bench.desk);
        let app = &bench.app;
        let file = app.paths.labs.join(&id).join("lab.json");
        let whole = fs::read(&file).unwrap();

        // Whoever leaves the server leaves in it what is there.
        let refused = |app: &Arc<App>| app.disconnect("proxmox").unwrap_err().code;
        fs::write(&file, "{").unwrap();
        assert_eq!(refused(app), Code::LabsExist);
        let mut record: Value = serde_json::from_slice(&whole).unwrap();
        record["format"] = json!(1000);
        fs::write(&file, record.to_string()).unwrap();
        assert_eq!(refused(app), Code::LabsExist);
        assert_eq!(app.labs().unwrap()["foreign"][0]["elsewhere"], "proxmox");

        let settings = app.paths.data.join("connections.json");
        fs::write(&settings, "{}").unwrap();
        server.state().is_unknown = true;
        let taken = common::take(&settings);
        assert_eq!(app.delete_lab(&id).unwrap_err().code, Code::Files);
        drop(taken);
        for refused in [app.delete_lab(&id), app.erase()] {
            assert_eq!(refused.unwrap_err().code, Code::NoConnection);
        }
        assert_eq!(fs::read(&file).unwrap(), record.to_string().as_bytes());
        assert_eq!(server.names(), made);
        if is_gone {
            app.forget_lab(&id).unwrap();
            wait(app);
            assert_eq!(app.labs().unwrap()["foreign"], json!([]));
            assert!(!app.paths.labs.join(&id).exists());
            assert_eq!(server.names(), made);
            continue;
        }
        server.state().is_unknown = false;
        app.delete_lab(&id).unwrap();
        bench.assert_nothing_left();
        app.disconnect("proxmox").unwrap();

        // What is in this computer can always be deleted.
        bench.open("create-user");
        let id = bench.lab();
        let file = app.paths.labs.join(&id).join("lab.json");
        let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        record["format"] = json!(1000);
        fs::write(&file, record.to_string()).unwrap();
        assert_eq!(app.labs().unwrap()["foreign"][0]["elsewhere"], Value::Null);
        assert_eq!(app.forget_lab(&id).unwrap_err().code, Code::InvalidRequest);
        assert_eq!(fs::read(&file).unwrap(), record.to_string().as_bytes());
    }
}

#[test]
fn what_is_not_installed_does_not_keep_a_lab_of_another_version() {
    let mut bench = bench("foreign-alone");
    let absent = Fake::default();
    absent.state().is_container = true;
    absent.state().is_missing = true;
    bench.open("create-user");
    let id = bench.lab();
    let file = bench.app.paths.labs.join(&id).join("lab.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    record["format"] = json!(1000);
    fs::write(&file, record.to_string()).unwrap();
    // Someone has deleted its machines.
    let (fake, folder) = (&bench.fake, bench.app.paths.labs.join(&id));
    let found = fake.list(&common::prefix(&id)).unwrap();
    for machine in found.machines {
        fake.remove_machine(&machine.name, &folder).unwrap();
    }
    for network in found.networks {
        fake.remove_network(&network).unwrap();
    }
    let environments: Vec<Arc<dyn Provider>> =
        vec![Arc::new(bench.fake.clone()), Arc::new(absent.clone())];
    bench.app = reopen_with(&bench.folder, Environments::new(environments), &bench.desk);
    // It could be there, and nobody can look.
    assert!(bench.app.delete_lab(&id).is_err());
    absent.state().is_absent = true;
    bench.app.delete_lab(&id).unwrap();
    wait(&bench.app);
    assert_eq!(bench.app.labs().unwrap()["foreign"], json!([]));
}

/// Leaves the lab as if the application had been killed while it went back to the last point, when the
/// environment has ended that by itself.
fn go_back_alone(bench: &Bench) {
    let lab = bench.lab();
    let record = bench.folder.join("app/labs").join(&lab).join("lab.json");
    let mut content: Value = serde_json::from_str(&fs::read_to_string(&record).unwrap()).unwrap();
    let mut points = content["points"].as_array().unwrap().iter().rev();
    let point = points.find(|point| point["title"].is_string()).unwrap()["id"].clone();
    content["unsettled"] = point.clone();
    content["returning"] = json!(true);
    fs::write(&record, content.to_string()).unwrap();
    let mut state = bench.fake.state();
    let made = state.machine("");
    made.inside = made.points[point.as_str().unwrap()].0.clone();
    made.power = Power::On;
}

#[test]
fn going_back_alone_closes_the_attempt_that_is_left() {
    let bench = bench("went-back-from");
    bench.open("create-group");
    bench.app.save_point(&bench.lab(), "Before").unwrap();
    wait(&bench.app);
    let left = bench.open("create-user")["attempt"]["id"].as_i64().unwrap();
    assert!(bench.grade("create-user")["finished"].is_null());
    go_back_alone(&bench);
    bench.app.finish_labs().unwrap();
    assert_eq!(
        bench.exercise("create-group")["attempt"]["title"],
        "Crear un grupo"
    );
    let left = exercise::view(&bench.app.store, left).unwrap();
    assert!(left["title"] == "Crear un usuario" && left["finished"].is_i64());
}

#[test]
fn what_is_done_after_going_back_alone_is_not_lost() {
    let bench = bench("went-back");
    bench.open("create-user");
    let lab = bench.lab();
    bench.app.save_point(&lab, "Before").unwrap();
    go_back_alone(&bench);
    bench.create_user();
    // What was not graded is not taken as wrong, and is in a point.
    bench.app.grade(&lab).unwrap();
    let view = bench.exercise("create-user");
    assert_eq!(view["problem"]["error"], Code::WentBack.name());
    let kept = bench.labs()[0]["points"].as_array().unwrap().clone();
    let titles: Vec<_> = kept.iter().map(|point| &point["title"]).collect();
    assert_eq!(titles, ["", "Before"]);
    let kept = kept[0]["id"].as_str().unwrap();
    bench.app.restore_point(&lab, kept).unwrap();
    assert_eq!(bench.grade("create-user")["points"], 4.0);
}

#[test]
fn going_back_ends_although_a_machine_was_not_made_again_yet() {
    let bench = bench_with("between", "small-network", &[]);
    bench.open("publish-notice");
    bench.app.save_point(&bench.lab(), "Before").unwrap();
    wait(&bench.app);
    let turn_on = "systemctl enable --now web.service";
    bench.fake.learner_in("-web", turn_on);
    go_back_alone(&bench);
    {
        let mut state = bench.fake.state();
        let mut names = state.machines.keys();
        let name = names.find(|name| name.ends_with("-client")).unwrap();
        let name = name.clone();
        let made = state.machines.remove(&name).unwrap();
        state.between.insert(name, made);
    }
    bench.app.finish_labs().unwrap();
    wait(&bench.app);
    let lab = bench.labs()[0].clone();
    let machines = lab["machines"].as_array().unwrap();
    assert!(machines.iter().all(|machine| machine["power"] == "on"));
    // Nothing of what was being left is kept, and the point is still there.
    let points = lab["points"].as_array().unwrap().iter();
    let titles: Vec<_> = points.map(|point| &point["title"]).collect();
    assert_eq!(titles, ["Before"]);
    assert_eq!(bench.exercise("publish-notice")["problem"], Value::Null);
    bench.fake.learner_in("-web", turn_on);
    let passed = bench.grade("publish-notice");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
}

#[test]
fn going_back_ends_when_the_application_opens() {
    let bench = bench("ends-back");
    bench.open("create-user");
    bench.app.save_point(&bench.lab(), "Before").unwrap();
    bench.create_user();
    go_back_alone(&bench);
    bench.app.finish_labs().unwrap();
    assert_eq!(bench.labs()[0]["machines"][0]["power"], "on");
    assert_eq!(bench.exercise("create-user")["problem"], Value::Null);
    // From then on, what the learner does is what is graded.
    assert_eq!(bench.grade("create-user")["points"], 0.0);
    bench.create_user();
    assert_eq!(bench.grade("create-user")["points"], 4.0);
}

#[test]
fn what_a_rented_machine_takes_is_not_asked_of_the_learner() {
    let mut bench = bench("rented");
    let cloud = Fake::default();
    cloud.state().account = Some(Space::default());
    let both = Environments::new(vec![Arc::new(bench.fake.clone()), Arc::new(cloud)]);
    bench.app = reopen_with(&bench.folder, both, &bench.desk);
    let exam = || bench.app.exam(&bench.key, "accounts", "es").unwrap()["needs"].clone();
    let needs = || bench.exercise("create-user")["needs"].clone();
    assert_eq!(needs()["memory-mib"], 512);
    let change = json!({ "environment": "cloud:aws" });
    bench.app.change_settings(&change).unwrap();
    for name in ["memory-mib", "disk-mib", "download-mib"] {
        assert_eq!(needs()[name], 0, "{name}");
    }
    // An exam is not made there, and the learner knows it.
    assert_eq!(exam()["environments"], json!([null]));
    assert_eq!(exam()["memory-mib"], 512);
}

#[test]
fn an_exercise_says_that_the_chosen_place_cannot_hold_it() {
    let exercise = "certifications/single-server/exercises/create-user.toml";
    let console = "requires = [\"create-group\"]\nconsole = [\"server\"]";
    let changes = [(exercise, "requires = [\"create-group\"]", console)];
    let mut bench = bench_with("elsewhere", "single-server", &changes);
    let cloud = Fake::default();
    cloud.state().account = Some(Space::default());
    cloud.state().without_console = true;
    let both = Environments::new(vec![Arc::new(bench.fake.clone()), Arc::new(cloud)]);
    bench.app = reopen_with(&bench.folder, both, &bench.desk);
    let elsewhere = |id: &str| bench.exercise(id)["elsewhere"].clone();
    assert_eq!(elsewhere("create-user"), Value::Null);
    let change = json!({ "environment": "cloud:aws" });
    bench.app.change_settings(&change).unwrap();
    assert_eq!(elsewhere("create-user"), "cloud:aws");
    assert_eq!(elsewhere("create-group"), Value::Null);
}

#[test]
fn the_written_work_of_an_exercise_is_reviewed_once_it_is_right() {
    let exercise = "certifications/single-server/exercises/create-user.toml";
    let work = "[deliverable]\ntitle = \"Report\"\ninstructions = \"Name `{{var.user}}`.\"\nminutes = 15\n\
                checklist = [\"It names `{{var.user}}`.\", \"It is short.\"]\n\n[[objectives]]";
    let bench = bench_with(
        "works",
        "single-server",
        &[(exercise, "[[objectives]]", work)],
    );
    let view = bench.open("create-user");
    let id = view["attempt"]["id"].as_i64().unwrap();
    let work = &view["attempt"]["works"][0];
    let text = work["instructions"].as_str().unwrap();
    assert!(text.contains(&bench.value("user")), "{text}");
    // The points could say what is missing.
    assert!(work["checklist"].is_null() && work["until"].is_null());
    let review = |checked: Value| exercise::review(&bench.app.store, id, &checked);
    assert!(review(json!([[0]])).is_err());
    bench.create_user();
    let passed = bench.grade("create-user");
    let work = &passed["works"][0];
    let points = work["checklist"].as_array().unwrap();
    let named = format!("<code>{}</code>", bench.value("user"));
    assert!(points.len() == 2 && points[0].as_str().unwrap().contains(&named));
    let finished = passed["finished"].as_i64().unwrap();
    assert_eq!(work["until"], finished + 15 * 60);
    assert!(review(json!([["0"]])).is_err());
    review(json!([[1]])).unwrap();
    let view = exercise::view(&bench.app.store, id).unwrap();
    assert_eq!(view["works"][0]["checked"], json!([1]));
}

#[test]
fn a_machine_that_was_left_frozen_goes_on_when_the_application_opens() {
    // An environment can leave it so when it ends going back, and the application could have been killed
    // before or after writing down that it had ended.
    let bench = bench("frozen");
    bench.open("create-user");
    bench.app.save_point(&bench.lab(), "Before").unwrap();
    let power = || bench.fake.state().machine("").power;
    let until_on = || {
        let start = Instant::now();
        while power() != Power::On || bench.app.is_busy() {
            assert!(start.elapsed() < Duration::from_secs(20), "{:?}", power());
            thread::sleep(Duration::from_millis(5));
        }
    };
    for left in [Power::Off, Power::Saved, Power::Moving] {
        go_back_alone(&bench);
        bench.fake.state().machine("").power = left;
        bench.app.finish_labs().unwrap();
        until_on();
    }
    bench.fake.state().machine("").power = Power::Moving;
    bench.app.finish_labs().unwrap();
    until_on();
    // One that the learner has turned off stays so.
    bench.app.change_power(&bench.lab(), "off").unwrap();
    wait(&bench.app);
    bench.app.finish_labs().unwrap();
    thread::sleep(Duration::from_millis(500));
    wait(&bench.app);
    assert_eq!(power(), Power::Off);
}

#[test]
fn what_a_lab_takes_in_another_computer_is_known() {
    const MIB: u64 = 1024 * 1024;
    let bench = bench("server");
    let server = bench.fake.clone();
    server.state().server = Some(9 * 1024 * MIB);
    bench.place_image();
    bench.open("create-user");
    let lab = &bench.labs()[0];
    assert_eq!(lab["size"], 9 * 1024 * MIB);
    assert_eq!(lab["remote"], true);
    // Each one can take nine and a half, so half is still promised to this one, and not all of it.
    let start = || {
        bench
            .app
            .open_exercise(&bench.key, "mount-disk", "es", None, false)
    };
    server.state().disk_mib = Some(9 * 1024);
    start().unwrap();
    wait(&bench.app);
    let problem = bench.exercise("mount-disk")["problem"].clone();
    assert_eq!(problem["error"], "not-enough-disk");
    assert_eq!(problem["facts"]["environment"], "proxmox");
    assert_eq!(problem["facts"]["promised"], 512);
    server.state().disk_mib = Some(10 * 1024);
    start().unwrap();
    wait(&bench.app);
    assert_eq!(bench.exercise("mount-disk")["problem"], Value::Null);
    assert_eq!(bench.labs().len(), 2);
}

#[test]
fn what_needs_a_server_that_is_not_connected_says_so() {
    let bench = bench("not-connected");
    let key = bench.catalog.key("network-devices");
    bring(&bench.app, &key);
    let folder = bench.folder.join("app");
    let paths = Paths::create(&folder).unwrap();
    let simulator = Cml::new(&paths, common::connections(&folder), Vec::new());
    let environments: [Arc<dyn Provider>; 2] = [Arc::new(bench.fake.clone()), Arc::new(simulator)];
    let app = common::open_with(&folder, Environments::new(environments.into()));
    let view = app.exercise(&key, "join-routers", "es").unwrap();
    assert_eq!(view["problems"], json!(["connection"]));
    let view = app.exam(&key, "faro", "es").unwrap();
    assert_eq!(view["problems"], json!(["connection"]));
}

/// A cloud chooses the cards of its machines, and one that is in no network of the lab also has an address.
#[test]
fn a_machine_is_named_by_the_cards_that_it_has() {
    let crew = "certifications/single-server/scenarios/crew.toml";
    let words = "echo '{{machine.server.address}} {{machine.server.mac}}' > /card";
    let step = format!("variables = [\"crew\"]\n\n[[prepare]]\nrun = \"{words}\"");
    let step = (crew, "variables = [\"crew\"]", &*step);
    let alone = (
        SERVER,
        r#"interfaces = [{ network = "office", address = "10.30.0.10" }]"#,
        "",
    );
    let entrance = Card::given("02:00:00:00:00:0a", "192.168.255.244");
    let own = Card::given("02:00:00:00:00:0b", "10.30.0.10");
    for (name, changes, cards, expected) in [
        (
            "cards-own",
            &[step][..],
            vec![entrance.clone(), own],
            "10.30.0.10 02:00:00:00:00:0b",
        ),
        (
            "cards-entrance",
            &[step, alone],
            vec![entrance],
            "192.168.255.244 02:00:00:00:00:0a",
        ),
        (
            "cards-none",
            &[step, alone],
            Vec::new(),
            "127.0.0.1 00:00:00:00:00:00",
        ),
    ] {
        let bench = bench_with(name, "single-server", changes);
        bench.fake.state().cards = cards;
        bench.open("create-group");
        let mut state = bench.fake.state();
        assert_eq!(state.machine("-server").inside.files["/card"], expected);
    }
}
