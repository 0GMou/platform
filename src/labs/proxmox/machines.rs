//! Finding the machines of the labs in the server, and waiting for what is asked of them.

use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use standard::certification::list;

use super::server::{Server, is_gone};
use super::{
    LIST_LIMIT, MIB, OFF_LIMIT, OUTSIDE, Proxmox, SETTLE_LIMIT, START, STOP, STOP_LIMIT, TO_DISK,
    server,
};
use crate::error::{Code, Error, Result};
use crate::labs::lab::mark;
use crate::labs::provider::Power;

/// A machine as the server describes it.
#[derive(Clone)]
pub(super) struct Machine {
    pub(super) number: u64,
    pub(super) name: String,
    pub(super) power: Power,
    /// Its memory was kept while it was frozen, and the server cannot make it go on from there.
    is_stuck: bool,
    /// The server gave up while it made it go on. It works, but the server does not let anything be
    /// done with it, not even turning it off.
    pub(super) is_locked: bool,
    pub(super) memory_mib: u64,
    pub(super) used_mib: u64,
}

impl Machine {
    pub(super) fn path(&self, rest: &str) -> String {
        format!("qemu/{}/{rest}", self.number)
    }

    /// Only whoever has the server can take the lock away.
    fn lock_error(&self) -> Error {
        let detail = format!("{}: qm unlock {}", self.name, self.number);
        Error::new(Code::ProxmoxLock, detail)
    }
}

pub(super) fn power(facts: &Value) -> Power {
    let lock = facts["lock"].as_str().unwrap_or_default();
    match (facts["status"].as_str(), facts["qmpstatus"].as_str(), lock) {
        (Some("running"), Some("running") | None, "") => Power::On,
        (Some("running"), ..) => Power::Moving,
        (_, _, "suspended") => Power::Saved,
        (_, _, "") => Power::Off,
        _ => Power::Moving,
    }
}

/// An amount as the server writes it, such as `3G` or `3080M`.
pub(super) fn size_mib(written: &str) -> Option<u64> {
    let units = [("M", 1), ("G", 1024), ("T", 1024 * 1024)];
    units.iter().find_map(|(unit, size)| {
        let number: u64 = written.strip_suffix(unit)?.parse().ok()?;
        Some(number * size)
    })
}

impl Proxmox {
    /// Machines whose name starts like this. The key only sees those of the labs.
    pub(super) fn machines(server: &Server, prefix: &str) -> Result<Vec<Machine>> {
        let found = server.all("qemu", &[("full", "1")])?;
        let number = |value: &Value| value.as_u64().unwrap_or(0);
        let found = found.iter().map(|facts| Machine {
            number: number(&facts["vmid"]),
            name: facts["name"].as_str().unwrap_or_default().to_string(),
            power: power(facts),
            is_stuck: facts["qmpstatus"] == "finish-migrate",
            is_locked: facts["status"] == "running" && facts["lock"] == "suspended",
            memory_mib: match number(&facts["balloon_min"]) {
                0 => number(&facts["maxmem"]) / MIB,
                own => own / MIB,
            },
            // What the system inside says that it uses is less than what it has already taken.
            used_mib: number(&facts["memhost"]).max(number(&facts["mem"])) / MIB,
        });
        Ok(found
            .filter(|machine| machine.name.starts_with(prefix))
            .collect())
    }

    pub(super) fn find_all(server: &Server, names: &[&str]) -> Result<Vec<Machine>> {
        let mut is_sure = false;
        let mut locked_since = None;
        loop {
            let mut found = Self::machines(server, &mark())?;
            let find = |name: &&str| {
                let at = found.iter().position(|machine| machine.name == **name);
                let at = at.ok_or_else(|| Error::new(Code::MissingMachine, name))?;
                Ok(found.swap_remove(at))
            };
            let found: Vec<Machine> = names.iter().map(find).collect::<Result<_>>()?;
            let numbers: Vec<_> = found.iter().map(|machine| machine.number).collect();
            if Self::settle(server, &numbers)? {
                // How they were could have changed.
                is_sure = false;
                locked_since = None;
                continue;
            }
            if let Some(locked) = found.iter().find(|machine| machine.is_locked) {
                // The server says that it has saved a machine before it goes off.
                if locked_since.get_or_insert_with(Instant::now).elapsed() > OFF_LIMIT {
                    return Err(locked.lock_error());
                }
                server.note_off();
                thread::sleep(Duration::from_millis(200));
                continue;
            }
            if !is_sure && found.iter().any(|machine| machine.is_stuck) {
                // The server could have ended with them just before it was asked what it was doing.
                is_sure = true;
                continue;
            }
            // The application could have ended while it kept a point of several machines.
            let stuck = found.iter().filter(|machine| machine.is_stuck);
            let stuck: Vec<_> = stuck.cloned().collect();
            if stuck.is_empty() {
                return Ok(found);
            }
            Self::run_all(server, &stuck, "status/suspend", TO_DISK)?;
        }
    }

    /// Waits until the server has ended what it was doing with some machines, such as what an
    /// application that was killed asked for. Says whether it was doing anything.
    pub(super) fn settle(server: &Server, numbers: &[u64]) -> Result<bool> {
        let start = Instant::now();
        let mut was_busy = false;
        loop {
            let doing = server.ask("GET", "tasks", &[("source", "active")])?;
            let is_own = |task: &&Value| {
                let number = task["id"].as_str().and_then(|id| id.parse().ok());
                // Whoever looks at its serial port can stay for as long as they want.
                let is_seen = task["type"] == "vncproxy";
                // One that has ended can still be in the list.
                !is_seen
                    && task["endtime"].is_null()
                    && number.is_some_and(|number| numbers.contains(&number))
            };
            let Some(task) = list(&doing).iter().find(is_own) else {
                return Ok(was_busy);
            };
            if start.elapsed() > SETTLE_LIMIT {
                return Err(Error::new(Code::Hypervisor, &task["upid"]));
            }
            was_busy = true;
            thread::sleep(Duration::from_millis(500));
        }
    }

    pub(super) fn find(server: &Server, name: &str) -> Result<Machine> {
        Ok(Self::find_all(server, &[name])?.remove(0))
    }

    /// Asks the same for several machines at once, and waits for all of them.
    pub(super) fn run_all(
        server: &Server,
        machines: &[Machine],
        path: &str,
        fields: server::Fields,
    ) -> Result<()> {
        if path == START || path.ends_with("rollback") {
            server.let_clean();
        }
        let paths: Vec<_> = machines.iter().map(|machine| machine.path(path)).collect();
        let done = server.run_all("POST", &paths, fields);
        if path == STOP || fields == TO_DISK {
            server.note_off();
        }
        // One that fails does not leave the others halfway.
        let done = machines.iter().zip(done).map(|(machine, done)| {
            // What an application that was killed asked for could have begun after looking.
            let is_on = |error: &Error| path == START && error.detail.contains("already running");
            if done.as_ref().is_err_and(is_on) {
                return Ok(());
            }
            done.map_err(|error| Error {
                detail: format!("{}: {}", machine.name, error.detail),
                ..error
            })
        });
        done.collect::<Vec<_>>().into_iter().collect()
    }

    pub(super) fn configure(
        server: &Server,
        machine: &Machine,
        fields: server::Fields,
    ) -> Result<()> {
        server.run("PUT", &machine.path("config"), fields)
    }

    pub(super) fn settings(server: &Server, machine: &Machine) -> Result<Value> {
        // Those that it has now, and not those that wait for the next start.
        server.ask("GET", &machine.path("config"), &[("current", "1")])
    }

    /// Those of a machine of anyone, who could be deleting it. Then the key can no longer see it.
    pub(super) fn settings_if_any(server: &Server, machine: &Machine) -> Result<Option<Value>> {
        let start = Instant::now();
        loop {
            let error = match Self::settings(server, machine) {
                Ok(settings) => return Ok(Some(settings)),
                Err(error) => error,
            };
            if error.code != Code::NoProxmoxPermission && !is_gone(&error) {
                return Err(error);
            }
            let now = Self::machines(server, &machine.name)?;
            if !now.iter().any(|now| now.number == machine.number) {
                return Ok(None);
            }
            // The list can take a moment to know it.
            if start.elapsed() > LIST_LIMIT {
                return Err(error);
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    /// Plugs or unplugs the card that goes to the internet.
    pub(super) fn connect_outside(server: &Server, machine: &Machine, on: bool) -> Result<()> {
        let settings = Self::settings(server, machine)?;
        for (name, card) in settings.as_object().into_iter().flatten() {
            let card = card.as_str().unwrap_or_default();
            let leads_outside = card
                .split(',')
                .any(|part| part == format!("bridge={OUTSIDE}"));
            if !name.starts_with("net") || !leads_outside {
                continue;
            }
            let parts = card
                .split(',')
                .filter(|part| !part.starts_with("link_down"));
            let mut wanted: Vec<_> = parts.collect();
            if !on {
                wanted.push("link_down=1");
            }
            let wanted = wanted.join(",");
            if wanted != card {
                Self::configure(server, machine, &[(name, &wanted)])?;
            }
        }
        Ok(())
    }

    /// Does something for which the machines cannot be saved, and leaves them as they were.
    pub(super) fn awake(
        server: &Server,
        machines: &[Machine],
        work: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let saved: Vec<Machine> = machines
            .iter()
            .filter(|machine| machine.power == Power::Saved)
            .cloned()
            .collect();
        if saved.is_empty() {
            return work();
        }
        Self::run_all(server, &saved, START, &[])?;
        let done = work();
        Self::save_all(server, &saved)?;
        done
    }

    /// Turns off a machine that the server does not let turn off: its own system does it.
    pub(super) fn ask_to_stop(server: &Server, machine: &Machine) -> Result<()> {
        let start = Instant::now();
        let _ = server.ask("POST", &machine.path("agent/shutdown"), &[]);
        loop {
            let now = Self::machines(server, &machine.name)?;
            if !now
                .iter()
                .any(|now| now.number == machine.number && now.is_locked)
            {
                server.note_off();
                return Ok(());
            }
            if start.elapsed() > STOP_LIMIT {
                return Err(machine.lock_error());
            }
            thread::sleep(Duration::from_secs(1));
        }
    }

    pub(super) fn destroy(server: &Server, machine: &Machine) -> Result<()> {
        let fields = [("purge", "1"), ("destroy-unreferenced-disks", "1")];
        server.run("DELETE", &format!("qemu/{}", machine.number), &fields)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    use super::*;
    use crate::client::Trust;
    use crate::system::keys::Secret;
    use serde_json::json;

    #[test]
    fn how_a_machine_is_depends_on_what_the_server_is_doing() {
        for (facts, wanted) in [
            (
                json!({ "status": "running", "qmpstatus": "running" }),
                Power::On,
            ),
            (
                json!({ "status": "running", "qmpstatus": "paused" }),
                Power::Moving,
            ),
            (
                json!({ "status": "running", "qmpstatus": "running", "lock": "snapshot" }),
                Power::Moving,
            ),
            (
                json!({ "status": "stopped", "lock": "suspended" }),
                Power::Saved,
            ),
            (
                json!({ "status": "stopped", "qmpstatus": "stopped" }),
                Power::Off,
            ),
            (
                json!({ "status": "stopped", "lock": "create" }),
                Power::Moving,
            ),
        ] {
            assert_eq!(power(&facts), wanted, "{facts}");
        }
    }

    /// A server that answers this to each request, in order: a part of its path, the status and the data.
    fn server(answers: Vec<(&'static str, u16, Value)>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let storage = json!([{ "storage": server::name(), "active": 1 }]);
        let door = [
            ("/nodes", 200, json!([{ "node": "one" }])),
            ("/storage", 200, storage),
        ];
        thread::spawn(move || {
            for (path, status, data) in door.into_iter().chain(answers) {
                let mut stream = BufReader::new(listener.accept().unwrap().0);
                let head = stream.by_ref().lines().map(|line| line.unwrap());
                let head: Vec<_> = head.take_while(|line| !line.is_empty()).collect();
                assert!(head[0].contains(path), "{head:?}");
                let what = if status == 200 { "data" } else { "message" };
                let body = json!({ what: data }).to_string();
                let size = body.len();
                let head = format!("HTTP/1.1 {status} -\r\nConnection: close");
                write!(
                    stream.get_mut(),
                    "{head}\r\nContent-Length: {size}\r\n\r\n{body}"
                )
                .unwrap();
            }
        });
        let address = server::Address {
            url,
            token: String::new(),
            trust: Trust::System,
        };
        Server::enter(address, Secret::new("")).unwrap()
    }

    #[test]
    fn a_machine_that_someone_deletes_meanwhile_is_not_a_failure() {
        let machine = json!({ "vmid": 100, "name": "one", "status": "stopped" });
        let other = json!({ "vmid": 101, "name": "one-more", "status": "stopped" });
        let server = server(vec![
            ("/qemu?", 200, json!([machine])),
            ("/qemu/100/config", 403, Value::Null),
            // The list still has it for a moment.
            ("/qemu?", 200, json!([machine, other])),
            ("/qemu/100/config", 403, Value::Null),
            ("/qemu?", 200, json!([other])),
            ("/qemu/100/config", 200, json!({ "net0": "tag=7" })),
            ("/qemu/100/config", 500, Value::Null),
        ]);
        let found = Proxmox::machines(&server, "one").unwrap().remove(0);
        let ask = || Proxmox::settings_if_any(&server, &found);
        assert!(ask().unwrap().is_none());
        assert_eq!(ask().unwrap().unwrap()["net0"], "tag=7");
        assert_eq!(ask().unwrap_err().code, Code::Hypervisor);
    }

    #[test]
    fn a_disk_that_someone_deletes_meanwhile_is_not_a_failure() {
        let gone = "qemu-img: Could not open 'a.qcow2': Could not open 'a.qcow2': No such file or directory";
        let server = server(vec![
            ("/content?", 500, json!(gone)),
            ("/content?", 200, json!([{ "volid": "labs:import/one" }])),
            ("/content?", 500, json!("another problem")),
        ]);
        assert_eq!(server.files("import").unwrap(), ["one"]);
        let error = server.files("import").unwrap_err();
        assert_eq!(error.code, Code::Hypervisor);
    }

    #[test]
    fn a_machine_that_is_still_going_off_is_not_locked() {
        let leaving = json!({
            "vmid": 100, "name": "learning-platform-one", "status": "running", "lock": "suspended",
        });
        let saved = json!({
            "vmid": 100, "name": "learning-platform-one", "status": "stopped", "lock": "suspended",
        });
        let nothing = json!([]);
        let server = server(vec![
            ("/qemu?", 200, json!([leaving])),
            ("/tasks", 200, nothing.clone()),
            ("/qemu?", 200, json!([leaving])),
            ("/tasks", 200, nothing.clone()),
            ("/qemu?", 200, json!([saved])),
            ("/tasks", 200, nothing),
        ]);
        let found = Proxmox::find(&server, "learning-platform-one").unwrap();
        assert_eq!(found.power, Power::Saved);
    }

    #[test]
    fn sizes_are_read_as_the_server_writes_them() {
        assert_eq!(size_mib("3G"), Some(3072));
        assert_eq!(size_mib("3080M"), Some(3080));
        assert_eq!(size_mib("1T"), Some(1024 * 1024));
        assert_eq!(size_mib(""), None);
        assert_eq!(size_mib("ñ"), None);
    }
}
