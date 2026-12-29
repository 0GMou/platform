//! Deletes what the tests have left in the real accounts, of which `common/accounts.rs` speaks: a test
//! that fails or that is closed leaves it there, and it goes on costing. It asks the clouds by itself,
//! without what the application uses to delete a lab, which is what the tests look at. The labs of the
//! applications of this computer are not touched.
//! `REAL_ACCOUNTS=<folder> cargo test --test leftovers -- --ignored --nocapture`.

mod common;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::aws::{Aws, IDENTITIES, tag};
use platform::error::Result;
use platform::labs::{aws, oci};
use platform::oci::{CORE, Oci};
use serde_json::Value;
use standard::certification::list;

use common::accounts::{self, MARK};

/// A machine that is still being made is not deleted at once, and what it uses waits for it.
const LIMIT: Duration = Duration::from_secs(20 * 60);
const PAUSE: Duration = Duration::from_secs(5);

/// Something that a test has left: what it is, its identifier and its name.
type Left = (String, String, String);

/// Deletes again what there is until there is nothing.
fn clean(look: impl Fn() -> Vec<Left>, delete: impl Fn(&Left) -> Result<()>) {
    let start = Instant::now();
    let mut said = HashSet::new();
    loop {
        let left = look();
        if left.is_empty() {
            return;
        }
        assert!(start.elapsed() < LIMIT, "{left:#?}");
        for one in left {
            let (kind, id, name) = &one;
            let failure = delete(&one).err().map(|error| error.detail);
            // The same is only said once, although it is tried many times.
            if said.insert((id.clone(), failure.clone())) {
                println!(
                    "{kind} {name} {id}: {}",
                    failure.unwrap_or("deleted".into())
                );
            }
        }
        thread::sleep(PAUSE);
    }
}

/// Whether the name of something is that of a lab of a test.
fn is_ours(name: &str, others: &HashSet<String>) -> bool {
    let rest = name.strip_prefix(common::identifier());
    let rest = rest.and_then(|rest| rest.strip_prefix('-'));
    let lab = rest.and_then(|rest| rest.split_once('-'));
    lab.is_some_and(|(lab, _)| lab.len() == 8 && !others.contains(lab))
}

/// Each kind of Amazon after those that need it: how to look at it, how to delete it and its identifier.
const AMAZON: [(&str, &str, &str, &str); 9] = [
    (
        "DescribeInstances",
        "reservationSet",
        "TerminateInstances",
        "InstanceId",
    ),
    (
        "DescribeAddresses",
        "addressesSet",
        "ReleaseAddress",
        "AllocationId",
    ),
    (
        "DescribeNetworkInterfaces",
        "networkInterfaceSet",
        "DeleteNetworkInterface",
        "NetworkInterfaceId",
    ),
    ("DescribeVolumes", "volumeSet", "DeleteVolume", "VolumeId"),
    (
        "DescribeSnapshots",
        "snapshotSet",
        "DeleteSnapshot",
        "SnapshotId",
    ),
    ("DescribeSubnets", "subnetSet", "DeleteSubnet", "SubnetId"),
    (
        "DescribeSecurityGroups",
        "securityGroupInfo",
        "DeleteSecurityGroup",
        "GroupId",
    ),
    (
        "DescribeInternetGateways",
        "internetGatewaySet",
        "DeleteInternetGateway",
        "InternetGatewayId",
    ),
    ("DescribeVpcs", "vpcSet", "DeleteVpc", "VpcId"),
];

/// What the lab of a test that stopped halfway has written that it had made. An exercise gives it any
/// name.
fn written() -> HashSet<String> {
    let tests = fs::read_dir(env!("CARGO_TARGET_TMPDIR"))
        .into_iter()
        .flatten();
    let labs = tests.flatten().map(|test| test.path().join("app/labs"));
    let labs = labs.flat_map(|labs| fs::read_dir(labs).into_iter().flatten().flatten());
    let spaces = labs.filter_map(|lab| fs::read(lab.path().join("space.json")).ok());
    let spaces = spaces.filter_map(|space| serde_json::from_slice::<Value>(&space).ok());
    let own = spaces.flat_map(|space| list(&space["own"]).to_vec());
    own.filter_map(|one| Some(one[1].as_str()?.to_string()))
        .collect()
}

fn in_amazon(cloud: &Aws, others: &HashSet<String>) -> Vec<Left> {
    let written = written();
    let is_marked = |one: &Value| list(&one["tagSet"]).iter().any(|tag| tag["key"] == MARK);
    let is_test = |one: &Value| is_ours(tag(one, "Name"), others) || is_marked(one);
    let networks = cloud.all("DescribeVpcs", &[], "vpcSet").unwrap();
    let is_own = |one: &&Value| is_test(one) || written.contains(one["vpcId"].as_str().unwrap());
    let networks: Vec<_> = networks.iter().filter(is_own).collect();
    // What a learner makes in the network of a test has any name, or none.
    let is_inside = |one: &Value| networks.iter().any(|own| own["vpcId"] == one["vpcId"]);
    let mut left = Vec::new();
    for (look, name, delete, id) in AMAZON {
        // The copies and the images that others share are not of the account.
        let own: &[_] = match look {
            "DescribeSnapshots" => &[("Owner.1", "self")],
            _ => &[],
        };
        let found = cloud.all(look, own, name).unwrap().into_iter();
        let found = found.flat_map(|one| match look {
            "DescribeInstances" => list(&one["instancesSet"]).to_vec(),
            _ => vec![one],
        });
        for one in found {
            let is_gone =
                one["instanceState"]["name"] == "terminated" || one["status"] == "deleting";
            let is_fixed = one["groupName"] == "default";
            let is_wanted = is_test(&one) || (one["vpcId"].is_string() && is_inside(&one));
            if is_wanted && !is_gone && !is_fixed {
                let field = format!("{}{}", id[..1].to_lowercase(), &id[1..]);
                let id = one[field].as_str().unwrap().to_string();
                left.push((delete.to_string(), id, tag(&one, "Name").to_string()));
            }
        }
    }
    let roles = cloud.ask(IDENTITIES, "ListRoles", &[("MaxItems", "1000")]);
    for role in list(&roles.unwrap()["ListRolesResult"]["Roles"]) {
        let name = role["RoleName"].as_str().unwrap();
        if is_ours(name, others) {
            left.push(("DeleteRole".into(), name.into(), name.into()));
        }
    }
    left
}

fn delete_in_amazon(cloud: &Aws, (action, id, _): &Left) -> Result<()> {
    let ask = |action: &str, fields: &[(&str, &str)]| cloud.machines(action, fields).map(drop);
    match action.as_str() {
        "TerminateInstances" => ask(action, &[("InstanceId.1", id)]),
        "ReleaseAddress" => {
            let found = cloud.machines("DescribeAddresses", &[("AllocationId.1", id)])?;
            if let Some(link) = found["addressesSet"][0]["associationId"].as_str() {
                ask("DisassociateAddress", &[("AssociationId", link)])?;
            }
            ask(action, &[("AllocationId", id)])
        }
        "DeleteInternetGateway" => {
            let found =
                cloud.machines("DescribeInternetGateways", &[("InternetGatewayId.1", id)])?;
            for link in list(&found["internetGatewaySet"][0]["attachmentSet"]) {
                let network = link["vpcId"].as_str().unwrap_or_default();
                let fields = [("InternetGatewayId", id.as_str()), ("VpcId", network)];
                ask("DetachInternetGateway", &fields)?;
            }
            ask(action, &[("InternetGatewayId", id)])
        }
        "DeleteRole" => {
            let role = [("RoleName", id.as_str())];
            let found = cloud.ask(IDENTITIES, "ListRolePolicies", &role)?;
            for policy in list(&found["ListRolePoliciesResult"]["PolicyNames"]) {
                let fields = [role[0], ("PolicyName", policy.as_str().unwrap_or_default())];
                cloud.ask(IDENTITIES, "DeleteRolePolicy", &fields)?;
            }
            cloud.ask(IDENTITIES, action, &role).map(drop)
        }
        _ => {
            let field = AMAZON.iter().find(|(_, _, delete, _)| delete == action);
            ask(action, &[(field.unwrap().3, id)])
        }
    }
}

/// Each kind of Oracle after those that need it.
const ORACLE: [&str; 9] = [
    "/instances",
    "/bootVolumeBackups",
    "/volumeBackups",
    "/bootVolumes",
    "/volumes",
    "/subnets",
    "/networkSecurityGroups",
    "/internetGateways",
    "/vcns",
];

fn in_oracle(cloud: &Oci, place: &str, others: &HashSet<String>) -> Vec<Left> {
    let place = [("compartmentId", place)];
    let found = ORACLE.iter().flat_map(|kind| {
        let found = cloud.all(CORE, kind, &place).unwrap().into_iter();
        found.map(move |one| (kind.to_string(), one))
    });
    let left = found.filter_map(|(kind, one)| {
        let text = |name: &str| one[name].as_str().unwrap_or_default().to_string();
        // What Oracle makes by itself for a machine has its name with something behind.
        let is_gone = ["TERMINATED", "DELETED"].contains(&text("lifecycleState").as_str());
        let is_wanted = !is_gone && is_ours(&text("displayName"), others);
        is_wanted.then(|| (kind, text("id"), text("displayName")))
    });
    left.collect()
}

fn delete_in_oracle(cloud: &Oci, (kind, id, _): &Left) -> Result<()> {
    if kind == "/vcns" {
        // The door is in the way out of its network, and it is not deleted while it is there.
        let network = &cloud.get(CORE, &format!("{kind}/{id}"), &[])?;
        let ways = network["defaultRouteTableId"].as_str().unwrap_or_default();
        let without = serde_json::json!({ "routeRules": [] });
        cloud.put(&format!("/routeTables/{ways}"), &without)?;
    }
    cloud.delete(&format!("{kind}/{id}"), &[])
}

/// Deletes the keys that the tests with machines have used. Their folders are next to each other, and
/// begin with the name of the cloud.
fn forget(cloud: &str) {
    let own = || Path::new(env!("CARGO_MANIFEST_DIR")).join("target/tests");
    let one = env::var_os("TEST_FOLDER").map_or_else(own, PathBuf::from);
    let all = fs::read_dir(one.parent().unwrap()).into_iter().flatten();
    for test in all.flatten() {
        if test.file_name().to_string_lossy().starts_with(cloud) {
            accounts::forget(&test.path());
        }
    }
}

#[test]
#[ignore = "needs a real account"]
fn nothing_is_left_in_amazon() {
    let others = accounts::labs_of_others();
    let account = accounts::real(aws::NAME);
    let clouds = account.iter().flat_map(|account| {
        let regions = accounts::regions(account).into_iter();
        regions.map(|region| account.in_region(&region).aws())
    });
    for cloud in clouds {
        clean(
            || in_amazon(&cloud, &others),
            |one| delete_in_amazon(&cloud, one),
        );
        println!("nothing is left in {}", cloud.region);
        // What an exercise makes has only the names that it says, and it could be of the learner.
        for one in cloud.all("DescribeVpcs", &[], "vpcSet").unwrap() {
            if one["isDefault"] != "true" {
                println!("of someone else: {} {}", one["vpcId"], tag(&one, "Name"));
            }
        }
    }
    forget("aws");
}

#[test]
#[ignore = "needs a real account"]
fn nothing_is_left_in_oracle() {
    let others = accounts::labs_of_others();
    if let Some(account) = accounts::real(oci::NAME) {
        let cloud = account.oci();
        let place = account.settings["place"].as_str().unwrap();
        clean(
            || in_oracle(&cloud, place, &others),
            |one| delete_in_oracle(&cloud, one),
        );
        println!("nothing is left in {place}");
    }
    forget("oci");
}
