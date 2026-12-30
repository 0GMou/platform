//! The disks of the machines and their copies, which are the points of a lab.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use standard::certification::list;

use super::requests::{id, pairs, tags};
use super::{Amazon, COPY, Machine, VOLUME};
use crate::aws::{Aws, gone, is_missing};
use crate::error::{Code, Error, Result};
use crate::labs::cloud::until;

/// Places of the disks that a machine can have besides the one of its system. The letters before these ones
/// are for what it brings with it.
pub(super) fn places() -> impl Iterator<Item = String> {
    ('f'..='z').map(|letter| format!("/dev/sd{letter}"))
}

impl Amazon {
    /// Volumes of a machine, with the place of each one.
    pub(super) fn disks(machine: &Machine) -> BTreeMap<String, String> {
        let disks = list(&machine.facts["blockDeviceMapping"]).iter();
        let disks = disks.filter_map(|disk| {
            let place = disk["deviceName"].as_str()?.to_string();
            Some((place, disk["ebs"]["volumeId"].as_str()?.to_string()))
        });
        disks.collect()
    }

    fn wait_volume(cloud: &Aws, id: &str, wanted: &str) -> Result<()> {
        until(|| {
            let found = cloud.machines("DescribeVolumes", &[("VolumeId.1", id)]);
            Ok(match found {
                Ok(found) if found["volumeSet"][0]["status"] == wanted => Ok(()),
                Ok(_) => Err(id.to_string()),
                // It takes a while to know what it has just made.
                Err(error) if is_missing(&error) => Err(id.to_string()),
                Err(error) => return Err(error),
            })
        })
    }

    /// Waits until none of the disks of a machine is being copied. One that is deleted before that stays
    /// in the account for hours, although nobody uses it.
    pub(super) fn wait_copies(cloud: &Aws, machine: &str) -> Result<()> {
        let fields = [
            ("Owner.1", "self"),
            ("Filter.1.Name", "tag:Name"),
            ("Filter.1.Value.1", machine),
            ("Filter.2.Name", "status"),
            ("Filter.2.Value.1", "pending"),
        ];
        until(|| {
            let copies = cloud.all(COPY.look, &fields, COPY.list)?;
            Ok(match copies.first() {
                Some(copy) => Err(format!("{machine}: {}", copy["progress"])),
                None => Ok(()),
            })
        })
    }

    pub(super) fn point_file(&self, machine: &str, point: &str) -> Result<PathBuf> {
        Ok(self
            .way
            .folder_of(machine)?
            .join(format!("{machine}.{point}.point")))
    }

    /// Puts in a machine that is off new disks, as they were in a point.
    pub(super) fn replace_disks(&self, cloud: &Aws, machine: &Machine, point: &str) -> Result<()> {
        let kept = fs::read(self.point_file(&machine.name, point)?)?;
        let kept: BTreeMap<String, String> = serde_json::from_slice(&kept)?;
        let zone = &machine.facts["placement"]["availabilityZone"];
        let zone = zone.as_str().unwrap_or_default();
        let old = Self::disks(machine);
        let mut new = Vec::new();
        for (place, copy) in &kept {
            until(|| {
                let found = cloud.machines("DescribeSnapshots", &[("SnapshotId.1", copy)])?;
                let found = &found["snapshotSet"][0];
                Ok(match found["status"].as_str() {
                    Some("completed") => Ok(()),
                    Some("error") => return Err(Error::new(Code::Cloud, copy)),
                    _ => Err(format!("{copy}: {}", found["progress"])),
                })
            })?;
            let tags = tags("volume", &machine.name);
            let mut fields = vec![
                ("SnapshotId", copy.as_str()),
                ("AvailabilityZone", zone),
                ("VolumeType", "gp3"),
            ];
            fields.extend(pairs(&tags));
            let volume = id(&cloud.machines("CreateVolume", &fields)?["volumeId"])?;
            new.push((place, volume));
        }
        for (place, volume) in &new {
            Self::wait_volume(cloud, volume, "available")?;
            if let Some(old) = old.get(*place) {
                let fields = [
                    ("VolumeId", old.as_str()),
                    ("InstanceId", &machine.id),
                    ("Device", place),
                ];
                gone(cloud.machines("DetachVolume", &fields))?;
                Self::wait_volume(cloud, old, "available")?;
            }
            let fields = [
                ("VolumeId", volume.as_str()),
                ("InstanceId", &machine.id),
                ("Device", place),
            ];
            cloud.machines("AttachVolume", &fields)?;
            Self::wait_volume(cloud, volume, "in-use")?;
            // Otherwise it would stay when the machine is deleted.
            let fields = [
                ("InstanceId", machine.id.as_str()),
                ("BlockDeviceMapping.1.DeviceName", place),
                ("BlockDeviceMapping.1.Ebs.DeleteOnTermination", "true"),
            ];
            cloud.machines("ModifyInstanceAttribute", &fields)?;
        }
        Self::wait_copies(cloud, &machine.name)?;
        // Also those that another try could have left.
        let is_new = |id: &str| new.iter().any(|(_, volume)| volume == id);
        for (id, name) in Self::named(cloud, &VOLUME, &machine.name)? {
            if name == machine.name && !is_new(&id) {
                gone(cloud.machines("DeleteVolume", &[("VolumeId", &id)]))?;
            }
        }
        Ok(())
    }
}
