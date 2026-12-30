//! Containers of this computer, with Podman or Docker. Their files are kept as those of any machine,
//! but not what is running in them: one that is saved or goes back starts again.

mod engine;
mod inside;
#[cfg(test)]
mod pretended;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::computer;
use super::lab::{Lab, folder_of, host, is_id, mark, prefix_of};
use super::provider::{Capacity, Found, Inventory, Kind, NewMachine, Power, Provider, Stream};
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, patiently, write_synced, write_whole};
use engine::{CONTAINERS, Engine, IMAGES, NETWORKS};
pub use inside::{UNUSED_MEMORY, welcome};

const RECORD: &str = "container";
/// File of a lab that says in which engine its containers are.
const ENGINE: &str = "engine";
/// The most programs that a container can have at once. Without it, one could leave the computer without
/// room for any other.
const PROGRAMS: &str = "2048";
/// Time that the programs of a container have to end by themselves.
const GRACE: &str = "3";

/// Held while the record of a container changes. A lab that needs room changes those of the others.
static RECORDS: Mutex<()> = Mutex::new(());

pub struct Containers {
    labs: PathBuf,
    /// The program with which the new labs are made, once it has answered.
    engine: Mutex<Option<Engine>>,
}

/// Where the containers of a lab are. They stay in the engine that made them, although the learner
/// installs another one later, or only opens that one.
struct Home {
    engine: Engine,
    folder: PathBuf,
}

/// What is needed to make a container again, which is how it goes back to a point.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct Container {
    name: String,
    host: String,
    /// The one from which it is made now, which can be a point.
    image: String,
    memory_mib: u64,
    processors: u64,
    cards: Vec<Card>,
    /// It is the application who gives it its addresses, in each start.
    is_open: bool,
    has_internet: bool,
    /// Its process when its network was left as it should be.
    process: Option<u64>,
    /// Points that nothing needs, but whose image cannot be deleted while the container has it.
    stale: Vec<String>,
}

/// A card of a container. The records of before were a list with the first two.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
struct Card {
    /// Name of its network.
    network: String,
    /// With the size of its network.
    address: String,
    /// As twelve hexadecimal digits.
    #[serde(default)]
    hardware: String,
}

impl Card {
    fn host(&self) -> &str {
        host(&self.address)
    }

    fn is_ipv6(&self) -> bool {
        self.address.contains(':')
    }

    /// Name of the option that gives it its address, in both engines.
    fn option(&self) -> &'static str {
        if self.is_ipv6() { "ip6" } else { "ip" }
    }
}

impl Container {
    fn path(folder: &Path, name: &str) -> PathBuf {
        folder.join(format!("{name}.{RECORD}"))
    }

    fn save(&self, folder: &Path) -> Result<()> {
        let content = serde_json::to_vec_pretty(self)?;
        Ok(write_whole(&Self::path(folder, &self.name), &content)?)
    }

    /// Whether it is on, with its network as it should be. It is as the engine makes it when it is not the
    /// application who has started it, or when that did not end.
    fn is_ready(&self, facts: &Value) -> bool {
        let is_arranged = self.process == process(facts) || engine::orders(self).is_empty();
        power(facts) != Power::Off && is_arranged
    }

    /// Its own network with internet.
    fn outside(&self) -> String {
        outside(&self.name)
    }

    /// One of its files that are kept in this computer.
    fn file(&self, folder: &Path, file: &str) -> PathBuf {
        folder.join(format!("{}.{file}", self.name))
    }

    /// The same one, as it was in a point.
    fn file_of(&self, folder: &Path, point: &str, file: &str) -> PathBuf {
        folder.join(format!("{}.{point}.{file}", self.name))
    }

    /// Name of the image that keeps a point.
    fn point(&self, point: &str) -> String {
        format!("{}{point}", points(&self.name))
    }
}

fn outside(name: &str) -> String {
    format!("{name}-outside")
}

/// Start of the names of the images that keep the points of a container.
fn points(name: &str) -> String {
    format!("localhost/{name}:")
}

impl Containers {
    pub fn new(paths: &Paths) -> Self {
        Containers {
            labs: paths.labs.clone(),
            engine: Mutex::default(),
        }
    }

    /// The one of what is new.
    fn engine(&self) -> Result<Engine> {
        let mut known = self
            .engine
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if known.is_none() {
            *known = Some(Engine::find()?);
        }
        Ok(known.expect("it has just been found"))
    }

    /// Where the lab to which something belongs has its containers, by the name of that.
    fn home(&self, name: &str) -> Result<Home> {
        let home = Home::read(&folder_of(&self.labs, name)?)?;
        home.ok_or_else(|| Error::new(Code::MissingMachine, name))
    }

    /// The same for what is going to be made in a lab. The first thing decides it.
    fn settle(&self, folder: &Path) -> Result<Home> {
        if let Some(home) = Home::read(folder)? {
            return Ok(home);
        }
        let engine = self.engine()?;
        write_whole(&folder.join(ENGINE), engine.program().as_bytes())?;
        Ok(Home {
            engine,
            folder: folder.to_path_buf(),
        })
    }

    /// Does something with some containers of a lab, where they are.
    fn at_home(&self, names: &[&str], work: impl FnOnce(&Home) -> Result<()>) -> Result<()> {
        match names.first() {
            Some(first) => work(&self.home(first)?),
            None => Ok(()),
        }
    }

    /// The labs with containers that can have something whose name starts like this, by their identifiers,
    /// and where each one has them.
    fn homes(&self, prefix: &str) -> Result<impl Iterator<Item = (String, Result<Home>)>> {
        let labs = fs::read_dir(&self.labs)?.flatten().filter_map(move |lab| {
            let id = lab.file_name().to_string_lossy().into_owned();
            let own = prefix_of(&id);
            let is_asked = own.starts_with(prefix) || prefix.starts_with(&own);
            if !is_id(&id) || !is_asked {
                return None;
            }
            Some((id, Home::read(&lab.path()).transpose()?))
        });
        Ok(labs)
    }

    /// The engines in which there are labs.
    fn engines(&self) -> Result<BTreeSet<Engine>> {
        let prefix = mark();
        let engines = self
            .homes(&prefix)?
            .filter_map(|(_, home)| Some(home.ok()?.engine));
        Ok(engines.collect())
    }

    /// The containers of the labs that have their memory in an engine.
    fn on(&self, engine: Engine) -> impl Iterator<Item = Found> {
        // One that does not answer has nothing on that is known.
        let all = self.list_in(engine, &mark()).unwrap_or_default().machines;
        all.into_iter().filter(|found| found.power != Power::Off)
    }

    /// Everything whose name starts like this in an engine.
    fn list_in(&self, engine: Engine, prefix: &str) -> Result<Inventory> {
        let own = |all: &[&str]| -> Result<Vec<String>> {
            let names = engine.names(all)?.into_iter();
            Ok(names.filter(|name| name.starts_with(prefix)).collect())
        };
        let names = own(CONTAINERS)?;
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let networks = own(NETWORKS)?;
        let facts = match engine.facts(&names) {
            Ok(facts) => facts,
            // One of them has been deleted meanwhile.
            Err(_) => {
                let each = names.iter().filter_map(|name| engine.facts(&[name]).ok());
                each.flatten().collect()
            }
        };
        let mut points = match facts.is_empty() {
            true => BTreeMap::new(),
            false => engine.points()?,
        };
        let machines = facts.iter().map(|facts| {
            let name = name(facts);
            let known = self.home(name).and_then(|home| home.find(name));
            let is_halfway = known.as_ref().is_ok_and(|known| !known.is_ready(facts));
            Found {
                name: name.to_string(),
                id: name.to_string(),
                power: match power(facts) {
                    // Whoever turns on the lab ends it.
                    Power::On if is_halfway => Power::Moving,
                    power => power,
                },
                memory_mib: known.map_or_else(|_| memory(facts), |known| known.memory_mib),
                points: points.remove(name).unwrap_or_default(),
            }
        });
        Ok(Inventory {
            machines: machines.collect(),
            networks,
            ..Inventory::default()
        })
    }
}

/// Whether what an image starts needs someone to collect what ends in the container without anyone waiting for
/// it. It would stay there until nothing else fits. Bash does it by itself, and small shells do not. What is
/// not a shell is left as it is, because some have to be the first process.
fn is_careless(start: &[String]) -> bool {
    match start {
        [only] => matches!(only.rsplit('/').next(), Some("sh" | "ash" | "dash")),
        _ => false,
    }
}

impl Home {
    /// Nothing has been made in a lab without it.
    fn read(folder: &Path) -> Result<Option<Self>> {
        let name = match patiently(|| fs::read_to_string(folder.join(ENGINE))) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            name => name?,
        };
        let mut all = Engine::ALL.into_iter();
        let engine = all.find(|engine| engine.program() == name);
        let engine = engine.ok_or_else(|| Error::new(Code::NoContainers, name))?;
        Ok(Some(Home {
            engine,
            folder: folder.to_path_buf(),
        }))
    }

    fn find(&self, name: &str) -> Result<Container> {
        let record = patiently(|| fs::read(Container::path(&self.folder, name)));
        let record = record.map_err(|_| Error::new(Code::MissingMachine, name))?;
        Ok(serde_json::from_slice(&record)?)
    }

    /// Changes the record of a container, as it is now.
    fn change(&self, container: &mut Container, change: impl FnOnce(&mut Container)) -> Result<()> {
        let _turn = RECORDS.lock().unwrap_or_else(|broken| broken.into_inner());
        *container = self.find(&container.name)?;
        change(container);
        container.save(&self.folder)
    }

    fn create(&self, container: &Container) -> Result<()> {
        let Home { engine, folder } = self;
        let memory = format!("{}m", container.memory_mib);
        // Docker refuses more than it has, which can have changed since the lab was made.
        let most = engine.size().map_or(u64::MAX, |size| size.processors);
        let processors = container.processors.min(most).to_string();
        let mut arguments: Vec<String> = [
            "create",
            // What the image starts is what runs. If it is a shell, it waits for someone to write.
            "--interactive",
            "--tty",
            "--name",
            &container.name,
            "--hostname",
            &container.host,
            "--memory",
            &memory,
            "--memory-swap",
            &memory,
            "--cpus",
            &processors,
            "--pids-limit",
            PROGRAMS,
            // Both leave it out by themselves, unless someone has configured them in another way. With it, a
            // container could undo what closes its network.
            "--cap-drop",
            "NET_ADMIN",
        ]
        .map(str::to_string)
        .to_vec();
        for file in engine.own_files() {
            arguments.extend(engine.own_file(file, &container.file(folder, file))?);
        }
        let networks = engine.networks(&container.cards, container.is_open);
        arguments.extend(networks);
        arguments.push(container.image.clone());
        let start = engine.start_of(&container.image).unwrap_or_default();
        let mut collected = arguments.clone();
        collected.insert(1, "--init".to_string());
        // Podman can lack the program that does it.
        if !is_careless(&start) || engine.ask(&collected).is_err() {
            engine.ask(&arguments)?;
        }
        for card in engine.later_networks(&container.cards) {
            let address = format!("--{}", card.option());
            let order = ["network", "connect", &address, card.host()];
            engine.ask(&[&order[..], &[&card.network, &container.name]].concat())?;
        }
        Ok(())
    }

    /// Connects a container to the internet or takes it away. Only what its engine has just said of it
    /// tells whether it already is.
    fn connect_outside(&self, container: &Container, facts: &Value, on: bool) -> Result<()> {
        let outside = container.outside();
        let networks = &facts["NetworkSettings"]["Networks"];
        if networks.get(&outside).is_some() == on {
            return Ok(());
        }
        let order = if on { "connect" } else { "disconnect" };
        let order = ["network", order, &outside, &container.name];
        self.engine.ask(&order).map(drop)
    }

    /// Turns on a container, with its network as it should be. Returns what its engine knows of it then.
    fn turn_on(&self, container: &mut Container, facts: &Value) -> Result<Value> {
        let engine = self.engine;
        let name = container.name.clone();
        if power(facts) != Power::Off {
            engine.ask(&["stop", "--time", "0", &name])?;
        }
        // It only has it once it cannot reach the network of the learner.
        self.connect_outside(container, facts, false)?;
        engine.ask(&["start", &name])?;
        let arranged = self.arrange(container);
        if arranged.is_err() {
            // Nobody else is going to end it, if it has not done it by itself.
            let _ = engine.ask(&["kill", &name]);
        }
        arranged
    }

    /// Gives a container that has just started what the engine does not.
    fn arrange(&self, container: &mut Container) -> Result<Value> {
        let facts = self.engine.facts(&[&container.name])?.pop();
        let wrong = |code| Error::new(code, &container.name);
        let facts = facts.ok_or_else(|| wrong(Code::MissingMachine))?;
        let orders = engine::orders(container);
        if !orders.is_empty() {
            // What it runs could have already ended.
            let process = process(&facts).ok_or_else(|| wrong(Code::NoAnswer))?;
            self.engine.arrange(process, &orders)?;
            self.change(container, |container| container.process = Some(process))?;
        }
        if memory(&facts) != container.memory_mib {
            self.give_memory(container)?;
        }
        Ok(facts)
    }

    fn give_memory(&self, container: &Container) -> Result<()> {
        let memory = format!("{}m", container.memory_mib);
        let order = ["update", "--memory", &memory, "--memory-swap", &memory];
        let order = [&order[..], &[&container.name]].concat();
        self.engine.ask(&order).map(drop)
    }

    /// Freezes the containers that are on while something is done.
    fn frozen(&self, names: &[&str], work: impl FnOnce() -> Result<()>) -> Result<()> {
        let engine = self.engine;
        let facts = engine.facts(names)?;
        let is_on = |facts: &&Value| power(facts) == Power::On;
        let on: Vec<&str> = facts.iter().filter(is_on).map(name).collect();
        if on.is_empty() {
            return work();
        }
        let done = engine
            .ask(&[&["pause"], &on[..]].concat())
            .and_then(|_| work());
        let resumed = engine.ask(&[&["unpause"], &on[..]].concat());
        done.and(resumed.map(drop))
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        let mut container = self.find(machine)?;
        let image = container.point(point);
        let is_used = container.image == image;
        self.change(&mut container, |container| {
            container.stale.retain(|stale| stale != point);
            if is_used {
                container.stale.push(point.to_string());
            }
        })?;
        if is_used {
            return Ok(());
        }
        self.engine.remove_image(&image)?;
        for file in self.engine.own_files() {
            let file = container.file_of(&self.folder, point, file);
            match patiently(|| fs::remove_file(&file)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        Ok(())
    }
}

fn name(facts: &Value) -> &str {
    // Docker writes a bar before it.
    let name = facts["Name"].as_str().unwrap_or_default();
    name.trim_start_matches('/')
}

fn memory(facts: &Value) -> u64 {
    facts["HostConfig"]["Memory"].as_u64().unwrap_or(0) / (1024 * 1024)
}

/// The process of a container in its computer, while it is on.
fn process(facts: &Value) -> Option<u64> {
    facts["State"]["Pid"]
        .as_u64()
        .filter(|process| *process > 0)
}

fn power(facts: &Value) -> Power {
    let state = &facts["State"];
    match state["Status"].as_str().unwrap_or_default() {
        "running" => Power::On,
        "paused" | "restarting" | "stopping" | "removing" => Power::Moving,
        _ => Power::Off,
    }
}

impl Provider for Containers {
    fn name(&self) -> &'static str {
        "container"
    }

    fn kind(&self) -> Kind {
        Kind::Container
    }

    fn keeps_memory(&self) -> bool {
        false
    }

    fn check(&self) -> Result<()> {
        // It could have been closed since the last time.
        *self
            .engine
            .lock()
            .unwrap_or_else(|broken| broken.into_inner()) = None;
        self.engine().map(drop)
    }

    fn capacity(&self, folder: &Path) -> Result<Capacity> {
        let mut free = computer::capacity(folder)?;
        // One that does not answer says it when it is needed.
        if let Ok(size) = self.engine().and_then(Engine::size) {
            free.processors = free.processors.min(size.processors);
        }
        Ok(free)
    }

    fn promised_memory(&self) -> Result<u64> {
        let left = self.engines()?.into_iter().flat_map(|engine| {
            // A frozen one does not say what it has taken.
            let on = self.on(engine).filter(|found| found.power == Power::On);
            on.map(move |found| {
                // One that has just ended has not taken anything.
                let taken = inside::used_memory(engine, &found.name).unwrap_or(0);
                found.memory_mib.saturating_sub(taken)
            })
        });
        Ok(left.sum())
    }

    fn own_memory(&self) -> Result<Option<u64>> {
        let mut engines = self.engines()?;
        engines.extend(self.engine().ok());
        let left = engines.into_iter().filter_map(|engine| {
            let given: u64 = self.on(engine).map(|found| found.memory_mib).sum();
            Some(engine.size().ok()?.memory_mib.saturating_sub(given))
        });
        // It can be for a lab of any of them.
        Ok(left.max())
    }

    fn has(&self, base: &Path) -> Result<bool> {
        let engine = self.engine()?;
        let reference = fs::read_to_string(base)?;
        if engine.ask(&["image", "inspect", &reference]).is_ok() {
            return Ok(true);
        }
        // Without an answer, nobody knows it.
        engine.names(IMAGES).map(|_| false)
    }

    fn pull(
        &self,
        reference: &str,
        target: &Path,
        say: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<PathBuf> {
        self.engine()?.pull(reference, say)?;
        // The image stays in the engine. This only says which one it is.
        let target = target.with_extension(RECORD);
        write_synced(&target, reference.as_bytes())?;
        Ok(target)
    }

    fn forget(&self, base: &Path) -> Result<()> {
        let reference = fs::read_to_string(base)?;
        let (mut is_deleted, mut unanswered) = (false, None);
        for engine in Engine::ALL {
            if engine.ask(&["rmi", &reference]).is_ok() {
                is_deleted = true;
            } else if engine.is_installed()
                && let Err(error) = engine.names(IMAGES)
            {
                unanswered = Some(error);
            }
            // Others can be using it, or have deleted it. It is not only of the application.
        }
        match unanswered {
            Some(error) if !is_deleted => Err(error),
            _ => Ok(()),
        }
    }

    fn check_internet(&self) -> Result<()> {
        self.engine()?.check_internet()
    }

    fn has_ipv6(&self) -> bool {
        // Without an engine, what is missing is said when it is needed.
        self.engine().map_or(true, Engine::is_recent)
    }

    fn has_full_networks(&self) -> bool {
        self.engine().map_or(true, Engine::is_recent)
    }

    fn create_network(&self, name: &str, range: &str) -> Result<()> {
        let folder = folder_of(&self.labs, name)?;
        let lab = Lab::read(&folder)?;
        let cards = lab.machines.iter().flat_map(|machine| &machine.cards);
        let used = cards.filter_map(|card| card.host()?.parse().ok());
        let home = self.settle(&folder)?;
        home.engine.create_network(name, range, &used.collect())
    }

    fn create_machine(&self, machine: &NewMachine) -> Result<String> {
        let home = self.settle(machine.folder)?;
        let engine = home.engine;
        let cards = machine.cards.iter().map(|card| Card {
            network: card.network.to_string(),
            address: card.address.to_string(),
            hardware: card.hardware.to_string(),
        });
        let container = Container {
            name: machine.name.to_string(),
            host: machine.host.to_string(),
            image: fs::read_to_string(machine.base.ok_or(Code::NotSupported)?)?,
            memory_mib: machine.memory_mib,
            processors: machine.processors,
            cards: cards.collect(),
            is_open: engine.is_open(),
            has_internet: machine.internet.is_some(),
            process: None,
            stale: Vec::new(),
        };
        container.save(machine.folder)?;
        let hosts = "127.0.0.1\tlocalhost\n::1\tlocalhost ip6-localhost ip6-loopback\n127.0.1.1\t";
        let hosts = format!("{hosts}{}\n", machine.host);
        for file in engine.own_files() {
            let content = if *file == "hosts" { hosts.as_str() } else { "" };
            write_synced(&container.file(machine.folder, file), content.as_bytes())?;
        }
        if container.has_internet {
            engine.create_outside(&container.outside())?;
        }
        home.create(&container)?;
        // Its identifier changes when it goes back, and its name does not.
        Ok(container.name)
    }

    fn is_absent(&self, folder: &Path) -> bool {
        matches!(Home::read(folder), Ok(Some(home)) if !home.engine.is_installed())
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let mut all = Inventory::default();
        let mut engines = BTreeMap::<_, Vec<_>>::new();
        let mut asked = 0;
        for (id, home) in self.homes(prefix)? {
            asked += 1;
            match home {
                Ok(home) => engines.entry(home.engine).or_default().push(id),
                Err(error) => all.add(vec![id], Err(error)),
            }
        }
        for (engine, labs) in engines {
            all.add(labs, self.list_in(engine, prefix));
        }
        all.answered(asked)
    }

    fn start(&self, machines: &[&str], internet: bool) -> Result<()> {
        self.at_home(machines, |home| {
            let engine = home.engine;
            for mut facts in engine.facts(machines)? {
                let mut container = home.find(name(&facts))?;
                if power(&facts) == Power::Moving {
                    engine.ask(&["unpause", name(&facts)])?;
                }
                if !container.is_ready(&facts) {
                    facts = home.turn_on(&mut container, &facts)?;
                }
                if container.has_internet {
                    home.connect_outside(&container, &facts, internet)?;
                }
            }
            Ok(())
        })
    }

    fn cut_internet(&self, machines: &[&str]) -> Result<()> {
        self.at_home(machines, |home| {
            let all = home.engine.facts(machines)?;
            let mut each = all.iter();
            each.try_for_each(|facts| {
                let container = home.find(name(facts))?;
                home.connect_outside(&container, facts, false)
            })
        })
    }

    /// What was running is lost, as when it is turned off.
    fn save(&self, machines: &[&str]) -> Result<()> {
        self.at_home(machines, |Home { engine, .. }| {
            for facts in engine.facts(machines)? {
                if power(&facts) == Power::Moving {
                    engine.ask(&["unpause", name(&facts)])?;
                }
            }
            let arguments = [&["stop", "--time", GRACE], machines].concat();
            engine.ask(&arguments).map(drop)
        })
    }

    fn stop(&self, machine: &str) -> Result<bool> {
        let order = ["stop", "--time", GRACE, machine];
        self.home(machine)?.engine.ask(&order)?;
        Ok(true)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        let engine = self.home(machine)?.engine;
        match engine.facts(&[machine])?.first().map(power) {
            Some(Power::Off) | None => Ok(()),
            _ => engine.ask(&["kill", machine]).map(drop),
        }
    }

    fn eject(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()> {
        let home = self.home(machine)?;
        let mut container = home.find(machine)?;
        container.memory_mib = memory_mib;
        // Otherwise it receives it when it starts.
        let facts = home.engine.facts(&[machine])?;
        if facts.first().map(power) != Some(Power::Off) {
            home.give_memory(&container)?;
        }
        home.change(&mut container, |container| {
            container.memory_mib = memory_mib
        })
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        self.at_home(machines, |home| {
            let Home { engine, folder } = home;
            home.frozen(machines, || {
                for name in machines {
                    let container = home.find(name)?;
                    for file in engine.own_files() {
                        let kept = container.file_of(folder, point, file);
                        fs::copy(container.file(folder, file), kept)?;
                    }
                    engine.ask(&["commit", name, &container.point(point)])?;
                }
                Ok(())
            })
        })
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        self.at_home(machines, |home| {
            let Home { engine, folder } = home;
            for name in machines {
                let mut container = home.find(name)?;
                engine.remove(name)?;
                home.change(&mut container, |container| {
                    container.image = container.point(point);
                })?;
                // They are the same files, because the container could be reading them.
                for file in engine.own_files() {
                    let kept = container.file_of(folder, point, file);
                    fs::copy(kept, container.file(folder, file))?;
                }
                home.create(&container)?;
                for stale in &container.stale {
                    home.remove_point(name, stale)?;
                }
            }
            Ok(())
        })
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        self.home(machine)?.remove_point(machine, point)
    }

    fn remove_machine(&self, machine: &str, folder: &Path) -> Result<()> {
        // Only what the application wrote down before making it.
        let record = Container::path(folder, machine);
        let home = Home::read(folder)?.filter(|_| record.exists());
        let Some(Home { engine, .. }) = home else {
            return Ok(());
        };
        engine.remove(machine)?;
        for point in engine.points()?.remove(machine).unwrap_or_default() {
            engine.remove_image(&format!("{}{point}", points(machine)))?;
        }
        engine.remove_network(&outside(machine))?;
        for entry in fs::read_dir(folder)?.flatten() {
            let file = entry.file_name();
            let file = file.to_string_lossy();
            let is_own = |own: &&str| file.ends_with(&format!(".{own}"));
            if file.starts_with(&format!("{machine}.")) && engine.own_files().iter().any(is_own) {
                patiently(|| fs::remove_file(entry.path()))?;
            }
        }
        Ok(patiently(|| fs::remove_file(&record))?)
    }

    fn remove_network(&self, name: &str) -> Result<()> {
        match Home::read(&folder_of(&self.labs, name)?)? {
            Some(home) => home.engine.remove_network(name),
            None => Ok(()),
        }
    }

    /// There is no program inside that answers, because the image could not have what it needs. What
    /// is asked to it is done from here.
    fn connect(&self, id: &str, _: u32, _: Duration) -> Result<Box<dyn Stream>> {
        Ok(Box::new(Conversation {
            engine: self.home(id)?.engine,
            machine: id.to_string(),
            asked: Vec::new(),
            answer: None,
        }))
    }

    fn proxy(&self, _: &str, _: u32) -> String {
        String::new()
    }

    fn access(&self, machine: &str) -> Option<String> {
        let program = self.home(machine).ok()?.engine.program();
        let entrance = inside::entrance();
        Some(format!("{program} exec -it {machine} {entrance}"))
    }

    fn reach_port(&self, machine: &str, port: u64) -> Option<Command> {
        let mut command = Command::new(self.home(machine).ok()?.engine.program());
        command
            .args(["exec", "-i", machine, "sh", "-c", inside::JOIN, "sh"])
            .arg(port.to_string());
        Some(command)
    }

    fn refuse_without_ports(&self, machine: &str) -> Result<()> {
        inside::refuse_without_ports(self.home(machine)?.engine, machine)
    }
}

/// A question and its answer, as with the program that the other machines have inside.
struct Conversation {
    engine: Engine,
    machine: String,
    asked: Vec<u8>,
    answer: Option<Cursor<Vec<u8>>>,
}

impl Write for Conversation {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.asked.write(content)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Conversation {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if self.answer.is_none() {
            let end = self.asked.iter().position(|byte| *byte == b'\n');
            let end = end.ok_or(io::ErrorKind::InvalidData)?;
            let request: Value = serde_json::from_slice(&self.asked[..end])?;
            let content = &self.asked[end + 1..];
            let answer = match inside::answer(self.engine, &self.machine, &request, content) {
                Ok(answer) => answer,
                Err(error) if error.code == Code::NoAnswer => {
                    return Err(io::Error::other(error.detail));
                }
                Err(error) => json!({ "error": error.detail }),
            };
            self.answer = Some(Cursor::new(format!("{answer}\n").into_bytes()));
        }
        self.answer
            .as_mut()
            .expect("it has just been written")
            .read(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::labs::lab::new_id;
    use crate::labs::provider::{Firmware, NewCard};

    /// The labs of a folder, and some of them.
    struct Bench {
        paths: Paths,
        containers: Containers,
    }

    impl Bench {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(crate::paths::unique());
            let paths = Paths::create(&folder).unwrap();
            let containers = Containers::new(&paths);
            Bench { paths, containers }
        }

        /// Makes a lab with a container and its network, whose names end in `box` and `net`.
        fn make(&self, internet: Option<&str>) -> Lab {
            let lab = Lab {
                id: new_id(),
                environment: self.containers.name().to_string(),
                ..Lab::default()
            };
            lab.save(&self.paths).unwrap();
            let (network, name) = (self.name(&lab, "net"), self.name(&lab, "box"));
            self.containers.check().unwrap();
            let base = self.paths.images.join("base");
            fs::write(&base, "image").unwrap();
            let range = "10.0.1.0/24";
            self.containers.create_network(&network, range).unwrap();
            let machine = NewMachine {
                name: &name,
                host: "box",
                folder: &lab.folder(&self.paths),
                base: Some(&base),
                seed: None,
                files: &[],
                memory_mib: 64,
                memory_limit_mib: 64,
                processors: 4,
                disk_gib: 1,
                extra_disks_gib: Vec::new(),
                extra_bases: &[],
                cards: vec![NewCard {
                    network: &network,
                    hardware: "021F3C005A9E",
                    address: "10.0.1.5/24",
                }],
                internet,
                nested: false,
                firmware: Firmware::Any,
                is_windows: false,
                by_network: false,
            };
            self.containers.create_machine(&machine).unwrap();
            self.containers.start(&[&name], internet.is_some()).unwrap();
            lab
        }

        fn name(&self, lab: &Lab, what: &str) -> String {
            format!("{}{what}", lab.prefix())
        }

        fn delete(&self, lab: &Lab) -> Result<()> {
            let (network, name) = (self.name(lab, "net"), self.name(lab, "box"));
            let folder = lab.folder(&self.paths);
            self.containers.remove_machine(&name, &folder)?;
            self.containers.remove_network(&network)
        }

        /// In the order of their names.
        fn powers(&self, prefix: &str) -> Vec<(String, Power)> {
            let mut found = self.containers.list(prefix).unwrap().machines;
            found.sort_by(|one, other| one.name.cmp(&other.name));
            let found = found.into_iter();
            found.map(|found| (found.name, found.power)).collect()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.paths.root());
        }
    }

    #[test]
    fn each_lab_stays_in_its_engine() {
        let bench = Bench::new();
        let containers = &bench.containers;
        pretended::install(Engine::Docker);
        let first = bench.make(None);
        let name = bench.name(&first, "box");
        containers.add_point(&[&name], "start").unwrap();
        // The learner installs the one that is preferred for what is new.
        pretended::install(Engine::Podman);
        let second = bench.make(None);
        let other = bench.name(&second, "box");
        let on = |name: &str| (name.to_string(), Power::On);
        assert_eq!(bench.powers(&first.prefix()), [on(&name)]);
        let mut all = [&name, &other];
        all.sort();
        assert_eq!(bench.powers(&mark()), all.map(|name| on(name)));
        assert!(containers.access(&name).unwrap().starts_with("docker "));
        assert!(containers.access(&other).unwrap().starts_with("podman "));
        // What the first one still had to make, too.
        let late = bench.name(&first, "late");
        containers.create_network(&late, "10.0.2.0/24").unwrap();
        pretended::with(Engine::Docker, |docker| {
            assert!(docker.networks.contains(&late));
        });
        containers.remove_network(&late).unwrap();
        containers.restore_point(&[&name], "start").unwrap();
        containers.start(&[&name], false).unwrap();

        // While one is closed, only its labs are not known, and nothing of them is taken as deleted.
        pretended::with(Engine::Docker, |docker| docker.is_closed = true);
        let found = containers.list(&mark()).unwrap();
        assert_eq!(found.silent, [first.id.as_str()]);
        assert_eq!(found.machines[0].name, other);
        assert!(containers.promised_memory().is_ok());
        assert!(containers.list(&first.prefix()).is_err());
        assert!(bench.delete(&first).is_err());
        // The learner has to know which one to open, although the other one answers.
        let closed = containers.start(&[&name], false).unwrap_err();
        assert_eq!(closed.code, Code::ClosedEngine);
        assert_eq!(closed.facts, json!({ "engine": "Docker" }));
        let network = bench.name(&first, "net");
        assert!(containers.remove_network(&network).is_err());

        pretended::with(Engine::Docker, |docker| docker.is_closed = false);
        for (lab, engine) in [(&first, Engine::Docker), (&second, Engine::Podman)] {
            bench.delete(lab).unwrap();
            pretended::with(engine, |engine| {
                assert!(engine.containers.is_empty() && engine.networks.is_empty());
                assert_eq!(engine.images, Default::default());
            });
        }
    }

    #[test]
    fn what_is_wrong_in_the_folder_of_the_labs_only_hides_itself() {
        let bench = Bench::new();
        pretended::install(Engine::Docker);
        let [first, second] = [bench.make(None), bench.make(None)];
        // The programs that show folders leave files in them.
        fs::write(bench.paths.labs.join(".directory"), "").unwrap();
        fs::write(first.folder(&bench.paths).join(ENGINE), "").unwrap();
        let found = bench.containers.list(&mark()).unwrap();
        assert_eq!(found.silent, [first.id.as_str()]);
        let is_found = |lab: &Lab| {
            let name = bench.name(lab, "box");
            found.machines.iter().any(|found| found.name == name)
        };
        assert!(is_found(&second));
        assert!(bench.containers.list(&first.prefix()).is_err());
        assert!(bench.containers.promised_memory().is_ok());
    }

    #[test]
    fn what_is_changed_at_once_in_a_record_is_not_lost() {
        let bench = Bench::new();
        pretended::install(Engine::Docker);
        let lab = bench.make(None);
        let home = Home::read(&lab.folder(&bench.paths)).unwrap().unwrap();
        let container = home.find(&bench.name(&lab, "box")).unwrap();
        let repeat = |change: fn(&mut Container, u64)| {
            let (home, mut container) = (&home, container.clone());
            move || {
                for number in 1..=50 {
                    home.change(&mut container, |container| change(container, number))
                        .unwrap();
                }
            }
        };
        std::thread::scope(|scope| {
            scope.spawn(repeat(|container, number| container.memory_mib = number));
            scope.spawn(repeat(|container, number| container.process = Some(number)));
        });
        let container = home.find(&container.name).unwrap();
        assert_eq!((container.memory_mib, container.process), (50, Some(50)));
    }

    #[test]
    fn one_that_ends_at_once_says_so() {
        let bench = Bench::new();
        pretended::install(Engine::Podman);
        let lab = bench.make(Some("10.9.9.2/24"));
        let name = bench.name(&lab, "box");
        bench.containers.cut_power(&name).unwrap();
        pretended::with(Engine::Podman, |podman| podman.is_brief = true);
        let failed = bench.containers.start(&[&name], false).unwrap_err();
        assert_eq!((failed.code, failed.detail), (Code::NoAnswer, name));
    }

    #[test]
    fn a_lab_only_misses_the_engine_that_made_it() {
        let bench = Bench::new();
        pretended::install(Engine::Docker);
        let lab = bench.make(None);
        let folder = lab.folder(&bench.paths);
        assert!(!bench.containers.is_absent(&folder));
        pretended::install(Engine::Podman);
        pretended::uninstall(Engine::Docker);
        assert!(bench.containers.is_absent(&folder));
    }

    #[test]
    fn the_engine_knows_who_has_internet() {
        let bench = Bench::new();
        let containers = &bench.containers;
        pretended::install(Engine::Podman);
        let lab = bench.make(Some("10.9.9.2/24"));
        let name = bench.name(&lab, "box");
        let outside = outside(&name);
        // What an order leaves done when the application ends in the middle of it.
        let change = |on: bool| {
            pretended::with(Engine::Podman, |podman| {
                let networks = &mut podman.containers.get_mut(&name).unwrap().networks;
                match on {
                    true => networks.insert(outside.clone()),
                    false => networks.remove(&outside),
                }
            })
        };
        let look = |has: bool| {
            pretended::with(Engine::Podman, |podman| {
                let made = &podman.containers[&name];
                assert_eq!(made.networks.contains(&outside), has);
                // Until its network is closed, it would reach that of the learner.
                assert!(!made.first_networks.contains(&outside));
            });
        };
        look(true);
        containers.cut_power(&name).unwrap();
        assert!(change(false));
        containers.start(&[&name], true).unwrap();
        look(true);
        containers.cut_internet(&[&name]).unwrap();
        look(false);
        assert!(change(true));
        containers.cut_internet(&[&name]).unwrap();
        look(false);
        containers.cut_power(&name).unwrap();
        assert!(change(true));
        containers.start(&[&name], true).unwrap();
        look(true);
        containers.start(&[&name], false).unwrap();
        look(false);
    }

    #[test]
    fn one_whose_network_is_not_ready_is_not_on() {
        let bench = Bench::new();
        let containers = &bench.containers;
        pretended::install(Engine::Podman);
        let lab = bench.make(Some("10.9.9.2/24"));
        let name = bench.name(&lab, "box");
        let power = || bench.powers(&lab.prefix())[0].1;
        let ask = |orders: &[&str]| {
            pretended::with(Engine::Podman, |podman| {
                for order in orders {
                    podman.ask(&[order, &name]);
                }
            })
        };
        let process = || {
            pretended::with(Engine::Podman, |podman| {
                let process = podman.containers[&name].process;
                assert!(podman.arranged.contains(&process));
                process
            })
        };
        assert_eq!(power(), Power::On);
        // The learner restarts it, or the application ends before its network is as it should be.
        let first = process();
        ask(&["kill", "start"]);
        assert_eq!(power(), Power::Moving);
        containers.start(&[&name], true).unwrap();
        assert_eq!(power(), Power::On);
        assert_ne!(process(), first);
        // One that was only frozen goes on with what it had.
        let last = process();
        ask(&["pause"]);
        assert_eq!(power(), Power::Moving);
        containers.start(&[&name], true).unwrap();
        assert_eq!((power(), process()), (Power::On, last));
        ask(&["kill", "start", "pause"]);
        containers.start(&[&name], true).unwrap();
        assert_eq!(power(), Power::On);
        assert_ne!(process(), last);
        ask(&["kill", "start"]);
        containers.save(&[&name]).unwrap();
        assert_eq!(power(), Power::Off);
    }

    #[test]
    fn the_labs_only_have_what_their_engine_has() {
        let bench = Bench::new();
        let containers = &bench.containers;
        let left = || containers.own_memory().unwrap().unwrap();
        pretended::install(Engine::Docker);
        let limit = |processors: u64, memory_mib: u64| {
            pretended::with(Engine::Docker, |docker| {
                (docker.processors, docker.memory_mib) = (processors, memory_mib);
            });
        };
        limit(1, 2048);
        // It asks for four processors, and so does the point.
        let lab = bench.make(None);
        let name = bench.name(&lab, "box");
        containers.add_point(&[&name], "start").unwrap();
        containers.restore_point(&[&name], "start").unwrap();
        containers.start(&[&name], false).unwrap();
        let free = containers.capacity(&bench.paths.labs).unwrap();
        assert_eq!(free.processors, 1);
        // What it has been given is no longer free, even if it still has not taken it.
        pretended::with(Engine::Docker, |docker| {
            docker.containers.get_mut(&name).unwrap().used_mib = 48;
        });
        assert_eq!(containers.promised_memory().unwrap(), 64 - 48);
        assert_eq!(left(), 2048 - 64);
        containers.cut_power(&name).unwrap();
        assert_eq!(left(), 2048);
        // One that is smaller does not take anything from the labs that are in another one.
        pretended::install(Engine::Podman);
        pretended::with(Engine::Podman, |podman| podman.memory_mib = 256);
        containers.check().unwrap();
        assert_eq!(left(), 2048);
    }

    #[test]
    fn a_small_shell_has_who_collects_what_ends() {
        let bench = Bench::new();
        pretended::install(Engine::Podman);
        let is_collected = |start: &[&str], can: bool| {
            let start = start.iter().map(|word| word.to_string()).collect();
            pretended::with(Engine::Podman, |podman| {
                (podman.start, podman.can_collect) = (start, can);
            });
            let lab = bench.make(None);
            let name = bench.name(&lab, "box");
            pretended::with(Engine::Podman, |podman| {
                podman.containers[&name].is_collected
            })
        };
        assert!(is_collected(&["/bin/sh"], true));
        // It is made all the same without the program that does it.
        assert!(!is_collected(&["/bin/sh"], false));
        // These do it by themselves, or have to be the first ones.
        for start in [&["bash"][..], &["/init"], &["sh", "-c", "exec /init"], &[]] {
            assert!(!is_collected(start, true), "{start:?}");
        }
    }

    #[test]
    fn an_image_is_looked_for_in_the_engine_that_is_used_now() {
        let bench = Bench::new();
        let base = bench.paths.images.join("base");
        fs::write(&base, "image").unwrap();
        pretended::install(Engine::Docker);
        pretended::with(Engine::Docker, |docker| {
            docker.images.insert("image".into())
        });
        assert!(bench.containers.has(&base).unwrap());
        pretended::install(Engine::Podman);
        bench.containers.check().unwrap();
        assert!(!bench.containers.has(&base).unwrap());
        // Nor is it taken as missing without an answer.
        pretended::with(Engine::Podman, |podman| podman.is_closed = true);
        assert!(bench.containers.has(&base).is_err());
        bench.containers.forget(&base).unwrap();
        pretended::with(Engine::Docker, |docker| assert!(docker.images.is_empty()));
    }

    #[test]
    fn an_image_is_not_forgotten_while_its_engine_is_closed() {
        let bench = Bench::new();
        let base = bench.paths.images.join("base");
        fs::write(&base, "image").unwrap();
        pretended::install(Engine::Docker);
        pretended::with(Engine::Docker, |docker| {
            docker.images.insert("image".into());
            docker.is_closed = true;
        });
        let refused = bench.containers.forget(&base).unwrap_err();
        assert_eq!(refused.code, Code::ClosedEngine);
        pretended::with(Engine::Docker, |docker| docker.is_closed = false);
        bench.containers.forget(&base).unwrap();
        pretended::with(Engine::Docker, |docker| assert!(docker.images.is_empty()));
        // Someone else had already deleted it.
        bench.containers.forget(&base).unwrap();
        // Whoever cannot open it any more uninstalls it.
        pretended::install(Engine::Podman);
        pretended::with(Engine::Docker, |docker| docker.is_closed = true);
        assert!(bench.containers.forget(&base).is_err());
        pretended::uninstall(Engine::Docker);
        bench.containers.forget(&base).unwrap();
    }

    #[test]
    fn the_records_of_before_are_read() {
        let old = json!({
            "name": "lab-web", "host": "web", "image": "web", "memory-mib": 64, "processors": 1,
            "cards": [["front", "10.0.1.5/24"]], "is-open": true, "has-internet": false,
            "stale": [],
        });
        let container: Container = serde_json::from_value(old).unwrap();
        let card = &container.cards[0];
        assert_eq!((&*card.network, card.host()), ("front", "10.0.1.5"));
        assert_eq!(card.hardware, "");
    }
}
