//! The record of each lab. Everything a lab takes from the computer is written here before it is
//! made, so whatever happens later there is a list of what to delete.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use codes::hexadecimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use standard::certification::{list, strings};
use standard::text::Placeholder;

use super::consent::Offer;
use super::guest::is_unattended;
use super::images;
use super::provider::{Cost, Needs, Provider};
use crate::attempts::Reference;
use crate::embedded::BRAND;
use crate::engine::checks;
use crate::engine::variables::{Values, fill_with};
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, folder_size, is_code, now, patiently, random_bytes, read, write_whole};

const RECORD: &str = "lab.json";
/// What the identifier of a lab has, which is written with two digits for each one.
const ID_BYTES: usize = 4;

/// The identifier of a new lab.
pub fn new_id() -> String {
    hexadecimal(&random_bytes::<ID_BYTES>())
}

/// The only one that there was before the labs said which one was theirs.
fn first_environment() -> String {
    "hyper-v".into()
}

/// How a record is written. One of a later way is not read, because it would be misunderstood.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, PartialOrd, Serialize)]
pub struct Format(u32);

impl Format {
    /// The records that did not say it.
    const FIRST: Self = Format(1);
    /// It goes up whenever a previous version of the application would do something wrong with a record.
    const CURRENT: Self = Format(1);

    fn first() -> Self {
        Self::FIRST
    }
}

impl Default for Format {
    fn default() -> Self {
        Self::CURRENT
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Lab {
    pub id: String,
    #[serde(default = "Format::first")]
    pub format: Format,
    /// Name of the environment in which it is.
    #[serde(default = "first_environment")]
    pub environment: String,
    /// Key, title and version of the certification from which it was made.
    pub certification: String,
    pub title: String,
    pub version: String,
    pub language: String,
    pub scenario: String,
    /// Copy of its scenario, its lab and their exercises. A later version of the certification does
    /// not change a lab that already exists.
    pub content: Value,
    /// Values of each group of variables.
    pub values: BTreeMap<String, Values>,
    pub created: i64,
    /// Without this, it stopped halfway and has to be deleted.
    pub complete: bool,
    pub machines: Vec<Machine>,
    pub networks: Vec<Network>,
    /// Exercises whose result is in place.
    pub done: Vec<String>,
    /// The exercises of the practice, in order, if they were drawn.
    #[serde(default)]
    pub drawn: Vec<String>,
    pub current: Option<Current>,
    pub points: Vec<Point>,
    /// Point to which it has to go back, because a preparation has not ended.
    pub unsettled: Option<String>,
    /// It was going back to that point for the learner. The environment can end that by itself if the
    /// application is killed, and then the learner can already have gone on.
    #[serde(default)]
    pub returning: bool,
    /// Its account was emptied, so what the lab and the scenario prepare in it has to be made again.
    #[serde(default)]
    pub bare: bool,
    /// The mock exam for which it exists. Without it, it is for practice.
    #[serde(default)]
    pub exam: Option<Sitting>,
    /// Its machines do not reach the internet, even if their networks do.
    #[serde(default)]
    pub offline: bool,
    /// What it costs, as it was when it was made. A lab of which it is not known does not say it.
    #[serde(default)]
    pub cost: Option<Cost>,
    /// What the learner accepted that it brings with it, if it is paid.
    #[serde(default)]
    pub offer: Option<Offer>,
    /// The one that was kept from which its machines come.
    #[serde(default)]
    pub kept: Option<String>,
    /// Something outside its machines depends on them, and has to be given back before deleting them.
    #[serde(default)]
    pub holds: bool,
    /// Point to which its machines go back whenever its account is emptied.
    #[serde(default)]
    pub ground: Option<String>,
    /// Cloud in whose account a lost one has something. The others have it in their content.
    #[serde(default)]
    pub account: Option<String>,
    /// Why some of its devices could not be kept when the application was closed. The learner is told until
    /// they turn it on again.
    #[serde(default)]
    pub lost: Vec<Value>,
}

/// An attempt of a mock exam, with what the lab keeps for it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Sitting {
    pub attempt: Reference,
    /// Identifier of the exam in the certification.
    pub exam: String,
    pub tasks: Vec<Task>,
    /// Its tasks happen in the same machines, and all of them have the same points.
    #[serde(default)]
    pub shared: bool,
    /// The exam has ended or is gone, and what is left of the lab can only be deleted.
    #[serde(default)]
    pub is_over: bool,
}

impl Sitting {
    /// One of its exercises, as the one that is being done.
    pub fn current(&self, task: &Task) -> Current {
        Current {
            exercise: task.exercise.clone(),
            attempt: self.attempt.clone(),
            start: task.start.clone(),
        }
    }
}

/// An exercise of a mock exam. Unless they share the machines, each one goes on from its own starting
/// point, whatever happens in the others.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Task {
    pub exercise: String,
    /// Point in which it is ready to begin.
    pub start: String,
    /// Point in which the learner left it the last time.
    pub end: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Machine {
    /// Identifier in the certification.
    pub id: String,
    /// Name in the environment, which nothing else has.
    pub name: String,
    /// Identifier in the environment, known when it exists.
    pub key: Option<String>,
    /// What its program asks for before obeying. Those made before 0.7 have none.
    #[serde(default)]
    pub secret: Option<String>,
    pub learner: String,
    /// With which the learner enters where a key is not enough, as in front of its screen.
    #[serde(default)]
    pub password: Option<String>,
    /// When its system stops working, if it says so.
    #[serde(default)]
    pub expires: Option<i64>,
    pub memory_mib: u64,
    pub processors: u64,
    pub cards: Vec<Card>,
    /// The one by which its environment reaches it, which is in no network of the lab.
    #[serde(default)]
    pub entrance: Option<Card>,
    /// Hardware address of the card that goes to the internet, if any of its networks does.
    #[serde(default)]
    pub internet: Option<String>,
    /// Nothing is installed in it, so the application cannot enter. Its addresses are those that whoever
    /// installs it should give it.
    #[serde(default)]
    pub is_empty: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Card {
    pub network: String,
    pub hardware: String,
    /// With the size of its network, as `10.20.30.5/24`. It is empty in a link.
    pub address: String,
}

/// What a machine has when nobody has given it any card.
const OWN_ADDRESS: &str = "127.0.0.1";
const OWN_HARDWARE: &str = "000000000000";

impl Card {
    /// One that an environment says that it has given, with its hardware address as anyone writes it.
    pub fn given(hardware: &str, address: &str) -> Self {
        Card {
            network: String::new(),
            hardware: hardware.replace(':', "").to_uppercase(),
            address: address.to_string(),
        }
    }

    /// The one of a link has no address that the application knows.
    pub fn host(&self) -> Option<&str> {
        Some(host(&self.address)).filter(|address| !address.is_empty())
    }
}

/// A hardware address, with colons between each two digits.
pub fn written_hardware(address: &str) -> String {
    let pairs = address.as_bytes().chunks(2).map(String::from_utf8_lossy);
    pairs.collect::<Vec<_>>().join(":").to_lowercase()
}

/// An address without the size of its network.
pub fn host(address: &str) -> &str {
    address.split('/').next().unwrap_or_default()
}

impl Machine {
    /// Address with which another machine reaches this one: that of a network that both have, or
    /// the first one, to which some machine in between can lead.
    pub fn address_from(&self, other: &Machine) -> Option<&str> {
        let is_shared = |card: &&Card| {
            let mut others = other.cards.iter();
            others.any(|other| other.network == card.network)
        };
        let mut shared = self.cards.iter().filter(is_shared);
        shared.find_map(Card::host).or_else(|| self.address())
    }

    /// Makes it answer as the one that was kept from which it comes, with the same addresses.
    pub fn take_after(&mut self, old: &Machine) {
        self.secret = old.secret.clone();
        for (own, old) in self.cards.iter_mut().zip(&old.cards) {
            own.address = old.address.clone();
            if self.is_empty {
                // Another machine can already expect it, and this one has nothing that knows it.
                own.hardware = old.hardware.clone();
            }
        }
    }

    /// The first of its addresses.
    pub fn address(&self) -> Option<&str> {
        self.cards.iter().find_map(Card::host)
    }

    /// The one that the certification can name, which it has even if it is in no network of the lab.
    fn shown_address(&self) -> &str {
        let entrance = || self.entrance.as_ref()?.host();
        self.address().or_else(entrance).unwrap_or(OWN_ADDRESS)
    }

    /// The same with the hardware address of its first card.
    fn shown_hardware(&self) -> String {
        let first = self.cards.first().or(self.entrance.as_ref());
        written_hardware(first.map_or(OWN_HARDWARE, |card| &card.hardware))
    }

    /// Writes down the cards that its environment says that it has.
    pub fn take_cards(&mut self, given: Vec<Card>) {
        for card in given {
            let mut own = self.cards.iter_mut();
            match own.find(|own| own.host() == card.host()) {
                Some(own) => own.hardware = card.hardware,
                None => self.entrance = Some(card),
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Network {
    pub id: String,
    pub name: String,
}

/// The exercise that is being done.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Current {
    pub exercise: String,
    pub attempt: Reference,
    /// Point just before its preparation.
    pub start: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Point {
    pub id: String,
    /// Those of the application have no title.
    pub title: Option<String>,
    /// Whether it is being made. If that is interrupted, some machines do not have it.
    #[serde(default)]
    pub pending: bool,
    pub created: i64,
    pub done: Vec<String>,
    pub current: Option<Current>,
    /// What the learner had written then in the objectives of the current exercise.
    #[serde(default)]
    pub given: Value,
    /// Machines that nobody else could enter then, so they are kept as they were before.
    #[serde(default)]
    pub locked: Vec<String>,
    /// Names of the machines that it has. Without any, they are all.
    #[serde(default)]
    pub machines: Vec<String>,
}

/// Start of the name of everything the application makes outside its folder.
pub fn mark() -> String {
    format!("{}-", BRAND["identifier"].as_str().unwrap_or_default())
}

/// The same of what a lab makes, by its identifier.
pub fn prefix_of(id: &str) -> String {
    format!("{}{id}-", mark())
}

impl Lab {
    /// The record of a lab of which only what it left in an environment is known, to delete it.
    pub fn lost(id: &str, environment: &str, names: &[String]) -> Self {
        let machine = |name: &String| Machine {
            id: name.clone(),
            name: name.clone(),
            ..Machine::default()
        };
        Lab {
            id: id.to_string(),
            environment: environment.to_string(),
            // Each one can be deleted at the same time as any other.
            scenario: id.to_string(),
            created: now(),
            machines: names.iter().map(machine).collect(),
            ..Lab::default()
        }
    }

    pub fn read(folder: &Path) -> Result<Self> {
        Self::parse(&read(&folder.join(RECORD))?)
    }

    fn parse(record: &[u8]) -> Result<Self> {
        let lab: Self = serde_json::from_slice(record)?;
        match lab.format <= Format::CURRENT {
            true => Ok(lab),
            false => Err(Error::new(Code::NotSupported, &lab.id)),
        }
    }

    /// Writes down that a lost lab has something in the account of an environment, if its key is there.
    pub fn adopt(&mut self, provider: &dyn Provider) {
        let key = provider
            .account()
            .map(|account| account.key(&self.prefix()));
        let is_key = |machine: &Machine| Some(&machine.name) == key.as_ref();
        if self.machines.iter().any(is_key) {
            self.machines.retain(|machine| !is_key(machine));
            self.account = Some(provider.name().to_string());
        }
    }

    /// Joins what two environments have of a lost lab. Its machines are all in one of them, and its account
    /// can be in the other one.
    pub fn join(self, other: Self) -> Self {
        let account = self.account.clone().or_else(|| other.account.clone());
        let main = match self.machines.is_empty() && self.networks.is_empty() {
            true => other,
            false => self,
        };
        Lab { account, ..main }
    }

    /// Name of the cloud in whose account part of it happens, or all of it.
    pub fn cloud(&self) -> Option<String> {
        cloud(&self.content["lab"]).or_else(|| self.account.clone())
    }

    /// Whether the lab itself makes something in the account, so what it prepares is lost with it.
    pub fn prepares_account(&self) -> bool {
        let mut steps = list(&self.content["lab"]["prepare"]).iter();
        steps.any(|step| step["resource"].is_string())
    }

    /// Whether something of it is in an environment, or in the account of that name.
    pub fn is_in(&self, name: &str) -> bool {
        self.environment == name || self.cloud().is_some_and(|cloud| cloud == name)
    }

    pub fn folder(&self, paths: &Paths) -> PathBuf {
        paths.labs.join(&self.id)
    }

    /// Whether it is where the devices of other labs are, and not of a certification.
    pub fn is_simulator(&self) -> bool {
        self.certification.is_empty() && self.content["lab"].is_object()
    }

    /// Start of the names of everything it has outside its folder.
    pub fn prefix(&self) -> String {
        prefix_of(&self.id)
    }

    /// Names of its machines in the environment.
    pub fn names(&self) -> Vec<&str> {
        let machines = self.machines.iter();
        machines.map(|machine| machine.name.as_str()).collect()
    }

    /// Those of a point, which are all of them if it does not say which ones.
    pub fn names_of<'a>(&'a self, only: &'a [String]) -> Vec<&'a str> {
        match only.is_empty() {
            true => self.names(),
            false => only.iter().map(String::as_str).collect(),
        }
    }

    /// Its machines in which the application can enter.
    pub fn systems(&self) -> impl Iterator<Item = &Machine> {
        let machines = self.machines.iter();
        machines.filter(|machine| !is_unattended(self, machine))
    }

    /// One of its machines, by its identifier in the certification.
    pub fn machine(&self, id: &Value) -> Result<&Machine> {
        let found = self.machines.iter().find(|machine| *id == machine.id);
        found.ok_or_else(|| Error::new(Code::InvalidCertification, id))
    }

    /// The same in another computer, with what each machine takes in it.
    pub fn size_in(&self, sizes: &BTreeMap<String, u64>) -> u64 {
        let own = self.names().into_iter().filter_map(|name| sizes.get(name));
        own.sum()
    }

    /// What it takes from the disk, in bytes.
    pub fn size(&self, paths: &Paths) -> u64 {
        folder_size(&self.folder(paths))
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        let folder = self.folder(paths);
        fs::create_dir_all(&folder)?;
        let content = serde_json::to_vec_pretty(self)?;
        Ok(write_whole(&folder.join(RECORD), &content)?)
    }

    /// Leaves out the record, which is the last thing to delete.
    pub fn remove_files(&self, paths: &Paths) -> Result<()> {
        let folder = self.folder(paths);
        for entry in fs::read_dir(&folder)?.flatten() {
            if entry.file_name() == RECORD {
                continue;
            }
            match entry.file_type()?.is_dir() {
                true => crate::paths::remove_folder(&entry.path())?,
                false => patiently(|| fs::remove_file(entry.path()))?,
            }
        }
        Ok(crate::paths::remove_folder(&folder)?)
    }

    pub fn exercise(&self, id: &str) -> &Value {
        &self.content["exercises"][id]
    }

    /// An exercise with its values.
    pub fn filled(&self, id: &str) -> Value {
        let mut exercise = self.exercise(id).clone();
        checks::fill(&mut exercise, &self.lookup(&self.values_for(Some(id))));
        exercise
    }

    /// Whether some exercise gives the learner the console of a machine.
    pub fn may_use_console(&self, machine: &str) -> bool {
        let exercises = self.content["exercises"].as_object().into_iter().flatten();
        let mut consoles = exercises.flat_map(|(_, exercise)| strings(&exercise["console"]));
        consoles.any(|id| id == machine)
    }

    /// Machines of which the learner only has the console now, by their identifiers. Their system may
    /// not start, so nobody waits for them to answer.
    pub fn consoles(&self) -> BTreeSet<String> {
        let Some(current) = &self.current else {
            return BTreeSet::new();
        };
        let shared = self.exam.iter().filter(|sitting| sitting.shared);
        let shared = shared.flat_map(|sitting| &sitting.tasks);
        let exercises = shared.map(|task| &task.exercise).chain([&current.exercise]);
        let pending = exercises.filter(|id| !self.done.contains(id));
        let consoles = pending.flat_map(|id| strings(&self.exercise(id)["console"]));
        consoles.map(str::to_string).collect()
    }

    /// Name of the reservation of its scenario, or of its exam. There is only one lab for practising
    /// each scenario. What is left of an exam has its own, so deleting it does not stop the next one.
    pub fn place(&self) -> String {
        match &self.exam {
            Some(sitting) if sitting.is_over => place(&self.certification, &self.id),
            Some(sitting) => exam_place(&self.certification, &sitting.exam),
            None => place(&self.certification, &self.scenario),
        }
    }

    /// Its part in a mock exam. Only for the labs that have it.
    pub fn sitting(&mut self) -> Result<&mut Sitting> {
        self.exam
            .as_mut()
            .ok_or_else(|| Error::new(Code::NotFound, &self.id))
    }

    /// Values of some groups together.
    pub fn values_of<'a>(&self, groups: impl Iterator<Item = &'a str>) -> Values {
        let groups = groups.filter_map(|group| self.values.get(group));
        groups.flat_map(Values::clone).collect()
    }

    /// Values that an exercise can use, or those of the scenario.
    pub fn values_for(&self, exercise: Option<&str>) -> Values {
        let own = exercise.map_or(&Value::Null, |id| &self.exercise(id)["variables"]);
        let shared = ["lab", "scenario"].map(|name| strings(&self.content[name]["variables"]));
        self.values_of(shared.into_iter().flatten().chain(strings(own)))
    }

    /// Users and passwords that the exercises give to a machine, any of which it could have now.
    pub fn credentials(&self, machine: &str) -> Vec<Value> {
        let exercises = self.content["exercises"].as_object().into_iter().flatten();
        let own = exercises.flat_map(|(id, exercise)| {
            let mut own = exercise["credentials"].clone();
            fill_with(&mut own, &self.lookup(&self.values_for(Some(id))));
            list(&own).to_vec()
        });
        own.filter(|own| own["machine"] == machine).collect()
    }

    pub fn address(&self, machine: &str) -> Option<String> {
        let machine = self.machines.iter().find(|known| known.id == machine)?;
        machine.address().map(str::to_string)
    }

    /// Kind and name of what a step makes in the account, by the identifier that the step gives it.
    pub fn resource(&self, id: &str) -> Option<(String, String)> {
        let steps = |place: &Value, exercise: Option<&str>| {
            let steps = ["prepare", "solve"].into_iter();
            let mut steps = steps.flat_map(|part| list(&place[part]));
            let mut found = steps.find(|step| step["id"] == id)?.clone();
            fill_with(&mut found, &self.lookup(&self.values_for(exercise)));
            let text = |name: &str| found[name].as_str().map(str::to_string);
            Some((text("resource")?, text("name")?))
        };
        let mut shared = ["lab", "scenario"].iter();
        let exercises = self.content["exercises"].as_object().into_iter().flatten();
        shared
            .find_map(|part| steps(&self.content[*part], None))
            .or_else(|| {
                exercises
                    .into_iter()
                    .find_map(|(id, own)| steps(own, Some(id)))
            })
    }

    /// Finds the value of what is written between braces.
    pub fn lookup(&self, values: &Values) -> impl Fn(Placeholder) -> Option<String> {
        let known = |id: &str| self.machines.iter().find(|known| known.id == id);
        move |placeholder| match placeholder {
            Placeholder::Variable(name) => values.get(name).cloned(),
            Placeholder::MachineAddress(id) => Some(known(id)?.shown_address().to_string()),
            Placeholder::MachineHardware(id) => Some(known(id)?.shown_hardware()),
            _ => None,
        }
    }

    /// Forgets the points of the application that nothing uses. Returns which ones.
    pub fn drop_points(&mut self) -> Vec<String> {
        let fixed = self.unsettled.iter().chain(&self.ground);
        let mut used: Vec<String> = fixed.cloned().collect();
        let named = self.points.iter().filter(|point| point.title.is_some());
        let currents = named.map(|point| &point.current).chain([&self.current]);
        used.extend(currents.flatten().map(|current| current.start.clone()));
        for task in self.exam.iter().flat_map(|sitting| &sitting.tasks) {
            used.push(task.start.clone());
            used.extend(task.end.clone());
        }
        let is_used =
            |point: &Point| !point.pending && (point.title.is_some() || used.contains(&point.id));
        let unused = self.points.iter().filter(|point| !is_used(point));
        let unused = unused.map(|point| point.id.clone()).collect();
        self.points.retain(is_used);
        unused
    }
}

/// The cloud that a lab declares, with the name of its environment.
pub fn cloud(declared: &Value) -> Option<String> {
    let service = declared["cloud"]["service"].as_str()?;
    Some(format!("cloud:{service}"))
}

pub fn place(certification: &str, scenario: &str) -> String {
    format!("lab/{certification}/{scenario}")
}

pub fn exam_place(certification: &str, exam: &str) -> String {
    format!("exam/{certification}/{exam}")
}

/// The folder of the lab to which something belongs, by its name in its environment.
pub fn folder_of(labs: &Path, name: &str) -> Result<PathBuf> {
    let is_own = |folder: &PathBuf| {
        let id = folder.file_name().unwrap_or_default().to_string_lossy();
        name.starts_with(&prefix_of(&id))
    };
    let mut folders = fs::read_dir(labs)?.flatten().map(|lab| lab.path());
    let found = folders.find(is_own);
    found.ok_or_else(|| Error::new(Code::NotFound, name))
}

/// What belongs to each lab, by the names of some things.
pub fn by_lab(names: Vec<String>) -> BTreeMap<String, Vec<String>> {
    let mut labs = BTreeMap::<String, Vec<String>>::new();
    for name in names {
        let rest = name.strip_prefix(&mark()).unwrap_or_default();
        // Anyone can give a name to a machine, and this one becomes the name of a folder.
        if let Some((id, _)) = rest.split_once('-')
            && is_id(id)
        {
            labs.entry(id.to_string()).or_default().push(name);
        }
    }
    labs
}

/// Whether what could not be read exists.
fn is_there(error: &io::Error) -> bool {
    error.kind() != io::ErrorKind::NotFound
}

/// Every lab with a record that this version understands, from oldest to newest, and why there is another
/// one whose record cannot be read now, if there is any.
pub fn look(paths: &Paths) -> Result<(Vec<Lab>, Option<Error>)> {
    let mut labs = Vec::new();
    let mut unread = None;
    for entry in fs::read_dir(&paths.labs)?.flatten() {
        match read(&entry.path().join(RECORD)) {
            Ok(record) => labs.extend(Lab::parse(&record)),
            Err(error) if is_there(&error) && is_id(&entry.file_name().to_string_lossy()) => {
                let detail = format!("{}: {error}", entry.path().display());
                unread = Some(Error::new(Code::Files, detail));
            }
            Err(_) => {}
        }
    }
    labs.sort_by_key(|lab: &Lab| lab.created);
    Ok((labs, unread))
}

/// Those that can be read. One that cannot does not stop what is done with the others.
pub fn all(paths: &Paths) -> Result<Vec<Lab>> {
    Ok(look(paths)?.0)
}

/// All of them, or a failure. It is for whoever is about to delete something because no lab has it.
pub fn every(paths: &Paths) -> Result<Vec<Lab>> {
    match look(paths)? {
        (labs, None) => Ok(labs),
        (_, Some(unread)) => Err(unread),
    }
}

/// The oldest one that is as asked, if there is any. It fails if it could be one whose record cannot be read now:
/// another one would be made in its place.
pub fn find(paths: &Paths, is_it: impl Fn(&Lab) -> bool) -> Result<Option<Lab>> {
    let (labs, unread) = look(paths)?;
    match (labs.into_iter().find(is_it), unread) {
        (None, Some(unread)) => Err(unread),
        (found, _) => Ok(found),
    }
}

/// What can be known of a lab whose record is of another version of the application, which this one does not
/// understand. It can only be deleted.
pub struct Foreign {
    pub id: String,
    pub title: Option<String>,
    /// Environment of its machines.
    pub environment: Option<String>,
    /// Cloud in whose account it has something.
    pub cloud: Option<String>,
}

impl Foreign {
    /// Everything in which it has something.
    pub fn places(&self) -> impl Iterator<Item = &String> {
        self.environment.iter().chain(&self.cloud)
    }
}

pub fn foreign(paths: &Paths) -> Result<Vec<Foreign>> {
    let foreign = folders(paths)?.into_iter().filter_map(|id| {
        // It is read only once: any other lab can be deleted meanwhile, and it would look like one of these.
        let record = read(&paths.labs.join(&id).join(RECORD)).ok()?;
        let is_known = Lab::parse(&record).is_ok();
        let record: Value = serde_json::from_slice(&record).ok()?;
        let text = |value: &Value| value.as_str().map(str::to_string);
        (record.is_object() && !is_known).then(|| Foreign {
            id,
            title: text(&record["content"]["scenario"]["title"]),
            environment: text(&record["environment"]),
            cloud: cloud(&record["content"]["lab"]).or_else(|| text(&record["account"])),
        })
    });
    Ok(foreign.collect())
}

/// Names of the folders without a record, or with one that is not even a record, as after a failure of the
/// disk.
pub fn damaged(paths: &Paths) -> Result<Vec<String>> {
    let mut damaged = folders(paths)?;
    damaged.retain(|id| match read(&paths.labs.join(id).join(RECORD)) {
        Ok(record) => !serde_json::from_slice::<Value>(&record).is_ok_and(|it| it.is_object()),
        Err(error) => !is_there(&error),
    });
    Ok(damaged)
}

/// Names of the folders of all the labs, whatever their records are like.
pub fn folders(paths: &Paths) -> Result<Vec<String>> {
    let entries = fs::read_dir(&paths.labs)?.flatten();
    let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
    Ok(names.filter(|name| is_id(name)).collect())
}

/// Names of the environments in which some labs are.
pub fn environments(labs: &[Lab]) -> BTreeSet<&str> {
    labs.iter().map(|lab| lab.environment.as_str()).collect()
}

/// Whether it is the identifier of a lab. What is called in another way is not of the application.
pub fn is_id(name: &str) -> bool {
    is_code(name, 2 * ID_BYTES)
}

/// Memory, processors and disk that a machine cannot go without.
pub struct Minimum {
    pub memory_mib: u64,
    pub processors: u64,
    pub disk_mib: u64,
}

/// What each machine of a lab takes, at least, from an environment that gives it for itself.
pub fn needs<'a>(lab: &'a Value, images: &'a Value, provider: &dyn Provider) -> Vec<Needs<'a>> {
    let number = |value: &Value| value.as_u64().unwrap_or(0);
    let machines = list(&lab["machines"]).iter();
    let needs = machines.map(|machine| {
        let image = &images[machine["image"].as_str().unwrap_or_default()];
        let source = images::source_for(image, provider);
        let reference = source.and_then(|source| source["reference"].as_str());
        let extra = list(&machine["extra-disks"]).iter();
        Needs {
            image: reference.unwrap_or_default(),
            memory_mib: number(&machine["memory-mib"]["minimum"]),
            processors: number(&machine["cpus"]["minimum"]),
            cards: list(&machine["interfaces"]).len() as u64,
            disk_gib: number(&machine["disk-gib"]),
            extra_disks_gib: extra.map(|disk| number(&disk["size-gib"])).collect(),
        }
    });
    needs.collect()
}

/// The same for a whole lab. Without an environment, it is what it would take in this computer.
pub fn minimum(
    paths: &Paths,
    lab: &Value,
    images: &Value,
    provider: Option<&dyn Provider>,
) -> Minimum {
    let machines = list(&lab["machines"]).iter();
    // It writes the memory of a machine that is saved.
    let keeps_memory = provider.is_none_or(Provider::keeps_memory);
    // The disk of a machine is never smaller than that of its image.
    let disk_of_image = |machine: &Value| {
        let image = &images[machine["image"].as_str()?];
        images::disk_mib(
            paths,
            images::source_for(image, provider?)?,
            provider?.name(),
        )
    };
    let zero = Minimum {
        memory_mib: 0,
        processors: 0,
        disk_mib: 0,
    };
    machines.fold(zero, |total, machine| {
        let number = |value: &Value| value.as_u64().unwrap_or(0);
        let extra = list(&machine["extra-disks"]).iter();
        let extra: u64 = extra.map(|disk| number(&disk["size-gib"])).sum();
        let memory = number(&machine["memory-mib"]["minimum"]);
        let written = if keeps_memory { memory } else { 0 };
        let system = number(&machine["disk-gib"]) * 1024;
        let system = system.max(disk_of_image(machine).unwrap_or(0));
        Minimum {
            memory_mib: total.memory_mib + memory,
            // Machines share the processors, so the one that needs the most decides.
            processors: total.processors.max(number(&machine["cpus"]["minimum"])),
            disk_mib: total.disk_mib + system + extra * 1024 + written,
        }
    })
}
