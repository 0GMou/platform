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
}

impl Inside {
    fn run(&mut self, command: &str) -> i64 {
        let words: Vec<&str> = command.split_whitespace().collect();
        match words[..] {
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

    fn answer(&mut self, request: &Value) -> Value {
        let text = |name: &str| request[name].as_str().unwrap_or_default();
        match text("do") {
            "run" => json!({ "code": self.run(text("command")), "output": "", "errors": "" }),
            "group" => json!({ "exists": self.groups.contains(text("name")) }),
            "user" => match self.users.get(text("name")) {
                Some((number, groups)) => {
                    json!({ "exists": true, "uid": number, "groups": groups })
                }
                None => json!({ "exists": false }),
            },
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
    free_memory_mib: Option<u64>,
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
        let mut state = self.state();
        let machine = state.machines.values_mut().next().unwrap();
        assert_eq!(machine.inside.run(command), 0, "{command}");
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
            memory_mib: self.state().free_memory_mib.unwrap_or(16 * 1024),
            processors: 8,
            disk_mib: 1024 * 1024,
        })
    }

    fn import(&self, disk: &Path, target: &Path) -> Result<PathBuf> {
        let target = target.with_extension("base");
        fs::copy(disk, &target)?;
        Ok(target)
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

    fn start(&self, machine: &str) -> Result<()> {
        self.change(machine, |made| {
            if made.power == Power::Off {
                made.starts += 1;
            }
            made.power = Power::On;
        })
    }

    fn save(&self, machine: &str) -> Result<()> {
        self.change(machine, |made| made.power = Power::Saved)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        self.change(machine, |made| made.power = Power::Off)
    }

    fn eject(&self, machine: &str) -> Result<()> {
        self.change(machine, |_| ())
    }

    fn add_point(&self, machine: &str, point: &str) -> Result<()> {
        self.change(machine, |made| {
            made.points.insert(point.into(), made.inside.clone());
        })
    }

    fn restore_point(&self, machine: &str, point: &str) -> Result<()> {
        self.change(machine, |made| {
            made.inside = made.points[point].clone();
            made.power = Power::Saved;
        })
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
            let answer = self.fake.change(&self.machine, |made| {
                if command.contains("reboot") {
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
            self.answer = Some(Cursor::new(format!("{answer}\n").into_bytes()));
        }
        self.answer.as_mut().unwrap().read(target)
    }
}

/// The application with the certification of a single server, whose image is here.
struct Bench {
    fake: Fake,
    app: Arc<App>,
    catalog: Catalog,
    folder: PathBuf,
    key: String,
}

const IMAGE: &str = "certifications/single-server/images/debian.toml";

fn bench(name: &str) -> Bench {
    let folder = workspace(name);
    let catalog = Catalog::serve(&folder);
    // Nothing is downloaded in the tests.
    catalog.publish(IMAGE, "https://cloud.debian.org", "https://127.0.0.1:1");

    let fake = Fake::default();
    let app = reopen(&folder, &fake);
    app.link(&catalog.address).unwrap();
    let key = catalog.key("single-server");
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
    bench.fake.state().free_memory_mib = Some(1024 + 511);
    fails(Code::NotEnoughMemory);
    bench.fake.state().free_memory_mib = None;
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
    for (id, expected) in [
        ("small-network", "machines"),
        ("other-environments", "image"),
    ] {
        let key = bench.catalog.key(id);
        bench.app.install(&key).unwrap();
        wait(&bench.app);
        let view = bench.app.certification(&key, "es").unwrap();
        let blocks = view["blocks"].as_array().unwrap().iter();
        let exercises = blocks.flat_map(|block| block["exercises"].as_array().unwrap());
        let mut problems = exercises.flat_map(|exercise| exercise["problems"].as_array().unwrap());
        assert!(problems.any(|problem| problem == expected), "{id}");
    }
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
