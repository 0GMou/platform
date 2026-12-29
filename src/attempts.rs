//! What the attempts have in common in the data of the learner, whatever is tried in them.

use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, Row, named_params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::{Code, Error, Result};
use crate::paths::{now, unique};
use crate::store::Store;

/// How something that is not in the data, such as a lab, refers to an attempt. The number is not enough: when
/// the last attempt is forgotten the next one takes its number, and a copy brings those of another day or of
/// another computer. That is why only `find` gives it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Reference {
    id: i64,
    /// The one in its content, which no other attempt has.
    code: String,
}

/// What is being tried, with everything needed to show it and to repeat it.
pub struct New<'a> {
    pub kind: &'a str,
    pub certification: &'a str,
    /// Identifier in the certification.
    pub source: &'a str,
    pub version: &'a str,
    pub language: &'a str,
    pub seed: i64,
    pub content: Value,
    /// How it is going, if it has something to say from the beginning.
    pub result: Option<String>,
}

pub fn start(store: &Store, mut new: New) -> Result<i64> {
    // What it asks can be that of another one.
    new.content["code"] = json!(unique());
    let connection = store.lock();
    connection.execute(
        "INSERT INTO attempts
             (certification, kind, source, version, language, seed, content, started_at, result)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        (
            new.certification,
            new.kind,
            new.source,
            new.version,
            new.language,
            new.seed,
            new.content.to_string(),
            now(),
            new.result,
        ),
    )?;
    Ok(connection.last_insert_rowid())
}

/// Starts again what another attempt asked, as it was.
pub fn repeat(store: &Store, id: i64) -> Result<i64> {
    let connection = store.lock();
    connection.execute(
        "INSERT INTO attempts (certification, kind, source, version, language, seed, content, started_at)
         SELECT certification, kind, source, version, language, seed, json_set(content, '$.code', ?), ?
         FROM attempts WHERE id = ?",
        (unique(), now(), id),
    )?;
    Ok(connection.last_insert_rowid())
}

/// How to refer to an attempt.
pub fn refer(store: &Store, id: i64) -> Result<Reference> {
    let connection = store.lock();
    let sql = "SELECT json_extract(content, '$.code') FROM attempts WHERE id = ?";
    let code = connection.query_row(sql, [id], |row| row.get(0));
    let code = code.optional()?;
    let code = code.ok_or_else(|| Error::new(Code::NotFound, id))?;
    Ok(Reference { id, code })
}

/// The number of the attempt to which something refers, if it is still there.
pub fn find(store: &Store, attempt: &Reference) -> Result<Option<i64>> {
    let connection = store.lock();
    // One with its content damaged is no longer any of them.
    let sql = "SELECT id FROM attempts WHERE id = ?
               AND CASE WHEN json_valid(content) THEN json_extract(content, '$.code') END = ?";
    let found = connection.query_row(sql, (attempt.id, &attempt.code), |row| row.get(0));
    Ok(found.optional()?)
}

/// Refuses what is asked from a page that was opened when the number was of another attempt.
pub fn refuse_other(store: &Store, id: i64, code: &Value) -> Result<()> {
    let code = code.as_str().unwrap_or_default().to_string();
    let found = find(store, &Reference { id, code })?;
    found
        .map(drop)
        .ok_or_else(|| Error::new(Code::NotFound, id))
}

/// Whether an attempt is of this kind.
pub fn is_of(store: &Store, kind: &str, id: i64) -> Result<bool> {
    let connection = store.lock();
    let sql = "SELECT kind = ? FROM attempts WHERE id = ?";
    let found = connection.query_row(sql, (kind, id), |row| row.get(0));
    Ok(found.optional()?.unwrap_or(false))
}

/// The language in which an attempt was begun, which is that of its texts.
pub fn language(store: &Store, id: i64) -> Result<Option<String>> {
    let connection = store.lock();
    let sql = "SELECT language FROM attempts WHERE id = ?";
    let found = connection.query_row(sql, [id], |row| row.get(0));
    Ok(found.optional()?)
}

/// Attempts of a kind, from newest to oldest. `more` are the columns that only this kind has, and `which`
/// the ones that count as done.
pub fn history(
    store: &Store,
    kind: &str,
    certification: &str,
    more: &str,
    which: &str,
) -> Result<Vec<Value>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(&format!(
        "SELECT id, version, language, started_at AS started, finished_at AS finished,
                json_extract(content, '$.title') AS title, {more}
         FROM attempts WHERE certification = :certification AND kind = :kind AND {which}
         ORDER BY id DESC"
    ))?;
    let names: Vec<String> = query.column_names().map(Into::into).collect();
    let given = named_params! { ":certification": certification, ":kind": kind };
    let attempts = query.query_map(given, |row| view(row, &names))?;
    Ok(attempts.collect::<rusqlite::Result<_>>()?)
}

/// A row, with the names of its columns.
fn view(row: &Row, names: &[String]) -> rusqlite::Result<Value> {
    let mut all = Map::new();
    for (place, name) in names.iter().enumerate() {
        let value = match row.get_ref(place)? {
            ValueRef::Integer(number) => json!(number),
            ValueRef::Real(number) => json!(number),
            ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
            ValueRef::Null | ValueRef::Blob(_) => Value::Null,
        };
        all.insert(name.clone(), value);
    }
    Ok(Value::Object(all))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::VERSION;

    #[test]
    fn only_the_same_attempt_is_found() {
        let store = Store::in_memory(VERSION).unwrap();
        let run = |sql: &str| store.lock().execute_batch(sql).unwrap();
        run("INSERT INTO certifications VALUES ('c', 'a', 'one', 'One', NULL, 1)");
        let new = |content: &Value| New {
            kind: "exam",
            certification: "c",
            source: "e",
            version: "1",
            language: "en",
            seed: 0,
            content: content.clone(),
            result: None,
        };
        let first = start(&store, new(&json!({ "title": "One" }))).unwrap();
        let attempt = refer(&store, first).unwrap();
        assert_eq!(find(&store, &attempt).unwrap(), Some(first));
        let second = repeat(&store, first).unwrap();
        assert_ne!(refer(&store, second).unwrap().code, attempt.code);

        // The next one takes its number.
        run("DELETE FROM attempts");
        assert_eq!(find(&store, &attempt).unwrap(), None);
        let content = json!({ "title": "One", "code": attempt.code });
        assert_eq!(start(&store, new(&content)).unwrap(), first);
        assert_eq!(find(&store, &attempt).unwrap(), None);
        run("UPDATE attempts SET content = '{'");
        assert_eq!(find(&store, &attempt).unwrap(), None);
    }
}
