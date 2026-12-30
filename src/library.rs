//! Installed certifications, ready to show.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};
use standard::certification::Certification;
use standard::resolution;

use crate::error::{Code, Error, Result};
use crate::install::{self, Installed, Version};
use crate::language::closest;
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

/// Takes it out of the library. Its progress stays, with the title that it had for the learner.
pub fn take_out(store: &Store, key: &str, title: &str) -> Result<()> {
    let sql = "UPDATE certifications SET in_library = 0, title = ? WHERE key = ?";
    store.lock().execute(sql, (title, key))?;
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
    /// While it exists, so does the folder of its version, from which a lab takes what its machines need.
    pub in_use: Arc<()>,
}

/// Reading a certification checks it whole, so what has been read is kept.
#[derive(Default)]
pub struct Library {
    /// By name of the folder.
    opened: Mutex<HashMap<String, Arc<Certification>>>,
    /// The folders that someone is reading, by the same name.
    in_use: Mutex<HashMap<String, Weak<()>>>,
}

impl Library {
    /// `language` is that of the interface, and yields to the one chosen for the certification.
    pub fn open(&self, store: &Store, paths: &Paths, key: &str, language: &str) -> Result<Content> {
        let record = record(store, key)?;
        let (installed, version, in_use) = self.take(paths, key, None)?;
        let certification = self.certification(paths, key, &version)?;
        let original = certification.manifest.value["language"].as_str();
        let languages: Vec<String> = original
            .into_iter()
            .chain(certification.translations.keys().map(String::as_str))
            .map(str::to_string)
            .collect();
        let wanted = record.language.as_deref().unwrap_or(language);
        let language = closest(wanted, languages.iter().map(String::as_str)).to_string();
        Ok(Content {
            key: key.to_string(),
            resolved: resolution::resolve(&certification, Some(&language)),
            installed,
            language,
            languages,
            in_use,
        })
    }

    /// What is installed and one of its versions, whose folder stays while the last thing that it returns
    /// exists. If it is not said which one, it is the one in use.
    fn take(
        &self,
        paths: &Paths,
        key: &str,
        version: Option<&str>,
    ) -> Result<(Installed, Version, Arc<()>)> {
        let mut folders = self.in_use.lock().unwrap();
        let missing = || Error::new(Code::MissingContent, key);
        let installed = install::read(paths, key).ok_or_else(missing)?;
        let version = installed.kept(version).ok_or_else(missing)?.clone();
        folders.retain(|_, one| one.strong_count() > 0);
        let folder = folders.entry(name(key, &version)).or_default();
        let in_use = folder.upgrade().unwrap_or_default();
        *folder = Arc::downgrade(&in_use);
        Ok((installed, version, in_use))
    }

    /// Deletes the versions of a certification that nobody needs. Those that someone is reading are
    /// deleted in the next sweep.
    pub fn sweep(&self, paths: &Paths, key: &str) {
        let folders = self.in_use.lock().unwrap();
        install::sweep_versions(paths, key, |folder| {
            let user = folders.get(&format!("{key}/{folder}"));
            user.is_some_and(|one| one.strong_count() > 0)
        });
    }

    /// Whether some text of a version, in any of its languages, gives a file to the learner. The others are
    /// only for the machines, and can have the answers in them.
    pub fn gives(
        &self,
        paths: &Paths,
        key: &str,
        version: Option<&str>,
        path: &str,
        in_exam: bool,
    ) -> Result<bool> {
        let (_, version, _in_use) = self.take(paths, key, version)?;
        let certification = self.certification(paths, key, &version)?;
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
        version: &Version,
    ) -> Result<Arc<Certification>> {
        let name = name(key, version);
        if let Some(opened) = self.opened.lock().unwrap().get(&name) {
            return Ok(opened.clone());
        }
        let folder = install::folder(paths, key, version);
        let certification = Arc::new(install::open(&folder)?);
        let mut opened = self.opened.lock().unwrap();
        opened.retain(|other, _| !other.starts_with(&format!("{key}/")));
        opened.insert(name, certification.clone());
        Ok(certification)
    }
}

/// Name of the folder of a version, which is different in each installation.
fn name(key: &str, version: &Version) -> String {
    format!("{key}/{}", version.folder)
}

/// What the machines do, which nobody reads.
const FOR_MACHINES: [&str; 2] = ["prepare", "solve"];
/// What cannot be read during an exam.
const CLOSED: [&str; 5] = ["lessons", "hints", "solution", "advice", "explanation"];

fn is_given(resolved: &Value, path: &str, in_exam: bool) -> bool {
    let kinds = resolved.as_object().into_iter().flatten();
    let mut kinds = kinds.filter(|(kind, _)| !(in_exam && CLOSED.contains(&kind.as_str())));
    kinds.any(|(kind, content)| match kind.as_str() {
        "certification" => has_link(content, path, in_exam),
        // The author chooses their names, which can be those of what is closed.
        _ => {
            let mut items = content.as_object().into_iter().flat_map(Map::values);
            items.any(|item| has_link(item, path, in_exam))
        }
    })
}

fn has_link(place: &Value, path: &str, in_exam: bool) -> bool {
    match place {
        Value::String(text) => {
            text.contains(path) && markdown::downloads(text).iter().any(|one| one == path)
        }
        Value::Array(items) => items.iter().any(|item| has_link(item, path, in_exam)),
        Value::Object(fields) => fields.iter().any(|(name, value)| {
            let name = name.as_str();
            let is_read = !FOR_MACHINES.contains(&name) && !(in_exam && CLOSED.contains(&name));
            is_read && has_link(value, path, in_exam)
        }),
        _ => false,
    }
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
    fn during_an_exam_nothing_closed_gives_a_file() {
        let text = |name: &str| json!(format!("See [this](files/{name}.txt)."));
        let resolved = json!({
            "lessons": { "one": { "text": text("lesson") } },
            "exercises": {
                "one": {
                    "statement": text("statement"),
                    "hints": [text("hint")],
                    "solution": text("solution"),
                    "objectives": [{ "title": "Make it", "advice": text("advice") }],
                    "solve": [{ "run": text("answer") }],
                },
                "prepare": { "statement": text("prepare") },
                "solution": { "statement": text("named") },
            },
            "questions": {
                "one": { "questions": [{ "text": text("question"), "explanation": text("explanation") }] },
            },
        });
        let gives =
            |name: &str, in_exam| is_given(&resolved, &format!("files/{name}.txt"), in_exam);
        for name in ["lesson", "hint", "solution", "advice", "explanation"] {
            assert!(gives(name, false) && !gives(name, true), "{name}");
        }
        // The last two are only called like something that is closed.
        for name in ["statement", "question", "prepare", "named"] {
            assert!(gives(name, false) && gives(name, true), "{name}");
        }
        assert!(!gives("answer", false));
    }
}
