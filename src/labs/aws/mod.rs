//! Machines in the account of the learner in the cloud of Amazon. Each lab has a network of its own,
//! apart from everything else in the account. Everything has the name of the lab since the request that
//! makes it, so whatever happens there is a way to find it and to delete it.

mod disks;
mod network;
mod prices;
mod provider;
mod requests;
mod roles;
mod sizes;
mod space;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::cloud::Way;
use super::lab::mark;
use super::provider::Power;
use crate::aws::{Aws, Key};
use crate::connections::Connections;
use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::paths::Paths;
use crate::system::keys::Secret;
use crate::system::package;

pub const NAME: &str = "cloud:aws";
/// How a machine asks the cloud what it has.
const CARDS: &str = include_str!("../../../guest/aws.py");
/// Extension of the file that says which image it is.
const RECORD: &str = "ami";

pub struct Amazon {
    way: Way,
    connections: Arc<Connections>,
    cloud: Mutex<Option<(Value, Arc<Aws>)>>,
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
            way: Way::new(NAME, paths, program),
            connections,
            cloud: Mutex::default(),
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

    /// Takes the terminal of the learner to a port of a machine, until one of them ends.
    pub fn enter(&self, machine: &str, port: u32) -> Result<()> {
        self.way.enter(machine, port, || self.admit_again(machine))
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
const NAMELESS: &str = "without an identifier";
