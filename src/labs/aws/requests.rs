//! What is asked of the cloud: finding something by its name, naming it, waiting for it and deleting it.

use serde_json::Value;
use standard::certification::list;

use super::{
    Amazon, CARD, COPY, DOOR, GROUP, Kind, Machine, NAMELESS, NETWORK, PART, VOLUME, brand,
};
use crate::aws::{Aws, gone, is_missing, tag};
use crate::error::{Code, Error, Result};
use crate::labs::cloud::{self, insist_for, prefix, until};

pub(super) fn id(value: &Value) -> Result<String> {
    value.as_str().map(str::to_string).ok_or_else(nameless)
}

pub(super) fn nameless() -> Error {
    Error::new(Code::Cloud, NAMELESS)
}

/// Looks at something that has just been made, until the cloud shows it.
pub(super) fn seen<T>(look: impl Fn() -> Result<T>) -> Result<T> {
    let is_hidden = |error: &Error| is_missing(error) || error.detail == NAMELESS;
    insist_for(cloud::SETTLING, look, is_hidden)
}

/// The name of something, to say it in the same request that makes it.
pub(super) fn tags(kind: &str, name: &str) -> Vec<(String, String)> {
    numbered_tags(1, kind, name)
}

pub(super) fn numbered_tags(number: usize, kind: &str, name: &str) -> Vec<(String, String)> {
    let field = |rest: &str, value: &str| {
        (
            format!("TagSpecification.{number}.{rest}"),
            value.to_string(),
        )
    };
    vec![
        field("ResourceType", kind),
        field("Tag.1.Key", "Name"),
        field("Tag.1.Value", name),
        field("Tag.2.Key", brand()),
        field("Tag.2.Value", &prefix(name)),
    ]
}

pub(super) fn pairs(fields: &[(String, String)]) -> Vec<(&str, &str)> {
    let fields = fields.iter();
    fields
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

impl Amazon {
    /// Machines whose name begins like this, except those that do not exist anymore.
    pub(super) fn machines(cloud: &Aws, prefix: &str) -> Result<Vec<Machine>> {
        let wanted = format!("{prefix}*");
        let fields = [("Filter.1.Name", "tag:Name"), ("Filter.1.Value.1", &wanted)];
        let found = cloud.all("DescribeInstances", &fields, "reservationSet")?;
        let machines = found.iter().flat_map(|group| list(&group["instancesSet"]));
        let machines = machines.map(|facts| {
            let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
            let entrance = list(&facts["networkInterfaceSet"])
                .iter()
                .find(|card| card["attachment"]["deviceIndex"] == "0");
            Machine {
                id: text(&facts["instanceId"]),
                name: tag(facts, "Name").to_string(),
                state: text(&facts["instanceState"]["name"]),
                entrance: entrance.map(|card| text(&card["networkInterfaceId"])),
                address: entrance
                    .and_then(|card| card["association"]["publicIp"].as_str())
                    .map(str::to_string),
                size: text(&facts["instanceType"]),
                facts: facts.clone(),
            }
        });
        Ok(machines
            .filter(|machine| machine.state != "terminated")
            .collect())
    }

    /// An image, and the size in GiB of its disk: a machine cannot have a smaller one.
    pub(super) fn image(cloud: &Aws, reference: &str) -> Result<(Value, u64)> {
        let invalid = || Error::new(Code::InvalidImage, reference);
        let (owner, name) = reference.split_once('/').ok_or_else(invalid)?;
        let fields = [
            ("Owner.1", owner),
            ("Filter.1.Name", "name"),
            ("Filter.1.Value.1", name),
        ];
        let mut found = cloud.machines("DescribeImages", &fields)?;
        let found = found.pointer_mut("/imagesSet/0").map(Value::take);
        let found = found.unwrap_or_default();
        let place = &found["rootDeviceName"];
        let mut disks = list(&found["blockDeviceMapping"]).iter();
        let disk = disks.find(|disk| disk["deviceName"] == *place);
        let size = disk.and_then(|disk| disk["ebs"]["volumeSize"].as_str()?.parse().ok());
        let size = size.ok_or_else(invalid)?;
        Ok((found, size))
    }

    /// A machine that has to exist. The cloud can say for a moment that it has not just made it, even
    /// after having shown it.
    pub(super) fn find(cloud: &Aws, name: &str) -> Result<Machine> {
        let look = || {
            let mut found = Self::machines(cloud, name)?.into_iter();
            let found = found.find(|machine| machine.name == name);
            found.ok_or_else(|| Error::new(Code::MissingMachine, name))
        };
        insist_for(cloud::SETTLING, look, |error| {
            error.code == Code::MissingMachine
        })
    }

    /// Waits until some machines are in one of these states.
    pub(super) fn wait(cloud: &Aws, names: &[&str], states: &[&str]) -> Result<()> {
        until(|| {
            for name in names {
                let state = Self::find(cloud, name)?.state;
                if !states.contains(&state.as_str()) {
                    return Ok(Err(format!("{name}: {state}")));
                }
            }
            Ok(Ok(()))
        })
    }

    /// Those of a kind whose name begins like this: the identifier and the name of each one.
    pub(super) fn named(cloud: &Aws, kind: &Kind, prefix: &str) -> Result<Vec<(String, String)>> {
        let wanted = format!("{prefix}*");
        let fields = [("Filter.1.Name", "tag:Name"), ("Filter.1.Value.1", &wanted)];
        let found = cloud.all(kind.look, &fields, kind.list)?.into_iter();
        // A disk that is deleted while it is being copied is still there for a long time.
        let found = found.filter(|one| one["status"] != "deleting");
        let found = found.filter_map(|one| {
            let id = one[kind.id].as_str()?.to_string();
            Some((id, tag(&one, "Name").to_string()))
        });
        Ok(found.collect())
    }

    /// The only one of a kind that has a name.
    pub(super) fn known(cloud: &Aws, kind: &Kind, name: &str) -> Result<Option<String>> {
        let mut found = Self::named(cloud, kind, name)?.into_iter();
        Ok(found.find(|(_, own)| own == name).map(|(id, _)| id))
    }

    pub(super) fn stop_all(cloud: &Aws, names: &[&str]) -> Result<()> {
        for name in names {
            let machine = Self::find(cloud, name)?;
            match machine.state.as_str() {
                "stopped" | "stopping" => {}
                "pending" => {
                    Self::wait(cloud, &[name], &["running", "stopped"])?;
                    cloud.machines("StopInstances", &[("InstanceId.1", &machine.id)])?;
                }
                _ => drop(cloud.machines("StopInstances", &[("InstanceId.1", &machine.id)])?),
            }
        }
        Self::wait(cloud, names, &["stopped"])?;
        for name in names {
            Self::release_addresses(cloud, name, |own| own == *name)?;
        }
        Ok(())
    }

    /// Deletes a machine, with its disks.
    pub(super) fn terminate(cloud: &Aws, machine: &Machine) -> Result<()> {
        Self::wait_copies(cloud, &machine.name)?;
        let fields = [("InstanceId.1", machine.id.as_str())];
        gone(cloud.machines("TerminateInstances", &fields))
    }

    /// Everything that a lab has, with the machines that are left.
    pub(super) fn remove_all(cloud: &Aws, prefix: &str) -> Result<()> {
        until(|| {
            let left = Self::machines(cloud, prefix)?;
            for machine in left.iter().filter(|left| left.state != "shutting-down") {
                Self::terminate(cloud, machine)?;
            }
            Ok(match left.first() {
                None => Ok(()),
                Some(machine) => Err(format!("{}: {}", machine.name, machine.state)),
            })
        })?;
        Self::release_addresses(cloud, prefix, |_| true)?;
        // Each one goes before what it depends on.
        for (kind, action, field) in [
            (CARD, "DeleteNetworkInterface", "NetworkInterfaceId"),
            (VOLUME, "DeleteVolume", "VolumeId"),
            (COPY, "DeleteSnapshot", "SnapshotId"),
            (GROUP, "DeleteSecurityGroup", "GroupId"),
            (PART, "DeleteSubnet", "SubnetId"),
        ] {
            for (id, _) in Self::named(cloud, &kind, prefix)? {
                gone(cloud.machines(action, &[(field, &id)]))?;
            }
        }
        let networks = Self::named(cloud, &NETWORK, prefix)?;
        for (door, _) in Self::named(cloud, &DOOR, prefix)? {
            for (network, _) in &networks {
                let fields = [("InternetGatewayId", door.as_str()), ("VpcId", network)];
                match cloud.machines("DetachInternetGateway", &fields) {
                    Err(error) if error.detail.contains("Gateway.NotAttached") => {}
                    result => gone(result)?,
                }
            }
            gone(cloud.machines("DeleteInternetGateway", &[("InternetGatewayId", &door)]))?;
        }
        for (network, _) in networks {
            gone(cloud.machines("DeleteVpc", &[("VpcId", &network)]))?;
        }
        Ok(())
    }
}
