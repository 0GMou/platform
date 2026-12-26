//! What has to happen in a scenario before an exercise, from what the exercises declare.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use standard::certification::strings;

use crate::error::{Code, Error, Result};

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    /// The scenario has gone past this exercise, and has to be made again with the same values.
    pub again: bool,
    /// Exercises to apply before, in order.
    pub apply: Vec<String>,
}

/// `exercises` are those of the scenario, by id, and `done` those whose result is in place.
pub fn plan(exercises: &Value, done: &[String], target: &str) -> Result<Plan> {
    let needed = needed(exercises, target);
    let is_done = |id: &str| done.iter().any(|done| done == id);
    let undone = |id: &str| {
        let destroyers = done.iter().map(String::as_str);
        destroyers
            .filter(|other| *other != id && !needed.contains(other))
            .any(|other| strings(&exercises[other]["undoes"]).any(|undone| undone == id))
    };
    let again = is_done(target) || undone(target) || needed.iter().any(|id| undone(id));
    let mut left: Vec<&str> = needed.iter().copied().collect();
    left.retain(|id| again || !is_done(id));
    let apply = sort(exercises, left)?;
    Ok(Plan { again, apply })
}

/// What has to be solved before some exercises that are going to be done together, in order.
pub fn before(exercises: &Value, together: &[&str]) -> Result<Vec<String>> {
    let needed = together.iter().flat_map(|id| needed(exercises, id));
    let needed: BTreeSet<&str> = needed.filter(|id| !together.contains(id)).collect();
    sort(exercises, needed.into_iter().collect())
}

/// The exercises that have to happen before one, also through others.
fn needed<'a>(exercises: &'a Value, target: &str) -> BTreeSet<&'a str> {
    let mut needed = BTreeSet::new();
    let mut pending: Vec<&str> = strings(&exercises[target]["requires"]).collect();
    while let Some(id) = pending.pop() {
        if needed.insert(id) {
            pending.extend(strings(&exercises[id]["requires"]));
        }
    }
    needed
}

/// Changes the order of some exercises as little as possible, until each one goes after those that
/// have to happen before.
pub fn sort(exercises: &Value, mut left: Vec<&str>) -> Result<Vec<String>> {
    // Those that have to happen before each one: the ones that it needs, and the ones that are, or
    // require, something that it destroys.
    let mut requirers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for id in &left {
        for required in strings(&exercises[id]["requires"]) {
            requirers.entry(required).or_default().push(id);
        }
    }
    let mut before: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for id in &left {
        let undone = strings(&exercises[id]["undoes"]);
        let undone = undone.flat_map(|undone| {
            let requirers = requirers.get(undone).into_iter().flatten().copied();
            requirers.chain([undone])
        });
        let mut own = needed(exercises, id);
        own.extend(undone);
        own.remove(id);
        before.insert(id, own);
    }
    let mut sorted = Vec::new();
    let mut pending: BTreeSet<&str> = left.iter().copied().collect();
    while !left.is_empty() {
        let is_next = |id: &&str| !before[*id].iter().any(|other| pending.contains(other));
        let first = left.iter().position(is_next);
        // The standard guarantees that there is an order.
        let first = first.ok_or_else(|| Error::new(Code::InvalidCertification, left.join(", ")))?;
        let first = left.remove(first);
        pending.remove(first);
        sorted.push(first.to_string());
    }
    Ok(sorted)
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
        let plan = plan(&exercises(), &done, target).unwrap();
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
        let sorted = |ids: &[&str]| sort(&exercises(), ids.to_vec()).unwrap();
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
        let reversed = names.iter().rev().map(String::as_str).collect();
        assert_eq!(sort(&exercises, reversed).unwrap(), names);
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
}
