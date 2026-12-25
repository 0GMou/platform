//! Installs a system from the disc of the learner with what the certification answers to its installer.
//! It happens once, in a machine that has no network, and its disk becomes the image of every lab.
//!
//! What the certification writes is not trusted: it can do anything in that machine, as its scripts can
//! in those of a lab, but it reaches nothing else.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::lab::Lab;
use super::provider::{Installer, Power, Provider, Stream};
use super::{Work, computer, iso};
use crate::error::{Code, Error, Result};
use crate::paths::write_private;

const MEMORY_MIB: u64 = 3072;
const PROCESSORS: u64 = 4;
/// Name of the disc in which the installers of the Red Hat family look for their answers without anyone
/// telling them.
const LABEL: &str = "OEMDRV";
const ANSWERS: &str = "ks.cfg";
/// What follows the answers of the certification. The last one that is said wins.
const OWN_ANSWERS: &str = include_str!("../../guest/install.ks");
/// How the installation says how it goes, each one alone in its line.
const BEGUN: &str = "installation: begun";
const DONE: &str = "installation: done";
const FAILED: &str = "installation: failed";
/// Longest time until the installer reads the answers. Before that, it can check its whole disc.
const LIMIT_TO_BEGIN: Duration = Duration::from_secs(20 * 60);
const LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
/// Longest time saying nothing new once it has begun. Now and then one stops halfway forever.
const LIMIT_OF_SILENCE: Duration = Duration::from_secs(20 * 60);
const PATIENCE_TO_LISTEN: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_secs(1);
/// What is kept of what the machine says, which could have no end.
const LONGEST_LINE: u64 = 1000;
const MOST_LINES: usize = 2000;
const LAST_LINES: usize = 5;

/// Name of the machine in which a lab installs its systems. No machine of a certification can have it.
pub fn name(lab: &Lab) -> String {
    format!("{}_installer", lab.prefix())
}

fn answers(certification: &str) -> String {
    format!("{}\n{OWN_ANSWERS}", certification.replace("\r\n", "\n"))
}

/// Installs a system and turns its disk into a base. If something fails, whoever deletes the lab also
/// deletes the machine.
pub fn install(
    provider: &dyn Provider,
    source: &Value,
    target: &Path,
    lab: &Lab,
    work: &Work,
) -> Result<PathBuf> {
    work.stage("install");
    let name = name(lab);
    let folder = lab.folder(&work.app.paths);
    let seed = folder.join(format!("{name}.iso"));
    let installation = &source["installation"];
    let written = answers(installation["answers"].as_str().unwrap_or_default());
    write_private(&seed, &iso::build(LABEL, &[(ANSWERS, written.as_bytes())]))?;
    let machine = Installer {
        name: &name,
        folder: &folder,
        disc: Path::new(source["path"].as_str().unwrap_or_default()),
        seed: &seed,
        memory_mib: MEMORY_MIB,
        processors: provider.capacity(&folder)?.processors.min(PROCESSORS),
        disk_gib: installation["disk-gib"].as_u64().unwrap_or_default(),
    };
    let disk = provider.create_installer(&machine)?;
    work.app
        .start_alone(provider, &name, machine.memory_mib, work)?;
    follow(provider, &name, &folder, work)?;

    work.stage("import");
    let base = provider.import(&disk, target, &mut |done, total| {
        work.progress(done, total);
        work.check()
    })?;
    provider.remove_machine(&name, &folder)?;
    for file in [&disk, &seed] {
        if file.exists() {
            fs::remove_file(file)?;
        }
    }
    Ok(base)
}

/// Waits until the machine turns itself off, and fails if it has not said that everything went well.
fn follow(provider: &dyn Provider, name: &str, folder: &Path, work: &Work) -> Result<()> {
    let start = Instant::now();
    let port = loop {
        match provider.console(name, LIMIT) {
            Ok(port) => break port,
            Err(error) if start.elapsed() > PATIENCE_TO_LISTEN => return Err(error),
            Err(_) => thread::sleep(Duration::from_millis(200)),
        }
    };
    let lines = read_lines(port);
    let mut state = State::default();
    let mut looked = Instant::now();
    // It repeats which package it is with.
    let mut said = (Instant::now(), String::new());
    loop {
        work.check()?;
        match lines.recv_timeout(PAUSE) {
            Ok(line) => {
                state.hear(&line, work);
                if line != said.1 {
                    said = (Instant::now(), line);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // It is being turned off.
            Err(RecvTimeoutError::Disconnected) => thread::sleep(PAUSE / 4),
        }
        if looked.elapsed() < PAUSE {
            continue;
        }
        looked = Instant::now();
        computer::check_disk(folder)?;
        let found = provider.list(name)?.machines;
        let found = found.iter().find(|machine| machine.name == name);
        if found.is_none_or(|machine| machine.power == Power::Off) {
            break;
        }
        if !state.has_begun && start.elapsed() > LIMIT_TO_BEGIN {
            return Err(Error::new(Code::IgnoredAnswers, "it has not begun"));
        }
        if state.has_begun && said.0.elapsed() > LIMIT_OF_SILENCE {
            let detail = format!(
                "nothing new in {} min\n{}",
                LIMIT_OF_SILENCE.as_secs() / 60,
                said.1
            );
            return Err(Error::new(Code::FailedInstallation, detail));
        }
        if start.elapsed() > LIMIT {
            let detail = format!("more than {} min", LIMIT.as_secs() / 60);
            return Err(Error::new(Code::FailedInstallation, detail));
        }
    }
    // What it said just before.
    while let Ok(line) = lines.recv_timeout(PAUSE) {
        state.hear(&line, work);
    }
    let last = Vec::from(state.last).join("\n");
    match (state.has_begun, state.is_done) {
        (_, true) => Ok(()),
        (true, false) => Err(Error::new(Code::FailedInstallation, last)),
        (false, false) => Err(Error::new(Code::IgnoredAnswers, last)),
    }
}

#[derive(Default)]
struct State {
    has_begun: bool,
    is_done: bool,
    lines: usize,
    /// What it said last, which usually is why it failed.
    last: VecDeque<String>,
}

impl State {
    fn hear(&mut self, line: &str, work: &Work) {
        match line {
            BEGUN => self.has_begun = true,
            DONE => self.is_done = true,
            FAILED => self.is_done = false,
            _ => {
                if let Some((done, total)) = packages(line) {
                    return work.progress(done, total);
                }
                if self.last.len() == LAST_LINES {
                    self.last.pop_front();
                }
                self.last.push_back(line.to_string());
            }
        }
        self.lines += 1;
        if self.lines <= MOST_LINES {
            work.log(line);
        }
    }
}

/// How many packages are installed, when the installer says it. It counts its own tasks in the same way.
fn packages(line: &str) -> Option<(u64, u64)> {
    let (_, rest) = line.split_once("Installing ")?;
    let (_, rest) = rest.rsplit_once('(')?;
    let (done, total) = rest.strip_suffix(')')?.split_once('/')?;
    Some((done.parse().ok()?, total.parse().ok()?))
}

/// The lines that a machine writes, without anything that is not text.
fn read_lines(port: Box<dyn Stream>) -> Receiver<String> {
    let (sender, lines) = sync_channel(1024);
    thread::spawn(move || {
        let mut port = BufReader::new(port);
        let mut line = Vec::new();
        while port
            .by_ref()
            .take(LONGEST_LINE)
            .read_until(b'\n', &mut line)
            .is_ok_and(|read| read > 0)
        {
            let text = plain(&String::from_utf8_lossy(&line));
            if !text.is_empty() && sender.send(text).is_err() {
                return;
            }
            line.clear();
        }
    });
    lines
}

/// A line without the orders for a screen: an escape and a bracket, up to a letter.
fn plain(line: &str) -> String {
    let mut parts = line.split("\u{1b}[");
    let first = parts.next().unwrap_or_default();
    let rest = parts.map(|part| {
        let end = part.find(|c: char| c.is_ascii_alphabetic());
        end.map_or("", |end| &part[end + 1..])
    });
    let text: String = [first].into_iter().chain(rest).collect();
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    text.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_machine_says_is_read_without_trusting_it() {
        let said = [
            b"\x1b[2J\r\n\x1b[01;31m installation: begun\x1b[0m\r\nInstalling one (3/12)\n\xff\xfe\n".to_vec(),
            vec![b'x'; 2500],
        ]
        .concat();
        let lines: Vec<_> = read_lines(Box::new(std::io::Cursor::new(said)))
            .iter()
            .collect();
        assert_eq!(lines[0], BEGUN);
        assert_eq!(packages(&lines[1]), Some((3, 12)));
        assert_eq!(packages("Task started: Installation queue (1/43)"), None);
        assert_eq!(packages("Installing one (more)"), None);
        assert_eq!(lines.len(), 6);
    }

    #[test]
    fn the_answers_of_the_application_go_after_those_of_the_certification() {
        let whole = answers("reboot\r\n%packages\r\n%end");
        assert!(whole.starts_with("reboot\n%packages\n%end\n"));
        assert!(whole.contains("\npoweroff\n"));
        for mark in [BEGUN, DONE, FAILED] {
            assert!(whole.contains(mark), "{mark}");
        }
    }
}
