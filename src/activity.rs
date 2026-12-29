//! What happens in the background: a record that is kept, and events for the open pages.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::Row;
use serde_json::{Value, json};

use crate::error::{Code, Result};
use crate::paths::now;
use crate::store::Store;

const KEPT: usize = 200;
/// Characters of a line of the record. Some come from a machine, which could say anything.
const LINE_LIMIT: usize = 64 * 1024;

/// Pages that are listening.
#[derive(Default)]
pub struct Events {
    listeners: Mutex<Vec<Sender<String>>>,
    /// Each listener holds a copy, so the copies say how many there are.
    open: Arc<()>,
}

/// Receives the events for as long as it exists.
pub struct Listener {
    events: Receiver<String>,
    _open: Arc<()>,
}

impl Listener {
    /// Waits for the next event. Being a method, whoever calls it keeps the
    /// whole listener and not only its channel.
    pub fn next(&self, wait: Duration) -> std::result::Result<String, RecvTimeoutError> {
        self.events.recv_timeout(wait)
    }
}

impl Events {
    pub fn listen(&self) -> Listener {
        let (sender, receiver) = mpsc::channel();
        self.listeners.lock().unwrap().push(sender);
        Listener {
            events: receiver,
            _open: self.open.clone(),
        }
    }

    /// Whether there is any open page. One that has closed counts until the next heartbeat.
    pub fn are_listened(&self) -> bool {
        Arc::strong_count(&self.open) > 1
    }

    pub fn send(&self, event: &Value) {
        let text = event.to_string();
        let mut listeners = self.listeners.lock().unwrap();
        listeners.retain(|listener| listener.send(text.clone()).is_ok());
    }

    /// Something has changed and the pages must read it again.
    pub fn changed(&self, what: &str) {
        self.send(&json!({ "type": "changed", "what": what }));
    }
}

/// One operation of the record.
pub struct Task {
    /// It has none if there was no room to write it.
    id: Option<i64>,
    store: Arc<Store>,
    events: Arc<Events>,
    /// What never appears in the record.
    hidden: Mutex<Vec<String>>,
}

impl Task {
    /// `subject` is the name of what it acts on. With the disk full nothing can be written, but deleting
    /// something is what makes room.
    pub fn start(store: &Arc<Store>, events: &Arc<Events>, kind: &str, subject: &str) -> Self {
        let write = || -> Result<i64> {
            let connection = store.lock();
            connection.execute(
                "INSERT INTO activity (kind, subject, state, log, started_at)
                 VALUES (?, ?, 'running', '', ?)",
                (kind, subject, now()),
            )?;
            let id = connection.last_insert_rowid();
            // Those that are left over now go with the next one.
            let old = "DELETE FROM activity WHERE id <= ?";
            let _ = connection.execute(old, [id - KEPT as i64]);
            Ok(id)
        };
        let id = write().ok();
        events.changed("activity");
        Task {
            id,
            store: store.clone(),
            events: events.clone(),
            hidden: Mutex::default(),
        }
    }

    /// From here on, a text does not appear in the record nor in what fails.
    pub fn hide(&self, text: &str) {
        let mut hidden = self.hidden.lock().unwrap();
        if !hidden.iter().any(|known| known == text) {
            hidden.push(text.to_string());
            // One that has another inside goes first.
            hidden.sort_by_key(|text| std::cmp::Reverse(text.len()));
        }
    }

    pub fn cover(&self, text: &str) -> String {
        let hidden = self.hidden.lock().unwrap();
        let covered = hidden.iter();
        covered.fold(text.to_string(), |text, own| text.replace(own, "•••"))
    }

    /// Adds a line of technical detail.
    pub fn log(&self, line: &str) {
        self.log_all(&[line]);
    }

    /// Adds several lines at once. The whole record is written again each time, so thousands of
    /// lines one by one would take minutes.
    pub fn log_all(&self, lines: &[impl AsRef<str>]) {
        let cut = |line: &str| -> String {
            // Before cutting it, or part of what is hidden could be left at the end.
            self.cover(line).chars().take(LINE_LIMIT).collect()
        };
        let lines: Vec<_> = lines.iter().map(|line| cut(line.as_ref())).collect();
        // Losing a line of the record is no reason to stop the operation.
        let _ = self.store.lock().execute(
            "UPDATE activity SET log = log || ? || char(10) WHERE id = ?",
            (lines.join("\n"), self.id),
        );
        for line in lines {
            self.events
                .send(&json!({ "type": "log", "id": self.id, "line": line }));
        }
    }

    pub fn progress(&self, done: usize, total: usize) {
        self.events
            .send(&json!({ "type": "progress", "id": self.id, "done": done, "total": total }));
    }

    pub fn finish(self, result: &Result<()>) {
        let problem = result.as_ref().err();
        // It was only a question, and nothing has been done.
        if problem.is_some_and(|error| error.code == Code::CostNotAccepted) {
            let asked = "DELETE FROM activity WHERE id = ?";
            let _ = self.store.lock().execute(asked, [self.id]);
            self.events.changed("activity");
            return;
        }
        if let Some(error) = problem
            && !error.detail.is_empty()
        {
            self.log(&error.detail);
        }
        let state = if problem.is_some() { "failed" } else { "done" };
        let _ = self.store.lock().execute(
            "UPDATE activity SET state = ?, problem = ?, finished_at = ? WHERE id = ?",
            (
                state,
                problem.map(|error| error.code.name()),
                now(),
                self.id,
            ),
        );
        self.events.changed("activity");
    }
}

/// Writes down something that has already happened.
pub fn note(store: &Store, kind: &str, detail: &dyn std::fmt::Display) -> Result<()> {
    store.lock().execute(
        "INSERT INTO activity (kind, subject, state, log, started_at, finished_at)
         VALUES (?1, '', 'done', ?2, ?3, ?3)",
        (kind, format!("{detail}\n"), now()),
    )?;
    Ok(())
}

pub fn list(store: &Store) -> Result<Vec<Value>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT id, kind, subject, state, problem, log, started_at, finished_at
         FROM activity ORDER BY id DESC",
    )?;
    let read = |row: &Row| {
        Ok(json!({
            "id": row.get::<_, i64>(0)?,
            "kind": row.get::<_, String>(1)?,
            "subject": row.get::<_, String>(2)?,
            "state": row.get::<_, String>(3)?,
            "problem": row.get::<_, Option<String>>(4)?,
            "log": row.get::<_, String>(5)?,
            "started": row.get::<_, i64>(6)?,
            "finished": row.get::<_, Option<i64>>(7)?,
        }))
    };
    let items = query
        .query_map([], read)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(items)
}

/// Marks what was running when the application stopped. Nothing can be running when it starts.
pub fn recover(store: &Store) -> Result<()> {
    store.lock().execute(
        "UPDATE activity SET state = 'failed', problem = ?, finished_at = ? WHERE state = 'running'",
        (Code::Interrupted.name(), now()),
    )?;
    Ok(())
}
