//! What the tests with real machines ask to a server of Proxmox. It is asked with the key of the
//! application, which sees everything that the application can make.

use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::client::{Fingerprint, Trust};
use platform::error::Code;
use platform::labs::environments::Environments;
use platform::labs::proxmox::server::{Address, Server, is_gone};
use platform::labs::proxmox::{self, Proxmox};
use platform::paths::Paths;
use platform::system::Own;
use platform::system::keys::Secret;
use serde_json::{Value, json};

#[path = "terminal.rs"]
mod terminal;
pub use terminal::*;

pub const ENVIRONMENT: &str = "proxmox";
pub const SAVED: &str = "Saved";
/// Whether what is running goes on where it was.
pub const KEEPS_MEMORY: bool = true;
/// Whether what takes long to prepare can be kept.
pub const KEEPS_LABS: bool = false;
/// All the machines go to the internet by the same network, where each one has its address.
pub const SHARES_INTERNET: bool = true;

fn variable(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("{name} is missing"))
}

/// What the learner writes, once the certificate has been compared.
static WRITTEN: LazyLock<Value> = LazyLock::new(|| {
    let mut written = json!({
        "address": variable("PROXMOX_ADDRESS"),
        "token": variable("PROXMOX_TOKEN"),
        "key": variable("PROXMOX_KEY"),
    });
    // The first time it does not enter, and says which certificate there is.
    let error = proxmox::try_settings(&written).unwrap_err();
    assert_eq!(error.code, Code::UnknownCertificate);
    written["fingerprint"] = error.facts["fingerprint"].clone();
    written
});

static SERVER: LazyLock<Server> = LazyLock::new(|| {
    let text = |name: &str| WRITTEN[name].as_str().unwrap();
    let address = Address {
        url: text("address").into(),
        token: text("token").into(),
        trust: Trust::Exact(Fingerprint::parse(text("fingerprint")).unwrap()),
    };
    Server::enter(address, Secret::new(text("key"))).unwrap()
});

pub fn open(folder: &Path) -> Arc<App> {
    let program = env!("CARGO_BIN_EXE_platform").into();
    let connections = super::common::shared_connections(folder);
    let paths = Paths::create(folder).unwrap();
    let proxmox = Proxmox::with_program(&paths, connections.clone(), program);
    let environments = Environments::new(vec![Arc::new(proxmox)]);
    let app = App::open_with(folder, environments, connections, Box::new(Own)).unwrap();
    app.connect(proxmox::NAME, &WRITTEN).unwrap();
    // The program that is opened by itself has also the environments of this computer.
    let preferred = json!({ "environment": proxmox::NAME });
    app.change_settings(&preferred).unwrap();
    app
}

fn machines() -> Vec<Value> {
    let start = Instant::now();
    loop {
        match SERVER.ask("GET", "qemu", &[("full", "1")]) {
            // The application was deleting another one while the server looked at them.
            Err(error) if is_gone(&error) && start.elapsed() < Duration::from_secs(30) => {
                thread::sleep(Duration::from_millis(200));
            }
            found => return found.unwrap().as_array().unwrap().clone(),
        }
    }
}

/// The state of each machine of the labs of a folder, one in each line.
pub fn states(folder: &Path) -> String {
    let labs = fs::read_dir(folder.join("labs")).into_iter().flatten();
    let labs = labs.flatten().map(|lab| lab.file_name());
    let labs: Vec<_> = labs.map(|lab| lab.to_string_lossy().into_owned()).collect();
    let is_own = |machine: &Value| {
        let name = machine["name"].as_str().unwrap_or_default();
        labs.iter().any(|lab| name.contains(lab.as_str()))
    };
    let states = machines().into_iter().filter(is_own).map(|machine| {
        match (machine["status"].as_str(), machine["lock"].as_str()) {
            (Some("running"), _) => "Running",
            (_, Some("suspended")) => SAVED,
            _ => "Off",
        }
    });
    states.collect::<Vec<_>>().join("\n")
}

/// Everything in the server that has the name of a lab.
pub fn names() -> Vec<String> {
    let machines = machines().into_iter();
    let machines = machines.map(|machine| machine["name"].as_str().unwrap_or_default().to_string());
    machines.chain(SERVER.files("iso").unwrap()).collect()
}

pub fn remove_machine(_: &Path, name: &str) {
    let machines = machines();
    let machine = machines.iter().find(|machine| machine["name"] == name);
    let number = &machine.unwrap()["vmid"];
    SERVER
        .run("POST", &format!("qemu/{number}/status/stop"), &[])
        .unwrap();
    SERVER
        .run("DELETE", &format!("qemu/{number}"), &[])
        .unwrap();
}

pub fn networks() -> String {
    let mut found = SERVER.get("network").unwrap();
    // Each time they come in another order.
    let all = found.as_array_mut().unwrap();
    all.sort_by_key(|network| network["iface"].to_string());
    found.to_string()
}

pub fn free_memory_mib() -> u64 {
    let facts = SERVER.get("status").unwrap();
    facts["memory"]["available"].as_u64().unwrap() / 1024 / 1024
}

/// The server and what is around it.
pub fn hidden() -> Vec<(String, u16)> {
    let listener = Box::leak(Box::new(TcpListener::bind("0.0.0.0:0").unwrap()));
    let port = listener.local_addr().unwrap().port();
    let server = variable("PROXMOX_ADDRESS");
    let server = server.split("//").nth(1).unwrap().split(':').next();
    let server = server.unwrap().to_string();
    // This computer, as the server sees it.
    let route = Command::new("ip")
        .args(["-o", "route", "get", &server])
        .output();
    let route = String::from_utf8(route.unwrap().stdout).unwrap();
    let own = route.split("src ").nth(1).unwrap().split(' ').next();
    vec![
        (server, 8006),
        ("172.29.0.1".into(), 8006),
        (own.unwrap().into(), port),
    ]
}
