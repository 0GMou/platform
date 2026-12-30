//! The interface of a server of Cisco Modeling Labs: how to ask it for something.

use std::io::{self, Write};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use ureq::Agent;
use ureq::http::Request;

use super::socket::Socket;
use crate::client::behind::{self, Door};
use crate::client::{self, Fingerprint, Trust};
use crate::error::{Code, Error, Result};
use crate::labs::provider::Stream;
use crate::system::keys::Secret;

/// Longest silence to something that is answered at once.
const PATIENCE: Duration = Duration::from_secs(60);

/// How a server is reached.
#[derive(Clone)]
pub enum Way {
    /// By the network. The address is as `https://server`.
    Network(String, Trust),
    /// The one of this computer, without using any network.
    Inside(Door, Fingerprint),
}

/// Where it is and who enters.
#[derive(Clone)]
pub struct Address {
    pub way: Way,
    pub user: String,
}

impl Address {
    fn url(&self) -> &str {
        match &self.way {
            Way::Network(url, _) => url,
            Way::Inside(..) => "https://server",
        }
    }
}

pub struct Server {
    address: Address,
    secret: Secret,
    agent: Agent,
    /// What it gives for the password, which is only good for a while.
    pass: Mutex<Option<String>>,
}

/// Reads the address of a server, which can be copied from the browser with the rest of the page.
pub fn parse_address(written: &str) -> Result<String> {
    let invalid = || Error::new(Code::InvalidAddress, written);
    let host = match written.trim().split_once("://") {
        Some(("https", host)) => host,
        Some(_) => return Err(invalid()),
        None => written.trim(),
    };
    let host = host.split(['/', '#', '?']).next().unwrap_or_default();
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-._:[]".contains(c);
    if host.is_empty() || !host.chars().all(is_plain) {
        return Err(invalid());
    }
    let url = format!("https://{}", host.to_lowercase());
    match url.parse::<ureq::http::Uri>() {
        Ok(_) => Ok(url),
        Err(_) => Err(invalid()),
    }
}

fn unreachable(error: impl std::fmt::Display) -> Error {
    Error::new(Code::Unreachable, error)
}

impl Server {
    /// Enters in a server, once it is ready.
    pub fn enter(address: Address, secret: Secret) -> Result<Self> {
        let server = Server {
            agent: match &address.way {
                Way::Network(_, trust) => client::agent(trust, PATIENCE),
                Way::Inside(door, shown) => behind::agent(door.clone(), *shown, PATIENCE),
            },
            address,
            secret,
            pass: Mutex::default(),
        };
        server.check()?;
        server.renew()?;
        Ok(server)
    }

    /// The certificate of a server, when the system does not trust it.
    pub fn unknown_certificate(url: &str) -> Result<Option<Fingerprint>> {
        let agent = client::agent(&Trust::System, PATIENCE);
        match agent.get(url).call() {
            Ok(_) => Ok(None),
            Err(_) => client::fingerprint(url).map(Some).map_err(unreachable),
        }
    }

    /// Fails if it is not one of these servers, or it is still starting.
    pub fn check(&self) -> Result<()> {
        let facts = self.send("GET", "system_information", None, None)?.1;
        let facts = facts.unwrap_or_default();
        match (facts["version"].as_str(), facts["ready"].as_bool()) {
            (Some(_), Some(true)) => Ok(()),
            (Some(_), _) => Err(unreachable("it is still starting")),
            _ => Err(Error::new(Code::NoCml, self.address.url())),
        }
    }

    fn pass(&self) -> MutexGuard<'_, Option<String>> {
        self.pass
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    fn renew(&self) -> Result<String> {
        let who = json!({ "username": self.address.user, "password": self.secret.reveal() });
        let (status, said) = self.send("POST", "authenticate", Some(&who), None)?;
        let said = said.unwrap_or_default();
        match said.as_str() {
            Some(pass) if status == 200 => {
                *self.pass() = Some(pass.to_string());
                Ok(pass.to_string())
            }
            _ if status == 401 || status == 403 => Err(Error::new(
                Code::NoCmlAccess,
                detail("authenticate", status, &said),
            )),
            _ => Err(problem("authenticate", status, &said)),
        }
    }

    /// Status and content of an answer. If it is something else, such as a page, it has none.
    fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        pass: Option<&str>,
    ) -> Result<(u16, Option<Value>)> {
        let wrong = |error| Error::new(Code::InvalidRequest, error);
        let mut request = Request::builder()
            .method(method)
            .uri(format!("{}/api/v0/{path}", self.address.url()));
        if let Some(pass) = pass {
            request = request.header("Authorization", format!("Bearer {pass}"));
        }
        let sent = match body {
            Some(body) => {
                let request = request.header("Content-Type", "application/json");
                self.agent
                    .run(request.body(body.to_string()).map_err(wrong)?)
            }
            // Without a size, an order would be sent in pieces, with an end that the server could take
            // for another request.
            None if method == "PUT" => self.agent.run(request.body("").map_err(wrong)?),
            None => self.agent.run(request.body(()).map_err(wrong)?),
        };
        let mut response = sent.map_err(unreachable)?;
        let text = response.body_mut().read_to_string().map_err(unreachable)?;
        let said = match text.is_empty() {
            true => Some(Value::Null),
            false => serde_json::from_str(&text).ok(),
        };
        Ok((response.status().as_u16(), said))
    }

    pub fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let known = self.pass().clone();
        let pass = known.map_or_else(|| self.renew(), Ok)?;
        let (mut status, mut said) = self.send(method, path, body, Some(&pass))?;
        if status == 401 {
            let pass = self.renew()?;
            (status, said) = self.send(method, path, body, Some(&pass))?;
        }
        match status {
            // What has been asked for is missing: someone in the way has answered, and that is not a list with
            // nothing.
            200..=299 if method == "GET" => said.ok_or_else(|| {
                unreachable(format!("{path}: {status}: it is not an answer of its own"))
            }),
            200..=299 => Ok(said.unwrap_or_default()),
            _ => Err(problem(path, status, &said.unwrap_or_default())),
        }
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        self.ask("GET", path, None)
    }

    pub fn put(&self, path: &str) -> Result<()> {
        self.ask("PUT", path, None).map(drop)
    }

    /// The console of a node, by the key that the server gives for it.
    pub fn console(&self, key: &str, wait: Duration) -> Result<Socket> {
        // The server does not check it before giving it to the program that has all the consoles.
        let is_plain = |c: char| c.is_ascii_hexdigit() || c == '-';
        if key.len() != 36 || !key.chars().all(is_plain) {
            return Err(Error::new(Code::Hypervisor, format!("console: {key}")));
        }
        let path = format!("/ws/dispatch/frontend/console?uuid={key}");
        let stream: io::Result<Box<dyn Stream>> = match &self.address.way {
            Way::Network(url, trust) => {
                client::connect(url, trust, wait).map(|stream| Box::new(stream) as _)
            }
            Way::Inside(door, shown) => behind::connect(door, *shown, wait),
        };
        let host = self.address.url().trim_start_matches("https://");
        let opened = stream.and_then(|stream| {
            let mut socket = Socket::open(stream, host, &path)?;
            // It waits to be told who opens it. The key of the console has just been asked for, so the
            // pass is still good.
            let who = json!({ "token": *self.pass() });
            socket.write_all(who.to_string().as_bytes())?;
            socket.flush()?;
            Ok(socket)
        });
        opened.map_err(|error| Error::new(Code::NoAnswer, error))
    }
}

fn detail(path: &str, status: u16, said: &Value) -> String {
    let reason = match &said["description"] {
        Value::Null => said.to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    format!("{path}: {status} {reason}")
}

fn is_full(said: &str) -> bool {
    ["slots are in use", "licenses are in use"]
        .iter()
        .any(|known| said.contains(known))
}

fn problem(path: &str, status: u16, said: &Value) -> Error {
    let code = match status {
        404 => Code::MissingMachine,
        // Its door answers, but not the service behind it.
        502..=504 => Code::Unreachable,
        // Its license only admits some devices that are on.
        400 if is_full(&said.to_string()) => Code::FullSimulator,
        _ => Code::Hypervisor,
    };
    Error::new(code, detail(path, status, said))
}

#[cfg(test)]
mod tests {
    use web_server::Response;

    use super::*;

    #[test]
    fn the_page_of_someone_else_is_not_a_list_with_nothing() {
        let url = client::serve(|request| {
            let said = match request.path.last().map(String::as_str) {
                Some("authenticate") => "\"pass\"",
                Some("system_information") => r#"{"version": "2.9", "ready": true}"#,
                Some("labs") => "[]",
                _ => "<html>",
            };
            Response::new("text/plain", said)
        });
        let way = Way::Network(url, Trust::System);
        let user = "one".to_string();
        let server = Server::enter(Address { way, user }, Secret::new("a secret")).unwrap();
        assert_eq!(server.get("labs").unwrap(), json!([]));
        assert_eq!(server.get("nodes").unwrap_err().code, Code::Unreachable);
    }

    #[test]
    fn an_address_is_understood_as_it_is_copied() {
        for (written, url) in [
            ("192.168.1.20", "https://192.168.1.20"),
            (" https://CML.lan/lab/0a1b#x ", "https://cml.lan"),
            ("cml.lan:8443", "https://cml.lan:8443"),
            ("[fd00::1]", "https://[fd00::1]"),
        ] {
            assert_eq!(parse_address(written).unwrap(), url, "{written}");
        }
        for written in ["", "http://cml.lan", "a b", "user@cml.lan"] {
            let error = parse_address(written).unwrap_err();
            assert_eq!(error.code, Code::InvalidAddress, "{written}");
        }
    }
}
