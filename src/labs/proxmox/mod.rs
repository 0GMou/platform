//! Machines in a server of Proxmox VE of the learner. Everything is asked to its interface, with a key
//! that can only touch what is of the labs, and nothing is made in it outside of them. It was prepared
//! once with `guest/proxmox.sh`.

mod console;
pub mod server;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use standard::certification::list;

use super::disk::Format;
use super::lab::{self, mark, written_hardware};
use super::line::{self, Line};
use super::provider::{
    Capacity, Channel, Found, Installer, Inventory, NewMachine, Outside, Power, Provider, Stream,
};
use crate::client::{Fingerprint, Trust, encode};
use crate::connections::Connections;
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, random_bytes, write_synced};
use crate::system::package;
use server::{Address, Server, is_gone, name, volume};

pub const NAME: &str = "proxmox";
/// What prepares a server, or leaves it as it was.
const SCRIPT: &str = include_str!("../../../guest/proxmox.sh");
/// Networks of the server, as that file makes them.
const INSIDE: &str = "labs";
const OUTSIDE: &str = "labsout";
const MIB: u64 = 1024 * 1024;
/// Numbers that a network can have inside the one of the labs.
const NUMBERS: std::ops::RangeInclusive<u32> = 2..=4094;
/// Nothing is paid for it, and what is in the memory of a machine that turns off is lost.
const LEASE: Duration = Duration::from_secs(4 * 60 * 60);
/// Extension of the file that says where an image is in the server.
const RECORD: &str = "proxmox";
/// Extension of the file with the number of a network, and of the one with that of a machine.
const NETWORK: &str = "network";
const NUMBER: &str = "number";
/// How the name of a machine that is an image begins.
const INSTALLED: &str = "installed-";
const START: &str = "status/start";
const STOP: &str = "status/stop";
const SHUTDOWN: &str = "status/shutdown";
const TO_DISK: server::Fields = &[("todisk", "1")];
/// How long it waits for what the server was already doing with a machine.
const SETTLE_LIMIT: Duration = Duration::from_secs(3 * 60);
/// How long the server can fail to list its machines because one of them has just gone.
const LIST_LIMIT: Duration = Duration::from_secs(10);
/// How long the system of a machine can take to turn it off.
const STOP_LIMIT: Duration = Duration::from_secs(60);

pub struct Proxmox {
    root: PathBuf,
    labs: PathBuf,
    /// The application itself, which also takes the terminal of the learner to a machine.
    program: PathBuf,
    connections: Arc<Connections>,
    /// The server in which it has entered, and with which settings.
    server: Mutex<Option<(Value, Arc<Server>)>>,
    /// Numbers of machines and networks are chosen by one at a time.
    turn: Mutex<()>,
}

/// The agent of a machine, through the server that has it.
struct Agent {
    server: Arc<Server>,
    path: String,
}

impl line::Carrier for Agent {
    fn run(&self, command: &[&str], content: Option<&str>) -> Result<()> {
        let mut fields: Vec<_> = command.iter().map(|part| ("command", *part)).collect();
        fields.extend(content.map(|content| ("input-data", content)));
        let path = format!("{}/exec", self.path);
        self.server.ask("POST", &path, &fields).map(drop)
    }

    fn state(&self, number: &str) -> Result<(bool, String)> {
        let path = format!("{}/exec-status", self.path);
        let answer = self.server.ask("GET", &path, &[("pid", number)])?;
        let is_over = answer["exited"] == 1 || answer["exited"] == true;
        let content = answer["out-data"].as_str().unwrap_or_default();
        Ok((is_over, content.to_string()))
    }
}

/// A machine as the server describes it.
#[derive(Clone)]
struct Machine {
    number: u64,
    name: String,
    power: Power,
    /// Its memory was kept while it was frozen, and the server cannot make it go on from there.
    is_stuck: bool,
    /// The server gave up while it made it go on. It works, but the server does not let anything be
    /// done with it, not even turning it off.
    is_locked: bool,
    memory_mib: u64,
    used_mib: u64,
}

impl Machine {
    fn path(&self, rest: &str) -> String {
        format!("qemu/{}/{rest}", self.number)
    }

    /// Only whoever has the server can take the lock away.
    fn lock_error(&self) -> Error {
        let detail = format!("{}: qm unlock {}", self.name, self.number);
        Error::new(Code::ProxmoxLock, detail)
    }
}

/// How the server is told what every machine has, and what makes this one different.
struct Hardware<'a> {
    name: &'a str,
    is_windows: bool,
    /// Whether it can have machines inside.
    is_nested: bool,
    processors: u64,
    memory_mib: u64,
    memory_limit_mib: u64,
}

impl Hardware<'_> {
    /// Windows only has drivers for what any computer could have.
    fn fields(&self) -> Vec<(String, String)> {
        let storage = name();
        let (system, balloon) = match self.is_windows {
            true => ("win11", 0),
            false => ("l26", self.memory_mib),
        };
        // In a domain, Windows would protect its keys with a hypervisor of its own, and its start does not
        // end inside another machine. The servers before 9.1 do not have this name.
        let processor = match self.is_windows && !self.is_nested {
            true => "host,flags=-nested-virt",
            false => "host",
        };
        let fields = [
            ("name", self.name.to_string()),
            ("pool", storage.into()),
            ("ostype", system.into()),
            ("machine", "q35".into()),
            ("bios", "ovmf".into()),
            ("cpu", processor.into()),
            ("cores", self.processors.to_string()),
            ("memory", self.memory_limit_mib.to_string()),
            ("balloon", balloon.to_string()),
            // The application decides the memory of each machine, and not the server.
            ("shares", "0".into()),
            ("scsihw", "virtio-scsi-pci".into()),
            (
                "efidisk0",
                format!("{storage}:1,format=qcow2,efitype=4m,pre-enrolled-keys=0"),
            ),
            ("serial0", "socket".into()),
            ("vmstatestorage", storage.into()),
        ];
        let fields = fields.into_iter();
        fields
            .map(|(name, value)| (name.to_string(), value))
            .collect()
    }
}

/// Where the disks of a machine are. The first one has its system.
fn bus(is_windows: bool) -> &'static str {
    match is_windows {
        true => "sata",
        false => "scsi",
    }
}

/// The disk of the system of a machine, by the name that it has in its settings.
fn system_disk(settings: &Value) -> Option<(&'static str, &str)> {
    let mut disks = ["sata0", "scsi0"].into_iter();
    disks.find_map(|disk| Some((disk, settings[disk].as_str()?)))
}

fn borrowed(fields: &[(String, String)]) -> Vec<(&str, &str)> {
    let fields = fields.iter();
    fields
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// The disc of the learner, while a system is installed.
fn installer_disc(machine: &str) -> String {
    format!("{machine}-disc.iso")
}

/// Name of the machine that keeps an installed system. The server only makes new machines from its disk,
/// so it is never deleted nor turned on. It does not begin as those of the labs, which are not to be kept.
fn installed_name(image: &str) -> String {
    format!("{INSTALLED}{}-{}", name(), &image[..image.len().min(16)])
}

/// The text to paste in the server, to prepare it or to leave it as it was.
pub fn script(action: &str) -> String {
    let script = SCRIPT.replace("@action@", action);
    script.replace("@name@", name())
}

/// Tries to enter with what the learner has written, and returns what to keep. If the system does not
/// trust the certificate of the server, the learner has to have compared it before.
pub fn try_settings(written: &Value) -> Result<(Value, crate::system::keys::Secret)> {
    let text = |name: &str| written[name].as_str().unwrap_or_default().trim();
    let url = server::parse_address(text("address"))?;
    let token = text("token");
    let is_token = token
        .split_once('!')
        .is_some_and(|(user, token)| user.contains('@') && !token.is_empty());
    let is_plain = |text: &str| text.chars().all(|c| c.is_ascii_graphic());
    if !is_token || !is_plain(token) || token.contains('=') {
        return Err(Error::new(Code::InvalidRequest, "token"));
    }
    if text("key").is_empty() || !is_plain(text("key")) {
        return Err(Error::new(Code::InvalidRequest, "key"));
    }
    let trust = match (Server::unknown_certificate(&url)?, text("fingerprint")) {
        (None, _) => Trust::System,
        (Some(shown), accepted) if Fingerprint::parse(accepted) == Some(shown) => {
            Trust::Exact(shown)
        }
        (Some(shown), _) => {
            let error = Error::new(Code::UnknownCertificate, shown);
            return Err(error.with(serde_json::json!({ "fingerprint": shown.to_string() })));
        }
    };
    let settings = serde_json::json!({
        "address": url,
        "token": token,
        "fingerprint": match &trust {
            Trust::System => None,
            Trust::Exact(shown) => Some(shown.to_string()),
        },
    });
    let key = crate::system::keys::Secret::new(text("key"));
    Server::enter(address(&settings)?, key.clone())?;
    Ok((settings, key))
}

fn address(settings: &Value) -> Result<Address> {
    let text = |name: &str| settings[name].as_str().unwrap_or_default().to_string();
    let trust = match settings["fingerprint"].as_str() {
        None => Trust::System,
        Some(written) => {
            let shown = Fingerprint::parse(written);
            Trust::Exact(shown.ok_or_else(|| Error::new(Code::UnknownCertificate, written))?)
        }
    };
    Ok(Address {
        url: text("address"),
        token: text("token"),
        trust,
    })
}

/// The address of a machine in the network that goes to the internet, which has room for all.
fn outside(hardware: &str) -> [u8; 4] {
    let part = |at: usize| u8::from_str_radix(hardware.get(at..at + 2).unwrap_or("1"), 16);
    let (high, low) = (part(8).unwrap_or(1), part(10).unwrap_or(1));
    // The first ones are of the server, and the last one is for all of them.
    [172, 29, high.clamp(1, 254), low]
}

/// The points of the server cannot begin with a digit.
fn point_name(point: &str) -> String {
    format!("p{point}")
}

impl Proxmox {
    pub fn new(paths: &Paths, connections: Arc<Connections>) -> Self {
        let own = package::program();
        Proxmox::with_program(paths, connections, own)
    }

    pub fn with_program(paths: &Paths, connections: Arc<Connections>, program: PathBuf) -> Self {
        Proxmox {
            root: paths.data.parent().unwrap_or(&paths.data).to_path_buf(),
            labs: paths.labs.clone(),
            program,
            connections,
            server: Mutex::default(),
            turn: Mutex::default(),
        }
    }

    fn server(&self) -> Result<Arc<Server>> {
        let settings = self.connections.settings(NAME);
        let settings = settings.ok_or_else(|| Error::new(Code::NoConnection, NAME))?;
        let mut known = self
            .server
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if let Some((used, server)) = &*known
            && *used == settings
        {
            return Ok(server.clone());
        }
        let server = Server::enter(address(&settings)?, self.connections.key(NAME)?)?;
        let server = Arc::new(server);
        *known = Some((settings, server.clone()));
        Ok(server)
    }

    /// Machines whose name starts like this. The key only sees those of the labs.
    fn machines(server: &Server, prefix: &str) -> Result<Vec<Machine>> {
        let start = Instant::now();
        let found = loop {
            match server.ask("GET", "qemu", &[("full", "1")]) {
                // Another one was being deleted while the server looked at them.
                Err(error) if is_gone(&error) && start.elapsed() < LIST_LIMIT => {
                    thread::sleep(Duration::from_millis(200));
                }
                found => break found?,
            }
        };
        let number = |value: &Value| value.as_u64().unwrap_or(0);
        let found = list(&found).iter().map(|facts| Machine {
            number: number(&facts["vmid"]),
            name: facts["name"].as_str().unwrap_or_default().to_string(),
            power: power(facts),
            is_stuck: facts["qmpstatus"] == "finish-migrate",
            is_locked: facts["status"] == "running" && facts["lock"] == "suspended",
            memory_mib: match number(&facts["balloon_min"]) {
                0 => number(&facts["maxmem"]) / MIB,
                own => own / MIB,
            },
            // What the system inside says that it uses is less than what it has already taken.
            used_mib: number(&facts["memhost"]).max(number(&facts["mem"])) / MIB,
        });
        Ok(found
            .filter(|machine| machine.name.starts_with(prefix))
            .collect())
    }

    fn find_all(server: &Server, names: &[&str]) -> Result<Vec<Machine>> {
        let mut is_sure = false;
        loop {
            let mut found = Self::machines(server, &mark())?;
            let find = |name: &&str| {
                let at = found.iter().position(|machine| machine.name == **name);
                let at = at.ok_or_else(|| Error::new(Code::MissingMachine, name))?;
                Ok(found.swap_remove(at))
            };
            let found: Vec<Machine> = names.iter().map(find).collect::<Result<_>>()?;
            let numbers: Vec<_> = found.iter().map(|machine| machine.number).collect();
            if Self::settle(server, &numbers)? {
                // How they were could have changed.
                is_sure = false;
                continue;
            }
            let is_halfway = |machine: &Machine| machine.is_locked || machine.is_stuck;
            if !is_sure && found.iter().any(is_halfway) {
                // The server could have ended with them just before it was asked what it was doing.
                is_sure = true;
                continue;
            }
            if let Some(locked) = found.iter().find(|machine| machine.is_locked) {
                return Err(locked.lock_error());
            }
            // The application could have ended while it kept a point of several machines.
            let stuck = found.iter().filter(|machine| machine.is_stuck);
            let stuck: Vec<_> = stuck.cloned().collect();
            if stuck.is_empty() {
                return Ok(found);
            }
            Self::run_all(server, &stuck, "status/suspend", TO_DISK)?;
        }
    }

    /// Waits until the server has ended what it was doing with some machines, such as what an
    /// application that was killed asked for. Says whether it was doing anything.
    fn settle(server: &Server, numbers: &[u64]) -> Result<bool> {
        let start = Instant::now();
        let mut was_busy = false;
        loop {
            let doing = server.ask("GET", "tasks", &[("source", "active")])?;
            let is_own = |task: &&Value| {
                let number = task["id"].as_str().and_then(|id| id.parse().ok());
                // Whoever looks at its serial port can stay for as long as they want.
                let is_seen = task["type"] == "vncproxy";
                // One that has ended can still be in the list.
                !is_seen
                    && task["endtime"].is_null()
                    && number.is_some_and(|number| numbers.contains(&number))
            };
            let Some(task) = list(&doing).iter().find(is_own) else {
                return Ok(was_busy);
            };
            if start.elapsed() > SETTLE_LIMIT {
                return Err(Error::new(Code::Hypervisor, &task["upid"]));
            }
            was_busy = true;
            thread::sleep(Duration::from_millis(500));
        }
    }

    fn find(server: &Server, name: &str) -> Result<Machine> {
        Ok(Self::find_all(server, &[name])?.remove(0))
    }

    /// Asks the same for several machines at once, and waits for all of them.
    fn run_all(
        server: &Server,
        machines: &[Machine],
        path: &str,
        fields: server::Fields,
    ) -> Result<()> {
        if path == START || path.ends_with("rollback") {
            server.let_clean();
        }
        let paths: Vec<_> = machines.iter().map(|machine| machine.path(path)).collect();
        let done = server.run_all("POST", &paths, fields);
        if path == STOP || fields == TO_DISK {
            server.note_off();
        }
        // One that fails does not leave the others halfway.
        let done = machines.iter().zip(done).map(|(machine, done)| {
            // What an application that was killed asked for could have begun after looking.
            let is_on = |error: &Error| path == START && error.detail.contains("already running");
            if done.as_ref().is_err_and(is_on) {
                return Ok(());
            }
            done.map_err(|error| Error {
                detail: format!("{}: {}", machine.name, error.detail),
                ..error
            })
        });
        done.collect::<Vec<_>>().into_iter().collect()
    }

    fn configure(server: &Server, machine: &Machine, fields: server::Fields) -> Result<()> {
        server.run("PUT", &machine.path("config"), fields)
    }

    fn settings(server: &Server, machine: &Machine) -> Result<Value> {
        // Those that it has now, and not those that wait for the next start.
        server.ask("GET", &machine.path("config"), &[("current", "1")])
    }

    /// Plugs or unplugs the card that goes to the internet.
    fn connect_outside(server: &Server, machine: &Machine, on: bool) -> Result<()> {
        let settings = Self::settings(server, machine)?;
        for (name, card) in settings.as_object().into_iter().flatten() {
            let card = card.as_str().unwrap_or_default();
            let leads_outside = card
                .split(',')
                .any(|part| part == format!("bridge={OUTSIDE}"));
            if !name.starts_with("net") || !leads_outside {
                continue;
            }
            let parts = card
                .split(',')
                .filter(|part| !part.starts_with("link_down"));
            let mut wanted: Vec<_> = parts.collect();
            if !on {
                wanted.push("link_down=1");
            }
            let wanted = wanted.join(",");
            if wanted != card {
                Self::configure(server, machine, &[(name, &wanted)])?;
            }
        }
        Ok(())
    }

    /// Does something for which the machines cannot be saved, and leaves them as they were.
    fn awake(
        server: &Server,
        machines: &[Machine],
        work: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let saved: Vec<Machine> = machines
            .iter()
            .filter(|machine| machine.power == Power::Saved)
            .cloned()
            .collect();
        if saved.is_empty() {
            return work();
        }
        Self::run_all(server, &saved, START, &[])?;
        let done = work();
        Self::save_all(server, &saved)?;
        done
    }

    fn save_all(server: &Server, machines: &[Machine]) -> Result<()> {
        // Frozen all at once, none notices that another one is no longer there.
        Self::run_all(server, machines, "status/suspend", &[])?;
        Self::run_all(server, machines, "status/suspend", TO_DISK)
    }

    /// Makes a point of several machines that are on. The server keeps each one when it ends copying
    /// it, and what one of them had already received from another one would be missing in the other.
    /// Frozen before, all of them are kept as they were at the same time.
    fn add_common_point(
        server: &Server,
        machines: &[Machine],
        fields: server::Fields,
    ) -> Result<()> {
        Self::run_all(server, machines, "status/suspend", &[])?;
        let done = Self::run_all(server, machines, "snapshot", fields);
        let names: Vec<_> = machines.iter().map(|one| one.name.as_str()).collect();
        // It takes them out of where the server leaves them, whether or not there is a point.
        let machines = Self::find_all(server, &names)?;
        Self::go_on(server, &machines)?;
        done
    }

    /// Makes machines that are saved or frozen go on where they were.
    fn go_on(server: &Server, machines: &[Machine]) -> Result<()> {
        let those = |power: Power| -> Vec<Machine> {
            let those = machines.iter().filter(|machine| machine.power == power);
            those.cloned().collect()
        };
        Self::run_all(server, &those(Power::Saved), START, &[])?;
        Self::run_all(server, &those(Power::Moving), "status/resume", &[])
    }

    /// Numbers of the networks that are being used, or are going to be.
    fn used_numbers(&self, server: &Server) -> Result<BTreeSet<u32>> {
        let mut used = BTreeSet::new();
        for lab in fs::read_dir(&self.labs)?.flatten() {
            for file in fs::read_dir(lab.path()).into_iter().flatten().flatten() {
                if file.path().extension().is_some_and(|kind| kind == NETWORK) {
                    let written = fs::read_to_string(file.path()).unwrap_or_default();
                    used.extend(written.parse::<u32>());
                }
            }
        }
        // Another computer can have labs in the same server.
        for machine in Self::machines(server, &mark())? {
            let settings = Self::settings(server, &machine)?;
            let cards = settings.as_object().into_iter().flatten();
            let parts = cards
                .filter(|(name, _)| name.starts_with("net"))
                .flat_map(|(_, card)| card.as_str().unwrap_or_default().split(','));
            used.extend(parts.filter_map(|part| part.strip_prefix("tag=")?.parse::<u32>().ok()));
        }
        Ok(used)
    }

    /// The first number that nothing has.
    fn next_number(server: &Server) -> Result<String> {
        Ok(match server.get("/cluster/nextid")? {
            Value::String(number) => number,
            number => number.to_string(),
        })
    }

    /// Turns off a machine that the server does not let turn off: its own system does it.
    fn ask_to_stop(server: &Server, machine: &Machine) -> Result<()> {
        let start = Instant::now();
        let _ = server.ask("POST", &machine.path("agent/shutdown"), &[]);
        loop {
            let now = Self::machines(server, &machine.name)?;
            if !now
                .iter()
                .any(|now| now.number == machine.number && now.is_locked)
            {
                server.note_off();
                return Ok(());
            }
            if start.elapsed() > STOP_LIMIT {
                return Err(machine.lock_error());
            }
            thread::sleep(Duration::from_secs(1));
        }
    }

    /// Makes a machine with a number that nothing else has.
    fn make(&self, server: &Server, record: &Path, fields: server::Fields) -> Result<u64> {
        let _turn = self
            .turn
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let mut tries = 0;
        loop {
            let number = Self::next_number(server)?;
            // Written before it exists, there is always a way to find it.
            write_synced(record, number.as_bytes())?;
            let own = [&[("vmid", number.as_str())], fields].concat();
            tries += 1;
            match server.run("POST", "qemu", &own) {
                Ok(()) => return Ok(number.parse().unwrap_or(0)),
                // Someone else has taken it in the meantime.
                Err(error) if error.detail.contains("already exists") && tries < 10 => {}
                // The key has no permission over a machine that is not of the labs yet.
                Err(error)
                    if error.code == Code::NoProxmoxPermission
                        && tries < 10
                        && Self::next_number(server)? != number => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Makes the system disk as large as asked, if it was not.
    fn grow(server: &Server, machine: &Machine, disk_gib: u64) -> Result<()> {
        let settings = Self::settings(server, machine)?;
        let (name, disk) = system_disk(&settings).unwrap_or_default();
        let size = disk.split(',').find_map(|part| part.strip_prefix("size="));
        if size
            .and_then(size_mib)
            .is_some_and(|size| size >= disk_gib * 1024)
        {
            return Ok(());
        }
        let size = format!("{disk_gib}G");
        let fields = [("disk", name), ("size", size.as_str())];
        server.run("PUT", &machine.path("resize"), &fields)
    }

    /// The disk of an image, as a new machine asks for it.
    fn base(server: &Server, record: &Path) -> Result<String> {
        let kept = fs::read_to_string(record)?;
        if !kept.starts_with(INSTALLED) {
            return Ok(volume("import", &kept));
        }
        let missing = || Error::new(Code::MissingMachine, &kept);
        let machine = Self::installed(server, &kept)?.ok_or_else(missing)?;
        let settings = Self::settings(server, &machine)?;
        let (_, disk) = system_disk(&settings).ok_or_else(missing)?;
        Ok(disk.split(',').next().unwrap_or_default().to_string())
    }

    fn installed(server: &Server, name: &str) -> Result<Option<Machine>> {
        let mut found = Self::machines(server, name)?.into_iter();
        Ok(found.find(|machine| machine.name == name))
    }

    /// Makes an image of a machine in which a system has been installed.
    fn keep_installed(server: &Server, record: &Path, image: &str) -> Result<String> {
        let number: u64 = fs::read_to_string(record)?.parse().unwrap_or(0);
        let mut found = Self::machines(server, &mark())?.into_iter();
        let machine = found.find(|machine| machine.number == number);
        let machine = machine.ok_or_else(|| Error::new(Code::MissingMachine, number))?;
        let kept = installed_name(image);
        // One that was left halfway.
        if let Some(old) = Self::installed(server, &kept)? {
            Self::destroy(server, &old)?;
        }
        Self::configure(server, &machine, &[("delete", "ide0,ide2")])?;
        Self::configure(server, &machine, &[("name", &kept)])?;
        Ok(kept)
    }

    fn destroy(server: &Server, machine: &Machine) -> Result<()> {
        let fields = [("purge", "1"), ("destroy-unreferenced-disks", "1")];
        server.run("DELETE", &format!("qemu/{}", machine.number), &fields)
    }

    fn line(server: Arc<Server>, machine: &str, port: u32, wait: Duration) -> Result<Line> {
        // It is only a number, but it comes from a file.
        let path = format!("qemu/{}/agent", encode(machine));
        let agent = Arc::new(Agent { server, path });
        Line::open(agent, port, wait).map_err(|error| match error.code {
            // It is off, or still starting.
            Code::Hypervisor => Error::new(Code::NoAnswer, error.detail),
            _ => error,
        })
    }

    /// Takes the terminal of the learner to a port of a machine, until one of them ends.
    pub fn enter(&self, machine: &str, port: u32) -> Result<()> {
        let server = self.server()?;
        line::enter(|silence| Self::line(server, machine, port, silence))
    }
}

fn power(facts: &Value) -> Power {
    let lock = facts["lock"].as_str().unwrap_or_default();
    match (facts["status"].as_str(), facts["qmpstatus"].as_str(), lock) {
        (Some("running"), Some("running") | None, "") => Power::On,
        (Some("running"), ..) => Power::Moving,
        (_, _, "suspended") => Power::Saved,
        (_, _, "") => Power::Off,
        _ => Power::Moving,
    }
}

/// An amount as the server writes it, such as `3G` or `3080M`.
fn size_mib(written: &str) -> Option<u64> {
    let units = [("M", 1), ("G", 1024), ("T", 1024 * 1024)];
    units.iter().find_map(|(unit, size)| {
        let number: u64 = written.strip_suffix(unit)?.parse().ok()?;
        Some(number * size)
    })
}

impl Provider for Proxmox {
    fn name(&self) -> &'static str {
        NAME
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn is_set_up(&self) -> bool {
        self.connections.settings(NAME).is_some()
    }

    fn check(&self) -> Result<()> {
        self.server()?.get("status").map(drop)
    }

    fn first_start(&self) -> Option<Duration> {
        Some(Duration::from_secs(180))
    }

    fn capacity(&self, _: &Path) -> Result<Capacity> {
        let server = self.server()?;
        let facts = server.get("status")?;
        let disk = server.get(&format!("storage/{}/status", name()))?;
        let memory = &facts["memory"];
        let free = memory["available"].as_u64().or(memory["free"].as_u64());
        Ok(Capacity {
            memory_mib: free.unwrap_or(0) / MIB,
            processors: facts["cpuinfo"]["cpus"].as_u64().unwrap_or(1),
            disk_mib: disk["avail"].as_u64().unwrap_or(0) / MIB,
        })
    }

    fn promised_memory(&self) -> Result<u64> {
        let machines = Self::machines(&*self.server()?, &mark())?.into_iter();
        let on = machines.filter(|machine| matches!(machine.power, Power::On | Power::Moving));
        let left = on.map(|machine| machine.memory_mib.saturating_sub(machine.used_mib));
        Ok(left.sum())
    }

    fn format(&self) -> Format {
        Format::Qcow2
    }

    fn import(
        &self,
        disk: &Path,
        target: &Path,
        say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let server = self.server()?;
        let image = target.file_name().unwrap_or_default().to_string_lossy();
        // The disk of an installed system is already there.
        let file = match disk.extension().is_some_and(|kind| kind == NUMBER) {
            true => Self::keep_installed(&server, disk, &image)?,
            false => {
                let file = format!("{image}.qcow2");
                let size = fs::metadata(disk)?.len();
                server.upload("import", &file, disk, |done| say(done, size))?;
                file
            }
        };
        // The image stays in the server. This only says which one it is.
        let target = target.with_extension(RECORD);
        write_synced(&target, file.as_bytes())?;
        Ok(target)
    }

    fn has(&self, base: &Path) -> Result<bool> {
        let file = fs::read_to_string(base)?;
        let server = self.server()?;
        match file.starts_with(INSTALLED) {
            true => Ok(Self::installed(&server, &file)?.is_some()),
            false => Ok(server.files("import")?.contains(&file)),
        }
    }

    fn forget(&self, base: &Path) -> Result<()> {
        let file = fs::read_to_string(base)?;
        let server = self.server()?;
        if file.starts_with(INSTALLED) {
            let machine = Self::installed(&server, &file)?;
            return machine.map_or(Ok(()), |machine| Self::destroy(&server, &machine));
        }
        match server.files("import")?.contains(&file) {
            true => server.remove_file("import", &file),
            false => Ok(()),
        }
    }

    fn check_internet(&self) -> Result<()> {
        // It was prepared with the rest.
        Ok(())
    }

    /// A network is only a number that its machines share, so there is nothing to make in the server
    /// and nothing that could be left in it.
    fn create_network(&self, name: &str, _: &str) -> Result<()> {
        let _turn = self
            .turn
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let used = self.used_numbers(&*self.server()?)?;
        let free: Vec<u32> = NUMBERS.filter(|number| !used.contains(number)).collect();
        let chosen = u32::from_le_bytes(random_bytes()) as usize % free.len().max(1);
        let number = free.get(chosen).ok_or(Code::NetworkInUse)?;
        let file = lab::folder_of(&self.labs, name)?.join(format!("{name}.{NETWORK}"));
        Ok(write_synced(&file, number.to_string().as_bytes())?)
    }

    fn create_machine(&self, new: &NewMachine) -> Result<String> {
        let server = self.server()?;
        let storage = name();
        let disk = match new.base {
            Some(base) => {
                let base = Self::base(&server, base)?;
                format!("{storage}:0,import-from={base},format=qcow2,discard=on")
            }
            None => format!("{storage}:{},format=qcow2,discard=on", new.disk_gib),
        };
        let common = Hardware {
            name: new.name,
            is_windows: new.is_windows,
            is_nested: new.nested,
            processors: new.processors,
            memory_mib: new.memory_mib,
            memory_limit_mib: new.memory_limit_mib,
        };
        let (bus, card_kind, agent) = match new.is_windows {
            // It talks with the application by a serial port.
            true => (bus(true), "e1000e", "enabled=1,type=isa"),
            false => (bus(false), "virtio", "enabled=1"),
        };
        let mut fields = common.fields();
        fields.extend([(format!("{bus}0"), disk)]);
        if let Some(seed) = new.seed {
            let disc = format!("{}.iso", new.name);
            server.upload("iso", &disc, seed, |_| Ok(()))?;
            let drive = format!("{},media=cdrom", volume("iso", &disc));
            fields.push(("ide2".into(), drive));
        }
        let mut start = vec![format!("{bus}0")];
        if new.by_network {
            start.extend((0..new.cards.len()).map(|index| format!("net{index}")));
        } else {
            // Without it, the server presses the power button.
            fields.push(("agent".into(), agent.into()));
        }
        fields.push(("boot".into(), format!("order={}", start.join(";"))));
        for (index, size) in new.extra_disks_gib.iter().enumerate() {
            let disk = format!("{storage}:{size},format=qcow2,discard=on");
            fields.push((format!("{bus}{}", index + 1), disk));
        }
        let mut cards = Vec::new();
        for card in &new.cards {
            let file = new.folder.join(format!("{}.{NETWORK}", card.network));
            let number = fs::read_to_string(file)?;
            let address = written_hardware(card.hardware);
            cards.push(format!(
                "{card_kind}={address},bridge={INSIDE},tag={number}"
            ));
        }
        cards.extend(new.internet.map(|address| {
            let address = written_hardware(address);
            format!("{card_kind}={address},bridge={OUTSIDE},link_down=1")
        }));
        for (index, card) in cards.into_iter().enumerate() {
            fields.push((format!("net{index}"), card));
        }
        let record = new.folder.join(format!("{}.{NUMBER}", new.name));
        let number = self.make(&server, &record, &borrowed(&fields))?;
        let machine = Self::find(&server, new.name)?;
        Self::grow(&server, &machine, new.disk_gib)?;
        Ok(number.to_string())
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let server = self.server()?;
        let machines = Self::machines(&server, prefix)?.into_iter();
        let machines = machines.map(|machine| Found {
            id: machine.number.to_string(),
            name: machine.name,
            power: machine.power,
            memory_mib: machine.memory_mib,
            points: Vec::new(),
        });
        Ok(Inventory {
            machines: machines.collect(),
            networks: Vec::new(),
            silent: Vec::new(),
        })
    }

    fn start(&self, machines: &[&str], internet: bool) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, machines)?;
        let (saved, others): (Vec<_>, Vec<_>) = machines
            .iter()
            .cloned()
            .partition(|machine| machine.power == Power::Saved);
        // A saved one does not admit changes until it is on. What was cut stayed so when it was saved.
        for machine in &others {
            Self::connect_outside(&server, machine, internet)?;
        }
        let is_frozen = |machine: &Machine| machine.power == Power::Moving;
        let off: Vec<_> = others.into_iter().filter(|one| !is_frozen(one)).collect();
        Self::run_all(&server, &off, START, &[])?;
        Self::go_on(&server, &machines)?;
        for machine in &saved {
            Self::connect_outside(&server, machine, internet)?;
        }
        Ok(())
    }

    fn cut_internet(&self, machines: &[&str]) -> Result<()> {
        let server = self.server()?;
        for machine in Self::find_all(&server, machines)? {
            Self::connect_outside(&server, &machine, false)?;
        }
        Ok(())
    }

    fn save(&self, machines: &[&str]) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, machines)?;
        let on = |machine: &Machine| matches!(machine.power, Power::On | Power::Moving);
        let machines: Vec<_> = machines.into_iter().filter(on).collect();
        Self::save_all(&server, &machines)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, &[machine])?;
        if machines[0].power == Power::Saved {
            // What it had in its memory is only forgotten when it goes on.
            Self::run_all(&server, &machines, START, &[])?;
        }
        Self::run_all(&server, &machines, STOP, &[])
    }

    fn has_network_start(&self) -> bool {
        true
    }

    fn press_button(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, &[machine])?;
        Self::run_all(&server, &machines, SHUTDOWN, &[("timeout", "15")])
    }

    fn eject(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let machine = Self::find(&server, machine)?;
        Self::configure(&server, &machine, &[("ide2", "none,media=cdrom")])?;
        server.remove_file("iso", &format!("{}.iso", machine.name))
    }

    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()> {
        let server = self.server()?;
        let machine = Self::find(&server, machine)?;
        let memory = memory_mib.to_string();
        Self::configure(&server, &machine, &[("balloon", &memory)])
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, machines)?;
        let (off, on): (Vec<_>, Vec<_>) = machines
            .iter()
            .cloned()
            .partition(|machine| machine.power == Power::Off);
        Self::awake(&server, &machines, || {
            let point = point_name(point);
            let fields = [("snapname", point.as_str()), ("vmstate", "1")];
            if on.len() < 2 {
                return Self::run_all(&server, &machines, "snapshot", &fields);
            }
            Self::run_all(&server, &off, "snapshot", &fields)?;
            Self::add_common_point(&server, &on, &fields)
        })
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let server = self.server()?;
        for name in machines {
            if Self::find(&server, name)?.power != Power::Off {
                self.cut_power(name)?;
            }
        }
        let machines = Self::find_all(&server, machines)?;
        let path = format!("snapshot/{}/rollback", point_name(point));
        Self::run_all(&server, &machines, &path, &[])?;
        // Those that were on go on by themselves. They wait until all of them are asked to.
        let on = |machine: &Machine| machine.power == Power::On;
        let names: Vec<_> = machines.iter().map(|one| one.name.as_str()).collect();
        let machines = Self::find_all(&server, &names)?;
        let on: Vec<_> = machines.into_iter().filter(on).collect();
        Self::run_all(&server, &on, "status/suspend", &[])
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        let server = self.server()?;
        let machine = Self::find(&server, machine)?;
        let known = server.get(&machine.path("snapshot"))?;
        let point = point_name(point);
        if !list(&known).iter().any(|known| known["name"] == point) {
            return Ok(());
        }
        let path = machine.path(&format!("snapshot/{point}"));
        Self::awake(&server, &[machine], || server.run("DELETE", &path, &[]))
    }

    fn remove_machine(&self, machine: &str, folder: &Path) -> Result<()> {
        let server = self.server()?;
        let disc = format!("{machine}.iso");
        // The application could have ended without knowing that the server was still making it. Until
        // that ends, the key does not even see it.
        let written = fs::read_to_string(folder.join(format!("{machine}.{NUMBER}")));
        if let Some(number) = written.ok().and_then(|number| number.parse().ok()) {
            Self::settle(&server, &[number])?;
        }
        for found in Self::machines(&server, machine)? {
            if found.name != machine {
                continue;
            }
            if Self::settle(&server, &[found.number])? {
                return self.remove_machine(machine, folder);
            }
            if found.is_locked {
                Self::ask_to_stop(&server, &found)?;
            } else if matches!(found.power, Power::On | Power::Moving) {
                let _ = server.run("POST", &found.path(STOP), &[]);
            }
            Self::destroy(&server, &found)?;
        }
        let kept = server.files("iso")?;
        let discs = [disc, installer_disc(machine)].into_iter();
        discs
            .filter(|disc| kept.contains(disc))
            .try_for_each(|disc| server.remove_file("iso", &disc))
    }

    fn remove_network(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn names(&self, prefix: &str) -> Result<Vec<String>> {
        let server = self.server()?;
        let discs = server.files("iso")?.into_iter();
        let discs = discs.filter_map(|disc| Some(disc.strip_suffix(".iso")?.to_string()));
        let discs = discs.filter(|disc| disc.starts_with(prefix));
        let machines = Self::machines(&server, prefix)?.into_iter();
        Ok(machines
            .map(|machine| machine.name)
            .chain(discs)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect())
    }

    fn connect(&self, id: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>> {
        Ok(Box::new(Self::line(self.server()?, id, port, wait)?))
    }

    fn proxy(&self, machine: &str, port: u32) -> String {
        super::enter_command(&self.program, &self.root, NAME, machine, port)
    }

    fn create_installer(
        &self,
        new: &Installer,
        say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let server = self.server()?;
        let (disc, answers) = (installer_disc(new.name), format!("{}.iso", new.name));
        let size = fs::metadata(new.disc)?.len();
        server.upload("iso", &disc, new.disc, |done| say(done, size))?;
        server.upload("iso", &answers, new.seed, |_| Ok(()))?;

        let common = Hardware {
            name: new.name,
            is_windows: new.is_windows,
            is_nested: false,
            processors: new.processors,
            memory_mib: new.memory_mib,
            memory_limit_mib: new.memory_mib,
        };
        let disk = format!("{}0", bus(new.is_windows));
        let mut fields = common.fields();
        // While its disk is empty, it starts from the disc.
        fields.push(("boot".into(), format!("order={disk};ide0")));
        let content = format!("{}:{},format=qcow2,discard=on", name(), new.disk_gib);
        fields.push((disk, content));
        for (place, disc) in [("ide0", disc), ("ide2", answers)] {
            let content = format!("{},media=cdrom", volume("iso", &disc));
            fields.push((place.into(), content));
        }
        // Whoever imports it knows by this which machine has the disk.
        let record = new.folder.join(format!("{}.{NUMBER}", new.name));
        self.make(&server, &record, &borrowed(&fields))?;
        Ok(record)
    }

    fn runs_windows(&self) -> bool {
        true
    }

    fn resizes_windows(&self) -> bool {
        false
    }

    fn has_nosy_firmware(&self) -> bool {
        true
    }

    fn press_enter(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let machine = Self::find(&server, machine)?;
        server.run("PUT", &machine.path("sendkey"), &[("key", "ret")])
    }

    fn has_screens(&self) -> bool {
        true
    }

    /// In its own page, because the key of the application cannot be given to another program.
    fn show_screen(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let found = Self::find(&server, machine)?;
        crate::system::open(&server.screen(found.number, machine)).map_err(Error::from)
    }

    fn has_console(&self) -> bool {
        true
    }

    fn console(&self, machine: &str, wait: Duration) -> Result<Box<dyn Stream>> {
        let server = self.server()?;
        let found = Self::find(&server, machine)?;
        if found.power != Power::On {
            // The server would only say it inside the conversation.
            return Err(Error::new(Code::NoAnswer, machine));
        }
        let path = format!("qemu/{}", found.number);
        Ok(Box::new(console::Console::open(&server, &path, wait)?))
    }

    fn channel(&self) -> Channel {
        Channel::Line
    }

    fn lease(&self) -> Option<Duration> {
        Some(LEASE)
    }

    fn outside(&self, hardware: &str) -> Option<Outside> {
        Some(Outside {
            address: outside(hardware),
            size: 16,
            router: [172, 29, 0, 1],
            // Its own network does not lead to that of the learner, not even for the names.
            names: [[9, 9, 9, 9], [1, 1, 1, 1]],
        })
    }

    fn keeps_clock(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn how_a_machine_is_depends_on_what_the_server_is_doing() {
        for (facts, wanted) in [
            (
                json!({ "status": "running", "qmpstatus": "running" }),
                Power::On,
            ),
            (
                json!({ "status": "running", "qmpstatus": "paused" }),
                Power::Moving,
            ),
            (
                json!({ "status": "running", "qmpstatus": "running", "lock": "snapshot" }),
                Power::Moving,
            ),
            (
                json!({ "status": "stopped", "lock": "suspended" }),
                Power::Saved,
            ),
            (
                json!({ "status": "stopped", "qmpstatus": "stopped" }),
                Power::Off,
            ),
            (
                json!({ "status": "stopped", "lock": "create" }),
                Power::Moving,
            ),
        ] {
            assert_eq!(power(&facts), wanted, "{facts}");
        }
    }

    #[test]
    fn the_addresses_to_go_out_are_never_those_of_the_server() {
        assert_eq!(outside("02AABBCCDDEE"), [172, 29, 0xdd, 0xee]);
        assert_eq!(outside("02AABBCC0001"), [172, 29, 1, 1]);
        assert_eq!(outside("02AABBCCFFFF"), [172, 29, 254, 255]);
    }

    #[test]
    fn sizes_are_read_as_the_server_writes_them() {
        assert_eq!(size_mib("3G"), Some(3072));
        assert_eq!(size_mib("3080M"), Some(3080));
        assert_eq!(size_mib("1T"), Some(1024 * 1024));
        assert_eq!(size_mib(""), None);
        assert_eq!(size_mib("ñ"), None);
    }

    #[test]
    fn windows_only_has_what_it_knows() {
        let machine = |is_windows| Hardware {
            name: "one",
            is_windows,
            is_nested: false,
            processors: 2,
            memory_mib: 1024,
            memory_limit_mib: 2048,
        };
        let has = |machine: Hardware, name: &str, value: &str| {
            machine
                .fields()
                .contains(&(name.to_string(), value.to_string()))
        };
        // Its memory does not change while it is on.
        assert!(has(machine(true), "balloon", "0") && has(machine(false), "balloon", "1024"));
        assert!(has(machine(true), "ostype", "win11") && has(machine(false), "ostype", "l26"));
        assert!(has(machine(true), "cpu", "host,flags=-nested-virt"));
        assert!(has(machine(false), "cpu", "host"));
        for (settings, wanted) in [
            (
                json!({ "sata0": "labs:9/disk" }),
                Some(("sata0", "labs:9/disk")),
            ),
            (
                json!({ "scsi0": "labs:9/disk" }),
                Some(("scsi0", "labs:9/disk")),
            ),
            (json!({ "ide2": "none" }), None),
        ] {
            assert_eq!(system_disk(&settings), wanted);
        }
    }

    #[test]
    fn the_script_is_whole() {
        for action in ["prepare", "remove"] {
            let script = script(action);
            assert!(script.contains(&format!("action={action}\n")));
            assert!(!script.contains("@action@") && !script.contains("@name@"));
        }
    }
}
