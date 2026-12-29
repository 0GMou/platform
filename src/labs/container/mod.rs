//! Containers of this computer, with Podman or Docker. Their files are kept as those of any machine,
//! but not what is running in them: one that is saved or goes back starts again.

mod engine;
mod inside;

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use standard::certification::list;

use super::computer;
use super::lab::{Lab, folder_of, host};
use super::provider::{Capacity, Found, Inventory, Kind, NewMachine, Power, Provider, Stream};
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, write_synced, write_whole};
use engine::Engine;
pub use inside::{UNUSED_MEMORY, welcome};

const RECORD: &str = "container";
/// The most programs that a container can have at once. Without it, one could leave the computer without
/// room for any other.
const PROGRAMS: &str = "2048";
/// Time that the programs of a container have to end by themselves.
const GRACE: &str = "3";

pub struct Containers {
    labs: PathBuf,
    /// The program that is used, once it has answered.
    engine: Mutex<Option<Engine>>,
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
    /// It is only connected to the internet once it cannot reach the network of the learner.
    is_connected: bool,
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

    fn find(&self, name: &str) -> Result<(PathBuf, Container)> {
        for lab in fs::read_dir(&self.labs)?.flatten() {
            if let Ok(record) = fs::read(Container::path(&lab.path(), name)) {
                return Ok((lab.path(), serde_json::from_slice(&record)?));
            }
        }
        Err(Error::new(Code::MissingMachine, name))
    }

    /// What the engine knows of some containers.
    fn facts(&self, names: &[&str]) -> Result<Vec<Value>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let arguments = [&["container", "inspect"], names].concat();
        let said = self.engine()?.ask(&arguments)?;
        let facts = serde_json::from_str::<Value>(&said);
        let facts = facts.map_err(|error| Error::new(Code::Hypervisor, error))?;
        Ok(list(&facts).to_vec())
    }

    fn create(&self, folder: &Path, container: &Container) -> Result<()> {
        let engine = self.engine()?;
        let memory = format!("{}m", container.memory_mib);
        let processors = container.processors.to_string();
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
        engine.ask(&arguments)?;
        for card in engine.later_networks(&container.cards) {
            let address = format!("--{}", card.option());
            let order = ["network", "connect", &address, card.host()];
            engine.ask(&[&order[..], &[&card.network, &container.name]].concat())?;
        }
        Ok(())
    }

    /// Connects a container to the internet or takes it away.
    fn connect_outside(&self, folder: &Path, container: &mut Container, on: bool) -> Result<()> {
        if container.is_connected == on {
            return Ok(());
        }
        let order = if on { "connect" } else { "disconnect" };
        let outside = container.outside();
        self.engine()?
            .ask(&["network", order, &outside, &container.name])?;
        container.is_connected = on;
        container.save(folder)
    }

    fn give_memory(&self, container: &Container) -> Result<()> {
        let memory = format!("{}m", container.memory_mib);
        let order = ["update", "--memory", &memory, "--memory-swap", &memory];
        let order = [&order[..], &[&container.name]].concat();
        self.engine()?.ask(&order).map(drop)
    }

    /// Freezes the containers that are on while something is done.
    fn frozen(&self, names: &[&str], work: impl FnOnce() -> Result<()>) -> Result<()> {
        let engine = self.engine()?;
        let facts = self.facts(names)?;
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

    /// Points of each container, by the name of the container.
    fn points(&self) -> Result<BTreeMap<String, Vec<String>>> {
        let format = "{{.Repository}}:{{.Tag}}";
        let said = self.engine()?.ask(&["images", "--format", format])?;
        let mut points: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for image in said.lines() {
            // Docker does not write the first part.
            let image = image.strip_prefix("localhost/").unwrap_or(image);
            if let Some((name, point)) = image.split_once(':') {
                let own = points.entry(name.to_string()).or_default();
                own.push(point.to_string());
            }
        }
        Ok(points)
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
        computer::capacity(folder)
    }

    fn promised_memory(&self) -> Result<u64> {
        let all = self.list(&super::lab::mark())?.machines;
        let on = all.iter().filter(|found| found.power == Power::On);
        let engine = self.engine()?;
        // One that has just ended has not taken anything.
        let left = on.map(|found| {
            let used = inside::used_memory(engine, &found.name).unwrap_or(0);
            found.memory_mib.saturating_sub(used)
        });
        Ok(left.sum())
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
        // Others can be using it, or have deleted it. It is not only of the application.
        if let Ok(engine) = self.engine() {
            let _ = engine.ask(&["rmi", &reference]);
        }
        Ok(())
    }

    fn check_internet(&self) -> Result<()> {
        self.engine()?.check_internet()
    }

    fn has_ipv6(&self) -> bool {
        // Without an engine, what is missing is said when it is needed.
        self.engine().map_or(true, Engine::has_ipv6)
    }

    fn create_network(&self, name: &str, range: &str) -> Result<()> {
        let lab = Lab::read(&folder_of(&self.labs, name)?)?;
        let cards = lab.machines.iter().flat_map(|machine| &machine.cards);
        let used = cards.filter_map(|card| card.host()?.parse().ok());
        self.engine()?.create_network(name, range, &used.collect())
    }

    fn create_machine(&self, machine: &NewMachine) -> Result<String> {
        let engine = self.engine()?;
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
            is_connected: false,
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
        self.create(machine.folder, &container)?;
        // Its identifier changes when it goes back, and its name does not.
        Ok(container.name)
    }

    fn is_absent(&self, _: &Path) -> bool {
        !Engine::is_any_installed()
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let engine = self.engine()?;
        let said = engine.ask(&["ps", "--all", "--format", "{{.Names}}"])?;
        let names: Vec<&str> = said
            .lines()
            .filter(|name| name.starts_with(prefix))
            .collect();
        let said = engine.ask(&["network", "ls", "--format", "{{.Name}}"])?;
        let networks = said.lines().filter(|name| name.starts_with(prefix));
        let networks = networks.map(str::to_string).collect();
        let facts = match self.facts(&names) {
            Ok(facts) => facts,
            // One of them has been deleted meanwhile.
            Err(_) => {
                let each = names.iter().filter_map(|name| self.facts(&[name]).ok());
                each.flatten().collect()
            }
        };
        let mut points = match facts.is_empty() {
            true => BTreeMap::new(),
            false => self.points()?,
        };
        let machines = facts.iter().map(|facts| Found {
            name: name(facts).to_string(),
            id: name(facts).to_string(),
            power: power(facts),
            memory_mib: match self.find(name(facts)) {
                Ok((_, container)) => container.memory_mib,
                Err(_) => memory(facts),
            },
            points: points.remove(name(facts)).unwrap_or_default(),
        });
        Ok(Inventory {
            machines: machines.collect(),
            networks,
            ..Inventory::default()
        })
    }

    fn start(&self, machines: &[&str], internet: bool) -> Result<()> {
        let engine = self.engine()?;
        for facts in self.facts(machines)? {
            let name = name(&facts);
            let (folder, mut container) = self.find(name)?;
            match power(&facts) {
                Power::On => {}
                Power::Moving => drop(engine.ask(&["unpause", name])?),
                _ => {
                    self.connect_outside(&folder, &mut container, false)?;
                    engine.ask(&["start", name])?;
                    let arranged = engine.arrange(name, &container);
                    let arranged = arranged.and_then(|()| match memory(&facts) {
                        own if own == container.memory_mib => Ok(()),
                        _ => self.give_memory(&container),
                    });
                    if let Err(error) = arranged {
                        // On, it would be taken as one that is ready.
                        engine.ask(&["kill", name])?;
                        return Err(error);
                    }
                }
            }
            if container.has_internet {
                self.connect_outside(&folder, &mut container, internet)?;
            }
        }
        Ok(())
    }

    fn cut_internet(&self, machines: &[&str]) -> Result<()> {
        for name in machines {
            let (folder, mut container) = self.find(name)?;
            self.connect_outside(&folder, &mut container, false)?;
        }
        Ok(())
    }

    /// What was running is lost, as when it is turned off.
    fn save(&self, machines: &[&str]) -> Result<()> {
        for facts in self.facts(machines)? {
            if power(&facts) == Power::Moving {
                self.engine()?.ask(&["unpause", name(&facts)])?;
            }
        }
        let arguments = [&["stop", "--time", GRACE], machines].concat();
        self.engine()?.ask(&arguments).map(drop)
    }

    fn stop(&self, machine: &str) -> Result<bool> {
        self.engine()?.ask(&["stop", "--time", GRACE, machine])?;
        Ok(true)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        match self.facts(&[machine])?.first().map(power) {
            Some(Power::Off) | None => Ok(()),
            _ => self.engine()?.ask(&["kill", machine]).map(drop),
        }
    }

    fn eject(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()> {
        let (folder, mut container) = self.find(machine)?;
        container.memory_mib = memory_mib;
        // Otherwise it receives it when it starts.
        if self.facts(&[machine])?.first().map(power) != Some(Power::Off) {
            self.give_memory(&container)?;
        }
        container.save(&folder)
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let engine = self.engine()?;
        self.frozen(machines, || {
            for name in machines {
                let (folder, container) = self.find(name)?;
                for file in engine.own_files() {
                    let kept = container.file_of(&folder, point, file);
                    fs::copy(container.file(&folder, file), kept)?;
                }
                engine.ask(&["commit", name, &container.point(point)])?;
            }
            Ok(())
        })
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let engine = self.engine()?;
        for name in machines {
            let (folder, mut container) = self.find(name)?;
            engine.remove(name)?;
            container.is_connected = false;
            container.image = container.point(point);
            container.save(&folder)?;
            // They are the same files, because the container could be reading them.
            for file in engine.own_files() {
                let kept = container.file_of(&folder, point, file);
                fs::copy(kept, container.file(&folder, file))?;
            }
            self.create(&folder, &container)?;
            for stale in container.stale.clone() {
                self.remove_point(name, &stale)?;
            }
        }
        Ok(())
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        let (folder, mut container) = self.find(machine)?;
        let image = container.point(point);
        let is_used = container.image == image;
        container.stale.retain(|stale| stale != point);
        if is_used {
            container.stale.push(point.to_string());
        }
        container.save(&folder)?;
        if is_used {
            return Ok(());
        }
        let engine = self.engine()?;
        engine.remove_image(&image)?;
        for file in engine.own_files() {
            match fs::remove_file(container.file_of(&folder, point, file)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        Ok(())
    }

    fn remove_machine(&self, machine: &str, folder: &Path) -> Result<()> {
        let engine = self.engine()?;
        // Only what the application wrote down before making it.
        if !Container::path(folder, machine).exists() {
            return Ok(());
        }
        engine.remove(machine)?;
        for point in self.points()?.remove(machine).unwrap_or_default() {
            engine.remove_image(&format!("{}{point}", points(machine)))?;
        }
        engine.remove_network(&outside(machine))?;
        for entry in fs::read_dir(folder)?.flatten() {
            let file = entry.file_name();
            let file = file.to_string_lossy();
            let is_own = |own: &&str| file.ends_with(&format!(".{own}"));
            if file.starts_with(&format!("{machine}.")) && engine.own_files().iter().any(is_own) {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(fs::remove_file(Container::path(folder, machine))?)
    }

    fn remove_network(&self, name: &str) -> Result<()> {
        self.engine()?.remove_network(name)
    }

    /// There is no program inside that answers, because the image could not have what it needs. What
    /// is asked to it is done from here.
    fn connect(&self, id: &str, _: u32, _: Duration) -> Result<Box<dyn Stream>> {
        Ok(Box::new(Conversation {
            engine: self.engine()?,
            machine: id.to_string(),
            asked: Vec::new(),
            answer: None,
        }))
    }

    fn proxy(&self, _: &str, _: u32) -> String {
        String::new()
    }

    fn access(&self, machine: &str) -> Option<String> {
        let engine = self.engine().ok()?;
        Some(format!(
            "{} exec -it {machine} {}",
            engine.program(),
            inside::entrance()
        ))
    }

    fn reach_port(&self, machine: &str, port: u64) -> Option<Command> {
        let mut command = Command::new(self.engine().ok()?.program());
        command
            .args(["exec", "-i", machine, "sh", "-c", inside::JOIN, "sh"])
            .arg(port.to_string());
        Some(command)
    }

    fn refuse_without_ports(&self, machine: &str) -> Result<()> {
        inside::refuse_without_ports(self.engine()?, machine)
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

    #[test]
    fn the_records_of_before_are_read() {
        let old = json!({
            "name": "lab-web", "host": "web", "image": "web", "memory-mib": 64, "processors": 1,
            "cards": [["front", "10.0.1.5/24"]], "is-open": true, "has-internet": false,
            "is-connected": false, "stale": [],
        });
        let container: Container = serde_json::from_value(old).unwrap();
        let card = &container.cards[0];
        assert_eq!((&*card.network, card.host()), ("front", "10.0.1.5"));
        assert_eq!(card.hardware, "");
    }
}
