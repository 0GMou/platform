//! Attempts of the exercises: what was asked, with its values, and how it was graded.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, Row};
use serde_json::{Value, json};
use standard::certification::list;

use crate::engine::{checks, procedure};
use crate::error::{Code, Error, Result};
use crate::labs::clean;
use crate::labs::lab::Lab;
use crate::markdown::render;
use crate::paths::now;
use crate::store::Store;

const KIND: &str = "exercise";

/// Opens an attempt of an exercise of a lab, with everything needed to show it and to repeat it.
pub fn start(store: &Store, lab: &Lab, id: &str) -> Result<i64> {
    let mut content = lab.exercise(id).clone();
    content["introduction"] = lab.content["scenario"]["introduction"].clone();
    checks::fill(&mut content, &lab.lookup(&lab.values_for(Some(id))));
    content["lab"] = json!(lab.id);
    content["values"] = json!(lab.values);
    let connection = store.lock();
    connection.execute(
        "INSERT INTO attempts (certification, kind, source, version, language, seed, content, started_at)
         VALUES (?, ?, ?, ?, ?, 0, ?, ?)",
        (
            &lab.certification,
            KIND,
            id,
            &lab.version,
            &lab.language,
            content.to_string(),
            now(),
        ),
    )?;
    Ok(connection.last_insert_rowid())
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

/// Whether an attempt is still open in a lab. After recovering a copy, its number can be another's.
pub fn is_open(store: &Store, id: i64, lab: &Lab) -> bool {
    let attempt = read(store, id);
    attempt.is_ok_and(|attempt| attempt.finished.is_none() && attempt.content["lab"] == lab.id)
}

/// Saves a grading. The attempt ends when everything is right.
pub fn save_result(
    store: &Store,
    id: i64,
    result: &Value,
    points: f64,
    maximum: f64,
) -> Result<()> {
    let passed = points >= maximum;
    store.lock().execute(
        "UPDATE attempts SET result = ?, points = ?, maximum = ?, finished_at = ? WHERE id = ?",
        (result.to_string(), points, maximum, passed.then(now), id),
    )?;
    Ok(())
}

/// Closes an attempt that is not going to continue, or forgets it when nothing was graded.
pub fn leave(store: &Store, id: i64) -> Result<()> {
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

/// Values with which an exercise was done, by group, and the version it belongs to.
pub fn values(store: &Store, id: i64) -> Result<(String, String, Value)> {
    let attempt = read(store, id)?;
    let values = attempt.content["values"].clone();
    Ok((attempt.exercise, attempt.version, values))
}

/// The objectives of an exercise, with what each one gave in a grading.
pub fn objectives_view(exercise: &Value, result: &Value, certification: &str) -> Value {
    let objectives = list(&exercise["objectives"]).iter().enumerate();
    let is_graded = result["objectives"].is_array();
    let objectives = objectives.map(|(position, objective)| {
        let result = &result["objectives"][position];
        let advice = objective["advice"].as_str();
        let advice = advice.filter(|_| result["achieved"] == false);
        json!({
            "title": objective["title"],
            "points": objective["points"],
            // In a machine of an old version, some cannot be graded.
            "supported": checks::is_supported(objective) && !(is_graded && result.is_null()),
            "result": result,
            "advice": advice.map(|text| render(text, certification)),
        })
    });
    objectives.collect()
}

/// Whether its machines are restarted before grading it. One about their start always does it.
pub fn restarts(content: &Value) -> bool {
    content["reboot"] == true || !list(&content["console"]).is_empty()
}

pub fn view(store: &Store, id: i64) -> Result<Value> {
    let attempt = read(store, id)?;
    let html = |text: &Value| match text.as_str() {
        Some(text) => json!(render(text, &attempt.certification)),
        None => Value::Null,
    };
    let content = &attempt.content;
    let hints = list(&content["hints"]);
    // Once it is over there is nothing left to give away.
    let seen = match attempt.finished {
        Some(_) => usize::MAX,
        None => attempt.hints,
    };
    Ok(json!({
        "id": id,
        "kind": KIND,
        "certification": attempt.certification,
        "exercise": attempt.exercise,
        "version": attempt.version,
        "title": content["title"],
        "introduction": html(&content["introduction"]),
        "statement": html(&content["statement"]),
        "reboot": restarts(content),
        "clean": content["clean"],
        "applies": clean::is_needed(content),
        "grading": content["grading"],
        "objectives": objectives_view(content, &attempt.result, &attempt.certification),
        "tool-limits": content["tool-limits"],
        "records": procedure::is_needed(content),
        "breaches": attempt.result["breaches"],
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
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT id, source, version, started_at, finished_at, points, maximum,
                json_extract(content, '$.title')
         FROM attempts WHERE certification = ? AND kind = ? AND result IS NOT NULL
         ORDER BY id DESC",
    )?;
    let attempts = query.query_map((certification, KIND), |row| {
        Ok(json!({
            "id": row.get::<_, i64>(0)?,
            "kind": KIND,
            "exercise": row.get::<_, String>(1)?,
            "version": row.get::<_, String>(2)?,
            "started": row.get::<_, i64>(3)?,
            "finished": row.get::<_, Option<i64>>(4)?,
            "points": row.get::<_, Option<f64>>(5)?,
            "maximum": row.get::<_, Option<f64>>(6)?,
            "title": row.get::<_, Option<String>>(7)?,
        }))
    })?;
    Ok(attempts.collect::<rusqlite::Result<_>>()?)
}

/// Whether an attempt is of an exercise, and not of a set of questions.
pub fn is_one(store: &Store, id: i64) -> Result<bool> {
    let connection = store.lock();
    let sql = "SELECT kind = ? FROM attempts WHERE id = ?";
    let found = connection.query_row(sql, (KIND, id), |row| row.get(0));
    Ok(found.optional()?.unwrap_or(false))
}
