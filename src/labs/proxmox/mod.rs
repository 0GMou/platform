//! Machines in a server of Proxmox VE of the learner. Everything is asked to its interface, with a key
//! that can only touch what is of the labs, and nothing is made in it outside of them. It was prepared
//! once with `guest/proxmox.sh`.

mod console;
mod hardware;
mod machines;
mod making;
mod points;
mod provider;
pub mod server;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::line::{self, Line};
use crate::client::{Fingerprint, Trust, encode};
use crate::connections::Connections;
use crate::error::{Code, Error, Result};
use crate::paths::Paths;
use crate::system::package;
use server::{Address, Server, name};

pub const NAME: &str = "proxmox";
/// What prepares a server, or leaves it as it was.
const SCRIPT: &str = include_str!("../../../guest/proxmox.sh");
/// Networks of the server, as that file makes them.
const INSIDE: &str = "labs";
const OUTSIDE: &str = "labsout";
const MIB: u64 = 1024 * 1024;
/// Numbers that a network can have inside the one of the labs.
const NUMBERS: std::ops::RangeInclusive<u32> = 2..=4094;
/// Nothing is paid for it, and what is in the memory of a machine that turns off is lost.
const LEASE: Duration = Duration::from_secs(4 * 60 * 60);
/// Extension of the file that says where an image is in the server.
const RECORD: &str = "proxmox";
/// Extension of the file with the number of a network, and of the one with that of a machine.
const NETWORK: &str = "network";
const NUMBER: &str = "number";
/// How the name of a machine that is an image begins.
const INSTALLED: &str = "installed-";
const START: &str = "status/start";
const STOP: &str = "status/stop";
const SHUTDOWN: &str = "status/shutdown";
const TO_DISK: server::Fields = &[("todisk", "1")];
/// How long it waits for what the server was already doing with a machine.
const SETTLE_LIMIT: Duration = Duration::from_secs(3 * 60);
/// How long the server can fail to list its machines because one of them has just gone.
const LIST_LIMIT: Duration = Duration::from_secs(10);
/// How long the system of a machine can take to turn it off.
const STOP_LIMIT: Duration = Duration::from_secs(60);

pub struct Proxmox {
    root: PathBuf,
    labs: PathBuf,
    /// The application itself, which also takes the terminal of the learner to a machine.
    program: PathBuf,
    connections: Arc<Connections>,
    /// The server in which it has entered, and with which settings.
    server: Mutex<Option<(Value, Arc<Server>)>>,
    /// Numbers of machines and networks are chosen by one at a time.
    turn: Mutex<()>,
}

/// The agent of a machine, through the server that has it.
struct Agent {
    server: Arc<Server>,
    path: String,
}

impl line::Carrier for Agent {
    fn run(&self, command: &[&str], content: Option<&str>) -> Result<()> {
        let mut fields: Vec<_> = command.iter().map(|part| ("command", *part)).collect();
        fields.extend(content.map(|content| ("input-data", content)));
        let path = format!("{}/exec", self.path);
        self.server.ask("POST", &path, &fields).map(drop)
    }

    fn state(&self, number: &str) -> Result<(bool, String)> {
        let path = format!("{}/exec-status", self.path);
        let answer = self.server.ask("GET", &path, &[("pid", number)])?;
        let is_over = answer["exited"] == 1 || answer["exited"] == true;
        let content = answer["out-data"].as_str().unwrap_or_default();
        Ok((is_over, content.to_string()))
    }
}

/// The text to paste in the server, to prepare it or to leave it as it was.
pub fn script(action: &str) -> String {
    let script = SCRIPT.replace("@action@", action);
    script.replace("@name@", name())
}

/// Tries to enter with what the learner has written, and returns what to keep. If the system does not
/// trust the certificate of the server, the learner has to have compared it before.
pub fn try_settings(written: &Value) -> Result<(Value, crate::system::keys::Secret)> {
    let text = |name: &str| written[name].as_str().unwrap_or_default().trim();
    let url = server::parse_address(text("address"))?;
    let token = text("token");
    let is_token = token
        .split_once('!')
        .is_some_and(|(user, token)| user.contains('@') && !token.is_empty());
    let is_plain = |text: &str| text.chars().all(|c| c.is_ascii_graphic());
    if !is_token || !is_plain(token) || token.contains('=') {
        return Err(Error::new(Code::InvalidRequest, "token"));
    }
    if text("key").is_empty() || !is_plain(text("key")) {
        return Err(Error::new(Code::InvalidRequest, "key"));
    }
    let trust = match (Server::unknown_certificate(&url)?, text("fingerprint")) {
        (None, _) => Trust::System,
        (Some(shown), accepted) if Fingerprint::parse(accepted) == Some(shown) => {
            Trust::Exact(shown)
        }
        (Some(shown), _) => {
            let error = Error::new(Code::UnknownCertificate, shown);
            return Err(error.with(serde_json::json!({ "fingerprint": shown.to_string() })));
        }
    };
    let settings = serde_json::json!({
        "address": url,
        "token": token,
        "fingerprint": match &trust {
            Trust::System => None,
            Trust::Exact(shown) => Some(shown.to_string()),
        },
    });
    let key = crate::system::keys::Secret::new(text("key"));
    Server::enter(address(&settings)?, key.clone())?;
    Ok((settings, key))
}

fn address(settings: &Value) -> Result<Address> {
    let text = |name: &str| settings[name].as_str().unwrap_or_default().to_string();
    let trust = match settings["fingerprint"].as_str() {
        None => Trust::System,
        Some(written) => {
            let shown = Fingerprint::parse(written);
            Trust::Exact(shown.ok_or_else(|| Error::new(Code::UnknownCertificate, written))?)
        }
    };
    Ok(Address {
        url: text("address"),
        token: text("token"),
        trust,
    })
}

impl Proxmox {
    pub fn new(paths: &Paths, connections: Arc<Connections>) -> Self {
        let own = package::program();
        Proxmox::with_program(paths, connections, own)
    }

    pub fn with_program(paths: &Paths, connections: Arc<Connections>, program: PathBuf) -> Self {
        Proxmox {
            root: paths.data.parent().unwrap_or(&paths.data).to_path_buf(),
            labs: paths.labs.clone(),
            program,
            connections,
            server: Mutex::default(),
            turn: Mutex::default(),
        }
    }

    fn server(&self) -> Result<Arc<Server>> {
        let settings = self.connections.settings(NAME);
        let settings = settings.ok_or_else(|| Error::new(Code::NoConnection, NAME))?;
        let mut known = self
            .server
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if let Some((used, server)) = &*known
            && *used == settings
        {
            return Ok(server.clone());
        }
        let server = Server::enter(address(&settings)?, self.connections.key(NAME)?)?;
        let server = Arc::new(server);
        *known = Some((settings, server.clone()));
        Ok(server)
    }

    fn line(server: Arc<Server>, machine: &str, port: u32, wait: Duration) -> Result<Line> {
        // It is only a number, but it comes from a file.
        let path = format!("qemu/{}/agent", encode(machine));
        let agent = Arc::new(Agent { server, path });
        Line::open(agent, port, wait).map_err(|error| match error.code {
            // It is off, or still starting.
            Code::Hypervisor => Error::new(Code::NoAnswer, error.detail),
            _ => error,
        })
    }

    /// Takes the terminal of the learner to a port of a machine, until one of them ends.
    pub fn enter(&self, machine: &str, port: u32) -> Result<()> {
        let server = self.server()?;
        line::enter(|silence| Self::line(server, machine, port, silence))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_is_whole() {
        for action in ["prepare", "remove"] {
            let script = script(action);
            assert!(script.contains(&format!("action={action}\n")));
            assert!(!script.contains("@action@") && !script.contains("@name@"));
        }
    }
}
