//! Which exercises come out this time, among those that a scenario or an exam has.

use std::collections::BTreeMap;

use serde_json::Value;
use standard::ladder::{Ladder, Slot, Way};

use super::order::{ladder, names, sort};
use super::random::Random;

/// Draws among which the exam that is most like the others is chosen.
const SAMPLE: usize = 40;
/// How far from the average the minutes of an exam can be, as a part of them, and its level.
const CLOSE: (f64, f64) = (0.05, 1.0);
/// Times that another practice is looked for when it is the same as the last one.
const TRIES: usize = 20;
/// Much more than any two numbers that decide between exercises done the same times.
const STEP: u64 = 1 << 32;

/// The exercises that a `draw` can take of each block, among some of them.
pub fn slots(ladder: &Ladder, exercises: &Value, among: &[&str], draw: &Value) -> Vec<Slot> {
    let draw = draw.as_object().into_iter().flatten();
    let slots = draw.map(|(block, amount)| {
        let own = among
            .iter()
            .filter(|id| exercises[**id]["block"] == block.as_str());
        Slot {
            among: own.filter_map(|id| ladder.position(id)).collect(),
            amount: amount.as_u64().unwrap_or_default() as usize,
        }
    });
    slots.collect()
}

/// Those with the lowest number go first, and among those that have the same, any of them.
fn ranks(ladder: &Ladder, times: &BTreeMap<String, u64>, random: &mut Random) -> Vec<u64> {
    let all = 0..ladder.plain_rank().len();
    all.map(|position| {
        let times = times.get(ladder.id(position)).copied().unwrap_or(0);
        times * STEP + random.below(u128::from(STEP)) as u64
    })
    .collect()
}

/// The validator only looks for one draw, which is always possible even if this one is not found.
fn take(
    ladder: &Ladder,
    fixed: &[usize],
    slots: &[Slot],
    way: Way,
    rank: &[u64],
) -> Option<Vec<usize>> {
    let drawn = ladder.draw(fixed, slots, way, rank);
    drawn.or_else(|| ladder.draw(fixed, slots, way, &ladder.plain_rank()))
}

/// The exercises of a new practice, in order, or nothing if there cannot be one. `among` are those that can
/// be done here, `times` says how many each one has been done, and `last` was the previous practice.
pub fn practice(
    exercises: &Value,
    among: &[&str],
    draw: &Value,
    times: &BTreeMap<String, u64>,
    last: &[String],
    random: &mut Random,
) -> Option<Vec<String>> {
    let ladder = ladder(exercises);
    let slots = slots(&ladder, exercises, among, draw);
    let mut new = |times: &BTreeMap<String, u64>| {
        let rank = ranks(&ladder, times, random);
        let drawn = take(&ladder, &[], &slots, Way::Practice, &rank)?;
        Some(names(&ladder, sort(&ladder, drawn)))
    };
    let is_last = |drawn: &Vec<String>| {
        drawn.len() == last.len() && drawn.iter().all(|one| last.contains(one))
    };
    let first = new(times)?;
    if !is_last(&first) {
        return Some(first);
    }
    // Those done the fewest times can be always the same ones, so then all count the same.
    let others = (0..TRIES).filter_map(|_| new(&BTreeMap::new()));
    let other = others.into_iter().find(|drawn| !is_last(drawn));
    Some(other.unwrap_or(first))
}

/// The exercises of an exam, besides those that it always has. Of several draws, one that takes about as
/// long as the average and is about as hard.
pub fn exam(
    ladder: &Ladder,
    exercises: &Value,
    fixed: &[usize],
    slots: &[Slot],
    way: Way,
    random: &mut Random,
) -> Option<Vec<usize>> {
    let known: Vec<f64> = slots
        .iter()
        .flat_map(|slot| &slot.among)
        .filter_map(|one| exercises[ladder.id(*one)]["minutes"].as_f64())
        .collect();
    let usual = known.iter().sum::<f64>() / known.len().max(1) as f64;
    let weigh = |drawn: &[usize]| {
        let own = drawn.iter().map(|one| &exercises[ladder.id(*one)]);
        own.fold((0.0, 0.0), |(minutes, level), exercise| {
            let own = match exercise["level"].as_str() {
                Some("easy") => 1.0,
                Some("hard") => 3.0,
                _ => 2.0,
            };
            // What is not said is as usual.
            let lasts = exercise["minutes"].as_f64().unwrap_or(usual);
            (minutes + lasts, level + own)
        })
    };
    let mut draws = Vec::new();
    for _ in 0..SAMPLE {
        let rank = ranks(ladder, &BTreeMap::new(), random);
        let drawn = take(ladder, fixed, slots, way, &rank)?;
        draws.push((weigh(&drawn), drawn));
    }
    let count = draws.len() as f64;
    let minutes = draws.iter().map(|((minutes, _), _)| minutes).sum::<f64>() / count;
    let level = draws.iter().map(|((_, level), _)| level).sum::<f64>() / count;
    // How many times it is farther than what is close.
    let distance = |(own_minutes, own_level): (f64, f64)| {
        let margin = (minutes * CLOSE.0).max(f64::EPSILON);
        let minutes = (own_minutes - minutes).abs() / margin;
        minutes.max((own_level - level).abs() / CLOSE.1)
    };
    let closest = draws.into_iter().min_by(|(one, _), (other, _)| {
        // Any that is close is as good as the first one.
        let far = |weight| distance(weight).max(1.0);
        far(*one).total_cmp(&far(*other))
    });
    closest.map(|(_, drawn)| drawn)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::super::order::plan;
    use super::*;

    fn exercises() -> Value {
        let one = |block: &str, requires: &[&str], gives: &[&str], undoes: &[&str]| json!({ "block": block, "requires": requires, "gives": gives, "undoes": undoes });
        json!({
            "create": one("users", &[], &["user"], &[]),
            "create-number": one("users", &[], &["user"], &[]),
            "create-second": one("users", &[], &["second"], &[]),
            "allow": one("users", &["user"], &["admin"], &[]),
            "allow-file": one("users", &["user"], &["admin"], &[]),
            "forbid": one("users", &["admin"], &[], &["admin"]),
            "forbid-and-delete":
                one("users", &["admin", "second"], &[], &["admin", "second"]),
            "share": one("files", &["user"], &[], &[]),
            "own": one("files", &[], &[], &[]),
        })
    }

    fn all(exercises: &Value) -> Vec<&str> {
        let all = exercises.as_object().unwrap().keys();
        all.map(String::as_str).collect()
    }

    #[test]
    fn a_practice_goes_from_its_first_exercise_to_the_last_one() {
        let exercises = exercises();
        let mut random = Random::new(1);
        let mut seen = BTreeSet::new();
        let mut last = Vec::new();
        for turn in 0..400 {
            let draw = match turn % 3 {
                0 => json!({ "users": 1, "files": 1 }),
                1 => json!({ "users": 3, "files": 1 }),
                _ => json!({ "users": 4, "files": 2 }),
            };
            let times = BTreeMap::new();
            let drawn = practice(
                &exercises,
                &all(&exercises),
                &draw,
                &times,
                &last,
                &mut random,
            );
            let drawn = drawn.unwrap();
            assert_ne!(drawn, last);
            let mut done: Vec<String> = Vec::new();
            for one in &drawn {
                let plan = plan(&exercises, &done, &drawn, one).unwrap();
                assert!(!plan.again, "{one} after {done:?} of {drawn:?}");
                // What comes later is never solved for the learner.
                assert!(plan.apply.iter().all(|other| !drawn.contains(other)));
                done.extend(plan.apply);
                done.push(one.clone());
            }
            seen.insert(drawn.clone());
            last = drawn;
        }
        assert!(seen.len() > 60, "{}", seen.len());
    }

    #[test]
    fn skipping_all_but_the_last_one_solves_them_with_those_that_were_drawn() {
        let exercises = exercises();
        let mut random = Random::new(2);
        let draw = json!({ "users": 4 });
        for _ in 0..50 {
            let all = all(&exercises);
            let drawn = practice(&exercises, &all, &draw, &BTreeMap::new(), &[], &mut random);
            let drawn = drawn.unwrap();
            let plan = plan(&exercises, &[], &drawn, drawn.last().unwrap()).unwrap();
            assert!(
                plan.apply.iter().all(|one| drawn.contains(one)),
                "{drawn:?}"
            );
        }
    }

    #[test]
    fn those_done_the_fewest_times_go_first() {
        let exercises = json!({
            "a": { "block": "x" }, "b": { "block": "x" }, "c": { "block": "x" }, "d": { "block": "x" },
        });
        let mut random = Random::new(3);
        let mut times = BTreeMap::new();
        let mut last = Vec::new();
        for _ in 0..10 {
            let draw = json!({ "x": 2 });
            let all = all(&exercises);
            last = practice(&exercises, &all, &draw, &times, &last, &mut random).unwrap();
            for one in &last {
                *times.entry(one.clone()).or_insert(0) += 1;
            }
        }
        assert!(times.values().all(|times| *times == 5), "{times:?}");
    }

    #[test]
    fn a_practice_that_can_only_be_one_is_repeated() {
        let exercises = json!({ "a": { "block": "x" }, "b": { "block": "x" } });
        let last = ["a", "b"].map(str::to_string);
        let (draw, times) = (json!({ "x": 2 }), BTreeMap::new());
        let mut random = Random::new(4);
        let mut new = |among: &[&str]| {
            practice(&exercises, among, &draw, &times, &last, &mut random).map(|new| new.len())
        };
        assert_eq!(new(&["a", "b"]), Some(2));
        assert_eq!(new(&["a"]), None);
    }

    #[test]
    fn exams_take_about_the_same_time_and_are_as_hard() {
        let mut exercises = json!({});
        for number in 0..30 {
            let level = ["easy", "medium", "hard"][number % 3];
            exercises[format!("e{number}")] =
                json!({ "block": "x", "minutes": 2 + number % 11, "level": level });
        }
        let ladder = ladder(&exercises);
        let slots = slots(&ladder, &exercises, &all(&exercises), &json!({ "x": 10 }));
        let mut random = Random::new(5);
        for _ in 0..50 {
            let drawn = exam(&ladder, &exercises, &[], &slots, Way::Apart, &mut random).unwrap();
            let minutes = drawn
                .iter()
                .map(|one| exercises[ladder.id(*one)]["minutes"].as_u64());
            let minutes: u64 = minutes.map(Option::unwrap).sum();
            assert!((62..=76).contains(&minutes), "{minutes}");
        }
    }
}
