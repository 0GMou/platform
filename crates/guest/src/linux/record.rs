//! The programs that people start in their sessions, also with sudo, as the kernel tells them.
//!
//! What the system or the application starts is not there, because it belongs to no session. If the kernel
//! has not told something, the record says so, because then nobody knows what was not used.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use guest::gap;
use serde_json::Value;

use super::netlink::{Kernel, LOST, Message};
use super::{audit, boot, complain, random};
use crate::Result;
use crate::journal::Journal;

const PATIENCE: Duration = Duration::from_secs(10);
/// The kernel can be without telling the programs for this long in all, because whoever administers the
/// machine has changed its rules. Nobody has the time to use anything.
const MOMENT: Duration = Duration::from_secs(1);
/// Programs that are starting at once. One whose messages have been lost would stay for ever.
const STARTING: usize = 1000;
/// This same program, with an argument that does nothing.
const OWN: &str = "/proc/self/exe";
pub const PROBE: &str = "probe";

#[derive(Default)]
struct State {
    journal: Option<Journal>,
    /// How long the kernel has been without telling the programs.
    missing: Duration,
    /// The probes that have been heard.
    probes: BTreeSet<String>,
    is_listening: bool,
}

pub struct Record {
    path: PathBuf,
    state: Mutex<State>,
    heard: Condvar,
}

/// The arguments of the programs that are starting, by the numbers of their events.
type Starting = BTreeMap<u64, Vec<String>>;

impl State {
    fn write(&mut self, write: impl FnOnce(&mut Journal) -> io::Result<()>) {
        if let Some(Err(error)) = self.journal.as_mut().map(write) {
            // It goes on being in the memory.
            complain(&error);
        }
    }

    fn lose(&mut self) {
        self.write(|journal| journal.lose(gap::AUDIT));
    }
}

impl Record {
    pub fn new(folder: &Path) -> Arc<Self> {
        let path = folder.join("procedure");
        let journal = boot().and_then(|boot| Journal::open(&path, &boot));
        let journal = journal.unwrap_or_else(|error| {
            // Whoever asks for the record will know. Everything else still works.
            complain(&error);
            None
        });
        let is_on = journal.is_some();
        let record = Arc::new(Record {
            path,
            state: Mutex::new(State {
                journal,
                ..State::default()
            }),
            heard: Condvar::new(),
        });
        if is_on {
            let listened = record.listen();
            let mut state = record.lock();
            if let Err(error) = listened {
                complain(&error);
                state.lose();
            }
            state.write(Journal::save);
        }
        record
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    /// Begins a new record of some programs. One that cannot be whole begins by saying it.
    pub fn start(self: &Arc<Self>, programs: &Value) -> Result<()> {
        let boot = boot()?;
        // What had already happened is not of this one.
        let is_heard = self.is_heard();
        let mut state = self.lock();
        state.missing = Duration::ZERO;
        state.journal = Some(Journal::new(&self.path, programs, &boot));
        state.write(Journal::save);
        if !is_heard {
            state.lose();
        }
        Ok(())
    }

    pub fn stop(&self) -> io::Result<()> {
        if self.lock().journal.take().is_some()
            && let Err(error) = audit::leave()
        {
            complain(&error);
        }
        match fs::remove_file(&self.path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// What has been done with some programs, and why there may be more, if there may be.
    pub fn read(self: &Arc<Self>, programs: &Value) -> Result<Value> {
        let is_heard = self.is_heard();
        let mut state = self.lock();
        if !is_heard {
            state.lose();
        }
        // What did not fit in the disk may fit now.
        state.write(Journal::save);
        let journal = state.journal.as_ref().ok_or("there is no record")?;
        Ok(journal.answer(programs))
    }

    fn listen(self: &Arc<Self>) -> io::Result<()> {
        let mut state = self.lock();
        if !state.is_listening {
            let kernel = audit::listen()?;
            let record = self.clone();
            thread::spawn(move || record.follow(&kernel));
            state.is_listening = true;
        }
        drop(state);
        audit::insist().map(drop)
    }

    /// Whether the kernel tells what is used. Everything that has already happened is written then.
    fn is_heard(self: &Arc<Self>) -> bool {
        let heard = self.listen().and_then(|()| self.probe());
        heard.unwrap_or_else(|error| {
            complain(&error);
            false
        })
    }

    /// Starts a program as someone in a session would, and waits until the kernel tells it.
    fn probe(&self) -> io::Result<bool> {
        let mark = random()?;
        let mut command = Command::new(OWN);
        command.args([PROBE, &mark]).stdin(Stdio::null());
        // SAFETY: it only calls the system, and uses what was already there before dividing the process.
        unsafe {
            command.pre_exec(|| {
                // If it cannot be, it will not be heard.
                let session = libc::open(c"/proc/self/loginuid".as_ptr(), libc::O_WRONLY);
                libc::write(session, c"0".as_ptr().cast(), 1);
                libc::close(session);
                Ok(())
            });
        }
        command.status()?;
        let is_missing = |state: &mut State| !state.probes.remove(&mark);
        let waited = self
            .heard
            .wait_timeout_while(self.lock(), PATIENCE, is_missing);
        let (_state, waited) = waited.unwrap_or_else(|broken| broken.into_inner());
        Ok(!waited.timed_out())
    }

    fn follow(&self, kernel: &Kernel) {
        let mut starting = Starting::new();
        loop {
            match kernel.receive(None) {
                Ok(Some(message)) => self.hear(&message, &mut starting),
                Ok(None) => {}
                Err(error) => {
                    complain(&error);
                    let mut state = self.lock();
                    state.is_listening = false;
                    state.lose();
                    return;
                }
            }
        }
    }

    fn hear(&self, message: &Message, starting: &mut Starting) {
        if message.kind == LOST {
            self.lock().lose();
            return;
        }
        let content = String::from_utf8_lossy(&message.content);
        let content = content.trim_end_matches(['\0', '\n']);
        let Some((stamp, number, content)) = stamped(content) else {
            return;
        };
        match message.kind {
            audit::CHANGE => {
                if let Some(is_off) = audit::turns_off(content) {
                    self.put_back(stamp, is_off);
                }
            }
            // The first one of each event.
            audit::CALL if audit::is_start(fields(content)) => {
                starting.insert(number, Vec::new());
                if starting.len() > STARTING {
                    starting.pop_first();
                }
            }
            audit::ARGUMENTS => {
                if let Some(arguments) = starting.get_mut(&number) {
                    arguments.push(content.into());
                }
            }
            // This one goes after the arguments, and not all the systems say that an event has ended.
            audit::FILE if content.starts_with("item=0 ") => {
                let found = fields(content).find(|(name, _)| *name == "name");
                let path = found.map(|(_, value)| plain(value)).unwrap_or_default();
                if let Some(arguments) = starting.remove(&number) {
                    self.write(&path, &words(&arguments));
                }
            }
            _ => {}
        }
    }

    /// The rules have changed, and they may no longer be right. Once the record is not whole, they are only
    /// put back when someone asks for it.
    fn put_back(&self, since: Duration, was_off: bool) {
        {
            let state = self.lock();
            if state.journal.is_none() || state.missing > MOMENT {
                return;
            }
        }
        let was_right = audit::insist();
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let mut state = self.lock();
        match was_right {
            Ok(true) if !was_off => return,
            Ok(_) => state.missing += now.unwrap_or_default().saturating_sub(since),
            Err(error) => {
                complain(&error);
                state.missing = Duration::MAX;
            }
        }
        if state.missing > MOMENT {
            state.lose();
        }
    }

    fn write(&self, path: &str, words: &[String]) {
        let mut state = self.lock();
        if let [_, order, mark] = words
            && (path, order.as_str()) == (OWN, PROBE)
        {
            state.probes.insert(mark.clone());
            self.heard.notify_all();
            return;
        }
        let (program, arguments) = use_of(path, words);
        state.write(|journal| journal.add(&program, &arguments));
    }
}

/// When something happened, the number of its event and what is said of it:
/// `audit(1700000000.123:45): type=...`.
fn stamped(content: &str) -> Option<(Duration, u64, &str)> {
    let (stamp, content) = content.strip_prefix("audit(")?.split_once("): ")?;
    let (time, number) = stamp.split_once(':')?;
    let (seconds, thousandths) = time.split_once('.')?;
    let time = Duration::from_secs(seconds.parse().ok()?)
        + Duration::from_millis(thousandths.parse().ok()?);
    Some((time, number.parse().ok()?, content))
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

/// The name of a program, and its arguments.
fn use_of(path: &str, words: &[String]) -> (String, String) {
    let base = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    let program = base(path);
    let (first, rest) = words
        .split_first()
        .map_or(("", words), |(first, rest)| (first, rest));
    // A script appears after the interpreter that reads it.
    let own = rest.iter().position(|word| word == path);
    let own = own.filter(|_| base(first) != program);
    let rest = own.map_or(rest, |place| &rest[place + 1..]);
    (program, rest.join(" "))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_program_is_known_by_what_the_kernel_says() {
        let said =
            "audit(1700000000.123:45): argc=4 a0=\"grep\" a1=\"-r\" a2=C3B1 a3[0]=6120 a3[1]=62";
        let (time, number, content) = stamped(said).unwrap();
        assert_eq!((time.as_millis(), number), (1_700_000_000_123, 45));
        let words = words(&[content.into()]);
        assert_eq!(words, ["grep", "-r", "\u{f1}", "a b"]);
        let used = use_of("/usr/bin/grep", &words);
        assert_eq!(used, ("grep".into(), "-r \u{f1} a b".into()));
        // A script, which is what the interpreter reads.
        let words = ["/bin/sh", "/usr/bin/tool", "now"].map(String::from);
        let used = use_of("/usr/bin/tool", &words);
        assert_eq!(used, ("tool".into(), "now".into()));
        let name = fields("item=0 name=\"/usr/bin/a b\" inode=5").nth(1);
        assert_eq!(
            name.map(|(_, value)| plain(value)).as_deref(),
            Some("/usr/bin/a b")
        );
    }

    #[test]
    fn only_what_someone_starts_in_a_session_is_used() {
        let path = std::env::temp_dir().join(format!("heard-{}", std::process::id()));
        let asked = json!(["ls"]);
        let state = State {
            journal: Some(Journal::new(&path, &asked, "a")),
            ..State::default()
        };
        let record = Record {
            path: path.clone(),
            state: Mutex::new(state),
            heard: Condvar::new(),
        };
        let mut starting = Starting::new();
        let mut uses = |number: u64, call: i64, said: &str| {
            let parts = [
                (audit::CALL, format!("arch=c000003e syscall={call} {said}")),
                (audit::ARGUMENTS, "argc=2 a0=\"ls\" a1=\"-l\"".into()),
                (audit::FILE, "item=0 name=\"/usr/bin/ls\"".into()),
            ];
            for (kind, content) in parts {
                let content = format!("audit(1700000000.123:{number}): {content}").into();
                record.hear(&Message { kind, content }, &mut starting);
            }
            let answer = record.lock().journal.as_ref().unwrap().answer(&asked);
            answer["used"].as_array().unwrap().len()
        };
        // The rules of the learner can also ask for what the system starts, and for what fails.
        let start = libc::SYS_execve;
        assert_eq!(
            uses(1, start, "success=yes exit=0 auid=4294967295 uid=0"),
            0
        );
        assert_eq!(uses(2, start, "success=no exit=-13 auid=1000 uid=1000"), 0);
        assert_eq!(
            uses(3, libc::SYS_openat, "success=yes exit=3 auid=1000 uid=1000"),
            0
        );
        assert_eq!(uses(4, start, "success=yes exit=0 auid=1000 uid=0"), 1);
        assert!(starting.is_empty());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn what_whoever_administers_the_machine_has_is_left_if_it_is_enough() {
        let state = |is_on: u32, waiting: u32| {
            let numbers = [0, is_on, 1, 0, 0, waiting, 0, 0, 0, 15000];
            audit::is_enough(numbers.map(u32::to_ne_bytes).as_flattened())
        };
        assert!(state(1, 8192) && state(1, 16384) && state(2, 8192));
        // Without a limit.
        assert!(state(1, 0));
        assert!(!state(0, 8192) && !state(1, 64));
    }

    #[test]
    fn the_changes_that_turn_it_off_are_known() {
        let said = |content: &str| audit::turns_off(content);
        assert_eq!(
            said("auid=0 ses=1 op=remove_rule key=(null) list=4 res=1"),
            Some(false)
        );
        assert_eq!(
            said("op=set audit_enabled=0 old=1 auid=0 ses=1 res=1"),
            Some(true)
        );
        assert_eq!(
            said("op=set audit_enabled=1 old=1 auid=0 ses=1 res=1"),
            None
        );
        assert_eq!(said("op=add_rule audit_enabled=2 res=0"), None);
    }
}
