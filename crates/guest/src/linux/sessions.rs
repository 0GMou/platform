//! What is started in a session without anybody asking for it: what gets it ready before someone enters,
//! what their shell reads when it begins, and what a clock starts.
//!
//! The kernel tells it as anything else. The first and the last are known by what opens each session. What a
//! shell starts is known because it is seen once, before the learner does anything.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, thread};

use super::facts::User;
use super::run::{PATH, end_with_all};
use super::{checked, record};
use crate::Result;

/// This same program, with an argument that makes it begin a session.
pub const REHEARSAL: &str = "rehearsal";
/// What starts programs at some hour, with nobody in front of it.
const CLOCKS: [&str; 3] = ["cron", "crond", "atd"];
const SHELLS: [&str; 7] = ["ash", "bash", "dash", "fish", "ksh", "sh", "zsh"];
/// Time that a shell has to begin. One that waits for something is not waited for.
const LIMIT: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(10);

/// The ways in which a shell begins, which are not the same for the administrator.
const LOGIN: &str = "login";
const INNER: &str = "inner";
const REMOTE: &str = "remote";
const ADMINISTRATOR: &str = "root";

/// A program with its arguments.
pub type Use = (String, String);
/// What the shells start when they begin, by who enters and how.
pub type Starts = BTreeMap<String, Vec<Use>>;

/// A program that someone has started.
pub struct Start<'a> {
    pub when: Duration,
    pub session: &'a str,
    pub is_administrator: bool,
    /// Whether it is done with the identity of whoever has the session.
    pub is_own: bool,
    pub program: &'a str,
    pub words: &'a [String],
    pub arguments: &'a str,
}

#[derive(Default)]
pub struct Sessions {
    starts: Starts,
    /// Those that something is still getting ready, and those in which nobody has done anything yet.
    entering: BTreeSet<String>,
    new: BTreeSet<String>,
    /// Those of a clock.
    empty: BTreeSet<String>,
    /// What the shells that have just begun have still to start, and until when.
    expected: BTreeMap<String, (Duration, Vec<Use>)>,
}

impl Sessions {
    pub fn of(starts: Starts) -> Self {
        Sessions {
            starts,
            ..Sessions::default()
        }
    }

    /// What the shells start from now on.
    pub fn expect(&mut self, starts: Starts) {
        self.starts = starts;
    }

    /// A session begins.
    pub fn begin(&mut self, session: &str) {
        self.entering.insert(session.into());
    }

    /// What has made a session says that it is ready. The next ones are of whoever is in it, as with `sudo`.
    pub fn open(&mut self, session: &str, program: &str) {
        if !self.entering.remove(session) {
            return;
        }
        let place = match CLOCKS.contains(&program) {
            true => &mut self.empty,
            false => &mut self.new,
        };
        place.insert(session.into());
    }

    /// Whether nobody has asked for a program.
    pub fn is_automatic(&mut self, start: &Start) -> bool {
        let session = start.session;
        if self.empty.contains(session) {
            return true;
        }
        if !start.is_own && self.entering.contains(session) {
            return true;
        }
        let is_first = start.is_own && (self.entering.remove(session) | self.new.remove(session));
        if let Some(way) = way(start, is_first) {
            let found = self.starts.get(&key(start.is_administrator, way));
            let all = self.expected.entry(session.into()).or_default();
            if all.0 < start.when {
                all.1.clear();
            }
            all.0 = start.when + LIMIT;
            all.1.extend(found.into_iter().flatten().cloned());
            return false;
        }
        let Some((end, left)) = self.expected.get_mut(session) else {
            return false;
        };
        let is_it =
            |one: &Use| (one.0.as_str(), one.1.as_str()) == (start.program, start.arguments);
        let place = left.iter().position(is_it).filter(|_| start.when < *end);
        place.map(|place| left.remove(place)).is_some()
    }
}

/// How a shell begins, or nothing if it is not one or if it reads nothing before what it is told.
fn way(start: &Start, is_first: bool) -> Option<&'static str> {
    let (name, options) = start.words.split_first()?;
    if !is_shell(start.program) {
        return None;
    }
    let is_login = |option: &String| option == "--login" || is_short(option, 'l');
    let has_order = options.iter().any(|option| is_short(option, 'c'));
    let is_alone = options.iter().all(|option| option.starts_with('-'));
    match () {
        () if name.starts_with('-') || options.iter().any(is_login) => Some(LOGIN),
        // Some shells read their own when it is the way in that starts them.
        () if has_order => is_first.then_some(REMOTE),
        () => is_alone.then_some(INNER),
    }
}

pub fn is_shell(program: &str) -> bool {
    SHELLS.contains(&program)
}

/// Whether a word has an option of one letter.
fn is_short(word: &str, option: char) -> bool {
    let letters = word.strip_prefix('-');
    letters.is_some_and(|letters| !letters.starts_with('-') && letters.contains(option))
}

fn key(is_administrator: bool, way: &str) -> String {
    match is_administrator {
        true => format!("{ADMINISTRATOR}-{way}"),
        false => way.into(),
    }
}

/// Begins a session of each kind and leaves it at once, to know what its shell starts by itself. The
/// record hears it. What cannot be done is not known, and counts as if it were of the learner.
pub fn rehearse(learner: &str) {
    let all = [
        (learner, LOGIN),
        (learner, INNER),
        (learner, REMOTE),
        (ADMINISTRATOR, LOGIN),
        (ADMINISTRATOR, INNER),
    ];
    thread::scope(|scope| {
        for (user, way) in all {
            scope.spawn(move || {
                if let Err(error) = rehearse_one(user, way) {
                    super::complain(&error);
                }
            });
        }
    });
}

/// The kind of the one that begins with these words.
pub fn rehearsed(words: &[String]) -> Option<String> {
    match words {
        [_, order, user, way] if order == REHEARSAL => Some(key(user == ADMINISTRATOR, way)),
        _ => None,
    }
}

fn rehearse_one(user: &str, way: &str) -> Result<()> {
    let found = User::find(user)?.ok_or_else(|| format!("without the user {user}"))?;
    let mut command = Command::new(record::OWN);
    command.args([REHEARSAL, user, way]);
    let mut screen = None;
    match way {
        REMOTE => {
            let nowhere = [Stdio::null(), Stdio::null(), Stdio::null()];
            let [input, output, errors] = nowhere;
            command.stdin(input).stdout(output).stderr(errors);
        }
        _ => {
            let (own, other) = terminal()?;
            command
                .stdin(other.try_clone()?)
                .stdout(other.try_clone()?)
                .stderr(other);
            screen = Some(own);
        }
    }
    record::in_session(&mut command, found.uid);
    let mut child = command.spawn()?;
    // The other side of the terminal only ends when nobody has it.
    drop(command);
    if let Some(screen) = screen {
        // What nobody reads would make it wait.
        thread::spawn(move || io::copy(&mut fs::File::from(screen), &mut io::sink()));
    }
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > LIMIT {
            end_with_all(child.id() as i32);
            child.wait()?;
            return Err(format!("the shell of {user} does not begin").into());
        }
        thread::sleep(PAUSE);
    }
    Ok(())
}

/// Both sides of a new terminal.
fn terminal() -> io::Result<(OwnedFd, OwnedFd)> {
    let (mut own, mut other) = (-1, -1);
    // SAFETY: the places live until the call ends, and it can be without the rest. The descriptors are new,
    // and other programs that start meanwhile do not have to receive them.
    unsafe {
        let nothing = std::ptr::null_mut();
        checked(libc::openpty(
            &raw mut own,
            &raw mut other,
            nothing,
            nothing.cast(),
            nothing.cast(),
        ))?;
        for side in [own, other] {
            checked(libc::fcntl(side, libc::F_SETFD, libc::FD_CLOEXEC))?;
        }
        Ok((OwnedFd::from_raw_fd(own), OwnedFd::from_raw_fd(other)))
    }
}

/// What this program does when it is started as a rehearsal: it becomes the shell of a user, which ends as
/// soon as it has begun.
pub fn enter(user: &str, way: &str) -> Result<()> {
    let user = User::find(user)?.ok_or_else(|| format!("without the user {user}"))?;
    let groups = user.groups()?;
    let shell = match user.shell.as_str() {
        "" => "/bin/sh",
        shell => shell,
    };
    let name = Path::new(shell).file_name().unwrap_or_default();
    let name = name.to_string_lossy();
    let mut command = Command::new(shell);
    match way {
        LOGIN => command.arg0(format!("-{name}")).args(["-i", "-c", "exit"]),
        INNER => command.arg0(&*name).args(["-i", "-c", "exit"]),
        _ => command.arg0(&*name).args(["-c", "exit"]),
    };
    let home = Path::new(&user.home);
    command
        .env_clear()
        .env("HOME", &user.home)
        .env("USER", &user.name)
        .env("LOGNAME", &user.name)
        .env("SHELL", shell)
        .env("PATH", PATH)
        .env("LANG", "C.UTF-8")
        // It leaves nothing in what the learner has written.
        .env("HISTFILE", "/dev/null")
        .current_dir(if home.is_dir() { home } else { Path::new("/") });
    if way != INNER {
        command.env("SSH_CLIENT", "127.0.0.1 1 22");
    }
    let has_terminal = way != REMOTE;
    if has_terminal {
        command.env("TERM", "xterm-256color");
    }
    // SAFETY: this process is only this one, and it becomes another program.
    unsafe {
        checked(libc::setsid())?;
        if has_terminal {
            checked(libc::ioctl(0, libc::TIOCSCTTY as _, 0))?;
        }
        checked(libc::setgroups(groups.len() as _, groups.as_ptr()))?;
        checked(libc::setgid(user.gid))?;
        checked(libc::setuid(user.uid))?;
    }
    Err(command.exec().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sessions, what each program that starts says, and whether nobody has asked for it.
    struct Told {
        sessions: Sessions,
        when: Duration,
    }

    impl Told {
        fn new(starts: &[(&str, &[(&str, &str)])]) -> Self {
            let uses = |uses: &[(&str, &str)]| {
                let uses = uses
                    .iter()
                    .map(|(one, other)| (one.to_string(), other.to_string()));
                uses.collect()
            };
            let starts = starts
                .iter()
                .map(|(kind, all)| (kind.to_string(), uses(all)));
            Told {
                sessions: Sessions::of(starts.collect()),
                when: Duration::from_secs(100),
            }
        }

        /// `user` is with whose identity: `own`, or that of the administrator in the session of another.
        fn is_automatic(&mut self, session: &str, user: &str, said: &str) -> bool {
            self.when += Duration::from_millis(1);
            let words: Vec<_> = said.split(' ').map(str::to_string).collect();
            let program = words[0].trim_start_matches('-').to_string();
            self.sessions.is_automatic(&Start {
                when: self.when,
                session,
                is_administrator: user == "root",
                is_own: user == "own",
                program: &program,
                words: &words,
                arguments: &words[1..].join(" "),
            })
        }
    }

    #[test]
    fn what_gets_a_session_ready_is_of_nobody() {
        let mut told = Told::new(&[]);
        // The way in shows the news of the system with the identity of the administrator.
        told.sessions.begin("5");
        assert!(told.is_automatic("5", "root", "cut -d x"));
        told.sessions.open("5", "sshd");
        assert!(!told.is_automatic("5", "own", "-bash"));
        // What is done with `sudo` opens another one inside.
        told.sessions.open("5", "sudo");
        assert!(!told.is_automatic("5", "root", "cut -d x"));
        // Not all the systems say that it is ready.
        told.sessions.begin("6");
        assert!(told.is_automatic("6", "root", "cut -d x"));
        assert!(!told.is_automatic("6", "own", "-bash"));
        assert!(!told.is_automatic("6", "root", "cut -d x"));
        // One that was there before this program.
        assert!(!told.is_automatic("2", "root", "cut -d x"));
    }

    #[test]
    fn what_a_clock_starts_is_of_nobody() {
        let mut told = Told::new(&[]);
        for (session, clock) in [("5", "cron"), ("6", "crond"), ("7", "atd")] {
            told.sessions.begin(session);
            told.sessions.open(session, clock);
            assert!(told.is_automatic(session, "own", "sh -c md5sum /etc/passwd"));
            assert!(told.is_automatic(session, "own", "md5sum /etc/passwd"));
            // Although it becomes another user.
            told.sessions.open(session, "su");
            assert!(told.is_automatic(session, "root", "md5sum /etc/passwd"));
        }
        // A terminal of a desktop is in the session of the services of its user.
        told.sessions.begin("8");
        told.sessions.open("8", "systemd");
        assert!(!told.is_automatic("8", "own", "md5sum /etc/passwd"));
    }

    #[test]
    fn what_a_shell_starts_when_it_begins_is_of_nobody_once() {
        let mut told = Told::new(&[
            (
                "login",
                &[("id", "-u"), ("grep", "x /etc/one"), ("id", "-u")],
            ),
            ("root-login", &[("tr", "a b")]),
            ("remote", &[("sed", "s/a/b/")]),
        ]);
        assert!(!told.is_automatic("5", "own", "id -u"));
        assert!(!told.is_automatic("5", "own", "-bash"));
        assert!(told.is_automatic("5", "own", "id -u"));
        assert!(!told.is_automatic("5", "own", "id -un"));
        assert!(told.is_automatic("5", "own", "grep x /etc/one"));
        assert!(told.is_automatic("5", "own", "id -u"));
        // Now it is the learner who does the same.
        assert!(!told.is_automatic("5", "own", "id -u"));
        assert!(!told.is_automatic("6", "own", "grep x /etc/one"));
        // That of the administrator is another one, and what it has not started in its moment is of whoever
        // does it later.
        assert!(!told.is_automatic("5", "root", "-bash"));
        told.when += LIMIT;
        assert!(!told.is_automatic("5", "root", "tr a b"));
        // An order for a shell reads nothing, unless it is the first one of a session.
        assert!(!told.is_automatic("5", "own", "bash -c x"));
        assert!(!told.is_automatic("5", "own", "sed s/a/b/"));
        told.sessions.begin("7");
        told.sessions.open("7", "sshd");
        assert!(!told.is_automatic("7", "own", "bash -c x"));
        assert!(told.is_automatic("7", "own", "sed s/a/b/"));
    }

    #[test]
    fn how_a_shell_begins_is_known_by_its_words() {
        let way = |words: &str, is_first: bool| {
            let words: Vec<_> = words.split(' ').map(str::to_string).collect();
            let program = words[0].trim_start_matches('-').to_string();
            let start = Start {
                when: Duration::ZERO,
                session: "1",
                is_administrator: false,
                is_own: true,
                program: &program,
                words: &words,
                arguments: "",
            };
            super::way(&start, is_first)
        };
        for words in ["-bash", "bash -l", "bash --login", "sh -il", "-bash -c x"] {
            assert_eq!(way(words, false), Some(LOGIN), "{words}");
        }
        for words in ["bash", "zsh -i", "sh"] {
            assert_eq!(way(words, false), Some(INNER), "{words}");
        }
        for words in ["bash script.sh", "bash -c x", "sh -ec x", "ls -l"] {
            assert_eq!(way(words, false), None, "{words}");
        }
        assert_eq!(way("bash -c x", true), Some(REMOTE));
    }
}
