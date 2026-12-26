//! The disks of the machines and their copies, which are the points of a lab.

use serde_json::{Value, json};

use super::{
    COPY, Cloud, DISK, DISK_LINK, ENDING, FIRST_COPY, FIRST_DISK, FIRST_DISK_LINK, Kind, MACHINE,
    SPEED, id, name_of, named, state, text, with,
};
use crate::error::{Code, Error, Result};
use crate::labs::cloud::{insist, until};
use crate::oci::is_occupied;

/// The name of a disk of a machine. The first one has the same as the machine.
fn disk_name(machine: &str, place: usize) -> String {
    match place {
        0 => machine.to_string(),
        _ => format!("{machine}_disk{place}"),
    }
}

impl Cloud {
    /// Makes a disk for a machine. `source` is the copy with what it will have, if there is one.
    pub(super) fn make_disk(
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
    pub(super) fn other_disks(&self, machine: &str) -> Result<Vec<(usize, Value)>> {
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
    pub(super) fn join_disks(&self, machines: &[Value]) -> Result<()> {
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

    /// The copies of a point of a machine, by the place of its disk.
    pub(super) fn copies(&self, machine: &str, point: &str) -> Result<Vec<(usize, Kind, Value)>> {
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
    pub(super) fn ready_copies(
        &self,
        machine: &Value,
        point: &str,
    ) -> Result<Vec<(usize, Kind, Value)>> {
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
    pub(super) fn remove_disks(
        &self,
        machine: &Value,
        place: usize,
        only_loose: bool,
    ) -> Result<()> {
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
    pub(super) fn replace_first_disk(&self, machine: &Value, copy: &Value) -> Result<()> {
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
}
