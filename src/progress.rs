//! What the learner has done in each certification, compared with its current content.

use std::collections::{BTreeMap, BTreeSet};

use markdown::{has_title, render};
use serde_json::{Value, json};
use standard::certification::{list, strings};

use crate::error::{Code, Error, Result};
use crate::labs::environments::Environments;
use crate::labs::support;
use crate::library::{Content, in_block, sorted, version_state};
use crate::paths::now;
use crate::practice::{open_attempts, question_name};
use crate::store::Store;
use crate::{exam, exercise};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    New,
    Failed,
    Passed,
    /// Passed, and changed by the author since then.
    Changed,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::New => "new",
            State::Failed => "failed",
            State::Passed => "passed",
            State::Changed => "changed",
        }
    }

    /// A passed item stays passed when it changes.
    fn is_done(self) -> bool {
        matches!(self, State::Passed | State::Changed)
    }
}

pub fn set_read(store: &Store, key: &str, lesson: &str, read: bool) -> Result<()> {
    let connection = store.lock();
    match read {
        true => connection.execute(
            "INSERT OR IGNORE INTO lessons_read (certification, lesson, read_at) VALUES (?, ?, ?)",
            (key, lesson, now()),
        )?,
        false => connection.execute(
            "DELETE FROM lessons_read WHERE certification = ? AND lesson = ?",
            (key, lesson),
        )?,
    };
    Ok(())
}

fn lessons_read(store: &Store, key: &str) -> Result<BTreeSet<String>> {
    let connection = store.lock();
    let mut query =
        connection.prepare_cached("SELECT lesson FROM lessons_read WHERE certification = ?")?;
    let lessons = query.query_map([key], |row| row.get(0))?;
    Ok(lessons.collect::<rusqlite::Result<_>>()?)
}

/// Last revision passed of each question answered, or none if it has never been right.
fn questions_passed(store: &Store, key: &str) -> Result<BTreeMap<String, Option<i64>>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT question, max(CASE WHEN fraction >= 1 THEN revision END)
         FROM answers JOIN attempts ON attempts.id = attempt
         WHERE certification = ? GROUP BY question",
    )?;
    let questions = query.query_map([key], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(questions.collect::<rusqlite::Result<_>>()?)
}

fn question_state(passed: &BTreeMap<String, Option<i64>>, set: &str, question: &Value) -> State {
    let current = question["revision"].as_i64().unwrap_or(1);
    state(passed.get(&question_name(set, question)), current)
}

/// State of an item from the last revision passed, if it has ever been graded.
fn state(passed: Option<&Option<i64>>, current: i64) -> State {
    match passed {
        None => State::New,
        Some(None) => State::Failed,
        Some(Some(revision)) if *revision < current => State::Changed,
        Some(Some(_)) => State::Passed,
    }
}

/// A certification by blocks, with the state of each item. It has nothing about the modules that
/// the certification does not use.
pub fn overview(store: &Store, content: &Content, environments: &Environments) -> Result<Value> {
    let (key, resolved) = (&content.key, &content.resolved);
    let read = lessons_read(store, key)?;
    let passed = questions_passed(store, key)?;
    let open = open_attempts(store, key)?;
    let exercises_passed = exercise::passed(store, key)?;
    let (mut all_done, mut all) = (0, 0);
    let mut points: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let blocks: Vec<Value> = list(&resolved["certification"]["blocks"])
        .iter()
        .map(|block| {
            let id = block["id"].as_str().unwrap_or_default();
            let (mut done, mut total) = (0, 0);
            let mut count = |is_done: bool, lists: &[&Value]| {
                total += 1;
                done += usize::from(is_done);
                let covered: BTreeSet<_> = lists.iter().flat_map(|list| strings(list)).collect();
                for point in covered {
                    let (done, total) = points.entry(point.to_string()).or_default();
                    *total += 1;
                    *done += usize::from(is_done);
                }
            };
            let lessons: Vec<Value> = in_block(resolved, "lessons", id)
                .into_iter()
                .map(|(id, lesson)| {
                    count(read.contains(id), &[&lesson["covers"]]);
                    json!({
                        "id": id,
                        "title": lesson["title"],
                        "minutes": lesson["minutes"],
                        "read": read.contains(id),
                    })
                })
                .collect();
            let sets: Vec<Value> = in_block(resolved, "questions", id)
                .into_iter()
                .map(|(id, set)| {
                    let states = list(&set["questions"]).iter().map(|question| {
                        let state = question_state(&passed, id, question);
                        count(state.is_done(), &[&set["covers"], &question["covers"]]);
                        state
                    });
                    let states: Vec<State> = states.collect();
                    json!({
                        "id": id,
                        "title": set["title"],
                        "questions": states.iter().map(|state| state.name()).collect::<Vec<_>>(),
                        "count": set["count"],
                        "open": open.get(id),
                    })
                })
                .collect();
            let exercises: Vec<Value> = in_block(resolved, "exercises", id)
                .into_iter()
                .map(|(id, exercise)| {
                    let revision = exercise["revision"].as_i64().unwrap_or(1);
                    let state = state(exercises_passed.get(id), revision);
                    count(state.is_done(), &[&exercise["covers"]]);
                    json!({
                        "id": id,
                        "title": exercise["title"],
                        "minutes": exercise["minutes"],
                        "state": state.name(),
                        "problems": support::problems(resolved, exercise, environments),
                    })
                })
                .collect();
            all_done += done;
            all += total;
            json!({
                "id": id,
                "title": block["title"],
                "description": block["description"].as_str().map(|text| render(text, key)),
                "done": done,
                "total": total,
                "lessons": lessons,
                "sets": sets,
                "exercises": exercises,
            })
        })
        .collect();
    let sat = exam::history(store, key)?;
    let open = exam::open(store)?.filter(|open| open.certification == *key);
    let exams: Vec<Value> = sorted(resolved, "exams", |_| true)
        .into_iter()
        .map(|(id, exam)| {
            let own: Vec<_> = sat.iter().filter(|attempt| attempt["exam"] == id).collect();
            let open = open.as_ref().filter(|open| open.exam == id);
            json!({
                "id": id,
                "title": exam["title"],
                "minutes": exam["duration-minutes"],
                "pass": exam["pass"],
                "attempts": own.len(),
                "passed": own.iter().any(|attempt| attempt["passed"] == true),
                "open": open.map(|open| open.id),
            })
        })
        .collect();
    let manifest = &resolved["certification"];
    let syllabus = list(&manifest["syllabus"]).iter().map(|point| {
        let id = point["id"].as_str().unwrap_or_default();
        let (done, total) = points.get(id).copied().unwrap_or_default();
        json!({
            "block": point["block"],
            "number": point["number"],
            "title": point["title"],
            "done": done,
            "total": total,
        })
    });
    let syllabus: Vec<Value> = syllabus.collect();
    Ok(json!({
        "key": key,
        "catalog": content.installed.catalog,
        "title": manifest["title"],
        "description": manifest["description"],
        "authors": manifest["authors"],
        "license": manifest["license"],
        "sources": manifest["sources"],
        "image": image(content),
        "language": content.language,
        "languages": content.languages,
        "installed": version_state(&content.installed),
        "modules": resolved["modules"],
        "done": all_done,
        "total": all,
        "blocks": blocks,
        "syllabus": syllabus,
        "report": manifest["report"],
        "exams": exams,
    }))
}

/// Address of the image of an installed certification.
pub fn image(content: &Content) -> Value {
    let image = content.resolved["certification"]["image"].as_str();
    json!(image.map(|image| format!("/content/{}/{image}", content.key)))
}

/// A lesson, with those before and after it.
pub fn lesson(store: &Store, content: &Content, id: &str) -> Result<Value> {
    let resolved = &content.resolved;
    let lesson = resolved["lessons"].get(id);
    let lesson = lesson.ok_or_else(|| Error::new(Code::NotFound, id))?;
    let order = crate::library::lessons(resolved);
    let position = order.iter().position(|(_, other)| *other == id);
    let neighbour = |position: Option<usize>| {
        let (_, id) = order.get(position?)?;
        Some(json!({ "id": id, "title": resolved["lessons"][*id]["title"] }))
    };
    let blocks = list(&resolved["certification"]["blocks"]).iter();
    let block = blocks
        .into_iter()
        .find(|block| block["id"] == lesson["block"]);
    let text = lesson["text"].as_str().unwrap_or_default();
    Ok(json!({
        "id": id,
        "title": lesson["title"],
        "minutes": lesson["minutes"],
        "certification": resolved["certification"]["title"],
        "block": block.map(|block| &block["title"]),
        "language": content.language,
        "html": render(text, &content.key),
        "has-title": has_title(text),
        "read": lessons_read(store, &content.key)?.contains(id),
        "previous": neighbour(position.and_then(|position| position.checked_sub(1))),
        "next": neighbour(position.map(|position| position + 1)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passed_question_stays_passed_when_it_changes() {
        let question = json!({ "id": "q", "revision": 2 });
        let state = |passed: &[(&str, Option<i64>)]| {
            let passed = passed
                .iter()
                .map(|(name, passed)| (name.to_string(), *passed));
            question_state(&passed.collect(), "set", &question)
        };
        assert_eq!(state(&[]), State::New);
        assert_eq!(state(&[("set/q", None)]), State::Failed);
        assert_eq!(state(&[("set/q", Some(1))]), State::Changed);
        assert_eq!(state(&[("set/q", Some(2))]), State::Passed);
        assert!(State::Changed.is_done());
    }
}
