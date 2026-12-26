//! What the tests with real machines ask to what behaves like the cloud of Oracle.

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use std::{env, fs, thread};

use platform::app::App;
use platform::labs::environments::Environments;
use platform::labs::oci::{NAME, Oracle};
use platform::oci::{CORE, Oci};
use platform::paths::Paths;
use platform::system::Own;
use platform::system::keys::Secret;
use serde_json::{Value, json};
use signatures::oracle::{Signer, make_key};

#[path = "terminal.rs"]
mod terminal;
pub use terminal::*;

pub const ENVIRONMENT: &str = "oci";
/// What they had in their memory is lost.
pub const SAVED: &str = "Off";
/// Whether what is running goes on where it was.
pub const KEEPS_MEMORY: bool = false;
/// Whether what takes long to prepare can be kept.
pub const KEEPS_LABS: bool = false;
pub const SHARES_INTERNET: bool = true;

const REGION: &str = "eu-madrid-1";
const PLACE: &str = "place";
const WHO: &str = "account/user/00:11";

fn endpoint() -> String {
    env::var("ORACLE").expect("ORACLE has the address of the server of the tests")
}

/// The key of all the tests, which the server admits.
fn secret() -> &'static Secret {
    static KEY: OnceLock<Secret> = OnceLock::new();
    KEY.get_or_init(|| {
        let (secret, public) = make_key().unwrap();
        let policy = super::common::copied("policy");
        let asked = json!({ "who": WHO, "public": public, "place": PLACE, "policy": policy });
        let agent = ureq::Agent::new_with_defaults();
        let address = format!("{}/test/keys", endpoint());
        agent.post(address).send(asked.to_string()).unwrap();
        let asked = json!({ "place": PLACE, "statements": super::common::copied("quotas") });
        let address = format!("{}/test/quotas", endpoint());
        agent.post(address).send(asked.to_string()).unwrap();
        Secret::new(secret)
    })
}

fn cloud() -> Oci {
    let signer = Signer::new(WHO.into(), secret().reveal()).unwrap();
    Oci::new(signer, REGION, Some(&endpoint()))
}

pub fn open(folder: &Path) -> Arc<App> {
    let program = env!("CARGO_BIN_EXE_platform").into();
    let connections = super::common::shared_connections(folder);
    let settings = json!({
        "account": "account", "user": "user", "fingerprint": "00:11", "region": REGION,
        "place": PLACE, "endpoint": endpoint(),
    });
    connections.save(NAME, settings, secret()).unwrap();
    let paths = Paths::create(folder).unwrap();
    let oracle = Oracle::with_program(&paths, connections.clone(), program);
    let environments = Environments::new(vec![Arc::new(oracle)]);
    let app = App::open_with(folder, environments, connections, Box::new(Own)).unwrap();
    // The program that is opened by itself has also the environments of this computer.
    let preferred = json!({ "environment": NAME });
    app.change_settings(&preferred).unwrap();
    app
}

/// Those of a kind that exist, with their names.
fn all(kind: &str) -> Vec<(String, Value)> {
    let found = cloud()
        .all(CORE, kind, &[("compartmentId", PLACE)])
        .unwrap();
    let found = found.into_iter();
    let found = found.filter(|one| one["lifecycleState"] != "TERMINATED");
    let named = found.map(|one| {
        let name = one["displayName"].as_str().unwrap_or_default();
        (name.split(" (").next().unwrap().to_string(), one)
    });
    named.collect()
}

/// The state of each machine of the labs of a folder, one in each line.
pub fn states(folder: &Path) -> String {
    let labs = fs::read_dir(folder.join("labs")).into_iter().flatten();
    let labs = labs.flatten().map(|lab| lab.file_name());
    let labs: Vec<_> = labs.map(|lab| lab.to_string_lossy().into_owned()).collect();
    let mut machines = all("/instances");
    machines.retain(|(name, _)| labs.iter().any(|lab| name.contains(lab.as_str())));
    let states = machines
        .iter()
        .map(|(_, machine)| match machine["lifecycleState"].as_str() {
            Some("STOPPED") => SAVED,
            _ => "Running",
        });
    states.collect::<Vec<_>>().join("\n")
}

/// Everything in the account that has the name of a lab.
pub fn names() -> Vec<String> {
    let kinds = [
        "/instances",
        "/bootVolumes",
        "/volumes",
        "/bootVolumeBackups",
        "/volumeBackups",
        "/vcns",
        "/subnets",
        "/networkSecurityGroups",
        "/internetGateways",
    ];
    let all = kinds.iter().flat_map(|kind| all(kind));
    all.map(|(name, _)| name).collect()
}

pub fn remove_machine(_: &Path, name: &str) {
    let machines = all("/instances");
    let (_, machine) = machines.iter().find(|(own, _)| own == name).unwrap();
    let path = format!("/instances/{}", machine["id"].as_str().unwrap());
    cloud().delete(&path, &[]).unwrap();
    while all("/instances").iter().any(|(own, _)| own == name) {
        thread::sleep(Duration::from_millis(500));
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
