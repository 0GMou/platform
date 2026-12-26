//! The learner's data, in one SQLite file.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::Connection;
use serde_json::Value;

use crate::error::{Code, Error, Result};

/// Each step takes the data from one version to the next. Published steps never change.
const MIGRATIONS: &[&str] = &[
    include_str!("1.sql"),
    include_str!("2.sql"),
    include_str!("3.sql"),
];

pub const VERSION: usize = MIGRATIONS.len();

pub struct Store {
    connection: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        Store::prepare(connection, VERSION)
    }

    /// Data that only lives in memory, as another version of the application would have it.
    pub fn in_memory(version: usize) -> Result<Self> {
        Store::prepare(Connection::open_in_memory()?, version)
    }

    fn prepare(connection: Connection, version: usize) -> Result<Self> {
        let state: String = connection.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
        if state != "ok" {
            return Err(Error::new(Code::Storage, state));
        }
        connection.pragma_update(None, "foreign_keys", true)?;
        let store = Store {
            connection: Mutex::new(connection),
        };
        store.migrate(version)?;
        Ok(store)
    }

    pub fn migrate(&self, version: usize) -> Result<()> {
        let mut connection = self.lock();
        let current: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let current = current as usize;
        if current > VERSION {
            let detail = format!("data {current}, application {VERSION}");
            return Err(Error::new(Code::NewerData, detail));
        }
        for (step, sql) in MIGRATIONS.iter().enumerate().take(version).skip(current) {
            let transaction = connection.transaction()?;
            transaction.execute_batch(sql)?;
            transaction.pragma_update(None, "user_version", step as i64 + 1)?;
            transaction.commit()?;
        }
        Ok(())
    }

    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn setting(&self, name: &str) -> Result<Value> {
        let connection = self.lock();
        let mut query = connection.prepare_cached("SELECT value FROM settings WHERE name = ?")?;
        let mut rows = query.query([name])?;
        Ok(match rows.next()? {
            // One that cannot be read goes back to its initial value.
            Some(row) => serde_json::from_str(&row.get::<_, String>(0)?).unwrap_or_default(),
            None => Value::Null,
        })
    }

    pub fn set_setting(&self, name: &str, value: &Value) -> Result<()> {
        self.lock().execute(
            "INSERT INTO settings (name, value) VALUES (?, ?)
             ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            (name, value.to_string()),
        )?;
        Ok(())
    }
}
