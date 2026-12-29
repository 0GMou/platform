//! Labs in a server that behaves like Cisco Modeling Labs, with routers of FRR instead of those of Cisco, in
//! the address that `CML` has. It does not prove that the real one admits what is asked to it:
//! `../mocks/servers/cml/server.py <folder> 9443`, as root, and then
//! `CML=https://127.0.0.1:9443 cargo test --test cml -- --ignored`.

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, thread};

use common::machines::Fake;
use platform::activity;
use platform::app::App;
use platform::connections::Connections;
use platform::error::Code;
use platform::labs::cml::{self, Cml};
use platform::labs::device::{Console, SILENCE, Shell};
use platform::labs::environments::Environments;
use platform::labs::images;
use platform::labs::provider::{Power, Provider};
use platform::paths::{Paths, key};
use platform::system::Own;
use platform::system::keys::{self, KeyStore};
use serde_json::{Value, json};

struct Bench {
    app: Arc<App>,
    cml: Cml,
    /// That of the catalog.
    address: String,
    key: String,
    folder: PathBuf,
}

fn pocket() -> Box<dyn KeyStore> {
    Box::new(common::Pocket::default())
}

const LIMIT: Duration = Duration::from_secs(60);

impl Bench {
    fn new(name: &str) -> Self {
        let bench = Bench::open_in(common::workspace(name), Vec::new(), pocket());
        let app = &bench.app;
        let address = env::var("CML").expect("the address of the server");
        let mut written = json!({ "address": address, "user": "admin", "key": "a password" });
        let error = app.connect(cml::NAME, &written).unwrap_err();
        assert_eq!(error.code, Code::UnknownCertificate);
        written["fingerprint"] = error.facts["fingerprint"].clone();
        let mut wrong = written.clone();
        wrong["key"] = json!("another");
        let error = app.connect(cml::NAME, &wrong).unwrap_err();
        assert_eq!(error.code, Code::NoCmlAccess);
        app.connect(cml::NAME, &written).unwrap();
        bench
    }

    /// Without any simulator yet. `computers` are where it can be installed.
    fn open_in(
        folder: PathBuf,
        computers: Vec<Arc<dyn Provider>>,
        keys: Box<dyn KeyStore>,
    ) -> Self {
        let catalog = common::Catalog::serve(&folder);
        let root = folder.join("app");
        let paths = Paths::create(&root).unwrap();
        let connections = Connections::new(&paths, keys);
        let connections = Arc::new(connections);
        let own = || Cml::new(&paths, connections.clone(), computers.clone());
        let simulator: Arc<dyn Provider> = Arc::new(own());
        let all = computers.iter().cloned().chain([simulator]);
        let environments = Environments::new(all.collect());
        let app = App::open_with(&root, environments, connections.clone(), Box::new(Own)).unwrap();
        app.store
            .lock()
            .execute("DELETE FROM catalogs WHERE address LIKE 'https:%'", [])
            .unwrap();
        app.link(&catalog.address).unwrap();
        let key = catalog.key("network-devices");
        app.install(&key).unwrap();
        common::wait(&app);
        Bench {
            address: catalog.address,
            cml: own(),
            app,
            key,
            folder,
        }
    }

    fn wait(&self) {
        // More than what a device can take, so that the application says why it does not answer.
        self.wait_for(LIMIT * 15);
    }

    fn wait_for(&self, limit: Duration) {
        let start = Instant::now();
        while self.app.is_busy() {
            assert!(start.elapsed() < limit, "it does not finish");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn exercise(&self, id: &str) -> Value {
        self.wait();
        let view = self.app.exercise(&self.key, id, "es").unwrap();
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view
    }

    fn open(&self, id: &str) {
        let opened = self.app.open_exercise(&self.key, id, "es", None, false);
        opened.unwrap();
        self.exercise(id);
    }

    fn lab(&self) -> String {
        self.wait();
        self.view(false)["id"].as_str().unwrap().to_string()
    }

    /// The lab with the devices, or the one in which they are.
    fn view(&self, is_simulator: bool) -> Value {
        let labs = self.app.labs().unwrap()["labs"].clone();
        let mut labs = labs.as_array().unwrap().iter();
        let found = labs.find(|lab| lab["simulator"] == is_simulator);
        found.unwrap().clone()
    }

    /// Which objectives are achieved.
    fn grade(&self, id: &str) -> Vec<bool> {
        self.app.grade(&self.lab()).unwrap();
        let attempt = self.exercise(id)["attempt"].clone();
        let objectives = attempt["objectives"].as_array().unwrap();
        let achieved = objectives
            .iter()
            .map(|one| one["result"]["achieved"] == true);
        achieved.collect()
    }

    /// What the learner writes in the console of a machine, and what it says.
    fn learner(&self, machine: &str, commands: &str) -> String {
        self.learner_of(&self.lab(), machine, commands)
    }

    fn learner_of(&self, lab: &str, machine: &str, commands: &str) -> String {
        self.learner_with(lab, machine, commands, &[])
    }

    /// `own` are the passwords that only the learner knows.
    fn learner_with(&self, lab: &str, machine: &str, commands: &str, own: &[Value]) -> String {
        let lab = self.app.lab(lab).unwrap();
        let machine = lab.machines.iter().find(|one| one.id == machine).unwrap();
        let machines = lab.content["lab"]["machines"].as_array().unwrap();
        let declared = machines
            .iter()
            .find(|one| one["id"] == *machine.id)
            .unwrap();
        let image = &lab.content["images"][declared["image"].as_str().unwrap()];
        let shell = Shell::of(image, own).unwrap();
        let mut console = Console::new(self.cml.console(&machine.name, SILENCE).unwrap(), &shell);
        console.enter(LIMIT).unwrap();
        let facts = console.run(commands, LIMIT).unwrap();
        assert_eq!(facts["code"], 0, "{facts}");
        facts["output"].as_str().unwrap().to_string()
    }

    /// Writes something in a console and leaves it as it stays.
    fn abandon(&self, machine: &str, written: &str) {
        let lab = self.app.lab(&self.lab()).unwrap();
        let machine = lab.machines.iter().find(|one| one.id == machine).unwrap();
        let mut console = self.cml.console(&machine.name, SILENCE).unwrap();
        for line in written.lines() {
            console.write_all(format!("{line}\r").as_bytes()).unwrap();
            thread::sleep(Duration::from_millis(500));
        }
    }

    fn power(&self, wanted: &str) {
        self.app.change_power(&self.lab(), wanted).unwrap();
        self.wait();
        let lab = self.view(false);
        assert!(lab["problem"].is_null(), "{}", lab["problem"]);
        let state = if wanted == "on" { "on" } else { "off" };
        for machine in lab["machines"].as_array().unwrap() {
            assert_eq!(machine["power"], state);
        }
    }

    fn delete(&self) {
        self.app.delete_lab(&self.lab()).unwrap();
        self.wait();
        assert_eq!(self.cml.names("").unwrap(), Vec::<String>::new());
        let left = self.app.labs().unwrap()["labs"].clone();
        let left = left.as_array().unwrap().iter();
        assert!(left.clone().all(|lab| lab["simulator"] == true));
        let folders = self.folder.join("app/labs").read_dir().unwrap();
        assert_eq!(folders.count(), left.count());
    }
}

const ADDRESS: &str = "configure terminal\ninterface Ethernet0/0\nip address 172.20.0.1 255.255.255.252\nno shutdown\nend";
const OSPF: &str = "configure terminal\nrouter ospf 1\nnetwork 0.0.0.0 255.255.255.255 area 0\nend";

#[test]
#[ignore = "it needs the server of the tests"]
fn the_routers_of_a_lab_are_configured_saved_and_graded() {
    use_routers(&Bench::new("cml-routers"));
}

fn use_routers(bench: &Bench) {
    bench.open("join-routers");
    assert_eq!(bench.grade("join-routers"), [false, false, false]);
    bench.learner("r1", ADDRESS);
    bench.learner("r2", &ADDRESS.replace("0.1 ", "0.2 "));
    assert_eq!(bench.grade("join-routers"), [true, true, true]);
    // The learner was in the middle of a long text.
    bench.abandon("r1", "terminal length 24\nshow running-config");
    let start = Instant::now();
    assert_eq!(bench.grade("join-routers"), [true, true, true]);
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
    // What is not saved in the router is not lost when the application saves the lab.
    bench.power("saved");
    bench.power("on");
    assert_eq!(bench.grade("join-routers"), [true, true, true]);

    // But it is when they are turned off, which is what this one asks for.
    bench.open("routes");
    bench.learner("r1", OSPF);
    bench.learner("r2", OSPF);
    assert_eq!(bench.grade("routes"), [false, false]);
    for router in ["r1", "r2"] {
        bench.learner(router, &format!("{OSPF}\nwrite memory"));
    }
    assert_eq!(bench.grade("routes"), [true, true]);

    // The learner puts a password, and the application still enters.
    bench.open("protect-router");
    let lab = bench.app.lab(&bench.lab()).unwrap();
    let password = lab.values["wide"]["password"].clone();
    // Another one is wrong, wherever the console is left, and it is told apart from a failure.
    let own = [json!({ "user": "", "password": "AnotherOne1" })];
    for left in ["", "\ndisable"] {
        let wrong = format!("configure terminal\nenable secret AnotherOne1\nend{left}");
        bench.learner_with(&lab.id, "r1", &wrong, &own);
        assert_eq!(bench.grade("protect-router"), [false]);
        let attempt = bench.exercise("protect-router")["attempt"].clone();
        let reason = &attempt["objectives"][0]["result"]["reasons"][0];
        assert_eq!(
            (&reason["property"], &reason["machine"]),
            (&json!("locked"), &json!("r1"))
        );
    }
    let secret = format!("configure terminal\nenable secret {password}\nend\ndisable");
    bench.learner_with(&lab.id, "r1", &secret, &own);
    assert_eq!(bench.grade("protect-router"), [true]);

    // Going back to when it was not there.
    bench
        .app
        .save_point(&bench.lab(), "With a password")
        .unwrap();
    bench.wait();
    bench.open("join-routers");
    assert!(
        !bench
            .learner("r1", "show running-config")
            .contains("secret")
    );
    bench.delete();
}

#[test]
#[ignore = "it needs the server of the tests"]
fn a_switch_separates_two_computers() {
    use_switch(&Bench::new("cml-switch"));
}

fn use_switch(bench: &Bench) {
    bench.open("separate");
    assert!(
        bench
            .learner("pc1", "ping -c 1 -W 2 10.60.0.2")
            .contains(" 0% packet loss")
    );
    assert_eq!(bench.grade("separate"), [false, false, false]);
    let lab = bench.app.lab(&bench.lab()).unwrap();
    let steps = lab.exercise("separate")["solve"][0]["run"]
        .as_str()
        .unwrap();
    let values = &lab.values["vlan"];
    let steps = steps.replace("{{var.sales-vlan}}", &values["sales-vlan"]);
    let steps = steps.replace("{{var.stock-vlan}}", &values["stock-vlan"]);
    bench.learner("s1", &steps);
    assert_eq!(bench.grade("separate"), [true, true, true]);
    bench.power("off");
    bench.power("on");
    // Nobody had saved it.
    assert_eq!(bench.grade("separate"), [false, false, false]);
    bench.delete();
}

/// The license only admits five devices and five computers that are on.
#[test]
#[ignore = "it needs the server of the tests"]
fn what_the_license_does_not_admit_fits_when_another_lab_is_off() {
    let bench = Bench::new("cml-full");
    let app = &bench.app;
    let _clean = Clean(app.clone());
    let open = |id: &str| {
        let opened = app.open_exercise(&bench.key, id, "es", None, false);
        opened.unwrap();
        bench.wait();
        app.exercise(&bench.key, id, "es").unwrap()
    };
    let lab = |id: &str| {
        let view = open(id);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view["lab"]["id"].clone()
    };
    // It says which ones can be turned off.
    let refused = |id: &str, on: [&Value; 2]| {
        let problem = open(id)["problem"].clone();
        assert_eq!(problem["error"], "full-simulator", "{problem}");
        let labs = problem["labs"].as_array().unwrap().iter();
        assert_eq!(labs.map(|lab| &lab["id"]).collect::<Vec<_>>(), on);
    };
    // Two devices and two computers each, and then one device and two computers.
    let [first, second] = ["join-routers", "repair-interface"].map(lab);
    refused("separate", [&first, &second]);
    app.change_power(first.as_str().unwrap(), "off").unwrap();
    bench.wait();
    let third = lab("separate");
    // Four devices.
    refused("name-campus", [&second, &third]);
}

/// The devices keep what they have, although nobody has saved it, when where they are is turned off.
fn use_after_rest(bench: &Bench) {
    bench.open("join-routers");
    bench.learner("r1", ADDRESS);
    bench.learner("r2", &ADDRESS.replace("0.1 ", "0.2 "));
    assert_eq!(bench.grade("join-routers"), [true, true, true]);
    let home = bench.view(true)["id"].as_str().unwrap().to_string();
    bench.app.change_power(&home, "off").unwrap();
    bench.wait();
    for lab in [bench.view(true), bench.view(false)] {
        let mut machines = lab["machines"].as_array().unwrap().iter();
        assert!(machines.all(|one| one["power"] == "off"));
    }
    bench.power("on");
    assert_eq!(bench.grade("join-routers"), [true, true, true]);
}

#[test]
#[ignore = "it needs the server of the tests"]
fn the_application_installs_it_in_this_computer_and_uses_it() {
    let fake = Fake::default();
    let address = env::var("CML").expect("the address of the server");
    let address = address.trim_start_matches("https://").to_string();
    fake.state().simulator = Some(address);
    let bench = Bench::open_in(
        common::workspace("cml-home"),
        vec![Arc::new(fake.clone())],
        pocket(),
    );
    let app = &bench.app;
    let plan: Value = serde_json::from_str(include_str!("../guest/simulator.json")).unwrap();
    let image = images::id(&plan["images"]["ubuntu"]["sources"][0], "hyper-v");
    fs::write(app.paths.images.join(image).with_extension("base"), "disk").unwrap();

    let files = bench.folder.join("from Cisco");
    fs::create_dir(&files).unwrap();
    let folder = files.display().to_string();
    let missing = app.install_simulator(&folder).unwrap_err();
    assert_eq!(missing.code, Code::NoCmlFiles);
    // Larger than what is sent at once.
    let devices: Vec<u8> = (0..20_000_000u32).map(|at| (at % 251) as u8).collect();
    fs::write(files.join("cml2_f_2.11.0-4_amd64-4.pkg"), "a program").unwrap();
    fs::write(files.join("refplat-20261113-free.iso"), &devices).unwrap();
    app.install_simulator(&folder).unwrap();
    bench.wait();
    let home = app.connections().unwrap()[1]["home"].clone();
    assert!(home["problem"].is_null(), "{}", home["problem"]);
    let view = bench.view(true);
    assert_eq!(view["complete"], true);
    let taken = std::mem::take(&mut fake.state().taken);
    let taken = |name: &str| {
        taken
            .iter()
            .find(|(path, _)| path.ends_with(name))
            .unwrap()
            .1
            .clone()
    };
    assert_eq!(taken("program.pkg"), b"a program");
    assert!(taken("images.iso") == devices);
    let connection = app.connections().unwrap()[1].clone();
    assert_eq!(connection["settings"]["lab"], view["id"]);
    // The password is only where the others are.
    let settings: Value = serde_json::from_slice(&taken("settings.json")).unwrap();
    let key = settings["admins"]["controller"]["password"]
        .as_str()
        .unwrap();
    assert!(!connection.to_string().contains(key));
    let again = app.install_simulator(&folder).unwrap_err();
    assert_eq!(again.code, Code::LabsExist);

    let is_on = || fake.state().machine("simulator").power == Power::On;
    let home = view["id"].as_str().unwrap();
    use_after_rest(&bench);
    assert!(is_on());

    let refused = app.delete_lab(home).unwrap_err();
    assert_eq!(refused.code, Code::LabsExist);
    assert_eq!(app.disconnect(cml::NAME).unwrap_err().code, Code::LabsExist);
    app.change_power(home, "off").unwrap();
    bench.wait();
    // It is turned on to delete what is in it.
    app.delete_lab(&bench.lab()).unwrap();
    bench.wait();
    app.delete_lab(home).unwrap();
    bench.wait();
    assert!(app.connections().unwrap()[1]["settings"].is_null());
    assert_eq!(fake.names(), Vec::<String>::new());
    assert_eq!(app.labs().unwrap()["labs"], json!([]));
}

#[test]
#[ignore = "it needs the server of the tests"]
fn an_exam_goes_from_one_lab_to_another_and_is_graded() {
    let result = sit("cml-exam", |bench, lab| {
        for (router, address) in [("r1", "0.1 "), ("r2", "0.2 ")] {
            bench.learner_of(lab, router, &ADDRESS.replace("0.1 ", address));
        }
        true
    });
    let blocks = result["blocks"].as_array().unwrap().iter();
    let shares: Vec<_> = blocks.map(|block| &block["share"]).collect();
    assert_eq!(shares, [&json!(1.0), &json!(0.0)]);
}

#[test]
#[ignore = "it needs the server of the tests"]
fn a_password_of_the_learner_does_not_stop_an_exam() {
    let result = sit("cml-locked", |bench, lab| {
        bench.learner_of(lab, "r2", &ADDRESS.replace("0.1 ", "0.2 "));
        let secret = "\nconfigure terminal\nenable secret AnotherOne1\nend";
        bench.learner_of(lab, "r1", &format!("{ADDRESS}{secret}"));
        false
    });
    assert_eq!(result["locked"][0]["machines"], json!(["r1"]));
    // What can be looked at counts, and the rest does not.
    let share = result["blocks"][0]["share"].as_f64().unwrap();
    assert!(share > 0.0 && share < 0.5, "{result:#}");
}

/// Takes the exam. `work` is what is done in the task of the routers, and says whether it is stopped.
fn sit(name: &str, work: impl Fn(&Bench, &str) -> bool) -> Value {
    let bench = Bench::new(name);
    let app = &bench.app;
    let id = app.open_exam(&bench.key, "faro", "es", None).unwrap();
    let view = |phase: &str| {
        bench.wait();
        // What cannot be prepared is deleted, and only the activity says why.
        let known = activity::list(&app.store).unwrap();
        let view = app.exam_attempt(id);
        let view = view.unwrap_or_else(|error| panic!("{error:?}: {:#}", known[0]));
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        assert_eq!(view["phase"], phase);
        view
    };
    view("ready");
    app.begin_exam(id, false, 0).unwrap();
    let mut stops = true;
    for position in 0..2 {
        if position > 0 {
            app.visit_exam(id, position, false).unwrap();
            if !stops {
                // They stay there, and know which one it is.
                bench.wait();
                let view = app.exam_attempt(id).unwrap();
                assert_eq!(view["problem"]["error"], "locked");
                let facts = json!({ "machines": ["r1"], "position": position });
                assert_eq!(view["problem"]["facts"], facts);
                assert_eq!(
                    (&view["position"], &view["task"]),
                    (&json!(0), &json!("join-routers"))
                );
                app.visit_exam(id, position, true).unwrap();
            }
        }
        let view = view("running");
        // Only the routers are done as they are asked.
        if view["task"] == "join-routers" {
            stops = work(&bench, view["lab"]["id"].as_str().unwrap());
        }
    }
    if stops {
        app.pause_exam(id).unwrap();
        view("paused");
        app.resume_exam(id).unwrap();
        view("running");
    }
    app.hand_in(id).unwrap();
    let start = Instant::now();
    while app.exam_attempt(id).unwrap()["phase"] != "done" {
        let problem = app.exam_attempt(id).unwrap()["problem"].clone();
        assert!(problem.is_null(), "{problem}");
        assert!(start.elapsed() < LIMIT * 5, "it is not graded");
        thread::sleep(Duration::from_millis(200));
    }
    let result = view("done")["result"].clone();
    bench.wait();
    assert_eq!(bench.cml.names("").unwrap(), Vec::<String>::new());
    result
}

/// Leaves nothing in the computer, however the test ends.
struct Clean(Arc<App>);

impl Drop for Clean {
    fn drop(&mut self) {
        if let Err(error) = self.0.erase() {
            println!("something is left: {error}");
        }
    }
}

/// The files of `CML_FILES` are those of Cisco, or those that `../mocks/servers/cml/files.sh <folder>` makes,
/// and then `CML_IMITATED` says so: the devices would be those of the other tests, so only what is different in
/// a machine is done. It needs Hyper-V or KVM, 8 GB of free memory and the internet. With a folder in
/// `CML_DATA`, what is installed stays in it for the next time, turned off.
#[test]
#[ignore = "it needs the files of Cisco and a real machine"]
fn a_real_machine_is_installed_and_used() {
    let Ok(files) = env::var("CML_FILES") else {
        println!("without files");
        return;
    };
    let kept = env::var_os("CML_DATA").map(PathBuf::from);
    let folder = kept.clone();
    let folder = folder.unwrap_or_else(|| common::workspace("cml-real"));
    #[cfg(windows)]
    let computer = platform::labs::hyperv::HyperV::default();
    // The application starts itself to carry the networks, and here it is the test that runs.
    #[cfg(target_os = "linux")]
    let computer = platform::labs::kvm::Kvm::with_program(
        &Paths::create(&folder.join("app")).unwrap(),
        env!("CARGO_BIN_EXE_platform").into(),
    );
    let keys = match kept {
        Some(_) => Box::new(keys::Own),
        None => pocket(),
    };
    let bench = Bench::open_in(folder, vec![Arc::new(computer)], keys);
    let app = &bench.app;
    let _clean = kept.is_none().then(|| Clean(app.clone()));
    let start = Instant::now();
    let say = |what: &str| println!("{what}: {} s", start.elapsed().as_secs());
    if app.connections().unwrap()[1]["settings"].is_null() {
        let before = activity::list(&app.store).unwrap().len();
        app.install_simulator(&files).unwrap();
        let mut said = 0;
        loop {
            let is_done = !app.is_busy();
            let all = activity::list(&app.store).unwrap();
            let install = |one: &&Value| one["kind"] == "simulator-install";
            let new = &all[..all.len() - before];
            let log = new.iter().find(install);
            let log = log.map_or("", |one| one["log"].as_str().unwrap());
            // The log only keeps its end when it is long.
            print!("{}", log.get(said..).unwrap_or(log));
            said = log.len();
            if is_done {
                break;
            }
            thread::sleep(Duration::from_secs(1));
        }
        let problem = app.connections().unwrap()[1]["home"]["problem"].clone();
        assert!(problem.is_null(), "{problem}");
        say("installed");
    }
    // What another time left halfway.
    for lab in app.labs().unwrap()["labs"].as_array().unwrap() {
        if lab["simulator"] == false {
            app.delete_lab(lab["id"].as_str().unwrap()).unwrap();
            bench.wait();
        }
    }
    use_after_rest(&bench);
    bench.delete();
    say("what is kept");
    if env::var_os("CML_IMITATED").is_none() {
        use_switch(&bench);
        say("the switch");
        use_routers(&bench);
        say("the routers");
    }
    let home = bench.view(true)["id"].as_str().unwrap().to_string();
    app.change_power(&home, "off").unwrap();
    bench.wait();
    assert_eq!(bench.view(true)["machines"][0]["power"], "off");
    app.remove(&bench.key).unwrap();
    bench.wait();
    app.unlink(&key(&[&bench.address])).unwrap();
    bench.wait();
}
