//! Machines and a desktop that only exist in memory, and a certification to use with them.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Cursor, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use std::{fs, thread};

use disk::Format;
use platform::app::App;
use platform::client::behind::{self, Door};
use platform::error::{Code, Error, Result};
use platform::labs::SIMULATOR_PORT;
use platform::labs::environments::Environments;
use platform::labs::images;
use platform::labs::lab::Card;
use platform::labs::provider::{
    Account, Capacity, Cost, Entry, Firmware, Found, Installer, Inventory, Key, Kind, Needs,
    NewMachine, Power, Provider, Resource, Stream,
};
use platform::system::permission::Prepared;
use platform::system::{Clock, Cut, Desktop};
use serde_json::{Value, json};
use standard::certification::list;

/// What a machine has inside, as far as the exercises of the tests need.
#[derive(Clone, Default)]
pub struct Inside {
    pub groups: BTreeSet<String>,
    /// Number and groups of each user.
    pub users: BTreeMap<String, (String, Vec<String>)>,
    pub files: BTreeMap<String, String>,
    pub services: BTreeSet<String>,
    /// Owner, group and permissions of each folder.
    pub folders: BTreeMap<String, [String; 3]>,
    /// To whom each file that has been copied to it has been given.
    pub owners: BTreeMap<String, Value>,
    /// Programs that the learner has used, with their arguments. Without it, they are not recorded.
    pub record: Option<Vec<[String; 2]>>,
    /// The programs that are recorded, and why the record is not whole, if it is not.
    pub recorded: Vec<Value>,
    pub gap: Value,
    /// The learner cannot enter anymore.
    pub is_closed: bool,
    /// When its system says that it stops working, if it is not when they all do.
    pub end: Option<i64>,
    pub passwords: BTreeMap<String, String>,
    /// The learner has put a password that nobody else knows.
    pub is_locked: bool,
    /// How many times its clock has been put right.
    pub clocks: u64,
}

impl Inside {
    /// Returns the exit code. Of what is written in a file, only the last line stays.
    pub fn run(&mut self, command: &str) -> i64 {
        // These are looked at first, because they can also have a redirection.
        if command.contains("-access") {
            let opens = ["systemctl start", "systemctl enable"];
            self.is_closed = !opens.iter().any(|start| command.starts_with(start));
            return 0;
        }
        if let Some((start, path)) = command.rsplit_once('>')
            && let Some(text) = start.split('\'').nth(1)
        {
            self.files.insert(path.trim().into(), text.into());
            return 0;
        }
        if let Some(entry) = command.strip_suffix(" | chpasswd") {
            let entry = entry.trim_start_matches("echo ").trim_matches(['\'', '"']);
            let (user, password) = entry.split_once(':').unwrap();
            self.passwords.insert(user.into(), password.into());
            return 0;
        }
        // Whatever it answers, it goes on.
        if let Some(command) = command.strip_suffix(" || true") {
            self.run(command);
            return 0;
        }
        let words: Vec<&str> = command.split_whitespace().collect();
        match words[..] {
            ["rm", "-f", path] => {
                self.files.remove(path);
                0
            }
            ["gpasswd", action, name, group] => {
                let Some((_, groups)) = self.users.get_mut(name) else {
                    return 3;
                };
                let was_in = groups.iter().any(|own| own == group);
                groups.retain(|own| own != group);
                if action == "-a" {
                    groups.push(group.into());
                }
                i64::from(action == "-d" && !was_in)
            }
            ["visudo", "-cf", path, ..] => i64::from(!self.files.contains_key(path)),
            ["sudo", "-l", "-U", name, "true", ..] => i64::from(!self.can_administer(name)),
            ["useradd", "-m", ref options @ .., name] if !options.contains(&"-G") => {
                let number = options.last().copied().unwrap_or("1000");
                let user = (number.into(), vec![name.into()]);
                i64::from(self.users.insert(name.into(), user).is_some())
            }
            ["systemctl", "enable", "--now", service] => {
                let name = service.trim_end_matches(".service");
                i64::from(!self.services.insert(name.into()))
            }
            ["findmnt", "--verify", ..] => i64::from(self.is_broken()),
            ["sed", "-i", .., "/etc/fstab"] => {
                self.files.remove("/etc/fstab");
                0
            }
            ["getent", "hosts", name] => i64::from(!self.hosts().contains(name)),
            ["groupadd", name] => i64::from(!self.groups.insert(name.into())),
            ["useradd", "-m", "-u", number, "-G", group, name] => {
                let user = (number.into(), vec![name.into(), group.into()]);
                self.users.insert(name.into(), user);
                i64::from(!self.groups.contains(group))
            }
            ["install", "-d", "-o", owner, "-g", group, "-m", mode, path] => {
                let folder = [owner, group, mode].map(str::to_string);
                self.folders.insert(path.into(), folder);
                0
            }
            ["date", "-u", "-s", _] => {
                self.clocks += 1;
                0
            }
            ["userdel", "-r", name, ..] => i64::from(self.users.remove(name).is_none()),
            _ => 0,
        }
    }

    /// Whether `sudo` lets a user do anything.
    fn can_administer(&self, user: &str) -> bool {
        let own = self.users.get(user);
        own.is_some_and(|(_, groups)| groups.iter().any(|group| group == "sudo"))
            || self.files.contains_key(&format!("/etc/sudoers.d/{user}"))
    }

    /// Whether it waits in its start for a disk that it does not have.
    pub fn is_broken(&self) -> bool {
        self.files.contains_key("/etc/fstab")
    }

    /// What a command writes.
    fn output(&self, command: &str) -> &str {
        let words: Vec<&str> = command.split_whitespace().collect();
        match words[..] {
            ["stat", "-c", "%03a", path, "|", "tail", "-c", size] => {
                let mode = self.folders.get(path).map_or("", |[_, _, mode]| mode);
                // The end of the line counts too.
                let most = size.parse::<usize>().unwrap() - 1;
                &mode[mode.len().saturating_sub(most)..]
            }
            _ => self.hosts(),
        }
    }

    pub fn hosts(&self) -> &str {
        self.files.get("/etc/hosts").map_or("", String::as_str)
    }

    pub fn answer(&mut self, request: &Value) -> Value {
        let text = |name: &str| request[name].as_str().unwrap_or_default();
        match text("do") {
            "run" if text("command").starts_with("journalctl") => {
                json!({ "code": 0, "output": "the first start", "errors": "" })
            }
            // Whether the account of a domain works.
            "run" if text("command").contains("AccountDisabled") => {
                json!({ "code": 0, "output": "True\r\n", "errors": "" })
            }
            "run" if text("command").starts_with("LC_ALL=C sudo -l -U ") => {
                let user = text("command").split_whitespace().nth(4).unwrap();
                let says = match self.can_administer(user) {
                    true => "may run the following commands",
                    false => "is not allowed to run sudo",
                };
                json!({ "code": 0, "output": format!("User {user} {says}\n"), "errors": "" })
            }
            "run" => {
                let code = self.run(text("command"));
                json!({ "code": code, "output": self.output(text("command")), "errors": "" })
            }
            // That of Windows says when it ends.
            "script" => {
                let end = self.end.unwrap_or(2_000_000_000);
                json!({ "code": 0, "output": format!("{end}\r\n"), "errors": "" })
            }
            // Only the machines with Windows are asked for this one.
            "access" => {
                self.is_closed = request["state"] != "open";
                json!({})
            }
            "clock" | "sync" => json!({}),
            "write" => {
                let owner = request["owner"].clone();
                self.owners.insert(text("path").into(), owner);
                json!({})
            }
            "record" => {
                let programs = request["programs"].as_array();
                self.record = programs.map(|_| Vec::new());
                self.recorded = programs.cloned().unwrap_or_default();
                self.gap = Value::Null;
                json!({})
            }
            "procedure" => {
                let asked = request["programs"].as_array().unwrap();
                let record = self.record.iter().flatten();
                let used = record.filter(|[program, _]| asked.iter().any(|one| one == program));
                let used = used.map(
                    |[program, arguments]| json!({ "program": program, "arguments": arguments }),
                );
                match self.record.is_some() {
                    true => json!({ "used": used.collect::<Vec<_>>(), "gap": self.gap }),
                    false => json!({ "error": "there is no record" }),
                }
            }
            "service" => {
                let [running, enabled] = match self.services.contains(text("name")) {
                    true => ["active", "enabled"],
                    false => ["inactive", "disabled"],
                };
                json!({ "running": running, "enabled": enabled })
            }
            "group" => json!({ "exists": self.groups.contains(text("name")) }),
            "user" => match self.users.get(text("name")) {
                Some((number, groups)) => {
                    json!({ "exists": true, "uid": number, "groups": groups })
                }
                None if text("name") == "root" => {
                    let password = self.passwords.get("root").map(String::as_str);
                    json!({ "exists": true, "password": password == Some(text("password")) })
                }
                None => json!({ "exists": false }),
            },
            "file" if self.files.contains_key(text("path")) => {
                json!({ "exists": true, "type": "file", "content": self.files[text("path")] })
            }
            "file" if self.folders.contains_key(text("path")) => {
                let [owner, group, mode] = &self.folders[text("path")];
                json!({ "exists": true, "type": "directory", "owner": owner, "group": group, "mode": mode })
            }
            "file" => {
                let owner = text("path").strip_prefix("/home/").unwrap_or_default();
                match self.users.contains_key(owner) {
                    true => json!({ "exists": true, "type": "directory", "owner": owner }),
                    false => json!({ "exists": false }),
                }
            }
            other => json!({ "error": other }),
        }
    }
}

#[derive(Clone)]
pub struct Made {
    pub id: String,
    pub power: Power,
    pub memory_mib: u64,
    /// The most that it was going to have when it was made.
    pub limit_mib: u64,
    /// The least that it has had while it was on.
    pub least_mib: u64,
    pub has_internet: bool,
    /// Nothing is installed in it, so nobody has anything to ask it.
    pub is_empty: bool,
    /// Nothing of the application can be in it.
    pub is_device: bool,
    /// Nobody has prepared its system, so nothing answers in it until someone does it by its console.
    pub is_plain: bool,
    /// Who is in its console.
    pub user: Option<String>,
    /// It can have others inside.
    pub is_nested: bool,
    /// How many times its button has been pressed.
    pub pressed: u64,
    pub is_offline: bool,
    /// Its next starts do not get to the end, as many as this.
    pub hangs: u64,
    /// Nothing answers inside until it is turned off and on.
    pub is_mute: bool,
    pub starts: u64,
    /// When the last of them began.
    pub started: Instant,
    pub inside: Inside,
    /// What was inside in each point, and whether it was off.
    pub points: BTreeMap<String, (Inside, bool)>,
}

impl Made {
    pub fn new(name: &str, memory_mib: u64) -> Self {
        Made {
            id: format!("id of {name}"),
            power: Power::Off,
            memory_mib,
            limit_mib: memory_mib,
            least_mib: u64::MAX,
            has_internet: false,
            is_empty: false,
            is_device: false,
            is_plain: false,
            user: None,
            is_nested: false,
            pressed: 0,
            is_offline: false,
            hangs: 0,
            is_mute: false,
            starts: 0,
            started: Instant::now(),
            inside: Inside::default(),
            points: BTreeMap::new(),
        }
    }

    fn begin(&mut self) {
        self.starts += 1;
        self.started = Instant::now();
        self.is_mute = self.hangs > 0 || self.inside.is_broken();
        self.hangs = self.hangs.saturating_sub(1);
    }
}

#[derive(Default)]
pub struct State {
    pub machines: BTreeMap<String, Made>,
    /// Those that were deleted to make them again from a point, as with containers.
    pub between: BTreeMap<String, Made>,
    pub networks: BTreeSet<String>,
    /// The machines start, but nothing answers inside.
    pub silent: bool,
    /// How many of the next new machines do not answer in their first start.
    pub mute: u64,
    pub without_internet: bool,
    pub without_console: bool,
    /// The machines that receive nothing of the application are routers, which take this long to start.
    pub routers: Option<Duration>,
    /// What has been written in the consoles of the routers.
    pub typed: Vec<String>,
    /// The last configuration that was received from each device.
    pub configurations: BTreeMap<String, String>,
    /// Another name for its environment.
    pub renamed: Option<&'static str>,
    pub without_network_start: bool,
    pub without_ipv6: bool,
    pub without_full_networks: bool,
    /// It goes on saying that a machine that turned itself off is on.
    pub without_own_stop: bool,
    /// The program inside ends when it is next asked for this, and starts again after a moment.
    pub ends_at: Option<&'static str>,
    pub ended: Option<Instant>,
    /// Its machine goes off then, instead of starting it again.
    pub ends_off: bool,
    /// The way to the server is cut when this is next asked for or run, as many times.
    pub cut_at: Option<(String, usize)>,
    /// The program inside is that of a version that did not record the programs of the learner.
    pub is_old: bool,
    /// There is no room for the points of the machines.
    pub without_points: bool,
    /// What the computer takes to save each machine.
    pub saving: Duration,
    /// Seconds that the machines take to begin a record.
    pub slowness: u64,
    /// They are containers, and not whole computers.
    pub is_container: bool,
    /// Going back to a point stops what was running, as in a container or in a cloud.
    pub is_forgetful: bool,
    /// It cannot bring back what the machines had in their memory, as after a change of its processor.
    pub loses_memory: bool,
    /// What the machines write does not fit, so they stop as soon as they go on.
    pub is_full: bool,
    /// Another program has one of the disks to which a point goes back.
    pub is_held: bool,
    /// The program that makes them does not answer.
    pub is_missing: bool,
    /// That program is not even installed.
    pub is_absent: bool,
    /// The learner has not connected it.
    pub is_unknown: bool,
    /// Devices that have been given back what they had, and how many of the next ones cannot be.
    pub returned: Vec<String>,
    pub unreturned: usize,
    /// The images that it has been told to forget.
    pub forgotten: Vec<PathBuf>,
    /// It cannot be reached to delete anything.
    pub is_unreachable: bool,
    /// The machines are locked in their server, and only whoever has it can take that away.
    pub is_locked: bool,
    /// How many times it does not answer when it has to delete a machine.
    pub misses: usize,
    /// The cards that it says that each machine has.
    pub cards: Vec<Card>,
    /// Memory of the computer, for the machines and what is always left free.
    pub memory_mib: Option<u64>,
    /// What it has for all its machines, when it is less.
    pub own_mib: Option<u64>,
    /// All the memory of the computer, also what other programs have.
    pub whole_mib: Option<u64>,
    /// The machines see from their start all the memory that they could have later.
    pub shows_limit: bool,
    /// What each machine uses of its own.
    pub used_mib: u64,
    /// What another program takes from the computer when the next point is made.
    pub eaten_mib: u64,
    /// The memory that each machine had in each point.
    pub sizes: BTreeMap<(String, String), u64>,
    /// Which machine tried to reach which address.
    pub reached: Vec<(String, String)>,
    /// Where the server is that is installed in a machine, and it is reached by its internal channel.
    pub simulator: Option<String>,
    /// What the application has taken into the machines to install it.
    pub taken: BTreeMap<String, Vec<u8>>,
    /// What the installer of a system says, with an empty line each time that it starts again. Without
    /// it, it never ends.
    pub said: Option<String>,
    /// How many times it has started again.
    pub restarts: usize,
    /// What the installer says takes this long to arrive.
    pub lag: Duration,
    /// What each installation was told to answer.
    pub answers: Vec<String>,
    /// Machines in which a key was pressed, and those whose screen was opened.
    pub keys: BTreeSet<String>,
    pub screens: Vec<String>,
    /// The commands with this fail, and repeat what the learner gave to them.
    pub fails: Option<String>,
    /// This command does not end by itself while its machine is on.
    pub stuck: Option<String>,
    /// Whoever looks at this file does not receive any answer.
    pub endless: Option<String>,
    /// Each command, with what the learner gave to it.
    pub given: Vec<(String, Value)>,
    /// Seconds that the last of them had to end.
    pub last_limit: u64,
    /// What had inside each machine that was kept.
    pub kept: Vec<Inside>,
    /// Keeping a machine fails, but its disk goes on being copied for this long.
    pub late_copy: Option<Duration>,
    pub is_copying: bool,
    /// It is a cloud, which only has what is made in the account of the learner.
    pub account: Option<Space>,
    /// What any of its labs costs, and what is left to use for free.
    pub cost: Option<Cost>,
    pub balance: Option<Value>,
    /// What its disk has free.
    pub disk_mib: Option<u64>,
    /// It is another computer, in which each machine takes these bytes.
    pub server: Option<u64>,
    /// Called before and after anything changes in each machine or network.
    pub moment: Option<Moment>,
}

pub type Moment = Arc<dyn Fn(&str) + Send + Sync>;

/// What there is in an account. Each resource goes with its name.
#[derive(Default)]
pub struct Space {
    pub resources: Vec<(String, Resource)>,
    made: u64,
    /// The key of each lab, and whether it can make anything.
    pub keys: BTreeMap<String, bool>,
    /// The key of a lab cannot manage anything of the certification.
    pub is_refused: bool,
    /// The key of the learner cannot look at what the certification asks for.
    pub is_hidden: bool,
    /// Name of what is not made until this changes. The key of a lab is called like that.
    pub stuck: Option<String>,
    /// Someone is already waiting for it.
    pub is_waited: bool,
    /// How the list fails once the application makes something, one each time that it is asked.
    pub lag: Vec<Lag>,
    lags: Vec<Lag>,
}

#[derive(Clone, Copy)]
pub enum Lag {
    /// There is no answer.
    Cut,
    /// It does not have the last thing yet.
    Late,
}

impl Space {
    /// Makes something, as the learner would.
    pub fn make(&mut self, kind: &str, name: &str, properties: &Value) -> String {
        self.made += 1;
        let id = format!("{name}-{}", self.made);
        let made = Resource {
            kind: kind.into(),
            id: id.clone(),
            properties: properties.clone(),
        };
        self.resources.push((name.into(), made));
        id
    }
}

impl State {
    /// What its machines leave of some memory.
    fn left_of(&self, memory_mib: u64) -> u64 {
        let on = self
            .machines
            .values()
            .filter(|made| made.power == Power::On);
        let taken: u64 = on.map(|made| made.memory_mib).sum();
        memory_mib.saturating_sub(taken)
    }

    pub fn free_memory(&self) -> u64 {
        self.left_of(self.memory_mib.unwrap_or(16 * 1024))
    }

    /// The only machine whose name ends like this.
    pub fn machine(&mut self, id: &str) -> &mut Made {
        let mut machines = self.machines.iter_mut();
        let found = machines.find(|(name, _)| name.ends_with(id));
        found.unwrap().1
    }
}

#[derive(Clone, Default)]
pub struct Fake(pub Arc<Mutex<State>>);

impl Fake {
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn change<T>(&self, name: &str, work: impl FnOnce(&mut Made) -> T) -> Result<T> {
        let mut state = self.state();
        let machine = state.machines.get_mut(name);
        Ok(work(
            machine.ok_or_else(|| Error::new(Code::Hypervisor, name))?,
        ))
    }

    /// The same machines and networks, apart from these.
    pub fn copy(&self) -> Self {
        let state = self.state();
        Fake(Arc::new(Mutex::new(State {
            machines: state.machines.clone(),
            networks: state.networks.clone(),
            kept: state.kept.clone(),
            ..State::default()
        })))
    }

    /// Lets the test look at how everything is.
    fn moment(&self, name: &str) {
        let moment = self.state().moment.clone();
        if let Some(moment) = moment {
            moment(name);
        }
    }

    /// Changes a machine as the environment does, which can be cut before or after it.
    fn alter<T>(&self, what: &str, name: &str, work: impl FnOnce(&mut Made) -> T) -> Result<T> {
        self.moment(what);
        let result = self.change(name, work);
        self.moment(what);
        result
    }

    /// Something that the learner does in the only machine.
    pub fn learner(&self, command: &str) {
        self.learner_in("", command);
    }

    /// Something that the learner does in the console of the only machine, wherever its start is.
    pub fn at_console(&self, command: &str) {
        let mut state = self.state();
        let machine = state.machine("");
        assert_eq!(machine.power, Power::On);
        assert_eq!(machine.inside.run(command), 0, "{command}");
    }

    pub fn learner_in(&self, machine: &str, command: &str) {
        let mut state = self.state();
        let machine = state.machine(machine);
        assert_eq!(machine.power, Power::On);
        assert!(!machine.inside.is_closed);
        let code = machine.inside.run(command);
        assert_eq!(code, 0, "{command}");
        if let Some(record) = &mut machine.inside.record {
            let (program, arguments) = command.split_once(' ').unwrap_or((command, ""));
            if machine.inside.recorded.iter().any(|one| one == program) {
                record.push([program, arguments].map(str::to_string));
            }
        }
    }

    /// What the installation of a simulator asks to its machine. It is already there, so it only receives
    /// its password.
    fn install(&self, request: &Value, content: &[u8]) -> Option<Value> {
        let mut state = self.state();
        let address = state.simulator.clone()?;
        let text = |name: &str| request[name].as_str().unwrap_or_default();
        if text("do") == "write" {
            let taken = state.taken.entry(text("path").into()).or_default();
            if request["append"] != true {
                taken.clear();
            }
            taken.extend(content);
            return Some(json!({}));
        }
        if text("command").starts_with("systemd-run") {
            let mut taken = state.taken.iter();
            let (_, settings) = taken.find(|(path, _)| path.ends_with("settings.json"))?;
            let settings: Value = serde_json::from_slice(settings).unwrap();
            let user = settings["admins"]["controller"].to_string();
            let door: Door = Arc::new(move |_| Ok(Box::new(TcpStream::connect(&address)?)));
            let shown = behind::fingerprint(&door).unwrap();
            let agent = behind::agent(door, shown, Duration::from_secs(10));
            let sent = agent.post("https://server/api/v0/test/user").send(&user);
            assert_eq!(sent.unwrap().status(), 200);
            return Some(json!({ "code": 0, "output": "", "errors": "" }));
        }
        let is_question = text("command").contains("/result");
        is_question.then(|| json!({ "code": 0, "output": "0\nInstalled\n", "errors": "" }))
    }

    pub fn names(&self) -> Vec<String> {
        let state = self.state();
        state
            .machines
            .keys()
            .chain(&state.networks)
            .cloned()
            .collect()
    }
}

impl Account for Fake {
    fn check_kinds(&self, kinds: &[String]) -> Result<()> {
        match self.space(|space| space.is_refused)? {
            true => Err(Error::new(Code::RefusedKind, kinds.join(", "))),
            false => Ok(()),
        }
    }

    fn open(&self, prefix: &str, _: &[String], others: &[&(String, String)]) -> Result<()> {
        // What works with a role is called like that.
        if let Some((_, id)) = others.iter().find(|(_, id)| id.starts_with("role")) {
            return Err(Error::new(Code::RolesInAccount, id));
        }
        self.space(|space| {
            space.keys.insert(self.key(prefix), true);
        })
    }

    fn enter(&self, prefix: &str) -> Result<Entry> {
        self.wait_stuck("key")?;
        self.space(|space| assert!(space.keys[&self.key(prefix)]))?;
        Ok(Entry {
            address: "https://console.example/".into(),
            variables: BTreeMap::from([("AWS_REGION", "eu-west-1".to_string())]),
        })
    }

    fn seal(&self, prefix: &str) -> Result<()> {
        self.space(|space| {
            if let Some(is_open) = space.keys.get_mut(&self.key(prefix)) {
                *is_open = false;
            }
        })
    }

    fn close(&self, prefix: &str) -> Result<()> {
        self.space(|space| {
            space.keys.remove(&self.key(prefix));
        })
    }

    fn list(&self, kinds: &[String]) -> Result<Vec<Resource>> {
        self.space(|space| {
            if space.is_hidden {
                return Err(Error::new(Code::NoCloudPermission, kinds.join(", ")));
            }
            let lag = (!space.lags.is_empty()).then(|| space.lags.remove(0));
            let missing = match lag {
                Some(Lag::Cut) => return Err(Code::Unreachable.into()),
                Some(Lag::Late) => 1,
                None => 0,
            };
            let all = space.resources.iter().map(|(_, resource)| resource);
            let all = all.take(space.resources.len() - missing);
            let found = all.filter(|resource| kinds.contains(&resource.kind));
            Ok(found.cloned().collect())
        })?
    }

    fn find(&self, resources: &[Resource], kind: &str, name: &str) -> Result<Option<Resource>> {
        self.space(|space| {
            let is_it = |id: &str| {
                let mut all = space.resources.iter();
                all.any(|(known, resource)| known == name && resource.id == id)
            };
            let mut own = resources.iter().filter(|resource| resource.kind == kind);
            own.find(|resource| is_it(&resource.id)).cloned()
        })
    }

    fn make(&self, prefix: &str, kind: &str, name: &str, properties: &Value) -> Result<String> {
        self.wait_stuck(name)?;
        self.space(|space| {
            assert!(space.keys[&self.key(prefix)]);
            space.lags = std::mem::take(&mut space.lag);
            space.make(kind, name, properties)
        })
    }

    fn remove(&self, resources: &[Resource]) -> Result<()> {
        self.space(|space| {
            let is_left = |id: &str| resources.iter().all(|resource| resource.id != id);
            space.resources.retain(|(_, one)| is_left(&one.id));
        })
    }

    fn key(&self, prefix: &str) -> String {
        format!("{prefix}key")
    }
}

impl Fake {
    fn wait_stuck(&self, name: &str) -> Result<()> {
        let waits = |space: &mut Space| {
            space.is_waited = space.stuck.as_deref() == Some(name);
            space.is_waited
        };
        while self.space(waits)? {
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    fn space<T>(&self, work: impl FnOnce(&mut Space) -> T) -> Result<T> {
        let mut state = self.state();
        match state.is_unreachable {
            true => Err(Code::Unreachable.into()),
            false => Ok(work(state.account.as_mut().unwrap())),
        }
    }
}

impl Provider for Fake {
    fn account(&self) -> Option<&dyn Account> {
        self.state().account.is_some().then_some(self as _)
    }

    fn keeps_memory(&self) -> bool {
        let state = self.state();
        state.account.is_none() && !state.is_forgetful
    }

    fn keeps_nested(&self) -> bool {
        self.state().server.is_none()
    }

    fn is_paid(&self) -> bool {
        self.state().account.is_some()
    }

    fn cost(&self, _: &[Needs]) -> Result<Option<Cost>> {
        Ok(self.state().cost)
    }

    fn balance(&self) -> Result<Option<Value>> {
        Ok(self.state().balance.clone())
    }

    fn is_remote(&self) -> bool {
        self.state().server.is_some()
    }

    fn sizes(&self, _: Duration) -> Result<Option<BTreeMap<String, u64>>> {
        let state = self.state();
        let sizes = |each| {
            state
                .machines
                .keys()
                .map(|name| (name.clone(), each))
                .collect()
        };
        Ok(state.server.map(sizes))
    }

    fn name(&self) -> &'static str {
        let state = self.state();
        if let Some(name) = state.renamed {
            return name;
        }
        match state.is_container {
            _ if state.server.is_some() => "proxmox",
            _ if state.account.is_some() => "cloud:aws",
            true => "container",
            false => "hyper-v",
        }
    }

    fn kind(&self) -> Kind {
        match self.state().is_container {
            true => Kind::Container,
            false => Kind::Computer,
        }
    }

    fn is_set_up(&self) -> bool {
        !self.state().is_unknown
    }

    fn forget(&self, base: &Path) -> Result<()> {
        self.state().forgotten.push(base.into());
        Ok(())
    }

    fn is_absent(&self, _: &Path) -> bool {
        self.state().is_absent
    }

    fn check(&self) -> Result<()> {
        match self.state().is_missing {
            true => Err(Error::new(Code::NoContainers, "")),
            false => Ok(()),
        }
    }

    fn whole_memory(&self) -> Result<u64> {
        Ok(self.state().whole_mib.unwrap_or(4096))
    }

    fn own_memory(&self) -> Result<Option<u64>> {
        let state = self.state();
        Ok(state.own_mib.map(|own| state.left_of(own)))
    }

    fn shows_limit(&self) -> bool {
        self.state().shows_limit
    }

    fn capacity(&self, _: &Path) -> Result<Capacity> {
        let state = self.state();
        Ok(Capacity {
            memory_mib: state.free_memory(),
            processors: 8,
            disk_mib: state.disk_mib.unwrap_or(1024 * 1024),
        })
    }

    fn import(
        &self,
        disk: &Path,
        target: &Path,
        _: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let target = target.with_extension("base");
        assert!(self.format() == Format::Vhd || disk::check_qcow2(disk).is_ok());
        fs::copy(disk, &target)?;
        Ok(target)
    }

    fn format(&self) -> Format {
        match self.state().server {
            Some(_) => Format::Qcow2,
            None => Format::Vhd,
        }
    }

    fn check_internet(&self) -> Result<()> {
        match self.state().without_internet {
            true => Err(Error::new(Code::NoInternet, "")),
            false => Ok(()),
        }
    }

    fn has_ipv6(&self) -> bool {
        !self.state().without_ipv6
    }

    fn has_full_networks(&self) -> bool {
        !self.state().without_full_networks
    }

    fn create_network(&self, name: &str, _: &str) -> Result<()> {
        self.moment("create_network");
        self.state().networks.insert(name.into());
        self.moment("create_network");
        Ok(())
    }

    fn create_machine(&self, machine: &NewMachine) -> Result<String> {
        self.moment("create_machine");
        let mut state = self.state();
        let is_file = |path: Option<&Path>| path.is_some_and(Path::is_file);
        match machine.by_network {
            true => assert!(machine.seed.is_none() && machine.internet.is_none()),
            false => assert!(is_file(machine.base)),
        }
        let is_device = machine.firmware == Firmware::Any && !machine.by_network;
        assert!(state.is_container || machine.by_network || is_file(machine.seed) != is_device);
        for card in &machine.cards {
            assert!(state.networks.contains(card.network));
        }
        let mut made = Made::new(machine.name, machine.memory_mib);
        made.has_internet = machine.internet.is_some();
        made.is_empty = machine.by_network;
        made.is_device = is_device;
        made.is_nested = machine.nested;
        // The name of the disc says who has to read it.
        let seed = machine.seed.map(|seed| fs::read(seed).unwrap());
        made.is_plain = seed.is_some_and(|disc| disc[16 * 2048 + 40..].starts_with(b"setup"));
        made.limit_mib = machine.memory_limit_mib;
        let base = machine.base.map(fs::read_to_string);
        let base = base.and_then(io::Result::ok).unwrap_or_default();
        if let Some(number) = base.strip_prefix("kept ") {
            made.inside = state.kept[number.parse::<usize>().unwrap()].clone();
        }
        made.hangs = u64::from(state.mute > 0);
        state.mute = state.mute.saturating_sub(1);
        let id = made.id.clone();
        assert!(state.machines.insert(machine.name.into(), made).is_none());
        drop(state);
        self.moment("create_machine");
        Ok(id)
    }

    fn create_installer(
        &self,
        machine: &Installer,
        _: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        assert!(machine.disc.is_file());
        let answers = fs::read(machine.seed).unwrap();
        let mut state = self.state();
        state
            .answers
            .push(String::from_utf8_lossy(&answers).into_owned());
        let made = Made::new(machine.name, machine.memory_mib);
        assert!(state.machines.insert(machine.name.into(), made).is_none());
        let disk = machine.folder.join("installed");
        fs::write(&disk, "installed").unwrap();
        Ok(disk)
    }

    fn can_keep(&self) -> bool {
        true
    }

    fn keep(
        &self,
        machine: &str,
        target: &Path,
        _: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<Vec<PathBuf>> {
        let inside = self.change(machine, |made| {
            assert!(made.power == Power::Off && made.points.is_empty());
            made.inside.clone()
        })?;
        let mut state = self.state();
        state.kept.push(inside);
        fs::write(target, format!("kept {}", state.kept.len() - 1)).unwrap();
        if let Some(time) = state.late_copy {
            state.is_copying = true;
            let copy = open_alone(target).unwrap();
            let fake = self.clone();
            thread::spawn(move || {
                thread::sleep(time);
                fake.state().is_copying = false;
                drop(copy);
            });
            return Err(Error::new(Code::Hypervisor, machine));
        }
        Ok(vec![target.to_path_buf()])
    }

    fn cards(&self, _: &str) -> Result<Vec<Card>> {
        Ok(self.state().cards.clone())
    }

    fn runs_windows(&self) -> bool {
        !self.state().is_container
    }

    fn press(&self, machine: &str, _: Key) -> Result<()> {
        self.state().keys.insert(machine.into());
        Ok(())
    }

    fn has_screens(&self) -> bool {
        !self.state().is_container
    }

    fn show_screen(&self, machine: &str) -> Result<()> {
        self.state().screens.push(machine.into());
        Ok(())
    }

    fn console(&self, machine: &str, _: Duration) -> Result<Box<dyn Stream>> {
        let mut state = self.state();
        if state
            .machines
            .get(machine)
            .is_some_and(|made| made.is_plain)
        {
            return Ok(Box::new(Keyboard {
                fake: self.clone(),
                machine: machine.to_string(),
                line: String::new(),
                said: Vec::new(),
            }));
        }
        if let Some(start) = state.routers {
            let made = &state.machines[machine];
            return match made.power {
                Power::On => Ok(Box::new(Cable {
                    fake: self.clone(),
                    ready: made.started + start,
                    is_ready: Instant::now() >= made.started + start,
                    prompt: match made.inside.is_locked {
                        true => b"Password: ",
                        false => PROMPT,
                    },
                    is_closed: false,
                    said: Vec::new(),
                    line: Vec::new(),
                })),
                _ => Err(Error::new(Code::NoAnswer, machine)),
            };
        }
        let Some(said) = state.said.clone() else {
            return Ok(Box::new(io::empty()));
        };
        let mut parts = said.split("\n\n").skip(state.restarts);
        let part = parts.next().unwrap_or_default().to_string();
        let is_last = parts.next().is_none();
        state.restarts = if is_last { 0 } else { state.restarts + 1 };
        let lag = std::mem::take(&mut state.lag);
        drop(state);
        if is_last {
            self.cut_power(machine)?;
        }
        Ok(Box::new(Port(lag, Cursor::new(part.into_bytes()))))
    }

    fn names(&self, prefix: &str) -> Result<Vec<String>> {
        let found = Provider::list(self, prefix)?;
        let mut names: Vec<_> = found.machines.into_iter().map(|one| one.name).collect();
        names.extend(found.networks);
        if self.account().is_some() {
            let keys = self.space(|space| space.keys.keys().cloned().collect::<Vec<_>>())?;
            names.extend(keys.into_iter().filter(|name| name.starts_with(prefix)));
        }
        Ok(names)
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        self.check()?;
        let state = self.state();
        let machines = state.machines.iter();
        let found = machines
            .filter(|(name, _)| name.starts_with(prefix))
            .map(|(name, made)| Found {
                name: name.clone(),
                id: made.id.clone(),
                power: made.power,
                memory_mib: made.memory_mib,
                points: made.points.keys().cloned().collect(),
            });
        let networks = state.networks.iter();
        Ok(Inventory {
            machines: found.collect(),
            networks: networks
                .filter(|name| name.starts_with(prefix))
                .cloned()
                .collect(),
            ..Inventory::default()
        })
    }

    fn start(&self, machines: &[&str], internet: bool) -> Result<()> {
        for machine in machines {
            let (free, loses_memory, is_full) = {
                let state = self.state();
                if state.is_copying {
                    return Err(Error::new(Code::Hypervisor, "its disk is in use"));
                }
                (state.free_memory(), state.loses_memory, state.is_full)
            };
            if loses_memory && self.change(machine, |made| made.power == Power::Saved)? {
                return Err(Error::new(Code::LostMemory, *machine));
            }
            self.alter("start", machine, |made| {
                made.is_offline = !internet;
                assert!(made.power != Power::On && made.memory_mib <= free);
                if made.power == Power::Off {
                    made.begin();
                }
                made.power = if is_full { Power::Moving } else { Power::On };
                made.least_mib = made.least_mib.min(made.memory_mib);
            })?;
        }
        Ok(())
    }

    fn cut_internet(&self, machines: &[&str]) -> Result<()> {
        for machine in machines {
            self.alter("cut_internet", machine, |made| {
                assert!(made.has_internet && made.power == Power::On);
                made.is_offline = true;
            })?;
        }
        Ok(())
    }

    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()> {
        self.alter("resize", machine, |made| {
            assert!(made.power != Power::Saved);
            made.memory_mib = memory_mib;
            if made.power == Power::On {
                made.least_mib = made.least_mib.min(memory_mib);
            }
        })
    }

    fn check_disk(&self, machine: &str) -> Result<()> {
        match self.state().is_full {
            true => Err(Error::new(Code::NotEnoughDisk, machine)),
            false => Ok(()),
        }
    }
    fn save(&self, machines: &[&str]) -> Result<()> {
        let (keeps_nested, saving) = (self.keeps_nested(), self.state().saving);
        for machine in machines {
            thread::sleep(saving);
            self.alter("save", machine, |made| {
                assert!(keeps_nested || !made.is_nested);
                made.power = Power::Saved;
            })?;
        }
        Ok(())
    }

    fn keep_configuration(&self, machine: &str, written: &str, _: Option<&str>) -> Result<()> {
        let configurations = &mut self.state().configurations;
        configurations.insert(machine.to_string(), written.to_string());
        Ok(())
    }

    fn give_configuration(&self, machine: &str) -> Result<()> {
        let mut state = self.state();
        if state.unreturned > 0 {
            state.unreturned -= 1;
            return Err(Error::new(Code::Unreachable, machine));
        }
        state.returned.push(machine.to_string());
        Ok(())
    }

    fn is_lost(&self, machine: &str) -> Result<bool> {
        let mut state = self.state();
        Ok(state.without_own_stop && state.machine(machine).is_mute)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        self.alter("cut_power", machine, |made| made.power = Power::Off)
    }

    fn has_network_start(&self) -> bool {
        !self.state().without_network_start
    }

    fn press_button(&self, machine: &str) -> Result<()> {
        self.alter("press_button", machine, |made| {
            assert!(made.is_empty || made.is_device);
            made.pressed += 1;
            made.power = Power::Off;
        })
    }

    fn eject(&self, machine: &str) -> Result<()> {
        assert!(!self.state().machines[machine].is_empty);
        self.change(machine, |_| ())
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let mut state = self.state();
        let eaten = std::mem::take(&mut state.eaten_mib);
        state.memory_mib = state.memory_mib.map(|memory| memory - eaten);
        if state.without_points {
            return Err(Code::NotEnoughDisk.into());
        }
        drop(state);
        let keeps_nested = self.keeps_nested();
        for machine in machines {
            let mut state = self.state();
            if let Some(made) = state.machines.get(*machine) {
                let size = made.memory_mib;
                let place = (machine.to_string(), point.to_string());
                state.sizes.insert(place, size);
            }
            drop(state);
            self.alter("add_point", machine, |made| {
                let is_off = made.power == Power::Off;
                assert!(keeps_nested || !made.is_nested || is_off);
                made.points
                    .insert(point.into(), (made.inside.clone(), is_off));
            })?;
        }
        Ok(())
    }

    fn check_point(&self, _: &[&str], point: &str) -> Result<()> {
        match self.state().is_held {
            true => Err(Error::new(Code::DiskInUse, point)),
            false => Ok(()),
        }
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        for machine in machines {
            let mut state = self.state();
            if let Some(made) = state.between.remove(*machine) {
                state.machines.insert(machine.to_string(), made);
            }
            drop(state);
            let place = (machine.to_string(), point.to_string());
            let size = self.state().sizes.get(&place).copied();
            self.alter("restore_point", machine, |made| {
                made.memory_mib = size.unwrap_or(made.memory_mib);
                let (inside, is_off) = made.points[point].clone();
                made.inside = inside;
                // What nobody could read is as it was before.
                made.inside.is_locked = false;
                made.power = if is_off { Power::Off } else { Power::Saved };
                // It was answering when the point was made.
                made.is_mute = false;
            })?;
        }
        Ok(())
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        self.alter("remove_point", machine, |made| {
            drop(made.points.remove(point))
        })
    }

    fn remove_machine(&self, machine: &str, _: &Path) -> Result<()> {
        let mut state = self.state();
        if state.is_unreachable || state.misses > 0 {
            state.misses = state.misses.saturating_sub(1);
            return Err(Error::new(Code::Unreachable, machine));
        }
        if state.is_locked {
            return Err(Error::new(Code::ProxmoxLock, machine));
        }
        drop(state);
        self.moment("remove_machine");
        self.state().machines.remove(machine);
        self.moment("remove_machine");
        Ok(())
    }

    fn remove_network(&self, name: &str) -> Result<()> {
        self.moment("remove_network");
        self.state().networks.remove(name);
        self.moment("remove_network");
        Ok(())
    }

    fn connect(&self, id: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>> {
        let state = self.state();
        let is_on = |made: &Made| made.id == id && made.power == Power::On;
        if let Some(address) = &state.simulator
            && port == SIMULATOR_PORT
            && state.machines.values().any(is_on)
        {
            let stream = TcpStream::connect(address)?;
            stream.set_read_timeout(Some(wait))?;
            return Ok(Box::new(stream));
        }
        let is_starting = |ended: Instant| ended.elapsed() < Duration::from_secs(2);
        if state.ended.is_some_and(is_starting) {
            return Err(Error::new(Code::NoAnswer, id));
        }
        let mut machines = state.machines.iter();
        let found = machines.find(|(_, made)| made.id == id && made.power == Power::On);
        assert!(found.is_none_or(|(_, made)| !made.is_empty && !made.is_device));
        match found {
            Some((_, made)) if made.inside.is_locked => Err(Error::new(Code::Locked, id)),
            Some((name, made)) if !state.silent && !made.is_mute && !made.is_plain => {
                Ok(Box::new(Line {
                    fake: self.clone(),
                    machine: name.clone(),
                    asked: Vec::new(),
                    answer: None,
                }))
            }
            _ => Err(Error::new(Code::NoAnswer, id)),
        }
    }

    fn first_start(&self) -> Option<Duration> {
        Some(Duration::from_secs(2))
    }

    fn has_console(&self) -> bool {
        !self.state().without_console
    }

    fn proxy(&self, machine: &str, port: u32) -> String {
        format!("connect {machine} {port}")
    }

    fn access(&self, _: &str) -> Option<String> {
        self.state().is_container.then(|| "enter it".to_string())
    }
}

/// The console of a Linux in which `root` enters without a password.
struct Keyboard {
    fake: Fake,
    machine: String,
    line: String,
    said: Vec<u8>,
}

impl Write for Keyboard {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        for byte in content {
            match byte {
                b'\r' => {
                    let line = std::mem::take(&mut self.line);
                    let obeyed = self.fake.change(&self.machine, |made| {
                        match made.user.is_some() {
                            true if line == "exit" => made.user = None,
                            true if line.contains("sh $d/setup.sh") => made.is_plain = false,
                            false if line == "root" => made.user = Some(line),
                            _ => {}
                        }
                        made.user.is_some()
                    });
                    let prompt = match obeyed.is_ok_and(|is_in| is_in) {
                        true => "root@localhost:~# ",
                        false => "localhost login: ",
                    };
                    self.said.extend(format!("\r\n{prompt}").bytes());
                }
                0x03 | 0x15 => self.line.clear(),
                _ => {
                    self.line.push((*byte).into());
                    self.said.push(*byte);
                }
            }
        }
        Ok(content.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Keyboard {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if self.said.is_empty() {
            thread::sleep(Duration::from_millis(20));
            return Err(io::ErrorKind::TimedOut.into());
        }
        let size = target.len().min(self.said.len());
        target[..size].copy_from_slice(&self.said[..size]);
        self.said.drain(..size);
        Ok(size)
    }
}

/// What a router says when it waits for a command.
const PROMPT: &[u8] = b"root@OpenWrt:~# ";
const ACTIVATE: &[u8] = b"\r\n\r\nPlease press Enter to activate this console.\r\n";

/// The console of a router, which repeats what it reads and does nothing with it.
struct Cable {
    fake: Fake,
    ready: Instant,
    is_ready: bool,
    prompt: &'static [u8],
    /// It waits for a key, because its session has ended.
    is_closed: bool,
    said: Vec<u8>,
    line: Vec<u8>,
}

impl Write for Cable {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        // Nobody reads it while it starts.
        for byte in content.iter().filter(|_| self.is_ready) {
            match byte {
                0x15 => self.line.clear(),
                b'\r' | 0x03 => {
                    let line = String::from_utf8(std::mem::take(&mut self.line)).unwrap();
                    self.is_closed = line == "exit";
                    if self.is_closed {
                        self.said.extend(ACTIVATE);
                        continue;
                    }
                    if *byte == b'\r' && !line.is_empty() {
                        self.fake.state().typed.push(line);
                    }
                    self.said.extend([b"\r\n", self.prompt].concat());
                }
                _ if self.is_closed => {}
                _ => {
                    self.line.push(*byte);
                    self.said.push(*byte);
                }
            }
        }
        Ok(content.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Cable {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if !self.is_ready && Instant::now() >= self.ready {
            self.is_ready = true;
            self.said.extend(self.prompt);
        }
        if self.said.is_empty() {
            thread::sleep(Duration::from_millis(20));
            return Err(io::ErrorKind::TimedOut.into());
        }
        let size = target.len().min(self.said.len());
        target[..size].copy_from_slice(&self.said[..size]);
        self.said.drain(..size);
        Ok(size)
    }
}

/// A connection with the agent of a machine.
pub struct Line {
    pub fake: Fake,
    pub machine: String,
    pub asked: Vec<u8>,
    pub answer: Option<Cursor<Vec<u8>>>,
}

impl Line {
    fn get_stuck(&self) {
        let starts = || {
            let state = self.fake.state();
            let made = state.machines.get(&self.machine);
            made.filter(|made| made.power == Power::On)
                .map(|made| made.starts)
        };
        let (before, begun) = (starts(), Instant::now());
        while starts() == before && begun.elapsed() < Duration::from_secs(90) {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Write for Line {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.asked.write(content)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Line {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if self.answer.is_none() {
            let first = self.asked.split(|byte| *byte == b'\n').next().unwrap();
            let request: Value = serde_json::from_slice(first)?;
            let command = request["command"].as_str().unwrap_or_default();
            {
                let mut state = self.fake.state();
                if let Some((asked, times)) = &mut state.cut_at
                    && *times > 0
                    && (request["do"] == **asked || command.contains(asked.as_str()))
                {
                    *times -= 1;
                    return Err(io::ErrorKind::HostUnreachable.into());
                }
                if state.ends_at.is_some_and(|asked| request["do"] == asked) {
                    state.ends_at = None;
                    match state.ends_off {
                        true => state.machine(&self.machine).power = Power::Off,
                        false => state.ended = Some(Instant::now()),
                    }
                    return Err(io::ErrorKind::ConnectionReset.into());
                }
            }
            if request["do"] == "reach" {
                let address = request["address"].as_str().unwrap_or_default().to_string();
                let mut state = self.fake.state();
                state.reached.push((self.machine.clone(), address));
                let mut machines = state.machines.values();
                let open = machines.any(|made| made.inside.services.contains("web"));
                self.answer = Some(Cursor::new(
                    format!("{}\n", json!({ "open": open })).into_bytes(),
                ));
                drop(state);
                return self.read(target);
            }
            let endless = self.fake.state().endless.clone();
            if endless.is_some_and(|path| request["path"] == path) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let own = &request["environment"]["LEARNER_ACTIVATION_KEY"];
            if command.contains("registration-tool") {
                let mut state = self.fake.state();
                state.given.push((command.to_string(), own.clone()));
                state.last_limit = request["timeout"].as_u64().unwrap_or_default();
                if state.stuck.as_deref() == Some(command) {
                    drop(state);
                    self.get_stuck();
                    return Err(io::ErrorKind::TimedOut.into());
                }
                if state
                    .fails
                    .as_ref()
                    .is_some_and(|text| command.contains(text))
                {
                    let answer =
                        json!({ "code": 1, "output": format!("wrong: {own}"), "errors": "" });
                    drop(state);
                    self.answer = Some(Cursor::new(format!("{answer}\n").into_bytes()));
                    return self.read(target);
                }
            }
            if let Some(answer) = self.fake.install(&request, &self.asked[first.len() + 1..]) {
                self.answer = Some(Cursor::new(format!("{answer}\n").into_bytes()));
                return self.read(target);
            }
            let (used, is_old, slowness) = {
                let state = self.fake.state();
                (state.used_mib, state.is_old, state.slowness)
            };
            // What the program inside gives to everything, and what is asked for.
            let given = guest::PATIENCE.as_secs() + request["timeout"].as_u64().unwrap_or_default();
            let answer = self.fake.change(&self.machine, |made| {
                if command.contains("MemAvailable") {
                    let unused = made.memory_mib.saturating_sub(used);
                    return json!({ "code": 0, "output": unused.to_string() });
                }
                if request["do"] == "memory" {
                    return json!({ "available-mib": made.memory_mib.saturating_sub(used) });
                }
                if request["do"] == "power" {
                    match request["how"] == "restart" {
                        true => made.begin(),
                        false => made.power = Power::Off,
                    }
                    return json!({});
                }
                if command.contains("poweroff") {
                    made.power = Power::Off;
                }
                match request["do"].as_str() {
                    Some("hello") if is_old => json!({ "boot": made.starts.to_string() }),
                    Some("hello") => json!({
                        "boot": made.starts.to_string(),
                        "records": true,
                        "version": env!("CARGO_PKG_VERSION"),
                    }),
                    Some("links" | "renew") => json!({}),
                    Some("procedure") if is_old => json!({ "error": "KeyError: 'procedure'" }),
                    Some("record") if slowness > given => {
                        json!({ "error": "it takes too long" })
                    }
                    _ => made.inside.answer(&request),
                }
            });
            let answer = answer.map_err(|error| io::Error::other(error.to_string()))?;
            self.answer = Some(Cursor::new(format!("{answer}\n").into_bytes()));
        }
        self.answer.as_mut().unwrap().read(target)
    }
}

/// Where an installer writes what it does.
struct Port(Duration, Cursor<Vec<u8>>);

impl Read for Port {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        thread::sleep(std::mem::take(&mut self.0));
        self.1.read(target)
    }
}

impl Write for Port {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.1.write(content)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The computer of the learner, who can refuse to lose the internet.
#[derive(Clone, Default)]
pub struct Desk {
    /// Times that the learner has been asked to cut internet.
    pub asked: Arc<AtomicUsize>,
    pub refuses: Arc<AtomicBool>,
    pub is_cut: Arc<AtomicBool>,
    pub clock: Arc<Mutex<Option<Clock>>>,
}

pub struct Off(Arc<AtomicBool>);

impl Cut for Off {
    fn is_on(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl Drop for Off {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl Desktop for Desk {
    fn has_timer(&self) -> bool {
        true
    }

    fn show_timer(&self, _: String, clock: Clock) {
        *self.clock.lock().unwrap() = Some(clock);
    }

    fn can_cut(&self) -> bool {
        true
    }

    fn cut_internet(&self) -> Result<Box<dyn Cut>> {
        if self.refuses.load(Ordering::Relaxed) {
            return Err(Code::NoCut.into());
        }
        self.asked.fetch_add(1, Ordering::Relaxed);
        // The learner takes a while to answer.
        thread::sleep(Duration::from_millis(200));
        self.is_cut.store(true, Ordering::Relaxed);
        Ok(Box::new(Off(self.is_cut.clone())))
    }

    fn prepare_hyper_v(&self) -> Result<Prepared> {
        match self.refuses.load(Ordering::Relaxed) {
            true => Err(Code::HyperVNotPrepared.into()),
            false => Ok(Prepared {
                next: "restart",
                is_new: true,
            }),
        }
    }
}

/// The application with a certification, whose image is here.
pub struct Bench {
    pub fake: Fake,
    pub desk: Desk,
    pub app: Arc<App>,
    pub catalog: super::Catalog,
    pub folder: PathBuf,
    pub key: String,
}

pub const IMAGE: &str = "certifications/single-server/images/debian.toml";
/// Those of the certifications that these tests use.
pub const IMAGES: [&str; 4] = [
    IMAGE,
    "certifications/night-shift/images/debian.toml",
    "certifications/broken-start/images/debian.toml",
    "certifications/lighthouse/images/debian.toml",
];
/// What `beacon` runs to prepare itself, which these machines cannot do.
pub const APPLIED: &str = "python3 -c 'import urllib.request as r; print(r.urlopen(\\\"http://{{machine.control.address}}:8000/setup.sh\\\").read().decode())' > /tmp/setup.sh && sh -e /tmp/setup.sh";
pub const START: &str = "broken-start";
/// The last objective of `create-user`, and the same one asking for something to be written too.
pub const WRITTEN: (&str, &str, &str) = (
    "certifications/single-server/exercises/create-user.toml",
    "group = \"{{var.team}}\" } }]",
    "group = \"{{var.team}}\" } }]\naccepted = [\"{{var.team}} team\", \"the {{var.team}}\"]",
);
pub const SERVER: &str = "certifications/single-server/labs/server.toml";
pub const NETWORK: &str = "certifications/small-network/labs/network.toml";
pub const ROUTER: &str = "certifications/many-disks/images/openwrt.toml";

/// Nobody else can use it meanwhile, where the system has a way.
fn open_alone(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::File::options();
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    options.read(true).open(path)
}

/// The lab of a server also happens in the account of the learner. It cannot be in an exam without internet.
pub const ACCOUNT: [(&str, &str, &str); 3] = [
    (
        "certifications/single-server/exams/accounts.toml",
        "internet = \"lab-offline\"",
        "internet = \"allowed\"",
    ),
    (
        "certifications/single-server/exams/server.toml",
        "internet = \"lab-offline\"",
        "internet = \"allowed\"",
    ),
    (
        SERVER,
        "[[machines]]",
        r#"[cloud]
service = "aws"
permissions = ["Create networks"]
resources = ["AWS::EC2::VPC"]

[[machines]]"#,
    ),
];

/// With that of a single server.
pub fn bench(name: &str) -> Bench {
    bench_with(name, "single-server", &[])
}

/// With one whose labs have routers, some of them next to a server.
pub fn bench_with_routers(name: &str, changes: &[(&str, &str, &str)]) -> Bench {
    // Nothing is downloaded in the tests.
    let source = (
        ROUTER,
        "https://downloads.openwrt.org",
        "https://127.0.0.1:1",
    );
    let bench = bench_with(name, "many-disks", &[&[source], changes].concat());
    bench.fake.state().routers = Some(Duration::ZERO);
    bench.place_image_of(&bench.key, "openwrt");
    bench
}

/// `changes` are texts of the files of the catalog, with what replaces them.
pub fn bench_with(name: &str, id: &str, changes: &[(&str, &str, &str)]) -> Bench {
    let folder = super::workspace(name);
    let catalog = super::Catalog::serve(&folder);
    // Nothing is downloaded in the tests.
    let images = IMAGES.map(|image| (image, "https://cloud.debian.org", "https://127.0.0.1:1"));
    catalog.publish_all(&[&images, changes].concat());

    let (fake, desk) = (Fake::default(), Desk::default());
    let app = reopen(&folder, &fake, &desk);
    app.link(&catalog.address).unwrap();
    let key = catalog.key(id);
    super::bring(&app, &key);
    let bench = Bench {
        fake,
        desk,
        app,
        catalog,
        folder,
        key,
    };
    bench.place_image();
    bench
}

/// A disk without format, with the mark of one that can be started.
pub fn small_disk(seal: u8) -> Vec<u8> {
    let mut disk = vec![0; 3 * 1024 * 1024];
    disk[510..512].copy_from_slice(&[0x55, 0xaa]);
    disk[0] = seal;
    disk
}

/// The disc of an installer with these names, all of them in every folder.
pub fn disc(names: &[&str]) -> Vec<u8> {
    const SECTOR: usize = 2048;
    let mut disc = small_disk(0);
    disc[32769..32774].copy_from_slice(b"CD001");
    let entry = |name: &[u8]| {
        let mut entry = vec![0; (33 + name.len()).next_multiple_of(2)];
        entry[0] = entry.len() as u8;
        entry[2..6].copy_from_slice(&20u32.to_le_bytes());
        entry[10..14].copy_from_slice(&(SECTOR as u32).to_le_bytes());
        entry[25] = 2;
        entry[32] = name.len() as u8;
        entry[33..][..name.len()].copy_from_slice(name);
        entry
    };
    let folder: Vec<_> = names
        .iter()
        .flat_map(|name| entry(name.as_bytes()))
        .collect();
    disc[20 * SECTOR..][..SECTOR].fill(0);
    disc[20 * SECTOR..][..folder.len()].copy_from_slice(&folder);
    let root = entry(&[0]);
    disc[16 * SECTOR + 156..][..root.len()].copy_from_slice(&root);
    disc
}

/// A certification with Windows, with the installers that the learner has downloaded.
pub fn bench_with_windows(name: &str, changes: &[(&str, &str, &str)]) -> Bench {
    let bench = bench_with(name, "windows-office", changes);
    for image in ["server", "client"] {
        let path = bench.folder.join(format!("{image}.iso"));
        let choose = |names: &[&str]| {
            let mut installer = disc(names);
            installer[0] = image.as_bytes()[0];
            fs::write(&path, installer).unwrap();
            let path = path.to_str().unwrap();
            bench.app.choose_image(&bench.key, image, path)
        };
        let wrong = choose(&["IMAGES", "PXEBOOT"]).unwrap_err();
        assert_eq!(wrong.code, Code::ForeignInstaller);
        choose(&["SOURCES"]).unwrap();
        super::wait(&bench.app);
    }
    // It is not downloaded in the tests.
    let kept = platform::labs::windows::kept_server(&bench.app.paths);
    fs::write(kept, "ssh").unwrap();
    // It starts again before it says anything.
    bench.fake.state().said = Some("\n\ninstallation: begun\ninstallation: done\n".into());
    bench
}

/// Another place where the exercises can happen, with an account that already has something.
pub fn bench_with_account(name: &str, changes: &[(&str, &str, &str)]) -> (Bench, Fake) {
    let mut bench = bench_with(name, "other-environments", changes);
    let cloud = Fake::default();
    let mut space = Space::default();
    space.make("AWS::EC2::VPC", "mine", &Value::Null);
    cloud.state().account = Some(space);
    let all = Environments::new(vec![Arc::new(bench.fake.clone()), Arc::new(cloud.clone())]);
    bench.app = reopen_with(&bench.folder, all, &bench.desk);
    (bench, cloud)
}

/// A certification of a folder, and not of the web.
pub fn draft(name: &str, id: &str) -> Bench {
    let folder = super::workspace(name);
    let catalog = super::Catalog::serve(&folder);
    for image in IMAGES {
        catalog.change(image, "https://cloud.debian.org", "https://127.0.0.1:1");
    }
    let (fake, desk) = (Fake::default(), Desk::default());
    let app = reopen(&folder, &fake, &desk);
    let address = catalog.folder.to_str().unwrap();
    app.link(address).unwrap();
    let key = platform::paths::key(&[address, id]);
    app.install(&key).unwrap();
    let bench = Bench {
        fake,
        desk,
        app,
        catalog,
        folder,
        key,
    };
    bench.place_image();
    bench
}

pub fn follow(bench: &Bench) {
    let catalogs = platform::catalog::list(&bench.app.store).unwrap();
    let folder = PathBuf::from(&catalogs[0].address);
    bench.app.follow(&catalogs[0], &folder).unwrap();
}

pub fn reopen(folder: &Path, fake: &Fake, desk: &Desk) -> Arc<App> {
    reopen_with(
        folder,
        Environments::new(vec![Arc::new(fake.clone())]),
        desk,
    )
}

pub fn reopen_with(folder: &Path, environments: Environments, desk: &Desk) -> Arc<App> {
    let desk = Box::new(desk.clone());
    let app = super::open_on(&folder.join("app"), environments, desk);
    super::wait(&app);
    app
}

impl Bench {
    /// Leaves the image as if it had been downloaded before.
    pub fn place_image(&self) {
        self.place_image_of(&self.key, "debian");
    }

    pub fn place_image_of(&self, certification: &str, image: &str) {
        super::wait(&self.app);
        let content = self.app.content(certification, "es").unwrap();
        // The first one can be for another processor.
        let mut sources = list(&content.resolved["images"][image]["sources"]).iter();
        let source = sources.find(|source| source["architecture"] != "arm64");
        let source = source.unwrap_or(&Value::Null);
        let provider = match self.fake.is_remote() {
            true => "proxmox",
            false => "hyper-v",
        };
        let name = images::id(source, provider);
        let images = &self.app.paths.images;
        fs::write(images.join(&name).with_extension("base"), "disk").unwrap();
        fs::write(
            images.join(&name).with_extension("json"),
            r#"{"title":"Small"}"#,
        )
        .unwrap();
    }

    pub fn remove_image(&self) {
        let image = self.app.labs().unwrap()["images"][0]["id"].clone();
        self.app.remove_image(image.as_str().unwrap()).unwrap();
    }

    pub fn ask(&self, id: &str, attempt: Option<i64>) {
        let opened = self.app.open_exercise(&self.key, id, "es", attempt, false);
        opened.unwrap();
    }

    pub fn exercise(&self, id: &str) -> Value {
        super::wait(&self.app);
        self.app.exercise(&self.key, id, "es").unwrap()
    }

    pub fn open(&self, id: &str) -> Value {
        self.ask(id, None);
        let view = self.exercise(id);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view
    }

    pub fn labs(&self) -> Vec<Value> {
        super::wait(&self.app);
        self.app.labs().unwrap()["labs"].as_array().unwrap().clone()
    }

    pub fn lab(&self) -> String {
        self.labs()[0]["id"].as_str().unwrap().to_string()
    }

    pub fn grade(&self, id: &str) -> Value {
        self.app.grade(&self.lab()).unwrap();
        let view = self.exercise(id);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view["attempt"].clone()
    }

    pub fn value(&self, name: &str) -> String {
        self.app.lab(&self.lab()).unwrap().values["crew"][name].clone()
    }

    pub fn create_user(&self) {
        let [number, team, user] = ["number", "team", "user"].map(|name| self.value(name));
        self.fake
            .learner(&format!("useradd -m -u {number} -G {team} {user}"));
    }

    pub fn state(&self, id: &str) -> Value {
        let certification = self.app.certification(&self.key, "es").unwrap();
        let blocks = certification["blocks"].as_array().unwrap().iter();
        let mut exercises = blocks.flat_map(|block| block["exercises"].as_array().unwrap());
        exercises.find(|exercise| exercise["id"] == id).unwrap()["state"].clone()
    }

    pub fn assert_nothing_left(&self) {
        super::wait(&self.app);
        assert_eq!(self.fake.names(), Vec::<String>::new());
        for folder in ["labs", "staging"] {
            let mut files = fs::read_dir(self.folder.join("app").join(folder)).unwrap();
            assert!(files.next().is_none(), "{folder}");
        }
    }
}
