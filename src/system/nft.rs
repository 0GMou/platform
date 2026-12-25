//! Leaves this computer without internet. Only an administrator can, so it is `nft` who does it, after
//! the system asks the learner. The table has an owner: Linux deletes it when that process ends,
//! however that happens, and it ends when the application does.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::channel;
use std::{env, io, thread};

use super::Cut;
use crate::error::{Code, Error, Result};

/// Program that asks the learner and starts another one as administrator.
const ASK: &str = "pkexec";
/// What makes it wait for orders.
pub const OPTION: &str = "-i";

/// Blocks everything that goes out of this computer, comes in, or goes through it. Programs of this
/// computer can still talk to each other, and the address that the router gave stays.
const RULES: &str = "\
table inet mock-exam { flags owner; \
chain out { type filter hook output priority 300; policy drop; \
oifname \"lo\" accept; udp dport { 67, 547 } accept; reject; }; \
chain in { type filter hook input priority 300; policy drop; \
iifname \"lo\" accept; udp sport { 67, 547 } accept; }; \
chain through { type filter hook forward priority 300; policy drop; }; }
list table inet mock-exam
";

/// Internet is cut while this process lives.
struct Helper(Mutex<Child>);

impl Cut for Helper {
    fn is_on(&self) -> bool {
        let mut process = self.0.lock().unwrap_or_else(|broken| broken.into_inner());
        matches!(process.try_wait(), Ok(None))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let process = self.0.get_mut();
        let process = process.unwrap_or_else(|broken| broken.into_inner());
        // Without anyone who gives it orders, it ends.
        drop(process.stdin.take());
        let _ = process.wait();
    }
}

/// What is going to run as administrator is only looked for where only an administrator writes.
fn cutter() -> Option<PathBuf> {
    let folders = [
        "/usr/sbin",
        "/usr/bin",
        "/sbin",
        "/run/current-system/sw/bin",
    ];
    let mut found = folders.iter().map(|folder| Path::new(folder).join("nft"));
    found.find(|path| path.is_file())
}

fn asker() -> Option<PathBuf> {
    let folders = env::var_os("PATH").unwrap_or_default();
    let mut found = env::split_paths(&folders).map(|folder| folder.join(ASK));
    found.find(|path| path.is_file())
}

pub fn is_possible() -> bool {
    asker().is_some() && cutter().is_some()
}

/// Asks the learner, and returns once internet is cut.
pub fn ask() -> Result<Box<dyn Cut>> {
    let missing = |name: &'static str| move || Error::new(Code::NoCut, name);
    let mut command = Command::new(asker().ok_or_else(missing(ASK))?);
    command.arg(cutter().ok_or_else(missing("nft"))?);
    command.arg(OPTION);
    with(command)
}

/// The same with another way to start the program.
pub fn with(mut command: Command) -> Result<Box<dyn Cut>> {
    let refuse = |error: io::Error| Error::new(Code::NoCut, error);
    let mut process = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(refuse)?;
    let errors = process.stderr.take().expect("it is piped");
    let output = process.stdout.take().expect("it is piped");
    let stdin = process.stdin.as_mut().expect("it is piped");
    // If it has already ended, what it says explains it better.
    let _ = stdin.write_all(RULES.as_bytes());
    // It writes the table once it exists. Otherwise it says why, and goes on waiting.
    let (done, said) = channel();
    let refused = done.clone();
    thread::spawn(move || {
        let mut lines = BufReader::new(output).lines().map_while(io::Result::ok);
        if lines.any(|line| line.contains("mock-exam {")) {
            let _ = done.send(Ok(()));
        }
        // It would end if nobody read the rest.
        lines.for_each(drop);
    });
    thread::spawn(move || {
        // It can also complain about the terminal, which does not matter.
        let mut detail = String::new();
        for line in BufReader::new(errors).lines().map_while(io::Result::ok) {
            detail.push_str(&line);
            if line.contains("Error") {
                let _ = refused.send(Err(line));
            }
        }
        let _ = refused.send(Err(detail));
    });
    let helper = Helper(Mutex::new(process));
    match said.recv() {
        Ok(Ok(())) => Ok(Box::new(helper)),
        Ok(Err(detail)) => Err(Error::new(Code::NoCut, detail)),
        Err(error) => Err(Error::new(Code::NoCut, error)),
    }
}
