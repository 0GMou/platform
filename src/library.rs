//! Installed certifications, ready to show.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};
use standard::certification::Certification;
use standard::resolution;

use crate::error::{Code, Error, Result};
use crate::install::{self, Installed};
use crate::paths::Paths;
use crate::store::Store;

/// A certification that has been in the library at some time.
pub struct Record {
    pub key: String,
    pub catalog: String,
    pub id: String,
    pub title: String,
    pub language: Option<String>,
    pub in_library: bool,
}

pub fn records(store: &Store) -> Result<Vec<Record>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT key, catalog, id, title, language, in_library FROM certifications ORDER BY title",
    )?;
    let records = query.query_map([], |row| {
        Ok(Record {
            key: row.get(0)?,
            catalog: row.get(1)?,
            id: row.get(2)?,
            title: row.get(3)?,
            language: row.get(4)?,
            in_library: row.get(5)?,
        })
    })?;
    Ok(records.collect::<rusqlite::Result<_>>()?)
}

pub fn record(store: &Store, key: &str) -> Result<Record> {
    let found = records(store)?.into_iter().find(|record| record.key == key);
    found.ok_or_else(|| Error::new(Code::NotFound, key))
}

/// Writes down that a certification is in the library.
pub fn add(store: &Store, key: &str, installed: &Installed) -> Result<()> {
    store.lock().execute(
        "INSERT INTO certifications (key, catalog, id, title, in_library) VALUES (?, ?, ?, ?, 1)
         ON CONFLICT (key) DO UPDATE SET title = excluded.title, in_library = 1",
        (key, &installed.catalog, &installed.id, &installed.title),
    )?;
    Ok(())
}

/// Takes it out of the library. Its progress stays.
pub fn take_out(store: &Store, key: &str) -> Result<()> {
    let sql = "UPDATE certifications SET in_library = 0 WHERE key = ?";
    store.lock().execute(sql, [key])?;
    Ok(())
}

pub fn set_language(store: &Store, key: &str, language: Option<&str>) -> Result<()> {
    let sql = "UPDATE certifications SET language = ? WHERE key = ?";
    store.lock().execute(sql, (language, key))?;
    Ok(())
}

/// Makes the library match what is on the disk, which survives even if the data is lost.
pub fn recover(store: &Store, paths: &Paths) -> Result<()> {
    for key in install::list(paths)? {
        let sql = "SELECT 1 FROM certifications WHERE key = ? AND in_library = 1";
        let known: Option<i64> = store
            .lock()
            .query_row(sql, [&key], |row| row.get(0))
            .optional()?;
        if let (None, Some(installed)) = (known, install::read(paths, &key)) {
            add(store, &key, &installed)?;
        }
    }
    Ok(())
}

/// A certification in one language.
pub struct Content {
    pub key: String,
    pub installed: Installed,
    pub language: String,
    /// Every language it has, starting with the original.
    pub languages: Vec<String>,
    /// Complete form, as the standard defines it.
    pub resolved: Value,
}

/// Reading a certification checks it whole, so what has been read is kept.
#[derive(Default)]
pub struct Library {
    /// By name of the folder, which is different in each installation.
    opened: Mutex<HashMap<String, Arc<Certification>>>,
}

impl Library {
    /// `language` is that of the interface, and yields to the one chosen for the certification.
    pub fn open(&self, store: &Store, paths: &Paths, key: &str, language: &str) -> Result<Content> {
        let record = record(store, key)?;
        let missing = || Error::new(Code::MissingContent, key);
        let installed = install::read(paths, key).ok_or_else(missing)?;
        let certification = self.certification(paths, key, &installed)?;
        let original = certification.manifest.value["language"].as_str();
        let languages: Vec<String> = original
            .into_iter()
            .chain(certification.translations.keys().map(String::as_str))
            .map(str::to_string)
            .collect();
        let wanted = record.language.as_deref().unwrap_or(language);
        let language = closest(wanted, &languages);
        Ok(Content {
            key: key.to_string(),
            resolved: resolution::resolve(&certification, Some(&language)),
            installed,
            language,
            languages,
        })
    }

    /// Whether some text of a certification, in any of its languages, gives a file to the learner. The
    /// others are only for the machines, and can have the answers in them.
    pub fn gives(&self, paths: &Paths, key: &str, path: &str, in_exam: bool) -> Result<bool> {
        let missing = || Error::new(Code::MissingContent, key);
        let installed = install::read(paths, key).ok_or_else(missing)?;
        let certification = self.certification(paths, key, &installed)?;
        let languages = certification
            .translations
            .keys()
            .map(|one| Some(one.as_str()));
        let mut all = std::iter::once(None).chain(languages);
        Ok(all.any(|language| {
            is_given(
                &resolution::resolve(&certification, language),
                path,
                in_exam,
            )
        }))
    }

    fn certification(
        &self,
        paths: &Paths,
        key: &str,
        installed: &Installed,
    ) -> Result<Arc<Certification>> {
        let name = format!("{key}/{}", installed.current.folder);
        if let Some(opened) = self.opened.lock().unwrap().get(&name) {
            return Ok(opened.clone());
        }
        let folder = install::folder(paths, key, &installed.current);
        let certification = Arc::new(install::open(&folder)?);
        let mut opened = self.opened.lock().unwrap();
        opened.retain(|other, _| !other.starts_with(&format!("{key}/")));
        opened.insert(name, certification.clone());
        Ok(certification)
    }
}

/// What the machines do, which nobody reads.
const FOR_MACHINES: [&str; 2] = ["prepare", "solve"];
/// What cannot be read during an exam.
const CLOSED: [&str; 4] = ["lessons", "hints", "solution", "explanation"];

fn is_given(place: &Value, path: &str, in_exam: bool) -> bool {
    match place {
        Value::String(text) => {
            text.contains(path) && markdown::downloads(text).iter().any(|one| one == path)
        }
        Value::Array(items) => items.iter().any(|item| is_given(item, path, in_exam)),
        Value::Object(fields) => fields.iter().any(|(name, value)| {
            let name = name.as_str();
            let is_read = !FOR_MACHINES.contains(&name) && !(in_exam && CLOSED.contains(&name));
            is_read && is_given(value, path, in_exam)
        }),
        _ => false,
    }
}

/// The same language, another variant of it, or the original one, which is the first.
fn closest(wanted: &str, languages: &[String]) -> String {
    let base = |language: &str| language.split('-').next().unwrap_or_default().to_string();
    let same = languages.iter().find(|language| *language == wanted);
    let similar = || {
        languages
            .iter()
            .find(|language| base(language) == base(wanted))
    };
    let found = same.or_else(similar).or(languages.first());
    found.cloned().unwrap_or_default()
}

/// The items of one kind that belong to a block, in order: their id and their content.
pub fn in_block<'a>(resolved: &'a Value, kind: &str, block: &str) -> Vec<(&'a str, &'a Value)> {
    sorted(resolved, kind, |item| item["block"] == block)
}

pub fn sorted<'a>(
    resolved: &'a Value,
    kind: &str,
    filter: impl Fn(&Value) -> bool,
) -> Vec<(&'a str, &'a Value)> {
    let items = resolved[kind].as_object().into_iter().flat_map(Map::iter);
    let mut items: Vec<_> = items
        .filter(|(_, item)| filter(item))
        .map(|(id, item)| (id.as_str(), item))
        .collect();
    items.sort_by_key(|(id, item)| (item["order"].as_i64().unwrap_or(0), *id));
    items
}

/// Every lesson in the order in which it is read: `(block, id)`.
pub fn lessons(resolved: &Value) -> Vec<(&str, &str)> {
    let blocks = standard::certification::list(&resolved["certification"]["blocks"]).iter();
    blocks
        .filter_map(|block| block["id"].as_str())
        .flat_map(|block| {
            let lessons = in_block(resolved, "lessons", block);
            lessons.into_iter().map(move |(id, _)| (block, id))
        })
        .collect()
}

pub fn version_state(installed: &Installed) -> Value {
    json!({
        "version": installed.current.version,
        "previous": installed.previous.as_ref().map(|previous| &previous.version),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closest_language_is_chosen() {
        let languages = ["en", "pt-BR", "es"].map(str::to_string);
        for (wanted, chosen) in [("es", "es"), ("pt", "pt-BR"), ("es-MX", "es"), ("fr", "en")] {
            assert_eq!(closest(wanted, &languages), chosen);
        }
    }
}
