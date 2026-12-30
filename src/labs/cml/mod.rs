//! Network devices in the Cisco Modeling Labs of the learner. The license of Cisco only lets its images
//! run there, so everything is asked to its interface: the devices, their cables and their consoles.
//!
//! A device has no memory that can be kept. What there is of it in a point is its configuration, as it
//! writes it, and it goes back to it by starting again as new with that text.

pub mod home;
pub mod server;
mod socket;

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use codes::encode;
use serde_json::{Value, json};
use standard::certification::list;

use super::lab::{self, Lab, Machine, mark};
use super::provider::{Capacity, Found, Inventory, NewMachine, Power, Provider, Stream};
use crate::connections::{Connections, Entered, kept_trust, trust, written_trust};
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, write_synced, write_whole};
use crate::system::keys::Secret;
use server::{Address, Server, Way};

pub const NAME: &str = "simulator:cml";
const MIB: u64 = 1024 * 1024;
/// What joins several machines, and what takes one to the internet. The license does not count them.
const SWITCH: &str = "unmanaged_switch";
const OUTSIDE: &str = "external_connector";
/// How long a device can take to stop.
const STOP_LIMIT: Duration = Duration::from_secs(2 * 60);
const PAUSE: Duration = Duration::from_millis(500);
/// Extension of the file that says where an image is in the server.
const RECORD: &str = "cml";
/// Extension of the file of a network that is only a cable, with the end that is already plugged.
const CABLE: &str = "cable";
/// Extension of the files with the configuration of a machine.
const CONFIGURATION: &str = "configuration";
/// And of those with what the learner had saved in it.
const SAVED: &str = "saved";
/// And of the one that says that a machine has not been given back what it had yet.
const PENDING: &str = "pending";
/// Name of the one that has not been put in a point yet.
const LATEST: &str = "latest";
/// Labs of the server that are read at once.
const AT_ONCE: usize = 6;
/// Space between the machines in the page of the server.
const STEP: usize = 200;

pub struct Cml {
    paths: Paths,
    connections: Arc<Connections>,
    /// The environments of this computer, in one of which it can be.
    computers: Vec<Arc<dyn Provider>>,
    /// The server in which it has entered, and with which settings.
    server: Entered<Server>,
}

struct Node {
    id: String,
    name: String,
    definition: String,
    power: Power,
    is_wiped: bool,
    memory_mib: u64,
}

impl Node {
    fn is_machine(&self) -> bool {
        self.definition != SWITCH && self.definition != OUTSIDE
    }
}

/// A lab as the server has it.
struct Place {
    path: String,
    /// The start of the name of everything that it has.
    prefix: String,
    /// The learner has given it another title.
    is_renamed: bool,
    nodes: Vec<Node>,
}

impl Place {
    fn find(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|node| node.name == name)
    }

    fn node(&self, name: &str) -> Result<&Node> {
        self.find(name)
            .ok_or_else(|| Error::new(Code::MissingMachine, name))
    }

    fn path(&self, node: &Node, rest: &str) -> String {
        format!("{}/nodes/{}{rest}", self.path, node.id)
    }
}

/// Tries to enter with what the learner has written, and returns what to keep. If the system does not
/// trust the certificate of the server, the learner has to have compared it before.
pub fn try_settings(written: &Value) -> Result<(Value, Secret)> {
    let text = |name: &str| written[name].as_str().unwrap_or_default();
    let url = server::parse_address(text("address"))?;
    for name in ["user", "key"] {
        if text(name).trim().is_empty() {
            return Err(Error::new(Code::InvalidRequest, name));
        }
    }
    let shown = Server::unknown_certificate(&url)?;
    let trust = trust(shown, text("fingerprint"))?;
    let settings = json!({
        "address": url,
        "user": text("user").trim(),
        "fingerprint": written_trust(&trust),
    });
    let key = Secret::new(text("key"));
    Server::enter(address(&settings)?, key.clone())?;
    Ok((settings, key))
}

fn address(settings: &Value) -> Result<Address> {
    let text = |name: &str| settings[name].as_str().unwrap_or_default().to_string();
    let trust = kept_trust(settings)?;
    Ok(Address {
        way: Way::Network(text("address"), trust),
        user: text("user"),
    })
}

fn power(state: &str) -> Power {
    match state {
        "STARTED" | "BOOTED" => Power::On,
        "STOPPED" | "DEFINED_ON_CORE" => Power::Off,
        _ => Power::Moving,
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// The identifier of what has just been made.
fn made(answer: &Value) -> Result<String> {
    match answer["id"].as_str() {
        Some(id) => Ok(id.to_string()),
        None => Err(Error::new(Code::Hypervisor, answer)),
    }
}

impl Cml {
    pub fn new(
        paths: &Paths,
        connections: Arc<Connections>,
        computers: Vec<Arc<dyn Provider>>,
    ) -> Self {
        Cml {
            computers,
            paths: paths.clone(),
            connections,
            server: Entered::default(),
        }
    }

    fn server(&self) -> Result<Arc<Server>> {
        self.connections.enter(NAME, &self.server, |settings, key| {
            let address = match settings["lab"].is_string() {
                true => home::address(&self.paths.labs, &self.computers, settings)?,
                false => address(settings)?,
            };
            Server::enter(address, key)
        })
    }

    /// Whether it is the one that the application has installed in this computer, which is only on while
    /// it is used.
    fn is_home(&self) -> bool {
        let settings = self.connections.settings(NAME);
        settings.is_some_and(|settings| settings["lab"].is_string())
    }

    /// Whether an error can only say that the one of this computer is off or still starting. Then what is in
    /// front of it answers instead.
    fn is_asleep(&self, error: &Error) -> bool {
        [Code::Unreachable, Code::NoCml].contains(&error.code) && self.is_home()
    }

    /// How the machine is in which the one of this computer is.
    fn home_power(&self) -> Result<Power> {
        let settings = self.connections.known(NAME)?.unwrap_or_default();
        let lab = self.paths.labs.join(text(&settings["lab"]));
        let lab = Lab::read(&lab)?;
        let mut computers = self.computers.iter();
        let computer = computers.find(|one| one.name() == lab.environment);
        let computer = computer.ok_or_else(|| Error::new(Code::NoConnection, NAME))?;
        let found = computer.list(&lab.prefix())?.machines;
        Ok(found.first().map_or(Power::Off, |found| found.power))
    }

    /// What there is in the one of this computer while it is off or saved. One that is on and does not answer
    /// can have devices that are on, with what nobody has kept, and that is the failure.
    fn asleep(&self, prefix: &str, error: Error) -> Result<Inventory> {
        let power = match self.home_power() {
            Ok(power @ (Power::Off | Power::Saved)) => power,
            _ => return Err(error),
        };
        let mut all = Inventory::default();
        for lab in self.records()? {
            let own = lab.machines.into_iter();
            let own = own.filter(|one| one.name.starts_with(prefix));
            all.machines.extend(own.map(|machine| Found {
                name: machine.name,
                id: machine.key.unwrap_or_default(),
                power,
                memory_mib: 0,
                points: Vec::new(),
            }));
        }
        Ok(all)
    }

    /// The labs of the server that have something whose name begins like this, or could have it.
    fn places(&self, server: &Server, prefix: &str) -> Result<Vec<Place>> {
        let ids = server.get("labs")?;
        let ids: Vec<_> = list(&ids).iter().filter_map(Value::as_str).collect();
        let found = of_each(&ids, |id| {
            let path = format!("labs/{}", encode(id));
            let title = text(&server.get(&path)?["lab_title"]);
            Ok((path, title))
        })?;
        let is_own = |title: &str| title.strip_prefix(&mark()).is_some_and(lab::is_id);
        let (own, others): (Vec<_>, Vec<_>) =
            found.into_iter().partition(|(_, title)| is_own(title));
        let is_asked = |own: &str| own.starts_with(prefix) || prefix.starts_with(own);
        let asked = own.iter().map(|(path, title)| (path, format!("{title}-")));
        let asked: Vec<_> = asked.filter(|(_, own)| is_asked(own)).collect();
        let mut places = of_each(&asked, |(path, own)| Self::read(server, path, own))?;
        if others.is_empty() {
            return Ok(places);
        }
        let is_missing = |lab: &Lab| {
            let own = lab.prefix();
            is_asked(&own) && !asked.iter().any(|(_, known)| *known == own)
        };
        let missing = self.records()?.into_iter().filter(is_missing);
        let missing: Vec<_> = missing.collect();
        if missing.is_empty() {
            return Ok(places);
        }
        // The learner can have given it another title in the page of the server. The names of what it has
        // do not say that it is this one, because a copy has the same.
        for mut place in of_each(&others, |(path, title)| Self::read(server, path, title))? {
            let is_in = |machine: &Machine| {
                let mut nodes = place.nodes.iter();
                nodes.any(|node| machine.key.as_deref() == Some(node.id.as_str()))
            };
            if let Some(lab) = missing.iter().find(|lab| lab.machines.iter().any(is_in)) {
                place.prefix = lab.prefix();
                place.is_renamed = true;
                places.push(place);
            }
        }
        Ok(places)
    }

    /// The labs of this computer that are in the server. It fails if there could be another one: what it has
    /// would not be known.
    fn records(&self) -> Result<Vec<Lab>> {
        let mut labs = lab::every(&self.paths)?;
        labs.retain(|lab| lab.environment == NAME);
        Ok(labs)
    }

    fn read(server: &Server, path: &str, prefix: &str) -> Result<Place> {
        let content = server.get(&format!("{path}/topology?exclude_configurations=true"))?;
        let states = server.get(&format!("{path}/lab_element_state"))?;
        let nodes = list(&content["nodes"]).iter().map(|facts| {
            let id = text(&facts["id"]);
            let state = states["nodes"][&id].as_str().unwrap_or_default();
            Node {
                name: text(&facts["label"]),
                definition: text(&facts["node_definition"]),
                power: power(state),
                is_wiped: state == "DEFINED_ON_CORE",
                memory_mib: facts["ram"].as_u64().unwrap_or(0),
                id,
            }
        });
        Ok(Place {
            nodes: nodes.collect(),
            path: path.to_string(),
            prefix: prefix.to_string(),
            is_renamed: false,
        })
    }

    /// The lab of the server in which something is, by its name.
    fn place(&self, server: &Server, name: &str) -> Result<Place> {
        let mut places = self.places(server, name)?;
        places.retain(|place| name.starts_with(&place.prefix));
        places
            .pop()
            .ok_or_else(|| Error::new(Code::MissingMachine, name))
    }

    /// The same, making it if it is the first thing of the lab.
    fn ensure(&self, server: &Server, name: &str) -> Result<Place> {
        match self.place(server, name) {
            Err(error) if error.code == Code::MissingMachine => {}
            place => return place,
        }
        let folder = lab::folder_of(&self.paths.labs, name)?;
        let id = folder.file_name().unwrap_or_default().to_string_lossy();
        let title = format!("{}{id}", mark());
        server.ask("POST", "labs", Some(&json!({ "title": title })))?;
        self.place(server, name)
    }

    /// Makes something in a lab, and returns its identifier.
    fn make(server: &Server, place: &Place, name: &str, kind: &str, line: usize) -> Result<String> {
        let mut wanted = json!({
            "label": name,
            "node_definition": kind,
            "x": place.nodes.iter().filter(|node| node.is_machine() == (line == 0)).count() * STEP,
            "y": line * STEP,
        });
        if kind == OUTSIDE {
            // Behind the address of the server, so that nobody of outside reaches the lab.
            wanted["configuration"] = json!("NAT");
        }
        let path = format!("{}/nodes?populate_interfaces=true", place.path);
        made(&server.ask("POST", &path, Some(&wanted))?)
    }

    /// The first ends of a machine, in their order.
    fn ends(server: &Server, place: &Place, node: &str, amount: usize) -> Result<Vec<String>> {
        let path = format!("{}/nodes/{node}/interfaces?data=true", place.path);
        let read = || -> Result<Vec<(u64, String)>> {
            let found = server.get(&path)?;
            // Those that are not of a cable have no place.
            let found = list(&found).iter();
            let found = found.filter_map(|end| Some((end["slot"].as_u64()?, text(&end["id"]))));
            let mut found: Vec<_> = found.collect();
            found.sort();
            Ok(found)
        };
        let mut found = read()?;
        if found.len() < amount {
            let wanted = json!({ "node": node, "slot": amount - 1 });
            server.ask("POST", &format!("{}/interfaces", place.path), Some(&wanted))?;
            found = read()?;
        }
        match found.len() < amount {
            true => Err(Error::new(Code::NotSupported, format!("{node}: {amount}"))),
            false => Ok(found.into_iter().take(amount).map(|(_, id)| id).collect()),
        }
    }

    /// An end of a switch that nothing uses.
    fn free_end(server: &Server, place: &Place, switch: &Node) -> Result<String> {
        let content = server.get(&format!(
            "{}/topology?exclude_configurations=true",
            place.path
        ))?;
        let links = list(&content["links"]).iter();
        let used: Vec<_> = links
            .flat_map(|link| [text(&link["interface_a"]), text(&link["interface_b"])])
            .collect();
        let mut amount = 1;
        loop {
            let ends = Self::ends(server, place, &switch.id, amount)?;
            if let Some(end) = ends.into_iter().find(|end| !used.contains(end)) {
                return Ok(end);
            }
            amount += 1;
        }
    }

    fn join(server: &Server, place: &Place, one: &str, other: &str) -> Result<()> {
        let wanted = json!({ "src_int": one, "dst_int": other });
        let made = server.ask("POST", &format!("{}/links", place.path), Some(&wanted));
        made.map(drop)
    }

    /// Pulls the plug of some machines, and waits until all of them are off.
    fn stop_all(&self, server: &Server, names: &[&str]) -> Result<()> {
        let Some(first) = names.first() else {
            return Ok(());
        };
        let start = Instant::now();
        let mut is_asked = false;
        loop {
            let place = self.place(server, first)?;
            let mut on = 0;
            for name in names {
                let node = place.node(name)?;
                if node.power == Power::Off {
                    continue;
                }
                on += 1;
                if !is_asked {
                    server.put(&place.path(node, "/state/stop"))?;
                }
            }
            is_asked = true;
            if on == 0 {
                return Ok(());
            }
            if start.elapsed() > STOP_LIMIT {
                return Err(Error::new(
                    Code::Hypervisor,
                    format!("{first}: it does not stop"),
                ));
            }
            thread::sleep(PAUSE);
        }
    }

    /// Turns on or off what takes some machines to the internet.
    fn connect_outside(server: &Server, place: &Place, names: &[&str], on: bool) -> Result<()> {
        for name in names {
            let Some(node) = place.find(&outside(name)) else {
                continue;
            };
            match (on, node.power) {
                (true, Power::Off) => server.put(&place.path(node, "/state/start"))?,
                (false, Power::On | Power::Moving) => {
                    server.put(&place.path(node, "/state/stop"))?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Where the configuration of a machine is kept.
    fn file(&self, machine: &str, point: &str) -> Result<PathBuf> {
        let folder = lab::folder_of(&self.paths.labs, machine)?;
        Ok(folder.join(format!("{machine}.{point}.{CONFIGURATION}")))
    }

    /// Makes a device that is off start as new with a configuration.
    fn renew(&self, server: &Server, machine: &str, configuration: &str) -> Result<()> {
        let place = self.place(server, machine)?;
        let node = place.node(machine)?;
        server.put(&place.path(node, "/wipe_disks"))?;
        let configuration = json!({ "configuration": configuration });
        server.ask("PATCH", &place.path(node, ""), Some(&configuration))?;
        Ok(())
    }

    /// Whether the server has what is needed to start a kind of device.
    fn has_device(server: &Server, kind: &str) -> Result<bool> {
        let path = format!("node_definitions/{}/image_definitions", encode(kind));
        match server.get(&path) {
            Ok(images) => Ok(!list(&images).is_empty()),
            Err(error) if error.code == Code::MissingMachine => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Asks something of several labs of the server, without those that are deleted meanwhile. It answers
/// slowly, and to several at once in the same time.
fn of_each<T: Sync, R: Send>(labs: &[T], ask: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let mut found = Vec::new();
    for labs in labs.chunks(AT_ONCE) {
        let answers: Vec<_> = thread::scope(|scope| {
            let asked = labs.iter().map(|lab| scope.spawn(|| ask(lab)));
            let asked: Vec<_> = asked.collect();
            let answers = asked.into_iter().map(|one| one.join());
            answers.map(|one| one.expect("it does not panic")).collect()
        });
        for answer in answers {
            match answer {
                Err(error) if error.code == Code::MissingMachine => {}
                answer => found.push(answer?),
            }
        }
    }
    Ok(found)
}

/// Name of what takes a machine to the internet.
fn outside(machine: &str) -> String {
    format!("{machine}-internet")
}

fn remove(file: &Path) -> Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

impl Provider for Cml {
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
        if self.is_home() {
            // It is turned on when it is needed.
            return Ok(());
        }
        self.server()?.check()
    }

    fn capacity(&self, _: &Path) -> Result<Capacity> {
        let facts = self.server().and_then(|server| server.get("system_stats"));
        let facts = match facts {
            Err(error) if self.is_asleep(&error) => Value::Null,
            facts => facts?,
        };
        let facts = &facts["all"];
        // It is the server that decides. What it does not say does not stop anyone.
        let free = |part: &str| {
            facts[part]["free"]
                .as_u64()
                .map_or(1 << 30, |free| free / MIB)
        };
        Ok(Capacity {
            memory_mib: free("memory"),
            processors: facts["cpu"]["count"].as_u64().unwrap_or(1 << 10),
            disk_mib: free("disk"),
        })
    }

    fn pull(
        &self,
        reference: &str,
        target: &Path,
        _: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<PathBuf> {
        if !Self::has_device(&*self.server()?, reference)? {
            return Err(Error::new(Code::NoDevice, reference));
        }
        // The image stays in the server. This only says which one it is.
        let target = target.with_extension(RECORD);
        write_synced(&target, reference.as_bytes())?;
        Ok(target)
    }

    fn has(&self, base: &Path) -> Result<bool> {
        Self::has_device(&*self.server()?, &fs::read_to_string(base)?)
    }

    fn check_internet(&self) -> Result<()> {
        // It is the one of the server.
        Ok(())
    }

    fn create_network(&self, name: &str, range: &str) -> Result<()> {
        let server = self.server()?;
        let place = self.ensure(&server, name)?;
        if range.is_empty() {
            let folder = lab::folder_of(&self.paths.labs, name)?;
            return Ok(write_synced(&folder.join(format!("{name}.{CABLE}")), b"")?);
        }
        Self::make(&server, &place, name, SWITCH, 1).map(drop)
    }

    fn create_machine(&self, new: &NewMachine) -> Result<String> {
        let server = self.server()?;
        let place = self.ensure(&server, new.name)?;
        let kind = fs::read_to_string(new.base.ok_or(Code::NotSupported)?)?;
        let node = Self::make(&server, &place, new.name, &kind, 0)?;
        let amount = new.cards.len() + usize::from(new.internet.is_some());
        let ends = match amount {
            0 => Vec::new(),
            amount => Self::ends(&server, &place, &node, amount)?,
        };
        for (card, end) in new.cards.iter().zip(&ends) {
            let cable = new.folder.join(format!("{}.{CABLE}", card.network));
            let other = match fs::read_to_string(&cable) {
                Ok(other) => other,
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    let switch = place.node(card.network)?;
                    let free = Self::free_end(&server, &place, switch)?;
                    Self::join(&server, &place, end, &free)?;
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            match other.as_str() {
                "" => write_synced(&cable, end.as_bytes())?,
                // A cable has two ends.
                "both" => return Err(Error::new(Code::InvalidCertification, card.network)),
                other => {
                    Self::join(&server, &place, end, other)?;
                    write_synced(&cable, b"both")?;
                }
            }
        }
        if let (Some(_), Some(end)) = (new.internet, ends.last()) {
            let name = outside(new.name);
            let outside = Self::make(&server, &place, &name, OUTSIDE, 2)?;
            let other = Self::ends(&server, &place, &outside, 1)?;
            Self::join(&server, &place, end, &other[0])?;
        }
        Ok(node)
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let mut all = Inventory::default();
        let places = self.server();
        let places = places.and_then(|server| self.places(&server, prefix));
        let places = match places {
            Err(error) if self.is_asleep(&error) => return self.asleep(prefix, error),
            places => places?,
        };
        for place in places {
            if place.nodes.is_empty() && place.prefix.starts_with(prefix) {
                all.networks.push(format!("{}lab", place.prefix));
            }
            let own = place.nodes.into_iter();
            for node in own.filter(|node| node.name.starts_with(prefix)) {
                match node.is_machine() {
                    true => all.machines.push(Found {
                        name: node.name,
                        id: node.id,
                        power: node.power,
                        memory_mib: node.memory_mib,
                        points: Vec::new(),
                    }),
                    false => all.networks.push(node.name),
                }
            }
        }
        Ok(all)
    }

    fn start(&self, machines: &[&str], internet: bool) -> Result<()> {
        let Some(first) = machines.first() else {
            return Ok(());
        };
        let server = self.server()?;
        let place = self.place(&server, first)?;
        let switches = place.nodes.iter().filter(|node| node.definition == SWITCH);
        let own = machines.iter().map(|name| place.node(name));
        let own: Vec<_> = own.collect::<Result<_>>()?;
        for (name, node) in machines.iter().zip(&own) {
            let latest = self.file(name, LATEST)?;
            let pending = latest.with_extension(PENDING);
            if !pending.is_file() {
                continue;
            }
            // One that is on has never gone off since then.
            if node.power == Power::Off {
                self.renew(&server, name, &fs::read_to_string(latest)?)?;
            }
            remove(&pending)?;
        }
        for node in switches.chain(own) {
            if node.power == Power::Off {
                server.put(&place.path(node, "/state/start"))?;
            }
        }
        Self::connect_outside(&server, &place, machines, internet)
    }

    fn cut_internet(&self, machines: &[&str]) -> Result<()> {
        let Some(first) = machines.first() else {
            return Ok(());
        };
        let server = self.server()?;
        let place = self.place(&server, first)?;
        Self::connect_outside(&server, &place, machines, false)
    }

    /// Their configuration has already been kept.
    fn save(&self, machines: &[&str]) -> Result<()> {
        self.stop_all(&*self.server()?, machines)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        self.stop_all(&*self.server()?, &[machine])
    }

    fn eject(&self, _: &str) -> Result<()> {
        Ok(())
    }

    /// The server gives each one what its maker says.
    fn resize(&self, _: &str, _: u64) -> Result<()> {
        Ok(())
    }

    fn keep_configuration(
        &self,
        machine: &str,
        configuration: &str,
        saved: Option<&str>,
    ) -> Result<()> {
        let file = self.file(machine, LATEST)?;
        match saved {
            Some(saved) => write_whole(&file.with_extension(SAVED), saved.as_bytes())?,
            None => remove(&file.with_extension(SAVED))?,
        }
        Ok(write_whole(&file, configuration.as_bytes())?)
    }

    fn expect_configuration(&self, machine: &str) -> Result<()> {
        let pending = self.file(machine, LATEST)?.with_extension(PENDING);
        Ok(write_synced(&pending, b"")?)
    }

    fn give_configuration(&self, machine: &str) -> Result<()> {
        self.restore_point(&[machine], LATEST)
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        for machine in machines {
            let latest = self.file(machine, LATEST)?;
            if !latest.is_file() {
                return Err(Error::new(Code::NoAnswer, machine));
            }
            let own = self.file(machine, point)?;
            fs::copy(&latest, &own)?;
            let saved = latest.with_extension(SAVED);
            if saved.is_file() {
                fs::copy(saved, own.with_extension(SAVED))?;
            }
        }
        Ok(())
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let mut kept = Vec::new();
        for machine in machines {
            kept.push(fs::read_to_string(self.file(machine, point)?)?);
        }
        let server = self.server()?;
        self.stop_all(&server, machines)?;
        for (machine, configuration) in machines.iter().zip(kept) {
            self.renew(&server, machine, &configuration)?;
            remove(&self.file(machine, LATEST)?.with_extension(PENDING))?;
        }
        Ok(())
    }

    fn give_saved(&self, machine: &str, point: &str) -> Result<()> {
        match fs::read_to_string(self.file(machine, point)?.with_extension(SAVED)) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            saved => self.renew(&*self.server()?, machine, &saved?),
        }
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        let own = self.file(machine, point)?;
        remove(&own.with_extension(SAVED))?;
        remove(&own)
    }

    fn remove_machine(&self, machine: &str, _: &Path) -> Result<()> {
        let server = self.server()?;
        let place = match self.place(&server, machine) {
            Err(error) if error.code == Code::MissingMachine => return Ok(()),
            place => place?,
        };
        if place.is_renamed {
            // Once it is empty, only its title says whose it is.
            let title = json!({ "title": place.prefix.trim_end_matches('-') });
            server.ask("PATCH", &place.path, Some(&title))?;
        }
        // It is always for all of them, and together they take the same as one.
        server.put(&format!("{}/stop", place.path))?;
        for name in [machine, &outside(machine)] {
            let Some(node) = place.find(name) else {
                continue;
            };
            self.stop_all(&server, &[name])?;
            if !node.is_wiped {
                server.put(&place.path(node, "/wipe_disks"))?;
            }
            server.ask("DELETE", &place.path(node, ""), None)?;
        }
        Ok(())
    }

    fn remove_network(&self, name: &str) -> Result<()> {
        self.remove_machine(name, Path::new(""))
    }

    fn remove_rest(&self, prefix: &str) -> Result<()> {
        let server = self.server()?;
        for place in self.places(&server, prefix)? {
            // One whose prefix is longer than its own is not of this lab.
            if !place.prefix.starts_with(prefix) {
                continue;
            }
            let names: Vec<_> = place.nodes.iter().map(|node| node.name.as_str()).collect();
            self.stop_all(&server, &names)?;
            server.put(&format!("{}/wipe", place.path))?;
            server.ask("DELETE", &place.path, None)?;
        }
        Ok(())
    }

    /// What joins the machines is of no use without them.
    fn rest(&self, prefix: &str) -> Result<()> {
        let server = self.server()?;
        for place in self.places(&server, prefix)? {
            let is_idle = |node: &Node| !node.is_machine() || node.power == Power::Off;
            let is_on = |node: &Node| node.power == Power::On;
            if place.nodes.iter().all(is_idle) && place.nodes.iter().any(is_on) {
                server.put(&format!("{}/stop", place.path))?;
            }
        }
        Ok(())
    }

    fn connect(&self, id: &str, _: u32, _: Duration) -> Result<Box<dyn Stream>> {
        Err(Error::new(Code::NotSupported, id))
    }

    fn proxy(&self, machine: &str, _: u32) -> String {
        machine.to_string()
    }

    fn has_cables(&self) -> bool {
        true
    }

    fn has_console(&self) -> bool {
        true
    }

    fn console(&self, machine: &str, wait: Duration) -> Result<Box<dyn Stream>> {
        let server = self.server()?;
        let place = self.place(&server, machine)?;
        let node = place.node(machine)?;
        if node.power != Power::On {
            return Err(Error::new(Code::NoAnswer, machine));
        }
        let key = server.get(&place.path(node, "/keys/console"));
        // It has none until it has begun to start.
        let key = key.map_err(|error| Error::new(Code::NoAnswer, error.detail))?;
        let key = key.as_str().or(key["console_key"].as_str());
        let socket = server.console(key.unwrap_or_default(), wait)?;
        Ok(Box::new(socket))
    }

    fn keeps_memory(&self) -> bool {
        false
    }

    fn keeps_work(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use web_server::Response;

    use super::super::environments::Environments;
    use super::super::proxmox::{self, Proxmox};
    use super::super::support;
    use super::*;
    use crate::client;
    use crate::system::keys::Nowhere;

    #[test]
    fn a_cable_that_joins_more_than_two_devices_is_known_before() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        let paths = Paths::create(&folder).unwrap();
        let connections = Arc::new(Connections::new(&paths, Box::new(Nowhere)));
        for name in [NAME, proxmox::NAME] {
            let settings = json!({ "address": "https://127.0.0.1:1" });
            connections
                .save(name, settings, &Secret::new("a password"))
                .unwrap();
        }
        // The first one lacks the images, and that is not what the learner has to know.
        let environments = Environments::new(vec![
            Arc::new(Proxmox::new(&paths, connections.clone())),
            Arc::new(Cml::new(&paths, connections, Vec::new())),
        ]);
        let machine = |networks: &[&str]| {
            let cards = networks.iter().map(|network| json!({ "network": network }));
            json!({ "image": "computer", "interfaces": cards.collect::<Vec<_>>() })
        };
        let problems = |kind: &str, machines: Value| {
            let resolved = json!({
                "scenarios": { "table": { "lab": "table" } },
                "labs": { "table": {
                    "networks": [{ "id": "table", "kind": kind }, { "id": "loose", "kind": kind }],
                    "machines": machines,
                } },
                "images": { "computer": {
                    "os": "other",
                    "architecture": "x86-64",
                    "shell": { "prompt": "[$] $" },
                    "sources": [{ "kind": "simulator", "service": "cml", "node": "alpine" }],
                } },
            });
            let objective = json!({ "checks": [{ "kind": "command" }] });
            let exercise = json!({ "scenario": "table", "objectives": [objective] });
            support::problems(&resolved, &exercise, &environments)
        };
        let two = json!([machine(&["table"]), machine(&["table", "loose"])]);
        let three = json!([
            machine(&["table"]),
            machine(&["table"]),
            machine(&["table"])
        ]);
        assert_eq!(problems("link", two), Vec::<&str>::new());
        assert_eq!(problems("link", three.clone()), ["cable"]);
        // The networks with addresses have a switch.
        assert_eq!(problems("ip", three), Vec::<&str>::new());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_the_one_of_this_computer_can_be_starting() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        let paths = Paths::create(&folder).unwrap();
        let connections = Arc::new(Connections::new(&paths, Box::new(Nowhere)));
        let cml = Cml::new(&paths, connections.clone(), Vec::new());
        let look = |settings: Value| {
            let key = Secret::new("a password");
            connections.save(NAME, settings, &key).unwrap();
            [Code::Unreachable, Code::NoCml, Code::NoCmlAccess]
                .map(|code| cml.is_asleep(&Error::new(code, "")))
        };
        assert_eq!(look(json!({ "lab": "one" })), [true, true, false]);
        assert_eq!(look(json!({ "address": "https://one" })), [false; 3]);
        fs::remove_dir_all(&folder).unwrap();
    }

    /// A server with some labs: the identifier and the title of each one, and the identifier of its only
    /// device. It also gives what it has been asked to change, and what makes it fail from then on.
    fn server(
        labs: &[[&str; 3]],
        device: &str,
    ) -> (String, Arc<Mutex<Vec<String>>>, Arc<AtomicBool>) {
        let ready = json!({ "version": "2.8", "ready": true });
        let mut known = BTreeMap::from([
            ("system_information".to_string(), ready),
            ("authenticate".to_string(), json!("a pass")),
            (
                "labs".to_string(),
                labs.iter().map(|[id, ..]| *id).collect(),
            ),
        ]);
        for [id, title, node] in labs {
            let nodes = json!({ "nodes": [{ "id": node, "label": device }] });
            let states = json!({ "nodes": { *node: "DEFINED_ON_CORE" } });
            known.insert(format!("labs/{id}"), json!({ "lab_title": title }));
            known.insert(format!("labs/{id}/topology"), nodes);
            known.insert(format!("labs/{id}/lab_element_state"), states);
        }
        let changes = Arc::new(Mutex::new(Vec::new()));
        let asked = changes.clone();
        let fails = Arc::new(AtomicBool::new(false));
        let is_cut = fails.clone();
        let url = client::serve(move |request| {
            let path = request.path[2..].join("/");
            if is_cut.load(Ordering::Relaxed) && path.ends_with("wipe_disks") {
                return Response {
                    status: 502,
                    ..Response::new("text/plain", "")
                };
            }
            if ["PUT", "PATCH", "DELETE"].contains(&request.method.as_str()) {
                let sent = String::from_utf8(request.content.read(1024).unwrap()).unwrap();
                asked
                    .lock()
                    .unwrap()
                    .push(format!("{} {path} {sent}", request.method));
            }
            let said = known.get(&path).unwrap_or(&Value::Null).to_string();
            Response::new("application/json", said)
        });
        (url, changes, fails)
    }

    /// A lab with a router that has the identifier `n1`, and its name.
    fn lab_with_a_router(paths: &Paths) -> (Lab, String) {
        let mut lab = Lab::lost("0a1b2c3d", NAME, &[]);
        let router = format!("{}router", lab.prefix());
        lab.machines = vec![Machine {
            name: router.clone(),
            key: Some("n1".into()),
            ..Machine::default()
        }];
        lab.save(paths).unwrap();
        (lab, router)
    }

    fn enter(paths: &Paths, url: &str) -> Cml {
        let connections = Arc::new(Connections::new(paths, Box::new(Nowhere)));
        let settings = json!({ "address": url, "user": "one" });
        connections
            .save(NAME, settings, &Secret::new("a password"))
            .unwrap();
        Cml::new(paths, connections, Vec::new())
    }

    /// The connection can be cut between turning it off and giving it back what it had.
    #[test]
    fn what_a_device_had_is_given_back_before_it_starts() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        let paths = Paths::create(&folder).unwrap();
        let (_, router) = lab_with_a_router(&paths);
        let title = format!("{}0a1b2c3d", mark());
        let (url, changes, fails) = server(&[["own", &title, "n1"]], &router);
        let cml = enter(&paths, &url);
        let start = || {
            changes.lock().unwrap().clear();
            cml.start(&[&router], false).unwrap();
            changes.lock().unwrap().join("; ")
        };
        let starting = "PUT labs/own/nodes/n1/state/start ";
        assert_eq!(start(), starting);

        let keep = |text: &str| cml.keep_configuration(&router, text, None).unwrap();
        keep("one");
        cml.add_point(&[&router], "before").unwrap();
        keep("two");
        cml.expect_configuration(&router).unwrap();
        fails.store(true, Ordering::Relaxed);
        for _ in 0..2 {
            let refused = cml.give_configuration(&router).unwrap_err();
            assert_eq!(refused.code, Code::Unreachable);
        }
        // Nor does it start without it.
        assert!(cml.start(&[&router], false).is_err());
        fails.store(false, Ordering::Relaxed);
        let given = "PUT labs/own/nodes/n1/wipe_disks ; \
                     PATCH labs/own/nodes/n1 {\"configuration\":\"two\"}; ";
        assert_eq!(start(), format!("{given}{starting}"));
        assert_eq!(start(), starting);

        // In a point it has what it had then.
        cml.expect_configuration(&router).unwrap();
        cml.restore_point(&[&router], "before").unwrap();
        assert_eq!(start(), starting);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_lab_with_another_title_is_still_known() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        let paths = Paths::create(&folder).unwrap();
        let (lab, router) = lab_with_a_router(&paths);
        // The learner has also made a copy of it.
        let labs = [["copy", "Mine", "n2"], ["own", "My routers", "n1"]];
        let (url, changes, _) = server(&labs, &router);
        let cml = enter(&paths, &url);
        for prefix in [mark(), lab.prefix()] {
            let found = cml.list(&prefix).unwrap().machines;
            let found: Vec<_> = found
                .iter()
                .map(|found| (&*found.id, &*found.name))
                .collect();
            assert_eq!(found, [("n1", router.as_str())]);
        }
        // It is not gone because its record cannot be read now.
        let record = lab.folder(&paths).join("lab.json");
        let away = record.with_extension("away");
        fs::rename(&record, &away).unwrap();
        fs::create_dir(&record).unwrap();
        let refused = [
            cml.remove_machine(&router, Path::new("")),
            cml.remove_rest(&lab.prefix()),
            cml.list(&lab.prefix()).map(drop),
        ];
        assert!(
            refused
                .iter()
                .all(|one| one.as_ref().is_err_and(|error| error.code == Code::Files))
        );
        assert!(changes.lock().unwrap().is_empty());
        fs::remove_dir(&record).unwrap();
        fs::rename(&away, &record).unwrap();
        // Once it is empty, only its title says whose it is.
        cml.remove_machine(&router, Path::new("")).unwrap();
        let title = format!("PATCH labs/own {{\"title\":\"{}0a1b2c3d\"}}", mark());
        let deleted = "DELETE labs/own/nodes/n1 ".to_string();
        let stopped = "PUT labs/own/stop ".to_string();
        assert_eq!(*changes.lock().unwrap(), [title, stopped, deleted]);
        fs::remove_dir_all(&folder).unwrap();
    }
}
