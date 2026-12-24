//! Makes a lab from what a certification declares, and deletes it.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};
use std::{fs, thread};

use serde_json::{Value, json};
use standard::certification::{list, strings};
use standard::network;

use super::guest::Guest;
use super::lab::{Card, Lab, Machine, Network, mark, minimum};
use super::provider::{Capacity, NewMachine, Provider};
use super::{Work, images, keys, seed, support};
use crate::app::App;
use crate::engine::random::Random;
use crate::engine::variables::{self, Values, fill_with};
use crate::error::{Code, Error, Result};
use crate::install;
use crate::library::Content;
use crate::paths::{hexadecimal, now, random_bytes};

/// Memory that is always left for the computer.
const MEMORY_RESERVE_MIB: u64 = 1024;
/// First position that the application gives to a machine in a network.
const FIRST_ADDRESS: u128 = 10;
const DELETE_LIMIT: Duration = Duration::from_secs(60);

/// Values of each group of variables.
pub type Groups = BTreeMap<String, Values>;

/// Fails if there is not enough of something, and says how much.
pub fn check_room(free: &Capacity, memory: u64, processors: u64, disk: u64) -> Result<()> {
    let free_memory = free.memory_mib.saturating_sub(MEMORY_RESERVE_MIB);
    for (code, needed, free) in [
        (Code::NotEnoughMemory, memory, free_memory),
        (Code::NotEnoughProcessors, processors, free.processors),
        (Code::NotEnoughDisk, disk, free.disk_mib),
    ] {
        if needed > free {
            return Err(Error::new(code, format!("{needed} > {free}")));
        }
    }
    Ok(())
}

impl App {
    /// Makes the lab of a scenario and leaves it on, ready for any of its exercises.
    pub(super) fn create_lab(
        &self,
        content: &Content,
        exercise: &str,
        values: Option<Groups>,
        work: &Work,
    ) -> Result<Lab> {
        let provider = self.provider()?;
        provider.check()?;
        let mut lab = self.describe_lab(content, exercise, values, provider)?;
        lab.save(&self.paths)?;
        let made = self.make_lab(content, &mut lab, provider, work);
        if let Err(error) = made {
            work.stage("delete");
            // If something is left, the record stays and it is deleted in the next start.
            if let Err(left) = self.destroy_lab(&lab) {
                work.log(&left.to_string());
            }
            return Err(error);
        }
        Ok(lab)
    }

    /// Decides everything about the lab before touching the environment.
    fn describe_lab(
        &self,
        content: &Content,
        exercise: &str,
        values: Option<Groups>,
        provider: &dyn Provider,
    ) -> Result<Lab> {
        let resolved = &content.resolved;
        let exercise = &resolved["exercises"][exercise];
        let problems = support::problems(resolved, exercise, Some(provider.name()));
        if !problems.is_empty() {
            return Err(Error::new(Code::NotSupported, problems.join(", ")));
        }
        let scenario_id = exercise["scenario"].as_str().unwrap_or_default();
        let scenario = &resolved["scenarios"][scenario_id];
        let declared = &resolved["labs"][scenario["lab"].as_str().unwrap_or_default()];
        let exercises: serde_json::Map<_, _> = resolved["exercises"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, exercise)| exercise["scenario"] == scenario_id)
            .map(|(id, exercise)| (id.clone(), exercise.clone()))
            .collect();
        let images: serde_json::Map<_, _> = list(&declared["machines"])
            .iter()
            .filter_map(|machine| machine["image"].as_str())
            .map(|id| (id.to_string(), resolved["images"][id].clone()))
            .collect();

        let least = minimum(declared);
        let sources = images
            .values()
            .filter_map(|image| images::source_for(image, provider.name()));
        let download: u64 = sources
            .map(|source| images::needed_disk(&self.paths, source))
            .sum();
        let free = provider.capacity(&self.paths.labs)?;
        check_room(
            &free,
            least.memory_mib,
            least.processors,
            least.disk_mib + download,
        )?;

        let used = |item: &Value| {
            strings(&item["variables"])
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let groups: BTreeSet<String> = [declared, scenario]
            .into_iter()
            .chain(exercises.values())
            .flat_map(used)
            .collect();
        let id = hexadecimal(&random_bytes::<4>());
        let mut lab = Lab {
            certification: content.key.clone(),
            title: resolved["certification"]["title"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            version: content.installed.current.version.clone(),
            language: content.language.clone(),
            scenario: scenario_id.to_string(),
            values: complete_values(&resolved["variables"], groups, values)?,
            content: json!({
                "scenario": scenario,
                "lab": declared,
                "images": images,
                "exercises": exercises,
            }),
            created: now(),
            complete: false,
            machines: Vec::new(),
            networks: Vec::new(),
            done: Vec::new(),
            current: None,
            points: Vec::new(),
            unsettled: None,
            id,
        };
        let name = |part: &str| format!("{}{}-{part}", mark(), lab.id);
        lab.networks = list(&declared["networks"])
            .iter()
            .filter_map(|network| network["id"].as_str())
            .map(|id| Network {
                id: id.to_string(),
                name: name(id),
            })
            .collect();
        lab.machines = describe_machines(&lab, &free, name)?;
        Ok(lab)
    }

    fn make_lab(
        &self,
        content: &Content,
        lab: &mut Lab,
        provider: &dyn Provider,
        work: &Work,
    ) -> Result<()> {
        let folder = lab.folder(&self.paths);
        let version = install::folder(&self.paths, &content.key, &content.installed.current);
        for name in ["scripts", "files"] {
            copy_folder(&version.join(name), &folder.join(name))?;
        }
        for (name, value) in &lab.values_for(None) {
            work.log(&format!("{name} = {value}"));
        }
        let mut bases = BTreeMap::new();
        for (id, image) in lab.content["images"].as_object().into_iter().flatten() {
            let source = images::source_for(image, provider.name());
            let source = source.ok_or(Code::NotSupported)?;
            // Two labs with the same image do not prepare it twice.
            let _turn = self
                .importing
                .lock()
                .unwrap_or_else(|broken| broken.into_inner());
            work.check()?;
            let base = images::ensure(&self.paths, provider, image, source, work)?;
            bases.insert(id.clone(), base);
        }

        work.check()?;
        work.stage("create");
        for network in &lab.networks {
            work.log(&network.name);
            provider.create_network(&network.name)?;
        }
        let keys = keys::create(&folder)?;
        for index in 0..lab.machines.len() {
            work.check()?;
            let machine = &lab.machines[index];
            let declared = seed::declared(lab, machine);
            let disc = folder.join(format!("{}.iso", machine.id));
            fs::write(&disc, seed::disc(lab, machine, &keys))?;
            let networks = |id: &str| lab.networks.iter().find(|network| network.id == id);
            let cards = machine.cards.iter().filter_map(|card| {
                Some((
                    networks(&card.network)?.name.as_str(),
                    card.hardware.as_str(),
                ))
            });
            let extra = list(&declared["extra-disks"]).iter();
            work.log(&format!(
                "{} · {} MiB · {} CPU",
                machine.name, machine.memory_mib, machine.processors
            ));
            let key = provider.create_machine(&NewMachine {
                name: &machine.name,
                folder: &folder,
                base: &bases[declared["image"].as_str().unwrap_or_default()],
                seed: &disc,
                memory_mib: machine.memory_mib,
                processors: machine.processors,
                disk_gib: declared["disk-gib"].as_u64().unwrap_or_default(),
                extra_disks_gib: extra.filter_map(|disk| disk["size-gib"].as_u64()).collect(),
                cards: cards.collect(),
                nested: declared["nested-virtualization"] == true,
            })?;
            lab.machines[index].key = Some(key);
            lab.save(&self.paths)?;
        }
        let access = seed::access(lab, &folder, |machine| {
            provider.proxy(
                machine.key.as_deref().unwrap_or_default(),
                super::ACCESS_PORT,
            )
        });
        fs::write(folder.join("ssh"), access)?;

        work.stage("start");
        for machine in &lab.machines {
            provider.start(&machine.name)?;
        }
        for machine in &lab.machines {
            let guest = Guest::new(provider, lab, machine, &folder);
            guest.wait(work, None)?;
            work.stage("configure");
            guest.settle()?;
            provider.eject(&machine.name)?;
            fs::remove_file(folder.join(format!("{}.iso", machine.id)))?;
        }
        work.stage("prepare");
        for part in ["lab", "scenario"] {
            self.run_steps(lab, &lab.content[part]["prepare"], None, work)?;
        }
        lab.complete = true;
        lab.save(&self.paths)
    }

    /// Runs some steps of the certification in their machines.
    pub(super) fn run_steps(
        &self,
        lab: &Lab,
        steps: &Value,
        exercise: Option<&str>,
        work: &Work,
    ) -> Result<()> {
        let folder = lab.folder(&self.paths);
        let values = lab.values_for(exercise);
        for step in list(steps) {
            work.check()?;
            let machine = lab
                .machines
                .iter()
                .find(|machine| step["machine"] == machine.id);
            let machine = machine.ok_or(Code::InvalidCertification)?;
            Guest::new(self.provider()?, lab, machine, &folder).step(step, &values)?;
        }
        Ok(())
    }

    /// Deletes everything that the record of a lab says, and at the end the record.
    pub(super) fn destroy_lab(&self, lab: &Lab) -> Result<()> {
        let provider = self.provider()?;
        let folder = lab.folder(&self.paths);
        let start = Instant::now();
        let prefix = format!("{}{}-", mark(), lab.id);
        let remove = || -> Result<()> {
            for machine in &lab.machines {
                provider.remove_machine(&machine.name, &folder)?;
            }
            for network in &lab.networks {
                provider.remove_network(&network.name)?;
            }
            let left = provider.list(&prefix)?;
            let machines = left.machines.into_iter().map(|machine| machine.name);
            let left: Vec<_> = machines.chain(left.networks).collect();
            match left.is_empty() {
                true => Ok(()),
                false => Err(Error::new(Code::Hypervisor, left.join(", "))),
            }
        };
        // What an interrupted creation was asking for can appear after it ended.
        let mut turns = if lab.complete { 1 } else { 2 };
        // If this is also interrupted, the next start ends it.
        let mut halfway = lab.clone();
        halfway.complete = false;
        halfway.save(&self.paths)?;
        loop {
            let result = remove().and_then(|()| {
                turns -= 1;
                match turns {
                    0 => lab.remove_files(&self.paths),
                    _ => Ok(()),
                }
            });
            match result {
                Ok(()) if turns == 0 => return Ok(()),
                Ok(()) => thread::sleep(Duration::from_secs(3)),
                Err(error) if start.elapsed() > DELETE_LIMIT => return Err(error),
                // The environment can be using something still.
                Err(_) => {
                    turns = turns.max(1);
                    thread::sleep(Duration::from_secs(1));
                }
            }
        }
    }
}

/// Uses the values that are given, and generates those of the other groups.
fn complete_values(
    declared: &Value,
    groups: BTreeSet<String>,
    given: Option<Groups>,
) -> Result<Groups> {
    let mut values = given.unwrap_or_default();
    let mut random = Random::new(i64::from_le_bytes(random_bytes()));
    for group in groups {
        if let Entry::Vacant(place) = values.entry(group) {
            let generated = variables::generate(&[&declared[place.key()]], &mut random)?;
            place.insert(generated);
        }
    }
    Ok(values)
}

fn describe_machines(
    lab: &Lab,
    free: &Capacity,
    name: impl Fn(&str) -> String,
) -> Result<Vec<Machine>> {
    let mut declared = lab.content["lab"].clone();
    fill_with(&mut declared, &lab.lookup(&lab.values_for(None)));
    let number = |value: &Value| value.as_u64().unwrap_or(0);
    let machines = list(&declared["machines"]);
    let fixed = |machine: &Value| {
        list(&machine["interfaces"])
            .iter()
            .filter_map(|card| card["address"].as_str().map(str::to_string))
            .collect::<Vec<_>>()
    };
    let mut taken: BTreeSet<String> = machines.iter().flat_map(fixed).collect();
    // What is left after giving every machine its minimum.
    let mut spare = free
        .memory_mib
        .saturating_sub(MEMORY_RESERVE_MIB + minimum(&declared).memory_mib);
    let mut described = Vec::new();
    for machine in machines {
        let memory = &machine["memory-mib"];
        let extra = spare.min(number(&memory["ideal"]).saturating_sub(number(&memory["minimum"])));
        spare -= extra;
        let mut cards = Vec::new();
        for card in list(&machine["interfaces"]) {
            let wrong = || Error::new(Code::InvalidCertification, &card["network"]);
            let networks = list(&declared["networks"]);
            let network = networks
                .iter()
                .find(|network| network["id"] == card["network"]);
            let range = network
                .and_then(|network| network["cidr"].as_str())
                .ok_or_else(wrong)?;
            let network = network::Network::parse(range).ok_or_else(wrong)?;
            let address = match card["address"].as_str() {
                Some(address) => address.to_string(),
                None => (FIRST_ADDRESS.min(network.last_host())..=network.last_host())
                    .map(|position| network.address(position).to_string())
                    .find(|address| !taken.contains(address))
                    .ok_or_else(wrong)?,
            };
            taken.insert(address.clone());
            let size = range.split('/').next_back().unwrap_or_default();
            cards.push(Card {
                network: card["network"].as_str().unwrap_or_default().to_string(),
                // The start says that nobody assigned it to a manufacturer.
                hardware: format!("02{}", hexadecimal(&random_bytes::<5>())).to_uppercase(),
                address: format!("{address}/{size}"),
            });
        }
        let id = machine["id"].as_str().unwrap_or_default();
        described.push(Machine {
            id: id.to_string(),
            name: name(id),
            key: None,
            learner: machine["learner-user"]
                .as_str()
                .unwrap_or("student")
                .to_string(),
            // Hyper-V only admits even amounts, and no other environment minds.
            memory_mib: (number(&memory["minimum"]) + extra).next_multiple_of(2),
            processors: number(&machine["cpus"]["ideal"]).min(free.processors),
            cards,
        });
    }
    Ok(described)
}

fn copy_folder(from: &std::path::Path, to: &std::path::Path) -> Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        match entry.file_type()?.is_dir() {
            true => copy_folder(&entry.path(), &target)?,
            false => fs::copy(entry.path(), target).map(drop)?,
        }
    }
    Ok(())
}
