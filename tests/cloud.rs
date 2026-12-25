//! Machines in the cloud, against a program that behaves like it: Moto, in the address that `MOTO` has.
//! Nothing here turns on a real machine nor costs anything, and so it does not prove that the real cloud
//! admits it: `moto_server -p 5000`, and then `MOTO=http://127.0.0.1:5000 cargo test --test cloud --
//! --ignored`.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::{env, fs};

use platform::aws::{Aws, Key};
use platform::connections::Connections;
use platform::error::{Code, Result};
use platform::labs::aws::{Amazon, NAME};
use platform::labs::provider::{NewCard, NewMachine, Power, Provider};
use platform::paths::Paths;
use platform::system::keys::{KeyStore, Secret};
use serde_json::{Value, json};
use standard::certification::list;

/// Keys that only last as long as the test.
#[derive(Default)]
struct Pocket(Mutex<BTreeMap<String, Secret>>);

impl KeyStore for Pocket {
    fn check(&self) -> Result<()> {
        Ok(())
    }

    fn read(&self, name: &str) -> Result<Option<Secret>> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }

    fn write(&self, name: &str, secret: &Secret) -> Result<()> {
        let mut keys = self.0.lock().unwrap();
        keys.insert(name.into(), secret.clone());
        Ok(())
    }

    fn remove(&self, name: &str) -> Result<()> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

struct Bench {
    cloud: Aws,
    amazon: Amazon,
    /// Of the lab.
    folder: PathBuf,
    base: PathBuf,
    prefix: String,
}

const KINDS: [(&str, &str); 9] = [
    ("DescribeInstances", "reservationSet"),
    ("DescribeVolumes", "volumeSet"),
    ("DescribeAddresses", "addressesSet"),
    ("DescribeNetworkInterfaces", "networkInterfaceSet"),
    ("DescribeSecurityGroups", "securityGroupInfo"),
    ("DescribeSubnets", "subnetSet"),
    ("DescribeInternetGateways", "internetGatewaySet"),
    ("DescribeVpcs", "vpcSet"),
    ("DescribeSnapshots", "snapshotSet"),
];

impl Bench {
    /// Each one uses a region of its own, so the tests do not see each other.
    fn new(name: &str, region: &str) -> Self {
        let endpoint = env::var("MOTO").expect("the address of Moto");
        let root = common::workspace(name);
        let paths = Paths::create(&root).unwrap();
        let secret = Secret::new("secret");
        let settings =
            json!({ "id": "AKIDEXAMPLE", "region": region, "endpoint": endpoint, "account": "1" });
        let connections = Connections::new(&paths, Box::new(Pocket::default()));
        connections.save(NAME, settings, &secret).unwrap();
        let key = Key {
            id: "AKIDEXAMPLE".into(),
            secret,
            session: None,
        };
        let cloud = Aws::new(key, region, Some(&endpoint));
        let amazon = Amazon::new(&paths, Arc::new(connections));
        let images = cloud
            .machines("DescribeImages", &[("Owner.1", "amazon")])
            .unwrap();
        let image = list(&images["imagesSet"])
            .iter()
            .find(|image| image["rootDeviceName"] == "/dev/sda1")
            .unwrap();
        let text = |name: &str| image[name].as_str().unwrap().to_string();
        let reference = format!("{}/{}", text("imageOwnerId"), text("name"));
        let target = paths.images.join("image");
        let base = amazon.pull(&reference, &target, &mut |_| Ok(())).unwrap();
        assert!(amazon.has(&base).unwrap());
        let folder = paths.labs.join("0a1b2c3d");
        fs::create_dir_all(&folder).unwrap();
        Bench {
            cloud,
            amazon,
            folder,
            base,
            prefix: "learning-platform-0a1b2c3d-".into(),
        }
    }

    fn name(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }

    /// Everything that the account has, as many of each kind.
    fn everything(&self) -> BTreeMap<&'static str, usize> {
        let count = |(action, name): &(&'static str, &str)| {
            // Moto comes with the copies of its own images.
            let own = [
                ("Filter.1.Name", "tag-key"),
                ("Filter.1.Value.1", "learning-platform"),
            ];
            let fields: &[_] = match *action {
                "DescribeSnapshots" => &own,
                _ => &[],
            };
            let found = self.cloud.all(action, fields, name).unwrap();
            let is_left = |one: &&Value| {
                let machine = &one["instancesSet"][0]["instanceState"]["name"];
                *machine != "terminated"
            };
            (*action, found.iter().filter(is_left).count())
        };
        KINDS.iter().map(count).collect()
    }

    fn make(&self, name: &str, cards: &[(&str, &str)], internet: bool) {
        let names: Vec<_> = cards
            .iter()
            .map(|(network, _)| self.name(network))
            .collect();
        let cards = names.iter().zip(cards);
        let cards = cards.map(|(network, (_, address))| NewCard {
            network,
            hardware: "020102030405",
            address,
        });
        let name = self.name(name);
        let made = self.amazon.create_machine(&NewMachine {
            name: &name,
            host: "server",
            folder: &self.folder,
            base: &self.base,
            seed: Path::new(""),
            files: &[("user-data", "#cloud-config\n{}".into())],
            memory_mib: 1024,
            memory_limit_mib: 4096,
            processors: 1,
            disk_gib: 10,
            extra_disks_gib: vec![2],
            cards: cards.collect(),
            internet: internet.then_some("020A0B0C0D0E"),
            nested: false,
        });
        assert_eq!(made.unwrap(), name);
    }

    fn power(&self, name: &str) -> Power {
        let found = self.amazon.list(&self.name(name)).unwrap().machines;
        found[0].power
    }

    /// The groups that a card of a machine has, by their names.
    fn groups(&self, machine: &str) -> Vec<Vec<String>> {
        let name = self.name(machine);
        let fields = [("Filter.1.Name", "tag:Name"), ("Filter.1.Value.1", &name)];
        let found = self.cloud.machines("DescribeInstances", &fields).unwrap();
        let cards = &found["reservationSet"][0]["instancesSet"][0]["networkInterfaceSet"];
        let groups = list(cards).iter().map(|card| {
            let groups = list(&card["groupSet"]).iter();
            let names = groups.map(|group| group["groupName"].as_str().unwrap());
            let names = names.map(|name| name.replace(&self.prefix, ""));
            names.collect()
        });
        groups.collect()
    }
}

#[test]
#[ignore = "needs Moto"]
fn a_lab_is_made_and_deleted_without_leaving_anything() {
    let bench = Bench::new("cloud-life", "eu-west-1");
    let before = bench.everything();
    let amazon = &bench.amazon;
    let network = |name: &str| bench.name(name);
    amazon
        .create_network(&network("front"), "10.30.0.0/24")
        .unwrap();
    amazon
        .create_network(&network("back"), "10.40.0.0/24")
        .unwrap();
    bench.make(
        "web",
        &[("front", "10.30.0.10/24"), ("back", "10.40.0.10/24")],
        true,
    );
    bench.make("store", &[("back", "10.40.0.11/24")], false);
    let names = [bench.name("web"), bench.name("store")];
    let names = names.each_ref().map(String::as_str);
    assert_eq!(
        bench.groups("web"),
        [
            vec!["_space", "_space_outside"],
            vec!["front"],
            vec!["back"]
        ]
    );
    assert_eq!(bench.groups("store"), [vec!["_space"], vec!["back"]]);

    amazon.start(&names, true).unwrap();
    assert_eq!(bench.power("web"), Power::On);
    assert!(bench.folder.join(format!("{}.address", names[0])).exists());
    assert_eq!(bench.everything()["DescribeAddresses"], 2);
    amazon.eject(names[0]).unwrap();

    // A point, and back to it twice.
    amazon.add_point(&names, "one").unwrap();
    assert_eq!(bench.everything()["DescribeSnapshots"], 4);
    for _ in 0..2 {
        amazon.restore_point(&names, "one").unwrap();
        assert_eq!(bench.power("web"), Power::Off);
        let now = bench.everything();
        assert_eq!((now["DescribeVolumes"], now["DescribeAddresses"]), (4, 0));
        amazon.start(&names, true).unwrap();
    }
    amazon.remove_point(names[0], "one").unwrap();
    assert_eq!(bench.everything()["DescribeSnapshots"], 2);

    // Off, only its disks are left.
    amazon.save(&names).unwrap();
    assert_eq!(bench.power("store"), Power::Off);
    assert_eq!(bench.everything()["DescribeAddresses"], 0);

    for name in names {
        amazon.remove_machine(name, &bench.folder).unwrap();
    }
    amazon.remove_rest(&bench.prefix).unwrap();
    assert_eq!(bench.everything(), before);
    let left = amazon.list(&bench.prefix).unwrap();
    assert!(left.machines.is_empty() && left.networks.is_empty());
    // Again, there is nothing to do.
    amazon.remove_rest(&bench.prefix).unwrap();
}

/// What the cloud has is found by its name, whatever was written here.
#[test]
#[ignore = "needs Moto"]
fn whatever_is_halfway_is_deleted_too() {
    let bench = Bench::new("cloud-halfway", "eu-west-2");
    let before = bench.everything();
    let amazon = &bench.amazon;
    amazon
        .create_network(&bench.name("front"), "192.168.7.0/24")
        .unwrap();
    amazon.remove_rest(&bench.prefix).unwrap();
    assert_eq!(bench.everything(), before);

    // It turned itself off, and its address goes on costing.
    amazon
        .create_network(&bench.name("front"), "192.168.7.0/24")
        .unwrap();
    bench.make("server", &[("front", "192.168.7.10/24")], true);
    let name = bench.name("server");
    amazon.start(&[&name], true).unwrap();
    let fields = [("Filter.1.Name", "tag:Name"), ("Filter.1.Value.1", &*name)];
    let found = bench.cloud.machines("DescribeInstances", &fields).unwrap();
    let id = found["reservationSet"][0]["instancesSet"][0]["instanceId"].clone();
    let fields = [("InstanceId.1", id.as_str().unwrap())];
    bench.cloud.machines("StopInstances", &fields).unwrap();
    amazon.rest(&bench.prefix).unwrap();
    assert_eq!(bench.everything()["DescribeAddresses"], 0);

    // Another lab of the same account is not touched.
    let other = "learning-platform-0a1b2c3e-front";
    fs::create_dir_all(bench.folder.with_file_name("0a1b2c3e")).unwrap();
    amazon.create_network(other, "192.168.7.0/24").unwrap();
    let with_other = bench.everything();
    amazon.remove_machine(&name, &bench.folder).unwrap();
    amazon.remove_rest(&bench.prefix).unwrap();
    let left = bench.everything();
    assert_eq!(left["DescribeVpcs"], with_other["DescribeVpcs"] - 1);
    amazon.remove_rest("learning-platform-0a1b2c3e-").unwrap();
    assert_eq!(bench.everything(), before);
}

#[test]
#[ignore = "needs Moto"]
fn a_machine_that_does_not_fit_is_said() {
    let bench = Bench::new("cloud-large", "eu-west-3");
    let reference = "123456789012/nothing";
    let target = bench.folder.join("other");
    let error = bench.amazon.pull(reference, &target, &mut |_| Ok(()));
    assert_eq!(error.unwrap_err().code, Code::InvalidImage);
    let missing = bench
        .amazon
        .start(&["learning-platform-0a1b2c3d-none"], true);
    assert_eq!(missing.unwrap_err().code, Code::MissingMachine);
}
