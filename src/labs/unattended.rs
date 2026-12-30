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
use super::provider::{Installer, Key, Power, Provider};
use super::{Work, computer, windows};
use crate::error::{Code, Error, Result};
use crate::paths::{patiently, write_private};

const MEMORY_MIB: u64 = 3072;
const WINDOWS_MEMORY_MIB: u64 = 4096;
const PROCESSORS: u64 = 4;
/// Name of the disc in which the installers of the Red Hat family look for their answers without anyone
/// telling them.
const LABEL: &str = "OEMDRV";
const ANSWERS: &str = "ks.cfg";
/// What goes before the answers of the certification.
const WATCH: &str = include_str!("../../guest/watch.ks");
/// What follows them. The last one that is said wins, except in where the packages come from.
const OWN_ANSWERS: &str = include_str!("../../guest/install.ks");
/// Every way of saying it.
const ORIGINS: [&str; 9] = [
    "bootc",
    "cdrom",
    "harddrive",
    "hmc",
    "liveimg",
    "nfs",
    "ostreecontainer",
    "ostreesetup",
    "url",
];
/// How the installation says how it goes, each one alone in its line.
const BEGUN: &str = "installation: begun";
const DONE: &str = "installation: done";
const FAILED: &str = "installation: failed";
/// What begins the text that is left in the disk, because what is said at the end can be lost with the
/// machine, and Windows has no port at the beginning. It ends as the port does.
const LEFT: &[u8] = b"installation: said\r\n";
const LONGEST_LEFT: usize = 16 * 1024;
/// Longest time until the installer reads the answers. Windows says nothing until its files are in the disk.
/// The others need a minute, but when the computer is too busy a machine of Hyper-V does not start, and
/// begins again every two minutes until it can.
const LIMIT_TO_BEGIN: Duration = Duration::from_secs(45 * 60);
const LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
const TIME_FOR_KEYS: Duration = Duration::from_secs(12);
/// Any of those keys can come too late and open the menu of the disc, which waits there forever.
const TIME_FOR_MENU: Duration = Duration::from_secs(60);
const PAUSE_IN_MENU: Duration = Duration::from_secs(10);
/// Longest time saying nothing new once it has begun. Now and then one stops halfway forever. Windows says
/// nothing until it ends.
const LIMIT_OF_SILENCE: Duration = Duration::from_secs(20 * 60);
const PATIENCE_TO_LISTEN: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_secs(1);
/// The most that is counted between two looks. In Windows the clock goes on while the computer sleeps, and
/// the installation does not. It is not less, because on a busy computer a look can take long.
const LONGEST_TURN: Duration = Duration::from_secs(60);
/// What is kept of what the machine says, which could have no end.
const LONGEST_LINE: u64 = 1000;
const MOST_LINES: usize = 2000;
const LAST_LINES: usize = 5;

/// Name of the machine in which a lab installs its systems. No machine of a certification can have it,
/// because none begins with a dash.
pub fn name(lab: &Lab) -> String {
    format!("{}-installer", lab.prefix())
}

/// MiB of memory of the machine that installs a system.
pub fn memory_mib(installation: &Value) -> u64 {
    match is_windows(installation) {
        true => WINDOWS_MEMORY_MIB,
        false => MEMORY_MIB,
    }
}

fn is_windows(installation: &Value) -> bool {
    installation["editions"].is_array()
}

fn answers(certification: &str) -> String {
    let mut is_inside = false;
    let mut whole = String::from(WATCH);
    for line in certification.lines() {
        let first = line.split_whitespace().next().unwrap_or_default();
        // What is in a section belongs to its script, or is a package.
        match first {
            "%end" => is_inside = false,
            _ if first.starts_with('%') && !matches!(first, "%include" | "%ksappend") => {
                is_inside = true;
            }
            _ => {}
        }
        if is_inside || !ORIGINS.contains(&first) {
            whole.push_str(line);
            whole.push('\n');
        }
    }
    whole + OWN_ANSWERS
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
    let is_windows = is_windows(installation);
    let written = match is_windows {
        true => windows::installer(installation)?,
        false => {
            let own = installation["answers"].as_str().unwrap_or_default();
            vec![(ANSWERS, answers(own))]
        }
    };
    let files: Vec<_> = written
        .iter()
        .map(|(name, content)| (*name, content.as_bytes()))
        .collect();
    write_private(&seed, &iso::build(LABEL, &files))?;
    let machine = Installer {
        name: &name,
        folder: &folder,
        disc: Path::new(source["path"].as_str().unwrap_or_default()),
        seed: &seed,
        memory_mib: memory_mib(installation),
        processors: provider.capacity(&folder)?.processors.min(PROCESSORS),
        disk_gib: installation["disk-gib"].as_u64().unwrap_or_default(),
        is_windows,
    };
    let mut say = |done, total| {
        work.progress(done, total);
        work.check()
    };
    let mut can_fail = !is_windows;
    let disk = loop {
        let disk = provider.create_installer(&machine, &mut say)?;
        work.app
            .start_alone(provider, &name, machine.memory_mib, work)?;
        match follow(provider, &machine, &disk, work) {
            Ok(()) => break disk,
            // When the computer is very busy, the installer itself can fail or stop halfway forever, and
            // another one does not.
            Err(error) if can_fail && error.code == Code::FailedInstallation => {
                can_fail = false;
                work.log(&error.to_string());
                provider.remove_machine(&name, &folder)?;
                // The next one goes in its place.
                if disk.exists() {
                    patiently(|| fs::remove_file(&disk))?;
                }
            }
            Err(error) => return Err(error),
        }
    };

    work.stage("import");
    let base = provider.import(&disk, target, &mut say)?;
    provider.remove_machine(&name, &folder)?;
    work.discard(&disk);
    work.discard(&seed);
    Ok(base)
}

/// Waits until the machine turns itself off, and fails if it has not said that everything went well.
fn follow(provider: &dyn Provider, machine: &Installer, disk: &Path, work: &Work) -> Result<()> {
    let name = machine.name;
    let start = Instant::now();
    let port = loop {
        match provider.console(name, LIMIT) {
            Ok(port) => break port,
            Err(error) if start.elapsed() > PATIENCE_TO_LISTEN => return Err(error),
            Err(_) => thread::sleep(Duration::from_millis(200)),
        }
    };
    let mut lines = read_lines(port);
    let mut state = State::default();
    // What each thing took is counted from when the machine started.
    let mut watch = Watch::new(start.elapsed());
    let (mut looked, mut pressed) = (watch.time, watch.time);
    // It repeats which package it is with, and what matters, because the port loses some letters.
    let mut said = (watch.time, String::new());
    loop {
        work.check()?;
        let time = watch.look();
        if !state.has_begun {
            // The disc of Windows only starts if someone presses a key in the first seconds. When the machine
            // starts again nobody does, so it goes on from its disk. The others have a menu where "Install" is
            // the first one, but the chosen one checks the whole disc before, which has already been done here
            // and takes longer than the installation when the computer is busy.
            let (time_for_menu, keys) = match machine.is_windows {
                true => (TIME_FOR_MENU, &[Key::Enter][..]),
                false => (LIMIT_TO_BEGIN, &[Key::Up, Key::Enter][..]),
            };
            if machine.is_windows && time < TIME_FOR_KEYS {
                provider.press(name, Key::Enter)?;
                pressed = time;
            } else if time < time_for_menu && time - pressed > PAUSE_IN_MENU {
                // It can be already off, if something went wrong.
                for key in keys {
                    let _ = provider.press(name, *key);
                }
                pressed = time;
            }
        }
        match lines.recv_timeout(PAUSE) {
            Ok(line) => {
                let new = without_dots(&line);
                if new != said.1 {
                    said = (time, new.to_string());
                    state.hear(&line, work);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // It is being turned off, or it starts again, and then the port is another one.
            Err(RecvTimeoutError::Disconnected) => {
                thread::sleep(PAUSE / 4);
                if let Ok(port) = provider.console(name, LIMIT) {
                    lines = read_lines(port);
                }
            }
        }
        if time - looked < PAUSE {
            continue;
        }
        looked = time;
        computer::check_disk(machine.folder)?;
        let found = provider.list(name)?.machines;
        let found = found.iter().find(|machine| machine.name == name);
        if found.is_none_or(|machine| machine.power == Power::Off) {
            break;
        }
        if !state.has_begun && time > LIMIT_TO_BEGIN {
            return Err(Error::new(Code::IgnoredAnswers, "it has not begun"));
        }
        if !machine.is_windows && state.has_begun && time - said.0 > LIMIT_OF_SILENCE {
            let detail = format!(
                "nothing new in {} min\n{}",
                LIMIT_OF_SILENCE.as_secs() / 60,
                said.1
            );
            return Err(Error::new(Code::FailedInstallation, detail));
        }
        if time > LIMIT {
            let detail = format!("more than {} min", LIMIT.as_secs() / 60);
            return Err(Error::new(Code::FailedInstallation, detail));
        }
    }
    // What it said just before. Its port ends with it, but on a busy computer it can take a while to arrive.
    while let Ok(line) = lines.recv_timeout(PATIENCE_TO_LISTEN) {
        state.hear(&line, work);
    }
    if !state.is_done
        && let Some((is_done, left)) = said_in(disk)?
    {
        work.log(&left);
        let last = left.lines().last().unwrap_or_default();
        return match is_done {
            true => Ok(()),
            false => Err(Error::new(Code::FailedInstallation, last)),
        };
    }
    let last = Vec::from(state.last).join("\n");
    match (state.has_begun, state.is_done) {
        (_, true) => Ok(()),
        (true, false) => Err(Error::new(Code::FailedInstallation, last)),
        (false, false) => Err(Error::new(Code::IgnoredAnswers, last)),
    }
}

/// How long the computer has been awake with a machine.
struct Watch {
    time: Duration,
    looked: Instant,
}

impl Watch {
    fn new(time: Duration) -> Self {
        Watch {
            time,
            looked: Instant::now(),
        }
    }

    fn look(&mut self) -> Duration {
        let turn = self.looked.elapsed();
        self.looked += turn;
        self.count(turn)
    }

    fn count(&mut self, turn: Duration) -> Duration {
        self.time += turn.min(LONGEST_TURN);
        self.time
    }
}

/// Whether everything went well and what else is said in the text that is left in a disk, whatever the
/// format is, because a short file is never in pieces. Another one that was deleted before can still be there.
/// The disk can be in another computer, and then nothing is known.
fn said_in(disk: &Path) -> Result<Option<(bool, String)>> {
    if !disk.is_file() {
        return Ok(None);
    }
    let mut disk = fs::File::open(disk)?;
    let mut content = Vec::new();
    loop {
        let read = disk.by_ref().take(1 << 20).read_to_end(&mut content)?;
        let whole = match read {
            0 => content.len(),
            // It can be between two parts.
            _ => content.len().saturating_sub(LONGEST_LEFT),
        };
        let places = content.windows(LEFT.len()).take(whole);
        let places = places.enumerate().filter(|(_, part)| *part == LEFT);
        for (place, _) in places {
            let text = &content[place + LEFT.len()..];
            let text = String::from_utf8_lossy(&text[..text.len().min(LONGEST_LEFT)]);
            let until = |end| text.split_once(end).map(|(text, _)| text);
            let ends = [(true, until(DONE)), (false, until(FAILED))].into_iter();
            let ends = ends.filter_map(|(is_done, text)| Some((is_done, text?)));
            let first = ends.min_by_key(|(_, text)| text.len());
            if let Some((is_done, text)) = first
                && !text.as_bytes().windows(LEFT.len()).any(|part| part == LEFT)
            {
                return Ok(Some((is_done, text.trim().into())));
            }
        }
        if read == 0 {
            return Ok(None);
        }
        content.drain(..whole);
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
                    self.has_begun = true;
                    return work.progress(done, total);
                }
                if !is_detail(line) {
                    if self.last.len() == LAST_LINES {
                        self.last.pop_front();
                    }
                    self.last.push_back(line.to_string());
                }
            }
        }
        self.lines += 1;
        if self.lines <= MOST_LINES {
            work.log(line);
        }
    }
}

/// Whether the installer writes a line only for who looks for a mistake in it, after the time.
fn is_detail(line: &str) -> bool {
    let kind = line.split_whitespace().nth(1);
    kind.is_some_and(|kind| ["DBG", "INF"].contains(&kind))
}

/// How many packages are installed, when the installer says it. It counts its own tasks in the same way.
fn packages(line: &str) -> Option<(u64, u64)> {
    let (_, rest) = line.split_once("Installing ")?;
    let (_, rest) = rest.rsplit_once('(')?;
    let (done, total) = rest.strip_suffix(')')?.split_once('/')?;
    Some((done.parse().ok()?, total.parse().ok()?))
}

/// What a line says. While the installer waits, which can be forever, its screen only adds dots.
fn without_dots(line: &str) -> &str {
    line.trim_end_matches(['.', ' '])
}

/// The lines that a machine writes, without anything that is not text.
fn read_lines(port: impl Read + Send + 'static) -> Receiver<String> {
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
        assert!(is_detail("21:21:54,411 INF core.util: Reporting"));
        assert!(!is_detail("21:21:54,411 ERR kickstart: Error") && !is_detail("Error"));
        for waiting in ["Starting", "Starting.", "Starting automated.. ..."] {
            assert_eq!(
                without_dots(&format!("{waiting}...")),
                without_dots(waiting)
            );
        }
        assert_eq!(without_dots("....."), "");
        assert_eq!(lines.len(), 6);
    }

    #[test]
    fn what_is_left_in_a_disk_is_found() {
        let disk = std::env::temp_dir().join(format!("said-{}", crate::paths::unique()));
        let text = b"installation: said\r\nThe disc is not in es-ES\r\ninstallation: failed\r\n";
        let wrong = Some((false, "The disc is not in es-ES".to_string()));
        for (before, after) in [(0, 0), ((1 << 20) - 9, 1 << 21), (3 << 20, 5)] {
            let content = [&vec![0; before][..], text, &vec![0; after]].concat();
            fs::write(&disk, content).unwrap();
            assert_eq!(said_in(&disk).unwrap(), wrong, "{before}");
        }
        // The one of the beginning was deleted, and it had no end.
        let old = b"installation: said\r\n        1 file(s) copied.\r\n";
        let done = b"installation: said\r\nSealing the system\r\ninstallation: done\r\n";
        for between in [0, 500, 2 << 20] {
            fs::write(&disk, [&old[..], &vec![0; between], done].concat()).unwrap();
            let right = Some((true, "Sealing the system".to_string()));
            assert_eq!(said_in(&disk).unwrap(), right, "{between}");
        }
        fs::write(&disk, vec![0; 3 << 20]).unwrap();
        assert_eq!(said_in(&disk).unwrap(), None);
        fs::remove_file(disk).unwrap();
    }

    #[test]
    fn a_night_asleep_does_not_count_as_an_installation() {
        let mut watch = Watch::new(Duration::ZERO);
        watch.count(PAUSE);
        watch.count(Duration::from_secs(8 * 60 * 60));
        assert_eq!(watch.count(PAUSE), PAUSE * 2 + LONGEST_TURN);
    }

    #[test]
    fn the_answers_of_the_application_go_around_those_of_the_certification() {
        let own = "reboot\r\ncdrom\r\n  nfs --server=a --dir=/b\r\n%packages\r\nurl\r\n%end\r\nurl --url=c";
        let whole = answers(own);
        let between = format!("{WATCH}reboot\n%packages\nurl\n%end\n{OWN_ANSWERS}");
        assert_eq!(whole, between);
        assert!(whole.contains("\npoweroff\n"));
        for mark in [BEGUN, DONE, FAILED] {
            assert!(whole.contains(mark), "{mark}");
        }
        // The installer leaves a copy of them in the disk, which cannot be taken for what is said there.
        assert!(whole.contains(r"installation: said\r\ninstallation: done\r\n"));
        assert!(
            !whole
                .as_bytes()
                .windows(LEFT.len())
                .any(|part| part == LEFT)
        );
    }
}
