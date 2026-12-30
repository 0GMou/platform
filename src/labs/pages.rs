//! The web pages that a machine serves, in the browser of the learner. Each connection goes by the way in
//! to the machine, so nothing has to be opened in the network of its lab.

use std::collections::btree_map::Entry;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use standard::certification::list;

use super::guest::is_by_console;
use super::lab::{Lab, Machine};
use super::{keys, seed};
use crate::app::App;
use crate::engine::variables::fill_with;
use crate::error::{Code, Error, Result};

/// Connections with one page at once. A browser opens six, and each one is a process.
const CONNECTIONS: usize = 32;
/// Time to reach a port of this same computer.
const WAKE_LIMIT: Duration = Duration::from_secs(1);

/// How the names of the pages of a lab begin.
fn of_lab(id: &str) -> String {
    format!("{id}/")
}

/// The pages of a machine, with the values of the lab.
pub fn of(lab: &Lab, machine: &Machine) -> Value {
    let mut pages = json!(list(&seed::declared(lab, machine)["pages"]));
    fill_with(&mut pages, &lab.lookup(&lab.values_for(None)));
    pages
}

/// By which machine the pages of one that is only entered by its console are reached, and its address for
/// that one. Nobody enters it by the network, but whoever is next to it can ask it for them.
fn neighbour<'a>(lab: &'a Lab, device: &'a Machine) -> Option<(&'a Machine, IpAddr)> {
    let consoles = lab.consoles();
    let mut others = lab.machines.iter();
    others.find_map(|other| {
        let is_open = seed::is_entered(lab, other) && !consoles.contains(&other.id);
        let mut cards = device.cards.iter().filter(|_| is_open);
        let shared = cards.find_map(|card| {
            let is_next = other.cards.iter().any(|own| own.network == card.network);
            card.host().filter(|_| is_next)
        });
        Some((other, shared?.parse().ok()?))
    })
}

/// How the pages of a machine that is only entered by its console are reached, if it has some.
pub fn reach(lab: &Lab, machine: &Machine) -> Value {
    if list(&of(lab, machine)).is_empty() {
        return Value::Null;
    }
    let (door, address) = neighbour(lab, machine).unzip();
    json!({ "machine": door.map(|door| &door.id), "address": address })
}

impl App {
    /// Address in which the browser finds a page of a machine, for as long as the application is open.
    pub fn open_page(self: &Arc<Self>, id: &str, machine: &str, page: &str) -> Result<Value> {
        let lab = self.lab(id)?;
        self.way_to(&lab, machine, 0)?;
        let place = lab.machine(&json!(machine))?;
        self.provider_of(&lab)?.refuse_without_ports(&place.name)?;
        let declared = of(&lab, place);
        let found = list(&declared).iter().find(|one| one["id"] == page);
        let found = found.ok_or_else(|| Error::new(Code::NotFound, page))?;
        // One that comes from a variable is a text.
        let port = found["port"]
            .as_str()
            .map(str::parse)
            .and_then(|port| port.ok());
        let port = found["port"].as_u64().or(port).unwrap_or(0);
        let mut pages = self.pages.lock().unwrap();
        let entry = match pages.entry(format!("{}{machine}/{page}", of_lab(id))) {
            Entry::Occupied(known) => *known.get(),
            Entry::Vacant(place) => *place.insert(self.serve(id, machine, port)?),
        };
        let entry = entry.port();
        // Another name for this computer, because its cookies would reach the machine with the same one.
        let text = |name: &str| found[name].as_str().unwrap_or_default();
        let address = format!("{}://localhost:{entry}{}", text("scheme"), text("path"));
        Ok(json!({ "address": address }))
    }

    /// Takes everyone who connects to a new port of this computer to one of a machine.
    fn serve(self: &Arc<Self>, id: &str, machine: &str, target: u64) -> Result<SocketAddr> {
        let listener = listen()?;
        let address = listener.local_addr()?;
        let (app, id, machine) = (self.clone(), id.to_string(), machine.to_string());
        thread::spawn(move || {
            // Each connection holds a copy, so the copies say how many there are.
            let open = Arc::new(());
            for browser in listener.incoming().flatten() {
                if !app.is_served(address) {
                    return;
                }
                // Any program of this computer can connect.
                if Arc::strong_count(&open) > CONNECTIONS {
                    continue;
                }
                // Meanwhile, the exam can be over.
                let lab = app.lab(&id);
                let way = lab.and_then(|lab| app.way_to(&lab, &machine, target));
                if let Ok(way) = way {
                    let open = open.clone();
                    thread::spawn(move || {
                        let _open = open;
                        join(browser, way)
                    });
                }
            }
        });
        Ok(address)
    }

    fn is_served(&self, address: SocketAddr) -> bool {
        let pages = self.pages.lock().unwrap();
        pages.values().any(|served| *served == address)
    }

    /// Closes the ports of the pages of a lab that is no longer there.
    pub(super) fn close_pages(&self, id: &str) {
        let mut closed = Vec::new();
        self.pages.lock().unwrap().retain(|page, address| {
            let is_other = !page.starts_with(&of_lab(id));
            if !is_other {
                closed.push(*address);
            }
            is_other
        });
        for address in closed {
            // Whoever listens only looks at whether it goes on when someone arrives.
            let _ = TcpStream::connect_timeout(&address, WAKE_LIMIT);
        }
    }

    /// Command that talks to a port of a machine, if the learner can enter it now.
    fn way_to(&self, lab: &Lab, machine: &str, port: u64) -> Result<Command> {
        self.refuse_idle(lab)?;
        let found = lab.machine(&json!(machine))?;
        let is_closed = seed::declared(lab, found)["learner-access"] == false;
        let refused = || Error::new(Code::InvalidRequest, machine);
        if is_closed || found.is_empty || lab.consoles().contains(machine) {
            return Err(refused());
        }
        if let Some(own) = self.provider_of(lab)?.reach_port(&found.name, port) {
            return Ok(own);
        }
        let (door, address) = match is_by_console(lab, found) {
            true => neighbour(lab, found).ok_or_else(refused)?,
            false => (found, Ipv4Addr::LOCALHOST.into()),
        };
        let port = u16::try_from(port).map_err(|_| refused())?;
        let target = SocketAddr::new(address, port);
        let mut command = Command::new(keys::client());
        command
            .arg("-F")
            .arg(lab.folder(&self.paths).join("ssh"))
            .args(["-o", "BatchMode=yes", "-W", &target.to_string()])
            .arg(&door.id);
        Ok(command)
    }
}

/// Listens only in the address of this computer that the application itself does not use. A page could send
/// the browser to the other one, and it would take the cookies of the application to the machine.
fn listen() -> io::Result<TcpListener> {
    let apart = TcpListener::bind((Ipv6Addr::LOCALHOST, 0));
    // Not every computer has it. For the browser, this one is not that of the application either.
    apart.or_else(|_| TcpListener::bind((Ipv4Addr::new(127, 0, 0, 2), 0)))
}

/// Joins a connection with a command until either of them ends.
fn join(browser: TcpStream, mut way: Command) -> io::Result<()> {
    way.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut way, super::hyperv::AHEAD);
    let mut child = way.spawn()?;
    let (input, output) = (child.stdin.take(), child.stdout.take());
    let (Some(mut input), Some(mut output)) = (input, output) else {
        return end(&mut child);
    };
    let child = Arc::new(Mutex::new(child));
    let (mut asked, asking) = (browser.try_clone()?, child.clone());
    thread::spawn(move || {
        let _ = pass(&mut asked, &mut input);
        // Without this, whoever answers would wait for more.
        drop(input);
        let _ = asking.lock().map(|mut child| end(&mut child));
    });
    let mut answered = browser;
    let _ = pass(&mut output, &mut answered);
    let _ = answered.shutdown(Shutdown::Both);
    child.lock().map_or(Ok(()), |mut child| end(&mut child))
}

fn end(child: &mut Child) -> io::Result<()> {
    let _ = child.kill();
    child.wait().map(drop)
}

/// Passes everything at once, because the other side can be waiting for it.
fn pass(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let mut piece = [0; 64 * 1024];
    loop {
        match from.read(&mut piece)? {
            0 => return Ok(()),
            size => to.write_all(&piece[..size]).and_then(|()| to.flush())?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::lab::{Card, Current};
    use super::*;
    use crate::attempts::Reference;

    #[test]
    fn a_device_is_reached_through_one_that_is_entered_and_next_to_it() {
        let machine = |id: &str, cards: &[(&str, &str)]| Machine {
            id: id.into(),
            key: Some(id.into()),
            cards: cards
                .iter()
                .map(|(network, address)| Card {
                    network: network.to_string(),
                    hardware: String::new(),
                    address: address.to_string(),
                })
                .collect(),
            ..Machine::default()
        };
        let declared = |id: &str, image: &str, pages: Value| json!({ "id": id, "image": image, "pages": pages });
        let panel = json!([{ "id": "panel", "port": 80 }]);
        let mut lab = Lab {
            content: json!({
                "images": {
                    "router": { "os": "other", "shell": {} },
                    "debian": { "os": "linux" },
                },
                "lab": { "machines": [
                    declared("gate", "router", panel.clone()),
                    declared("next", "router", json!([])),
                    declared("far", "debian", json!([])),
                    declared("desk", "debian", panel),
                ] },
                "exercises": { "repair": { "console": ["desk"] } },
            }),
            machines: vec![
                machine("gate", &[("cable", ""), ("office", "fd00::1/64")]),
                machine("next", &[("office", "fd00::2/64")]),
                machine("far", &[("cable", ""), ("street", "10.0.0.3/24")]),
                machine("desk", &[("office", "fd00::4/64")]),
            ],
            ..Lab::default()
        };
        let reached = |lab: &Lab| -> Vec<_> {
            let machines = lab.machines.iter();
            let machines = machines.filter(|machine| is_by_console(lab, machine));
            machines.map(|machine| reach(lab, machine)).collect()
        };
        let desk = json!({ "machine": "desk", "address": "fd00::1" });
        assert_eq!(reached(&lab), [desk, Value::Null]);
        // Nobody enters the only one while its start is repaired.
        lab.current = Some(Current {
            exercise: "repair".into(),
            attempt: Reference::default(),
            start: String::new(),
        });
        let nobody = json!({ "machine": null, "address": null });
        assert_eq!(reached(&lab)[0], nobody);
    }

    #[cfg(unix)]
    #[test]
    fn a_connection_ends_when_any_side_does() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let connect = |script: &str| {
            let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (far, _) = listener.accept().unwrap();
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            (near, thread::spawn(move || join(far, command)))
        };
        // The machine answers and hangs up.
        let (mut near, joined) = connect("read line; echo \"seen $line\"");
        near.write_all(b"hello\n").unwrap();
        let mut said = String::new();
        near.read_to_string(&mut said).unwrap();
        assert_eq!(said, "seen hello\n");
        joined.join().unwrap().unwrap();
        // The browser leaves without waiting for the answer.
        let (near, joined) = connect("exec sleep 60");
        near.shutdown(Shutdown::Both).unwrap();
        joined.join().unwrap().unwrap();
    }
}
