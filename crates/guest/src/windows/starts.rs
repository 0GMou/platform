//! Who has asked for each program that starts. Windows writes all of them in the same way: those that the
//! learner opens, those of the tasks and services that are in their name, and what this program does as them.
//! They are told apart by the session in which they run and by what starts them.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::io;

use super::facts;
use super::native::registry;
use super::record::bare;

/// The service that starts the tasks.
const SCHEDULER: &str = "Schedule";
/// The system and its own services.
pub const OWN: [&str; 3] = ["S-1-5-18", "S-1-5-19", "S-1-5-20"];
/// Their sessions, which have the same numbers in every machine.
const OWN_SESSIONS: [u64; 3] = [0x3e7, 0x3e5, 0x3e4];
/// When a program goes on in the session of whoever starts it.
const SAME: u64 = 0;
/// The kinds of session in which there is nobody, because a task or a service opens them.
const EMPTY: [u64; 2] = [4, 5];
/// What the system gets ready for whoever enters is started by one of these.
const DOORS: [&str; 6] = [
    "services",
    "sshd",
    "sshd-session",
    "svchost",
    "wininit",
    "winlogon",
];
/// They do things of the system inside, and what someone opens can also begin from them.
const HOSTS: [&str; 2] = ["sihost", "taskhostw"];

/// A program that starts.
#[derive(Default)]
pub struct Start<'a> {
    pub time: u64,
    pub process: u64,
    /// The one that has asked for it, and its program.
    pub parent: u64,
    pub starter: &'a str,
    /// Who starts it, and in which session.
    pub who: &'a str,
    pub session: u64,
    /// The session that it is given, if it is another one. Windows does not say well whose it is.
    pub given: u64,
    pub program: &'a str,
    pub command: &'a str,
}

#[derive(Clone, Copy, PartialEq)]
enum Reason {
    Asked,
    /// A task, which can be in the session of someone. What it starts first is not asked for either, but
    /// what is done later with that is: the window that opens by itself can be used.
    Task,
    Nobody,
}

pub struct Starts {
    /// This same program.
    own: String,
    scheduler: u64,
    /// With what the process of the tasks is started.
    options: Vec<String>,
    empty: BTreeSet<u64>,
    /// Why each process began, and when, because their numbers are used again.
    begun: BTreeMap<u64, Vec<(u64, Reason)>>,
}

impl Starts {
    /// `scheduler` is the process that starts the tasks when the record begins.
    pub fn new(scheduler: u64) -> io::Result<Self> {
        Ok(Starts {
            own: env::current_exe()?.display().to_string(),
            scheduler,
            options: options()?,
            empty: BTreeSet::new(),
            begun: BTreeMap::new(),
        })
    }

    /// A session begins. Its number can be the one of another, from before the machine restarted.
    pub fn open(&mut self, session: u64, kind: u64) {
        match EMPTY.contains(&kind) {
            true => self.empty.insert(session),
            false => self.empty.remove(&session),
        };
    }

    /// Whether someone has asked for a program that starts.
    pub fn is_asked(&mut self, start: &Start) -> bool {
        let is_own = OWN.contains(&start.who);
        // As administrator, it is the system that starts it, for whoever has asked.
        let is_given = is_own && start.given != SAME && !OWN_SESSIONS.contains(&start.given);
        if is_own && self.is_scheduler(start) {
            self.scheduler = start.process;
        }
        if is_given && start.starter.eq_ignore_ascii_case(&self.own) {
            self.empty.insert(start.given);
        }
        let session = match is_given {
            true => start.given,
            false => start.session,
        };
        let program = bare(start.program);
        let is_task =
            is_own && start.parent == self.scheduler && !HOSTS.contains(&program.as_str());
        let reason = match () {
            () if self.empty.contains(&session) => Reason::Nobody,
            () if is_task => Reason::Task,
            () if self.last(start.parent, |_| true) == Reason::Task => Reason::Nobody,
            () => Reason::Asked,
        };
        let begun = self.begun.entry(start.process).or_default();
        begun.push((start.time, reason));
        let is_theirs = !is_own || is_given && !DOORS.contains(&bare(start.starter).as_str());
        is_theirs && reason == Reason::Asked
    }

    /// Whether nobody has asked for what a process does at some moment.
    pub fn is_automatic(&self, process: u64, time: u64) -> bool {
        self.last(process, |begun| begun <= time) != Reason::Asked
    }

    /// With little memory it shares its process with others, and then its name is not there.
    fn is_scheduler(&self, start: &Start) -> bool {
        let mut words = start.command.split_whitespace().skip(1);
        bare(start.program) == "svchost"
            && self
                .options
                .iter()
                .all(|option| words.next() == Some(option))
            && matches!(words.collect::<Vec<_>>()[..], [] | ["-s", SCHEDULER])
    }

    /// Why the last process with a number began, among those of some moments. Of one from before the record
    /// it is not known, and then someone could have asked for it.
    fn last(&self, process: u64, is_then: impl Fn(u64) -> bool) -> Reason {
        let mut begun = self.begun.get(&process).into_iter().flatten().rev();
        let last = begun.find(|(time, _)| is_then(*time));
        last.map_or(Reason::Asked, |(_, reason)| *reason)
    }
}

/// The process that starts the tasks now.
pub fn scheduler() -> io::Result<u64> {
    Ok(facts::status(SCHEDULER)?.dwProcessId.into())
}

/// They are the same for the services that can share a process, and there are others that are almost equal.
fn options() -> io::Result<Vec<String>> {
    let path = format!(r"SYSTEM\CurrentControlSet\Services\{SCHEDULER}");
    let command = registry::text(registry::MACHINE, &path, "ImagePath");
    let command = command.ok_or(io::ErrorKind::NotFound)?;
    Ok(command.split_whitespace().skip(1).map(Into::into).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEARNER: &str = "S-1-5-21-1-2-3-1000";
    const SYSTEM: &str = "S-1-5-18";
    const CLOCK: u64 = 0x488;

    /// What the learner starts in their session from something that was already open.
    fn typed(process: u64, program: &str) -> Start<'_> {
        Start {
            time: process,
            process,
            parent: 1,
            starter: r"C:\Windows\explorer.exe",
            who: LEARNER,
            session: 7,
            program,
            ..Start::default()
        }
    }

    /// What the system starts for them.
    fn given<'a>(process: u64, parent: u64, starter: &'a str, program: &'a str) -> Start<'a> {
        Start {
            parent,
            starter,
            who: SYSTEM,
            session: 0x3e7,
            given: 7,
            ..typed(process, program)
        }
    }

    #[test]
    fn what_is_opened_as_administrator_is_of_whoever_asks_for_it() {
        let mut starts = Starts::new(CLOCK).unwrap();
        assert!(starts.is_asked(&typed(10, "powershell.exe")));
        let shell = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
        assert!(starts.is_asked(&given(11, 10, shell, "PING.EXE")));
        // But not what is there for them when they enter, nor what the system does for itself.
        assert!(!starts.is_asked(&given(
            12,
            2,
            r"C:\Windows\System32\winlogon.exe",
            "userinit.exe"
        )));
        assert!(!starts.is_asked(&given(
            13,
            3,
            r"C:\Windows\System32\svchost.exe",
            "dllhost.exe"
        )));
        let own = Start {
            given: SAME,
            ..given(14, 4, r"C:\Windows\System32\cmd.exe", "net.exe")
        };
        assert!(!starts.is_asked(&own));
        let service = Start {
            given: 0x3e4,
            ..own
        };
        assert!(!starts.is_asked(&service));
    }

    #[test]
    fn nobody_asks_for_what_a_task_does_in_its_own_session() {
        let mut starts = Starts::new(CLOCK).unwrap();
        starts.open(9, 4);
        let task = Start {
            given: 9,
            ..given(10, CLOCK, r"C:\Windows\System32\svchost.exe", "cmd.exe")
        };
        let inside = |process, parent, program| Start {
            session: 9,
            parent,
            ..typed(process, program)
        };
        assert!(!starts.is_asked(&task));
        assert!(!starts.is_asked(&inside(11, 10, "powershell.exe")));
        assert!(!starts.is_asked(&inside(12, 11, "net.exe")));
        assert!(starts.is_automatic(11, 20) && starts.is_automatic(12, 20));
        // After a restart, someone can be in a session with the same number.
        starts.open(9, 2);
        assert!(starts.is_asked(&inside(13, 1, "net.exe")));
    }

    #[test]
    fn a_task_in_the_session_of_someone_only_opens_something() {
        let mut starts = Starts::new(CLOCK).unwrap();
        let service = r"C:\Windows\System32\svchost.exe";
        let after = |process, parent, program| Start {
            parent,
            ..typed(process, program)
        };
        assert!(!starts.is_asked(&given(10, CLOCK, service, "ServerManagerLauncher.exe")));
        assert!(!starts.is_asked(&after(11, 10, "ServerManager.exe")));
        assert!(starts.is_asked(&after(12, 11, "mmc.exe")));
        assert!(!starts.is_automatic(12, 20));
        // Opened again by the learner, also with the number of the one that has ended.
        assert!(starts.is_asked(&typed(13, "ServerManager.exe")));
        let again = Start {
            time: 30,
            ..typed(10, "powershell.exe")
        };
        assert!(starts.is_asked(&again));
        assert!(starts.is_automatic(10, 29) && !starts.is_automatic(10, 30));
        // What the system does with its own does not hide what is used later from it.
        assert!(!starts.is_asked(&given(14, CLOCK, service, "taskhostw.exe")));
        assert!(starts.is_asked(&after(15, 14, "mmc.exe")));
    }

    #[test]
    fn nobody_asks_for_what_is_checked_as_the_learner() {
        let mut starts = Starts::new(CLOCK).unwrap();
        let own = starts.own.to_uppercase();
        let check = Start {
            given: 9,
            ..given(10, 5, &own, "powershell.exe")
        };
        assert!(!starts.is_asked(&check));
        let inside = Start {
            session: 9,
            parent: 10,
            ..typed(11, "whoami.exe")
        };
        assert!(!starts.is_asked(&inside));
        assert!(starts.is_automatic(10, 20) && starts.is_automatic(11, 20));
    }

    #[test]
    fn the_scheduler_is_known_when_the_machine_restarts() {
        // As the service is in this same computer.
        let starts = Starts::new(scheduler().unwrap()).unwrap();
        assert!(starts.scheduler > 0);
        assert_eq!(starts.options, ["-k", "netsvcs", "-p"]);
        let is_it = |command| {
            let program = r"C:\Windows\System32\svchost.exe";
            starts.is_scheduler(&Start {
                command,
                ..given(10, 2, r"C:\Windows\System32\services.exe", program)
            })
        };
        assert!(is_it(r"C:\Windows\system32\svchost.exe -k netsvcs -p"));
        assert!(is_it(
            r"C:\Windows\system32\svchost.exe -k netsvcs -p -s Schedule"
        ));
        assert!(!is_it(
            r"C:\Windows\system32\svchost.exe -k netsvcs -p -s Appinfo"
        ));
        assert!(!is_it(
            r"C:\Windows\system32\svchost.exe -k netsvcsRedirectionGuard -p"
        ));
        assert!(!is_it(r"C:\Windows\system32\svchost.exe -k DcomLaunch -p"));
        // The one of the certificates, which begins later.
        assert!(!is_it(r"C:\Windows\system32\svchost.exe -k netsvcs"));
    }
}
