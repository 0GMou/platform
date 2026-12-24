//! The labs with machines that only exist in memory, so that they can be tested on any computer.
//! `hyperv.rs` does it with real ones.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use std::{fs, thread};

use common::{Catalog, wait, workspace};
use platform::activity;
use platform::app::App;
use platform::error::{Code, Error, Result};
use platform::labs::images;
use platform::labs::provider::{Capacity, Found, Inventory, NewMachine, Power, Provider, Stream};
use serde_json::{Value, json};

/// What a machine has inside, as far as the exercises of the tests need.
#[derive(Clone, Default)]
struct Inside {
    groups: BTreeSet<String>,
    /// Number and groups of each user.
    users: BTreeMap<String, (String, Vec<String>)>,
    files: BTreeMap<String, String>,
    services: BTreeSet<String>,
}

impl Inside {
    /// Returns the exit code. Of what is written in a file, only the last line stays.
    fn run(&mut self, command: &str) -> i64 {
        if let Some((start, path)) = command.rsplit_once('>')
            && let Some(text) = start.split('\'').nth(1)
        {
            self.files.insert(path.trim().into(), text.into());
            return 0;
        }
        let words: Vec<&str> = command.split_whitespace().collect();
        match words[..] {
            ["systemctl", "enable", "--now", service] => {
                let name = service.trim_end_matches(".service");
                i64::from(!self.services.insert(name.into()))
            }
            ["getent", "hosts", name] => i64::from(!self.hosts().contains(name)),
            ["groupadd", name] => i64::from(!self.groups.insert(name.into())),
            ["useradd", "-m", "-u", number, "-G", group, name] => {
                let user = (number.into(), vec![name.into(), group.into()]);
                self.users.insert(name.into(), user);
                i64::from(!self.groups.contains(group))
            }
            ["userdel", "-r", name, ..] => i64::from(self.users.remove(name).is_none()),
            _ => 0,
        }
    }

    fn hosts(&self) -> &str {
        self.files.get("/etc/hosts").map_or("", String::as_str)
    }

    fn answer(&mut self, request: &Value) -> Value {
        let text = |name: &str| request[name].as_str().unwrap_or_default();
        match text("do") {
            "run" => {
                let code = self.run(text("command"));
                json!({ "code": code, "output": self.hosts(), "errors": "" })
            }
            "script" => json!({ "code": 0, "output": "", "errors": "" }),
            "write" => json!({}),
            "service" => {
                let [running, enabled] = match self.services.contains(text("name")) {
                    true => ["active", "enabled"],
                    false => ["inactive", "disabled"],
                };
                json!({ "running": running, "enabled": enabled })
            }
            "group" => json!({ "exists": self.groups.contains(text("name")) }),
            "user" => match self.users.get(text("name")) {
                Some((number, groups)) => {
                    json!({ "exists": true, "uid": number, "groups": groups })
                }
                None => json!({ "exists": false }),
            },
            "file" if self.files.contains_key(text("path")) => {
                json!({ "exists": true, "type": "file", "content": self.files[text("path")] })
            }
            "file" => {
                let owner = text("path").strip_prefix("/home/").unwrap_or_default();
                match self.users.contains_key(owner) {
                    true => json!({ "exists": true, "type": "directory", "owner": owner }),
                    false => json!({ "exists": false }),
                }
            }
            other => json!({ "error": other }),
        }
    }
}

struct Made {
    id: String,
    power: Power,
    memory_mib: u64,
    /// The least that it has had while it was on.
    least_mib: u64,
    has_internet: bool,
    /// It does not come back when it is restarted.
    breaks: bool,
    starts: u64,
    inside: Inside,
    points: BTreeMap<String, Inside>,
}

#[derive(Default)]
struct State {
    machines: BTreeMap<String, Made>,
    networks: BTreeSet<String>,
    /// The machines start, but nothing answers inside.
    silent: bool,
    without_internet: bool,
    /// Memory of the computer, for the machines and what is always left free.
    memory_mib: Option<u64>,
    /// What each machine uses of its own.
    used_mib: u64,
    /// Which machine tried to reach which address.
    reached: Vec<(String, String)>,
}

impl State {
    fn free_memory(&self) -> u64 {
        let on = self
            .machines
            .values()
            .filter(|made| made.power == Power::On);
        let taken: u64 = on.map(|made| made.memory_mib).sum();
        self.memory_mib.unwrap_or(16 * 1024).saturating_sub(taken)
    }

    /// The only machine whose name ends like this.
    fn machine(&mut self, id: &str) -> &mut Made {
        let mut machines = self.machines.iter_mut();
        let found = machines.find(|(name, _)| name.ends_with(id));
        found.unwrap().1
    }
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

impl Fake {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn change<T>(&self, name: &str, work: impl FnOnce(&mut Made) -> T) -> Result<T> {
        let mut state = self.state();
        let machine = state.machines.get_mut(name);
        Ok(work(
            machine.ok_or_else(|| Error::new(Code::Hypervisor, name))?,
        ))
    }

    /// Something that the learner does in the only machine.
    fn learner(&self, command: &str) {
        self.learner_in("", command);
    }

    fn learner_in(&self, machine: &str, command: &str) {
        let mut state = self.state();
        let code = state.machine(machine).inside.run(command);
        assert_eq!(code, 0, "{command}");
    }

    fn names(&self) -> Vec<String> {
        let state = self.state();
        state
            .machines
            .keys()
            .chain(&state.networks)
            .cloned()
            .collect()
    }
}

impl Provider for Fake {
    fn name(&self) -> &'static str {
        "hyper-v"
    }

    fn check(&self) -> Result<()> {
        Ok(())
    }

    fn capacity(&self, _: &Path) -> Result<Capacity> {
        Ok(Capacity {
            memory_mib: self.state().free_memory(),
            processors: 8,
            disk_mib: 1024 * 1024,
        })
    }

    fn import(&self, disk: &Path, target: &Path) -> Result<PathBuf> {
        let target = target.with_extension("base");
        fs::copy(disk, &target)?;
        Ok(target)
    }

    fn check_internet(&self) -> Result<()> {
        match self.state().without_internet {
            true => Err(Error::new(Code::NoInternet, "")),
            false => Ok(()),
        }
    }

    fn create_network(&self, name: &str) -> Result<()> {
        self.state().networks.insert(name.into());
        Ok(())
    }

    fn create_machine(&self, machine: &NewMachine) -> Result<String> {
        assert!(machine.base.is_file() && machine.seed.is_file());
        let mut state = self.state();
        for (network, _) in &machine.cards {
            assert!(state.networks.contains(*network));
        }
        let id = format!("id of {}", machine.name);
        let made = Made {
            id: id.clone(),
            power: Power::Off,
            memory_mib: machine.memory_mib,
            least_mib: u64::MAX,
            has_internet: machine.internet.is_some(),
            breaks: false,
            starts: 0,
            inside: Inside::default(),
            points: BTreeMap::new(),
        };
        assert!(state.machines.insert(machine.name.into(), made).is_none());
        Ok(id)
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let state = self.state();
        let machines = state.machines.iter();
        let found = machines
            .filter(|(name, _)| name.starts_with(prefix))
            .map(|(name, made)| Found {
                name: name.clone(),
                id: made.id.clone(),
                power: made.power,
                memory_mib: made.memory_mib,
                points: made.points.keys().cloned().collect(),
            });
        let networks = state.networks.iter();
        Ok(Inventory {
            machines: found.collect(),
            networks: networks
                .filter(|name| name.starts_with(prefix))
                .cloned()
                .collect(),
        })
    }

    fn start(&self, machines: &[&str]) -> Result<()> {
        for machine in machines {
            let free = self.state().free_memory();
            self.change(machine, |made| {
                assert!(made.power != Power::On && made.memory_mib <= free);
                if made.power == Power::Off {
                    made.starts += 1;
                }
                made.power = Power::On;
                made.least_mib = made.least_mib.min(made.memory_mib);
            })?;
        }
        Ok(())
    }

    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()> {
        self.change(machine, |made| {
            assert!(made.power != Power::Saved);
            made.memory_mib = memory_mib;
            if made.power == Power::On {
                made.least_mib = made.least_mib.min(memory_mib);
            }
        })
    }

    fn save(&self, machines: &[&str]) -> Result<()> {
        for machine in machines {
            self.change(machine, |made| made.power = Power::Saved)?;
        }
        Ok(())
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        self.change(machine, |made| made.power = Power::Off)
    }

    fn eject(&self, machine: &str) -> Result<()> {
        self.change(machine, |_| ())
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        for machine in machines {
            self.change(machine, |made| {
                made.points.insert(point.into(), made.inside.clone());
            })?;
        }
        Ok(())
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        for machine in machines {
            self.change(machine, |made| {
                made.inside = made.points[point].clone();
                made.power = Power::Saved;
            })?;
        }
        Ok(())
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        self.change(machine, |made| drop(made.points.remove(point)))
    }

    fn remove_machine(&self, machine: &str, _: &Path) -> Result<()> {
        self.state().machines.remove(machine);
        Ok(())
    }

    fn remove_network(&self, name: &str) -> Result<()> {
        self.state().networks.remove(name);
        Ok(())
    }

    fn connect(&self, id: &str, _: u32, _: Duration) -> Result<Box<dyn Stream>> {
        let state = self.state();
        let mut machines = state.machines.iter();
        let found = machines.find(|(_, made)| made.id == id && made.power == Power::On);
        match found {
            Some((name, _)) if !state.silent => Ok(Box::new(Line {
                fake: self.clone(),
                machine: name.clone(),
                asked: Vec::new(),
                answer: None,
            })),
            _ => Err(Error::new(Code::NoAnswer, id)),
        }
    }

    fn proxy(&self, machine: &str, port: u32) -> String {
        format!("connect {machine} {port}")
    }
}

/// A connection with the agent of a machine.
struct Line {
    fake: Fake,
    machine: String,
    asked: Vec<u8>,
    answer: Option<Cursor<Vec<u8>>>,
}

impl Write for Line {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.asked.write(content)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Line {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if self.answer.is_none() {
            let first = self.asked.split(|byte| *byte == b'\n').next().unwrap();
            let request: Value = serde_json::from_slice(first)?;
            let command = request["command"].as_str().unwrap_or_default();
            if request["do"] == "reach" {
                let address = request["address"].as_str().unwrap_or_default().to_string();
                let mut state = self.fake.state();
                state.reached.push((self.machine.clone(), address));
                let mut machines = state.machines.values();
                let open = machines.any(|made| made.inside.services.contains("web"));
                self.answer = Some(Cursor::new(
                    format!("{}\n", json!({ "open": open })).into_bytes(),
                ));
                drop(state);
                return self.read(target);
            }
            let used = self.fake.state().used_mib;
            let answer = self.fake.change(&self.machine, |made| {
                if command.contains("MemAvailable") {
                    let unused = made.memory_mib.saturating_sub(used);
                    return json!({ "code": 0, "output": unused.to_string() });
                }
                if command.contains("reboot") {
                    if made.breaks {
                        return Value::Null;
                    }
                    made.starts += 1;
                }
                if command.contains("poweroff") {
                    made.power = Power::Off;
                }
                match request["do"] == "hello" {
                    true => json!({ "boot": made.starts.to_string() }),
                    false => made.inside.answer(&request),
                }
            });
            let answer = answer.map_err(|error| io::Error::other(error.to_string()))?;
            if answer.is_null() {
                return Err(io::Error::other("it does not answer"));
            }
            self.answer = Some(Cursor::new(format!("{answer}\n").into_bytes()));
        }
        self.answer.as_mut().unwrap().read(target)
    }
}

/// The application with a certification, whose image is here.
struct Bench {
    fake: Fake,
    app: Arc<App>,
    catalog: Catalog,
    folder: PathBuf,
    key: String,
}

const IMAGE: &str = "certifications/single-server/images/debian.toml";
const SERVER: &str = "certifications/single-server/labs/server.toml";

/// With that of a single server.
fn bench(name: &str) -> Bench {
    bench_with(name, "single-server", &[])
}

/// `changes` are texts of the files of the catalog, with what replaces them.
fn bench_with(name: &str, id: &str, changes: &[(&str, &str, &str)]) -> Bench {
    let folder = workspace(name);
    let catalog = Catalog::serve(&folder);
    // Nothing is downloaded in the tests.
    catalog.publish(IMAGE, "https://cloud.debian.org", "https://127.0.0.1:1");
    for (file, from, to) in changes {
        catalog.publish(file, from, to);
    }

    let fake = Fake::default();
    let app = reopen(&folder, &fake);
    app.link(&catalog.address).unwrap();
    let key = catalog.key(id);
    app.install(&key).unwrap();
    wait(&app);
    let bench = Bench {
        fake,
        app,
        catalog,
        folder,
        key,
    };
    bench.place_image();
    bench
}

fn reopen(folder: &Path, fake: &Fake) -> Arc<App> {
    let app = common::open_with(&folder.join("app"), Some(Arc::new(fake.clone())));
    wait(&app);
    app
}

impl Bench {
    /// Leaves the image as if it had been downloaded before.
    fn place_image(&self) {
        let content = self.app.content(&self.key, "es").unwrap();
        let source = &content.resolved["images"]["debian"]["sources"][0];
        let name = images::id(source);
        let images = &self.app.paths.images;
        fs::write(images.join(&name).with_extension("base"), "disk").unwrap();
        fs::write(
            images.join(&name).with_extension("json"),
            r#"{"title":"Small"}"#,
        )
        .unwrap();
    }

    fn remove_image(&self) {
        let image = self.app.labs().unwrap()["images"][0]["id"].clone();
        self.app.remove_image(image.as_str().unwrap()).unwrap();
    }

    fn ask(&self, id: &str, attempt: Option<i64>) {
        let opened = self.app.open_exercise(&self.key, id, "es", attempt);
        opened.unwrap();
    }

    fn exercise(&self, id: &str) -> Value {
        wait(&self.app);
        self.app.exercise(&self.key, id, "es").unwrap()
    }

    fn open(&self, id: &str) -> Value {
        self.ask(id, None);
        let view = self.exercise(id);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view
    }

    fn labs(&self) -> Vec<Value> {
        wait(&self.app);
        self.app.labs().unwrap()["labs"].as_array().unwrap().clone()
    }

    fn lab(&self) -> String {
        self.labs()[0]["id"].as_str().unwrap().to_string()
    }

    fn grade(&self, id: &str) -> Value {
        self.app.grade(&self.lab()).unwrap();
        let view = self.exercise(id);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view["attempt"].clone()
    }

    fn value(&self, name: &str) -> String {
        self.app.lab(&self.lab()).unwrap().values["crew"][name].clone()
    }

    fn create_user(&self) {
        let [number, team, user] = ["number", "team", "user"].map(|name| self.value(name));
        self.fake
            .learner(&format!("useradd -m -u {number} -G {team} {user}"));
    }

    fn state(&self, id: &str) -> Value {
        let certification = self.app.certification(&self.key, "es").unwrap();
        let blocks = certification["blocks"].as_array().unwrap().iter();
        let mut exercises = blocks.flat_map(|block| block["exercises"].as_array().unwrap());
        exercises.find(|exercise| exercise["id"] == id).unwrap()["state"].clone()
    }

    fn assert_nothing_left(&self) {
        wait(&self.app);
        assert_eq!(self.fake.names(), Vec::<String>::new());
        for folder in ["labs", "staging"] {
            let mut files = fs::read_dir(self.folder.join("app").join(folder)).unwrap();
            assert!(files.next().is_none(), "{folder}");
        }
    }
}

#[test]
fn an_exercise_is_made_solved_graded_and_deleted() {
    let bench = bench("exercise");
    let before = bench.exercise("create-user");
    assert_eq!(before["plan"]["apply"], json!(["Crear un grupo"]));
    assert_eq!(before["needs"]["memory-mib"], 512);
    assert_eq!(before["needs"]["download-mib"], 0);
    assert!(before["attempt"].is_null() && before["lab"].is_null());

    let view = bench.open("create-user");
    let statement = view["attempt"]["statement"].as_str().unwrap();
    assert!(statement.contains(&bench.value("user")) && !statement.contains("{{"));
    assert_eq!(view["lab"]["machines"][0]["power"], "on");
    assert_eq!(view["lab"]["done"], json!(["Crear un grupo"]));
    // The hints come one by one, and the solution after them.
    let attempt = view["attempt"]["id"].as_i64().unwrap();
    assert_eq!(view["attempt"]["hints"], json!([]));
    for (hints, has_solution) in [(1, false), (2, false), (2, true)] {
        platform::exercise::hint(&bench.app.store, attempt).unwrap();
        let view = bench.exercise("create-user")["attempt"].clone();
        assert_eq!(view["hints"].as_array().unwrap().len(), hints);
        assert_eq!(view["solution"].is_string(), has_solution);
    }

    assert_eq!(bench.state("create-user"), "new");
    let failed = bench.grade("create-user");
    assert_eq!(failed["points"], 0.0);
    assert_eq!(
        failed["objectives"][0]["result"]["reasons"][0]["property"],
        "exists"
    );
    assert_eq!(bench.state("create-user"), "failed");
    bench.create_user();
    let passed = bench.grade("create-user");
    // Only what this version can check counts.
    assert_eq!(
        (&passed["points"], &passed["maximum"]),
        (&json!(3.0), &json!(3.0))
    );
    assert_eq!(passed["objectives"][2]["supported"], false);
    assert!(passed["objectives"][2]["result"].is_null());
    assert_eq!(bench.state("create-user"), "passed");

    let done = activity::list(&bench.app.store).unwrap();
    assert!(done.iter().all(|task| task["state"] == "done"), "{done:?}");
    bench.app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
    assert_eq!(bench.state("create-user"), "passed");
    let image = bench.app.labs().unwrap()["images"][0].clone();
    assert_eq!(
        (&image["title"], &image["used"]),
        (&json!("Small"), &json!(false))
    );
    bench.remove_image();
    assert_eq!(bench.app.labs().unwrap()["images"], json!([]));
}

#[test]
fn the_exercises_of_a_scenario_follow_their_order() {
    let bench = bench("order");
    let first = bench.open("create-user");
    let lab = bench.lab();
    let statement = first["attempt"]["statement"].clone();
    // What is not finished is taken back before another one.
    bench.create_user();
    let plan = bench.exercise("delete-user")["plan"].clone();
    assert_eq!(plan["abandons"], "Crear un usuario");
    bench.open("delete-user");
    assert_eq!(bench.lab(), lab);
    bench
        .fake
        .learner(&format!("userdel -r {}", bench.value("user")));
    let attempt = bench.grade("delete-user");
    assert_eq!(attempt["points"], attempt["maximum"]);

    // The user existed before, so the lab starts from the beginning with the same values.
    assert_eq!(bench.exercise("create-user")["plan"]["again"], true);
    let again = bench.open("create-user");
    assert_ne!(bench.lab(), lab);
    assert_eq!(again["attempt"]["statement"], statement);
    assert_eq!(bench.fake.state().machines.len(), 1);

    // An old attempt can be repeated with its values, but not in another version.
    bench.grade("create-user");
    let id = again["attempt"]["id"].as_i64().unwrap();
    bench.app.delete_lab(&bench.lab()).unwrap();
    wait(&bench.app);
    bench.ask("create-user", Some(id));
    assert_eq!(
        bench.exercise("create-user")["attempt"]["statement"],
        statement
    );
    let file = "certifications/single-server/certification.toml";
    bench.catalog.publish(file, "\"1.1.0\"", "\"1.2.0\"");
    bench.app.refresh().unwrap();
    wait(&bench.app);
    bench.app.install(&bench.key).unwrap();
    wait(&bench.app);
    let other = bench
        .app
        .open_exercise(&bench.key, "create-user", "es", Some(id));
    assert_eq!(other.unwrap_err().code, Code::OtherVersion);
}

#[test]
fn a_lab_goes_back_to_its_points() {
    let bench = bench("points");
    let view = bench.open("create-user");
    let (lab, attempt) = (bench.lab(), &view["attempt"]["id"]);
    bench.app.save_point(&lab, "Before").unwrap();
    bench.create_user();
    assert_eq!(bench.grade("create-user")["points"], 3.0);
    let point = bench.labs()[0]["points"][0].clone();
    assert_eq!(point["title"], "Before");
    let id = point["id"].as_str().unwrap();
    bench.app.restore_point(&lab, id).unwrap();
    // The attempt that was right has ended, and this goes on in another one.
    let view = bench.exercise("create-user");
    assert_ne!(&view["attempt"]["id"], attempt);
    assert_eq!(bench.grade("create-user")["points"], 0.0);
    bench.app.remove_point(&lab, id).unwrap();
    assert_eq!(bench.labs()[0]["points"], json!([]));

    // Starting again also goes back, and does not gather points that nobody will use.
    for _ in 0..3 {
        bench.create_user();
        bench.open("create-user");
        assert_eq!(bench.grade("create-user")["points"], 0.0);
    }
    let points = bench
        .fake
        .state()
        .machines
        .values()
        .next()
        .unwrap()
        .points
        .len();
    assert_eq!(points, 1);
}

#[test]
fn what_fails_leaves_nothing() {
    let bench = bench("failures");
    let fails = |expected: Code| {
        bench.ask("create-user", None);
        let problem = bench.exercise("create-user")["problem"].clone();
        assert_eq!(problem["error"], expected.name(), "{problem}");
        bench.assert_nothing_left();
    };
    // Less than the declared minimum and what the computer needs.
    bench.fake.state().memory_mib = Some(1024 + 511);
    fails(Code::NotEnoughMemory);
    bench.fake.state().memory_mib = None;
    bench.remove_image();
    fails(Code::Offline);
    bench.place_image();

    bench.fake.state().silent = true;
    bench.ask("create-user", None);
    while bench.fake.state().machines.is_empty() {
        thread::sleep(Duration::from_millis(5));
    }
    let place = bench.app.labs().unwrap()["labs"][0]["place"].clone();
    bench.app.cancel(place.as_str().unwrap());
    // The learner has asked for it, so it is not shown as a problem.
    assert!(bench.exercise("create-user")["problem"].is_null());
    let last = activity::list(&bench.app.store).unwrap().remove(0);
    assert_eq!(last["problem"], "cancelled");
    bench.assert_nothing_left();
}

#[test]
fn opening_it_again_ends_what_was_halfway_and_touches_nothing_else() {
    let bench = bench("recovery");
    bench.open("create-user");
    // Those of another program, and those of another copy of this one.
    let prefix = bench.fake.names()[0].split('-').next().unwrap().to_string();
    for name in ["other", &format!("{prefix}-machine")] {
        bench.fake.state().networks.insert(name.into());
    }
    let labs = bench.folder.join("app/labs");
    let record = labs.join(bench.lab()).join("lab.json");
    bench.app.stop_labs().unwrap();
    let power = |fake: &Fake| fake.state().machines.values().next().unwrap().power;
    assert_eq!(power(&bench.fake), Power::Saved);

    let again = reopen(&bench.folder, &bench.fake);
    assert_eq!(again.labs().unwrap()["labs"].as_array().unwrap().len(), 1);
    again
        .change_settings(&json!({ "labs-on-close": "keep" }))
        .unwrap();
    let lab = again.labs().unwrap()["labs"][0]["id"].clone();
    again.change_power(lab.as_str().unwrap(), "on").unwrap();
    wait(&again);
    again.stop_labs().unwrap();
    assert_eq!(power(&bench.fake), Power::On);

    let text = fs::read_to_string(&record).unwrap();
    let mut content: Value = serde_json::from_str(&text).unwrap();
    content["complete"] = json!(false);
    fs::write(&record, content.to_string()).unwrap();
    let again = reopen(&bench.folder, &bench.fake);
    assert_eq!(again.labs().unwrap()["labs"], json!([]));
    assert_eq!(bench.fake.names().len(), 2);
}

#[test]
fn what_this_version_cannot_do_is_known_before() {
    let bench = bench("limits");
    let key = bench.catalog.key("other-environments");
    bench.app.install(&key).unwrap();
    wait(&bench.app);
    let view = bench.app.certification(&key, "es").unwrap();
    let blocks = view["blocks"].as_array().unwrap().iter();
    let exercises = blocks.flat_map(|block| block["exercises"].as_array().unwrap());
    let mut problems = exercises.flat_map(|exercise| exercise["problems"].as_array().unwrap());
    assert!(problems.any(|problem| problem == "image"));
    let alone = common::open_with(&bench.folder.join("app"), None);
    let view = alone.exercise(&bench.key, "create-user", "es").unwrap();
    assert_eq!(view["problems"], json!(["environment"]));
    let refused = alone.open_exercise(&bench.key, "create-user", "es", None);
    let code = refused.map_or_else(
        |error| error.code.name().to_string(),
        |()| {
            wait(&alone);
            let view = alone.exercise(&bench.key, "create-user", "es").unwrap();
            view["problem"]["error"].as_str().unwrap().to_string()
        },
    );
    assert_eq!(code, "no-hypervisor");
}

#[test]
fn several_machines_are_prepared_restored_and_graded_together() {
    let bench = bench_with("machines", "small-network", &[]);
    let view = bench.open("copy-notice");
    let lab = bench.app.lab(&bench.lab()).unwrap();
    let machines = view["lab"]["machines"].as_array().unwrap();
    let of = |name: &str| -> Vec<Value> {
        machines
            .iter()
            .map(|machine| machine[name].clone())
            .collect()
    };
    assert_eq!(of("id"), ["client", "web", "storage"]);
    assert!(of("power").iter().all(|power| power == "on"));
    assert!(of("internet").iter().all(|internet| internet == false));
    // The learner cannot enter in the last one.
    assert_eq!(
        of("access").iter().map(Value::is_null).collect::<Vec<_>>(),
        [false, false, true]
    );
    let address = |machine: usize, network: &str| machines[machine]["addresses"][network].clone();
    assert_eq!(address(0, "front"), lab.address("client").unwrap());
    assert!(address(0, "back").is_null());
    assert!(address(1, "front").is_string() && address(1, "back").is_string());
    let networks = view["lab"]["networks"].as_array().unwrap();
    let range = networks[0]["cidr"].as_str().unwrap();
    assert!(networks.len() == 2 && range.ends_with("/24"), "{range}");

    let code = lab.values["notice"]["code"].clone();
    let copy = format!("echo 'Notice {code}' > /srv/web/notice.txt");
    bench.fake.learner_in("-web", &copy);
    let passed = bench.grade("copy-notice");
    assert_eq!(passed["points"], passed["maximum"]);
    let view = bench.exercise("copy-notice");
    assert_eq!(view["next"]["id"], "publish-notice");

    // It restarts all of them, and what is lost is only what needs the one that does not come back.
    bench.open("publish-notice");
    bench.fake.state().machine("-web").breaks = true;
    let lost = bench.grade("publish-notice");
    let reason = &lost["objectives"][0]["result"]["reasons"][0];
    assert_eq!(
        (&lost["points"], &reason["property"]),
        (&json!(0.0), &json!("reboot"))
    );
    bench.fake.state().machine("-web").breaks = false;
    bench
        .fake
        .learner_in("-web", "systemctl enable --now web.service");
    let passed = bench.grade("publish-notice");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    let reached = bench.fake.state().reached.pop().unwrap();
    assert!(reached.0.ends_with("-client"));
    assert_eq!(reached.1, address(1, "front").as_str().unwrap());

    // They go back together.
    bench.open("name-server");
    let host = &lab.values["notice"]["host"];
    let name = format!("echo '{} {host}' >> /etc/hosts", reached.1);
    bench.fake.learner_in("-client", &name);
    let passed = bench.grade("name-server");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    bench.open("name-server");
    let mut state = bench.fake.state();
    assert_eq!(state.machine("-client").inside.hosts(), "");
    assert!(state.machine("-web").inside.services.contains("web"));
    let points: BTreeSet<_> = state
        .machines
        .values()
        .map(|made| made.points.keys().cloned().collect::<Vec<_>>())
        .collect();
    assert_eq!(points.len(), 1, "{points:?}");
    drop(state);

    bench.app.delete_lab(&bench.lab()).unwrap();
    bench.assert_nothing_left();
    // One in the middle is ready with everything it needs before.
    let view = bench.open("name-server");
    assert_eq!(view["lab"]["done"].as_array().unwrap().len(), 2);
}

#[test]
fn two_labs_share_the_memory_and_none_goes_below_its_minimum() {
    let more = ("ideal = 1024", "ideal = 4096");
    let bench = bench_with("memory", "single-server", &[(SERVER, more.0, more.1)]);
    let other = bench.catalog.key("small-network");
    bench.app.install(&other).unwrap();
    wait(&bench.app);
    let memory = |lab: usize| {
        bench.labs()[lab]["machines"][0]["memory-mib"]
            .as_u64()
            .unwrap()
    };
    let total = |bench: &Bench| -> u64 {
        let state = bench.fake.state();
        state.machines.values().map(|made| made.memory_mib).sum()
    };
    bench.fake.state().used_mib = 300;

    // Alone it has the most that it takes. The other one receives what it needs, and not less.
    bench.fake.state().memory_mib = Some(1024 + 4096 + 100);
    bench.open("create-user");
    assert_eq!(memory(0), 4096);
    bench.open("mount-disk");
    assert_eq!(bench.labs().len(), 2);
    assert_eq!(total(&bench), 4096 + 100);
    assert!(
        bench
            .fake
            .state()
            .machines
            .values()
            .all(|made| made.least_mib >= 512)
    );

    // One that uses it does not give it up. Nothing changes, and it says what is missing.
    bench.fake.state().used_mib = 3000;
    let open = || {
        let asked = bench.app.open_exercise(&other, "copy-notice", "es", None);
        asked.unwrap();
        wait(&bench.app);
        bench.app.exercise(&other, "copy-notice", "es").unwrap()
    };
    let view = open();
    let problem = &view["problem"];
    assert_eq!(problem["error"], "not-enough-memory");
    assert_eq!(problem["facts"]["needed"], 3 * 512);
    assert!(problem["facts"]["free"].as_u64().unwrap() < 3 * 512);
    let on = problem["labs"].as_array().unwrap();
    assert_eq!(on.len(), 2);
    assert_eq!((bench.labs().len(), total(&bench)), (2, 4096 + 100));

    // Saving one leaves room, and the problem is no longer true.
    let large = on.iter().max_by_key(|lab| lab["memory-mib"].as_u64());
    let large = large.unwrap()["id"].as_str().unwrap();
    bench.fake.state().used_mib = 300;
    bench.app.change_power(large, "saved").unwrap();
    wait(&bench.app);
    let view = bench.app.exercise(&other, "copy-notice", "es").unwrap();
    assert!(view["problem"].is_null());
    let view = open();
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    // The saved one has kept only what it needs, but now nobody has it.
    bench.fake.state().used_mib = 3000;
    bench.app.change_power(large, "on").unwrap();
    let labs = bench.labs();
    let saved = labs.iter().find(|lab| lab["id"] == large).unwrap();
    assert_eq!(saved["problem"]["error"], "not-enough-memory");
    assert_eq!(saved["machines"][0]["power"], "saved");
    assert_eq!(saved["machines"][0]["memory-mib"], 512);
    bench.fake.state().used_mib = 0;
    bench.app.change_power(large, "on").unwrap();
    for lab in bench.labs() {
        assert!(lab["problem"].is_null(), "{}", lab["problem"]);
        let mut machines = lab["machines"].as_array().unwrap().iter();
        assert!(machines.all(|machine| machine["power"] == "on"));
    }
    let state = bench.fake.state();
    assert_eq!(state.machines.len(), 5);
    assert!(state.machines.values().all(|made| made.least_mib >= 512));
}

#[test]
fn only_a_network_that_asks_for_it_has_internet() {
    let internet = (
        "cidr = \"10.30.0.0/24\"",
        "cidr = \"10.30.0.0/24\"\ninternet = true",
    );
    let bench = bench_with(
        "internet",
        "single-server",
        &[(SERVER, internet.0, internet.1)],
    );
    bench.fake.state().without_internet = true;
    bench.ask("create-user", None);
    let problem = bench.exercise("create-user")["problem"].clone();
    assert_eq!(problem["error"], "no-internet");
    bench.assert_nothing_left();
    bench.fake.state().without_internet = false;
    let view = bench.open("create-user");
    assert_eq!(view["lab"]["machines"][0]["internet"], true);
    assert!(bench.fake.state().machine("").has_internet);
}

#[test]
fn a_point_that_was_interrupted_is_forgotten() {
    let bench = bench("pending");
    bench.open("create-user");
    bench.app.save_point(&bench.lab(), "Whole").unwrap();
    wait(&bench.app);
    let record = bench
        .folder
        .join("app/labs")
        .join(bench.lab())
        .join("lab.json");
    let mut content: Value = serde_json::from_str(&fs::read_to_string(&record).unwrap()).unwrap();
    let points = content["points"].as_array_mut().unwrap();
    let mut halfway = points.last().unwrap().clone();
    halfway["id"] = json!("halfway");
    halfway["pending"] = json!(true);
    points.push(halfway);
    fs::write(&record, content.to_string()).unwrap();
    bench
        .fake
        .state()
        .machine("")
        .points
        .insert("halfway".into(), Inside::default());
    assert_eq!(bench.labs()[0]["points"].as_array().unwrap().len(), 1);
    bench.grade("create-user");
    assert!(
        !bench
            .fake
            .state()
            .machine("")
            .points
            .contains_key("halfway")
    );
    assert_eq!(bench.app.lab(&bench.lab()).unwrap().points.len(), 2);
}
