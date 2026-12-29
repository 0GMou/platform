//! The linked catalogs. A copy of each one is kept, so they can be seen without internet.

use std::fs;

use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use crate::activity::Task;
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, digest, is_unique, key, now, remove_folder, write_whole};
use crate::store::Store;
use index::{Entry, Index};
use source::{Check, Source};

pub mod folder;
pub mod index;
pub mod source;

const COPY: &str = "index.json";
const CARD_LIMIT: u64 = 5 * 1024 * 1024;
/// Of all the images of the cards of a catalog.
const CARDS_LIMIT: u64 = 200 * 1024 * 1024;

pub struct Catalog {
    pub key: String,
    pub address: String,
    pub refreshed: Option<i64>,
    /// Why the last refresh failed.
    pub problem: Option<String>,
}

pub fn list(store: &Store) -> Result<Vec<Catalog>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT key, address, refreshed_at, problem FROM catalogs ORDER BY added_at, address",
    )?;
    let catalogs = query.query_map([], |row| {
        Ok(Catalog {
            key: row.get(0)?,
            address: row.get(1)?,
            refreshed: row.get(2)?,
            problem: row.get(3)?,
        })
    })?;
    Ok(catalogs.collect::<rusqlite::Result<_>>()?)
}

/// Links a catalog after checking that it can be read.
pub fn link(store: &Store, paths: &Paths, written: &str, check: Check) -> Result<()> {
    let (address, source) = source::parse(written)?;
    let key = key(&[&address]);
    let known: Option<i64> = store
        .lock()
        .query_row("SELECT 1 FROM catalogs WHERE key = ?", [&key], |row| {
            row.get(0)
        })
        .optional()?;
    if known.is_some() {
        return Err(Error::new(Code::AlreadyLinked, address));
    }
    download(paths, &key, &address, &source, check).inspect_err(|_| forget(paths, &key))?;
    remember(store, &address, Some(now()))
}

/// Writes down a catalog without reading it yet.
pub fn remember(store: &Store, address: &str, refreshed: Option<i64>) -> Result<()> {
    store.lock().execute(
        "INSERT OR IGNORE INTO catalogs (key, address, added_at, refreshed_at) VALUES (?, ?, ?, ?)",
        (key(&[address]), address, now(), refreshed),
    )?;
    Ok(())
}

/// Its certifications stay in the library, without updates.
pub fn unlink(store: &Store, paths: &Paths, key: &str) -> Result<()> {
    let removed = store
        .lock()
        .execute("DELETE FROM catalogs WHERE key = ?", [key])?;
    if removed == 0 {
        return Err(Error::new(Code::NotFound, key));
    }
    forget(paths, key);
    Ok(())
}

/// Deletes the copy of a catalog. If something of it is in use, it goes in the next start.
fn forget(paths: &Paths, key: &str) {
    let _ = remove_folder(&paths.cache.join(key));
}

/// Deletes the copies of the catalogs that are not linked.
pub fn sweep(store: &Store, paths: &Paths) -> Result<()> {
    let linked = list(store)?;
    for entry in fs::read_dir(&paths.cache)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // What is called in another way is not the copy of a catalog.
        if is_unique(&name) && !linked.iter().any(|catalog| catalog.key == name) {
            forget(paths, &name);
        }
    }
    Ok(())
}

/// Reads all the catalogs again. One that fails keeps its last copy.
pub fn refresh(store: &Store, paths: &Paths, task: &Task, check: Check) -> Result<()> {
    let catalogs = list(store)?;
    let mut failure = None;
    for (done, catalog) in catalogs.iter().enumerate() {
        check()?;
        task.progress(done, catalogs.len());
        task.log(&catalog.address);
        if let Err(error) = read_again(store, paths, catalog, check) {
            failure = Some(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

/// Reads a catalog again, and remembers how it went.
pub fn read_again(store: &Store, paths: &Paths, catalog: &Catalog, check: Check) -> Result<()> {
    let result = source::parse(&catalog.address)
        .and_then(|(_, source)| download(paths, &catalog.key, &catalog.address, &source, check));
    let problem = result.as_ref().err().map(|error| error.code);
    if problem == Some(Code::Cancelled) {
        // That says nothing of the catalog.
        return result;
    }
    let problem = problem.map(Code::name);
    let known = store.lock().execute(
        "UPDATE catalogs SET problem = ?1,
         refreshed_at = CASE WHEN ?1 IS NULL THEN ?2 ELSE refreshed_at END WHERE key = ?3",
        (problem, now(), &catalog.key),
    )?;
    if known == 0 {
        // It was unlinked meanwhile.
        forget(paths, &catalog.key);
    }
    result
}

/// Saves the index and the images of the cards.
fn download(paths: &Paths, key: &str, address: &str, source: &Source, check: Check) -> Result<()> {
    let content = source.index(&paths.staging, check)?;
    let index = Index::parse(address, &content)?;
    let folder = paths.cache.join(key);
    fs::create_dir_all(&folder)?;
    let mut kept = vec![COPY.to_string()];
    let mut left = CARDS_LIMIT;
    for entry in &index.entries {
        let Some(image) = entry.image() else { continue };
        // A card without its image is still useful.
        if image.size > CARD_LIMIT.min(left) {
            continue;
        }
        left -= image.size;
        let name = card_name(&image.digest, &image.path);
        let target = folder.join(&name);
        kept.push(name);
        if target.is_file() {
            continue;
        }
        let place = format!("{}/{}", entry.folder, image.path);
        match source.read(&place, image.size, check) {
            Ok(content) if digest(&content) == image.digest => write_whole(&target, &content)?,
            Err(error) if error.code == Code::Cancelled => return Err(error),
            _ => {}
        }
    }
    write_whole(&folder.join(COPY), &content)?;
    for file in fs::read_dir(&folder)?.flatten() {
        if !kept.iter().any(|name| file.file_name() == name.as_str()) {
            let _ = fs::remove_file(file.path());
        }
    }
    Ok(())
}

fn card_name(digest: &str, path: &str) -> String {
    let extension = path.rsplit('.').next().unwrap_or_default();
    format!("{digest}.{extension}")
}

/// The last copy of a catalog.
pub fn saved(paths: &Paths, catalog: &Catalog) -> Option<Index> {
    let content = fs::read(paths.cache.join(&catalog.key).join(COPY)).ok()?;
    Index::parse(&catalog.address, &content).ok()
}

/// Finds a certification in the linked catalogs.
pub fn find(store: &Store, paths: &Paths, certification: &str) -> Result<(Catalog, Entry)> {
    for catalog in list(store)? {
        let entries = saved(paths, &catalog).map_or(Vec::new(), |index| index.entries);
        if let Some(entry) = entries.into_iter().find(|entry| entry.key == certification) {
            return Ok((catalog, entry));
        }
    }
    Err(Error::new(Code::NotInCatalogs, certification))
}

/// Address of the image of a card, inside the application.
pub fn card_address(paths: &Paths, catalog: &str, entry: &Entry) -> Value {
    let name = entry
        .image()
        .map(|image| card_name(&image.digest, &image.path));
    match name.filter(|name| paths.cache.join(catalog).join(name).is_file()) {
        Some(name) => json!(format!("/cards/{catalog}/{name}")),
        None => Value::Null,
    }
}
