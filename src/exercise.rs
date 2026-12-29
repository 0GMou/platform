//! Attempts of the exercises: what was asked, with its values, and how it was graded.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use markdown::{Origin, render};
use rusqlite::{OptionalExtension, Row};
use serde_json::{Value, json};
use standard::certification::{list, strings};
use standard::text::Placeholder;

use crate::attempts::{self, New, Reference};
use crate::engine::variables::fill_with;
use crate::engine::{checks, procedure, texts};
use crate::error::{Code, Error, Result};
use crate::labs::clean;
use crate::labs::lab::{Current, Lab};
use crate::labs::support::record;
use crate::paths::now;
use crate::store::Store;

const KIND: &str = "exercise";

/// Opens an attempt of an exercise of a lab, with everything needed to show it and to repeat it. `given` is
/// what the learner had already written in its objectives.
pub fn start(store: &Store, lab: &Lab, id: &str, given: &Value) -> Result<Reference> {
    let mut content = lab.exercise(id).clone();
    content["introduction"] = lab.content["scenario"]["introduction"].clone();
    checks::fill(&mut content, &lab.lookup(&lab.values_for(Some(id))));
    let record = record(&content, &lab.content["lab"], &lab.content["images"], false);
    (content["records"], content["unrecorded"]) = (json!(record.is_on), json!(record.without));
    content["lab"] = json!(lab.id);
    content["values"] = json!(lab.values);
    content["drawn"] = json!(lab.drawn);
    content["given"] = given.clone();
    let new = New {
        kind: KIND,
        certification: &lab.certification,
        source: id,
        version: &lab.version,
        language: &lab.language,
        seed: 0,
        content,
        result: None,
    };
    attempts::refer(store, attempts::start(store, new)?)
}

/// The attempt in which the exercise of a lab goes on: its own one, or another one with what was `given` if
/// that has ended or is no longer there.
pub fn go_on(store: &Store, lab: &Lab, current: &Current, given: &Value) -> Result<Reference> {
    if let Some(id) = attempts::find(store, &current.attempt)?
        && read(store, id)?.finished.is_none()
    {
        return Ok(current.attempt.clone());
    }
    start(store, lab, &current.exercise, given)
}

/// What is seen where a value is not known yet.
const UNKNOWN: &str = "…";

/// What an exercise asks, before it begins. `known` are the values that it will have when it does.
pub fn asks(
    declared: &Value,
    introduction: &Value,
    known: &impl Fn(Placeholder) -> Option<String>,
    certification: &str,
) -> Value {
    let mut content = json!({ "introduction": introduction, "statement": declared["statement"] });
    let mut limits = declared["tool-limits"].clone();
    let is_whole = Cell::new(true);
    let value = |placeholder: Placeholder| {
        known(placeholder).or_else(|| {
            is_whole.set(false);
            Some(UNKNOWN.to_string())
        })
    };
    texts::fill(&mut content, &texts::OF_EXERCISE, &value);
    fill_with(&mut limits, &value);
    let html = |text: &Value| json!(text.as_str().map(|text| render(text, certification)));
    json!({
        "introduction": html(&content["introduction"]),
        "statement": html(&content["statement"]),
        "tool-limits": limits,
        "whole": is_whole.get(),
    })
}

struct Attempt {
    certification: String,
    exercise: String,
    version: String,
    content: Value,
    started: i64,
    finished: Option<i64>,
    points: Option<f64>,
    maximum: Option<f64>,
    result: Value,
    hints: usize,
}

fn read(store: &Store, id: i64) -> Result<Attempt> {
    let parse = |text: String| serde_json::from_str(&text).unwrap_or(Value::Null);
    let columns = |row: &Row| {
        Ok(Attempt {
            certification: row.get(0)?,
            exercise: row.get(1)?,
            version: row.get(2)?,
            content: parse(row.get(3)?),
            started: row.get(4)?,
            finished: row.get(5)?,
            points: row.get(6)?,
            maximum: row.get(7)?,
            result: row.get::<_, Option<String>>(8)?.map_or(Value::Null, parse),
            hints: row.get::<_, i64>(9)? as usize,
        })
    };
    let connection = store.lock();
    let found = connection.query_row(
        "SELECT certification, source, version, content, started_at, finished_at, points, maximum,
                result, hints
         FROM attempts WHERE id = ? AND kind = ?",
        (id, KIND),
        columns,
    );
    found
        .optional()?
        .ok_or_else(|| Error::new(Code::NotFound, id))
}

/// Saves a grading. The attempt ends when everything is right.
pub fn save_result(
    store: &Store,
    attempt: &Reference,
    result: &Value,
    points: f64,
    maximum: f64,
) -> Result<()> {
    let id = attempts::find(store, attempt)?.ok_or(Code::NotFound)?;
    // When nothing could be graded there is nothing to pass.
    let passed = maximum > 0.0 && points >= maximum;
    store.lock().execute(
        "UPDATE attempts SET result = ?, points = ?, maximum = ?, finished_at = ? WHERE id = ?",
        (result.to_string(), points, maximum, passed.then(now), id),
    )?;
    Ok(())
}

/// What the learner has written in the objectives of an attempt, by their id.
pub fn answers(store: &Store, attempt: &Reference) -> Result<Value> {
    Ok(match attempts::find(store, attempt)? {
        Some(id) => read(store, id)?.content["given"].take(),
        None => Value::Null,
    })
}

/// Keeps what the learner has written in the objectives, which is graded with the machines.
pub fn answer(store: &Store, id: i64, answers: &Value) -> Result<()> {
    let attempt = read(store, id)?;
    if attempt.finished.is_some() {
        // It ended while a page was still showing it, perhaps because another one began it again.
        return Err(Error::new(Code::NotFound, id));
    }
    if !checks::can_have(&attempt.content, answers) {
        return Err(Error::new(Code::InvalidRequest, id));
    }
    store.lock().execute(
        "UPDATE attempts SET content = json_set(content, '$.given', json(?)) WHERE id = ?",
        (answers.to_string(), id),
    )?;
    Ok(())
}

/// Closes an attempt that is not going to continue, or forgets it when nothing was graded.
pub fn leave(store: &Store, attempt: &Reference) -> Result<()> {
    let Some(id) = attempts::find(store, attempt)? else {
        return Ok(());
    };
    let connection = store.lock();
    connection.execute(
        "DELETE FROM attempts WHERE id = ? AND kind = ? AND result IS NULL",
        (id, KIND),
    )?;
    connection.execute(
        "UPDATE attempts SET finished_at = ? WHERE id = ? AND kind = ? AND finished_at IS NULL",
        (now(), id, KIND),
    )?;
    Ok(())
}

/// Shows one more hint, and the solution after the last one.
pub fn hint(store: &Store, id: i64) -> Result<()> {
    let attempt = read(store, id)?;
    if attempt.hints < helps(&attempt.content) {
        store
            .lock()
            .execute("UPDATE attempts SET hints = hints + 1 WHERE id = ?", [id])?;
    }
    Ok(())
}

fn helps(content: &Value) -> usize {
    list(&content["hints"]).len() + usize::from(content["solution"].is_string())
}

/// With what an exercise was done.
pub struct Conditions {
    pub exercise: String,
    pub version: String,
    /// The values, by group.
    pub values: Value,
    /// The practice of which it was part.
    pub drawn: Vec<String>,
}

pub fn conditions(store: &Store, id: i64) -> Result<Conditions> {
    let attempt = read(store, id)?;
    Ok(Conditions {
        exercise: attempt.exercise,
        version: attempt.version,
        values: attempt.content["values"].clone(),
        drawn: drawn(&attempt.content),
    })
}

fn drawn(content: &Value) -> Vec<String> {
    let ids = strings(&content["drawn"]);
    ids.map(str::to_string).collect()
}

/// The last practice that was drawn in a scenario, if something of it was graded.
pub fn last_drawn(store: &Store, certification: &str, scenario: &str) -> Result<Vec<String>> {
    let connection = store.lock();
    let sql = "SELECT json_object('drawn', json_extract(content, '$.drawn')) FROM attempts
               WHERE certification = ? AND kind = ? AND json_extract(content, '$.scenario') = ?
               ORDER BY id DESC LIMIT 1";
    let found = connection.query_row(sql, (certification, KIND, scenario), |row| {
        row.get::<_, String>(0)
    });
    let found = found.optional()?;
    Ok(found.map_or(Ok(Vec::new()), |text| {
        serde_json::from_str(&text).map(|content| drawn(&content))
    })?)
}

/// How many times each exercise has been done.
pub fn times(store: &Store, certification: &str) -> Result<BTreeMap<String, u64>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT source, count(*) FROM attempts
         WHERE certification = ? AND kind = ? AND result IS NOT NULL GROUP BY source",
    )?;
    let times = query.query_map((certification, KIND), |row| {
        Ok((row.get(0)?, row.get::<_, i64>(1)? as u64))
    })?;
    Ok(times.collect::<rusqlite::Result<_>>()?)
}

/// The exercises that the learner has achieved in a lab.
pub fn achieved_in(store: &Store, lab: &Lab) -> Result<BTreeSet<String>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT source FROM attempts WHERE certification = ? AND kind = ? AND points >= maximum
                AND json_extract(content, '$.lab') = ?",
    )?;
    let given = (&lab.certification, KIND, &lab.id);
    let exercises = query.query_map(given, |row| row.get(0))?;
    Ok(exercises.collect::<rusqlite::Result<_>>()?)
}

/// The objectives of an exercise, with what each one gave in a grading.
pub fn objectives_view(exercise: &Value, result: &Value, origin: Origin) -> Value {
    let objectives = list(&exercise["objectives"]).iter().enumerate();
    let is_graded = result["objectives"].is_array();
    let objectives = objectives.map(|(position, objective)| {
        let result = &result["objectives"][position];
        let advice = objective["advice"].as_str();
        let advice = advice.filter(|_| result["achieved"] == false);
        let is_recorded = !procedure::looks_in(objective, |id| {
            strings(&exercise["unrecorded"]).any(|one| one == id)
        });
        // In a machine of an old version, some cannot be graded.
        let is_known = is_recorded && !(is_graded && result.is_null());
        json!({
            "id": objective["id"],
            "title": objective["title"],
            "points": objective["points"],
            "asks": checks::asks(objective),
            "supported": checks::is_supported(objective) && is_known,
            "result": result,
            "advice": advice.map(|text| render(text, origin)),
        })
    });
    objectives.collect()
}

/// A written work, which the learner reviews once its time begins, when what asks for it ends.
pub fn work(declared: &Value, ended: Option<i64>, checked: &Value, origin: Origin) -> Value {
    let mut work = declared.clone();
    let text = work["instructions"].as_str().unwrap_or_default();
    work["instructions"] = json!(render(text, origin));
    let points = list(&declared["checklist"])
        .iter()
        .filter_map(Value::as_str);
    work["checklist"] = points.map(|text| render(text, origin)).collect();
    let end = ended.zip(work["minutes"].as_i64());
    work["until"] = json!(end.map(|(ended, minutes)| ended + minutes * 60));
    work["checked"] = checked.clone();
    work
}

/// Whether it can be what the learner has checked of some works: for each one, the numbers of its points.
pub fn can_be_checked(checked: &Value) -> bool {
    let is_one = |work: &Value| list(work).iter().all(Value::is_u64);
    checked.is_array() && list(checked).iter().all(is_one)
}

/// Keeps what the learner has checked of the written work of an exercise.
pub fn review(store: &Store, id: i64, checked: &Value) -> Result<()> {
    if read(store, id)?.finished.is_none() || !can_be_checked(checked) {
        return Err(Error::new(Code::InvalidRequest, "checked"));
    }
    store.lock().execute(
        "UPDATE attempts SET content = json_set(content, '$.review', json(?)) WHERE id = ?",
        (checked.to_string(), id),
    )?;
    Ok(())
}

/// Whether its machines are restarted before grading it. One about their start always does it.
pub fn restarts(content: &Value) -> bool {
    content["reboot"] == true || !list(&content["console"]).is_empty()
}

pub fn view(store: &Store, id: i64) -> Result<Value> {
    let attempt = read(store, id)?;
    let origin = Origin::of(&attempt.certification, &attempt.version);
    let html = |text: &Value| match text.as_str() {
        Some(text) => json!(render(text, origin)),
        None => Value::Null,
    };
    let content = &attempt.content;
    let hints = list(&content["hints"]);
    // Once it is over there is nothing left to give away.
    let seen = match attempt.finished {
        Some(_) => usize::MAX,
        None => attempt.hints,
    };
    let declared = [&content["deliverable"]];
    let works = declared
        .iter()
        .filter(|work| !work.is_null())
        .map(|declared| {
            let checked = &content["review"][0];
            let mut work = work(declared, attempt.finished, checked, origin);
            // Its points can say what is missing.
            if attempt.finished.is_none() {
                work["checklist"] = Value::Null;
            }
            work
        });
    Ok(json!({
        "id": id,
        "code": content["code"],
        "kind": KIND,
        "certification": attempt.certification,
        "exercise": attempt.exercise,
        "drawn": drawn(content),
        "version": attempt.version,
        "language": attempts::language(store, id)?,
        "title": content["title"],
        "introduction": html(&content["introduction"]),
        "statement": html(&content["statement"]),
        "reboot": restarts(content),
        "clean": content["clean"],
        "applies": clean::is_needed(content),
        "grading": content["grading"],
        "given": content["given"],
        "objectives": objectives_view(content, &attempt.result, origin),
        "tool-limits": content["tool-limits"],
        // Those of an old version did not say it.
        "records": content["records"].as_bool().unwrap_or_else(|| procedure::is_needed(content)),
        "unrecorded": list(&content["unrecorded"]),
        "breaches": attempt.result["breaches"],
        "works": works.collect::<Vec<_>>(),
        "hints": hints.iter().take(seen).map(&html).collect::<Vec<_>>(),
        "hints-total": hints.len(),
        "has-solution": content["solution"].is_string(),
        "solution": if seen > hints.len() { html(&content["solution"]) } else { Value::Null },
        "started": attempt.started,
        "graded": attempt.result["graded"],
        "finished": attempt.finished,
        "points": attempt.points,
        "maximum": attempt.maximum,
    }))
}

/// Last revision passed of each exercise graded, or none if it has never been right.
pub fn passed(store: &Store, certification: &str) -> Result<BTreeMap<String, Option<i64>>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT source, max(CASE WHEN points >= maximum
                            THEN coalesce(json_extract(content, '$.revision'), 1) END)
         FROM attempts WHERE certification = ? AND kind = ? AND result IS NOT NULL GROUP BY source",
    )?;
    let exercises = query.query_map((certification, KIND), |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(exercises.collect::<rusqlite::Result<_>>()?)
}

/// Graded attempts, from newest to oldest.
pub fn history(store: &Store, certification: &str) -> Result<Vec<Value>> {
    let more = "kind, source AS exercise, points, maximum";
    attempts::history(store, KIND, certification, more, "result IS NOT NULL")
}

/// Whether an attempt is of an exercise, and not of a set of questions.
pub fn is_one(store: &Store, id: i64) -> Result<bool> {
    attempts::is_of(store, KIND, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::VERSION;

    #[test]
    fn what_nobody_writes_down_is_said_from_the_beginning() {
        let objective =
            |machine: &str| json!({ "checks": [{ "kind": "procedure", "machine": machine }] });
        let exercise = json!({
            "objectives": [objective("gate"), objective("desk")],
            "unrecorded": ["gate"],
        });
        let view = objectives_view(&exercise, &Value::Null, "c".into());
        let supported: Vec<_> = list(&view).iter().map(|one| &one["supported"]).collect();
        assert_eq!(supported, [&json!(false), &json!(true)]);
    }

    #[test]
    fn what_cannot_be_used_is_named_before_it_begins() {
        let exercise = json!({
            "statement": "Add `{{var.guest}}`.",
            "tool-limits": [{ "program": "{{var.editor}}", "on-breach": "fail" }],
        });
        let program = |known: &dyn Fn(Placeholder) -> Option<String>| {
            let view = asks(&exercise, &Value::Null, &known, "c");
            (
                view["tool-limits"][0]["program"].clone(),
                view["whole"] == true,
            )
        };
        assert_eq!(program(&|_| Some("nano".into())), (json!("nano"), true));
        assert_eq!(program(&|_| None), (json!(UNKNOWN), false));
    }

    #[test]
    fn what_could_not_be_graded_is_not_passed() {
        let store = Store::in_memory(VERSION).unwrap();
        let grade = |points, maximum| {
            let new = New {
                kind: KIND,
                certification: "c",
                source: "e",
                version: "1",
                language: "en",
                seed: 0,
                content: json!({}),
                result: None,
            };
            let id = attempts::start(&store, new).unwrap();
            let attempt = attempts::refer(&store, id).unwrap();
            save_result(&store, &attempt, &json!({}), points, maximum).unwrap();
            read(&store, id).unwrap().finished.is_some()
        };
        store
            .lock()
            .execute_batch("PRAGMA foreign_keys = OFF")
            .unwrap();
        assert!(!grade(0.0, 0.0) && !grade(1.0, 2.0) && grade(2.0, 2.0));
    }
}
