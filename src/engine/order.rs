//! What has to happen in a scenario before an exercise, from what the exercises declare.

use serde_json::Value;
use standard::ladder::Ladder;

use crate::error::{Code, Error, Result};

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    /// The scenario has gone past this exercise, and has to be made again with the same values.
    pub again: bool,
    /// Exercises to apply before, in order.
    pub apply: Vec<String>,
}

/// The exercises of a scenario, or of several, by id.
pub fn ladder(exercises: &Value) -> Ladder<'_> {
    let all = exercises.as_object().into_iter().flatten();
    Ladder::new(all.map(|(id, exercise)| (id.as_str(), exercise)))
}

/// `exercises` are those of the scenario, by id, and `done` those whose result is in place, as they were
/// done. Of those that do the same, one of `preferred` goes before the others.
pub fn plan(
    exercises: &Value,
    done: &[String],
    preferred: &[String],
    target: &str,
) -> Result<Plan> {
    let ladder = ladder(exercises);
    let find = |ids: &[String]| -> Vec<usize> {
        let positions = ids.iter().filter_map(|id| ladder.position(id));
        positions.collect()
    };
    let (done, preferred) = (find(done), find(preferred));
    let unknown = || Error::new(Code::NotFound, target);
    let target = ladder.position(target).ok_or_else(unknown)?;
    let mut rank = ladder.plain_rank();
    let count = rank.len() as u64;
    let others = |position: &usize| !preferred.contains(position);
    (0..rank.len())
        .filter(others)
        .for_each(|one| rank[one] += count);
    let before = |placed: &[usize]| {
        let mut all = ladder.missing(placed, &[target], &rank)?;
        all.push(target);
        let mut sorted = ladder.order(placed, &all)?;
        sorted.retain(|one| *one != target);
        Some(sorted)
    };
    let goes_on = |apply: &Vec<usize>| {
        let new: Vec<usize> = apply.iter().copied().chain([target]).collect();
        let is_past = |one: &usize| {
            let mut done = done.iter();
            done.any(|other| {
                one == other || ladder.are_alternatives(*other, *one) || ladder.undoes(*other, *one)
            })
        };
        !new.iter().any(is_past) && ladder.follows(&done, &new)
    };
    let (again, apply) = match before(&done).filter(goes_on) {
        Some(apply) => (false, apply),
        // The standard guarantees that there is a way.
        None => (true, before(&[]).ok_or_else(|| lost(ladder.id(target)))?),
    };
    let apply = names(&ladder, apply);
    Ok(Plan { again, apply })
}

/// The exercises that can take the place of those that go before one, because they leave what it requires.
/// Each one says another way of getting to it.
pub fn other_ways(exercises: &Value, target: &str) -> Result<Vec<String>> {
    let mut seen = plan(exercises, &[], &[], target)?.apply;
    let ladder = ladder(exercises);
    let position = ladder.position(target);
    let mut ways = Vec::new();
    for other in 0..ladder.plain_rank().len() {
        let id = ladder.id(other).to_string();
        if seen.contains(&id) || !position.is_some_and(|one| ladder.requires(one, other)) {
            continue;
        }
        let way = plan(exercises, &[], std::slice::from_ref(&id), target)?.apply;
        if way.contains(&id) {
            seen.extend(way);
            ways.push(id);
        }
    }
    Ok(ways)
}

fn lost(detail: &str) -> Error {
    Error::new(Code::InvalidCertification, detail)
}

pub fn names(ladder: &Ladder, positions: Vec<usize>) -> Vec<String> {
    let names = positions.into_iter().map(|one| ladder.id(one).to_string());
    names.collect()
}

/// What has to be solved before some exercises that are going to be done together, in order.
pub fn before(exercises: &Value, together: &[&str]) -> Result<Vec<String>> {
    let ladder = ladder(exercises);
    let targets: Vec<usize> = together
        .iter()
        .filter_map(|id| ladder.position(id))
        .collect();
    let missing = ladder.missing(&[], &targets, &ladder.plain_rank());
    let sorted = missing.and_then(|missing| {
        let all: Vec<usize> = missing.iter().chain(&targets).copied().collect();
        let mut sorted = ladder.order(&[], &all)?;
        sorted.retain(|one| missing.contains(one));
        Some(sorted)
    });
    let sorted = sorted.ok_or_else(|| lost(&together.join(", ")))?;
    Ok(names(&ladder, sorted))
}

/// Changes the order of some exercises as little as possible, until each one goes after those that
/// have to happen before. Those that could not happen one after another stay as they are.
pub fn sort(ladder: &Ladder, left: Vec<usize>) -> Vec<usize> {
    let missing = ladder.missing(&[], &left, &ladder.plain_rank());
    let sorted = missing.and_then(|missing| {
        let all: Vec<usize> = missing.iter().chain(&left).copied().collect();
        let mut sorted = ladder.order(&[], &all)?;
        sorted.retain(|one| left.contains(one));
        Some(sorted)
    });
    sorted.unwrap_or(left)
}

/// The same, by their ids.
pub fn sorted(exercises: &Value, ids: &[&str]) -> Vec<String> {
    let ladder = ladder(exercises);
    let positions = ids.iter().filter_map(|id| ladder.position(id));
    names(&ladder, sort(&ladder, positions.collect()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn exercises() -> Value {
        json!({
            "group": { "requires": [], "undoes": [] },
            "user": { "requires": ["group"], "undoes": [] },
            "share": { "requires": ["user"], "undoes": [] },
            "delete": { "requires": ["user"], "undoes": ["user"] },
            "after": { "requires": ["delete", "share"], "undoes": [] },
        })
    }

    fn planned(done: &[&str], target: &str) -> (bool, Vec<String>) {
        let done: Vec<String> = done.iter().map(|id| id.to_string()).collect();
        let plan = plan(&exercises(), &done, &[], target).unwrap();
        (plan.again, plan.apply)
    }

    fn applied(again: bool, apply: &[&str]) -> (bool, Vec<String>) {
        (again, apply.iter().map(|id| id.to_string()).collect())
    }

    #[test]
    fn what_is_missing_is_applied_in_order() {
        assert_eq!(planned(&[], "group"), applied(false, &[]));
        assert_eq!(planned(&[], "share"), applied(false, &["group", "user"]));
        assert_eq!(planned(&["group"], "share"), applied(false, &["user"]));
        assert_eq!(
            planned(&[], "after"),
            applied(false, &["group", "user", "share", "delete"])
        );
    }

    #[test]
    fn what_is_done_together_is_not_solved_before() {
        let before = |ids: &[&str]| before(&exercises(), ids).unwrap();
        assert_eq!(before(&["share"]), ["group", "user"]);
        assert_eq!(before(&["share", "user"]), ["group"]);
        assert_eq!(before(&["group", "user", "share"]), Vec::<String>::new());
    }

    #[test]
    fn a_list_is_sorted_with_what_it_has() {
        let sorted = |ids: &[&str]| sorted(&exercises(), ids);
        assert_eq!(sorted(&["share", "group"]), ["group", "share"]);
        assert_eq!(
            sorted(&["after", "delete", "share", "user"]),
            ["user", "share", "delete", "after"]
        );
    }

    #[test]
    fn a_long_chain_is_sorted_soon() {
        let mut exercises = json!({});
        for n in 0..1000 {
            let requires: Vec<_> = (0..n).rev().take(5).map(|n| format!("e{n}")).collect();
            exercises[format!("e{n}")] = json!({ "requires": requires, "undoes": [] });
        }
        let names: Vec<_> = (0..1000).map(|n| format!("e{n}")).collect();
        let reversed: Vec<&str> = names.iter().rev().map(String::as_str).collect();
        assert_eq!(sorted(&exercises, &reversed), names);
    }

    #[test]
    fn going_back_makes_the_scenario_again() {
        let done = ["group", "user", "delete"];
        assert_eq!(planned(&done, "share"), applied(true, &["group", "user"]));
        assert_eq!(planned(&done, "user"), applied(true, &["group"]));
        assert_eq!(planned(&["group"], "group"), applied(true, &[]));
        // What was destroyed on the way to the exercise is not a step back.
        assert_eq!(
            planned(&["group", "user", "share", "delete"], "after"),
            applied(false, &[])
        );
    }

    #[test]
    fn any_exercise_that_gives_a_state_is_enough() {
        let mut exercises = exercises();
        exercises["user"]["gives"] = json!(["account"]);
        exercises["other-user"] =
            json!({ "requires": ["group"], "undoes": [], "gives": ["account"] });
        exercises["share"]["requires"] = json!(["account"]);
        let planned = |done: &[&str], preferred: &[&str], target: &str| {
            let owned = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
            let plan = plan(&exercises, &owned(done), &owned(preferred), target).unwrap();
            (plan.again, plan.apply)
        };
        assert_eq!(
            planned(&[], &["other-user"], "share"),
            applied(false, &["group", "other-user"])
        );
        // The one that is done stays, whatever is preferred.
        let done = ["group", "user"];
        assert_eq!(
            planned(&done, &["other-user"], "share"),
            applied(false, &[])
        );
        assert_eq!(other_ways(&exercises, "share").unwrap(), ["user"]);
        assert_eq!(
            other_ways(&exercises, "group").unwrap(),
            Vec::<String>::new()
        );
        // Another way of doing it needs a new beginning.
        assert_eq!(planned(&done, &[], "other-user"), applied(true, &["group"]));
    }
}
