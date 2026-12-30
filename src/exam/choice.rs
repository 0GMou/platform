//! Chooses what an attempt of a mock exam asks, as its sections say.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use standard::certification::{list, strings};
use standard::ladder::{Ladder, Slot, Way};

use crate::engine::random::Random;
use crate::engine::{draw, order, questions, variables};
use crate::error::{Code, Error, Result};

/// The questions and exercises of an attempt, in the order in which they are shown. The questions
/// already have their values; the exercises receive them with their lab.
pub fn items(resolved: &Value, exam: &Value, random: &mut Random) -> Result<Vec<Value>> {
    let exercises = &resolved["exercises"];
    let ladder = order::ladder(exercises);
    let sections = list(&exam["sections"]);
    // Those of a case go together, and count as one.
    let units = sections
        .iter()
        .map(|section| questions_of(resolved, section, random));
    let mut units = units.collect::<Result<Vec<_>>>()?;
    let own = |section: &Value| -> Vec<usize> {
        let ids = strings(&section["exercises"]);
        ids.filter_map(|id| ladder.position(id)).collect()
    };
    let mut fixed = Vec::new();
    let mut slots = Vec::new();
    // The sections with `count`: which one, its slot, and the fewest exercises that it can have.
    let mut counted = Vec::new();
    for (position, section) in sections.iter().enumerate() {
        if section["draw"].is_object() {
            let among: Vec<&str> = strings(&section["exercises"]).collect();
            slots.extend(draw::slots(&ladder, exercises, &among, &section["draw"]));
        } else if let Some(count) = section["count"].as_u64() {
            let (among, questions) = (own(section), units[position].len());
            // Each question and each exercise can come out as much as any other.
            let all = (0..questions + among.len()).collect();
            let picked = pick(all, Some(count as usize), false, random).into_iter();
            let amount = picked.filter(|one| *one >= questions).count();
            let least = (count as usize).saturating_sub(questions);
            counted.push((position, slots.len(), least));
            slots.push(Slot { among, amount });
        } else {
            fixed.extend(own(section));
        }
    }
    let way = match exam["shared-machines"] == true {
        true => Way::Shared,
        false => Way::Apart,
    };
    // Questions take the place of the exercises that cannot go together.
    let plain = ladder.plain_rank();
    while ladder.draw(&fixed, &slots, way, &plain).is_none() {
        let extra = |(_, slot, least): &&(usize, usize, usize)| slots[*slot].amount - least;
        let most = counted
            .iter()
            .max_by_key(extra)
            .filter(|one| extra(one) > 0);
        let Some((_, slot, _)) = most else { break };
        slots[*slot].amount -= 1;
    }
    for (position, slot, _) in &counted {
        let count = sections[*position]["count"].as_u64().unwrap_or_default() as usize;
        let questions = count - slots[*slot].amount;
        let all = std::mem::take(&mut units[*position]);
        units[*position] = pick(all, Some(questions), false, random);
    }
    let drawn = draw::exam(&ladder, exercises, &fixed, &slots, way, random);
    // The standard guarantees that there is a way.
    let impossible = || Error::new(Code::InvalidCertification, &exam["title"]);
    let drawn = drawn.ok_or_else(impossible)?;
    let mut chosen = Vec::new();
    for (position, section) in sections.iter().enumerate() {
        let mut own = own(section);
        own.retain(|one| fixed.contains(one) || drawn.contains(one));
        let mut units = std::mem::take(&mut units[position]);
        units.extend(own.into_iter().map(|one| {
            let id = ladder.id(one);
            let exercise = &exercises[id];
            vec![json!({
                "kind": "exercise",
                "block": exercise["block"],
                "covers": exercise["covers"],
                "id": id,
                "exercise": exercise,
            })]
        }));
        let picked = pick(units, None, section["shuffle"] != false, random);
        let mut items: Vec<Value> = picked.into_iter().flatten().collect();
        sort_exercises(&ladder, &mut items);
        for item in &mut items {
            item["section"] = json!(position);
            // That of the exam takes the place of the one of each question.
            if item["kind"] == "question" && exam["penalty"].is_number() {
                item["question"]["penalty"] = exam["penalty"].clone();
            }
        }
        chosen.append(&mut items);
    }
    Ok(chosen)
}

/// The questions that a section takes from its sets, with their values.
fn questions_of(resolved: &Value, section: &Value, random: &mut Random) -> Result<Vec<Vec<Value>>> {
    let mut units = Vec::new();
    for id in strings(&section["questions"]) {
        let set = &resolved["questions"][id];
        let groups: Vec<&Value> = strings(&set["variables"])
            .map(|group| &resolved["variables"][group])
            .collect();
        let values = variables::generate(&groups, random)?;
        let set = questions::prepare(set, &values, random);
        let set_covers = &set["covers"];
        let questions = list(&set["questions"]).iter().map(|question| {
            json!({
                "kind": "question",
                "block": set["block"],
                "covers": covers(&[set_covers, &question["covers"]]),
                "introduction": set["introduction"],
                "question": question,
            })
        });
        if set["together"] == true {
            units.push(questions.collect());
            continue;
        }
        let questions: Vec<_> = questions.map(|question| vec![question]).collect();
        let quota = section["quotas"][id].as_u64().map(|quota| quota as usize);
        units.extend(pick(questions, quota, false, random));
    }
    Ok(units)
}

/// Points of the syllabus of a question: its own and those of its set.
fn covers(lists: &[&Value]) -> BTreeSet<String> {
    let points = lists.iter().flat_map(|list| strings(list));
    points.map(str::to_string).collect()
}

/// As many as `count` says, at random, or all of them without it. Only the mixed ones change their order.
fn pick<T>(all: Vec<T>, count: Option<usize>, is_mixed: bool, random: &mut Random) -> Vec<T> {
    let mut picked: Vec<usize> = (0..all.len()).collect();
    random.shuffle(&mut picked);
    picked.truncate(count.unwrap_or(all.len()));
    if !is_mixed {
        picked.sort();
    }
    let mut all: Vec<Option<T>> = all.into_iter().map(Some).collect();
    let picked = picked.into_iter();
    picked.filter_map(|index| all[index].take()).collect()
}

/// Leaves the exercises in an order in which they could happen, without moving the questions.
fn sort_exercises(ladder: &Ladder, items: &mut [Value]) {
    let is_exercise = |item: &Value| item["kind"] == "exercise";
    let before: Vec<Value> = items
        .iter()
        .filter(|item| is_exercise(item))
        .cloned()
        .collect();
    let ids = before.iter().filter_map(|item| item["id"].as_str());
    let positions = ids.filter_map(|id| ladder.position(id));
    let sorted = order::sort(ladder, positions.collect());
    let places = items.iter_mut().filter(|item| is_exercise(item));
    for (place, position) in places.zip(sorted) {
        let item = before.iter().find(|item| item["id"] == ladder.id(position));
        *place = item.cloned().unwrap_or_default();
    }
}

/// The most exercises that a section can have.
pub fn most_tasks(section: &Value) -> usize {
    let all = list(&section["exercises"]).len();
    let amounts = section["draw"].as_object().map(|draw| draw.values());
    let drawn = amounts.map(|amounts| amounts.filter_map(Value::as_u64).sum::<u64>());
    let asked = drawn.or(section["count"].as_u64());
    asked.map_or(all, |asked| all.min(asked as usize))
}

/// The fewest and the most questions and exercises that a section can have. They are not the same when it
/// picks some of them, because a case counts as one and all its questions come out.
pub fn amounts(resolved: &Value, section: &Value) -> (usize, usize) {
    let mut singles = most_tasks(section);
    let mut sizes = Vec::new();
    for id in strings(&section["questions"]) {
        let set = &resolved["questions"][id];
        let all = list(&set["questions"]).len();
        match set["together"] == true {
            true => sizes.push(all),
            false => {
                let quota = section["quotas"][id].as_u64();
                singles += quota.map_or(all, |quota| all.min(quota as usize));
            }
        }
    }
    sizes.resize(sizes.len() + singles, 1);
    sizes.sort_unstable();
    let count = section["count"].as_u64().map(|count| count as usize);
    let count = count.unwrap_or(sizes.len()).min(sizes.len());
    let most = sizes[sizes.len() - count..].iter().sum();
    (sizes[..count].iter().sum(), most)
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
                "case": { "block": "b", "together": true, "questions": set(&["c1", "c2", "c3"]) },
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
    fn each_set_gives_its_quota_and_a_case_is_never_divided() {
        let exam = json!({ "sections": [{
            "questions": ["one", "two", "case"], "quotas": { "one": 2 }, "count": 2, "shuffle": true,
        }]});
        let mut sizes = BTreeSet::new();
        for seed in 0..100 {
            let names = names(exam.clone(), seed);
            let of = |start: char| names.iter().filter(|name| name.starts_with(start)).count();
            assert!(
                of('c') == 0 || names.join(" ").contains("c1 c2 c3"),
                "{names:?}"
            );
            assert!(
                !["q1", "q2", "q3"]
                    .iter()
                    .all(|id| names.contains(&id.to_string()))
            );
            sizes.insert((of('q'), of('c')));
        }
        assert_eq!(sizes, [(1, 3), (2, 0)].into());
    }

    #[test]
    fn the_penalty_of_the_exam_takes_the_place_of_the_others() {
        let mut resolved = resolved();
        resolved["questions"]["two"]["questions"][0]["penalty"] = json!(1.0);
        let penalty = |exam: Value| {
            let items = items(&resolved, &exam, &mut Random::new(1)).unwrap();
            items[0]["question"]["penalty"].clone()
        };
        let sections = json!([{ "questions": ["two"] }]);
        assert_eq!(penalty(json!({ "sections": sections })), 1.0);
        let exam = json!({ "sections": sections, "penalty": 0.25 });
        assert_eq!(penalty(exam), 0.25);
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

    #[test]
    fn a_section_draws_as_many_of_each_block_as_it_says() {
        let mut resolved = resolved();
        let one = |block: &str, requires: &[&str], gives: &[&str]| json!({ "block": block, "requires": requires, "gives": gives, "undoes": [] });
        resolved["exercises"] = json!({
            "make": one("a", &[], &["user"]),
            "make-other": one("a", &[], &["user"]),
            "allow": one("a", &["user"], &[]),
            "own": one("b", &[], &[]),
            "own-other": one("b", &[], &[]),
            "always": one("b", &["user"], &[]),
        });
        let mut exam = json!({ "sections": [
            { "exercises": ["make", "make-other", "allow", "own", "own-other"],
              "draw": { "a": 2, "b": 1 }, "questions": ["two"], "shuffle": false },
            { "exercises": ["always"] },
        ]});
        assert_eq!(most_tasks(&exam["sections"][0]), 3);
        let sat = |exam: &Value| {
            let mut seen = BTreeSet::new();
            for seed in 0..60 {
                let items = items(&resolved, exam, &mut Random::new(seed)).unwrap();
                let ids = items.iter().filter_map(|item| item["id"].as_str());
                seen.insert(ids.map(str::to_string).collect::<Vec<_>>());
                assert_eq!(items[0]["kind"], "question");
            }
            seen
        };
        let seen = sat(&exam);
        // Two ways of making the user, that never go together, and one of the two of the other block.
        assert_eq!(seen.len(), 4, "{seen:?}");
        for ids in &seen {
            assert_eq!((ids.len(), ids[3].as_str()), (4, "always"));
            assert!(ids.contains(&"allow".to_string()));
        }
        // In the same machines, nobody waits for what another task gives.
        exam["shared-machines"] = json!(true);
        exam["sections"][0]["draw"]["a"] = json!(1);
        exam["sections"][1]["exercises"] = json!([]);
        assert_eq!(sat(&exam).len(), 6);
    }

    #[test]
    fn those_picked_by_a_count_never_do_the_same() {
        let mut resolved = resolved();
        let one =
            |gives: &str| json!({ "block": "a", "requires": [], "gives": [gives], "undoes": [] });
        resolved["exercises"] =
            json!({ "a": one("user"), "b": one("user"), "c": one("group"), "d": one("group") });
        let exam = json!({ "sections": [
            { "questions": ["one"], "exercises": ["a", "b", "c", "d"], "count": 4 },
        ]});
        for seed in 0..60 {
            let items = items(&resolved, &exam, &mut Random::new(seed)).unwrap();
            let has = |id: &str| items.iter().any(|item| item["id"] == id);
            assert_eq!(items.len(), 4);
            assert!(!(has("a") && has("b")) && !(has("c") && has("d")));
        }
    }
}
