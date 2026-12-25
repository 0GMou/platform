//! Labs in a server that behaves like Cisco Modeling Labs, with routers of FRR instead of those of Cisco, in
//! the address that `CML` has. It does not prove that the real one admits what is asked to it:
//! `tests/cml-server/server.py <folder> 9443`, as root, and then
//! `CML=https://127.0.0.1:9443 cargo test --test cml -- --ignored`.

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, thread};

use common::machines::Fake;
use platform::app::App;
use platform::connections::Connections;
use platform::error::Code;
use platform::labs::cml::{self, Cml};
use platform::labs::device::{Console, SILENCE, Shell};
use platform::labs::environments::Environments;
use platform::labs::images;
use platform::labs::provider::{Power, Provider};
use platform::paths::Paths;
use platform::system::Own;
use serde_json::{Value, json};

struct Bench {
    app: Arc<App>,
    cml: Cml,
    key: String,
    folder: PathBuf,
}

const LIMIT: Duration = Duration::from_secs(60);

impl Bench {
    fn new(name: &str) -> Self {
        let bench = Bench::open_in(common::workspace(name), Vec::new());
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
    fn open_in(folder: PathBuf, computers: Vec<Arc<dyn Provider>>) -> Self {
        let catalog = common::Catalog::serve(&folder);
        let root = folder.join("app");
        let paths = Paths::create(&root).unwrap();
        let connections = Connections::new(&paths, Box::new(common::Pocket::default()));
        let connections = Arc::new(connections);
        let own = || Cml::new(&paths, connections.clone(), computers.clone());
        let mut all = computers.clone();
        all.push(Arc::new(own()));
        let environments = Environments::new(all);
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
            cml: own(),
            app,
            key,
            folder,
        }
    }

    fn wait(&self) {
        let start = Instant::now();
        while self.app.is_busy() {
            assert!(start.elapsed() < LIMIT * 5, "it does not finish");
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
    fn learner(&self, machine: &str, password: Option<&str>, commands: &str) -> String {
        let lab = self.app.lab(&self.lab()).unwrap();
        let machine = lab.machines.iter().find(|one| one.id == machine).unwrap();
        let machines = lab.content["lab"]["machines"].as_array().unwrap();
        let declared = machines
            .iter()
            .find(|one| one["id"] == *machine.id)
            .unwrap();
        let image = &lab.content["images"][declared["image"].as_str().unwrap()];
        let known: Vec<_> = password
            .iter()
            .map(|word| json!({ "password": word }))
            .collect();
        let shell = Shell::of(image, &known).unwrap();
        let mut console = Console::new(self.cml.console(&machine.name, SILENCE).unwrap(), &shell);
        console.enter(LIMIT).unwrap();
        let facts = console.run(commands, LIMIT).unwrap();
        assert_eq!(facts["code"], 0, "{facts}");
        facts["output"].as_str().unwrap().to_string()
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

    fn delete(self) {
        self.app.delete_lab(&self.lab()).unwrap();
        self.wait();
        assert_eq!(self.cml.names("").unwrap(), Vec::<String>::new());
        assert_eq!(self.app.labs().unwrap()["labs"], json!([]));
        assert!(
            self.folder
                .join("app/labs")
                .read_dir()
                .unwrap()
                .next()
                .is_none()
        );
    }
}

const ADDRESS: &str = "configure terminal\ninterface Ethernet0/0\nip address 172.20.0.1 255.255.255.252\nno shutdown\nend";
const OSPF: &str = "configure terminal\nrouter ospf 1\nnetwork 0.0.0.0 255.255.255.255 area 0\nend";

#[test]
#[ignore = "it needs the server of the tests"]
fn the_routers_of_a_lab_are_configured_saved_and_graded() {
    let bench = Bench::new("cml-routers");
    bench.open("join-routers");
    assert_eq!(bench.grade("join-routers"), [false, false]);
    bench.learner("r1", None, ADDRESS);
    bench.learner("r2", None, &ADDRESS.replace("0.1 ", "0.2 "));
    assert_eq!(bench.grade("join-routers"), [true, true]);
    // What is not saved in the router is not lost when the application saves the lab.
    bench.power("saved");
    bench.power("on");
    assert_eq!(bench.grade("join-routers"), [true, true]);

    // But it is when they are turned off, which is what this one asks for.
    bench.open("routes");
    bench.learner("r1", None, OSPF);
    bench.learner("r2", None, OSPF);
    assert_eq!(bench.grade("routes"), [false, false]);
    for router in ["r1", "r2"] {
        bench.learner(router, None, &format!("{OSPF}\nwrite memory"));
    }
    assert_eq!(bench.grade("routes"), [true, true]);

    // The learner puts a password, and the application still enters.
    bench.open("protect-router");
    let lab = bench.app.lab(&bench.lab()).unwrap();
    let password = lab.values["wide"]["password"].clone();
    let secret = format!("configure terminal\nenable secret {password}\nend\ndisable");
    bench.learner("r1", None, &secret);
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
            .learner("r1", None, "show running-config")
            .contains("secret")
    );
    bench.delete();
}

#[test]
#[ignore = "it needs the server of the tests"]
fn a_switch_separates_two_computers() {
    let bench = Bench::new("cml-switch");
    bench.open("separate");
    assert!(
        bench
            .learner("pc1", None, "ping -c 1 -W 2 10.60.0.2")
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
    bench.learner("s1", None, &steps);
    assert_eq!(bench.grade("separate"), [true, true, true]);
    bench.power("off");
    bench.power("on");
    // Nobody had saved it.
    assert_eq!(bench.grade("separate"), [false, false, false]);
    bench.delete();
}

#[test]
#[ignore = "it needs the server of the tests"]
fn the_application_installs_it_in_this_computer_and_uses_it() {
    let fake = Fake::default();
    let address = env::var("CML").expect("the address of the server");
    let address = address.trim_start_matches("https://").to_string();
    fake.state().simulator = Some(address);
    let bench = Bench::open_in(common::workspace("cml-home"), vec![Arc::new(fake.clone())]);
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
    bench.open("join-routers");
    bench.learner("r1", None, ADDRESS);
    bench.learner("r2", None, &ADDRESS.replace("0.1 ", "0.2 "));
    assert_eq!(bench.grade("join-routers"), [true, true]);
    // The devices keep what they have, although nobody has saved it.
    app.change_power(home, "off").unwrap();
    bench.wait();
    assert!(!is_on());
    let powers = bench.view(false)["machines"].clone();
    assert!(
        powers
            .as_array()
            .unwrap()
            .iter()
            .all(|one| one["power"] == "off")
    );
    bench.power("on");
    assert!(is_on());
    assert_eq!(bench.grade("join-routers"), [true, true]);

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
