//! What a cloud cannot do is known before starting, without asking it anything.

mod common;

use std::sync::Arc;

use platform::app::App;
use platform::connections::Connections;
use platform::labs::aws::{self, Amazon};
use platform::labs::environments::Environments;
use platform::labs::oci::{self, Oracle};
use platform::labs::provider::Provider;
use platform::paths::Paths;
use platform::system::keys::Secret;
use serde_json::{Value, json};

use common::machines::Fake;
use common::{Catalog, Pocket, wait, workspace};

struct Bench {
    app: Arc<App>,
    catalog: Catalog,
}

impl Bench {
    /// With a computer if it is asked for, and with both clouds, of which only some are connected.
    fn new(name: &str, computer: Option<Fake>, connected: &[&str]) -> Self {
        let folder = workspace(name);
        let catalog = Catalog::serve(&folder);
        let folder = folder.join("app");
        let paths = Paths::create(&folder).unwrap();
        let connections = Connections::new(&paths, Box::new(Pocket::default()));
        for cloud in connected {
            // Nobody listens there.
            let settings = json!({ "region": "eu-west-1", "endpoint": "http://127.0.0.1:9" });
            connections
                .save(cloud, settings, &Secret::new("secret"))
                .unwrap();
        }
        let connections = Arc::new(connections);
        let mut environments: Vec<Arc<dyn Provider>> = vec![
            Arc::new(Oracle::new(&paths, connections.clone())),
            Arc::new(Amazon::new(&paths, connections)),
        ];
        if let Some(computer) = computer {
            environments.insert(0, Arc::new(computer));
        }
        let app = common::open_with(&folder, Environments::new(environments));
        app.link(&catalog.address).unwrap();
        Bench { app, catalog }
    }

    fn install(&self, certification: &str) {
        let key = self.catalog.key(certification);
        self.app.install(&key).unwrap();
        wait(&self.app);
    }

    fn problems(&self, certification: &str, exercise: &str) -> Value {
        let key = self.catalog.key(certification);
        self.app.exercise(&key, exercise, "es").unwrap()["problems"].clone()
    }
}

/// What some exercises say with only one of the clouds.
fn assert_problems(name: &str, cloud: &str, expected: &[(&str, &str, Value)]) {
    let bench = Bench::new(name, None, &[cloud]);
    for certification in ["far-harbour", "crossroads"] {
        bench.install(certification);
    }
    let found: Vec<_> = expected
        .iter()
        .map(|(certification, exercise, _)| {
            (
                *certification,
                *exercise,
                bench.problems(certification, exercise),
            )
        })
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn amazon_says_what_it_cannot_do() {
    let expected = [
        ("far-harbour", "read-plate", json!([])),
        ("far-harbour", "find-mark", json!(["nested"])),
        ("crossroads", "find-sails", json!(["nested"])),
        ("far-harbour", "name-winds", json!(["machine-size"])),
        ("far-harbour", "serve-shores", json!(["ranges"])),
        ("far-harbour", "open-first", json!(["kept-address"])),
        ("far-harbour", "open-stall", json!([])),
        ("crossroads", "read-six", json!(["cloud-ipv6"])),
        ("crossroads", "narrow-lanes", json!(["network-size"])),
    ];
    assert_problems("limits-amazon", aws::NAME, &expected);
}

#[test]
fn oracle_says_what_it_cannot_do() {
    let expected = [
        ("far-harbour", "read-plate", json!([])),
        ("far-harbour", "find-mark", json!(["nested"])),
        ("crossroads", "find-sails", json!(["nested"])),
        ("far-harbour", "serve-shores", json!(["size"])),
        ("far-harbour", "open-first", json!(["kept-address"])),
        ("far-harbour", "open-stall", json!([])),
        ("crossroads", "read-six", json!(["size", "cloud-ipv6"])),
        (
            "crossroads",
            "narrow-lanes",
            json!(["size", "network-size"]),
        ),
    ];
    assert_problems("limits-oracle", oci::NAME, &expected);
}

#[test]
fn a_container_says_what_it_cannot_do() {
    let fake = Fake::default();
    fake.state().is_container = true;
    let bench = Bench::new("limits-container", Some(fake.clone()), &[]);
    bench.install("crossroads");
    for (exercise, expected) in [
        ("two-languages", json!([])),
        ("find-sails", json!(["container"])),
        ("second-door", json!(["same-network"])),
        ("share-cable", json!(["link"])),
    ] {
        assert_eq!(
            bench.problems("crossroads", exercise),
            expected,
            "{exercise}"
        );
    }
    // Some engines keep an address of each network.
    let ask = || bench.problems("crossroads", "narrow-lanes");
    assert_eq!(ask(), json!([]));
    fake.state().without_full_networks = true;
    assert_eq!(ask(), json!(["full-network"]));
    assert_eq!(bench.problems("crossroads", "two-languages"), json!([]));
}

#[test]
fn a_cloud_is_only_asked_for_if_it_can_do_the_exercise() {
    let bench = Bench::new("limits-connection", Some(Fake::default()), &[]);
    bench.install("far-harbour");
    bench.install("mixed-office");
    assert_eq!(
        bench.problems("far-harbour", "write-home"),
        json!(["connection"])
    );
    // Its system is in one of them, which does not prepare it.
    assert_eq!(
        bench.problems("mixed-office", "ask-cloud"),
        json!(["image"])
    );
}

#[test]
fn what_manages_permissions_is_refused_without_asking_for_an_account() {
    for (name, connected) in [
        ("limits-permissions", &[][..]),
        ("limits-permissions-connected", &[aws::NAME]),
    ] {
        let bench = Bench::new(name, Some(Fake::default()), connected);
        bench.install("other-environments");
        for exercise in ["make-role", "make-function"] {
            let problems = bench.problems("other-environments", exercise);
            assert_eq!(problems, json!(["permissions"]), "{exercise}");
        }
    }
}
