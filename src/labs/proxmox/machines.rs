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
    /// What it had in its memory was of no use, and the server leaves it waiting for ever.
    is_hung: bool,
    /// The server gave up while it made it go on. It works, but the server does not let anything be
    /// done with it, not even turning it off.
    is_half_saved: bool,
    /// The server does not let anything be done with it until it ends what it was doing.
    is_locked: bool,
    in_backup: bool,
    pub(super) memory_mib: u64,
    pub(super) used_mib: u64,
}

impl Machine {
    pub(super) fn path(&self, rest: &str) -> String {
        format!("qemu/{}/{rest}", self.number)
    }

    /// Whether a task of the server is doing something with it.
    fn is_in(&self, task: &Value) -> bool {
        // A backup of several machines does not say which ones.
        let is_common = is_backup(task) && number_of(task).is_none();
        number_of(task) == Some(self.number) || (is_common && self.in_backup)
    }

    /// Only whoever has the server can take the lock away.
    fn lock_error(&self) -> Error {
        let detail = format!("{}: qm unlock {}", self.name, self.number);
        Error::new(Code::ProxmoxLock, detail)
    }
}

fn is_backup(task: &Value) -> bool {
    task["type"] == "vzdump"
}

/// The machine of a task, if it is of only one.
fn number_of(task: &Value) -> Option<u64> {
    task["id"].as_str()?.parse().ok()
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
            is_hung: facts["qmpstatus"] == "prelaunch",
            is_half_saved: facts["status"] == "running" && facts["lock"] == "suspended",
            is_locked: !matches!(facts["lock"].as_str(), None | Some("" | "suspended")),
            in_backup: facts["lock"] == "backup",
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
        let mut leaving_since = None;
        loop {
            let found = Self::settled(server, None, || {
                let mut found = Self::machines(server, &mark())?;
                let find = |name: &&str| {
                    let at = found.iter().position(|machine| machine.name == **name);
                    let at = at.ok_or_else(|| Error::new(Code::MissingMachine, name))?;
                    Ok(found.swap_remove(at))
                };
                names.iter().map(find).collect()
            })?;
            if let Some(leaving) = found.iter().find(|machine| machine.is_half_saved) {
                // The server says that it has saved a machine before it goes off.
                if leaving_since.get_or_insert_with(Instant::now).elapsed() > OFF_LIMIT {
                    return Err(leaving.lock_error());
                }
                server.note_off();
                thread::sleep(Duration::from_millis(200));
                continue;
            }
            let those = |is_one: fn(&Machine) -> bool| -> Vec<Machine> {
                let those = found.iter().filter(|machine| is_one(machine));
                those.cloned().collect()
            };
            // The application could have ended while it kept a point of several machines.
            let stuck = those(|machine| machine.is_stuck);
            let hung = those(|machine| machine.is_hung);
            if stuck.is_empty() && hung.is_empty() {
                return Ok(found);
            }
            Self::run_all(server, &stuck, "status/suspend", TO_DISK)?;
            Self::run_all(server, &hung, STOP, &[])?;
        }
    }

    /// Some machines, once the server has ended what it was doing with them, such as what an application
    /// that was killed asked for. One that it is still making cannot be seen, so its number is needed.
    fn settled(
        server: &Server,
        making: Option<u64>,
        look: impl Fn() -> Result<Vec<Machine>>,
    ) -> Result<Vec<Machine>> {
        let start = Instant::now();
        let mut is_sure = false;
        loop {
            let found = look()?;
            let doing = server.ask("GET", "tasks", &[("source", "active")])?;
            let is_own = |task: &&Value| {
                // Whoever looks at its serial port can stay for as long as they want.
                let is_seen = task["type"] == "vncproxy";
                let is_making = making.is_some() && number_of(task) == making;
                // One that has ended can still be in the list.
                !is_seen
                    && task["endtime"].is_null()
                    && (is_making || found.iter().any(|machine| machine.is_in(task)))
            };
            if let Some(task) = list(&doing).iter().find(is_own) {
                if start.elapsed() > SETTLE_LIMIT {
                    let code = match is_backup(task) {
                        true => Code::ProxmoxBackup,
                        false => Code::Hypervisor,
                    };
                    return Err(Error::new(code, &task["upid"]));
                }
                is_sure = false;
                thread::sleep(Duration::from_millis(500));
                continue;
            }
            let is_left =
                |machine: &Machine| machine.is_locked || machine.is_stuck || machine.is_hung;
            if !is_sure && (making.is_some() || found.iter().any(is_left)) {
                // The server could have ended with them just before it was asked what it was doing.
                is_sure = true;
                continue;
            }
            // One that lost the power leaves them locked, and nothing is going to change that.
            return match found.iter().find(|machine| machine.is_locked) {
                Some(locked) => Err(locked.lock_error()),
                None => Ok(found),
            };
        }
    }

    /// Those with exactly this name, if there is any.
    pub(super) fn named(server: &Server, name: &str) -> Result<Vec<Machine>> {
        let found = Self::machines(server, name)?.into_iter();
        Ok(found.filter(|machine| machine.name == name).collect())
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
        Self::go_on(server, &saved)?;
        let done = work();
        Self::save_all(server, &saved)?;
        done
    }

    /// Turns off a machine that the server does not let turn off: its own system does it.
    fn ask_to_stop(server: &Server, machine: &Machine) -> Result<()> {
        let start = Instant::now();
        let _ = server.ask("POST", &machine.path("agent/shutdown"), &[]);
        loop {
            let now = Self::machines(server, &machine.name)?;
            if !now
                .iter()
                .any(|now| now.number == machine.number && now.is_half_saved)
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

    /// Deletes what there is with a name. The number is that of one that the server could be still making.
    pub(super) fn destroy(server: &Server, name: &str, making: Option<u64>) -> Result<()> {
        for machine in Self::settled(server, making, || Self::named(server, name))? {
            if machine.is_half_saved {
                Self::ask_to_stop(server, &machine)?;
            } else if matches!(machine.power, Power::On | Power::Moving) {
                let _ = server.run("POST", &machine.path(STOP), &[]);
            }
            let fields = [("purge", "1"), ("destroy-unreferenced-disks", "1")];
            server.run("DELETE", &format!("qemu/{}", machine.number), &fields)?;
        }
        Ok(())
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

    /// A server that answers this to each request, in order: a part of its path, the status and the data,
    /// or all that it says if it fails.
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
                // Closed without reading all that was sent, the answer would be lost.
                let size = head.iter().find_map(|line| {
                    let (name, size) = line.split_once(": ")?;
                    let is_size = name.eq_ignore_ascii_case("content-length");
                    is_size.then(|| size.parse().unwrap())
                });
                stream.read_exact(&mut vec![0; size.unwrap_or(0)]).unwrap();
                let body = match status {
                    200 => json!({ "data": data }).to_string(),
                    _ => data.to_string(),
                };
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
    fn what_a_busy_server_begins_without_listing_it_is_not_asked_for_again() {
        let begun = |start: &str, number: u64| {
            let task =
                format!("UPID:one:00000001:00000002:{start}:qmcreate:{number}:labs@pve!key:");
            json!({ "msg": format!("starting task {task}") })
        };
        let busy = "can't lock file '/var/log/pve/tasks/.active.lock' - got timeout\n";
        let ended = json!({ "status": "stopped", "exitstatus": "OK" });
        let log = json!([
            { "msg": "end task UPID:one:00000001:00000002:000003E8:qmstart:101:labs@pve!key: OK" },
            begun("000003E8", 102),
            begun("000003E7", 101),
            begun("00000384", 101),
        ]);
        let server = server(vec![
            ("/nodes/one/qemu ", 500, json!({ "message": busy })),
            ("/nodes/one/time", 200, json!({ "time": 1000 })),
            ("/cluster/log", 200, log),
            ("%3A000003E7%3Aqmcreate%3A101%3A", 200, ended),
        ]);
        server.run("POST", "qemu", &[("vmid", "101")]).unwrap();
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
            ("/content?", 500, json!({ "message": gone })),
            ("/content?", 200, json!([{ "volid": "labs:import/one" }])),
            ("/content?", 500, json!({ "message": "another problem" })),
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
    fn a_lock_that_nobody_is_going_to_take_away_is_told() {
        let task = |kind: &str| json!([{ "type": kind, "id": "", "upid": "UPID:one" }]);
        for lock in [
            "create",
            "snapshot",
            "rollback",
            "clone",
            "suspending",
            "backup",
        ] {
            let locked = json!([{
                "vmid": 100, "name": "learning-platform-one", "status": "stopped", "lock": lock,
            }]);
            let looks = || {
                vec![
                    ("/qemu?", 200, locked.clone()),
                    // What it does with other machines does not matter.
                    ("/tasks", 200, task("qmstart")),
                    ("/qemu?", 200, locked.clone()),
                    ("/tasks", 200, json!([])),
                ]
            };
            let found = Proxmox::find(&server(looks()), "learning-platform-one");
            let error = found.err().unwrap();
            assert_eq!(error.code, Code::ProxmoxLock, "{lock}");
            assert!(error.detail.ends_with("qm unlock 100"), "{error}");
            // It is not asked to delete it either.
            let error = Proxmox::destroy(&server(looks()), "learning-platform-one", None);
            assert_eq!(error.unwrap_err().code, Code::ProxmoxLock, "{lock}");
        }
    }

    #[test]
    fn one_that_the_server_ends_making_while_it_is_looked_at_is_also_deleted() {
        let made = json!([{
            "vmid": 100, "name": "learning-platform-one", "status": "stopped",
        }]);
        let server = server(vec![
            // It is not there yet, and when the server is asked it has just ended.
            ("/qemu?", 200, json!([])),
            ("/tasks", 200, json!([])),
            ("/qemu?", 200, made),
            ("/tasks", 200, json!([])),
            // It is asked to delete it, whatever it answers.
            ("/qemu/100", 500, json!([])),
        ]);
        let asked = Proxmox::destroy(&server, "learning-platform-one", Some(100));
        assert_eq!(asked.unwrap_err().code, Code::Hypervisor);
    }

    #[test]
    fn a_machine_in_a_backup_of_many_is_waited_for() {
        let machine = |lock: &str| {
            json!([{
                "vmid": 100, "name": "learning-platform-one", "status": "stopped", "lock": lock,
            }])
        };
        // It does not say which machines it is of.
        let backup = json!([{ "type": "vzdump", "id": "", "upid": "UPID:one" }]);
        let server = server(vec![
            ("/qemu?", 200, machine("backup")),
            ("/tasks", 200, backup.clone()),
            ("/qemu?", 200, machine("backup")),
            ("/tasks", 200, backup.clone()),
            // It goes on with the others.
            ("/qemu?", 200, machine("")),
            ("/tasks", 200, backup),
        ]);
        let found = Proxmox::find(&server, "learning-platform-one").unwrap();
        assert_eq!(found.power, Power::Off);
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
