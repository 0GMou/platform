//! Makes a lab from what a certification declares, and deletes it.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use std::{fs, thread};

use codes::hexadecimal;
use serde_json::{Value, json};
use standard::certification::{list, strings};
use standard::network;

use super::guest::{Guest, START_LIMIT, firmware, is_device, is_nested, is_unattended};
use super::kept::Kept;
use super::lab::{self, Card, Lab, Machine, Network, Sitting, minimum, needs};
use super::provider::{Kind, NewCard, NewMachine, Provider};
use super::{Work, cml, consent, given, images, keys, plain, room, seed, unattended, windows};
use crate::app::App;
use crate::engine::random::Random;
use crate::engine::variables::{self, Values, fill_with};
use crate::error::{Code, Error, Result};
use crate::install;
use crate::library::Content;
use crate::paths::{now, random_bytes, write_private, write_synced};

/// First position that the application gives to a machine in a network. Those before it are the last ones
/// that it gives, because an environment can keep them for itself.
const FIRST_ADDRESS: u128 = 10;
/// How long it goes on deleting, and how long it waits before looking again for what could appear.
const DELETE_LIMIT: (Duration, Duration) = (Duration::from_secs(60), Duration::from_secs(3));
/// Another computer can be ending what it was asked for before.
const REMOTE_DELETE_LIMIT: (Duration, Duration) =
    (Duration::from_secs(5 * 60), Duration::from_secs(10));
/// How many times in a row it does not answer before leaving it for later. One that has much to do can miss some.
const DELETE_MISSES: usize = 3;

/// Values of each group of variables.
pub type Groups = BTreeMap<String, Values>;

impl App {
    /// Makes the lab of a scenario and leaves it on, ready for any of its exercises.
    pub(super) fn create_lab(
        &self,
        content: &Content,
        exercise: &str,
        values: Option<Groups>,
        exam: Option<Sitting>,
        accepts_cost: bool,
        work: &Work,
    ) -> Result<Lab> {
        let declared = &content.resolved["exercises"][exercise];
        // An exam leaves its exercises and comes back to them, and a container would forget what was
        // running in it.
        let computers = self.environments.computers();
        let environments = match exam {
            Some(_) => &computers,
            None => &self.environments,
        };
        let preferred = &self.settings()?["environment"];
        let provider = environments.choose(&content.resolved, declared, preferred)?;
        let mut values = values;
        // Now and then the system of a new machine does not get to answer. The learner has not used it
        // yet, so everything is made again, once and with more time.
        let limits = provider.first_start().into_iter().chain([START_LIMIT]);
        for limit in limits {
            let mut lab = self.describe_lab(content, exercise, values, provider)?;
            lab.exam = exam.clone();
            self.check_budget(&lab)?;
            if self.is_paid(&lab) {
                consent::accept(&mut lab, provider, None, accepts_cost)?;
            }
            let needed = needs(&lab.content["lab"], &lab.content["images"], provider);
            provider.check_room(&needed)?;
            self.check_space(&lab)?;
            lab.save(&self.paths)?;
            let Err(error) = self.make_lab(content, &mut lab, provider, limit, work) else {
                return Ok(lab);
            };
            let is_last = error.code != Code::NoAnswer || limit == START_LIMIT;
            if !is_last {
                work.stage("again");
            }
            // If something is left, the record stays and it is deleted in the next start.
            let destroyed = self.destroy_lab(&lab, work);
            if let Err(left) = &destroyed {
                work.log(&left.to_string());
            }
            if is_last || destroyed.is_err() {
                return Err(error);
            }
            work.log(&format!("{error}; it is made again"));
            values = Some(lab.values);
        }
        unreachable!("the last time returns")
    }

    /// Decides everything about the lab before touching the environment.
    pub(super) fn describe_lab(
        &self,
        content: &Content,
        exercise: &str,
        values: Option<Groups>,
        provider: &dyn Provider,
    ) -> Result<Lab> {
        let resolved = &content.resolved;
        let exercise = &resolved["exercises"][exercise];
        let scenario_id = exercise["scenario"].as_str().unwrap_or_default();
        let scenario = &resolved["scenarios"][scenario_id];
        let declared = &resolved["labs"][scenario["lab"].as_str().unwrap_or_default()];
        let known = content_of(resolved, scenario_id);

        let version = install::folder(&self.paths, &content.key, &content.installed.current);
        let images = known["images"].as_object().cloned().unwrap_or_default();
        let levels = images
            .values()
            .filter_map(|image| image["cpu-level"].as_str());
        for level in levels.collect::<BTreeSet<_>>() {
            provider.check_level(level)?;
        }
        let kept = self.id_to_keep(&content.key, declared, &images, provider, &version)?;
        let kept = self.find_kept(kept.as_deref(), values.as_ref());
        let least = minimum(&self.paths, declared, &resolved["images"], Some(provider));
        let (of_images, of_installer) = match kept {
            Some(_) => (0, 0),
            None => {
                let here = [(declared, Some(provider))].into_iter();
                let missing = self.missing_images(resolved, here);
                (missing.disk_mib, missing.memory_mib)
            }
        };
        let free = provider.capacity(&self.paths.labs)?;
        // The disc of an installer can take minutes to reach a server.
        self.check_memory(provider, least.memory_mib.max(of_installer))?;
        let check = |code, needed, free| room::check_in(provider, code, needed, free);
        check(Code::NotEnoughProcessors, least.processors, free.processors)?;
        let promised = self.promised_disk(provider)?;
        let spare = free.disk_mib.saturating_sub(promised);
        check(Code::NotEnoughDisk, least.disk_mib + of_images, spare).map_err(|error| {
            // The learner sees more in their disk.
            let mut facts = error.facts.clone();
            if promised > 0 {
                facts["promised"] = json!(promised);
            }
            error.with(facts)
        })?;

        let mut values = values.unwrap_or_default();
        if let Some((_, kept)) = &kept {
            values.extend(kept.values.clone());
        }
        let id = lab::new_id();
        let mut lab = Lab {
            environment: provider.name().to_string(),
            certification: content.key.clone(),
            title: resolved["certification"]["title"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            version: content.installed.current.version.clone(),
            language: content.language.clone(),
            scenario: scenario_id.to_string(),
            values: complete_values(&resolved["variables"], &known, values)?,
            content: known,
            created: now(),
            id,
            ..Lab::default()
        };
        let prefix = lab.prefix();
        let name = |part: &str| format!("{prefix}{part}");
        lab.networks = list(&declared["networks"])
            .iter()
            .filter_map(|network| network["id"].as_str())
            .map(|id| Network {
                id: id.to_string(),
                name: name(id),
            })
            .collect();
        let mut machines = describe_machines(&lab, free.processors, provider.is_scarce(), name)?;
        if provider.kind() == Kind::Computer {
            for machine in machines.iter_mut().filter(|one| plain::is(&lab, one)) {
                let [user, password] = plain::credentials(&lab, machine);
                (machine.learner, machine.password) = (user, Some(password));
            }
        }
        lab.machines = machines;
        if let Some((id, kept)) = kept {
            for machine in &mut lab.machines {
                machine.take_after(kept.machine(&machine.id)?);
            }
            lab.kept = Some(id);
        }
        Ok(lab)
    }

    pub(super) fn make_lab(
        &self,
        content: &Content,
        lab: &mut Lab,
        provider: &dyn Provider,
        limit: Duration,
        work: &Work,
    ) -> Result<()> {
        self.wake_simulator(provider, work)?;
        let folder = lab.folder(&self.paths);
        let version = install::folder(&self.paths, &content.key, &content.installed.current);
        for name in ["scripts", "files"] {
            copy_folder(&version.join(name), &folder.join(name))?;
        }
        if lab
            .machines
            .iter()
            .any(|machine| machine.internet.is_some())
        {
            provider.check_internet()?;
        }
        let kept = match &lab.kept {
            Some(id) => Some((self.paths.images.join(id), Kept::read(&self.paths, id)?)),
            None => None,
        };
        let mut bases = BTreeMap::new();
        let images = lab.content["images"].as_object();
        for (id, image) in images.filter(|_| kept.is_none()).into_iter().flatten() {
            let source = images::source_for(image, provider);
            let source = source.ok_or(Code::NotSupported)?;
            // Two labs with the same image do not prepare it twice.
            let _turn = work.turn(&images::id(source, provider.name()))?;
            work.check()?;
            let base = images::ensure(&self.paths, provider, image, source, lab, work)?;
            bases.insert(id.clone(), vec![base]);
        }

        work.check()?;
        work.stage("create");
        let mut declared = lab.content["lab"]["networks"].clone();
        fill_with(&mut declared, &lab.lookup(&lab.values_for(None)));
        let ranges = list(&declared).iter();
        let ranges: Vec<_> = ranges
            .filter_map(|network| network["cidr"].as_str())
            .collect();
        if !ranges.is_empty() {
            provider.prepare_networks(&lab.prefix(), &ranges)?;
        }
        for (network, declared) in lab.networks.iter().zip(list(&declared)) {
            work.log(&network.name);
            let range = declared["cidr"].as_str().unwrap_or_default();
            provider.create_network(&network.name, range)?;
        }
        let is_computer = provider.kind() == Kind::Computer;
        let has_access = lab.machines.iter().any(|one| !is_device(lab, one));
        let keys = (is_computer && has_access).then(|| keys::create(&folder));
        let keys = keys.transpose()?;
        let enters =
            |machine: &Machine| windows::is(lab, machine) && windows::has_access(lab, machine);
        let server = match lab.machines.iter().any(enters) {
            true => Some(windows::server(&self.paths, work)?),
            false => None,
        };
        work.stage("create");
        for index in 0..lab.machines.len() {
            work.check()?;
            let machine = &lab.machines[index];
            let declared = seed::declared(lab, machine);
            let disc = folder.join(format!("{}.iso", machine.id));
            // A device would not read it, and what it has is not for the learner.
            let files = keys
                .as_ref()
                .filter(|_| !machine.is_empty && !is_device(lab, machine))
                .map(|keys| seed::files(lab, machine, keys, provider));
            if let Some(files) = &files {
                let more = windows::programs(lab, machine, server.as_deref());
                write_private(&disc, &seed::disc(lab, machine, files, &more))?;
            }
            let networks = |id: &str| lab.networks.iter().find(|network| network.id == id);
            let cards = machine.cards.iter().filter_map(|card| {
                Some(NewCard {
                    network: &networks(&card.network)?.name,
                    hardware: &card.hardware,
                    address: &card.address,
                })
            });
            let extra = list(&declared["extra-disks"]).iter();
            // The disk of its system goes first.
            let disks = match &kept {
                Some((folder, kept)) => kept.disks(folder, &machine.id),
                None => {
                    let image = declared["image"].as_str();
                    let base = image.and_then(|image| bases.get(image));
                    base.cloned().unwrap_or_default()
                }
            };
            work.log(&format!(
                "{} · {} MiB · {} CPU",
                machine.name, machine.memory_mib, machine.processors
            ));
            let key = provider.create_machine(&NewMachine {
                name: &machine.name,
                host: &machine.id,
                folder: &folder,
                base: disks.first().map(PathBuf::as_path),
                seed: files.as_ref().map(|_| &*disc),
                files: files.as_ref().map_or(&[], |files| files),
                memory_mib: machine.memory_mib,
                memory_limit_mib: room::limits_in(provider, declared)?.1,
                processors: machine.processors,
                disk_gib: declared["disk-gib"].as_u64().unwrap_or_default(),
                extra_disks_gib: extra.filter_map(|disk| disk["size-gib"].as_u64()).collect(),
                extra_bases: disks.get(1..).unwrap_or_default(),
                cards: cards.collect(),
                internet: machine.internet.as_deref(),
                nested: is_nested(lab, machine),
                firmware: firmware(lab, machine),
                is_windows: windows::is(lab, machine),
                by_network: machine.is_empty,
            })?;
            lab.machines[index].key = Some(key);
            lab.save(&self.paths)?;
        }
        self.write_access(lab)?;
        self.make_space(lab, work)?;

        work.stage("start");
        self.start_machines(lab, work)?;
        for machine in &mut lab.machines {
            machine.take_cards(provider.cards(&machine.name)?);
        }
        lab.save(&self.paths)?;
        let secrets = lab
            .systems()
            .map(|machine| (machine.id.clone(), seed::secret()));
        let mut secrets: BTreeMap<_, _> = secrets.collect();
        for index in 0..lab.machines.len() {
            let machine = &lab.machines[index];
            if is_unattended(lab, machine) {
                continue;
            }
            let guest = Guest::new(provider, lab, machine, &folder).during(work);
            let prepared = match kept.is_none() && guest.is_plain() {
                true => guest.set_up(work, limit),
                false => Ok(()),
            };
            if let Err(error) = prepared.and_then(|()| guest.wait_for(work, None, limit)) {
                let remembers = guest.first_start().is_some() && !guest.is_device();
                if error.code == Code::NoAnswer && remembers {
                    // Only to know what happened to it.
                    match guest.turn_again(work, limit / 2) {
                        Ok(()) => guest.log_last_start(work),
                        Err(error) => work.log(&error.to_string()),
                    }
                }
                return Err(error);
            }
            work.stage("configure");
            match (&kept, &keys) {
                (Some((_, kept)), Some(keys)) => {
                    let old = kept.machine(&machine.id)?;
                    let secret = &secrets[&machine.id];
                    guest.renew(old, (&kept.learner, &keys.learner), &keys.machine, secret)?;
                }
                _ => guest.settle()?,
            }
            if kept.is_none() && machine.internet.is_some() {
                guest.wait_internet()?;
            }
            if lab.may_use_console(&machine.id) {
                guest.show_start()?;
            }
            let expires = guest.expiry()?;
            if is_computer && !is_device(lab, machine) {
                provider.eject(&machine.name)?;
                work.discard(&folder.join(format!("{}.iso", machine.id)));
            }
            lab.machines[index].expires = expires;
        }
        if kept.is_some() {
            self.stop_machines(lab)?;
            for machine in lab.machines.iter_mut().filter(|own| !own.is_empty) {
                machine.secret = secrets.remove(&machine.id);
            }
            lab.save(&self.paths)?;
            self.wake_all(lab, work)?;
            for machine in lab.machines.iter().filter(|own| own.internet.is_some()) {
                let guest = Guest::new(provider, lab, machine, &folder);
                guest.during(work).wait_internet()?;
            }
        }
        work.stage("prepare");
        lab.holds = !list(&lab.content["lab"]["release"]).is_empty();
        lab.save(&self.paths)?;
        if lab.prepares_account() {
            self.set_ground(lab, work)?;
        }
        if kept.is_none() {
            let images = lab.content["images"].as_object();
            let images = images.cloned().unwrap_or_default();
            let declared = &lab.content["lab"];
            // Before the steps: the learner can change meanwhile what they are given.
            let id = self.id_to_keep(&content.key, declared, &images, provider, &version)?;
            self.run_steps(lab, &declared["prepare"], None, work)?;
            if let (Some(id), Some(keys)) = (id, &keys) {
                self.keep_lab(lab, &id, &keys.learner, work)?;
                work.stage("prepare");
            }
        }
        self.set_ground(lab, work)?;
        self.run_steps(lab, &lab.content["scenario"]["prepare"], None, work)?;
        lab.complete = true;
        lab.save(&self.paths)
    }

    /// Writes the settings with which the learner enters.
    pub(super) fn write_access(&self, lab: &Lab) -> Result<()> {
        let provider = self.provider_of(lab)?;
        if provider.kind() == Kind::Container {
            return Ok(());
        }
        let folder = lab.folder(&self.paths);
        let access = seed::access(lab, &folder, |machine| {
            let key = machine.key.as_deref().unwrap_or_default();
            provider.proxy(key, super::ACCESS_PORT)
        });
        Ok(write_synced(&folder.join("ssh"), access.as_bytes())?)
    }

    /// There is no way to keep how an account is, so the machines that go with one only go back to their
    /// beginning. This is that point.
    fn set_ground(&self, lab: &mut Lab, work: &Work) -> Result<()> {
        if lab.ground.is_none() && lab.cloud().is_some() && !lab.machines.is_empty() {
            lab.ground = Some(self.add_lab_point(lab, None, work)?);
            work.stage("prepare");
        }
        Ok(())
    }

    /// What every exercise of a lab finds, when its account has been emptied.
    pub(super) fn prepare_ground(&self, lab: &Lab, work: &Work) -> Result<()> {
        if lab.ground.is_none() || lab.prepares_account() {
            self.run_steps(lab, &lab.content["lab"]["prepare"], None, work)?;
        }
        self.run_steps(lab, &lab.content["scenario"]["prepare"], None, work)
    }

    /// Runs some steps of the certification in their machines, or in the account.
    pub(super) fn run_steps(
        &self,
        lab: &Lab,
        steps: &Value,
        exercise: Option<&str>,
        work: &Work,
    ) -> Result<()> {
        let folder = lab.folder(&self.paths);
        let values = lab.values_for(exercise);
        let given = match list(steps) {
            [] => return Ok(()),
            _ => self.given(lab, work)?,
        };
        for step in list(steps) {
            work.check()?;
            if step["resource"].is_string() {
                self.make_resource(lab, step, &values, work)?;
                continue;
            }
            let machine = lab.machine(&step["machine"])?;
            let guest = Guest::new(self.provider_of(lab)?, lab, machine, &folder).during(work);
            let step = self.filled_step(lab, step, &values)?;
            guest.step(&step, &values, &given)?;
            if step["restart"] == true {
                let boot = guest.launch_restart()?;
                guest.wait(work, Some(&boot))?;
            }
        }
        Ok(())
    }

    /// Deletes everything that the record of a lab says, and at the end the record.
    pub(super) fn destroy_lab(&self, lab: &Lab, work: &Work) -> Result<()> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        self.wake_simulator(provider, work)?;
        self.release(lab, work);
        let start = Instant::now();
        let (limit, pause) = match self.is_elsewhere(lab) {
            true => REMOTE_DELETE_LIMIT,
            false => DELETE_LIMIT,
        };
        let prefix = lab.prefix();
        let remove = || -> Result<()> {
            // Nobody can make anything else in the account from here on.
            let sealed = self.seal_space(lab);
            let mut names: Vec<_> = lab.machines.iter().map(|one| one.name.clone()).collect();
            // Only if it was being installed when it was interrupted.
            if !lab.complete {
                names.push(unattended::name(lab));
            }
            let mut machines = names
                .iter()
                .map(|name| provider.remove_machine(name, &folder));
            let machines = machines.try_for_each(|removed| removed);
            // The account can take minutes, and the machines of a cloud cost money until they are deleted.
            // Each part is deleted although the other one cannot be.
            let space = sealed.and_then(|()| self.remove_space(lab));
            let rest = || {
                for network in &lab.networks {
                    provider.remove_network(&network.name)?;
                }
                provider.remove_rest(&prefix)?;
                let left = provider.list(&prefix)?;
                let machines = left.machines.into_iter().map(|machine| machine.name);
                let left: Vec<_> = machines.chain(left.networks).collect();
                match left.is_empty() {
                    true => Ok(()),
                    false => Err(Error::new(Code::Hypervisor, left.join(", "))),
                }
            };
            match machines.and_then(|()| rest()) {
                // What could delete them is not in this computer, so only the files are left.
                Err(_) if provider.is_absent(&folder) => space,
                Err(error) => Err(error),
                Ok(()) => space,
            }
        };
        // What an interrupted creation was asking for can appear after it ended.
        let mut turns = if lab.complete { 1 } else { 2 };
        let mut misses = 0;
        // If this is also interrupted, the next start ends it. There may be no room for it until something
        // is deleted.
        let mut halfway = lab.clone();
        halfway.complete = false;
        halfway.holds = false;
        if let Err(error) = halfway.save(&self.paths) {
            work.log(&error.to_string());
        }
        // Said when it is certain, even if the application is closed by force now.
        work.stage("delete");
        loop {
            let result = remove();
            misses = match &result {
                Err(error) if error.code == Code::Unreachable => misses + 1,
                _ => 0,
            };
            let is_away =
                misses >= DELETE_MISSES || misses > 0 && self.closing.load(Ordering::Relaxed);
            let result = result.and_then(|()| {
                turns -= 1;
                match turns {
                    0 => {
                        self.close_pages(&lab.id);
                        self.leave_simulator(lab)?;
                        lab.remove_files(&self.paths)
                    }
                    _ => Ok(()),
                }
            });
            match result {
                Ok(()) if turns == 0 => return Ok(()),
                Ok(()) => thread::sleep(pause),
                // Without a way to it, waiting here is of no use: it is tried again later.
                // Nor without what only the learner knows, or whoever has the server can take away.
                Err(error)
                    if is_away
                        || start.elapsed() > limit
                        || matches!(
                            error.code,
                            Code::UnclearResources | Code::DamagedSpace | Code::ProxmoxLock
                        ) =>
                {
                    return Err(error);
                }
                // The environment can be using something still.
                Err(_) => {
                    turns = turns.max(1);
                    thread::sleep(Duration::from_secs(1));
                }
            }
        }
    }

    /// Forgets the simulator that there was in a lab, if it is still the one that is used.
    fn leave_simulator(&self, lab: &Lab) -> Result<()> {
        let settings = self.connections.settings(cml::NAME);
        let is_used = settings.is_some_and(|settings| settings["lab"] == lab.id);
        match lab.is_simulator() && is_used {
            true => self.connections.remove(cml::NAME),
            false => Ok(()),
        }
    }
}

/// What a lab keeps of its certification: its scenario, with all that is done in it.
pub(super) fn content_of(resolved: &Value, id: &str) -> Value {
    let scenario = &resolved["scenarios"][id];
    let declared = &resolved["labs"][scenario["lab"].as_str().unwrap_or_default()];
    let exercises = resolved["exercises"].as_object().into_iter().flatten();
    let exercises = exercises.filter(|(_, exercise)| exercise["scenario"] == id);
    let images = list(&declared["machines"]).iter();
    let images = images.filter_map(|machine| machine["image"].as_str());
    json!({
        "scenario": scenario,
        "lab": declared,
        "images": images.map(|id| (id, &resolved["images"][id])).collect::<BTreeMap<_, _>>(),
        "exercises": exercises.collect::<BTreeMap<_, _>>(),
        "learner-data": given::asked(resolved, declared).collect::<Vec<_>>(),
    })
}

/// The values of every variable that a lab uses. Those given stay.
pub(super) fn complete_values(
    declared: &Value,
    content: &Value,
    mut values: Groups,
) -> Result<Groups> {
    let mut random = Random::new(i64::from_le_bytes(random_bytes()));
    let exercises = content["exercises"].as_object().into_iter().flatten();
    let users = exercises.map(|(_, exercise)| exercise);
    let users = users.chain([&content["lab"], &content["scenario"]]);
    let groups: BTreeSet<_> = users.flat_map(|item| strings(&item["variables"])).collect();
    for group in groups {
        if let Entry::Vacant(place) = values.entry(group.to_string()) {
            let generated = variables::generate(&[&declared[place.key()]], &mut random)?;
            place.insert(generated);
        }
    }
    Ok(values)
}

/// The address that a certification gives to a machine. The standard already asks for one of its network,
/// but those installed before could have any text, and it goes in orders that run in this computer.
fn address_in(network: network::Network, address: &str) -> Result<IpAddr> {
    let own = address.parse().ok().filter(|_| network.admits(address));
    own.ok_or_else(|| Error::new(Code::InvalidCertification, address))
}

/// An address of a network that nobody has.
fn free_address(network: network::Network, taken: &BTreeSet<IpAddr>) -> Option<IpAddr> {
    let last = network.last_host();
    let first = FIRST_ADDRESS.min(last).max(1);
    let positions = (first..=last).chain((1..first).rev());
    let mut addresses = positions.map(|position| network.address(position));
    addresses.find(|address| !taken.contains(address))
}

fn describe_machines(
    lab: &Lab,
    processors: u64,
    is_scarce: bool,
    name: impl Fn(&str) -> String,
) -> Result<Vec<Machine>> {
    let mut declared = lab.content["lab"].clone();
    fill_with(&mut declared, &lab.lookup(&lab.values_for(None)));
    let number = |value: &Value| value.as_u64().unwrap_or(0);
    let machines = list(&declared["machines"]);
    let fixed = |machine: &Value| {
        list(&machine["interfaces"])
            .iter()
            .filter_map(|card| card["address"].as_str()?.parse().ok())
            .collect::<Vec<_>>()
    };
    let mut taken: BTreeSet<IpAddr> = machines.iter().flat_map(fixed).collect();
    let is_connected = |machine: &Value| {
        list(&machine["interfaces"]).iter().any(|card| {
            let mut networks = list(&declared["networks"]).iter();
            networks.any(|network| network["id"] == card["network"] && network["internet"] == true)
        })
    };
    // The same in all of them, so that they recognize each other before there is a domain.
    let password = windows::password(&mut Random::new(i64::from_le_bytes(random_bytes())));
    let mut described = Vec::new();
    for machine in machines {
        let mut cards = Vec::new();
        for card in list(&machine["interfaces"]) {
            let wrong = || Error::new(Code::InvalidCertification, &card["network"]);
            let networks = list(&declared["networks"]);
            let network = networks
                .iter()
                .find(|network| network["id"] == card["network"])
                .ok_or_else(wrong)?;
            let mut own = Card {
                network: card["network"].as_str().unwrap_or_default().to_string(),
                hardware: hardware(),
                address: String::new(),
            };
            if network["kind"] == "link" {
                cards.push(own);
                continue;
            }
            let range = network["cidr"].as_str().ok_or_else(wrong)?;
            let network = network::Network::parse(range).ok_or_else(wrong)?;
            let address = match card["address"].as_str() {
                Some(address) => address_in(network, address)?,
                None => free_address(network, &taken).ok_or_else(wrong)?,
            };
            taken.insert(address);
            let size = range.split('/').next_back().unwrap_or_default();
            own.address = format!("{address}/{size}");
            cards.push(own);
        }
        let id = machine["id"].as_str().unwrap_or_default();
        let is_empty = machine["empty"] == true;
        described.push(Machine {
            id: id.to_string(),
            name: name(id),
            key: None,
            secret: Some(seed::secret()),
            learner: machine["learner-user"]
                .as_str()
                .unwrap_or("student")
                .to_string(),
            password: windows::is_system(
                &lab.content["images"][machine["image"].as_str().unwrap_or_default()],
            )
            .then(|| password.clone()),
            expires: None,
            // It receives more when it starts, if there is more.
            memory_mib: room::even(number(&machine["memory-mib"]["minimum"])),
            // What is not needed would be paid for, or would be missing in another lab.
            processors: match is_scarce {
                true => number(&machine["cpus"]["minimum"]),
                false => number(&machine["cpus"]["ideal"]).min(processors),
            },
            // An empty one has only the networks from which it has to be installed.
            internet: (!is_empty && is_connected(machine)).then(hardware),
            is_empty,
            cards,
            entrance: None,
        });
    }
    Ok(described)
}

/// Address of a new card. The start says that nobody assigned it to a manufacturer.
fn hardware() -> String {
    format!("02{}", hexadecimal(&random_bytes::<5>())).to_uppercase()
}

pub(super) fn copy_folder(from: &std::path::Path, to: &std::path::Path) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The addresses of some machines in one network. Those without a text receive one.
    fn addresses(range: &str, declared: &[&str]) -> Result<Vec<String>> {
        let machines = declared.iter().enumerate().map(|(index, address)| {
            let mut card = json!({ "network": "net" });
            if !address.is_empty() {
                card["address"] = json!(address);
            }
            json!({ "id": format!("m{index}"), "interfaces": [card] })
        });
        let networks = json!([{ "id": "net", "cidr": range }]);
        let lab = Lab {
            content: json!({
                "lab": { "networks": networks, "machines": machines.collect::<Vec<_>>() },
            }),
            ..Lab::default()
        };
        let described = describe_machines(&lab, 1, false, str::to_string)?;
        let address = |machine: Machine| machine.cards[0].address.clone();
        Ok(described.into_iter().map(address).collect())
    }

    #[test]
    fn every_address_of_a_small_network_can_be_given() {
        let given = addresses("10.0.0.8/29", &["", "10.0.0.13", "", "", "", ""]).unwrap();
        let hosts: BTreeSet<_> = given.iter().map(|one| lab::host(one)).collect();
        assert_eq!(hosts.len(), 6, "{given:?}");
        let network = network::Network::parse("10.0.0.8/29").unwrap();
        assert!(hosts.iter().all(|host| network.admits(host)), "{given:?}");

        let pair = addresses("10.0.0.0/30", &["", ""]).unwrap();
        assert_eq!(pair, ["10.0.0.2/30", "10.0.0.1/30"]);
        let given = addresses("10.0.0.0/24", &["", ""]).unwrap();
        assert_eq!(given, ["10.0.0.10/24", "10.0.0.11/24"]);

        for (range, count) in [("10.0.0.0/30", 3), ("10.0.0.0/31", 1)] {
            let error = addresses(range, &vec![""; count]).unwrap_err();
            assert_eq!(error.code, Code::InvalidCertification, "{range}");
        }
    }

    #[test]
    fn an_address_is_the_same_however_it_is_written() {
        let given = addresses("fd00:44::/64", &["fd00:0044:0::000a", ""]).unwrap();
        assert_eq!(given, ["fd00:44::a/64", "fd00:44::b/64"]);
    }

    #[test]
    fn an_address_can_only_be_one_of_its_network() {
        let network = network::Network::parse("10.0.0.0/24").unwrap();
        let own = address_in(network, "10.0.0.5").unwrap();
        assert_eq!(own.to_string(), "10.0.0.5");
        for address in [
            "10.0.0.5; true",
            "10.0.0.5/24",
            "203.0.113.5",
            "10.0.0.0",
            "",
        ] {
            let error = address_in(network, address).unwrap_err();
            assert_eq!(error.code, Code::InvalidCertification);
        }
    }
}
