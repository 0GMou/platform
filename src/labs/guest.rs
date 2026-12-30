//! Talks with the program that each machine has inside, and runs the steps of the certification.

use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use standard::text::Placeholder;

use super::device::{self, Console, Shell};
use super::given::Given;
use super::lab::{Lab, Machine};
use super::provider::{Firmware, Found, Key, Kind, Power, Provider};
use super::{AGENT_PORT, Work, agent, console, container, images, plain, windows};
use crate::engine::variables::{Values, fill_with};
use crate::error::{Code, Error, Result};

/// Extra time to answer, apart from what each order takes. The machine says before that it cannot.
const PATIENCE: Duration = agent::PATIENCE.saturating_add(Duration::from_secs(10));
/// Time to send its program to a machine that does not have it, by any connection to the internet.
const INSTALL_LIMIT: Duration = Duration::from_secs(300);
pub const START_LIMIT: Duration = Duration::from_secs(300);
/// The first start of Windows does much more, and that of a new domain too.
const WINDOWS_START_LIMIT: Duration = Duration::from_secs(20 * 60);
/// Time in which Windows usually answers after a start. Beyond it, it can be in the menu of its start.
const START_OF_WINDOWS: Duration = Duration::from_secs(60);
/// Time for a machine that the learner had to repair to answer. A system that has lost its labels gives
/// them back to all its files in the first start, and then restarts.
const REPAIRED_LIMIT: Duration = Duration::from_secs(240);
/// How often it is looked at whether a machine that does not answer is still on.
const LOOK: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(500);
/// Seconds that something has to end, if the certification does not say it.
pub const STEP_LIMIT: u64 = 60;
/// Seconds for a machine to begin a record of the programs, which it proves first, or to look for what is
/// in it, which can be a lot.
pub const RECORD_LIMIT: u64 = 60;
/// Time for a system that nobody has prepared to have what it needs.
const SETUP_LIMIT: Duration = Duration::from_secs(180);
/// Time to reach the console of a device that has already started, wherever the learner has left it.
const ENTER_LIMIT: Duration = Duration::from_secs(60);
/// What `boot` says of a device, which does not tell one start from another.
const ON: &str = "on";

#[derive(Clone, Copy)]
pub struct Guest<'a> {
    provider: &'a dyn Provider,
    lab: &'a Lab,
    machine: &'a Machine,
    folder: &'a Path,
    /// What it is asked for, if it is of no use anymore once that is cancelled.
    work: Option<&'a Work<'a>>,
}

/// The console of a device until the learner cancels what is being done in it.
struct Attended<'a> {
    stream: console::Console,
    guest: Guest<'a>,
}

impl Read for Attended<'_> {
    fn read(&mut self, piece: &mut [u8]) -> io::Result<usize> {
        let stopped = |error: Error| io::Error::other(error.to_string());
        self.guest.check().map_err(stopped)?;
        self.stream.read(piece)
    }
}

impl Write for Attended<'_> {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.stream.write(content)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// Reads until a moment. The connection only limits how long each piece takes, and a machine that says
/// something now and then would never end.
struct Until<T> {
    stream: T,
    end: Instant,
}

impl<T: Read> Read for Until<T> {
    fn read(&mut self, piece: &mut [u8]) -> io::Result<usize> {
        match Instant::now() < self.end {
            true => self.stream.read(piece),
            false => Err(io::ErrorKind::TimedOut.into()),
        }
    }
}

impl<'a> Guest<'a> {
    /// `folder` is that of the lab, with the files of the certification.
    pub fn new(
        provider: &'a dyn Provider,
        lab: &'a Lab,
        machine: &'a Machine,
        folder: &'a Path,
    ) -> Self {
        Guest {
            provider,
            lab,
            machine,
            folder,
            work: None,
        }
    }

    /// The same, but whatever it is asked is left halfway as soon as the learner cancels a work. It is
    /// for what is undone then: the machine can go on with it for a while.
    pub fn during(self, work: &'a Work<'a>) -> Self {
        Guest {
            work: Some(work),
            ..self
        }
    }

    fn check(&self) -> Result<()> {
        self.work.map_or(Ok(()), Work::check)
    }

    /// Whether no program of the application can be in it, so it is only reached by its console.
    pub fn is_device(&self) -> bool {
        is_device(self.lab, self.machine)
    }

    fn is_mute(&self) -> bool {
        is_mute(self.lab, self.machine)
    }

    /// Whether nothing prepares its first start.
    pub fn is_plain(&self) -> bool {
        !self.is_container() && plain::is(self.lab, self.machine)
    }

    /// Whether the learner only has its console to enter in it.
    pub fn is_by_console(&self) -> bool {
        self.is_device() || self.is_plain()
    }

    fn image(&self) -> &Value {
        image(self.lab, self.machine)
    }

    fn shell(&self) -> Result<Shell> {
        match self.is_mute() {
            true => Err(Error::new(Code::NotSupported, &self.machine.id)),
            false => Shell::of(self.image(), &self.lab.credentials(&self.machine.id)),
        }
    }

    /// Does something in its console, once it admits commands.
    fn with_console<T>(
        &self,
        shell: &Shell,
        work: impl FnOnce(&mut Console) -> Result<T>,
    ) -> Result<T> {
        let name = &self.machine.name;
        let stream = console::take(self.provider, self.folder, name, device::SILENCE)?;
        let guest = *self;
        let stream = Attended { stream, guest };
        let done = work(&mut Console::new(Box::new(stream), shell));
        self.check()?;
        let id = &self.machine.id;
        done.map_err(|error| {
            let named = Error::new(error.code, format!("{id}: {}", error.detail));
            match error.code {
                Code::Locked | Code::NoAnswer => named.with(json!({ "machines": [id] })),
                _ => named,
            }
        })
    }

    /// Writes some commands in the console of a device.
    fn order(&self, commands: &str, limit: Duration) -> Result<Value> {
        self.with_console(&self.shell()?, |console| {
            console.enter(ENTER_LIMIT)?;
            console.run(commands, limit)
        })
    }

    pub fn ask(&self, request: &Value, content: &[u8]) -> Result<Value> {
        if self.is_device() {
            return Err(Error::new(Code::NotSupported, &self.machine.id));
        }
        let silent = |detail: &dyn std::fmt::Display| self.silent(detail);
        let mut request = request.clone();
        request["size"] = json!(content.len());
        request["secret"] = json!(self.machine.secret);
        let limit = Duration::from_secs(request["timeout"].as_u64().unwrap_or(0));
        let answer = self.say(&request.to_string(), content, limit + PATIENCE)?;
        if answer["missing"] == true {
            let program = agent::linux(self.provider.architecture());
            self.say(
                &format!("install {}", program.len()),
                program,
                INSTALL_LIMIT,
            )?;
            // It is still starting.
            return Err(silent(&"its program has just been put"));
        }
        match answer["error"].as_str() {
            Some(error) => Err(Error::new(
                Code::StepFailed,
                format!("{}: {error}", self.machine.id),
            )),
            None => Ok(answer),
        }
    }

    /// Whether what it was asked is the only thing that failed, so it can still be asked the rest. Its
    /// program can be starting again, by itself or because someone has asked for it, but not if the
    /// machine has gone off.
    fn goes_on_after(&self, error: &Error) -> Result<bool> {
        let start = Instant::now();
        let is_silent = |error: &Error| [Code::NoAnswer, Code::Unreachable].contains(&error.code);
        match error.code {
            Code::StepFailed => Ok(true),
            _ if is_silent(error) => loop {
                self.check()?;
                match self.boot() {
                    Ok(_) => break Ok(true),
                    Err(error) if error.code == Code::Cancelled => break Err(error),
                    Err(error) if !is_silent(&error) => break Ok(false),
                    Err(_) if start.elapsed() > PATIENCE || self.is_off() => break Ok(false),
                    Err(_) => thread::sleep(PAUSE),
                }
            },
            _ => Ok(false),
        }
    }

    /// Whether nothing is going to answer in it until someone turns it on.
    fn is_off(&self) -> bool {
        let name = &self.machine.name;
        let is_on =
            |found: &Found| found.name == *name && matches!(found.power, Power::On | Power::Moving);
        let found = self.provider.list(name);
        found.is_ok_and(|found| !found.machines.iter().any(is_on))
    }

    /// Asks something that changes nothing, and asks it again if the program of the machine has started
    /// again meanwhile, or if the way to its server was cut. What has been waited for in vain would not answer
    /// the second time either.
    fn ask_again<T>(&self, ask: impl Fn() -> Result<T>) -> Result<T> {
        let start = Instant::now();
        let is_cut = |error: &Error| match error.code {
            Code::NoAnswer => start.elapsed() < PATIENCE,
            code => code == Code::Unreachable,
        };
        match ask() {
            Err(error) if is_cut(&error) && self.goes_on_after(&error)? => ask(),
            answer => answer,
        }
    }

    /// The same, but it only fails if nothing else can be asked to the machine. What it returns can also
    /// be a failure, if it is only of what it was asked. A whole start can take longer than one wait. The one of
    /// its server says nothing of the machine, and nobody can grade with it.
    pub fn insist<T>(&self, ask: impl Fn() -> Result<T>) -> Result<Result<T>> {
        match self.ask_again(ask) {
            Err(error) if error.code == Code::Unreachable => Err(error),
            Err(error) if !self.goes_on_after(&error)? => Err(error),
            answer => Ok(answer),
        }
    }

    /// Why a conversation has ended before its end.
    fn broken(&self, error: &io::Error) -> Error {
        match error.kind() {
            io::ErrorKind::HostUnreachable => Error::new(Code::Unreachable, error),
            _ => self.silent(error),
        }
    }

    fn silent(&self, detail: &dyn std::fmt::Display) -> Error {
        Error::new(Code::NoAnswer, format!("{}: {detail}", self.machine.id))
    }

    /// Says a line and what goes with it, and returns what is answered.
    fn say(&self, line: &str, content: &[u8], limit: Duration) -> Result<Value> {
        let key = self.machine.key.as_deref().unwrap_or_default();
        let mut stream = self.provider.connect(key, AGENT_PORT, limit)?;
        let message = [line.as_bytes(), b"\n", content].concat();
        let sent = stream.write_all(&message).and_then(|()| stream.flush());
        sent.map_err(|error| self.broken(&error))?;
        let stream = Until {
            stream,
            end: Instant::now() + limit,
        };
        // Nothing can cut a reading that waits, so it stays behind if nobody wants its answer anymore.
        let (sender, answer) = mpsc::channel();
        thread::spawn(move || {
            let mut answer = String::new();
            // Its program never says more, but the machine could change it.
            let read = BufReader::new(stream.take(agent::ANSWER_LIMIT)).read_line(&mut answer);
            let _ = sender.send(read.map(|_| answer));
        });
        let answer = loop {
            match answer.recv_timeout(PAUSE) {
                Ok(read) => break read.map_err(|error| self.broken(&error))?,
                Err(RecvTimeoutError::Timeout) => self.check()?,
                Err(error) => return Err(self.silent(&error)),
            }
        };
        serde_json::from_str(&answer).map_err(|error| self.silent(&error))
    }

    /// Leaves what it needs in a system that nobody has prepared, as someone in front of it would.
    pub fn set_up(&self, work: &Work, limit: Duration) -> Result<()> {
        let shell = plain::shell(self.image())?;
        let guest = self.during(work);
        let start = Instant::now();
        while let Err(error) = guest.with_console(&shell, |console| console.greet(PATIENCE)) {
            if error.code != Code::NoAnswer || start.elapsed() > limit {
                return Err(error);
            }
            thread::sleep(PAUSE);
        }
        let facts = guest.with_console(&shell, |console| {
            console.enter(ENTER_LIMIT)?;
            let facts = console.run(&plain::order(), SETUP_LIMIT)?;
            console.end()?;
            Ok(facts)
        })?;
        self.expect_success(plain::SCRIPT, &facts)
    }

    /// Identifier of the current start, which changes every time the machine starts.
    pub fn boot(&self) -> Result<String> {
        self.boot_before(Instant::now() + PATIENCE)
    }

    /// The same without waiting for a device beyond a moment. How long the others have to answer does
    /// not depend on their images.
    fn boot_before(&self, end: Instant) -> Result<String> {
        if self.is_mute() {
            return match self.power()? == Some(Power::On) {
                true => Ok(ON.to_string()),
                false => Err(self.silent(&"it is not on")),
            };
        }
        if self.is_device() {
            let greeted = self.with_console(&self.shell()?, |console| {
                console.greet(end.saturating_duration_since(Instant::now()))
            });
            return match greeted {
                // It answers, although nobody else can enter in it.
                Err(error) if error.code != Code::Locked => Err(error),
                _ => Ok(ON.to_string()),
            };
        }
        let answer = self.ask(&json!({ "do": "hello" }), &[])?;
        Ok(answer["boot"].as_str().unwrap_or_default().to_string())
    }

    /// Waits until it answers, in a different start from the one given. If it was turning off, it is
    /// turned on again.
    pub fn wait(&self, work: &Work, previous: Option<&str>) -> Result<()> {
        self.wait_for(work, previous, START_LIMIT)
    }

    /// Time after which a start that does not end is tried again. Windows has none: it takes long because
    /// it has a lot to do, and turning it off then could break it.
    pub fn first_start(&self) -> Option<Duration> {
        self.provider.first_start().filter(|_| !self.is_windows())
    }

    /// Waits until it answers after being turned on. Without `was_off`, it goes on where it was, and
    /// would lose what is in its memory if it were turned off.
    pub fn wait_on(&self, work: &Work, was_off: bool) -> Result<()> {
        match self.first_start().filter(|_| was_off) {
            // The firmware tidies what it keeps every fifty starts or so, and that can take two minutes.
            Some(limit) => self.wait_twice(work, limit * 3 / 2),
            None => self.wait(work, None),
        }
    }

    /// The same for one that the learner had to repair with its console, which has more to do.
    pub fn wait_repaired(&self, work: &Work, was_off: bool) -> Result<()> {
        let limit = self.provider.first_start();
        let limit = limit.map_or(REPAIRED_LIMIT, |limit| limit * 2);
        match self.first_start().filter(|_| was_off) {
            Some(_) => self.wait_twice(work, limit),
            None => self.wait_for(work, None, limit),
        }
    }

    /// If its system does not get to the end, it is turned off and on once, and its disk keeps what the
    /// learner has done. If they have broken it, it does not answer the second time either.
    fn wait_twice(&self, work: &Work, limit: Duration) -> Result<()> {
        match self.wait_for(work, None, limit) {
            Err(error) if error.code == Code::NoAnswer => {
                work.log(&format!("{error}; it is turned off and on"));
                self.turn_again(work, limit)?;
                work.log(&format!("{}: it answers the second time", self.machine.id));
                self.log_last_start(work);
                Ok(())
            }
            result => result,
        }
    }

    pub fn wait_for(&self, work: &Work, previous: Option<&str>, limit: Duration) -> Result<()> {
        let limit = match self.is_windows() {
            true => limit.max(WINDOWS_START_LIMIT),
            false => limit,
        };
        let start = Instant::now();
        let limit = match self.is_device() && !self.is_mute() {
            true => self.shell()?.start,
            false => limit,
        };
        let asked = self.during(work);
        let mut looked = start;
        let mut pressed = start;
        let can_be_in_menu = self.is_windows() && self.provider.has_nosy_firmware();
        loop {
            work.check()?;
            if can_be_in_menu && pressed.elapsed() > START_OF_WINDOWS {
                pressed = Instant::now();
                let _ = self.provider.press(&self.machine.name, Key::Enter);
            }
            if looked.elapsed() > LOOK {
                looked = Instant::now();
                let name = self.machine.name.as_str();
                match self.power()? {
                    Some(Power::Off) => self.provider.start(&[name], !self.lab.offline)?,
                    Some(Power::Moving) => self.provider.check_disk(name)?,
                    _ => {}
                }
            }
            match asked.boot_before((start + limit).min(Instant::now() + PATIENCE)) {
                Err(error) if error.code == Code::Cancelled => return Err(error),
                Ok(boot) if previous != Some(&boot) => return Ok(()),
                Err(error) if start.elapsed() > limit => return Err(error),
                Ok(_) if start.elapsed() > limit => {
                    let detail = format!("{}: it does not restart", self.machine.id);
                    return Err(Error::new(Code::NoAnswer, detail));
                }
                _ => thread::sleep(PAUSE),
            }
        }
    }

    fn power(&self) -> Result<Option<Power>> {
        let name = &self.machine.name;
        let mut found = self.provider.list(name)?.machines.into_iter();
        Ok(found
            .find(|found| found.name == *name)
            .map(|found| found.power))
    }

    /// Cuts its power, turns it on and waits until it answers.
    pub fn turn_again(&self, work: &Work, limit: Duration) -> Result<()> {
        let name = self.machine.name.as_str();
        self.provider.cut_power(name)?;
        self.provider.start(&[name], !self.lab.offline)?;
        self.wait_for(work, None, limit)
    }

    /// Writes down what the machine said in the start before this one. A device does not remember it.
    pub fn log_last_start(&self, work: &Work) {
        if self.is_device() {
            return;
        }
        let command = "journalctl --boot=-1 --no-pager --output=short-monotonic --lines=400";
        let request = json!({ "do": "run", "command": command, "timeout": 30 });
        match self.ask(&request, &[]) {
            Ok(facts) => {
                // What a step was given can be there.
                let _ = work.app.given(self.lab, work);
                work.log(facts["output"].as_str().unwrap_or_default());
            }
            Err(error) => work.log(&error.to_string()),
        }
    }

    /// Runs something that leaves the machine without time to answer.
    pub fn launch(&self, command: &str) -> Result<()> {
        let command = format!("(sleep 0.5; {command}) > /dev/null 2>&1 &");
        self.ask(
            &json!({ "do": "run", "command": command, "timeout": 10 }),
            &[],
        )
        .map(drop)
    }

    /// Asks it to start again, and returns the identifier of the start that ends.
    pub fn launch_restart(&self) -> Result<String> {
        if self.is_device() {
            // The wait turns it on again.
            self.unplug()?;
            return Ok(String::new());
        }
        let boot = self.boot()?;
        // The wait turns on again the one that the environment stops.
        if !self.provider.stop(&self.machine.name)? {
            match self.is_windows() {
                true => self.tell(json!({ "do": "power", "how": "restart" }))?,
                false => self.launch("systemctl reboot")?,
            }
        }
        Ok(boot)
    }

    pub fn launch_stop(&self) -> Result<()> {
        if self.is_device() {
            return self.unplug();
        }
        match self.provider.stop(&self.machine.name)? {
            true => Ok(()),
            false if self.is_windows() => self.tell(json!({ "do": "power", "how": "off" })),
            false => self.launch("systemctl poweroff"),
        }
    }

    fn is_windows(&self) -> bool {
        windows::is(self.lab, self.machine)
    }

    /// Orders something whose answer says nothing.
    fn tell(&self, request: Value) -> Result<()> {
        self.ask(&request, &[]).map(drop)
    }

    /// Turns off a device, which forgets what the learner has not saved. If it has no way to save it, that
    /// is not up to the learner, and it goes on with what it had.
    fn unplug(&self) -> Result<()> {
        let name = &self.machine.name;
        let keeps = self.provider.keeps_memory() || self.is_mute();
        if keeps || !self.shell()?.save.is_empty() {
            return self.provider.cut_power(name);
        }
        self.keep_configuration()?;
        self.provider.expect_configuration(name)?;
        self.provider.cut_power(name)?;
        self.provider.give_configuration(name)
    }

    /// The same when it is the environment that saves it, once what it has is kept: before that, and after it.
    pub fn begin_saving(&self) -> Result<()> {
        match self.shell()?.save.is_empty() {
            true => self.provider.expect_configuration(&self.machine.name),
            false => Ok(()),
        }
    }

    pub fn end_saving(&self) -> Result<()> {
        match self.shell()?.save.is_empty() {
            true => self.provider.give_configuration(&self.machine.name),
            false => Ok(()),
        }
    }

    fn is_container(&self) -> bool {
        self.provider.kind() == Kind::Container
    }

    /// Waits until the first configuration has ended, and prevents it from happening again.
    pub fn settle(&self) -> Result<()> {
        if self.is_by_console() {
            return Ok(());
        }
        if self.is_container() {
            let declared = super::seed::declared(self.lab, self.machine);
            let is_admin = declared["learner-admin"] != false;
            let command = container::welcome(&self.machine.learner, is_admin);
            let request = json!({ "do": "run", "command": command, "timeout": 60 });
            return self.expect_success("learner", &self.ask(&request, &[])?);
        }
        if self.is_windows() {
            // It has started with the hour of this computer as if it were in another place.
            self.set_clock()?;
            let settings = windows::settings(self.lab, self.machine, self.provider).to_string();
            let request =
                json!({ "do": "script", "timeout": 900, "environment": { "SETTINGS": settings } });
            let facts = self.ask(&request, windows::SETTLE.as_bytes())?;
            return self.expect_success("unattend", &facts);
        }
        let command = "cloud-init status --wait --long; code=$?; \
                       touch /etc/cloud/cloud-init.disabled; sync; [ $code -ne 1 ]";
        let facts = self.ask(
            &json!({ "do": "run", "command": command, "timeout": 300 }),
            &[],
        )?;
        self.expect_success("cloud-init", &facts)
    }

    /// When its system stops working, if it says so. It can already have happened.
    pub fn expiry(&self) -> Result<Option<i64>> {
        if !self.is_windows() {
            return Ok(None);
        }
        let request = json!({ "do": "script", "timeout": 60 });
        let facts = self.ask(&request, windows::LICENSE.as_bytes())?;
        self.expect_success("license", &facts)?;
        let said = facts["output"].as_str().unwrap_or_default();
        Ok(said.trim().parse().ok())
    }

    /// Gives what is only its own to a machine that comes from one that was kept: its cards, its keys and
    /// what its program asks for. It has it from its next start. `keys` are those of the learner, the old
    /// one and the new one.
    pub fn renew(&self, old: &Machine, keys: (&str, &str), host: &str, secret: &str) -> Result<()> {
        let hardware = |machine: &Machine| {
            let cards = machine.cards.iter().map(|card| &card.hardware);
            let cards = cards.chain(&machine.internet).cloned();
            cards.collect::<Vec<_>>()
        };
        let cards = hardware(old).into_iter().zip(hardware(self.machine));
        self.tell(json!({
            "do": "renew",
            "cards": cards.collect::<Vec<_>>(),
            "keys": keys,
            "folders": ["/etc", super::seed::folder(), format!("~{}/.ssh", self.machine.learner)],
        }))?;
        for (name, content) in [("host_key", host), ("secret", secret)] {
            let path = format!("{}/{name}", super::seed::folder());
            let request = json!({ "do": "write", "path": path, "mode": "600" });
            self.ask(&request, content.as_bytes())?;
        }
        Ok(())
    }

    /// Whether it can record the programs that the learner uses. The machines of old versions cannot.
    pub fn can_record(&self) -> Result<bool> {
        if self.is_device() {
            return Ok(false);
        }
        let known = self.ask_again(|| self.ask(&json!({ "do": "hello" }), &[]))?;
        Ok(known["records"] == true)
    }

    /// Puts the program of this version in a machine that was made with another one.
    fn update(&self) -> Result<()> {
        let is_current = || {
            let known = self.ask(&json!({ "do": "hello" }), &[]);
            known.map(|known| known["version"] == agent::VERSION)
        };
        if self.is_windows() || self.is_container() || is_current()? {
            return Ok(());
        }
        let new = format!("{}.new", agent::path());
        let (channel, lease) = (self.provider.channel(), self.provider.lease());
        let service = agent::own_service(channel, lease);
        let program = agent::linux(self.provider.architecture());
        let unit = format!("/etc/systemd/system/{}", agent::unit());
        for (path, mode, content) in [(&new, "755", program), (&unit, "644", service.as_bytes())] {
            self.ask(
                &json!({ "do": "write", "path": path, "mode": mode }),
                content,
            )?;
        }
        self.launch(&agent::replace(&new))?;
        let start = Instant::now();
        while !is_current().unwrap_or(false) {
            if start.elapsed() > PATIENCE {
                return Err(self.silent(&"its program is not the one of this version"));
            }
            thread::sleep(PAUSE);
        }
        Ok(())
    }

    /// Begins a new record of the uses of some programs, or deletes the one that there is if there are none.
    pub fn record(&self, programs: &BTreeSet<String>) -> Result<()> {
        if self.is_device() {
            return Ok(());
        }
        let programs = (!programs.is_empty()).then_some(programs);
        if programs.is_some() {
            self.update()?;
        } else if !self.can_record()? {
            return Ok(());
        }
        let learner = &self.machine.learner;
        let request = json!({
            "do": "record", "programs": programs, "learner": learner, "timeout": RECORD_LIMIT
        });
        self.ask(&request, &[]).map(drop)
    }

    /// Ends the sessions of the learner and does not let new ones begin.
    pub fn close_access(&self) -> Result<()> {
        if self.is_by_console() {
            return Ok(console::close(self.folder, &self.machine.name)?);
        }
        self.change_access("closed", super::seed::close_access)
    }

    /// Lets the learner enter again.
    pub fn open_access(&self) -> Result<()> {
        if self.is_by_console() {
            return Ok(console::open(self.folder, &self.machine.name)?);
        }
        self.change_access("open", super::seed::open_access)
    }

    /// Leaves its start in sight in its serial port.
    pub fn show_start(&self) -> Result<()> {
        let request = json!({ "do": "script", "timeout": 120 });
        let facts = self.ask(&request, super::seed::CONSOLE.as_bytes())?;
        self.expect_success("console", &facts)
    }

    /// Does not let the learner enter until it is ready.
    pub fn hold_access(&self) -> Result<()> {
        if self.is_by_console() {
            return self.close_access();
        }
        self.change_access("held", super::seed::hold_access)
    }

    pub fn give_access(&self) -> Result<()> {
        if self.is_by_console() {
            return self.open_access();
        }
        self.change_access("open", super::seed::give_access)
    }

    /// `command` does it in Linux.
    fn change_access(&self, state: &str, command: fn() -> String) -> Result<()> {
        if self.is_windows() {
            return self.tell(json!({ "do": "access", "state": state }));
        }
        let request = json!({ "do": "run", "command": command(), "timeout": 60 });
        self.expect_success("access", &self.ask(&request, &[])?)
    }

    /// Waits until it has a way to the internet, whether or not this computer has it now.
    pub fn wait_internet(&self) -> Result<()> {
        if self.is_container() || self.is_device() {
            // It has it from the beginning, or it is what the exercise asks for.
            return Ok(());
        }
        let command = match self.is_windows() {
            true => {
                "while (-not (Get-NetRoute 0.0.0.0/0 -ErrorAction SilentlyContinue)) { Start-Sleep 1 }"
            }
            false => "until ip route show default | grep -q .; do sleep 0.5; done",
        };
        let facts = self.ask(
            &json!({ "do": "run", "command": command, "timeout": 60 }),
            &[],
        )?;
        self.expect_success("internet", &facts)
    }

    /// Waits until its cards stop losing their connection.
    pub fn wait_links(&self) -> Result<()> {
        if self.is_device() {
            return Ok(());
        }
        if self.is_windows() {
            // It does not notice what happens to them when it starts.
            return Ok(());
        }
        self.update()?;
        self.tell(json!({ "do": "links", "timeout": 60 }))
    }

    /// Puts its clock right, which stopped while the machine was saved.
    pub fn set_clock(&self) -> Result<()> {
        if self.is_device() {
            return Ok(());
        }
        if self.is_windows() {
            return self.tell(json!({ "do": "clock", "now": crate::paths::now() }));
        }
        let command = format!("date -u -s @{}", crate::paths::now());
        let request = json!({ "do": "run", "command": command, "timeout": 10 });
        self.expect_success("date", &self.ask(&request, &[])?)
    }

    /// Memory in MiB that it could do without now.
    pub fn unused_memory(&self) -> Result<u64> {
        if self.is_windows() {
            let facts = self.ask(&json!({ "do": "memory" }), &[])?;
            return Ok(facts["available-mib"].as_u64().unwrap_or(0));
        }
        let command = match self.is_container() {
            true => container::UNUSED_MEMORY,
            false => "awk '/^MemAvailable/ { print int($2 / 1024) }' /proc/meminfo",
        };
        let facts = self.ask(
            &json!({ "do": "run", "command": command, "timeout": 5 }),
            &[],
        )?;
        let amount = facts["output"].as_str().unwrap_or_default().trim().parse();
        amount.map_err(|error| Error::new(Code::NoAnswer, error))
    }

    /// Writes everything on its disk, so that it does not depend on what is in its memory.
    pub fn sync(&self) -> Result<()> {
        if self.is_device() {
            // With its memory, it goes on as it was, saved or not.
            return match self.provider.keeps_memory() || self.is_mute() {
                true => Ok(()),
                false => self.keep_configuration(),
            };
        }
        if self.is_windows() {
            return self.tell(json!({ "do": "sync" }));
        }
        let facts = self.ask(
            &json!({ "do": "run", "command": "sync", "timeout": 60 }),
            &[],
        )?;
        self.expect_success("sync", &facts)
    }

    /// Keeps what a device has now, in it and in the environment.
    fn keep_configuration(&self) -> Result<()> {
        let shell = self.shell()?;
        let is_in_exam = self.lab.exam.is_some();
        let mut before = None;
        let facts = self.with_console(&shell, |console| {
            console.enter(ENTER_LIMIT)?;
            // An exam can ask that what the learner has not saved is lost.
            if is_in_exam && !shell.saved.is_empty() {
                let facts = console.run_twice(&shell.saved, PATIENCE)?;
                // It is wrong when it has nothing.
                let written = facts["output"].as_str().filter(|_| facts["code"] == 0);
                before = Some(written.unwrap_or_default().to_string());
            }
            let saved = console.run(&shell.save.join("\n"), PATIENCE)?;
            match saved["code"] == 0 {
                true => console.run_twice(&shell.configuration, PATIENCE),
                false => Ok(saved),
            }
        })?;
        self.expect_success("save", &facts)?;
        let configuration = facts["output"].as_str().unwrap_or_default();
        self.provider
            .keep_configuration(&self.machine.name, configuration, before.as_deref())
    }

    fn expect_success(&self, what: &str, facts: &Value) -> Result<()> {
        if facts["code"] == 0 {
            return Ok(());
        }
        let text = |name: &str| facts[name].as_str().unwrap_or_default().trim().to_string();
        let code = match facts["code"].as_i64() {
            Some(code) => format!("exit code {code}"),
            None => "out of time".to_string(),
        };
        let ended = format!("{}: {what}: {code}", self.machine.id);
        let detail = format!("{ended}\n{}\n{}", text("output"), text("errors"));
        // For whoever tells it to the learner, who only wants what comes after the command.
        let facts = json!({ "code": facts["code"], "said-from": ended.len() });
        Err(Error::new(Code::StepFailed, detail.trim()).with(facts))
    }

    /// Runs a step of the certification, already filled.
    pub fn step(&self, step: &Value, values: &Values, given: &[Given]) -> Result<()> {
        let text = |name: &str| step[name].as_str().unwrap_or_default();
        if !step["file"].is_null() {
            let mut content = self.material(text("file"))?;
            if step["substitute"] == true {
                let mut written = String::from_utf8(content)
                    .map(Value::String)
                    .map_err(|error| Error::new(Code::StepFailed, error))?;
                fill_with(&mut written, &self.lab.lookup(values));
                content = written.as_str().unwrap_or_default().into();
            }
            // The administrator writes it anyway, because it can be where the learner cannot.
            let owner = match step["as-learner"] == true && step["owner"].is_null() {
                true => &json!(self.machine.learner),
                false => &step["owner"],
            };
            let request =
                json!({ "do": "write", "path": step["to"], "mode": step["mode"], "owner": owner });
            return self.ask(&request, &content).map(drop);
        }
        let facts = self.run(step, values, given)?;
        let what = if step["run"].is_null() {
            "script"
        } else {
            "run"
        };
        let ended = self.expect_success(text(what), &facts);
        ended.map_err(|mut error| {
            error.facts["timeout-seconds"] = step["timeout-seconds"].clone();
            error
        })
    }

    /// Runs the command or the script of a step or a check, already filled, and returns what happened.
    pub fn run(&self, action: &Value, values: &Values, given: &[Given]) -> Result<Value> {
        if self.is_device() {
            let limit = action["timeout-seconds"].as_u64().unwrap_or(STEP_LIMIT);
            let commands = action["run"].as_str();
            let commands = commands.ok_or_else(|| Error::new(Code::NotSupported, "script"))?;
            return self.order(commands, Duration::from_secs(limit));
        }
        let mut environment = json!({});
        for own in given {
            environment[variable("learner", &own.id)] = json!(own.value.reveal());
        }
        let mut request = json!({
            "do": "run",
            "command": action["run"],
            "timeout": action["timeout-seconds"].as_u64().unwrap_or(STEP_LIMIT),
        });
        if action["as-learner"] == true {
            request["user"] = json!(self.machine.learner);
            request["password"] = json!(self.machine.password);
        }
        let Some(script) = action["script"].as_str() else {
            request["environment"] = environment;
            return self.ask(&request, &[]);
        };
        request["do"] = json!("script");
        for (name, value) in values {
            environment[variable("var", name)] = json!(value);
        }
        for (name, value) in action["parameters"].as_object().into_iter().flatten() {
            let text = value.as_str().map_or(value.to_string(), str::to_string);
            environment[variable("param", name)] = json!(text);
        }
        for machine in &self.lab.machines {
            let lookup = self.lab.lookup(values);
            for (part, placeholder) in [
                ("address", Placeholder::MachineAddress(&machine.id)),
                ("mac", Placeholder::MachineHardware(&machine.id)),
            ] {
                if let Some(value) = lookup(placeholder) {
                    let name = format!("{}-{part}", machine.id);
                    environment[variable("machine", &name)] = json!(value);
                }
            }
        }
        request["environment"] = environment;
        self.ask(&request, &as_read(script, self.material(script)?))
    }

    fn material(&self, path: &str) -> Result<Vec<u8>> {
        Ok(std::fs::read(self.folder.join(path))?)
    }
}

/// What a machine reads of a script. In Linux, the `\r` of one that was written in Windows would be a part of
/// each one of its orders.
fn as_read(path: &str, content: Vec<u8>) -> Vec<u8> {
    if !path.ends_with(".sh") {
        return content;
    }
    let lines = content.split_inclusive(|byte| *byte == b'\n');
    let lines = lines.flat_map(|line| match line.strip_suffix(b"\r\n") {
        Some(line) => [line, b"\n"],
        None => [line, b""],
    });
    lines.flatten().copied().collect()
}

/// The image of a machine, as the certification describes it.
pub fn image<'a>(lab: &'a Lab, machine: &Machine) -> &'a Value {
    let declared = super::seed::declared(lab, machine);
    &lab.content["images"][declared["image"].as_str().unwrap_or_default()]
}

/// Whether a machine is only reached by its console.
pub fn is_device(lab: &Lab, machine: &Machine) -> bool {
    device::is_device(image(lab, machine))
}

/// Whether it can have other machines inside.
pub fn is_nested(lab: &Lab, machine: &Machine) -> bool {
    super::seed::declared(lab, machine)["nested-virtualization"] == true
}

/// Whether the learner only has the console of a machine to enter in it, if it is not a container.
pub fn is_by_console(lab: &Lab, machine: &Machine) -> bool {
    is_device(lab, machine) || plain::is(lab, machine)
}

/// Whether its image does not say how to talk with it. Only the learner knows how it is inside.
pub fn is_mute(lab: &Lab, machine: &Machine) -> bool {
    images::is_mute(image(lab, machine))
}

/// Whether nobody but the learner talks with a machine.
pub fn is_unattended(lab: &Lab, machine: &Machine) -> bool {
    machine.is_empty || is_mute(lab, machine)
}

/// How the disk of a machine starts. An empty one admits any system.
pub fn firmware(lab: &Lab, machine: &Machine) -> Firmware {
    let image = image(lab, machine);
    match image["firmware"].as_str() {
        Some("bios") => Firmware::Bios,
        _ if machine.is_empty || image["os"] == "other" => Firmware::Any,
        _ => Firmware::Signed,
    }
}

/// Whether a machine only keeps what its console says of it.
pub fn is_forgetful(provider: &dyn Provider, lab: &Lab, machine: &Machine) -> bool {
    !provider.keeps_memory() && Shell::is_in(image(lab, machine))
}

fn variable(scope: &str, name: &str) -> String {
    format!("{scope}_{name}").to_uppercase().replace('-', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_for_linux_can_be_written_in_windows() {
        let written = b"#!/bin/sh\r\nif true; then\r\n  printf 'a\rb'\r\nfi";
        let read = b"#!/bin/sh\nif true; then\n  printf 'a\rb'\nfi";
        assert_eq!(as_read("scripts/one.sh", written.to_vec()), read);
        assert_eq!(as_read("scripts/one.sh", read.to_vec()), read);
        // Windows reads them as they are, and one of its scripts can have a signature.
        assert_eq!(as_read("scripts/one.ps1", written.to_vec()), written);
    }

    #[test]
    fn a_machine_that_never_ends_its_answer_is_left() {
        struct Drip;
        impl Read for Drip {
            fn read(&mut self, piece: &mut [u8]) -> io::Result<usize> {
                thread::sleep(Duration::from_millis(5));
                piece[0] = b'x';
                Ok(1)
            }
        }
        let end = Instant::now() + Duration::from_millis(50);
        let read = BufReader::new(Until { stream: Drip, end }).read_line(&mut String::new());
        assert_eq!(read.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
