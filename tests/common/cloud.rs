//! What the tests with real machines ask to what behaves like the cloud of Amazon.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use std::{env, fs, thread};

use platform::app::App;
use platform::aws::{Aws, Key, tag};
use platform::error::Error;
use platform::labs::aws::{Amazon, NAME};
use platform::labs::environments::Environments;
use platform::paths::Paths;
use platform::system::Own;
use platform::system::keys::Secret;
use serde_json::{Value, json};

#[path = "terminal.rs"]
mod terminal;
pub use terminal::*;

pub const ENVIRONMENT: &str = "aws";
/// What they had in their memory is lost.
pub const SAVED: &str = "Off";
/// Whether what is running goes on where it was.
pub const KEEPS_MEMORY: bool = false;
/// Whether what takes long to prepare can be kept.
pub const KEEPS_LABS: bool = false;
pub const SHARES_INTERNET: bool = true;

const REGION: &str = "eu-west-1";

fn endpoint() -> String {
    env::var("MOTO").expect("MOTO has the address of the server of the tests")
}

fn cloud() -> Aws {
    let key = Key {
        id: "AKIDEXAMPLE".into(),
        secret: Secret::new("secret"),
        session: None,
    };
    Aws::new(key, REGION, Some(&endpoint()))
}

pub fn open(folder: &Path) -> Arc<App> {
    let program = env!("CARGO_BIN_EXE_platform").into();
    let connections = super::common::shared_connections(folder);
    let settings = json!({
        "id": "AKIDEXAMPLE", "region": REGION, "endpoint": endpoint(), "account": "123456789012",
    });
    let saved = connections.save(NAME, settings, &Secret::new("secret"));
    saved.unwrap();
    let paths = Paths::create(folder).unwrap();
    let amazon = Amazon::with_program(&paths, connections.clone(), program);
    let environments = Environments::new(vec![Arc::new(amazon)]);
    let app = App::open_with(folder, environments, connections, Box::new(Own)).unwrap();
    // The program that is opened by itself has also the environments of this computer.
    let preferred = json!({ "environment": NAME });
    app.change_settings(&preferred).unwrap();
    app
}

/// Those that exist, with their names.
fn machines() -> Vec<(String, Value)> {
    let groups = cloud().all("DescribeInstances", &[], "reservationSet");
    let groups = groups.unwrap().into_iter();
    let machines = groups.flat_map(|group| group["instancesSet"].as_array().unwrap().clone());
    let machines = machines.filter(|machine| machine["instanceState"]["name"] != "terminated");
    machines
        .map(|machine| (tag(&machine, "Name").to_string(), machine))
        .collect()
}

/// The state of each machine of the labs of a folder, one in each line.
pub fn states(folder: &Path) -> String {
    let labs = fs::read_dir(folder.join("labs")).into_iter().flatten();
    let labs = labs.flatten().map(|lab| lab.file_name());
    let labs: Vec<_> = labs.map(|lab| lab.to_string_lossy().into_owned()).collect();
    let mut machines = machines();
    machines.retain(|(name, _)| labs.iter().any(|lab| name.contains(lab.as_str())));
    let states =
        machines.iter().map(
            |(_, machine)| match machine["instanceState"]["name"].as_str() {
                Some("stopped") => SAVED,
                _ => "Running",
            },
        );
    states.collect::<Vec<_>>().join("\n")
}

/// Everything in the account that has the name of a lab.
pub fn names() -> Vec<String> {
    let kinds = [
        ("DescribeVolumes", "volumeSet"),
        ("DescribeAddresses", "addressesSet"),
        ("DescribeNetworkInterfaces", "networkInterfaceSet"),
        ("DescribeSecurityGroups", "securityGroupInfo"),
        ("DescribeSubnets", "subnetSet"),
        ("DescribeInternetGateways", "internetGatewaySet"),
        ("DescribeVpcs", "vpcSet"),
        ("DescribeSnapshots", "snapshotSet"),
    ];
    let cloud = cloud();
    let others = kinds.iter().flat_map(|(action, list)| {
        let found = cloud.all(action, &[], list).unwrap().into_iter();
        found.map(|one| tag(&one, "Name").to_string())
    });
    let machines = machines().into_iter().map(|(name, _)| name);
    machines.chain(others).collect()
}

pub fn remove_machine(_: &Path, name: &str) {
    let machines = machines();
    let (_, machine) = machines.iter().find(|(own, _)| own == name).unwrap();
    let id = machine["instanceId"].as_str().unwrap();
    let ask = || cloud().machines("TerminateInstances", &[("InstanceId.1", id)]);
    let is_copying = |error: &Error| error.detail.contains("UnfinishedCopy");
    while ask().is_err_and(|error| is_copying(&error) || panic!("{error:?}")) {
        thread::sleep(Duration::from_secs(1));
    }
}

/// Nothing of this computer changes.
pub fn networks() -> String {
    String::new()
}

pub fn free_memory_mib() -> u64 {
    let facts = fs::read_to_string("/proc/meminfo").unwrap();
    let free = facts.lines().find(|line| line.starts_with("MemAvailable"));
    let free = free.unwrap().split_whitespace().nth(1).unwrap();
    free.parse::<u64>().unwrap() / 1024
}

pub fn hidden() -> Vec<(String, u16)> {
    Vec::new()
}
