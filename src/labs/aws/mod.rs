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
use std::sync::Arc;

use serde_json::{Value, json};

use super::cloud::Way;
use super::lab::mark;
use super::provider::Power;
use crate::aws::{Aws, BALANCE, Key};
use crate::connections::{Connections, Entered};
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
    cloud: Entered<Aws>,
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

/// Name that the policy of the key has to have in the account: it is also the limit of the keys that the
/// application makes for the labs.
pub fn policy_name() -> &'static str {
    brand()
}

/// What makes something new, or changes what cannot have a name of its own.
const MAKES: [&str; 17] = [
    "AllocateAddress",
    "AssociateAddress",
    "AssociateVpcCidrBlock",
    "AttachInternetGateway",
    "AuthorizeSecurityGroupEgress",
    "AuthorizeSecurityGroupIngress",
    "CreateInternetGateway",
    "CreateRoute",
    "CreateSecurityGroup",
    "CreateSnapshots",
    "CreateSubnet",
    "CreateVolume",
    "CreateVpc",
    "DisassociateAddress",
    "ModifyVpcAttribute",
    "RevokeSecurityGroupEgress",
    "RevokeSecurityGroupIngress",
];
/// What stops, changes or deletes something that is already there. Only what has the name of a lab.
const CHANGES: [&str; 16] = [
    "AttachVolume",
    "DeleteInternetGateway",
    "DeleteNetworkInterface",
    "DeleteSecurityGroup",
    "DeleteSnapshot",
    "DeleteSubnet",
    "DeleteVolume",
    "DeleteVpc",
    "DetachInternetGateway",
    "DetachVolume",
    "ModifyInstanceAttribute",
    "ModifyInstanceMetadataOptions",
    "ReleaseAddress",
    "StartInstances",
    "StopInstances",
    "TerminateInstances",
];

/// What the key needs to do, to write it in the account. `services` are those of the labs that happen in
/// it. Whoever stole the key could do little more than what the application does, and only in `region`.
pub fn policy(services: &BTreeSet<String>, region: &str) -> Value {
    let here = json!({ "aws:RequestedRegion": region });
    let allow = |actions: Value, resource: &str| json!({ "Effect": "Allow", "Action": actions, "Resource": resource });
    let own = |actions: &[&str]| -> Value {
        actions
            .iter()
            .map(|action| format!("ec2:{action}"))
            .collect()
    };
    let machines = "arn:aws:ec2:*:*:instance/*";
    let sizes: Vec<_> = sizes::ALL.iter().map(|size| size.name).collect();
    let mut makes = allow(own(&MAKES), "*");
    makes["Condition"] = json!({ "StringEquals": here });
    let mut changes = allow(own(&CHANGES), "*");
    changes["Condition"] = json!({
        "StringEquals": here,
        "StringLike": { "aws:ResourceTag/Name": format!("{}*", mark()) },
    });
    let mut names = allow(own(&["CreateTags"]), "*");
    // Only while making something, so nothing else can be made to look like that of a lab. Giving a name
    // to what is already there also says what it is, so it has to be one of those that make.
    let making = |action: &&&str| action.starts_with("Create") || action.starts_with("Allocate");
    let mut making: Vec<_> = MAKES.iter().filter(making).copied().collect();
    making.push("RunInstances");
    names["Condition"] =
        json!({ "StringEquals": { "aws:RequestedRegion": region, "ec2:CreateAction": making } });
    let mut run = allow(own(&["RunInstances"]), machines);
    run["Condition"] =
        json!({ "StringEquals": { "aws:RequestedRegion": region, "ec2:InstanceType": sizes } });
    let mut rest =
        json!({ "Effect": "Allow", "Action": "ec2:RunInstances", "NotResource": machines });
    rest["Condition"] = json!({ "StringEquals": here });
    let mut all = vec![
        allow(
            json!([
                "ec2:Describe*",
                "freetier:GetAccountPlanState",
                "pricing:GetProducts"
            ]),
            "*",
        ),
        makes,
        changes,
        names,
        run,
        rest,
    ];
    if !services.is_empty() {
        let each = |what: &str| -> Vec<String> {
            let services = services.iter();
            services
                .map(|service| format!("{service}:{what}"))
                .collect()
        };
        // The console shows nothing without looking also at what belongs to no region.
        let looks = ["Describe*", "Get*", "List*"].map(each).concat();
        all.push(allow(json!(looks), "*"));
        let mut actions = each("*");
        let makes = [
            "CreateResource",
            "DeleteResource",
            "DescribeType",
            "GetResource",
            "GetResourceRequestStatus",
            "ListResources",
        ];
        actions.extend(makes.map(|action| format!("cloudformation:{action}")));
        let mut manage = allow(json!(actions), "*");
        manage["Condition"] = json!({ "StringEquals": here });
        all.push(manage);
        // What is paid for years at once.
        let purchases = each("Purchase*");
        all.push(json!({ "Effect": "Deny", "Action": purchases, "Resource": "*" }));
        // The key of each lab, which can never do more than this one.
        let keys = format!("arn:aws:iam::*:role/{}*", mark());
        let mut makes = allow(json!(["iam:CreateRole", "iam:PutRolePolicy"]), &keys);
        let limit = format!("arn:aws:iam::*:policy/{}", policy_name());
        makes["Condition"] = json!({ "ArnLike": { "iam:PermissionsBoundary": limit } });
        all.push(makes);
        let ends = ["iam:DeleteRolePolicy", "iam:DeleteRole", "sts:AssumeRole"];
        all.push(allow(json!(ends), &keys));
        all.push(allow(json!(["iam:ListRoles"]), "*"));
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
            cloud: Entered::default(),
            prices: prices::Prices::default(),
        }
    }

    pub(super) fn cloud(&self) -> Result<Arc<Aws>> {
        self.connections
            .enter(NAME, &self.cloud, |settings, key| Ok(enter(settings, key)))
    }

    /// What is left of the balance that Amazon gives for free, and whether the account can be charged
    /// after it. Not every account has it.
    pub(super) fn left(&self) -> Result<Value> {
        let found = self.cloud()?;
        let found = found.tell(BALANCE, "GetAccountPlanState", &json!({}))?;
        Ok(json!({
            "left": found["accountPlanRemainingCredits"]["amount"],
            "is-free": found["accountPlanType"] == "FREE",
            "is-active": found["accountPlanStatus"] == "ACTIVE",
            "until": found["accountPlanExpirationDate"],
        }))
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

#[cfg(test)]
mod tests {
    use standard::certification::{list, strings};

    use super::*;

    /// What a policy lets do, with the statement that does it.
    fn allowed(policy: &Value) -> Vec<(String, &Value)> {
        let mut all = Vec::new();
        for statement in list(&policy["Statement"]) {
            if statement["Effect"] == "Allow" {
                let one = statement["Action"].as_str();
                let actions = one.into_iter().chain(strings(&statement["Action"]));
                all.extend(actions.map(|action| (action.to_string(), statement)));
            }
        }
        all
    }

    /// Nothing is made nor changed in another region, whoever has the key.
    fn only_changes_here(allowed: &[(String, &Value)]) {
        for (action, statement) in allowed {
            let (service, what) = action.split_once(':').unwrap();
            let only_looks = ["Describe", "Get", "List"]
                .iter()
                .any(|verb| what.starts_with(verb));
            // The identities belong to no region.
            if !only_looks && !["iam", "sts"].contains(&service) {
                let region = &statement["Condition"]["StringEquals"]["aws:RequestedRegion"];
                assert_eq!(region, "eu-west-1", "{action}");
            }
        }
    }

    #[test]
    fn the_key_can_do_what_the_application_asks_and_little_more() {
        let policy = policy(&BTreeSet::new(), "eu-west-1");
        let allowed = allowed(&policy);
        let sources = [
            include_str!("disks.rs"),
            include_str!("network.rs"),
            include_str!("provider.rs"),
            include_str!("requests.rs"),
        ];
        // It is part of the name of a field.
        let is_field = |text: &&str| *text == "DeleteOnTermination";
        let verbs = [
            "Allocate",
            "Associate",
            "Attach",
            "Authorize",
            "Create",
            "Delete",
            "Detach",
            "Disassociate",
            "Modify",
            "Release",
            "Revoke",
            "Run",
            "Start",
            "Stop",
            "Terminate",
        ];
        let texts = sources
            .iter()
            .flat_map(|source| source.split('"').skip(1).step_by(2));
        let is_action = |text: &&str| {
            verbs.iter().any(|verb| {
                text.strip_prefix(verb)
                    .is_some_and(|rest| rest.starts_with(char::is_uppercase))
            }) && text.chars().all(char::is_alphanumeric)
        };
        let asked: BTreeSet<_> = texts
            .filter(|text| is_action(text) && !is_field(text))
            .map(|action| format!("ec2:{action}"))
            .collect();
        assert!(asked.len() > 25, "{asked:?}");
        let changes = allowed.iter().map(|(action, _)| action.clone());
        let changes: BTreeSet<_> = changes
            .filter(|action| !action.ends_with('*') && action.starts_with("ec2:"))
            .collect();
        let mut wanted = asked;
        wanted.insert("ec2:CreateTags".into());
        assert_eq!(changes, wanted);
        only_changes_here(&allowed);
        // If it could name what is already there, it could take it as if it were of a lab, and delete it.
        let (_, names) = &allowed
            .iter()
            .find(|(action, _)| action == "ec2:CreateTags")
            .unwrap();
        let making = strings(&names["Condition"]["StringEquals"]["ec2:CreateAction"]);
        let making: Vec<_> = making.map(|action| format!("ec2:{action}")).collect();
        assert!(!making.is_empty() && making.iter().all(|action| wanted.contains(action)));
        assert!(!making.contains(&"ec2:CreateTags".to_string()));
        for (action, statement) in &allowed {
            let ends = ["ec2:Delete", "ec2:Terminate", "ec2:Stop"];
            if ends.iter().any(|start| action.starts_with(start)) {
                assert!(statement["Condition"].is_object(), "{action}");
            }
        }
    }

    #[test]
    fn the_key_of_a_lab_cannot_do_more_than_the_one_of_the_learner() {
        let services = ["ec2".to_string(), "s3".to_string()].into();
        let policy = policy(&services, "eu-west-1");
        only_changes_here(&allowed(&policy));
        for (action, statement) in allowed(&policy) {
            if ["iam:CreateRole", "iam:PutRolePolicy"].contains(&action.as_str()) {
                let limit = &statement["Condition"]["ArnLike"]["iam:PermissionsBoundary"];
                assert!(
                    limit
                        .as_str()
                        .unwrap()
                        .ends_with(&format!("policy/{}", policy_name()))
                );
            } else if action.starts_with("iam:") || action.starts_with("sts:") {
                let is_harmless = [
                    "iam:ListRoles",
                    "iam:DeleteRole",
                    "iam:DeleteRolePolicy",
                    "sts:AssumeRole",
                ];
                assert!(is_harmless.contains(&action.as_str()), "{action}");
            }
        }
        // The most that the cloud admits, without counting the spaces.
        assert!(policy.to_string().len() < 6144);
    }
}
