//! Practices, mock exams and tests that are drawn from a battery, with machines that only exist in memory.

mod common;

use std::collections::BTreeSet;

use common::machines::{Bench, bench_with};
use common::wait;
use platform::engine::variables::fill_with;
use platform::error::Code;
use platform::labs::lab::Lab;
use platform::practice;
use serde_json::{Value, json};

const NAME: &str = "night-shift";
const SCENARIO: &str = "shift";
/// Too much for the memory that the computer has.
const HUGE: (&str, &str, &str) = (
    "certifications/night-shift/labs/server.toml",
    "memory-mib = { minimum = 512, ideal = 1024 }",
    "memory-mib = { minimum = 900000, ideal = 900000 }",
);

fn shift(name: &str) -> Bench {
    let bench = bench_with(name, NAME, &[]);
    bench.place_image_of(&bench.key, "debian");
    bench
}

fn lab(bench: &Bench) -> Lab {
    bench.app.lab(&bench.lab()).unwrap()
}

/// Starts another practice, and returns its exercises.
fn draw(bench: &Bench) -> Vec<String> {
    let first = bench.app.open_practice(&bench.key, SCENARIO, "es").unwrap();
    let view = bench.exercise(&first);
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    let drawn = lab(bench).drawn;
    assert_eq!(drawn[0], first);
    drawn
}

/// Does in the machine what an exercise asks for, as its author does it.
fn solve(bench: &Bench, id: &str) {
    let lab = lab(bench);
    let mut steps = lab.exercise(id)["solve"].clone();
    fill_with(&mut steps, &lab.lookup(&lab.values_for(Some(id))));
    for step in steps.as_array().unwrap() {
        bench.fake.learner(step["run"].as_str().unwrap());
    }
}

fn pass(bench: &Bench, id: &str) {
    solve(bench, id);
    let attempt = bench.grade(id);
    assert_eq!(attempt["points"], attempt["maximum"], "{id}: {attempt}");
}

fn states(view: &Value) -> Vec<String> {
    let exercises = view["practice"]["exercises"].as_array().unwrap().iter();
    let states = exercises.map(|one| one["state"].as_str().unwrap().to_string());
    states.collect()
}

#[test]
fn a_practice_goes_on_from_one_exercise_to_the_next_and_the_other_one_is_different() {
    let bench = shift("draw");
    let overview = || bench.app.certification(&bench.key, "es").unwrap()["practices"][0].clone();
    let practice = overview();
    assert_eq!(
        (&practice["amount"], &practice["open"]),
        (&json!(5), &Value::Null)
    );
    assert_eq!(practice["problems"], json!([]));

    let mut last = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for _ in 0..4 {
        let drawn = draw(&bench);
        let id = bench.lab();
        assert_eq!(drawn.len(), 5);
        let own: BTreeSet<String> = drawn.iter().cloned().collect();
        assert_ne!(own, last);
        for (index, exercise) in drawn.iter().enumerate() {
            let view = bench.open(exercise);
            assert_eq!(states(&view)[index], "current");
            pass(&bench, exercise);
            let view = bench.exercise(exercise);
            assert_eq!(states(&view)[index], "passed");
            assert_eq!(view["next"]["id"], json!(drawn.get(index + 1)));
        }
        // Everything has happened in the same machine.
        assert_eq!(bench.lab(), id);
        assert_eq!(overview()["open"]["done"], 5);
        seen.extend(own.iter().cloned());
        last = own;
    }
    // Those that had not come out go first.
    assert_eq!(seen.len(), 10, "{seen:?}");
}

#[test]
fn what_is_skipped_is_solved_and_a_practice_can_be_repeated() {
    let bench = shift("draw-skip");
    let drawn = draw(&bench);
    let last = drawn.last().unwrap();
    let view = bench.open(last);
    let states = states(&view);
    assert_eq!(states[4], "current");
    assert!(
        states[..4]
            .iter()
            .all(|state| state == "solved" || state == "new")
    );
    pass(&bench, last);
    let old = lab(&bench);
    let attempt = bench.exercise(last)["attempt"]["id"].as_i64().unwrap();

    // The same exercises, in the same order and with the same values, whatever has been done since then.
    draw(&bench);
    bench.ask(&drawn[0], Some(attempt));
    let view = bench.exercise(&drawn[0]);
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    let new = lab(&bench);
    assert_eq!((&new.drawn, &new.values), (&old.drawn, &old.values));
    assert!(new.id != old.id && new.done.is_empty());
    let content = bench.app.content(&bench.key, "es").unwrap();
    let all = content.resolved["exercises"].as_object().unwrap().keys();
    let other = all.into_iter().find(|id| !drawn.contains(id)).unwrap();
    let wrong = bench
        .app
        .open_exercise(&bench.key, other, "es", Some(attempt), false);
    assert_eq!(wrong.unwrap_err().code, Code::OtherVersion);

    // Any other exercise can be done alone, and it ends the practice.
    assert_eq!(bench.exercise(other)["plan"]["leaves"], true);
    let view = bench.open(other);
    assert!(view["practice"].is_null() && view["next"].is_null());
    assert!(lab(&bench).drawn.is_empty());
}

#[test]
fn a_practice_that_could_not_begin_is_tried_again_as_it_was() {
    let bench = bench_with("draw-again", NAME, &[HUGE]);
    bench.place_image_of(&bench.key, "debian");
    let first = bench.app.open_practice(&bench.key, SCENARIO, "es").unwrap();
    let asked = |view: &Value| view["problem"]["facts"]["drawn"].clone();
    let view = bench.exercise(&first);
    assert_eq!(view["problem"]["error"], Code::NotEnoughMemory.name());
    let drawn = asked(&view);
    assert_eq!(drawn[0], json!(first));
    bench.ask(&first, None);
    assert_eq!(asked(&bench.exercise(&first)), drawn);
    let missing = bench.app.open_practice(&bench.key, "none", "es");
    assert_eq!(missing.unwrap_err().code, Code::NotFound);
}

#[test]
fn an_exam_has_as_many_tasks_of_each_block_as_it_says() {
    let bench = shift("draw-exam");
    for (exam, amounts) in [("round", (2, 1)), ("watch", (1, 2))] {
        let before = bench.app.exam(&bench.key, exam, "es").unwrap();
        let sections = before["sections"].as_array().unwrap();
        assert_eq!(sections.last().unwrap()["items"], 3);
        let id = bench.app.open_exam(&bench.key, exam, "es", None).unwrap();
        wait(&bench.app);
        let after = bench.app.exam(&bench.key, exam, "es").unwrap();
        assert!(after["problem"].is_null(), "{}", after["problem"]);
        let attempt = platform::exam::read(&bench.app.store, id).unwrap();
        let items = attempt.content["items"].as_array().unwrap().iter();
        let tasks: Vec<_> = items.filter(|item| item["kind"] == "exercise").collect();
        let of = |block: &str| tasks.iter().filter(|item| item["block"] == block).count();
        assert_eq!((of("accounts"), of("files")), amounts);
        bench.app.discard_exam(id).unwrap();
        wait(&bench.app);
    }
}

#[test]
fn a_test_takes_the_questions_asked_the_fewest_times() {
    let bench = shift("draw-test");
    let content = bench.app.content(&bench.key, "es").unwrap();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let id = practice::start(&bench.app.store, &content, "accounts").unwrap();
        let view = practice::view(&bench.app.store, id).unwrap();
        let questions = view["questions"].as_array().unwrap();
        assert_eq!(questions.len(), 2);
        for (position, question) in questions.iter().enumerate() {
            practice::answer(&bench.app.store, id, position, &json!("x")).unwrap();
            seen.push(question["text"].as_str().unwrap().to_string());
        }
    }
    let all: BTreeSet<_> = seen.iter().collect();
    assert_eq!(all.len(), 6, "{seen:?}");
}
