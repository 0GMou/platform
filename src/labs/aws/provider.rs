//! What the application asks of any provider, done in this cloud.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use standard::certification::list;

use super::disks::places;
use super::network::{RULES, close, make_group, make_part};
use super::requests::{id, nameless, numbered_tags, pairs, seen, tags};
use super::sizes::Size;
use super::space;
use super::{Amazon, CARDS, GROUP, KINDS, Kind, NAME, NETWORK, PART, RECORD, SPACE, sizes};
use crate::aws::{gone, is_missing};
use crate::error::{Code, Error, Result};
use crate::labs::cloud::{self, insist_for, prefix};
use crate::labs::lab::{Card, host};
use crate::labs::provider::{
    Account, Capacity, Channel, Cost, Found, Inventory, Needs, NewMachine, Outside, Provider,
    Stream,
};
use crate::labs::ranges::{Range, Rules};
use crate::paths::{key, write_synced};

impl Provider for Amazon {
    fn name(&self) -> &'static str {
        NAME
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn is_set_up(&self) -> bool {
        self.connections.settings(NAME).is_some()
    }

    fn keeps_memory(&self) -> bool {
        false
    }

    fn is_paid(&self) -> bool {
        true
    }

    fn account(&self) -> Option<&dyn Account> {
        Some(self)
    }

    fn cost(&self, machines: &[Needs]) -> Result<Option<Cost>> {
        let cloud = self.cloud()?;
        let least = |image: &str| Ok(Self::image(&cloud, image)?.1);
        self.prices.of(&cloud, machines, least).map(Some)
    }

    fn balance(&self) -> Result<Option<Value>> {
        self.left().map(Some)
    }

    fn check(&self) -> Result<()> {
        self.cloud()?.identity().map(drop)
    }

    fn admits(&self, machines: &[Needs]) -> bool {
        sizes::admits(machines)
    }

    fn can_nest(&self) -> bool {
        // Those of the family that is used never do, and those that can cost several times more.
        false
    }

    fn capacity(&self, _: &Path) -> Result<Capacity> {
        // Each machine has its own computer, and only the money ends.
        Ok(Capacity {
            memory_mib: 1024 * 1024,
            processors: sizes::ALL
                .iter()
                .map(|size| size.processors)
                .max()
                .unwrap_or(1),
            disk_mib: 1024 * 1024 * 1024,
        })
    }

    /// The image is already there. The reference has its owner and its name, which are the same in all
    /// the regions.
    fn pull(
        &self,
        reference: &str,
        target: &Path,
        say: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<PathBuf> {
        let cloud = self.cloud()?;
        let (found, least) = Self::image(&cloud, reference)?;
        let image = id(&found["imageId"])?;
        say(&image)?;
        let target = target.with_extension(RECORD);
        let kept = json!({
            "region": cloud.region,
            "image": image,
            "place": found["rootDeviceName"],
            "least": least,
        });
        write_synced(&target, kept.to_string().as_bytes())?;
        Ok(target)
    }

    fn has(&self, base: &Path) -> Result<bool> {
        let kept: Value = serde_json::from_slice(&fs::read(base)?)?;
        let cloud = self.cloud()?;
        let image = kept["image"].as_str().unwrap_or_default();
        if kept["region"] != cloud.region.as_str() {
            return Ok(false);
        }
        match cloud.machines("DescribeImages", &[("ImageId.1", image)]) {
            Err(error) if is_missing(&error) => Ok(false),
            found => Ok(!list(&found?["imagesSet"]).is_empty()),
        }
    }

    fn check_internet(&self) -> Result<()> {
        Ok(())
    }

    fn network_rules(&self) -> Option<&Rules> {
        Some(&RULES)
    }

    fn prepare_networks(&self, prefix: &str, ranges: &[&str]) -> Result<()> {
        self.space(&*self.cloud()?, prefix, ranges).map(drop)
    }

    fn create_network(&self, name: &str, range: &str) -> Result<()> {
        let cloud = self.cloud()?;
        let space = self.space(&cloud, name, &[range])?;
        Self::add_range(&cloud, &space.network, Range::read(range)?)?;
        let zone = seen(|| {
            let found = cloud.machines("DescribeSubnets", &[("SubnetId.1", &space.part)])?;
            id(&found["subnetSet"][0]["availabilityZone"])
        })?;
        make_part(&cloud, name, &space.network, range, &zone)?;
        // The machines of a network only talk with each other.
        let group = make_group(&cloud, name, &space.network)?;
        close(&cloud, &group)?;
        for action in [
            "AuthorizeSecurityGroupIngress",
            "AuthorizeSecurityGroupEgress",
        ] {
            let fields = [
                ("GroupId", group.as_str()),
                ("IpPermissions.1.IpProtocol", "-1"),
                ("IpPermissions.1.Groups.1.GroupId", &group),
            ];
            cloud.machines(action, &fields)?;
        }
        Ok(())
    }

    fn create_machine(&self, new: &NewMachine) -> Result<String> {
        let cloud = self.cloud()?;
        let space = self.space(&cloud, new.name, &[])?;
        let size = Size::that_fits(new.memory_mib, new.processors, new.cards.len() as u64 + 1)?;
        let base: Value = serde_json::from_slice(&fs::read(new.base.ok_or(Code::NotSupported)?)?)?;
        let text = |name: &str| base[name].as_str().unwrap_or_default().to_string();
        // Asked again, it is the same machine and not another one.
        let once = key(&[new.name]);
        let mut fields: Vec<(String, String)> = [
            ("ImageId", text("image").as_str()),
            ("InstanceType", size.name),
            ("MinCount", "1"),
            ("MaxCount", "1"),
            ("ClientToken", &once),
            ("UserData", &cloud::first(new, CARDS)?),
            // It turns itself off, and that is never the same as deleting it.
            ("InstanceInitiatedShutdownBehavior", "stop"),
            // Without this, a machine that works a lot would cost more than what was said.
            ("CreditSpecification.CpuCredits", "standard"),
            ("MetadataOptions.HttpTokens", "required"),
            ("MetadataOptions.HttpPutResponseHopLimit", "1"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .into();
        let mut add = |name: String, value: &str| fields.push((name, value.to_string()));
        let extra = places().zip(new.extra_disks_gib.iter().copied());
        let first_disk = new.disk_gib.max(base["least"].as_u64().unwrap_or(0));
        let disks = std::iter::once((text("place"), first_disk)).chain(extra);
        for (index, (place, size)) in disks.enumerate() {
            let name = |rest: &str| format!("BlockDeviceMapping.{}.{rest}", index + 1);
            add(name("DeviceName"), &place);
            add(name("Ebs.VolumeSize"), &size.to_string());
            add(name("Ebs.VolumeType"), "gp3");
            add(name("Ebs.DeleteOnTermination"), "true");
        }
        let find = |kind: &Kind, network: &str| {
            seen(|| Self::known(&cloud, kind, network)?.ok_or_else(nameless))
        };
        let mut cards = vec![(space.part, None, vec![space.entrance])];
        if new.internet.is_some() {
            cards[0].2.push(space.outside);
        }
        for card in &new.cards {
            let groups = vec![find(&GROUP, card.network)?];
            cards.push((find(&PART, card.network)?, Some(host(card.address)), groups));
        }
        for (index, (part, address, groups)) in cards.iter().enumerate() {
            let name = |rest: &str| format!("NetworkInterface.{}.{rest}", index + 1);
            add(name("DeviceIndex"), &index.to_string());
            add(name("SubnetId"), part);
            add(name("DeleteOnTermination"), "true");
            if let Some(address) = address {
                add(name("PrivateIpAddress"), address);
            }
            for (number, group) in groups.iter().enumerate() {
                add(name(&format!("SecurityGroupId.{}", number + 1)), group);
            }
        }
        for (index, kind) in ["instance", "volume", "network-interface"]
            .iter()
            .enumerate()
        {
            fields.extend(numbered_tags(index + 1, kind, new.name));
        }
        cloud.machines("RunInstances", &pairs(&fields))?;
        // Until the cloud shows it, it could not be deleted.
        Self::find(&cloud, new.name)?;
        Ok(new.name.to_string())
    }

    fn cards(&self, machine: &str) -> Result<Vec<Card>> {
        let machine = Self::find(&*self.cloud()?, machine)?;
        let cards = list(&machine.facts["networkInterfaceSet"]).iter();
        let cards = cards.filter_map(|card| {
            let text = |name: &str| card[name].as_str();
            Some(Card::given(text("macAddress")?, text("privateIpAddress")?))
        });
        Ok(cards.collect())
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let cloud = self.cloud()?;
        let machines = Self::machines(&cloud, prefix)?.into_iter();
        let machines = machines.map(|machine| Found {
            id: machine.name.clone(),
            power: machine.power(),
            memory_mib: Size::named(&machine.size).map_or(0, |size| size.memory_mib),
            points: Vec::new(),
            name: machine.name,
        });
        let machines = machines.collect();
        // Everything else that a lab has is inside its network, or belongs to its machines.
        let networks = Self::named(&cloud, &NETWORK, prefix)?.into_iter();
        Ok(Inventory {
            machines,
            networks: networks.map(|(_, name)| name).collect(),
            ..Inventory::default()
        })
    }

    fn start(&self, machines: &[&str], _: bool) -> Result<()> {
        let cloud = self.cloud()?;
        Self::wait(&cloud, machines, &["stopped", "running", "pending"])?;
        if let Some(first) = machines.first() {
            let own = format!("{}{SPACE}", prefix(first));
            if let Some(group) = Self::known(&cloud, &GROUP, &own)? {
                Self::admit(&cloud, &group)?;
            }
        }
        for name in machines {
            let machine = Self::find(&cloud, name)?;
            if machine.state == "stopped" {
                cloud.machines("StartInstances", &[("InstanceId.1", &machine.id)])?;
            }
        }
        // One that is still being made does not receive an address.
        Self::wait(&cloud, machines, &["running", "stopped"])?;
        for name in machines {
            self.give_address(&cloud, &Self::find(&cloud, name)?)?;
        }
        Ok(())
    }

    fn cut_internet(&self, _: &[&str]) -> Result<()> {
        // Only the mock exams do it, and they are never here.
        Err(Error::new(Code::NotSupported, NAME))
    }

    fn save(&self, machines: &[&str]) -> Result<()> {
        Self::stop_all(&*self.cloud()?, machines)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        let cloud = self.cloud()?;
        let id = Self::find(&cloud, machine)?.id;
        let fields = [("InstanceId.1", id.as_str()), ("Force", "true")];
        cloud.machines("StopInstances", &fields)?;
        Self::stop_all(&cloud, &[machine])
    }

    fn eject(&self, machine: &str) -> Result<()> {
        // What it read in its first start has the keys of the machine.
        let cloud = self.cloud()?;
        let id = Self::find(&cloud, machine)?.id;
        let fields = [("InstanceId", id.as_str()), ("HttpEndpoint", "disabled")];
        cloud
            .machines("ModifyInstanceMetadataOptions", &fields)
            .map(drop)
    }

    fn resize(&self, _: &str, _: u64) -> Result<()> {
        // Its size decides what it costs, and it was said before making it.
        Ok(())
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let cloud = self.cloud()?;
        for name in machines {
            let machine = Self::find(&cloud, name)?;
            let places = Self::disks(&machine);
            let tags = tags("snapshot", name);
            let mut fields = vec![("InstanceSpecification.InstanceId", machine.id.as_str())];
            fields.extend(pairs(&tags));
            fields.extend([
                ("TagSpecification.1.Tag.3.Key", "point"),
                ("TagSpecification.1.Tag.3.Value", point),
            ]);
            let made = cloud.machines("CreateSnapshots", &fields)?;
            let copies = list(&made["snapshotSet"]).iter().filter_map(|copy| {
                let volume = copy["volumeId"].as_str()?;
                let place = places.iter().find(|(_, own)| *own == volume)?.0;
                Some((place.clone(), copy["snapshotId"].as_str()?.to_string()))
            });
            let copies: BTreeMap<_, _> = copies.collect();
            if copies.len() != places.len() {
                return Err(Error::new(Code::Cloud, format!("{name}: {copies:?}")));
            }
            write_synced(
                &self.point_file(name, point)?,
                json!(copies).to_string().as_bytes(),
            )?;
        }
        Ok(())
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let cloud = self.cloud()?;
        Self::stop_all(&cloud, machines)?;
        for name in machines {
            self.replace_disks(&cloud, &Self::find(&cloud, name)?, point)?;
        }
        Ok(())
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        let cloud = self.cloud()?;
        let fields = [
            ("Owner.1", "self"),
            ("Filter.1.Name", "tag:Name"),
            ("Filter.1.Value.1", machine),
            ("Filter.2.Name", "tag:point"),
            ("Filter.2.Value.1", point),
        ];
        for copy in cloud.all("DescribeSnapshots", &fields, "snapshotSet")? {
            // Once deleted, nobody would know when its disk can be. It goes away with the lab.
            if copy["status"] == "pending" {
                continue;
            }
            let id = copy["snapshotId"].as_str().unwrap_or_default();
            gone(cloud.machines("DeleteSnapshot", &[("SnapshotId", id)]))?;
        }
        match fs::remove_file(self.point_file(machine, point)?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn remove_machine(&self, machine: &str, _: &Path) -> Result<()> {
        let cloud = self.cloud()?;
        for found in Self::machines(&cloud, machine)? {
            if found.name == machine {
                Self::terminate(&cloud, &found)?;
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
        // A machine that the cloud did not show still uses the rest, which cannot be deleted then.
        let is_used = |error: &Error| error.detail.contains("DependencyViolation");
        insist_for(
            cloud::SETTLING,
            || Self::remove_all(&cloud, prefix),
            is_used,
        )?;
        // Of a lab that is no longer known, only what the cloud has is left.
        match self.space_file(prefix).map(fs::remove_file) {
            Ok(Err(error)) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn names(&self, prefix: &str) -> Result<Vec<String>> {
        let cloud = self.cloud()?;
        let machines = Self::machines(&cloud, prefix)?.into_iter();
        let mut names: BTreeSet<_> = machines.map(|machine| machine.name).collect();
        for kind in KINDS {
            let found = Self::named(&cloud, &kind, prefix)?.into_iter();
            names.extend(found.map(|(_, name)| name));
        }
        names.extend(space::keys(&cloud, prefix)?);
        Ok(names.into_iter().collect())
    }

    fn rest(&self, prefix: &str) -> Result<()> {
        let cloud = self.cloud()?;
        // It is looked at for each one, because they can be turned on in the meantime.
        let is_off = |name: &str| {
            Self::machines(&cloud, name).is_ok_and(|found| {
                found
                    .iter()
                    .any(|machine| machine.name == name && machine.state == "stopped")
            })
        };
        Self::release_addresses(&cloud, prefix, is_off)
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
