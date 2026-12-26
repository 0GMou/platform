//! The web pages that a machine serves, in the browser of the learner. Each connection goes by the way in
//! to the machine, so nothing has to be opened in the network of its lab.

use std::collections::btree_map::Entry;
use std::io::{self, Read, Write};
use std::net::{Ipv6Addr, Shutdown, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{Value, json};
use standard::certification::list;

use super::lab::{Lab, Machine};
use super::{keys, seed};
use crate::app::App;
use crate::engine::variables::fill_with;
use crate::error::{Code, Error, Result};

/// The pages of a machine, with the values of the lab.
pub fn of(lab: &Lab, machine: &Machine) -> Value {
    let mut pages = json!(list(&seed::declared(lab, machine)["pages"]));
    fill_with(&mut pages, &lab.lookup(&lab.values_for(None)));
    pages
}

impl App {
    /// Address in which the browser finds a page of a machine, for as long as the application is open.
    pub fn open_page(self: &Arc<Self>, id: &str, machine: &str, page: &str) -> Result<Value> {
        let lab = self.lab(id)?;
        self.way_to(&lab, machine, 0)?;
        let declared = of(&lab, lab.machine(&json!(machine))?);
        let found = list(&declared).iter().find(|one| one["id"] == page);
        let found = found.ok_or_else(|| Error::new(Code::NotFound, page))?;
        // One that comes from a variable is a text.
        let port = found["port"]
            .as_str()
            .map(str::parse)
            .and_then(|port| port.ok());
        let port = found["port"].as_u64().or(port).unwrap_or(0);
        let mut pages = self.pages.lock().unwrap();
        let entry = match pages.entry(format!("{id}/{machine}/{page}")) {
            Entry::Occupied(known) => *known.get(),
            Entry::Vacant(place) => *place.insert(self.serve(id, machine, port)?),
        };
        // Another name for this computer, because its cookies would reach the machine with the same one.
        let text = |name: &str| found[name].as_str().unwrap_or_default();
        let address = format!("{}://localhost:{entry}{}", text("scheme"), text("path"));
        Ok(json!({ "address": address }))
    }

    /// Takes everyone who connects to a new port of this computer to one of a machine.
    fn serve(self: &Arc<Self>, id: &str, machine: &str, target: u64) -> Result<u16> {
        let listener = listen()?;
        let port = listener.local_addr()?.port();
        let (app, id, machine) = (self.clone(), id.to_string(), machine.to_string());
        thread::spawn(move || {
            for browser in listener.incoming().flatten() {
                // Meanwhile, the lab can have been deleted, or the exam can be over.
                let lab = app.lab(&id);
                let way = lab.and_then(|lab| app.way_to(&lab, &machine, target));
                if let Ok(way) = way {
                    thread::spawn(move || join(browser, way));
                }
            }
        });
        Ok(port)
    }

    /// Command that talks to a port of a machine, if the learner can enter it now.
    fn way_to(&self, lab: &Lab, machine: &str, port: u64) -> Result<Command> {
        self.refuse_idle(lab)?;
        let found = lab.machine(&json!(machine))?;
        let is_closed = seed::declared(lab, found)["learner-access"] == false;
        if is_closed || found.is_empty || lab.consoles().contains(machine) {
            return Err(Error::new(Code::InvalidRequest, machine));
        }
        let own = self.provider_of(lab)?.reach_port(&found.name, port);
        Ok(own.unwrap_or_else(|| {
            let mut command = Command::new(keys::client());
            command
                .arg("-F")
                .arg(lab.folder(&self.paths).join("ssh"))
                .args(["-o", "BatchMode=yes", "-W", &format!("127.0.0.1:{port}")])
                .arg(machine);
            command
        }))
    }
}

/// Listens only in the address of this computer that the application itself does not use. A page could send
/// the browser to the other one, and it would take the cookies of the application to the machine.
fn listen() -> io::Result<TcpListener> {
    let apart = TcpListener::bind((Ipv6Addr::LOCALHOST, 0));
    // Not every computer has it.
    apart.or_else(|_| web_server::bind(0))
}

/// Joins a connection with a command until either of them ends.
fn join(browser: TcpStream, mut way: Command) -> io::Result<()> {
    way.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut way, super::hyperv::WITHOUT_WINDOW);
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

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
