//! What the application asks of any provider, done in this cloud.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use standard::certification::list;

use super::free::Amount;
use super::network::RULES;
use super::own::size_of;
use super::{
    CARDS, COPY, ENDING, FIRST_COPY, FIRST_DISK_LINK, GROUP, KINDS, MACHINE, NAME, NETWORK, Oracle,
    PART, PAUSE, RECORD, RESTART, SHAPE, SILENCE, SPEED, access, free, hold, id, is_off, later,
    name_of, named, state, text, with,
};
use crate::error::{Code, Error, Result};
use crate::labs::cloud::{self, insist, until};
use crate::labs::lab::{Card, host};
use crate::labs::provider::{
    Capacity, Channel, Found, Inventory, Needs, NewMachine, Outside, Power, Provider, Stream,
};
use crate::labs::ranges::Rules;
use crate::oci::{CORE, is_missing, is_occupied, nothing};
use crate::paths::write_synced;

impl Provider for Oracle {
    fn name(&self) -> &'static str {
        NAME
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn architecture(&self) -> &'static str {
        "arm64"
    }

    fn is_set_up(&self) -> bool {
        self.connections.settings(NAME).is_some()
    }

    fn keeps_memory(&self) -> bool {
        false
    }

    fn admits(&self, machines: &[Needs]) -> bool {
        free::admits(machines)
    }

    fn check_room(&self, machines: &[Needs]) -> Result<()> {
        let _turn = hold(&self.room);
        self.claim(
            &*self.cloud()?,
            free::with_spare(machines),
            Amount::default(),
        )
    }

    fn is_scarce(&self) -> bool {
        true
    }

    fn has_few_points(&self) -> bool {
        true
    }

    fn check(&self) -> Result<()> {
        access::check(&*self.cloud()?)
    }

    fn can_nest(&self) -> bool {
        // Those with processors of Arm do not.
        false
    }

    fn capacity(&self, _: &Path) -> Result<Capacity> {
        // Each machine has its own computer, and what is free is looked at apart.
        Ok(Capacity {
            memory_mib: 1024 * 1024,
            processors: free::ALL.processors,
            disk_mib: 1024 * 1024 * 1024,
        })
    }

    /// The image is already there. The reference is its name without its date, and each region has its
    /// own.
    fn pull(
        &self,
        reference: &str,
        target: &Path,
        say: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<PathBuf> {
        let cloud = self.cloud()?;
        let found = cloud.image(reference)?;
        say(text(&found, "displayName"))?;
        let target = target.with_extension(RECORD);
        let least = found["sizeInMBs"].as_u64().unwrap_or(0).div_ceil(1024);
        let kept = json!({ "region": cloud.oci.region, "image": id(&found)?, "least": least });
        write_synced(&target, kept.to_string().as_bytes())?;
        Ok(target)
    }

    fn has(&self, base: &Path) -> Result<bool> {
        let kept: Value = serde_json::from_slice(&fs::read(base)?)?;
        let cloud = self.cloud()?;
        if kept["region"] != cloud.oci.region.as_str() {
            return Ok(false);
        }
        let found = cloud.look("/images", text(&kept, "image"))?;
        Ok(found.is_some_and(|image| state(&image) == "AVAILABLE"))
    }

    fn check_internet(&self) -> Result<()> {
        Ok(())
    }

    fn network_rules(&self) -> Option<&Rules> {
        Some(&RULES)
    }

    fn prepare_networks(&self, prefix: &str, ranges: &[&str]) -> Result<()> {
        self.cloud()?.space(prefix, ranges).map(drop)
    }

    fn create_network(&self, name: &str, range: &str) -> Result<()> {
        let cloud = self.cloud()?;
        let space = cloud.space(name, &[range])?;
        let path = format!("{NETWORK}/{}", space.network);
        cloud.post(
            &format!("{path}/actions/addCidr"),
            &json!({ "cidrBlock": range }),
        )?;
        until(|| {
            let found = cloud.oci.get(CORE, &path, &[])?;
            let is_there = list(&found["cidrBlocks"]).iter().any(|own| own == range);
            Ok(match is_there && state(&found) == "AVAILABLE" {
                true => Ok(()),
                false => Err(range.to_string()),
            })
        })?;
        let vcn = json!({ "vcnId": space.network });
        // The machines of a network only talk with each other.
        let group = id(&cloud.make(GROUP, &with(named(&cloud, name), vcn.clone()))?)?;
        let rule = |direction: &str, side: &str| {
            json!({
                "direction": direction,
                "protocol": "all",
                side: group,
                format!("{side}Type"): "NETWORK_SECURITY_GROUP",
            })
        };
        let rules = json!([rule("INGRESS", "source"), rule("EGRESS", "destination")]);
        cloud.add_rules(&group, rules)?;
        let body = json!({ "cidrBlock": range, "prohibitPublicIpOnVnic": true });
        let body = with(named(&cloud, name), body);
        cloud.make(PART, &with(body, vcn)).map(drop)
    }

    fn create_machine(&self, new: &NewMachine) -> Result<String> {
        let cloud = self.cloud()?;
        let space = cloud.space(new.name, &[])?;
        let base: Value = serde_json::from_slice(&fs::read(new.base.ok_or(Code::NotSupported)?)?)?;
        let needs = Needs {
            image: text(&base, "image"),
            memory_mib: new.memory_mib,
            processors: new.processors,
            cards: new.cards.len() as u64,
            disk_gib: new.disk_gib.max(base["least"].as_u64().unwrap_or(0)),
            extra_disks_gib: new.extra_disks_gib.clone(),
        };
        let (processors, memory_gib) = free::size(needs.processors, needs.memory_mib);
        let mut groups = vec![space.entrance];
        if new.internet.is_some() {
            groups.push(space.outside);
        }
        let body = json!({
            "shape": SHAPE,
            "shapeConfig": { "ocpus": processors, "memoryInGBs": memory_gib },
            "sourceDetails": {
                "sourceType": "image",
                "imageId": needs.image,
                "bootVolumeSizeInGBs": free::disk(needs.disk_gib),
                "bootVolumeVpusPerGB": SPEED,
            },
            "createVnicDetails": {
                "subnetId": space.part,
                "nsgIds": groups,
                "assignPublicIp": true,
                "displayName": new.name,
            },
            "metadata": { "user_data": cloud::first(new, CARDS)? },
            "instanceOptions": { "areLegacyImdsEndpointsDisabled": true },
            // Nothing of the cloud works inside the machine.
            "agentConfig": {
                "isMonitoringDisabled": true,
                "isManagementDisabled": true,
                "areAllPluginsDisabled": true,
            },
        });
        let _turn = hold(&self.room);
        let asked = free::of(std::slice::from_ref(&needs));
        self.claim(&cloud, asked, Amount::default())?;
        let machine = cloud.launch(&with(named(&cloud, new.name), body))?;
        for (index, size) in needs.extra_disks_gib.iter().enumerate() {
            cloud.make_disk(&machine, index + 1, free::disk(*size), None)?;
        }
        cloud.join_disks(std::slice::from_ref(&machine))?;
        // The machine waits for all of them, and then it starts again with everything in its place.
        for card in &new.cards {
            let address = host(card.address).to_string();
            cloud.add_card(text(&machine, "id"), card.network, &address)?;
        }
        Ok(new.name.to_string())
    }

    fn cards(&self, machine: &str) -> Result<Vec<Card>> {
        let cloud = self.cloud()?;
        let cards = cloud.cards(&cloud.find(machine)?)?;
        let given = |card| Card::given(text(card, "macAddress"), text(card, "privateIp"));
        Ok(cards.iter().map(given).collect())
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let cloud = self.cloud()?;
        let machines = cloud.all(MACHINE, prefix)?;
        let machines = machines.iter().map(|machine| {
            let memory_gib = machine["shapeConfig"]["memoryInGBs"].as_f64();
            Found {
                id: name_of(machine).to_string(),
                name: name_of(machine).to_string(),
                power: self.power(machine),
                memory_mib: memory_gib.unwrap_or(0.0) as u64 * 1024,
                points: Vec::new(),
            }
        });
        // Everything else that a lab has is inside its network, or belongs to its machines.
        let networks = cloud.all(NETWORK, prefix)?;
        Ok(Inventory {
            machines: machines.collect(),
            networks: networks
                .iter()
                .map(|one| name_of(one).to_string())
                .collect(),
            ..Inventory::default()
        })
    }

    fn start(&self, machines: &[&str], _: bool) -> Result<()> {
        let cloud = self.cloud()?;
        cloud.wait_all(machines, &["STOPPED", "RUNNING"])?;
        if let Some(first) = machines.first() {
            self.admit_again(first)?;
        }
        let turn = hold(&self.room);
        let found: Result<Vec<_>> = machines.iter().map(|name| cloud.find(name)).collect();
        let off: Vec<_> = found?.into_iter().filter(is_off).collect();
        if !off.is_empty() {
            let asked = off.iter().map(size_of);
            let asked = asked.fold(Amount::default(), Amount::plus);
            // Someone else can have taken their place, or can be paying for it.
            self.claim(&cloud, asked, asked)?;
            for machine in &off {
                // Until it is known again, the machine is not on.
                self.way.forget_address(name_of(machine))?;
                cloud.order(text(machine, "id"), "START")?;
            }
        }
        cloud.wait_all(machines, &["RUNNING"])?;
        drop(turn);
        let found: Result<Vec<_>> = machines.iter().map(|name| cloud.find(name)).collect();
        let found = found?;
        cloud.join_disks(&found)?;
        for machine in &found {
            self.way
                .write_address(name_of(machine), &cloud.address(machine)?)?;
        }
        Ok(())
    }

    fn cut_internet(&self, _: &[&str]) -> Result<()> {
        // Only the mock exams do it, and they are never here.
        Err(Error::new(Code::NotSupported, NAME))
    }

    fn save(&self, machines: &[&str]) -> Result<()> {
        self.stop_all(&*self.cloud()?, machines)
    }

    /// If its own system did it, the cloud would go on counting it as if it was on.
    fn stop(&self, machine: &str) -> Result<bool> {
        let cloud = self.cloud()?;
        let found = cloud.find(machine)?;
        if state(&found) == "RUNNING" {
            cloud.order(text(&found, "id"), "SOFTSTOP")?;
        }
        Ok(true)
    }

    fn is_lost(&self, machine: &str) -> Result<bool> {
        let found = self.cloud()?.all(MACHINE, machine)?;
        let found = found.iter().find(|found| name_of(found) == machine);
        if !found.is_some_and(|found| self.power(found) == Power::On) {
            return Ok(false);
        }
        let start = Instant::now();
        while !self.answers(machine) {
            if start.elapsed() > RESTART {
                return Ok(true);
            }
            thread::sleep(PAUSE);
        }
        Ok(false)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        let cloud = self.cloud()?;
        let own = id(&cloud.find(machine)?)?;
        let order = |action| {
            let path = format!("{MACHINE}/{own}");
            cloud
                .oci
                .post(&path, &[("action", action)], &nothing())
                .map(drop)
        };
        // It can already be stopping.
        later(order("STOP"))?;
        cloud.wait(MACHINE, &own, &["STOPPED"])
    }

    fn eject(&self, _: &str) -> Result<()> {
        // This cloud does not forget what the machine read in its first start. The machine itself stops
        // being able to ask for it.
        Ok(())
    }

    fn resize(&self, _: &str, _: u64) -> Result<()> {
        // It has what it needs, and what is left over is for the others.
        Ok(())
    }

    /// The disks of a machine are copied one after another, in the same moment for each one.
    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let cloud = self.cloud()?;
        let mut disks = Vec::new();
        for name in machines {
            let machine = cloud.find(name)?;
            for link in cloud.links(FIRST_DISK_LINK, &machine)? {
                disks.push((*name, 0, text(&link, "bootVolumeId").to_string()));
            }
            // It may not have been on since they were made, so they can be loose.
            for (place, disk) in cloud.other_disks(name)? {
                disks.push((*name, place, id(&disk)?));
            }
        }
        let _turn = hold(&self.room);
        let copies = Amount {
            copies: disks.len() as u64,
            ..Amount::default()
        };
        self.claim(&cloud, copies, Amount::default())?;
        let mut made = Vec::new();
        for (name, place, disk) in &disks {
            let (kind, field) = match place {
                0 => (FIRST_COPY, "bootVolumeId"),
                _ => (COPY, "volumeId"),
            };
            let mut body = with(
                named(&cloud, name),
                json!({ field: disk, "type": "INCREMENTAL" }),
            );
            if let Value::Object(body) = &mut body {
                body.remove("compartmentId");
            }
            body["freeformTags"]["point"] = json!(point);
            body["freeformTags"]["disk"] = json!(place.to_string());
            made.push((kind, id(&cloud.post_counted(kind, &body)?)?));
        }
        // Whatever is written from here on is not in them.
        for (kind, copy) in made {
            cloud.wait(kind, &copy, &["CREATING", "AVAILABLE"])?;
        }
        Ok(())
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let cloud = self.cloud()?;
        self.stop_all(&cloud, machines)?;
        let _turn = hold(&self.room);
        // Nothing is deleted until everything that is needed can be used.
        let found = machines.iter().map(|name| {
            let machine = cloud.find(name)?;
            let copies = cloud.ready_copies(&machine, point)?;
            Ok((machine, copies))
        });
        let found = found.collect::<Result<Vec<_>>>()?;
        // The new first disks are made before deleting the old ones, in the room of the others. If it is
        // left halfway, it can be done again.
        for (machine, copies) in &found {
            for (place, ..) in copies {
                cloud.remove_disks(machine, *place, *place == 0)?;
            }
        }
        for (machine, copies) in &found {
            let (_, _, copy) = &copies[0];
            let asked = Amount {
                disk_gib: free::disk(copy["sizeInGBs"].as_u64().unwrap_or(0)),
                ..Amount::default()
            };
            self.claim(&cloud, asked, Amount::default())?;
            cloud.replace_first_disk(machine, copy)?;
        }
        for (machine, copies) in &found {
            for (place, _, copy) in &copies[1..] {
                // The machine receives it when it is turned on.
                cloud.make_disk(machine, *place, 0, Some(text(copy, "id")))?;
            }
        }
        Ok(())
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        let cloud = self.cloud()?;
        for (_, kind, copy) in cloud.copies(machine, point)? {
            cloud.remove(kind, text(&copy, "id"))?;
        }
        Ok(())
    }

    fn remove_machine(&self, machine: &str, _: &Path) -> Result<()> {
        let cloud = self.cloud()?;
        for found in cloud.all(MACHINE, machine)? {
            if name_of(&found) == machine && !ENDING.contains(&state(&found)) {
                let path = format!("{MACHINE}/{}", text(&found, "id"));
                let delete = || cloud.oci.delete(&path, &[("preserveBootVolume", "false")]);
                match insist(delete, is_occupied) {
                    Err(error) if !is_missing(&error) => return Err(error),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn remove_network(&self, _: &str) -> Result<()> {
        // It is deleted with the rest, once there are no machines.
        Ok(())
    }

    fn remove_rest(&self, prefix: &str) -> Result<()> {
        let cloud = self.cloud()?;
        until(|| {
            let left = cloud.all(MACHINE, prefix)?;
            Ok(match left.first() {
                None => Ok(()),
                Some(machine) => Err(format!("{}: {}", name_of(machine), state(machine))),
            })
        })?;
        for network in cloud.all(NETWORK, prefix)? {
            // Otherwise the door could not be deleted.
            if !ENDING.contains(&state(&network)) {
                later(cloud.route(&network, &json!([])))?;
            }
        }
        until(|| {
            let mut left = Ok(());
            for kind in KINDS {
                for one in cloud.all(kind, prefix)? {
                    if !ENDING.contains(&state(&one)) {
                        later(
                            cloud
                                .oci
                                .delete(&format!("{kind}/{}", text(&one, "id")), &[]),
                        )?;
                    }
                    left = Err(format!("{kind}: {}: {}", name_of(&one), state(&one)));
                }
            }
            Ok(left)
        })
    }

    fn names(&self, prefix: &str) -> Result<Vec<String>> {
        let cloud = self.cloud()?;
        let mut names = BTreeSet::new();
        for kind in KINDS.into_iter().chain([MACHINE]) {
            let found = cloud.all(kind, prefix)?;
            names.extend(found.iter().map(|one| name_of(one).to_string()));
        }
        Ok(names.into_iter().collect())
    }

    /// A machine that has turned itself off goes on taking what is free until the cloud is told.
    fn rest(&self, prefix: &str) -> Result<()> {
        let cloud = self.cloud()?;
        for machine in cloud.all(MACHINE, prefix)? {
            let name = name_of(&machine);
            let is_silent = self.power(&machine) == Power::On && !self.answers(name);
            let mut silent = hold(&self.silent);
            if !is_silent {
                silent.remove(name);
                continue;
            }
            let since = *silent.entry(name.to_string()).or_insert_with(Instant::now);
            if since.elapsed() > SILENCE {
                silent.remove(name);
                drop(silent);
                cloud.order(text(&machine, "id"), "STOP")?;
            }
        }
        Ok(())
    }

    fn connect(&self, name: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>> {
        self.way
            .connect(name, port, wait, || self.admit_again(name))
    }

    fn proxy(&self, machine: &str, port: u32) -> String {
        self.way.command(machine, port)
    }

    fn channel(&self) -> Channel {
        Channel::Entrance
    }

    fn lease(&self) -> Option<Duration> {
        Some(cloud::LEASE)
    }

    fn outside(&self, _: &str) -> Option<Outside> {
        Some(cloud::OUTSIDE)
    }
}
