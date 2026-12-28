//! What the attempts have in common in the data of the learner, whatever is tried in them.

use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, Row, named_params};
use serde_json::{Map, Value, json};

use crate::error::Result;
use crate::paths::now;
use crate::store::Store;

/// What is being tried, with everything needed to show it and to repeat it.
pub struct New<'a> {
    pub kind: &'a str,
    pub certification: &'a str,
    /// Identifier in the certification.
    pub source: &'a str,
    pub version: &'a str,
    pub language: &'a str,
    pub seed: i64,
    pub content: &'a Value,
    /// How it is going, if it has something to say from the beginning.
    pub result: Option<String>,
}

pub fn start(store: &Store, new: &New) -> Result<i64> {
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
            &new.result,
        ),
    )?;
    Ok(connection.last_insert_rowid())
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
