//! Machines in the account of the learner in the cloud of Oracle, with the processors of Arm that it
//! gives for free. Everything is in a part of the account that is only for the labs, prepared once by
//! the learner, and nothing is made or turned on that does not fit in what is free. Everything has the
//! name of the lab since the request that makes it, so whatever happens there is a way to delete it.

mod access;
mod free;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use standard::certification::list;

use super::cloud::{self, Way, entrance_range, insist, insist_for, prefix, until};
use super::lab::host;
use super::provider::{
    Capacity, Channel, Found, Inventory, Needs, NewMachine, Outside, Power, Provider, Stream,
};
use super::{ACCESS_PORT, AGENT_PORT};
use crate::connections::Connections;
use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::oci::{CORE, IDENTITIES, Oci, is_missing, is_occupied, nothing};
use crate::paths::{Paths, write_synced};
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
    cloud: Mutex<Option<(Value, Arc<Cloud>)>>,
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

impl Cloud {
    /// Everything of a kind whose name begins like this, except what does not exist anymore.
    fn all(&self, kind: Kind, prefix: &str) -> Result<Vec<Value>> {
        let place = [("compartmentId", self.place.as_str())];
        let mut found = self.oci.all(CORE, kind, &place)?;
        found.retain(|one| !ENDED.contains(&state(one)) && name_of(one).starts_with(prefix));
        Ok(found)
    }

    /// The only one of a kind that has a name.
    fn known(&self, kind: Kind, name: &str) -> Result<Option<Value>> {
        let mut found = self.all(kind, name)?.into_iter();
        Ok(found.find(|one| name_of(one) == name && !ENDING.contains(&state(one))))
    }

    fn find(&self, name: &str) -> Result<Value> {
        let found = self.known(MACHINE, name)?;
        found.ok_or_else(|| Error::new(Code::MissingMachine, name))
    }

    /// How something is now, or nothing if it does not exist anymore.
    fn look(&self, kind: Kind, id: &str) -> Result<Option<Value>> {
        match self.oci.get(CORE, &format!("{kind}/{id}"), &[]) {
            Err(error) if is_missing(&error) => Ok(None),
            Ok(found) if ENDED.contains(&state(&found)) => Ok(None),
            found => found.map(Some),
        }
    }

    /// Waits until something is in one of these states. It takes a while to know what it has just made.
    fn wait(&self, kind: Kind, id: &str, wanted: &[&str]) -> Result<()> {
        until(|| {
            Ok(match self.look(kind, id)? {
                Some(found) if wanted.contains(&state(&found)) => Ok(()),
                Some(found) if state(&found) == "FAULTY" => {
                    return Err(Error::new(Code::Cloud, format!("{id}: FAULTY")));
                }
                Some(found) => Err(format!("{id}: {}", state(&found))),
                None => Err(format!("{id}: not found")),
            })
        })
    }

    fn wait_gone(&self, kind: Kind, id: &str) -> Result<()> {
        until(|| {
            Ok(match self.look(kind, id)? {
                Some(found) => Err(format!("{id}: {}", state(&found))),
                None => Ok(()),
            })
        })
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value> {
        insist(|| self.oci.post(path, &[], body), is_occupied)
    }

    /// How long it is given to stop counting what has been deleted.
    fn patience(&self) -> Duration {
        match self.oci.is_simulated() {
            true => Duration::from_secs(10),
            false => COUNT_LIMIT,
        }
    }

    /// Asks for a disk or a copy that is known to fit. Its quotas can still count what has been deleted.
    fn post_counted(&self, kind: Kind, body: &Value) -> Result<Value> {
        let is_late = |error: &Error| error.code == Code::CloudLimit;
        insist_for(self.patience(), || self.post(kind, body), is_late)
    }

    /// Makes something and waits until it can be used.
    fn make(&self, kind: Kind, body: &Value) -> Result<Value> {
        let made = match kind {
            FIRST_DISK | DISK => self.post_counted(kind, body)?,
            _ => self.post(kind, body)?,
        };
        self.wait(kind, &id(&made)?, &["AVAILABLE", "ATTACHED"])?;
        Ok(made)
    }

    fn order(&self, machine: &str, action: &str) -> Result<()> {
        let path = format!("{MACHINE}/{machine}");
        let order = || self.oci.post(&path, &[("action", action)], &nothing());
        insist(order, is_occupied).map(drop)
    }

    /// The parts of the region: the places with their own computers.
    fn domains(&self) -> Result<&[String]> {
        if let Some(known) = self.domains.get() {
            return Ok(known);
        }
        let account = [("compartmentId", self.account.as_str())];
        let found = self.oci.get(IDENTITIES, "/availabilityDomains", &account)?;
        let names: Vec<_> = list(&found)
            .iter()
            .map(|one| text(one, "name").to_string())
            .collect();
        match names.is_empty() {
            true => Err(Error::new(Code::Cloud, "availabilityDomains")),
            false => Ok(self.domains.get_or_init(|| names)),
        }
    }

    /// Those of a machine, of a kind of link: a card, its first disk or another disk.
    fn links(&self, kind: Kind, machine: &Value) -> Result<Vec<Value>> {
        let fields = [
            ("compartmentId", self.place.as_str()),
            ("instanceId", text(machine, "id")),
            ("availabilityDomain", text(machine, "availabilityDomain")),
        ];
        let mut found = self.oci.all(CORE, kind, &fields)?;
        found.retain(|link| !ENDED.contains(&state(link)));
        Ok(found)
    }

    /// An image by its name without its date: the last one that this kind of machine can use.
    fn image(&self, reference: &str) -> Result<Value> {
        let fields = [("compartmentId", self.place.as_str()), ("shape", SHAPE)];
        let found = self.oci.all(CORE, "/images", &fields)?.into_iter();
        let is_wanted = |image: &Value| {
            let rest = text(image, "displayName").strip_prefix(reference);
            let is_date = |rest: &str| rest.chars().all(|c| c.is_ascii_digit() || ".-".contains(c));
            // Those that someone has made can cost money, and these belong to nobody.
            image["compartmentId"].is_null()
                && SYSTEMS.contains(&text(image, "operatingSystem"))
                && state(image) == "AVAILABLE"
                && rest.is_some_and(is_date)
        };
        let last = found
            .filter(is_wanted)
            .max_by(|one, other| text(one, "timeCreated").cmp(text(other, "timeCreated")));
        last.ok_or_else(|| Error::new(Code::InvalidImage, reference))
    }

    /// Everything that the labs have and that is free only up to a point.
    fn own(&self) -> Result<Own> {
        Ok(Own {
            machines: self.all(MACHINE, "")?,
            first_disks: self.all(FIRST_DISK, "")?,
            disks: self.all(DISK, "")?,
            copies: [self.all(FIRST_COPY, "")?, self.all(COPY, "")?].concat(),
        })
    }

    /// The network of a lab, with the part by which its machines are reached. It is made the first time.
    /// `range` is that of the first network that it will have.
    fn space(&self, name: &str, range: &str) -> Result<Space> {
        let own = format!("{}{SPACE}", prefix(name));
        let outside = format!("{own}{OUTSIDE}");
        let known = |kind, name: &str| self.known(kind, name)?.map(|one| id(&one)).transpose();
        let parts = (
            known(NETWORK, &own)?,
            known(PART, &own)?,
            known(GROUP, &own)?,
            known(GROUP, &outside)?,
        );
        if let (Some(network), Some(part), Some(entrance), Some(outside)) = parts {
            return Ok(Space {
                network,
                part,
                entrance,
                outside,
            });
        }
        self.make_space(&own, range)
    }

    fn make_space(&self, own: &str, range: &str) -> Result<Space> {
        let entrance_range = entrance_range(range);
        // Without a name for it, it does not give names to the machines either.
        let body = with(named(self, own), json!({ "cidrBlocks": [entrance_range] }));
        let network = self.make(NETWORK, &body)?;
        // What comes with it lets anyone enter by SSH.
        let rules = format!("/securityLists/{}", text(&network, "defaultSecurityListId"));
        let closed = json!({ "egressSecurityRules": [], "ingressSecurityRules": [] });
        insist(|| self.oci.put(&rules, &closed), is_occupied)?;
        let vcn = json!({ "vcnId": id(&network)? });

        let body = with(named(self, own), json!({ "isEnabled": true }));
        let door = id(&self.make(DOOR, &with(body, vcn.clone()))?)?;
        let rule = json!({
            "destination": ANYWHERE,
            "destinationType": "CIDR_BLOCK",
            "networkEntityId": door,
        });
        self.route(&network, &json!([rule]))?;

        // The machines go out if they have both.
        let entrance = id(&self.make(GROUP, &with(named(self, own), vcn.clone()))?)?;
        let outside = format!("{own}{OUTSIDE}");
        let outside = id(&self.make(GROUP, &with(named(self, &outside), vcn.clone()))?)?;
        let rule = json!({
            "direction": "EGRESS",
            "protocol": "all",
            "destination": ANYWHERE,
            "destinationType": "CIDR_BLOCK",
        });
        self.add_rules(&outside, json!([rule]))?;
        // Only what says that something was too big for the way. Without it, some would never answer.
        let rule = json!({
            "direction": "INGRESS",
            "protocol": "1",
            "source": ANYWHERE,
            "sourceType": "CIDR_BLOCK",
            "icmpOptions": { "type": 3, "code": 4 },
        });
        self.add_rules(&entrance, json!([rule]))?;
        self.admit(&entrance)?;

        // The last one, so that a space that has it has everything.
        let body = with(named(self, own), json!({ "cidrBlock": entrance_range }));
        let part = id(&self.make(PART, &with(body, vcn))?)?;
        Ok(Space {
            network: id(&network)?,
            part,
            entrance,
            outside,
        })
    }

    fn route(&self, network: &Value, rules: &Value) -> Result<()> {
        let path = format!("/routeTables/{}", text(network, "defaultRouteTableId"));
        let rules = json!({ "routeRules": rules });
        insist(|| self.oci.put(&path, &rules), is_occupied).map(drop)
    }

    fn add_rules(&self, group: &str, rules: Value) -> Result<()> {
        let path = format!("{GROUP}/{group}/actions/addSecurityRules");
        self.post(&path, &json!({ "securityRules": rules }))
            .map(drop)
    }

    /// Lets the learner in from where they are now, and nobody else.
    fn admit(&self, group: &str) -> Result<()> {
        let own = match self.oci.is_simulated() {
            true => cloud::SIMULATED_ADDRESS.into(),
            false => cloud::own_address()?,
        };
        let wanted = format!("{own}/32");
        let rules = format!("{GROUP}/{group}/securityRules");
        let found = self.oci.all(CORE, &rules, &[("direction", "INGRESS")])?;
        let port = |rule: &Value| rule["tcpOptions"]["destinationPortRange"]["min"].as_u64();
        let (right, wrong): (Vec<_>, Vec<_>) = found
            .iter()
            .filter(|rule| port(rule).is_some())
            .partition(|rule| rule["source"] == wanted);
        if !wrong.is_empty() {
            let wrong: Vec<_> = wrong.iter().map(|rule| &rule["id"]).collect();
            let path = format!("{GROUP}/{group}/actions/removeSecurityRules");
            self.post(&path, &json!({ "securityRuleIds": wrong }))?;
        }
        let missing = [AGENT_PORT, ACCESS_PORT].into_iter();
        let missing = missing.filter(|one| !right.iter().any(|r| port(r) == Some(u64::from(*one))));
        let missing: Vec<_> = missing
            .map(|port| {
                json!({
                    "direction": "INGRESS",
                    "protocol": "6",
                    "source": wanted,
                    "sourceType": "CIDR_BLOCK",
                    "tcpOptions": { "destinationPortRange": { "min": port, "max": port } },
                })
            })
            .collect();
        match missing.is_empty() {
            true => Ok(()),
            false => self.add_rules(group, json!(missing)),
        }
    }

    /// Asks for a machine in each part of the region until one has room for it, and waits for it to be
    /// on.
    fn launch(&self, body: &Value) -> Result<Value> {
        let mut busy = Error::new(Code::CloudBusy, SHAPE);
        for domain in self.domains()? {
            let body = with(body.clone(), json!({ "availabilityDomain": domain }));
            let made = match self.post(MACHINE, &body) {
                Err(error) if error.code == Code::CloudBusy => {
                    busy = error;
                    continue;
                }
                made => made?,
            };
            let own = id(&made)?;
            let is_on = until(|| {
                Ok(match self.look(MACHINE, &own)? {
                    Some(found) if state(&found) == "RUNNING" => Ok(()),
                    // It was admitted, and then there was no room.
                    None => return Err(Error::new(Code::CloudBusy, &own)),
                    Some(found) => Err(format!("{own}: {}", state(&found))),
                })
            });
            match is_on {
                Err(error) if error.code == Code::CloudBusy => busy = error,
                result => return result.map(|()| made),
            }
        }
        Err(busy)
    }

    /// Makes a disk for a machine. `source` is the copy with what it will have, if there is one.
    fn make_disk(
        &self,
        machine: &Value,
        index: usize,
        size: u64,
        source: Option<&str>,
    ) -> Result<Value> {
        let name = name_of(machine);
        let mut body = json!({
            "availabilityDomain": machine["availabilityDomain"],
            "vpusPerGB": SPEED,
        });
        let kind = match index {
            0 => FIRST_DISK,
            _ => DISK,
        };
        body = with(named(self, &disk_name(name, index)), body);
        match source {
            Some(copy) => {
                let source = match index {
                    0 => "bootVolumeBackup",
                    _ => "volumeBackup",
                };
                body["sourceDetails"] = json!({ "type": source, "id": copy });
            }
            None => body["sizeInGBs"] = json!(size),
        }
        self.make(kind, &body)
    }

    /// The disks of a machine by their place, without the first one.
    fn other_disks(&self, machine: &str) -> Result<Vec<(usize, Value)>> {
        let start = format!("{machine}_disk");
        let found = self.all(DISK, &start)?.into_iter().filter_map(|disk| {
            let place = name_of(&disk).strip_prefix(&start)?.parse().ok()?;
            (!ENDING.contains(&state(&disk))).then_some((place, disk))
        });
        let mut found: Vec<_> = found.collect();
        found.sort_by_key(|(place, _)| *place);
        Ok(found)
    }

    /// Gives some machines that are on those of their disks that they still do not have. The cloud does
    /// not do it when they are off, and they need them in their start, so all are asked for at once.
    fn join_disks(&self, machines: &[Value]) -> Result<()> {
        let mut made = Vec::new();
        for machine in machines {
            let disks = self.other_disks(name_of(machine))?;
            let links = match disks.is_empty() {
                true => continue,
                false => self.links(DISK_LINK, machine)?,
            };
            for (_, disk) in disks {
                if links.iter().any(|link| link["volumeId"] == disk["id"]) {
                    continue;
                }
                let body = json!({
                    "type": "paravirtualized",
                    "instanceId": machine["id"],
                    "volumeId": disk["id"],
                });
                made.push(id(&self.post(DISK_LINK, &body)?)?);
            }
        }
        for link in made {
            self.wait(DISK_LINK, &link, &["ATTACHED"])?;
        }
        Ok(())
    }

    fn add_card(&self, machine: &str, network: &str, address: &str) -> Result<()> {
        let find = |kind| {
            let found = self.known(kind, network)?;
            id(&found.ok_or_else(|| Error::new(Code::Cloud, network))?)
        };
        let body = json!({
            "instanceId": machine,
            "createVnicDetails": {
                "subnetId": find(PART)?,
                "nsgIds": [find(GROUP)?],
                "privateIp": address,
                "assignPublicIp": false,
                "displayName": network,
            },
        });
        self.make(CARD_LINK, &body).map(drop)
    }

    /// The address by which the learner reaches a machine.
    fn address(&self, machine: &Value) -> Result<String> {
        for link in self.links(CARD_LINK, machine)? {
            let path = format!("/vnics/{}", text(&link, "vnicId"));
            let card = self.oci.get(CORE, &path, &[])?;
            if card["isPrimary"] == true
                && let Some(address) = card["publicIp"].as_str()
            {
                return Ok(address.to_string());
            }
        }
        Err(Error::new(Code::NoAnswer, name_of(machine)))
    }

    /// Waits until some machines are in one of these states.
    fn wait_all(&self, names: &[&str], wanted: &[&str]) -> Result<()> {
        for name in names {
            self.wait(MACHINE, &id(&self.find(name)?)?, wanted)?;
        }
        Ok(())
    }

    /// The copies of a point of a machine, by the place of its disk.
    fn copies(&self, machine: &str, point: &str) -> Result<Vec<(usize, Kind, Value)>> {
        let mut copies = Vec::new();
        for kind in [FIRST_COPY, COPY] {
            for copy in self.all(kind, machine)? {
                let tags = &copy["freeformTags"];
                let place = text(tags, "disk").parse();
                if let Ok(place) = place
                    && name_of(&copy) == machine
                    && tags["point"] == point
                {
                    copies.push((place, kind, copy));
                }
            }
        }
        copies.sort_by_key(|(place, ..)| *place);
        Ok(copies)
    }

    /// The copies with which a machine that is off goes back to a point, once all of them can be used.
    fn ready_copies(&self, machine: &Value, point: &str) -> Result<Vec<(usize, Kind, Value)>> {
        let name = name_of(machine);
        let copies = self.copies(name, point)?;
        if copies.first().is_none_or(|(place, ..)| *place != 0) {
            return Err(Error::new(Code::Cloud, format!("{name}: {point}")));
        }
        for (_, kind, copy) in &copies {
            self.wait(kind, &id(copy)?, &["AVAILABLE"])?;
        }
        Ok(copies)
    }

    /// Deletes the disks that a machine has in a place, or only those that it does not use.
    fn remove_disks(&self, machine: &Value, place: usize, only_loose: bool) -> Result<()> {
        let (kind, link, field) = match place {
            0 => (FIRST_DISK, FIRST_DISK_LINK, "bootVolumeId"),
            _ => (DISK, DISK_LINK, "volumeId"),
        };
        let own = disk_name(name_of(machine), place);
        let links = self.links(link, machine)?;
        for disk in self.all(kind, &own)? {
            let mut used = links.iter().filter(|one| one[field] == disk["id"]);
            if name_of(&disk) != own || (only_loose && used.next().is_some()) {
                continue;
            }
            for used in used {
                self.remove(link, text(used, "id"))?;
            }
            self.remove(kind, text(&disk, "id"))?;
        }
        Ok(())
    }

    /// Changes the first disk of a machine that is off for what a copy has. The cloud does not admit in a
    /// machine a first disk that was not made with it, unless it is asked to change the one that it has.
    /// The old one is only deleted once the new one is in its place.
    fn replace_first_disk(&self, machine: &Value, copy: &Value) -> Result<()> {
        let own = id(machine)?;
        let before = self.links(FIRST_DISK_LINK, machine)?;
        let new = id(&self.make_disk(machine, 0, 0, Some(text(copy, "id")))?)?;
        let body = json!({
            "sourceDetails": {
                "sourceType": "bootVolume",
                "bootVolumeId": new,
                "isPreserveBootVolumeEnabled": false,
            },
        });
        let path = format!("{MACHINE}/{own}");
        let is_admitted = || -> Result<bool> {
            let links = self.links(FIRST_DISK_LINK, machine)?;
            Ok(links.iter().any(|link| link["bootVolumeId"] == new))
        };
        // The answer can be lost once it is admitted, and then asking for it again is refused.
        let change = || match is_admitted()? {
            true => Ok(()),
            false => match self.oci.put(&path, &body) {
                Err(error) if !is_admitted()? => Err(error),
                _ => Ok(()),
            },
        };
        insist(change, is_occupied)?;
        until(|| {
            let links = self.links(FIRST_DISK_LINK, machine)?;
            let is_new = |link: &Value| link["bootVolumeId"] == new && state(link) == "ATTACHED";
            Ok(match &links[..] {
                [link] if is_new(link) => Ok(()),
                links => {
                    let links = links
                        .iter()
                        .map(|link| format!("{} {}", text(link, "bootVolumeId"), state(link)));
                    Err(format!("{own}: {}", links.collect::<Vec<_>>().join(", ")))
                }
            })
        })?;
        for link in before {
            self.wait_gone(FIRST_DISK, text(&link, "bootVolumeId"))?;
        }
        self.wait(MACHINE, &own, &["STOPPED"])
    }

    /// Deletes something and waits until it is gone.
    fn remove(&self, kind: Kind, id: &str) -> Result<()> {
        let path = format!("{kind}/{id}");
        match insist(|| self.oci.delete(&path, &[]), is_occupied) {
            Err(error) if !is_missing(&error) => Err(error),
            _ => self.wait_gone(kind, id),
        }
    }
}

/// What the labs have, as the cloud says it.
struct Own {
    machines: Vec<Value>,
    first_disks: Vec<Value>,
    disks: Vec<Value>,
    copies: Vec<Value>,
}

impl Own {
    /// What the part of it that is wanted takes.
    fn amount(&self, is_wanted: impl Fn(&Value) -> bool) -> Amount {
        let machines = self.machines.iter().filter(|one| is_wanted(one));
        let sizes = machines.clone().map(size_of);
        // One that has just been asked for may not have its disk yet.
        let promised = machines.map(|one| &one["sourceDetails"]["bootVolumeSizeInGBs"]);
        let promised = promised.map(|size| free::disk(size.as_u64().unwrap_or(0)));
        let sum = |disks: &[Value]| -> u64 {
            let wanted = disks.iter().filter(|one| is_wanted(one));
            let sizes = wanted.map(|one| one["sizeInGBs"].as_u64().unwrap_or(0));
            sizes.map(free::disk).sum()
        };
        Amount {
            disk_gib: sum(&self.first_disks).max(promised.sum()) + sum(&self.disks),
            copies: self.copies.iter().filter(|one| is_wanted(one)).count() as u64,
            ..sizes.fold(Amount::default(), Amount::plus)
        }
    }
}

/// The processors and the memory of a machine.
fn size_of(machine: &Value) -> Amount {
    let size = |name: &str| machine["shapeConfig"][name].as_f64().unwrap_or(0.0).ceil() as u64;
    Amount {
        processors: size("ocpus"),
        memory_gib: size("memoryInGBs"),
        ..Amount::default()
    }
}

/// The name of a disk of a machine. The first one has the same as the machine.
fn disk_name(machine: &str, place: usize) -> String {
    match place {
        0 => machine.to_string(),
        _ => format!("{machine}_disk{place}"),
    }
}

/// What the machines of a lab share.
struct Space {
    network: String,
    /// The part of the network by which they are reached.
    part: String,
    entrance: String,
    outside: String,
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
            cloud: Mutex::default(),
            room: Mutex::default(),
            others: free::Others::default(),
            silent: Mutex::default(),
        }
    }

    fn cloud(&self) -> Result<Arc<Cloud>> {
        let settings = self.connections.settings(NAME);
        let settings = settings.ok_or_else(|| Error::new(Code::NoConnection, NAME))?;
        let mut known = hold(&self.cloud);
        if let Some((used, cloud)) = &*known
            && *used == settings
        {
            return Ok(cloud.clone());
        }
        let cloud = Arc::new(access::enter(&settings, &self.connections.key(NAME)?)?);
        *known = Some((settings, cloud.clone()));
        Ok(cloud)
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

    fn answers(&self, name: &str) -> bool {
        let reach = self.way.reach(name, ACCESS_PORT, || self.admit_again(name));
        reach.is_ok()
    }

    fn power(&self, machine: &Value) -> Power {
        match state(machine) {
            "RUNNING" if self.way.has_address(name_of(machine)) => Power::On,
            "STOPPED" => Power::Off,
            _ => Power::Moving,
        }
    }

    fn stop_all(&self, cloud: &Cloud, names: &[&str]) -> Result<()> {
        for name in names {
            let machine = cloud.find(name)?;
            if ["STOPPED", "STOPPING"].contains(&state(&machine)) {
                continue;
            }
            // The cloud would wait a long time for one that does not listen.
            let action = match self.answers(name) {
                true => "SOFTSTOP",
                false => "STOP",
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

    fn capacity(&self, _: &Path) -> Result<Capacity> {
        // Each machine has its own computer, and what is free is looked at apart.
        Ok(Capacity {
            memory_mib: 1024 * 1024,
            processors: free::ALL.processors,
            disk_mib: 1024 * 1024 * 1024,
        })
    }

    fn import(
        &self,
        disk: &Path,
        _: &Path,
        _: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        Err(Error::new(Code::NotSupported, disk.display()))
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

    fn create_network(&self, name: &str, range: &str) -> Result<()> {
        let cloud = self.cloud()?;
        let space = cloud.space(name, range)?;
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
        let range = new.cards.first().map_or("", |card| card.address);
        let space = cloud.space(new.name, range)?;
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
            silent: Vec::new(),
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
