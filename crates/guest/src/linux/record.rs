//! The programs that people start in their sessions, also with sudo, as the kernel tells them.
//!
//! What the system or the application starts is not there, because it belongs to no session. The list is
//! in the disk of the machine, so it goes back with it and is deleted with it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::netlink::{Kernel, Message};
use super::{complain, random};
use crate::Result;

const LIMIT: usize = 100_000;
const PATIENCE: Duration = Duration::from_secs(10);
// The orders to the audit of the kernel and its messages, from linux/audit.h.
const SET: u16 = 1001;
const ADD_RULE: u16 = 1011;
const MARK: u16 = 1121;
const ARGUMENTS: u16 = 1309;
const FILE: u16 = 1302;
const END: u16 = 1320;
const EVERYONE: u32 = 1;
/// Those that start a program.
const CALLS: [i64; 2] = [libc::SYS_execve, libc::SYS_execveat];

#[derive(Default)]
struct State {
    marks: BTreeSet<String>,
    is_listening: bool,
    count: usize,
}

pub struct Record {
    path: PathBuf,
    state: Mutex<State>,
    seen: Condvar,
}

/// What is known of a program that is starting.
#[derive(Default)]
struct Event {
    path: String,
    arguments: Vec<String>,
}

impl Record {
    pub fn new(folder: &Path) -> Arc<Self> {
        let record = Arc::new(Record {
            path: folder.join("procedure"),
            state: Mutex::default(),
            seen: Condvar::new(),
        });
        if record.path.exists()
            && let Err(error) = record.listen()
        {
            // Whoever asks for the record will know. Everything else still works.
            complain(&error);
        }
        record
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    pub fn start(self: &Arc<Self>) -> io::Result<()> {
        self.listen()?;
        self.settle()?;
        let mut state = self.lock();
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true).mode(0o600);
        options.open(&self.path)?;
        state.count = 0;
        Ok(())
    }

    pub fn stop(&self) -> io::Result<()> {
        let _state = self.lock();
        match fs::remove_file(&self.path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// What has been done with some programs.
    pub fn read(&self, programs: &[Value]) -> Result<Vec<Value>> {
        self.settle()?;
        let _state = self.lock();
        let content = fs::read_to_string(&self.path)?;
        let used = content.lines().map(serde_json::from_str::<Value>);
        let used = used.collect::<std::result::Result<Vec<_>, _>>()?;
        let is_asked = |one: &Value| programs.contains(&one["program"]);
        Ok(used.into_iter().filter(is_asked).collect())
    }

    fn listen(self: &Arc<Self>) -> io::Result<()> {
        // Turned on, with room for many programs at once and without making them wait.
        tell(SET, &whole(&[0x31, 1, 0, 0, 0, 8192, 0, 0, 0, 0]))?;
        tell(ADD_RULE, &rule())?;
        let mut state = self.lock();
        if !state.is_listening {
            let kernel = Kernel::open(libc::NETLINK_AUDIT)?;
            kernel.widen(16 * 1024 * 1024)?;
            kernel.join(EVERYONE)?;
            let record = self.clone();
            thread::spawn(move || record.follow(&kernel));
            state.is_listening = true;
        }
        Ok(())
    }

    /// Waits until everything that has already happened is written.
    fn settle(&self) -> io::Result<()> {
        let mark = random()?;
        tell(MARK, format!("{mark}\0").as_bytes())?;
        let is_missing = |state: &mut State| !state.marks.remove(&mark);
        let waited = self
            .seen
            .wait_timeout_while(self.lock(), PATIENCE, is_missing);
        let (_state, waited) = waited.unwrap_or_else(|broken| broken.into_inner());
        match waited.timed_out() {
            true => Err(io::Error::new(
                ErrorKind::TimedOut,
                "the record does not advance",
            )),
            false => Ok(()),
        }
    }

    fn follow(&self, kernel: &Kernel) {
        let mut events = BTreeMap::new();
        loop {
            match kernel.receive(None) {
                Ok(Some(message)) => self.hear(&message, &mut events),
                Ok(None) => {}
                Err(error) => {
                    complain(&error);
                    self.lock().is_listening = false;
                    return;
                }
            }
        }
    }

    fn hear(&self, message: &Message, events: &mut BTreeMap<String, Event>) {
        let content = String::from_utf8_lossy(&message.content);
        let content = content.trim_end_matches(['\0', '\n']);
        if message.kind == MARK {
            if let Some(mark) = mark(content) {
                self.lock().marks.insert(mark.into());
                self.seen.notify_all();
            }
            return;
        }
        let Some((number, content)) = numbered(content) else {
            return;
        };
        match message.kind {
            ARGUMENTS => {
                let event = events.entry(number.into()).or_default();
                event.arguments.push(content.into());
            }
            FILE if content.starts_with("item=0 ") => {
                let found = fields(content).find(|(name, _)| *name == "name");
                let path = found.map(|(_, value)| plain(value)).unwrap_or_default();
                events.entry(number.into()).or_default().path = path;
            }
            END => {
                let event = events.remove(number).unwrap_or_default();
                if !event.path.is_empty()
                    && !event.arguments.is_empty()
                    && let Err(error) = self.write(&event)
                {
                    complain(&error);
                }
            }
            _ => {}
        }
    }

    fn write(&self, event: &Event) -> io::Result<()> {
        let used = use_of(&event.path, &words(&event.arguments));
        let mut state = self.lock();
        if state.count < LIMIT && self.path.exists() {
            state.count += 1;
            let mut file = OpenOptions::new().append(true).open(&self.path)?;
            file.write_all(format!("{used}\n").as_bytes())?;
        }
        Ok(())
    }
}

fn whole(numbers: &[u32]) -> Vec<u8> {
    numbers
        .iter()
        .flat_map(|number| number.to_ne_bytes())
        .collect()
}

/// Nothing happens if it was already done.
fn tell(kind: u16, content: &[u8]) -> io::Result<()> {
    match Kernel::open(libc::NETLINK_AUDIT)?.ask(kind, content) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(error),
        _ => Ok(()),
    }
}

/// Always, at the end of the call: only inside a session, and only if it has worked.
fn rule() -> Vec<u8> {
    const SESSION: u32 = 24;
    const SUCCESS: u32 = 104;
    const EQUAL: u32 = 0x4000_0000;
    let mut calls = [0_u32; 64];
    for call in CALLS {
        calls[call as usize / 32] |= 1 << (call % 32);
    }
    let two = |one, other| {
        let mut all = [0_u32; 64];
        all[..2].copy_from_slice(&[one, other]);
        all
    };
    let parts = [calls, two(SESSION, SUCCESS), two(1, 1), two(EQUAL, EQUAL)];
    whole(&[&[4, 2, 2], parts.as_flattened(), &[0]].concat())
}

/// The mark that this program wrote, among what the kernel says about it.
fn mark(content: &str) -> Option<&str> {
    let parts = content.split(|letter: char| !letter.is_ascii_hexdigit());
    parts.into_iter().find(|part| part.len() == 16)
}

/// The number of an event and what is said of it: `audit(1700000000.123:45): type=...`.
fn numbered(content: &str) -> Option<(&str, &str)> {
    let (stamp, content) = content.strip_prefix("audit(")?.split_once("): ")?;
    Some((stamp.split_once(':')?.1, content))
}

/// Each name with its value, as it is written.
fn fields(content: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut left = content;
    std::iter::from_fn(move || {
        let (name, rest) = left.trim_start().split_once('=')?;
        let is_quoted = rest.starts_with('"');
        let end = match is_quoted {
            true => rest[1..].find('"').map(|end| end + 2),
            false => rest.find(char::is_whitespace),
        };
        let (value, rest) = rest.split_at(end.unwrap_or(rest.len()));
        left = rest;
        // What has no value goes before the name.
        Some((name.rsplit(' ').next().unwrap_or(name), value))
    })
}

/// A value of the kernel: between quotes, or in hexadecimal if it has something strange.
fn plain(value: &str) -> String {
    if let Some(value) = value.strip_prefix('"') {
        return value.trim_end_matches('"').into();
    }
    let digit = |byte: u8| char::from(byte).to_digit(16).map(|digit| digit as u8);
    let bytes = value.as_bytes().chunks(2).map(|pair| match pair {
        [high, low] => Some(digit(*high)? << 4 | digit(*low)?),
        _ => None,
    });
    let bytes: Option<Vec<u8>> = bytes.collect();
    bytes.map_or_else(String::new, |bytes| String::from_utf8_lossy(&bytes).into())
}

/// The arguments of a program. A long one comes in several pieces: a1[0], a1[1]...
fn words(parts: &[String]) -> Vec<String> {
    let mut words = BTreeMap::<usize, String>::new();
    for (name, value) in parts.iter().flat_map(|part| fields(part)) {
        let place = name
            .strip_prefix('a')
            .map(|rest| rest.split('[').next().unwrap_or(rest));
        if let Some(Ok(place)) = place.map(str::parse) {
            words.entry(place).or_default().push_str(&plain(value));
        }
    }
    words.into_values().collect()
}

fn use_of(path: &str, words: &[String]) -> Value {
    let base = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    let program = base(path);
    let (first, rest) = words
        .split_first()
        .map_or(("", words), |(first, rest)| (first, rest));
    // A script appears after the interpreter that reads it.
    let own = rest.iter().position(|word| word == path);
    let own = own.filter(|_| base(first) != program);
    let rest = own.map_or(rest, |place| &rest[place + 1..]);
    json!({ "program": program, "arguments": rest.join(" ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_known_by_what_the_kernel_says() {
        let said =
            "audit(1700000000.123:45): argc=4 a0=\"grep\" a1=\"-r\" a2=C3B1 a3[0]=6120 a3[1]=62";
        let (number, content) = numbered(said).unwrap();
        assert_eq!(number, "45");
        let words = words(&[content.into()]);
        assert_eq!(words, ["grep", "-r", "\u{f1}", "a b"]);
        let used = use_of("/usr/bin/grep", &words);
        assert_eq!(
            used,
            json!({ "program": "grep", "arguments": "-r \u{f1} a b" })
        );
        // A script, which is what the interpreter reads.
        let words = ["/bin/sh", "/usr/bin/tool", "now"].map(String::from);
        let used = use_of("/usr/bin/tool", &words);
        assert_eq!(used, json!({ "program": "tool", "arguments": "now" }));
        let name = fields("item=0 name=\"/usr/bin/a b\" inode=5").nth(1);
        assert_eq!(
            name.map(|(_, value)| plain(value)).as_deref(),
            Some("/usr/bin/a b")
        );
    }

    #[test]
    fn a_mark_is_found_in_what_the_kernel_says() {
        let said = "audit(1700000000.123:45): pid=1 uid=0 msg='0123456789abcdef'";
        assert_eq!(mark(said), Some("0123456789abcdef"));
    }
}
