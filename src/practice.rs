//! Practice with a set of questions: each answer is graded when it is given.

use std::collections::BTreeMap;

use markdown::{Origin, asset, render, render_with_gaps};
use rusqlite::{Connection, OptionalExtension, Row};
use serde_json::{Map, Value, json};
use standard::certification::{list, strings};

use crate::attempts::{self, New};
use crate::engine::random::Random;
use crate::engine::{questions, variables};
use crate::error::{Code, Error, Result};
use crate::library::Content;
use crate::paths::{now, random_bytes};
use crate::store::Store;

const KIND: &str = "practice";

struct Attempt {
    id: i64,
    certification: String,
    source: String,
    version: String,
    content: Value,
    started: i64,
    finished: Option<i64>,
    points: Option<f64>,
    maximum: Option<f64>,
    answers: BTreeMap<usize, (Value, f64)>,
}

/// Starts a set with new values, and closes the attempt that was open.
pub fn start(store: &Store, content: &Content, set_id: &str) -> Result<i64> {
    let set = content.resolved["questions"].get(set_id);
    let set = set.ok_or_else(|| Error::new(Code::NotFound, set_id))?;
    let seed = i64::from_le_bytes(random_bytes());
    let mut random = Random::new(seed);
    let groups: Vec<&Value> = strings(&set["variables"])
        .map(|group| &content.resolved["variables"][group])
        .collect();
    let values = variables::generate(&groups, &mut random)?;
    let mut set = set.clone();
    if let Some(count) = set["count"].as_u64() {
        let times = times(store, &content.key, set_id)?;
        let all = std::mem::take(&mut set["questions"]);
        set["questions"] = json!(least_asked(
            all,
            count as usize,
            set_id,
            &times,
            &mut random
        ));
    }
    let mut prepared = questions::prepare(&set, &values, &mut random);
    prepared["values"] = json!(values);
    close_open(store, &content.key, set_id)?;
    let new = New {
        kind: KIND,
        certification: &content.key,
        source: set_id,
        version: &content.installed.current.version,
        language: &content.language,
        seed,
        content: prepared,
        result: None,
    };
    attempts::start(store, new)
}

/// How many times each question of a set has been answered, by its name.
fn times(store: &Store, certification: &str, set_id: &str) -> Result<BTreeMap<String, u64>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT question, count(*) FROM answers JOIN attempts ON attempts.id = attempt
         WHERE certification = ? AND source = ? AND kind = ? GROUP BY question",
    )?;
    let times = query.query_map((certification, set_id, KIND), |row| {
        Ok((row.get(0)?, row.get::<_, i64>(1)? as u64))
    })?;
    Ok(times.collect::<rusqlite::Result<_>>()?)
}

/// Some questions, in their order: first those that have been answered fewer times, and at random among
/// those that have been the same times.
fn least_asked(
    questions: Value,
    count: usize,
    set_id: &str,
    times: &BTreeMap<String, u64>,
    random: &mut Random,
) -> Vec<Value> {
    let mut places: Vec<usize> = (0..list(&questions).len()).collect();
    random.shuffle(&mut places);
    let asked = |place: &usize| times.get(&question_name(set_id, &questions[*place]));
    places.sort_by_key(|place| asked(place).copied().unwrap_or(0));
    places.truncate(count);
    places.sort_unstable();
    let picked = places.into_iter().map(|place| questions[place].clone());
    picked.collect()
}

/// Starts again with the same questions, values and order as another attempt.
pub fn repeat(store: &Store, id: i64) -> Result<i64> {
    let attempt = read(&store.lock(), id)?;
    close_open(store, &attempt.certification, &attempt.source)?;
    attempts::repeat(store, id)
}

/// The attempt of a set that is not finished.
pub fn open_attempts(store: &Store, certification: &str) -> Result<BTreeMap<String, Value>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT source, id, (SELECT count(*) FROM answers WHERE attempt = id)
         FROM attempts WHERE certification = ? AND kind = ? AND finished_at IS NULL",
    )?;
    let open = query.query_map((certification, KIND), |row| {
        let attempt = json!({ "id": row.get::<_, i64>(1)?, "answered": row.get::<_, i64>(2)? });
        Ok((row.get(0)?, attempt))
    })?;
    Ok(open.collect::<rusqlite::Result<_>>()?)
}

/// Finishes what was open in a set, or forgets it when nothing was answered.
fn close_open(store: &Store, certification: &str, set_id: &str) -> Result<()> {
    let connection = store.lock();
    let which = (certification, set_id, KIND);
    connection.execute(
        "DELETE FROM attempts WHERE certification = ? AND source = ? AND kind = ? AND finished_at IS NULL
         AND NOT EXISTS (SELECT 1 FROM answers WHERE attempt = attempts.id)",
        which,
    )?;
    let mut query = connection.prepare_cached(
        "SELECT id FROM attempts
         WHERE certification = ? AND source = ? AND kind = ? AND finished_at IS NULL",
    )?;
    let open = query.query_map(which, |row| row.get(0))?;
    for id in open.collect::<rusqlite::Result<Vec<_>>>()? {
        close(&connection, id)?;
    }
    Ok(())
}

/// Grades an answer and saves it. It cannot be changed later. The last one closes the attempt.
pub fn answer(store: &Store, id: i64, position: usize, answer: &Value) -> Result<()> {
    let mut connection = store.lock();
    // Whatever happens, it is never left with everything answered and still open.
    let transaction = connection.transaction()?;
    let attempt = read(&transaction, id)?;
    let question = list(&attempt.content["questions"]).get(position);
    let question = question.ok_or_else(|| Error::new(Code::NotFound, position))?;
    let closed = attempt.finished.is_some() || attempt.answers.contains_key(&position);
    if closed || questions::is_blank(answer) {
        return Err(Error::new(Code::InvalidRequest, position));
    }
    let fraction = questions::grade(question, answer)?;
    let name = question_name(&attempt.source, question);
    transaction.execute(
        "INSERT INTO answers (attempt, position, question, revision, answer, fraction, answered_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
        (
            id,
            position as i64,
            name,
            question["revision"].as_i64().unwrap_or(1),
            answer.to_string(),
            fraction,
            now(),
        ),
    )?;
    if attempt.answers.len() + 1 == list(&attempt.content["questions"]).len() {
        close(&transaction, id)?;
    }
    transaction.commit()?;
    Ok(())
}

/// Closes the attempt. The questions without answer get no points.
pub fn finish(store: &Store, id: i64) -> Result<()> {
    close(&store.lock(), id)
}

fn close(connection: &Connection, id: i64) -> Result<()> {
    let attempt = read(connection, id)?;
    if attempt.finished.is_some() {
        return Ok(());
    }
    let (points, maximum) = attempt.score();
    connection.execute(
        "UPDATE attempts SET finished_at = ?, points = ?, maximum = ? WHERE id = ?",
        (now(), points, maximum, id),
    )?;
    Ok(())
}

/// Name of a question in the whole certification.
pub fn question_name(set_id: &str, question: &Value) -> String {
    format!("{set_id}/{}", question["id"].as_str().unwrap_or_default())
}

fn read(connection: &Connection, id: i64) -> Result<Attempt> {
    let columns = |row: &Row| {
        Ok((
            Attempt {
                id,
                certification: row.get(0)?,
                source: row.get(1)?,
                version: row.get(2)?,
                content: Value::Null,
                started: row.get(4)?,
                finished: row.get(5)?,
                points: row.get(6)?,
                maximum: row.get(7)?,
                answers: BTreeMap::new(),
            },
            row.get::<_, String>(3)?,
        ))
    };
    let found = connection
        .query_row(
            "SELECT certification, source, version, content, started_at, finished_at, points, maximum
             FROM attempts WHERE id = ? AND kind = ?",
            (id, KIND),
            columns,
        )
        .optional()?;
    let (mut attempt, content) = found.ok_or_else(|| Error::new(Code::NotFound, id))?;
    attempt.content = serde_json::from_str(&content)?;
    let mut query = connection
        .prepare_cached("SELECT position, answer, fraction FROM answers WHERE attempt = ?")?;
    let mut rows = query.query([id])?;
    while let Some(row) = rows.next()? {
        let answer = serde_json::from_str(&row.get::<_, String>(1)?)?;
        let position = row.get::<_, i64>(0)? as usize;
        attempt.answers.insert(position, (answer, row.get(2)?));
    }
    Ok(attempt)
}

impl Attempt {
    fn score(&self) -> (f64, f64) {
        let questions = list(&self.content["questions"]).iter().enumerate();
        questions::score(questions.map(|(position, question)| {
            let fraction = self.answers.get(&position).map(|(_, fraction)| *fraction);
            (question, fraction)
        }))
    }
}

/// The answer of a question that can no longer be changed.
pub struct Closed<'a> {
    /// Nothing if it was left blank.
    pub answer: Option<&'a Value>,
    pub fraction: Option<f64>,
}

/// A question for the page. The right answer only goes with it once it is closed.
pub fn question_view(question: &Value, origin: Origin, closed: Option<Closed>) -> Value {
    let html = |text: &Value| json!(text.as_str().map(|text| render(text, origin)));
    let mut view = questions::visible(question);
    let text = question["text"].as_str().unwrap_or_default();
    view["text"] = json!(match view["gaps"].is_array() {
        true => render_with_gaps(text, origin),
        false => render(text, origin),
    });
    for list in ["options", "pairs"] {
        let items = view.get_mut(list).and_then(Value::as_array_mut);
        for item in items.into_iter().flatten() {
            item["text"] = html(&item["text"]);
        }
    }
    if let Some(image) = view["image"].as_str() {
        view["image"] = json!(asset(image, origin));
    }
    if let Some(choices) = view.get_mut("choices") {
        *choices = list(choices).iter().map(&html).collect();
    }
    if let Some(Closed { answer, fraction }) = closed {
        let (points, maximum) = questions::points(question, fraction);
        let options = list(&question["options"]).iter();
        let explained = options.filter(|option| option["explanation"].is_string());
        let explanations = explained.filter_map(|option| {
            Some((
                option["id"].as_str()?.to_string(),
                html(&option["explanation"]),
            ))
        });
        view["result"] = json!({
            "answer": answer,
            "fraction": fraction,
            "points": points,
            "maximum": maximum,
            "right": questions::right_answer(question),
            "gaps": questions::right_gaps(question, answer),
            "explanation": html(&question["explanation"]),
            "explanations": explanations.collect::<Map<_, _>>(),
        });
    }
    view
}

/// What the page shows.
pub fn view(store: &Store, id: i64) -> Result<Value> {
    let attempt = read(&store.lock(), id)?;
    let origin = Origin::of(&attempt.certification, &attempt.version);
    let html = |text: &Value| match text.as_str() {
        Some(text) => json!(render(text, origin)),
        None => Value::Null,
    };
    let questions = list(&attempt.content["questions"]).iter().enumerate();
    let questions: Vec<Value> = questions
        .map(|(position, question)| {
            let given = attempt.answers.get(&position);
            let closed = (given.is_some() || attempt.finished.is_some()).then(|| Closed {
                answer: given.map(|(answer, _)| answer),
                fraction: given.map(|(_, fraction)| *fraction),
            });
            question_view(question, origin, closed)
        })
        .collect();
    let values = attempt.content["values"].as_object();
    Ok(json!({
        "id": attempt.id,
        "code": attempt.content["code"],
        "certification": attempt.certification,
        "set": attempt.source,
        "version": attempt.version,
        "language": attempts::language(store, id)?,
        "title": attempt.content["title"],
        "introduction": html(&attempt.content["introduction"]),
        "generated": values.is_some_and(|values| !values.is_empty()),
        "started": attempt.started,
        "finished": attempt.finished,
        "points": attempt.points,
        "maximum": attempt.maximum,
        "questions": questions,
    }))
}

/// Attempts with some answer, from newest to oldest.
pub fn history(store: &Store, certification: &str) -> Result<Vec<Value>> {
    let more = "source AS \"set\", points, maximum";
    let which = "EXISTS (SELECT 1 FROM answers WHERE attempt = id)";
    attempts::history(store, KIND, certification, more, which)
}
