//! Labs in a server that behaves like Cisco Modeling Labs, with routers of FRR instead of those of Cisco, in
//! the address that `CML` has. It does not prove that the real one admits what is asked to it:
//! `tests/cml-server/server.py <folder> 9443`, as root, and then
//! `CML=https://127.0.0.1:9443 cargo test --test cml -- --ignored`.

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, thread};

use platform::app::App;
use platform::connections::Connections;
use platform::error::Code;
use platform::labs::cml::{self, Cml};
use platform::labs::device::{Console, SILENCE, Shell};
use platform::labs::environments::Environments;
use platform::labs::provider::Provider;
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
        let folder = common::workspace(name);
        let catalog = common::Catalog::serve(&folder);
        let root = folder.join("app");
        let paths = Paths::create(&root).unwrap();
        let connections = Connections::new(&paths, Box::new(common::Pocket::default()));
        let connections = Arc::new(connections);
        let own = || Cml::new(&paths, connections.clone());
        let environments = Environments::new(vec![Arc::new(own())]);
        let app = App::open_with(&root, environments, connections.clone(), Box::new(Own)).unwrap();
        app.store
            .lock()
            .execute("DELETE FROM catalogs WHERE address LIKE 'https:%'", [])
            .unwrap();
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
        let labs = self.app.labs().unwrap()["labs"].clone();
        labs[0]["id"].as_str().unwrap().to_string()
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
        let lab = self.app.labs().unwrap()["labs"][0].clone();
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
