//! What the kernel is asked to tell: the programs that people start in their sessions.
//!
//! The rules are of the whole machine, and whoever administers it can change them, as `auditd` does each
//! time that it starts.

use std::fs;
use std::io::{self, ErrorKind};
use std::sync::{Mutex, PoisonError};

use super::netlink::{Kernel, Message, number};
use super::written::Written;

// The orders and the messages of the audit of the kernel, from linux/audit.h.
const GET: u16 = 1000;
const SET: u16 = 1001;
const ADD_RULE: u16 = 1011;
const DELETE_RULE: u16 = 1012;
const LIST_RULES: u16 = 1013;
/// A session begins, and what opens it says that it is ready.
pub const SESSION: u16 = 1006;
pub const OPENING: u16 = 1105;
pub const CHANGE: u16 = 1305;
pub const CALL: u16 = 1300;
pub const ARGUMENTS: u16 = 1309;
pub const FILE: u16 = 1302;
const EVERYONE: u32 = 1;
/// The lists of rules: when a process is made, at the end of each call, and what is not told.
const TASK: u32 = 1;
const EXIT: u32 = 4;
const EXCLUDE: u32 = 5;
/// A rule that goes before the others of its list.
const FIRST: u32 = 0x10;
const NEVER: u32 = 0;
const ALWAYS: u32 = 2;
/// Messages that can wait to be told, which without a limit is written as zero, and those of a kernel in
/// which nobody has chosen it.
const WAITING: u32 = 8192;
const UNCHOSEN: u32 = 64;
/// Two at once would leave the same rule twice.
static INSISTING: Mutex<()> = Mutex::new(());
/// Those that start a program.
const CALLS: [i64; 2] = [libc::SYS_execve, libc::SYS_execveat];

/// It gives the next message, or nothing if it has only been interrupted.
pub type Told = Box<dyn FnMut() -> io::Result<Option<Message>> + Send>;

/// Everything that the kernel tells from now on.
pub fn listen() -> io::Result<Told> {
    if !tells_everyone(&fs::read_to_string("/proc/sys/kernel/osrelease")?) {
        let mut written = Written::open()?;
        return Ok(Box::new(move || written.receive().map(Some)));
    }
    let kernel = open()?;
    kernel.widen(16 * 1024 * 1024)?;
    kernel.join(EVERYONE)?;
    Ok(Box::new(move || kernel.receive(None)))
}

/// The kernels before 3.16, as that of CentOS 7, tell it only to the program of the system that writes it.
/// They let others ask for it too, but never say anything to them.
fn tells_everyone(release: &str) -> bool {
    let mut numbers = release.split(|one: char| !one.is_ascii_digit());
    let mut number = || numbers.next().and_then(|one| one.parse().ok()).unwrap_or(0);
    (number(), number()) >= (3, 16)
}

fn open() -> io::Result<Kernel> {
    Kernel::open(libc::NETLINK_AUDIT)
}

/// Turns it on, and leaves room for many messages at once without making the programs wait. Whoever
/// administers the machine may want less later, and then what is lost is known.
pub fn prepare(is_new: bool) -> io::Result<()> {
    let state = open()?.look(GET)?;
    if lacks_room(&state, is_new) {
        change(0x30, 0)?;
    }
    Ok(())
}

/// Only what is chosen by its bits: 1, whether it is on; 0x10, how many can wait; 0x20, for how long they
/// make a program wait.
fn change(what: u32, is_on: u32) -> io::Result<()> {
    match open()?.ask(SET, &whole(&[what, is_on, 0, 0, 0, WAITING, 0, 0, 0, 0])) {
        // It is locked until the machine starts again, so it is on.
        Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(()),
        done => done,
    }
}

/// How many messages have been lost since the machine started, because there were too many at once.
pub fn lost() -> io::Result<u32> {
    Ok(number(&open()?.look(GET)?, 24) as u32)
}

/// Makes the kernel tell the programs, and returns whether its rules were already right.
pub fn insist() -> io::Result<bool> {
    let _only = INSISTING.lock().unwrap_or_else(PoisonError::into_inner);
    // What is already enough is left as whoever administers the machine wants it.
    if number(&open()?.look(GET)?, 4) == 0 {
        change(1, 1)?;
    }
    let rules = open()?.list(LIST_RULES)?;
    let of = |list: u32| {
        let rules = rules.iter().map(Vec::as_slice);
        rules.filter(move |rule| number(rule, 0) == list as i32)
    };
    // It could be what the machine is asked for, so it is not taken away.
    if of(EXCLUDE).any(leaves_out) {
        return Err(io::Error::other("a rule leaves out what it tells"));
    }
    // Fedora, among others, comes with one that leaves out every process from its beginning.
    let blind: Vec<_> = of(TASK)
        .filter(|rule| number(rule, 4) == NEVER as i32)
        .collect();
    for rule in &blind {
        open()?.ask(DELETE_RULE, rule)?;
    }
    // The first one that a program fits in decides, so another one before could leave it out.
    let own = rule(EXIT);
    let is_first = of(EXIT).next().is_some_and(|rule| rule.starts_with(&own));
    if !is_first {
        if of(EXIT).any(|rule| rule.starts_with(&own)) {
            open()?.ask(DELETE_RULE, &own)?;
        }
        open()?.ask(ADD_RULE, &rule(EXIT | FIRST))?;
    }
    Ok(is_first && blind.is_empty())
}

/// Nobody needs to know the programs anymore.
pub fn leave() -> io::Result<()> {
    open()?.ask(DELETE_RULE, &rule(EXIT))
}

/// Whether many programs at once would not fit. Once it has begun, only what nobody has chosen is changed.
pub fn lacks_room(state: &[u8], is_new: bool) -> bool {
    let waiting = number(state, 20) as u32;
    match is_new {
        true => (1..WAITING).contains(&waiting),
        false => waiting == UNCHOSEN,
    }
}

/// Whether a rule of those that say what is not told can hide the use of a program. One that only names
/// other kinds of messages cannot.
pub fn leaves_out(rule: &[u8]) -> bool {
    const KIND: i32 = 12;
    const EQUAL: i32 = 0x4000_0000;
    const NEEDED: [u16; 4] = [CALL, ARGUMENTS, FILE, CHANGE];
    let at = |list: usize, place: usize| number(rule, 268 + list * 256 + place * 4);
    let is_other = |place: usize| {
        let is_needed = NEEDED.iter().any(|kind| i32::from(*kind) == at(1, place));
        at(0, place) == KIND && at(2, place) == EQUAL && !is_needed
    };
    !(0..number(rule, 8) as usize).any(is_other)
}

/// Whether what is told of a call is that someone has started a program in a session. The rules of whoever
/// administers the machine can also ask for those of the system, and for those that have failed.
pub fn is_start<'a>(mut fields: impl Iterator<Item = (&'a str, &'a str)>) -> bool {
    let nobody = u32::MAX.to_string();
    let is_right = |(name, value): (&str, &str)| match name {
        "syscall" => CALLS.iter().any(|call| call.to_string() == value),
        "success" => value == "yes",
        "auid" => value != nobody,
        _ => true,
    };
    fields.all(is_right)
}

/// Whether what is told of a change is that nothing more will be told, or nothing if it is another kind of
/// change or one that was not allowed.
pub fn turns_off(content: &str) -> Option<bool> {
    let is_off = content.contains("audit_enabled=0");
    let is_done = !content.contains("res=0");
    (is_done && (is_off || content.contains("list="))).then_some(is_off)
}

fn whole(numbers: &[u32]) -> Vec<u8> {
    let bytes = numbers.iter().flat_map(|number| number.to_ne_bytes());
    bytes.collect()
}

/// Always, at the end of the call: only inside a session, and only if it has worked.
fn rule(list: u32) -> Vec<u8> {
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
    whole(&[&[list, ALWAYS, 2], parts.as_flattened(), &[0]].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kernel_that_only_tells_one_program_is_known() {
        for release in ["3.10.0-1160.80.1.el7.x86_64\n", "3.2.0-4-amd64", "2.6.32"] {
            assert!(!tells_everyone(release), "{release}");
        }
        for release in [
            "3.16.0-4-amd64",
            "4.18.0-553.el8_10.x86_64",
            "10.0",
            "6.12.57+deb13",
        ] {
            assert!(tells_everyone(release), "{release}");
        }
    }
}
