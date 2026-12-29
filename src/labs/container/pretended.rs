//! A Podman and a Docker that only exist in memory, for the tests of this folder. Each thread has its own.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::process::Command;

use serde_json::{Map, json};

use super::engine::{Engine, Said};

#[derive(Default)]
pub struct Pretended {
    pub is_closed: bool,
    pub processors: u64,
    pub memory_mib: u64,
    pub containers: BTreeMap<String, Made>,
    pub networks: BTreeSet<String>,
    pub images: BTreeSet<String>,
}

pub struct Made {
    status: &'static str,
    pub networks: BTreeSet<String>,
    /// Those that it had when it was started.
    pub first_networks: BTreeSet<String>,
    /// Memory that its programs have taken.
    pub used_mib: u64,
}

thread_local! {
    /// Those that are installed, by their programs.
    static ENGINES: RefCell<BTreeMap<&'static str, Pretended>> = RefCell::default();
}

pub fn install(engine: Engine) {
    let new = Pretended {
        processors: 64,
        memory_mib: 1 << 20,
        ..Pretended::default()
    };
    ENGINES.with_borrow_mut(|engines| engines.insert(engine.program(), new));
}

pub fn uninstall(engine: Engine) {
    ENGINES.with_borrow_mut(|engines| engines.remove(engine.program()));
}

/// Looks at one of them, or does something in it without the application.
pub fn with<T>(engine: Engine, work: impl FnOnce(&mut Pretended) -> T) -> T {
    ENGINES.with_borrow_mut(|engines| work(engines.get_mut(engine.program()).unwrap()))
}

/// What one of them says to an order, unless this thread has none and it is for a real one.
pub fn answer(command: &Command) -> Option<io::Result<Said>> {
    let words: Vec<_> = command.get_args().map(|word| word.to_str()).collect();
    let words: Vec<_> = words.into_iter().map(Option::unwrap).collect();
    ENGINES.with_borrow_mut(|engines| {
        if engines.is_empty() {
            return None;
        }
        let program = match command.get_program().to_str().unwrap() {
            // An administrator does not need Podman for it.
            "nsenter" => return Some(Ok(said(Ok(String::new())))),
            program => program,
        };
        let Some(engine) = engines.get_mut(program) else {
            return Some(Err(io::ErrorKind::NotFound.into()));
        };
        Some(Ok(said(engine.answer(&words))))
    })
}

fn said(answer: Result<String, String>) -> Said {
    let (code, output, errors) = match answer {
        Ok(output) => (0, output, String::new()),
        Err(errors) => (1, String::new(), errors),
    };
    Said {
        code: Some(code),
        output: output.into_bytes(),
        errors,
    }
}

impl Pretended {
    fn answer(&mut self, words: &[&str]) -> Result<String, String> {
        if let ["--version"] = words {
            return Ok("1.0".into());
        }
        if self.is_closed {
            return Err("cannot connect".into());
        }
        let lines = |names: Vec<&String>| names.iter().map(|name| format!("{name}\n")).collect();
        let last = words.last().unwrap().to_string();
        match words {
            ["info", _, format] if format.contains("MemTotal") => {
                return Ok(format!("{} {}\n", self.processors, self.memory_mib << 20));
            }
            ["info" | "version", ..] => return Ok("linux\n".into()),
            ["ps", ..] => return Ok(lines(self.containers.keys().collect())),
            ["network", "ls", ..] => return Ok(lines(self.networks.iter().collect())),
            ["images", ..] => return Ok(lines(self.images.iter().collect())),
            ["network", "create", ..] => drop(self.networks.insert(last)),
            ["network", "rm", _] if self.networks.remove(&last) => {}
            ["network", "inspect", _] if self.networks.contains(&last) => {}
            ["network", "connect", .., network, _] => {
                let network = network.to_string();
                if !self.made(&last)?.networks.insert(network) {
                    return Err("already connected".into());
                }
            }
            ["network", "disconnect", network, _] => {
                if !self.made(&last)?.networks.remove(*network) {
                    return Err("not connected".into());
                }
            }
            ["create", ..] => {
                let after = |option: &'static str| {
                    let pairs = words.windows(2).filter(move |pair| pair[0] == option);
                    pairs.map(|pair| pair[1])
                };
                let processors: u64 = after("--cpus").next().unwrap().parse().unwrap();
                if processors > self.processors {
                    return Err(format!("only {} CPUs available", self.processors));
                }
                let networks = after("--network").map(|network| network.split(':').next().unwrap());
                let made = Made {
                    status: "created",
                    networks: networks.map(str::to_string).collect(),
                    first_networks: BTreeSet::new(),
                    used_mib: 0,
                };
                let name = after("--name").next().unwrap().to_string();
                self.containers.insert(name, made);
            }
            ["rm", ..] if self.containers.remove(&last).is_some() => {}
            ["container", "inspect", names @ ..] => {
                let facts: Result<Vec<_>, String> =
                    names.iter().map(|name| self.facts(name)).collect();
                return Ok(json!(facts?).to_string());
            }
            ["commit", _, _] => drop(self.images.insert(last)),
            ["rmi", _] if self.images.remove(&last) => {}
            ["image", "inspect", _] if self.images.contains(&last) => {}
            ["start", name] => {
                let made = self.made(name)?;
                made.status = "running";
                made.first_networks = made.networks.clone();
            }
            ["inspect", ..] => return Ok("1".into()),
            ["unshare", "nsenter", ..] => {}
            ["stop", "--time", _, names @ ..] | ["kill", names @ ..] => {
                for name in names {
                    self.made(name)?.status = "exited";
                }
            }
            ["pause", names @ ..] => {
                for name in names {
                    self.made(name)?.status = "paused";
                }
            }
            ["unpause", names @ ..] => {
                for name in names {
                    match self.made(name)? {
                        made if made.status == "paused" => made.status = "running",
                        _ => return Err("not paused".into()),
                    }
                }
            }
            ["update", .., name] => drop(self.made(name)?),
            // It is only asked for its memory.
            ["exec", _, name, ..] => return Ok((self.made(name)?.used_mib << 20).to_string()),
            _ => return Err(format!("wrong: {}", words.join(" "))),
        }
        Ok(String::new())
    }

    fn made(&mut self, name: &str) -> Result<&mut Made, String> {
        let made = self.containers.get_mut(name);
        made.ok_or_else(|| format!("no such container: {name}"))
    }

    fn facts(&self, name: &str) -> Result<serde_json::Value, String> {
        let made = self.containers.get(name);
        let made = made.ok_or_else(|| format!("no such container: {name}"))?;
        let networks = made.networks.iter();
        let networks: Map<_, _> = networks.map(|name| (name.clone(), json!({}))).collect();
        Ok(json!({
            "Name": name,
            "State": { "Status": made.status },
            "NetworkSettings": { "Networks": networks },
        }))
    }
}
