//! Copies of the learner's data in one JSON file that any later version can read.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::types::{Value as Cell, ValueRef};
use rusqlite::{Connection, ErrorCode, params_from_iter};
use serde_json::{Map, Value, json};

use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::exam;
use crate::paths::{self, PARTIAL, Paths, key, now, write_whole};
use crate::store::{Store, VERSION};

/// In an order in which nothing refers to something that comes later. The record of the activity is
/// not part of a copy, and neither are the certifications, which can be installed again.
const TABLES: [&str; 6] = [
    "settings",
    "catalogs",
    "certifications",
    "lessons_read",
    "attempts",
    "answers",
];

/// The newest copies, which are always kept, and the days of which the last one is kept too. An afternoon
/// with many changes does not take away those of the days before.
const KEPT: usize = 10;
const DAYS_KEPT: usize = 10;
/// That of a copy, whose name is its date.
const EXTENSION: &str = "json";
const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;

pub fn export(store: &Store) -> Result<Value> {
    let version = store.version()?;
    let connection = store.lock();
    let mut tables = Map::new();
    for table in TABLES {
        let mut query = connection.prepare(&format!("SELECT * FROM {table}"))?;
        let columns: Vec<String> = query.column_names().map(str::to_string).collect();
        let mut rows = query.query([])?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            let mut item = Map::new();
            for (index, column) in columns.iter().enumerate() {
                item.insert(column.clone(), to_json(row.get_ref(index)?)?);
            }
            items.push(Value::Object(item));
        }
        tables.insert(table.to_string(), Value::Array(items));
    }
    Ok(json!({
        "format": BRAND["identifier"],
        "version": version,
        "created": now(),
        "tables": tables,
    }))
}

/// Reads a copy that the learner brings, which anyone could have made.
pub fn from_outside(content: &[u8]) -> Result<Value> {
    let invalid = |error| Error::new(Code::InvalidBackup, error);
    let mut copy: Value = serde_json::from_slice(content).map_err(invalid)?;
    // It can have any shape.
    let catalogs = copy.pointer_mut("/tables/catalogs");
    if let Some(catalogs) = catalogs.and_then(Value::as_array_mut) {
        // Looking in a folder of another computer is enough for Windows to tell it who the learner is.
        // They can link it again.
        catalogs.retain(|catalog| {
            let address = catalog["address"].as_str().unwrap_or_default();
            !address.starts_with(r"\\") && !address.starts_with("//")
        });
    }
    Ok(copy)
}

/// Whether a row could have been written by the application. The keys are names of folders, so another
/// one could lead out of those of the application.
fn is_own(table: &str, row: &Value) -> bool {
    let text = |name: &str| row[name].as_str().unwrap_or_default();
    match table {
        "catalogs" => text("key") == key(&[text("address")]),
        "certifications" => text("key") == key(&[text("catalog"), text("id")]),
        // Those of the others are of a certification.
        _ => true,
    }
}

/// Whether the application can read what is written inside a row. What it cannot read would not even let
/// it open.
fn is_sound(table: &str, row: &Value) -> bool {
    let text = |name: &str| row[name].as_str().unwrap_or_default();
    let inside = |name: &str| serde_json::from_str::<Value>(text(name));
    match table {
        "settings" => inside("value").is_ok(),
        "answers" => inside("answer").is_ok(),
        "attempts" => {
            let content = inside("content").unwrap_or_default();
            let is_titled = content["title"].is_string() || content["title"].is_null();
            let result = &row["result"];
            let is_right = match row["kind"] == "exam" {
                true => exam::is_sound(&content, text("result")),
                false => result.is_null() || inside("result").is_ok_and(|own| own.is_object()),
            };
            content.is_object() && is_titled && is_right
        }
        _ => true,
    }
}

/// Replaces all the data with that of a copy, or changes nothing if something is wrong.
pub fn import(store: &Store, backup: &Value) -> Result<()> {
    let version = backup["version"].as_u64().unwrap_or(0) as usize;
    if version == 0 || backup["format"] != BRAND["identifier"] {
        return Err(Code::InvalidBackup.into());
    }
    if version > VERSION {
        let detail = format!("data {version}, application {VERSION}");
        return Err(Error::new(Code::NewerData, detail));
    }
    let updated;
    let backup = if version < VERSION {
        // An old copy goes through the same steps as the data of an old application.
        let old = Store::in_memory(version)?;
        replace(&mut old.lock(), backup)?;
        old.migrate(VERSION)?;
        updated = export(&old)?;
        &updated
    } else {
        backup
    };
    replace(&mut store.lock(), backup)
}

fn replace(connection: &mut Connection, backup: &Value) -> Result<()> {
    let invalid = |detail: &dyn std::fmt::Display| Error::new(Code::InvalidBackup, detail);
    let transaction = connection.transaction()?;
    for table in TABLES.iter().rev() {
        transaction.execute(&format!("DELETE FROM {table}"), [])?;
    }
    for table in TABLES {
        // The names of the columns come from the database, never from the file.
        let columns: Vec<String> = {
            let query = transaction.prepare(&format!("SELECT * FROM {table}"))?;
            query.column_names().map(str::to_string).collect()
        };
        let marks = vec!["?"; columns.len()].join(", ");
        let sql = format!(
            "INSERT INTO {table} ({}) VALUES ({marks})",
            columns.join(", ")
        );
        let mut insert = transaction.prepare(&sql)?;
        let rows = backup["tables"][table].as_array();
        for row in rows.ok_or_else(|| invalid(&table))? {
            if !is_own(table, row) || !is_sound(table, row) {
                return Err(invalid(&format!("{table}: {}", row["key"])));
            }
            let cells = columns
                .iter()
                .map(|column| from_json(&row[column.as_str()]));
            let cells: Option<Vec<Cell>> = cells.collect();
            let cells = cells.ok_or_else(|| invalid(&table))?;
            insert.execute(params_from_iter(cells)).map_err(|error| {
                match error.sqlite_error_code() {
                    // There is nothing wrong in the copy.
                    Some(ErrorCode::DiskFull | ErrorCode::SystemIoFailure) => error.into(),
                    _ => invalid(&format!("{table}: {error}")),
                }
            })?;
        }
    }
    Ok(transaction.commit()?)
}

fn to_json(cell: ValueRef) -> Result<Value> {
    Ok(match cell {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => json!(number),
        ValueRef::Real(number) => json!(number),
        ValueRef::Text(_) => json!(cell.as_str().map_err(rusqlite::Error::from)?),
        ValueRef::Blob(_) => return Err(Error::new(Code::Storage, "blob")),
    })
}

fn from_json(value: &Value) -> Option<Cell> {
    Some(match value {
        Value::Null => Cell::Null,
        Value::Number(number) => match number.as_i64() {
            Some(number) => Cell::Integer(number),
            None => Cell::Real(number.as_f64()?),
        },
        Value::String(text) => Cell::Text(text.clone()),
        _ => return None,
    })
}

/// Saves an automatic copy and deletes the oldest ones.
pub fn save(store: &Store, paths: &Paths) -> Result<()> {
    keep(&export(store)?, paths)
}

fn keep(copy: &Value, paths: &Paths) -> Result<()> {
    // What another one is writing is not something left halfway.
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    for cut in dates(paths, PARTIAL)? {
        let _ = fs::remove_file(path(paths, cut).with_extension(PARTIAL));
    }
    let last = list(paths)?.first().copied().unwrap_or(0);
    // Two copies in the same second would have the same name.
    let time = now().max(last + 1);
    write_whole(&path(paths, time), copy.to_string().as_bytes())?;
    for old in surplus(&list(paths)?) {
        let _ = fs::remove_file(path(paths, old));
    }
    Ok(())
}

/// Those that are no longer kept, of some dates from newest to oldest.
fn surplus(dates: &[i64]) -> Vec<i64> {
    let mut days = BTreeSet::new();
    let mut surplus = Vec::new();
    for (index, date) in dates.iter().enumerate() {
        let is_last_of_day = days.insert(date.div_euclid(DAY)) && days.len() <= DAYS_KEPT;
        if index >= KEPT && !is_last_of_day {
            surplus.push(*date);
        }
    }
    surplus
}

/// Gives a date of now to the copies that were made with the clock ahead of time. Otherwise, there would
/// be no others until that day came.
fn bring_back(paths: &Paths) -> Result<()> {
    // Two copies in the same second are one after the other, so the last ones can be ahead for a moment.
    let limit = now() + HOUR;
    let dates = list(paths)?;
    let (ahead, right): (Vec<_>, Vec<_>) = dates.into_iter().partition(|date| *date > limit);
    let last = right.first().copied().unwrap_or(0);
    let first = now().max(last + 1);
    for (free, date) in (first..).zip(ahead.iter().rev()) {
        paths::patiently(|| fs::rename(path(paths, *date), path(paths, free)))?;
    }
    Ok(())
}

/// Saves a copy if something has changed since the last one.
pub fn save_changes(store: &Store, paths: &Paths) -> Result<()> {
    bring_back(paths)?;
    let copy = export(store)?;
    let last = list(paths)?
        .first()
        .and_then(|date| read(paths, *date).ok());
    let is_same = |last: Value| {
        ["version", "tables"]
            .iter()
            .all(|part| last[part] == copy[part])
    };
    match last.is_some_and(is_same) {
        true => Ok(()),
        false => keep(&copy, paths),
    }
}

/// Dates of the automatic copies, from newest to oldest. The date is also their name.
pub fn list(paths: &Paths) -> Result<Vec<i64>> {
    let mut dates = dates(paths, EXTENSION)?;
    dates.sort_by(|a, b| b.cmp(a));
    Ok(dates)
}

fn dates(paths: &Paths, extension: &str) -> Result<Vec<i64>> {
    let entries = fs::read_dir(&paths.backups)?.flatten();
    let dates = entries.filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let (date, end) = name.split_once('.')?;
        (end == extension).then(|| date.parse().ok())?
    });
    Ok(dates.collect())
}

pub fn read(paths: &Paths, date: i64) -> Result<Value> {
    let file = path(paths, date);
    let content = paths::read(&file).map_err(|error| match paths::is_held(&error) {
        true => Error::new(Code::Files, format!("{}: {error}", file.display())),
        false => Error::new(Code::NotFound, date),
    })?;
    serde_json::from_slice(&content).map_err(|error| Error::new(Code::InvalidBackup, error))
}

/// Puts in their place the data of the newest copy that is sound. It says which one, if there is any. It
/// fails if the data cannot be written, as with the disk full, or if another program has the copy: an older one
/// would lose more.
pub fn import_last(store: &Store, paths: &Paths) -> Result<Option<PathBuf>> {
    for date in list(paths)? {
        let copy = read(paths, date);
        match copy.and_then(|copy| import(store, &copy)) {
            Ok(()) => return Ok(Some(path(paths, date))),
            Err(error) if matches!(error.code, Code::Storage | Code::Files) => return Err(error),
            Err(_) => {}
        }
    }
    Ok(None)
}

fn path(paths: &Paths, date: i64) -> PathBuf {
    paths.backups.join(format!("{date}.{EXTENSION}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_takes_away_what_another_one_left_halfway() {
        let root = std::env::temp_dir().join(format!("backup-{}", crate::paths::unique()));
        let paths = Paths::create(&root).unwrap();
        let store = Store::in_memory(VERSION).unwrap();
        let halfway = path(&paths, 1).with_extension(PARTIAL);
        // Of someone else, who has it there for some reason.
        let other = paths.backups.join("mine.partial");
        for file in [&halfway, &other] {
            fs::write(file, "{").unwrap();
        }
        save(&store, &paths).unwrap();
        assert!(!halfway.exists() && other.exists());
        assert_eq!(list(&paths).unwrap().len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_full_disk_does_not_make_a_copy_wrong() {
        let root = std::env::temp_dir().join(format!("backup-{}", crate::paths::unique()));
        let paths = Paths::create(&root).unwrap();
        let store = Store::open(&paths.data.join("data.sqlite")).unwrap();
        store.migrate(VERSION).unwrap();
        save(&store, &paths).unwrap();
        // The newest one is damaged, and the one before has much more than the oldest.
        let long = json!("x".repeat(10_000));
        for number in 0..300 {
            let name = format!("setting-{number}");
            store.set_setting(&name, &long).unwrap();
        }
        save(&store, &paths).unwrap();
        let [last, _] = list(&paths).unwrap()[..] else {
            panic!("there are two copies")
        };
        fs::write(path(&paths, last + 1), "{").unwrap();
        let is_empty = || store.setting("setting-1").unwrap().is_null();
        let empty = "DELETE FROM settings; VACUUM; PRAGMA max_page_count = 100";
        store.lock().execute_batch(empty).unwrap();
        assert_eq!(import_last(&store, &paths).unwrap_err().code, Code::Storage);
        assert!(is_empty());
        let room = "PRAGMA max_page_count = 100000";
        store.lock().execute_batch(room).unwrap();
        let taken = import_last(&store, &paths).unwrap();
        assert_eq!(taken, Some(path(&paths, last)));
        assert!(!is_empty());
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn many_copies_of_one_day_do_not_take_away_the_others() {
        let today = 20_000 * DAY + 20 * HOUR;
        let often = (0..30).map(|index| today - index * 600);
        let before = (1..15).flat_map(|day| [today - day * DAY, today - day * DAY - HOUR]);
        let dates: Vec<i64> = often.chain(before).collect();
        let surplus = surplus(&dates);
        let kept: Vec<_> = dates
            .iter()
            .filter(|date| !surplus.contains(date))
            .collect();
        assert_eq!(kept.len(), KEPT + DAYS_KEPT - 1);
        assert_eq!(kept[..KEPT], dates.iter().take(KEPT).collect::<Vec<_>>());
        for day in 1..DAYS_KEPT as i64 {
            assert!(kept.contains(&&(today - day * DAY)), "{day}");
        }
    }
}
