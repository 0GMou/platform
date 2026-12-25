//! The serial port of a machine in the terminal of the learner, where its start is seen and changed.
//! Only one can have it open at once, so the application takes it from the learner when it needs it.

use std::collections::VecDeque;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::TryRecvError;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::environments::Environments;
use super::lab::{self, Lab};
use super::provider::{Provider, Stream};
use crate::connections::Connections;
use crate::embedded;
use crate::error::{Code, Error, Result};
use crate::paths::Paths;
use crate::system::terminal::Terminal;

/// Option with which the application gives the terminal of the learner to the console of a machine.
pub const OPTION: &str = "--console";

/// Ctrl and "]", as in other programs for consoles.
const LEAVE: u8 = 0x1d;
/// Longest time that a key waits to be sent.
const TURN: Duration = Duration::from_millis(20);
/// Longest time that a key waits for the machine to be silent.
const KEY_LIMIT: Duration = Duration::from_millis(200);
/// How often it looks at whether the application needs the console, and whether it can be opened.
const LOOK: Duration = Duration::from_millis(250);
const RETRY: Duration = Duration::from_secs(1);
/// Time for the learner to be left out.
const PATIENCE: Duration = Duration::from_secs(10);

/// Files of the lab that say, while they are locked, who has the console of a machine. The system
/// unlocks them if whoever has it is killed.
const HELD: &str = "held";
const OPEN: &str = "terminal";
/// File of the lab that leaves the learner out of the console of a machine while it is there.
const CLOSED: &str = "closed";

fn file(folder: &Path, machine: &str, kind: &str) -> io::Result<File> {
    File::create(folder.join(format!("{machine}.{kind}")))
}

/// The learner is out of the console of a machine while it exists.
pub struct Held(#[expect(dead_code, reason = "it is locked until it is dropped")] File);

/// `folder` is that of the lab, and `machine` its name in the environment.
pub fn hold(folder: &Path, machine: &str) -> Result<Held> {
    let file = file(folder, machine, HELD)?;
    file.lock()?;
    Ok(Held(file))
}

/// Leaves the learner out of the console of a machine until it is opened again.
pub fn close(folder: &Path, machine: &str) -> io::Result<()> {
    file(folder, machine, CLOSED).map(drop)
}

pub fn open(folder: &Path, machine: &str) -> io::Result<()> {
    match fs::remove_file(folder.join(format!("{machine}.{CLOSED}"))) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn is_held(folder: &Path, machine: &str) -> bool {
    if folder.join(format!("{machine}.{CLOSED}")).exists() {
        return true;
    }
    let file = file(folder, machine, HELD);
    file.is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

/// The console of a machine for the application, without the learner in it.
pub struct Console {
    stream: Box<dyn Stream>,
    _held: Held,
}

/// `wait` is the longest silence when reading.
pub fn take(
    provider: &dyn Provider,
    folder: &Path,
    machine: &str,
    wait: Duration,
) -> Result<Console> {
    let held = hold(folder, machine)?;
    let start = Instant::now();
    loop {
        match provider.console(machine, wait) {
            Ok(stream) => {
                return Ok(Console {
                    stream,
                    _held: held,
                });
            }
            Err(error) if start.elapsed() > PATIENCE => return Err(error),
            Err(_) => thread::sleep(LOOK),
        }
    }
}

impl Read for Console {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        self.stream.read(target)
    }
}

impl Write for Console {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.stream.write(content)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// Command with which the learner opens the console of a machine, in any terminal of their system.
pub fn command(program: &Path, root: &Path, environment: &str, machine: &str) -> String {
    let paths = [program, root].map(|path| path.display().to_string());
    if !cfg!(windows) {
        let [program, root] = paths.map(|path| format!("'{}'", path.replace('\'', r"'\''")));
        return format!("{program} {OPTION} {root} {environment} {machine}");
    }
    // The two terminals of Windows do not agree on how to call a program whose path has quotes.
    let is_plain = |c: char| c.is_ascii_alphanumeric() || r":\.-_".contains(c);
    if paths.iter().all(|path| path.chars().all(is_plain)) {
        let [program, root] = paths;
        return format!("{program} {OPTION} {root} {environment} {machine}");
    }
    let [program, root] = paths.map(|path| format!("'{}'", path.replace('\'', "''")));
    format!(
        "powershell -NoProfile -Command \"& {program} {OPTION} {root} {environment} {machine}\""
    )
}

/// What that command does, until the learner leaves or the lab is deleted.
pub fn enter(root: &Path, environment: &str, machine: &str) -> Result<()> {
    let mut terminal = Terminal::open()?;
    let entered =
        Visit::new(root, environment, machine).and_then(|visit| visit.stay(&mut terminal));
    if let Err(error) = &entered
        && terminal.is_own
    {
        // Its window would close before anyone could read it.
        terminal.show(format!("\r\n{}\r\n", said(error)).as_bytes())?;
        while !terminal.keys.recv().is_ok_and(|keys| !keys.is_empty()) {}
    }
    entered
}

/// An error as the learner reads it in a terminal, without its code when it is already explained.
pub fn said(error: &Error) -> String {
    match error.code {
        Code::Busy => error.detail.clone(),
        _ => error.to_string(),
    }
}

/// The learner in front of a console.
struct Visit {
    paths: Paths,
    environments: Environments,
    environment: String,
    machine: String,
    lab: Lab,
    _open: File,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    /// The machine is off, or has just been turned on.
    Off,
    /// The application has it.
    Held,
}

impl Visit {
    fn new(root: &Path, environment: &str, machine: &str) -> Result<Self> {
        let paths = Paths::create(root)?;
        let connections = Connections::new(&paths, Box::new(crate::system::keys::Own));
        let environments = Environments::of_the_learner(&paths, &Arc::new(connections));
        let folder = lab::folder_of(&paths.labs, machine)?;
        let lab = Lab::read(&folder)?;
        let open = file(&folder, machine, OPEN)?;
        if open.try_lock().is_err() {
            return Err(Error::new(Code::Busy, text(&lab.language, "console.busy")));
        }
        Ok(Visit {
            paths,
            environments,
            environment: environment.to_string(),
            machine: machine.to_string(),
            lab,
            _open: open,
        })
    }

    /// Says how the console is now, in a line of its own.
    fn say(&self, terminal: &mut Terminal, state: State) -> io::Result<()> {
        let name = match state {
            State::Open => "console.open",
            State::Off => "console.off",
            State::Held => "console.held",
        };
        let machines = self.lab.machines.iter();
        let mut own = machines.filter(|known| known.name == self.machine);
        let id = own.next().map_or(self.machine.as_str(), |known| &known.id);
        let said = text(&self.lab.language, name).replace("{name}", id);
        // The first part is the title of the window, and the program of the machine could have left
        // other colors.
        let line = format!("\x1b]0;{id}\x07\x1b[0m\r\n[ {said} ]\r\n");
        terminal.show(line.as_bytes())
    }

    fn stay(&self, terminal: &mut Terminal) -> Result<()> {
        let provider = self.environments.get(&self.environment)?;
        let folder = self.lab.folder(&self.paths);
        let mut said = None;
        while folder.is_dir() {
            let opened = match is_held(&folder, &self.machine) {
                true => Err(State::Held),
                false => match provider.console(&self.machine, TURN) {
                    Ok(stream) => Ok(stream),
                    Err(error) if is_passing(error.code) => Err(State::Off),
                    Err(error) => return Err(error),
                },
            };
            let state = opened.as_ref().map_or_else(|state| *state, |_| State::Open);
            if said != Some(state) {
                self.say(terminal, state)?;
                said = Some(state);
            }
            let is_there = match opened {
                Ok(mut stream) => self.talk(terminal, &mut *stream)?,
                Err(_) => true,
            };
            if !is_there || has_left(terminal) {
                break;
            }
            thread::sleep(RETRY);
        }
        Ok(())
    }

    /// Carries what each one says to the other. Returns whether the learner is still there.
    fn talk(&self, terminal: &mut Terminal, stream: &mut dyn Stream) -> io::Result<bool> {
        let folder = self.lab.folder(&self.paths);
        let mut chunk = [0; 16 * 1024];
        let mut looked = Instant::now();
        // The menu of the start loses what arrives while it draws, so each key waits until the machine
        // has nothing more to say about the one before.
        let mut written = VecDeque::new();
        let mut sent = Instant::now();
        let mut is_silent = true;
        let mut menu = Menu::default();
        loop {
            loop {
                match terminal.keys.try_recv() {
                    Ok(keys) if keys.contains(&LEAVE) => return Ok(false),
                    Ok(keys) => written.extend(keys),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(false),
                }
            }
            if !written.is_empty() && (is_silent || sent.elapsed() > KEY_LIMIT) {
                let key: Vec<u8> = written.drain(..first_key(&written)).collect();
                if stream
                    .write_all(menu.key(&key))
                    .and_then(|()| stream.flush())
                    .is_err()
                {
                    return Ok(true);
                }
                (sent, is_silent) = (Instant::now(), false);
            }
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(true),
                Ok(size) => {
                    menu.hear(&chunk[..size]);
                    terminal.show(&chunk[..size])?;
                }
                Err(error) if is_silence(&error) => is_silent = true,
                Err(_) => return Ok(true),
            }
            if looked.elapsed() > LOOK {
                looked = Instant::now();
                if is_held(&folder, &self.machine) {
                    return Ok(true);
                }
            }
        }
    }
}

/// Size of the first key of what has been written. Those that are not a character are several bytes that
/// begin with Escape, and have to arrive together.
fn first_key(written: &VecDeque<u8>) -> usize {
    let is_end = |byte: &u8| (0x40..=0x7e).contains(byte);
    match (written.front(), written.get(1)) {
        (Some(0x1b), Some(b'[')) => {
            let end = written.iter().skip(2).position(is_end);
            end.map_or(written.len(), |end| end + 3)
        }
        (Some(0x1b), Some(b'O')) => written.len().min(3),
        _ => written.len().min(1),
    }
}

/// Whether the machine is in the menu of its start. It can receive its keys through the firmware, which
/// does not know some of them and would leave the menu.
#[derive(Default)]
struct Menu {
    is_open: bool,
    /// End of what it has said, because a text can arrive in two parts.
    last: Vec<u8>,
}

impl Menu {
    fn hear(&mut self, said: &[u8]) {
        const LONGEST: usize = 16;
        self.last.extend(said);
        let find = |text: &str| {
            let mut windows = self.last.windows(text.len());
            windows.rposition(|part| part == text.as_bytes())
        };
        let menu = find("GRUB version").max(find("GRUB  version"));
        let system = find("Linux version");
        if menu != system {
            self.is_open = menu > system;
        }
        let kept = self.last.len().saturating_sub(LONGEST);
        self.last.drain(..kept);
    }

    /// The key as it is understood there. The menu also has keys with Ctrl for the ones that are missing,
    /// and nothing is sent for those that it does not have.
    fn key<'a>(&self, key: &'a [u8]) -> &'a [u8] {
        if !self.is_open {
            return key;
        }
        match key {
            // What the terminals send to delete the character before.
            b"\x7f" => b"\x08",
            [_] => key,
            b"\x1b[A" | b"\x1bOA" => b"\x1b[A",
            b"\x1b[B" | b"\x1bOB" => b"\x1b[B",
            b"\x1b[C" | b"\x1bOC" => b"\x1b[C",
            b"\x1b[D" | b"\x1bOD" => b"\x1b[D",
            b"\x1b[H" | b"\x1bOH" | b"\x1b[1~" | b"\x1b[7~" => b"\x01",
            b"\x1b[F" | b"\x1bOF" | b"\x1b[4~" | b"\x1b[8~" => b"\x05",
            // Delete, F2 and F10.
            b"\x1b[3~" => b"\x04",
            b"\x1bOQ" | b"\x1b[12~" => b"\x03",
            b"\x1b[21~" => b"\x18",
            _ => b"",
        }
    }
}

/// Whether nothing has arrived yet, and it can be read again.
pub fn is_silence(error: &io::Error) -> bool {
    use io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    matches!(error.kind(), TimedOut | WouldBlock | Interrupted)
}

/// Whether a console that cannot be opened now could be opened later.
fn is_passing(code: Code) -> bool {
    use Code::{Hypervisor, MissingMachine, NoAnswer, Unreachable};
    matches!(code, Hypervisor | MissingMachine | NoAnswer | Unreachable)
}

/// Whether the learner leaves while there is no console. What they write is lost.
fn has_left(terminal: &Terminal) -> bool {
    loop {
        match terminal.keys.try_recv() {
            Ok(keys) if keys.contains(&LEAVE) => return true,
            Ok(_) => {}
            Err(error) => return error == TryRecvError::Disconnected,
        }
    }
}

/// A text of the interface, in the language of the lab if it has it.
fn text(language: &str, name: &str) -> String {
    let read = |language: &str| {
        let texts = embedded::file(&format!("web/locales/{language}.json"))?;
        let texts: Value = serde_json::from_slice(texts).ok()?;
        Some(texts[name].as_str()?.to_string())
    };
    read(language)
        .or_else(|| read("en"))
        .unwrap_or_else(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_never_divided() {
        let mut written = VecDeque::from(b"a\x1b[A\x1b[21~\x1b".to_vec());
        let mut keys = Vec::new();
        while !written.is_empty() {
            keys.push(written.drain(..first_key(&written)).collect::<Vec<_>>());
        }
        assert_eq!(keys, [&b"a"[..], b"\x1b[A", b"\x1b[21~", b"\x1b"]);
    }

    #[test]
    fn the_menu_understands_the_keys_that_its_firmware_does_not() {
        let mut menu = Menu::default();
        assert_eq!(menu.key(b"\x1b[F"), b"\x1b[F");
        menu.hear(b"\x1b[2J  GNU GRUB  ver");
        menu.hear(b"sion 2.12\r\n");
        for (key, understood) in [
            (&b"e"[..], &b"e"[..]),
            (b"\x1b", b"\x1b"),
            (b"\x7f", b"\x08"),
            (b"\x1bOB", b"\x1b[B"),
            (b"\x1b[F", b"\x05"),
            (b"\x1b[1~", b"\x01"),
            (b"\x1b[21~", b"\x18"),
            (b"\x1b[6~", b""),
        ] {
            assert_eq!(menu.key(key), understood);
        }
        menu.hear(b"Loading Linux 6.12\r\n[    0.000000] Linux version 6.12");
        menu.hear(b" (gcc)\r\n");
        assert_eq!(menu.key(b"\x1b[F"), b"\x1b[F");
    }

    #[test]
    fn the_application_takes_the_console_from_the_learner() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        fs::create_dir(&folder).unwrap();
        assert!(!is_held(&folder, "web"));
        let held = hold(&folder, "web").unwrap();
        assert!(is_held(&folder, "web"));
        assert!(!is_held(&folder, "other"));
        drop(held);
        assert!(!is_held(&folder, "web"));
        close(&folder, "web").unwrap();
        assert!(is_held(&folder, "web"));
        for _ in 0..2 {
            open(&folder, "web").unwrap();
        }
        assert!(!is_held(&folder, "web"));
        fs::remove_dir_all(folder).unwrap();
    }
}
