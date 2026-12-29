//! What the kernel is asked to tell: the programs that people start in their sessions.
//!
//! The rules are of the whole machine, and whoever administers it can change them, as `auditd` does each
//! time that it starts.

use std::io::{self, ErrorKind};
use std::sync::{Mutex, PoisonError};

use super::netlink::{Kernel, number};

// The orders and the messages of the audit of the kernel, from linux/audit.h.
const GET: u16 = 1000;
const SET: u16 = 1001;
const ADD_RULE: u16 = 1011;
const DELETE_RULE: u16 = 1012;
const LIST_RULES: u16 = 1013;
pub const CHANGE: u16 = 1305;
pub const CALL: u16 = 1300;
pub const ARGUMENTS: u16 = 1309;
pub const FILE: u16 = 1302;
const EVERYONE: u32 = 1;
/// The lists of rules: when a process is made, and at the end of each call.
const TASK: u32 = 1;
const EXIT: u32 = 4;
/// A rule that goes before the others of its list.
const FIRST: u32 = 0x10;
const NEVER: u32 = 0;
const ALWAYS: u32 = 2;
/// Programs that can wait to be told, which without a limit is written as zero.
const WAITING: u32 = 8192;
/// Two at once would leave the same rule twice.
static INSISTING: Mutex<()> = Mutex::new(());
/// Those that start a program.
const CALLS: [i64; 2] = [libc::SYS_execve, libc::SYS_execveat];

/// Everything that the kernel tells from now on.
pub fn listen() -> io::Result<Kernel> {
    let kernel = open()?;
    kernel.widen(16 * 1024 * 1024)?;
    kernel.join(EVERYONE)?;
    Ok(kernel)
}

fn open() -> io::Result<Kernel> {
    Kernel::open(libc::NETLINK_AUDIT)
}

/// Makes the kernel tell the programs, and returns whether its rules were already right.
pub fn insist() -> io::Result<bool> {
    let _only = INSISTING.lock().unwrap_or_else(PoisonError::into_inner);
    // What is already enough is left as whoever administers the machine wants it.
    if !is_enough(&open()?.look(GET)?) {
        // Turned on, with room for many programs at once and without making them wait.
        match open()?.ask(SET, &whole(&[0x31, 1, 0, 0, 0, WAITING, 0, 0, 0, 0])) {
            // It is locked until the machine starts again, so it is on.
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {}
            done => done?,
        }
    }
    let rules = open()?.list(LIST_RULES)?;
    let of = |list: u32| {
        let rules = rules.iter().map(Vec::as_slice);
        rules.filter(move |rule| number(rule, 0) == list as i32)
    };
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

/// Whether it is on, with room for many programs at once.
pub fn is_enough(state: &[u8]) -> bool {
    let [is_on, waiting] = [4, 20].map(|place| number(state, place) as u32);
    is_on != 0 && !(1..WAITING).contains(&waiting)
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
