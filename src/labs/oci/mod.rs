//! Machines in the account of the learner in the cloud of Oracle, with the processors of Arm that it
//! gives for free. Everything is in a part of the account that is only for the labs, prepared once by
//! the learner, and nothing is made or turned on that does not fit in what is free. Everything has the
//! name of the lab since the request that makes it, so whatever happens there is a way to delete it.

mod access;
mod disks;
mod free;
mod network;
mod own;
mod provider;
mod requests;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::ACCESS_PORT;
use super::cloud::{Way, prefix};
use super::provider::Power;
use crate::connections::{Connections, Entered};
use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::oci::{Oci, is_missing, is_occupied};
use crate::paths::Paths;
use crate::system::package;
pub use access::{texts, try_settings, try_settings_in};
use free::Amount;

pub const NAME: &str = "cloud:oci";
/// How a machine asks the cloud what it has.
const CARDS: &str = include_str!("../../../guest/oci.py");
/// Extension of the file that says which image it is.
const RECORD: &str = "oci";
/// The only machines that are free and can have more than one card.
const SHAPE: &str = "VM.Standard.A1.Flex";
/// Systems whose images are free. Others are only offered to those who pay.
const SYSTEMS: [&str; 2] = ["Canonical Ubuntu", "Oracle Linux"];
/// The speed of the disks that are free.
const SPEED: u64 = 10;
/// Time in which a machine that the learner is restarting answers again.
const RESTART: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_secs(2);
/// Time without an answer after which a machine is believed to have turned itself off. The cloud goes on
/// saying that it is on.
const SILENCE: Duration = Duration::from_secs(5 * 60);
/// Time that the cloud can take to stop counting what has been deleted.
const COUNT_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Those that something no longer leaves.
const ENDED: [&str; 3] = ["TERMINATED", "DELETED", "DETACHED"];
const ENDING: [&str; 3] = ["TERMINATING", "DELETING", "DETACHING"];

/// Something that is asked for by its name, and where it is.
type Kind = &'static str;
const MACHINE: Kind = "/instances";
const FIRST_DISK: Kind = "/bootVolumes";
const DISK: Kind = "/volumes";
const FIRST_COPY: Kind = "/bootVolumeBackups";
const COPY: Kind = "/volumeBackups";
const NETWORK: Kind = "/vcns";
const PART: Kind = "/subnets";
const GROUP: Kind = "/networkSecurityGroups";
const DOOR: Kind = "/internetGateways";
const CARD_LINK: Kind = "/vnicAttachments";
const DISK_LINK: Kind = "/volumeAttachments";
const FIRST_DISK_LINK: Kind = "/bootVolumeAttachments";
/// Everything that a lab can have, besides its machines. Each one goes before what it depends on.
const KINDS: [Kind; 8] = [
    FIRST_COPY, COPY, FIRST_DISK, DISK, PART, GROUP, DOOR, NETWORK,
];

/// Name of what all the machines of a lab share. No identifier of a certification has this character.
const SPACE: &str = "_space";
const OUTSIDE: &str = "_outside";
const ANYWHERE: &str = "0.0.0.0/0";

/// The account, and the part of it that is for the labs.
pub struct Cloud {
    oci: Oci,
    account: String,
    place: String,
    /// These do not change.
    domains: OnceLock<Vec<String>>,
    limits: free::Limits,
}

pub struct Oracle {
    way: Way,
    connections: Arc<Connections>,
    cloud: Entered<Cloud>,
    /// Two that need room at the same time do not count on the same one.
    room: Mutex<()>,
    others: free::Others,
    /// Since when some machines do not answer.
    silent: Mutex<BTreeMap<String, Instant>>,
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

fn id(value: &Value) -> Result<String> {
    let id = value["id"].as_str().map(str::to_string);
    id.ok_or_else(|| Error::new(Code::Cloud, "without an identifier"))
}

fn state(value: &Value) -> &str {
    text(value, "lifecycleState")
}

fn is_off(machine: &Value) -> bool {
    state(machine) == "STOPPED"
}

/// The name of something as the application gave it. The first disk of a machine receives it from the
/// cloud, with something behind.
fn name_of(value: &Value) -> &str {
    let name = text(value, "displayName");
    name.split(" (").next().unwrap_or_default()
}

/// The name of something, to say it in the same request that makes it.
fn named(cloud: &Cloud, name: &str) -> Value {
    let brand = BRAND["identifier"].as_str().unwrap_or_default();
    json!({
        "compartmentId": cloud.place,
        "displayName": name,
        "freeformTags": { brand: prefix(name) },
    })
}

fn with(mut one: Value, other: Value) -> Value {
    if let (Value::Object(one), Value::Object(other)) = (&mut one, other) {
        one.extend(other);
    }
    one
}

/// Something that is no longer there does not need to be deleted, and something that is changing will be
/// looked at again.
fn later(result: Result<()>) -> Result<()> {
    match result {
        Err(error) if is_missing(&error) || is_occupied(&error) => Ok(()),
        result => result,
    }
}

impl Oracle {
    pub fn new(paths: &Paths, connections: Arc<Connections>) -> Self {
        let own = package::program();
        Oracle::with_program(paths, connections, own)
    }

    pub fn with_program(paths: &Paths, connections: Arc<Connections>, program: PathBuf) -> Self {
        Oracle {
            way: Way::new(NAME, paths, program),
            connections,
            cloud: Entered::default(),
            room: Mutex::default(),
            others: free::Others::default(),
            silent: Mutex::default(),
        }
    }

    fn cloud(&self) -> Result<Arc<Cloud>> {
        self.connections.enter(NAME, &self.cloud, |settings, key| {
            access::enter(settings, &key)
        })
    }

    /// Fails if `asked` does not fit in what is free, with everything that the account has now, or if
    /// Oracle would not refuse it. `known` is the part of it that the account already has.
    fn claim(&self, cloud: &Cloud, asked: Amount, known: Amount) -> Result<()> {
        free::check_quotas(cloud)?;
        self.others.check(asked, cloud.patience(), || {
            let own = cloud.own()?;
            let all = own.amount(|_| true);
            let settled = own.amount(free::is_settled);
            Ok([all, settled, all.minus(known), free::everything(cloud)?])
        })
    }

    /// The learner can have moved to another place, or have received another address.
    fn admit_again(&self, name: &str) -> Result<()> {
        let cloud = self.cloud()?;
        match cloud.known(GROUP, &format!("{}{SPACE}", prefix(name)))? {
            Some(group) => cloud.admit(text(&group, "id")),
            None => Ok(()),
        }
    }

    /// Whether a machine answers. It fails if nobody knows it.
    fn answers(&self, name: &str) -> Result<bool> {
        let reach = self.way.reach(name, ACCESS_PORT, || self.admit_again(name));
        match reach {
            Err(error) if error.code != Code::NoAnswer => Err(error),
            reach => Ok(reach.is_ok()),
        }
    }

    /// Those that do not answer after a while. The way to them can have to be opened again first, for the place
    /// in which the learner is now.
    fn silent_among<'a>(&self, names: &[&'a str], limit: Duration) -> Result<Vec<&'a str>> {
        let start = Instant::now();
        let mut silent = names.to_vec();
        loop {
            let asked = silent.iter().map(|name| self.answers(name));
            let answers: Vec<_> = asked.collect::<Result<_>>()?;
            let mut answers = answers.into_iter();
            silent.retain(|_| answers.next() == Some(false));
            if silent.is_empty() || start.elapsed() > limit {
                return Ok(silent);
            }
            thread::sleep(PAUSE);
        }
    }

    fn power(&self, machine: &Value) -> Power {
        match state(machine) {
            "RUNNING" if self.way.has_address(name_of(machine)) => Power::On,
            "STOPPED" => Power::Off,
            _ => Power::Moving,
        }
    }

    /// The cloud would wait a long time for one that does not listen, so its power is cut if it does not answer
    /// after a while.
    fn stop_all(&self, cloud: &Cloud, names: &[&str], patience: Duration) -> Result<()> {
        let machines = names.iter().map(|name| Ok((*name, cloud.find(name)?)));
        let mut machines: Vec<_> = machines.collect::<Result<_>>()?;
        machines.retain(|(_, machine)| !["STOPPED", "STOPPING"].contains(&state(machine)));
        let left: Vec<_> = machines.iter().map(|(name, _)| *name).collect();
        let silent = self.silent_among(&left, patience)?;
        for (name, machine) in machines {
            let action = match silent.contains(&name) {
                true => "STOP",
                false => "SOFTSTOP",
            };
            cloud.wait(MACHINE, text(&machine, "id"), &["RUNNING", "STOPPED"])?;
            cloud.order(text(&machine, "id"), action)?;
        }
        cloud.wait_all(names, &["STOPPED"])
    }

    /// Takes the terminal of the learner to a port of a machine, until one of them ends.
    pub fn enter(&self, machine: &str, port: u32) -> Result<()> {
        self.way.enter(machine, port, || self.admit_again(machine))
    }
}

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}
