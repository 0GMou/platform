//! Chooses what an attempt of a mock exam asks, as its sections say.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use standard::certification::{list, strings};

use crate::engine::random::Random;
use crate::engine::{order, questions, variables};
use crate::error::Result;

/// The questions and exercises of an attempt, in the order in which they are shown. The questions
/// already have their values; the exercises receive them with their lab.
pub fn items(resolved: &Value, exam: &Value, random: &mut Random) -> Result<Vec<Value>> {
    let mut chosen = Vec::new();
    for (position, section) in list(&exam["sections"]).iter().enumerate() {
        let mut items = Vec::new();
        for id in strings(&section["questions"]) {
            let set = &resolved["questions"][id];
            let groups: Vec<&Value> = strings(&set["variables"])
                .map(|group| &resolved["variables"][group])
                .collect();
            let values = variables::generate(&groups, random)?;
            let set = questions::prepare(set, &values, random);
            items.extend(list(&set["questions"]).iter().map(|question| {
                json!({
                    "kind": "question",
                    "block": set["block"],
                    "introduction": set["introduction"],
                    "question": question,
                })
            }));
        }
        for id in strings(&section["exercises"]) {
            let exercise = &resolved["exercises"][id];
            items.push(json!({
                "kind": "exercise",
                "block": exercise["block"],
                "id": id,
                "exercise": exercise,
            }));
        }
        let count = section["count"].as_u64().map(|count| count as usize);
        let mut picked: Vec<usize> = (0..items.len()).collect();
        random.shuffle(&mut picked);
        picked.truncate(count.unwrap_or(items.len()));
        if section["shuffle"] == false {
            picked.sort();
        }
        let mut items: Vec<Value> = picked
            .into_iter()
            .map(|index| items[index].take())
            .collect();
        sort_exercises(&resolved["exercises"], &mut items)?;
        for item in &mut items {
            item["section"] = json!(position);
        }
        chosen.append(&mut items);
    }
    Ok(chosen)
}

/// Leaves the exercises in an order in which they could happen, without moving the questions.
fn sort_exercises(exercises: &Value, items: &mut [Value]) -> Result<()> {
    let is_exercise = |item: &Value| item["kind"] == "exercise";
    let before: Vec<Value> = items
        .iter()
        .filter(|item| is_exercise(item))
        .cloned()
        .collect();
    let ids = before.iter().filter_map(|item| item["id"].as_str());
    let sorted = order::sort(exercises, ids.collect())?;
    let places = items.iter_mut().filter(|item| is_exercise(item));
    for (place, id) in places.zip(sorted) {
        let item = before.iter().find(|item| item["id"] == id.as_str());
        *place = item.cloned().unwrap_or_default();
    }
    Ok(())
}

/// Every exercise that could be chosen, with its id.
pub fn possible_exercises<'a>(resolved: &'a Value, exam: &'a Value) -> Vec<(&'a str, &'a Value)> {
    let ids: BTreeSet<&str> = list(&exam["sections"])
        .iter()
        .flat_map(|section| strings(&section["exercises"]))
        .collect();
    let exercises = ids.into_iter();
    exercises
        .map(|id| (id, &resolved["exercises"][id]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved() -> Value {
        let question = |id: &str| json!({ "id": id, "kind": "text", "accepted": ["1"] });
        let set = |ids: &[&str]| ids.iter().map(|id| question(id)).collect::<Value>();
        json!({
            "questions": {
                "one": { "block": "a", "questions": set(&["q1", "q2", "q3"]) },
                "two": { "block": "b", "questions": set(&["q4"]) },
            },
            "exercises": {
                "first": { "block": "a", "requires": [], "undoes": [] },
                "middle": { "block": "a", "requires": ["first"], "undoes": [] },
                "last": { "block": "a", "requires": ["middle"], "undoes": [] },
            },
        })
    }

    fn names(exam: Value, seed: i64) -> Vec<String> {
        let items = items(&resolved(), &exam, &mut Random::new(seed)).unwrap();
        let names = items.iter().map(|item| {
            let name = item["id"].as_str().or(item["question"]["id"].as_str());
            name.unwrap().to_string()
        });
        names.collect()
    }

    #[test]
    fn a_section_gives_all_its_items_or_as_many_as_it_says() {
        let all = json!({ "sections": [
            { "questions": ["one", "two"], "shuffle": false },
            { "exercises": ["first", "middle"], "shuffle": false },
        ]});
        assert_eq!(names(all, 1), ["q1", "q2", "q3", "q4", "first", "middle"]);
        let some =
            json!({ "sections": [{ "questions": ["one", "two"], "count": 2, "shuffle": false }] });
        let mut seen = BTreeSet::new();
        for seed in 0..50 {
            let names = names(some.clone(), seed);
            assert!(names.len() == 2 && names[0] < names[1], "{names:?}");
            seen.extend(names);
        }
        assert_eq!(seen.len(), 4);
    }

    #[test]
    fn the_dependencies_are_respected_in_any_order() {
        let exam = json!({ "sections": [{
            "questions": ["two"], "exercises": ["first", "middle", "last"], "count": 3, "shuffle": true,
        }]});
        let mut orders = BTreeSet::new();
        for seed in 0..100 {
            let names = names(exam.clone(), seed);
            let place = |id: &str| names.iter().position(|name| name == id);
            for (before, after) in [("first", "middle"), ("middle", "last"), ("first", "last")] {
                if let (Some(before), Some(after)) = (place(before), place(after)) {
                    assert!(before < after, "{names:?}");
                }
            }
            orders.insert(names);
        }
        assert!(orders.len() > 5);
    }
}
