//! Machines in the account of the learner in the cloud of Amazon. Each lab has a network of its own,
//! apart from everything else in the account. Everything has the name of the lab since the request that
//! makes it, so whatever happens there is a way to find it and to delete it.

mod prices;
mod sizes;
mod space;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};
use standard::certification::list;

use super::lab::{self, host, mark};
use super::provider::{
    Account, Capacity, Channel, Cost, Found, Inventory, Needs, NewMachine, Outside, Power,
    Provider, Stream,
};
use super::{ACCESS_PORT, AGENT_PORT, seed};
use crate::aws::{Aws, Key, gone, is_missing, tag};
use crate::client::{self, Trust};
use crate::connections::Connections;
use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, key};
use crate::system::keys::Secret;
use crate::system::package;
use sizes::Size;

pub const NAME: &str = "cloud:aws";
/// What each machine does first.
const FIRST: &str = include_str!("../../../guest/cloud.py");
/// The most that the cloud admits for it.
const FIRST_LIMIT: usize = 16 * 1024;
/// Extension of the file that says which image it is, and of the one with the address of a machine.
const RECORD: &str = "ami";
const ADDRESS: &str = "address";
/// Time without the application after which a machine turns itself off.
const LEASE: Duration = Duration::from_secs(30 * 60);
const TASK_LIMIT: Duration = Duration::from_secs(20 * 60);
const PAUSE: Duration = Duration::from_secs(2);
const PATIENCE_TO_CONNECT: Duration = Duration::from_secs(5);
/// How often it looks, at most, whether the learner is in another place.
const LOOK: Duration = Duration::from_secs(30);
/// Who tells the address with which the learner goes out.
const MIRROR: &str = "https://checkip.amazonaws.com/";

type Answering = Arc<Mutex<BTreeSet<String>>>;

pub struct Amazon {
    root: PathBuf,
    labs: PathBuf,
    program: PathBuf,
    connections: Arc<Connections>,
    cloud: Mutex<Option<(Value, Arc<Aws>)>>,
    looked: Mutex<Option<Instant>>,
    /// Machines that answered the last time that something was said to them.
    answering: Answering,
    prices: prices::Prices,
}

struct Machine {
    id: String,
    name: String,
    /// As the cloud says it.
    state: String,
    /// Card by which it is reached, and whether it has a public address.
    entrance: Option<String>,
    address: Option<String>,
    size: String,
    facts: Value,
}

impl Machine {
    fn power(&self) -> Power {
        match self.state.as_str() {
            "running" if self.address.is_some() => Power::On,
            "stopped" => Power::Off,
            _ => Power::Moving,
        }
    }
}

fn brand() -> &'static str {
    BRAND["identifier"].as_str().unwrap_or_default()
}

/// Enters with what the learner has written, and returns what to keep.
pub fn try_settings(written: &Value) -> Result<(Value, Secret)> {
    let text = |name: &str| written[name].as_str().unwrap_or_default().trim();
    let is_plain = |text: &str, others: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || others.contains(c))
    };
    for (name, others) in [("id", ""), ("key", "+/="), ("region", "-")] {
        if !is_plain(text(name), others) {
            return Err(Error::new(Code::InvalidRequest, name));
        }
    }
    let mut settings = json!({ "id": text("id"), "region": text("region") });
    let key = Secret::new(text("key"));
    let cloud = enter(&settings, key.clone());
    let (account, _) = cloud.identity()?;
    // It also says whether the region exists and is on in the account.
    cloud.machines("DescribeAvailabilityZones", &[])?;
    settings["account"] = json!(account);
    Ok((settings, key))
}

/// What the key needs to do, to write it in the account. `services` are those of the labs that happen in
/// it.
pub fn policy(services: &BTreeSet<String>) -> Value {
    let allow = |actions: &[&str]| json!({ "Effect": "Allow", "Action": actions, "Resource": "*" });
    let mut all = vec![allow(&["ec2:*", "pricing:GetProducts"])];
    if !services.is_empty() {
        let services = services.iter().map(|service| format!("{service}:*"));
        let services: Vec<_> = services.collect();
        let mut actions: Vec<_> = services.iter().map(String::as_str).collect();
        actions.extend([
            "cloudformation:DescribeType",
            "cloudformation:ListResources",
            "cloudformation:GetResource",
            "cloudformation:DeleteResource",
            "cloudformation:GetResourceRequestStatus",
        ]);
        all.push(allow(&actions));
        // The key of each lab.
        let mut keys = allow(&[
            "iam:CreateRole",
            "iam:PutRolePolicy",
            "iam:DeleteRolePolicy",
            "iam:DeleteRole",
            "sts:AssumeRole",
        ]);
        keys["Resource"] = json!(format!("arn:aws:iam::*:role/{}*", mark()));
        all.push(keys);
        all.push(allow(&["iam:ListRoles"]));
    }
    json!({ "Version": "2012-10-17", "Statement": all })
}

fn enter(settings: &Value, secret: Secret) -> Aws {
    let text = |name: &str| settings[name].as_str().unwrap_or_default();
    let key = Key {
        id: text("id").into(),
        secret,
        session: None,
    };
    Aws::new(key, text("region"), settings["endpoint"].as_str())
}

impl Amazon {
    pub fn new(paths: &Paths, connections: Arc<Connections>) -> Self {
        let own = package::program();
        Amazon::with_program(paths, connections, own)
    }

    pub fn with_program(paths: &Paths, connections: Arc<Connections>, program: PathBuf) -> Self {
        Amazon {
            root: paths.data.parent().unwrap_or(&paths.data).to_path_buf(),
            labs: paths.labs.clone(),
            program,
            connections,
            cloud: Mutex::default(),
            looked: Mutex::default(),
            answering: Answering::default(),
            prices: prices::Prices::default(),
        }
    }

    pub(super) fn cloud(&self) -> Result<Arc<Aws>> {
        let settings = self.connections.settings(NAME);
        let settings = settings.ok_or_else(|| Error::new(Code::NoConnection, NAME))?;
        let mut known = self
            .cloud
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if let Some((used, cloud)) = &*known
            && *used == settings
        {
            return Ok(cloud.clone());
        }
        let cloud = Arc::new(enter(&settings, self.connections.key(NAME)?));
        *known = Some((settings, cloud.clone()));
        Ok(cloud)
    }

    /// Machines whose name begins like this, except those that do not exist anymore.
    fn machines(cloud: &Aws, prefix: &str) -> Result<Vec<Machine>> {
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
    fn image(cloud: &Aws, reference: &str) -> Result<(Value, u64)> {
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

    fn find(cloud: &Aws, name: &str) -> Result<Machine> {
        let mut found = Self::machines(cloud, name)?.into_iter();
        let found = found.find(|machine| machine.name == name);
        found.ok_or_else(|| Error::new(Code::MissingMachine, name))
    }

    /// Waits until some machines are in one of these states.
    fn wait(cloud: &Aws, names: &[&str], states: &[&str]) -> Result<()> {
        until(|| {
            for name in names {
                match Self::find(cloud, name) {
                    Ok(machine) if states.contains(&machine.state.as_str()) => {}
                    Err(error) if error.code == Code::MissingMachine => {}
                    Err(error) => return Err(error),
                    Ok(machine) => return Ok(Err(format!("{name}: {}", machine.state))),
                }
            }
            Ok(Ok(()))
        })
    }

    /// Those of a kind whose name begins like this: the identifier and the name of each one.
    fn named(cloud: &Aws, kind: &Kind, prefix: &str) -> Result<Vec<(String, String)>> {
        let wanted = format!("{prefix}*");
        let fields = [("Filter.1.Name", "tag:Name"), ("Filter.1.Value.1", &wanted)];
        let found = cloud.all(kind.look, &fields, kind.list)?.into_iter();
        let found = found.filter_map(|one| {
            let id = one[kind.id].as_str()?.to_string();
            Some((id, tag(&one, "Name").to_string()))
        });
        Ok(found.collect())
    }

    /// The only one of a kind that has a name.
    fn known(cloud: &Aws, kind: &Kind, name: &str) -> Result<Option<String>> {
        let mut found = Self::named(cloud, kind, name)?.into_iter();
        Ok(found.find(|(_, own)| own == name).map(|(id, _)| id))
    }

    fn folder_of(&self, name: &str) -> Result<PathBuf> {
        lab::folder_of(&self.labs, name)
    }

    /// The network of a lab, with the part by which its machines are reached. It is made the first time.
    /// `range` is that of the first network that it will have.
    fn space(&self, cloud: &Aws, name: &str, range: &str) -> Result<Space> {
        let own = format!("{}{SPACE}", prefix(name));
        let outside = format!("{own}{OUTSIDE}");
        let parts = (
            Self::known(cloud, &NETWORK, &own)?,
            Self::known(cloud, &PART, &own)?,
            Self::known(cloud, &GROUP, &own)?,
            Self::known(cloud, &GROUP, &outside)?,
        );
        if let (Some(network), Some(part), Some(entrance), Some(outside)) = parts {
            return Ok(Space {
                network,
                part,
                entrance,
                outside,
            });
        }
        self.make_space(cloud, &own, range)
    }

    fn make_space(&self, cloud: &Aws, own: &str, range: &str) -> Result<Space> {
        let entrance_range = entrance_range(range);
        let mut fields = vec![("CidrBlock", entrance_range)];
        let tags = tags("vpc", own);
        fields.extend(pairs(&tags));
        let network = cloud.machines("CreateVpc", &fields)?;
        let network = id(&network["vpc"]["vpcId"])?;
        until(|| {
            let found = cloud.machines("DescribeVpcs", &[("VpcId.1", &network)]);
            Ok(match found {
                Ok(found) if found["vpcSet"][0]["state"] == "available" => Ok(()),
                Err(error) if !is_missing(&error) => return Err(error),
                _ => Err(network.clone()),
            })
        })?;
        // Not even the names lead outside.
        let fields = [
            ("VpcId", network.as_str()),
            ("EnableDnsSupport.Value", "false"),
        ];
        cloud.machines("ModifyVpcAttribute", &fields)?;

        let tags = self::tags("internet-gateway", own);
        let door = cloud.machines("CreateInternetGateway", &pairs(&tags))?;
        let door = id(&door["internetGateway"]["internetGatewayId"])?;
        let fields = [("InternetGatewayId", door.as_str()), ("VpcId", &network)];
        cloud.machines("AttachInternetGateway", &fields)?;
        let fields = [("Filter.1.Name", "vpc-id"), ("Filter.1.Value.1", &network)];
        let ways = cloud.machines("DescribeRouteTables", &fields)?;
        let way = id(&ways["routeTableSet"][0]["routeTableId"])?;
        let fields = [
            ("RouteTableId", way.as_str()),
            ("DestinationCidrBlock", "0.0.0.0/0"),
            ("GatewayId", &door),
        ];
        cloud.machines("CreateRoute", &fields)?;

        let zone = Self::zone(cloud)?;
        let part = make_part(cloud, own, &network, entrance_range, &zone)?;
        let entrance = make_group(cloud, own, &network)?;
        close(cloud, &entrance)?;
        // Those that go to the internet also have this one, which lets everything out.
        let outside = make_group(cloud, &format!("{own}{OUTSIDE}"), &network)?;
        let space = Space {
            network,
            part,
            entrance,
            outside,
        };
        Self::admit(cloud, &space.entrance)?;
        Ok(space)
    }

    /// A part of the region that has the machines that are used.
    fn zone(cloud: &Aws) -> Result<String> {
        let fields = [
            ("LocationType", "availability-zone"),
            ("Filter.1.Name", "instance-type"),
            ("Filter.1.Value.1", sizes::ALL[0].name),
        ];
        let found = cloud.all(
            "DescribeInstanceTypeOfferings",
            &fields,
            "instanceTypeOfferingSet",
        )?;
        let mut zones: Vec<_> = found
            .iter()
            .filter_map(|one| one["location"].as_str())
            .collect();
        zones.sort_unstable();
        let first = zones
            .first()
            .ok_or_else(|| Error::new(Code::Cloud, sizes::ALL[0].name))?;
        Ok((*first).to_string())
    }

    /// Lets the learner in from where they are now, and nobody else.
    fn admit(cloud: &Aws, group: &str) -> Result<()> {
        let wanted = format!("{}/32", own_address(cloud)?);
        let found = cloud.machines("DescribeSecurityGroups", &[("GroupId.1", group)])?;
        let rules = list(&found["securityGroupInfo"][0]["ipPermissions"]);
        let ranges = rules.iter().flat_map(|rule| {
            let port = rule["fromPort"].as_str().unwrap_or_default();
            let ranges = list(&rule["ipRanges"]).iter();
            ranges.map(move |range| (port, range["cidrIp"].as_str().unwrap_or_default()))
        });
        let known: Vec<_> = ranges.collect();
        let ports = [AGENT_PORT.to_string(), ACCESS_PORT.to_string()];
        let rule = |port: &str, range: &str| {
            [
                ("GroupId".to_string(), group.to_string()),
                ("IpPermissions.1.IpProtocol".into(), "tcp".into()),
                ("IpPermissions.1.FromPort".into(), port.to_string()),
                ("IpPermissions.1.ToPort".into(), port.to_string()),
                (
                    "IpPermissions.1.IpRanges.1.CidrIp".into(),
                    range.to_string(),
                ),
            ]
        };
        for (port, range) in &known {
            if *range != wanted {
                gone(cloud.machines("RevokeSecurityGroupIngress", &pairs(&rule(port, range))))?;
            }
        }
        for port in &ports {
            if !known.contains(&(port, &wanted)) {
                cloud.machines(
                    "AuthorizeSecurityGroupIngress",
                    &pairs(&rule(port, &wanted)),
                )?;
            }
        }
        Ok(())
    }

    /// The learner can have moved to another place, or have received another address.
    fn admit_again(&self, name: &str) -> Result<()> {
        let mut looked = self
            .looked
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if looked.is_some_and(|looked| looked.elapsed() < LOOK) {
            return Ok(());
        }
        *looked = Some(Instant::now());
        drop(looked);
        let cloud = self.cloud()?;
        match Self::known(&cloud, &GROUP, &format!("{}{SPACE}", prefix(name)))? {
            Some(group) => Self::admit(&cloud, &group),
            None => Ok(()),
        }
    }

    /// Gives a machine an address in which the learner can reach it, and writes it down.
    fn give_address(&self, cloud: &Aws, machine: &Machine) -> Result<()> {
        let entrance = machine.entrance.as_deref();
        let entrance = entrance.ok_or_else(|| Error::new(Code::Cloud, &machine.name))?;
        let folder = self.folder_of(&machine.name)?;
        let write = |address: &str| {
            let file = folder.join(format!("{}.{ADDRESS}", machine.name));
            crate::paths::write_whole(&file, address.as_bytes())
        };
        if let Some(address) = &machine.address {
            return Ok(write(address)?);
        }
        let (given, address) = Self::take_address(cloud, &machine.name)?;
        // A machine that already has it is not given one again, so nothing else would write it down.
        write(&address)?;
        let fields = [
            ("AllocationId", given.as_str()),
            ("NetworkInterfaceId", entrance),
        ];
        cloud.machines("AssociateAddress", &fields).map(drop)
    }

    /// An address for a machine. One that was asked for and never used is not paid twice.
    fn take_address(cloud: &Aws, name: &str) -> Result<(String, String)> {
        let of = |found: &Value| Ok((id(&found["allocationId"])?, id(&found["publicIp"])?));
        let fields = [("Filter.1.Name", "tag:Name"), ("Filter.1.Value.1", name)];
        let known = cloud.all(ADDRESSES.look, &fields, ADDRESSES.list)?;
        if let Some(known) = known.first() {
            return of(known);
        }
        let tags = tags("elastic-ip", name);
        let mut fields = vec![("Domain", "vpc")];
        fields.extend(pairs(&tags));
        of(&cloud.machines("AllocateAddress", &fields)?)
    }

    fn release_addresses(cloud: &Aws, name: &str, is_wanted: impl Fn(&str) -> bool) -> Result<()> {
        for (id, name) in Self::named(cloud, &ADDRESSES, name)? {
            if !is_wanted(&name) {
                continue;
            }
            let found = cloud.machines("DescribeAddresses", &[("AllocationId.1", &id)]);
            let found = match found {
                Err(error) if is_missing(&error) => continue,
                found => found?,
            };
            if let Some(association) = found["addressesSet"][0]["associationId"].as_str() {
                let fields = [("AssociationId", association)];
                gone(cloud.machines("DisassociateAddress", &fields))?;
            }
            gone(cloud.machines("ReleaseAddress", &[("AllocationId", &id)]))?;
        }
        Ok(())
    }

    fn stop_all(cloud: &Aws, names: &[&str]) -> Result<()> {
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

    /// Volumes of a machine, with the place of each one.
    fn disks(machine: &Machine) -> BTreeMap<String, String> {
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

    fn point_file(&self, machine: &str, point: &str) -> Result<PathBuf> {
        Ok(self
            .folder_of(machine)?
            .join(format!("{machine}.{point}.point")))
    }

    /// Puts in a machine that is off new disks, as they were in a point.
    fn replace_disks(&self, cloud: &Aws, machine: &Machine, point: &str) -> Result<()> {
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
        // Also those that another try could have left.
        let is_new = |id: &str| new.iter().any(|(_, volume)| volume == id);
        for (id, name) in Self::named(cloud, &VOLUME, &machine.name)? {
            if name == machine.name && !is_new(&id) {
                gone(cloud.machines("DeleteVolume", &[("VolumeId", &id)]))?;
            }
        }
        Ok(())
    }

    fn address_of(&self, machine: &str) -> Result<String> {
        let file = self
            .folder_of(machine)?
            .join(format!("{machine}.{ADDRESS}"));
        let silent = |_| Error::new(Code::NoAnswer, machine);
        fs::read_to_string(file).map_err(silent)
    }

    fn reach(&self, machine: &str, port: u32) -> Result<TcpStream> {
        let silent = |error: &dyn std::fmt::Display| {
            Error::new(Code::NoAnswer, format!("{machine}: {error}"))
        };
        let address = format!("{}:{port}", self.address_of(machine)?);
        let address: SocketAddr = address.parse().map_err(|error| silent(&error))?;
        TcpStream::connect_timeout(&address, PATIENCE_TO_CONNECT).map_err(|error| {
            // Nobody says no: the way is closed for this address.
            if error.kind() == io::ErrorKind::TimedOut {
                let _ = self.admit_again(machine);
            }
            silent(&error)
        })
    }

    /// Takes the terminal of the learner to a port of a machine, until one of them ends.
    pub fn enter(&self, machine: &str, port: u32) -> Result<()> {
        let stream = self.reach(machine, port)?;
        let mut sending = stream.try_clone()?;
        thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut sending);
            let _ = sending.shutdown(Shutdown::Write);
        });
        let (mut stream, mut output) = (stream, io::stdout().lock());
        let mut chunk = vec![0; 64 * 1024];
        loop {
            match stream.read(&mut chunk)? {
                0 => return Ok(()),
                size => output
                    .write_all(&chunk[..size])
                    .and_then(|()| output.flush())?,
            }
        }
    }
}

/// Something that is asked for by its name.
struct Kind {
    look: &'static str,
    list: &'static str,
    id: &'static str,
}

const fn kind(look: &'static str, list: &'static str, id: &'static str) -> Kind {
    Kind { look, list, id }
}

const NETWORK: Kind = kind("DescribeVpcs", "vpcSet", "vpcId");
const PART: Kind = kind("DescribeSubnets", "subnetSet", "subnetId");
const GROUP: Kind = kind("DescribeSecurityGroups", "securityGroupInfo", "groupId");
const DOOR: Kind = kind(
    "DescribeInternetGateways",
    "internetGatewaySet",
    "internetGatewayId",
);
const ADDRESSES: Kind = kind("DescribeAddresses", "addressesSet", "allocationId");
const CARD: Kind = kind(
    "DescribeNetworkInterfaces",
    "networkInterfaceSet",
    "networkInterfaceId",
);
const VOLUME: Kind = kind("DescribeVolumes", "volumeSet", "volumeId");
const COPY: Kind = kind("DescribeSnapshots", "snapshotSet", "snapshotId");
/// Everything that a lab can have, besides its machines.
const KINDS: [Kind; 8] = [NETWORK, PART, GROUP, DOOR, ADDRESSES, CARD, VOLUME, COPY];

/// Name of what all the machines of a lab share. No identifier of a certification has this character.
const SPACE: &str = "_space";
const OUTSIDE: &str = "_outside";

/// What the machines of a lab share.
struct Space {
    network: String,
    /// The part of the network by which they are reached.
    part: String,
    entrance: String,
    outside: String,
}

/// Start of the names of a lab, by the name of something of it.
fn prefix(name: &str) -> String {
    let id = name.strip_prefix(&mark()).unwrap_or(name);
    format!("{}{}-", mark(), id.split('-').next().unwrap_or_default())
}

/// A range that no certification needs, of the same kind as the one of a lab: the cloud does not mix
/// them in a network.
fn entrance_range(range: &str) -> &'static str {
    match range.split('.').next() {
        Some("172") => "172.31.255.240/28",
        Some("192") => "192.168.255.240/28",
        _ => "10.255.255.240/28",
    }
}

/// Asks again until something is as it should. What it says meanwhile is how it is now.
fn until(look: impl Fn() -> Result<std::result::Result<(), String>>) -> Result<()> {
    let start = Instant::now();
    loop {
        match look()? {
            Ok(()) => return Ok(()),
            Err(now) if start.elapsed() > TASK_LIMIT => return Err(Error::new(Code::Cloud, now)),
            Err(_) => thread::sleep(PAUSE),
        }
    }
}

fn id(value: &Value) -> Result<String> {
    let id = value.as_str().map(str::to_string);
    id.ok_or_else(|| Error::new(Code::Cloud, "without an identifier"))
}

/// The name of something, to say it in the same request that makes it.
fn tags(kind: &str, name: &str) -> Vec<(String, String)> {
    numbered_tags(1, kind, name)
}

fn numbered_tags(number: usize, kind: &str, name: &str) -> Vec<(String, String)> {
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

fn pairs(fields: &[(String, String)]) -> Vec<(&str, &str)> {
    let fields = fields.iter();
    fields
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

fn make_part(cloud: &Aws, name: &str, network: &str, range: &str, zone: &str) -> Result<String> {
    let tags = tags("subnet", name);
    let mut fields = vec![
        ("VpcId", network),
        ("CidrBlock", range),
        ("AvailabilityZone", zone),
    ];
    fields.extend(pairs(&tags));
    id(&cloud.machines("CreateSubnet", &fields)?["subnet"]["subnetId"])
}

fn make_group(cloud: &Aws, name: &str, network: &str) -> Result<String> {
    let tags = tags("security-group", name);
    let mut fields = vec![
        ("VpcId", network),
        ("GroupName", name),
        ("GroupDescription", name),
    ];
    fields.extend(pairs(&tags));
    id(&cloud.machines("CreateSecurityGroup", &fields)?["groupId"])
}

/// Takes away the rule with which every new group lets everything out.
fn close(cloud: &Aws, group: &str) -> Result<()> {
    let fields = [
        ("GroupId", group),
        ("IpPermissions.1.IpProtocol", "-1"),
        ("IpPermissions.1.IpRanges.1.CidrIp", "0.0.0.0/0"),
    ];
    cloud
        .machines("RevokeSecurityGroupEgress", &fields)
        .map(drop)
}

/// The address with which the learner goes out to the internet.
fn own_address(cloud: &Aws) -> Result<String> {
    if cloud.is_simulated() {
        return Ok("203.0.113.1".into());
    }
    let unreachable = |error| Error::new(Code::Unreachable, format!("{MIRROR}: {error}"));
    let answer = client::agent(&Trust::System, Duration::from_secs(20))
        .get(MIRROR)
        .call();
    let said = answer.and_then(|mut answer| answer.body_mut().read_to_string());
    let said = said.map_err(unreachable)?;
    let address: std::result::Result<std::net::Ipv4Addr, _> = said.trim().parse();
    let address = address.map_err(|error| Error::new(Code::Unreachable, error))?;
    Ok(address.to_string())
}

/// What a machine runs first, which takes to it what the others read from a disc.
fn first(new: &NewMachine) -> Result<String> {
    let files = new.files.iter();
    let files = files.map(|(name, content)| (name.to_string(), json!(STANDARD.encode(content))));
    let files: serde_json::Map<_, _> = files.collect();
    let written = |hardware: &str| {
        let pairs = hardware.as_bytes().chunks(2).map(String::from_utf8_lossy);
        pairs.collect::<Vec<_>>().join(":").to_lowercase()
    };
    let cards = new.cards.iter();
    let cards = cards.map(|card| {
        (
            host(card.address).to_string(),
            json!(written(card.hardware)),
        )
    });
    let cards: serde_json::Map<_, _> = cards.collect();
    let script = FIRST
        .replace("@files@", &Value::Object(files).to_string())
        .replace("@cards@", &Value::Object(cards).to_string())
        .replace("@agent@", &seed::agent_unit())
        .replace("@access@", &written(new.internet.unwrap_or(seed::ENTRANCE)));
    let mut packed = GzEncoder::new(Vec::new(), Compression::best());
    // The first line makes it run before anything else is done with the machine.
    packed.write_all(b"#cloud-boothook\n")?;
    packed.write_all(script.as_bytes())?;
    let packed = packed.finish()?;
    if packed.len() > FIRST_LIMIT {
        return Err(Error::new(Code::Cloud, format!("{} bytes", packed.len())));
    }
    Ok(STANDARD.encode(packed))
}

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

    fn check(&self) -> Result<()> {
        self.cloud()?.identity().map(drop)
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

    fn import(
        &self,
        disk: &Path,
        _: &Path,
        _: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        Err(Error::new(Code::NotSupported, disk.display()))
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
        fs::write(&target, kept.to_string())?;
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

    fn create_network(&self, name: &str, range: &str) -> Result<()> {
        let cloud = self.cloud()?;
        let space = self.space(&cloud, name, range)?;
        let fields = [("VpcId", space.network.as_str()), ("CidrBlock", range)];
        cloud.machines("AssociateVpcCidrBlock", &fields)?;
        let found = cloud.machines("DescribeSubnets", &[("SubnetId.1", &space.part)])?;
        let zone = id(&found["subnetSet"][0]["availabilityZone"])?;
        until(|| {
            let found = cloud.machines("DescribeVpcs", &[("VpcId.1", &space.network)])?;
            let ranges = list(&found["vpcSet"][0]["cidrBlockAssociationSet"]);
            let mut ready = ranges.iter().filter(|own| own["cidrBlock"] == range);
            Ok(
                match ready.any(|own| own["cidrBlockState"]["state"] == "associated") {
                    true => Ok(()),
                    false => Err(range.to_string()),
                },
            )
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
        let range = new.cards.first().map_or("", |card| card.address);
        let space = self.space(&cloud, new.name, range)?;
        let size = Size::that_fits(new.memory_mib, new.processors, new.cards.len() as u64 + 1)?;
        let base: Value = serde_json::from_slice(&fs::read(new.base)?)?;
        let text = |name: &str| base[name].as_str().unwrap_or_default().to_string();
        // Asked again, it is the same machine and not another one.
        let once = key(&[new.name]);
        let mut fields: Vec<(String, String)> = [
            ("ImageId", text("image").as_str()),
            ("InstanceType", size.name),
            ("MinCount", "1"),
            ("MaxCount", "1"),
            ("ClientToken", &once),
            ("UserData", &first(new)?),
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
        let extra = new.extra_disks_gib.iter().enumerate();
        let extra = extra.map(|(index, size)| {
            let letter = (b'f' + index as u8) as char;
            (format!("/dev/sd{letter}"), *size)
        });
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
            let found = Self::known(&cloud, kind, network)?;
            found.ok_or_else(|| Error::new(Code::Cloud, network))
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
        Ok(new.name.to_string())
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
            silent: Vec::new(),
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
            fs::write(self.point_file(name, point)?, json!(copies).to_string())?;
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
                let fields = [("InstanceId.1", found.id.as_str())];
                gone(cloud.machines("TerminateInstances", &fields))?;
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
            let left = Self::machines(&cloud, prefix)?;
            Ok(match left.first() {
                None => Ok(()),
                Some(machine) => Err(format!("{}: {}", machine.name, machine.state)),
            })
        })?;
        Self::release_addresses(&cloud, prefix, |_| true)?;
        // Each one goes before what it depends on.
        for (kind, action, field) in [
            (CARD, "DeleteNetworkInterface", "NetworkInterfaceId"),
            (VOLUME, "DeleteVolume", "VolumeId"),
            (COPY, "DeleteSnapshot", "SnapshotId"),
            (GROUP, "DeleteSecurityGroup", "GroupId"),
            (PART, "DeleteSubnet", "SubnetId"),
        ] {
            for (id, _) in Self::named(&cloud, &kind, prefix)? {
                gone(cloud.machines(action, &[(field, &id)]))?;
            }
        }
        let networks = Self::named(&cloud, &NETWORK, prefix)?;
        for (door, _) in Self::named(&cloud, &DOOR, prefix)? {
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
        let is_off =
            |name: &str| Self::find(&cloud, name).is_ok_and(|machine| machine.state == "stopped");
        Self::release_addresses(&cloud, prefix, is_off)
    }

    fn connect(&self, name: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>> {
        // The tool of SSH does not say why it does not enter. But whoever opens many connections
        // without entering by them is left out for a while by the machine itself.
        let is_known = answers(&self.answering).contains(name);
        if !is_known {
            drop(self.reach(name, port)?);
        }
        let folder = self.folder_of(name)?;
        let option =
            |name: &str, value: &Path| format!("{name}=\"{}\"", value.display()).replace('\\', "/");
        let mut command = Command::new(super::keys::client());
        command
            .args(["-T", "-F", if cfg!(windows) { "NUL" } else { "/dev/null" }])
            .args(["-p", &port.to_string()])
            .args(["-o", &option("IdentityFile", &folder.join("learner"))])
            .args([
                "-o",
                &option("UserKnownHostsFile", &folder.join("known_hosts")),
            ])
            .args(["-o", "HostKeyAlias=lab", "-o", "StrictHostKeyChecking=yes"])
            .args(["-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes"])
            .args(["-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15"])
            .arg(format!("root@{}", self.address_of(name)?))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            super::hyperv::WITHOUT_WINDOW,
        );
        let missing = |error| Error::new(Code::NoAccessTool, error);
        let mut child = command.spawn().map_err(missing)?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let child = Arc::new(Mutex::new(child));
        let watched = Arc::downgrade(&child);
        thread::spawn(move || {
            thread::sleep(wait);
            if let Some(child) = watched.upgrade() {
                let _ = child.lock().map(|mut child| child.kill());
            }
        });
        Ok(Box::new(Conversation {
            child,
            input: input.ok_or(Code::NoAnswer)?,
            output: output.ok_or(Code::NoAnswer)?,
            machine: name.to_string(),
            answering: self.answering.clone(),
        }))
    }

    fn proxy(&self, machine: &str, port: u32) -> String {
        super::enter_command(&self.program, &self.root, NAME, machine, port)
    }

    fn channel(&self) -> Channel {
        Channel::Entrance
    }

    fn lease(&self) -> Option<Duration> {
        Some(LEASE)
    }

    fn outside(&self, _: &str) -> Option<Outside> {
        // The machine changes these for the ones that the cloud has given it.
        Some(Outside {
            address: [192, 0, 2, 1],
            size: 32,
            router: [192, 0, 2, 2],
            names: [[9, 9, 9, 9], [1, 1, 1, 1]],
        })
    }
}

/// What is said with a machine by means of the client of SSH.
struct Conversation {
    child: Arc<Mutex<Child>>,
    input: ChildStdin,
    output: ChildStdout,
    machine: String,
    answering: Answering,
}

fn answers(answering: &Answering) -> MutexGuard<'_, BTreeSet<String>> {
    answering
        .lock()
        .unwrap_or_else(|broken| broken.into_inner())
}

impl Read for Conversation {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        let size = self.output.read(target)?;
        let mut answering = answers(&self.answering);
        match size {
            0 => answering.remove(&self.machine),
            _ => answering.insert(self.machine.clone()),
        };
        Ok(size)
    }
}

impl Write for Conversation {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.input.write(content).inspect_err(|_| {
            answers(&self.answering).remove(&self.machine);
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.input.flush()
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}
