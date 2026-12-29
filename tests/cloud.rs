//! What is asked to the cloud of Amazon, against something that behaves like it, in the address that
//! `MOTO` has. Nothing there turns on a real machine nor costs anything, and so it does not prove that the
//! real cloud admits it: `../mocks/servers/cloud/server.py - <folder> 5000`, and then
//! `MOTO=http://127.0.0.1:5000 cargo test --test cloud -- --ignored`.
//!
//! In a real account they cost some cents: `common/accounts.rs` says how. The way to it is cut in
//! `HTTPS_PROXY`, an address of this computer that nobody uses: `REAL_ACCOUNTS=<folder>
//! HTTPS_PROXY=http://127.0.0.1:5010 cargo test --test cloud -- --ignored --nocapture`.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

use platform::app::App;
use platform::aws::{Aws, Key};
use platform::connections::Connections;
use platform::error::Code;
use platform::labs::aws::{Amazon, NAME};
use platform::labs::environments::Environments;
use platform::labs::lab::Card;
use platform::labs::provider::{Firmware, NewCard, NewMachine, Power, Provider};
use platform::paths::Paths;
use platform::system::Own;
use platform::system::keys::Secret;
use serde_json::{Value, json};
use standard::certification::list;

use common::accounts::{self, Account, Turn, settles};

struct Bench {
    account: Account,
    connections: Arc<Connections>,
    cloud: Aws,
    amazon: Amazon,
    /// Of the lab.
    folder: PathBuf,
    base: PathBuf,
    prefix: String,
    _turn: Turn,
}

/// The one of the server of the tests, which the real cloud also has.
const IMAGE: &str = "136693071363/debian-13-amd64-20261217-2695";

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
    /// Each one uses a region of its own, so the tests do not see each other. In a real account they
    /// wait for each other.
    fn new(name: &str, region: &str) -> Self {
        let turn = accounts::turn();
        let account = accounts::amazon(region);
        let root = common::workspace(name);
        let paths = Paths::create(&root).unwrap();
        let connections = Connections::new(&paths, Box::new(common::Pocket::default()));
        let settings = account.settings.clone();
        connections.save(NAME, settings, &account.key).unwrap();
        let cloud = account.aws();
        let connections = Arc::new(connections);
        let amazon = Amazon::new(&paths, connections.clone());
        let target = paths.images.join("image");
        let base = amazon.pull(IMAGE, &target, &mut |_| Ok(())).unwrap();
        assert!(amazon.has(&base).unwrap());
        let lab = accounts::lab("0a1b2c3d");
        let folder = paths.labs.join(&lab);
        fs::create_dir_all(&folder).unwrap();
        Bench {
            account,
            connections,
            cloud,
            amazon,
            folder,
            base,
            prefix: common::prefix(&lab),
            _turn: turn,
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
                ("Filter.1.Value.1", common::identifier()),
            ];
            let fields: &[_] = match *action {
                "DescribeSnapshots" => &own,
                _ => &[],
            };
            let found = self.cloud.all(action, fields, name).unwrap();
            let is_left = |one: &&Value| {
                let machine = &one["instancesSet"][0]["instanceState"]["name"];
                *machine != "terminated" && one["status"] != "deleting"
            };
            (*action, found.iter().filter(is_left).count())
        };
        KINDS.iter().map(count).collect()
    }

    /// Waits until the account has some things of a kind, and no more.
    #[track_caller]
    fn has(&self, kind: &str, amount: usize) {
        settles(|| self.everything()[kind], amount);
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
            base: Some(&self.base),
            seed: Some(Path::new("")),
            files: &[("user-data", "#cloud-config\n{}".into())],
            memory_mib: 1024,
            memory_limit_mib: 4096,
            firmware: Firmware::Signed,
            is_windows: false,
            processors: 1,
            disk_gib: 10,
            extra_disks_gib: vec![2],
            extra_bases: &[],
            cards: cards.collect(),
            internet: internet.then_some("020A0B0C0D0E"),
            nested: false,
            by_network: false,
        });
        assert_eq!(made.unwrap(), name);
        // Its name has been seen, and what behaves like the cloud stops showing it once more.
        if !accounts::are_real() {
            assert!(self.amazon.list(&name).unwrap().machines.is_empty());
        }
    }

    fn power(&self, name: &str) -> Power {
        let found = self.amazon.list(&self.name(name)).unwrap().machines;
        found[0].power
    }

    /// The groups that each card of a machine has, by their names. The cloud says them in any order.
    fn groups(&self, machine: &str) -> BTreeSet<Vec<String>> {
        let name = self.name(machine);
        // Those that another run deleted are still in the list, with the same name.
        let fields = [
            ("Filter.1.Name", "tag:Name"),
            ("Filter.1.Value.1", &name),
            ("Filter.2.Name", "instance-state-name"),
            ("Filter.2.Value.1", "pending"),
            ("Filter.2.Value.2", "running"),
            ("Filter.2.Value.3", "stopping"),
            ("Filter.2.Value.4", "stopped"),
        ];
        let found = self.cloud.machines("DescribeInstances", &fields).unwrap();
        let cards = &found["reservationSet"][0]["instancesSet"][0]["networkInterfaceSet"];
        let groups = list(cards).iter().map(|card| {
            let groups = list(&card["groupSet"]).iter();
            let names = groups.map(|group| group["groupName"].as_str().unwrap());
            let mut names: Vec<_> = names.map(|name| name.replace(&self.prefix, "")).collect();
            names.sort_unstable();
            names
        });
        groups.collect()
    }
}

/// A test that fails in a real account does not leave there what costs.
impl Drop for Bench {
    fn drop(&mut self) {
        if thread::panicking() && accounts::are_real() {
            println!("deleted: {:?}", self.amazon.remove_rest(&self.prefix));
        }
    }
}

/// Those of some cards, each one with its own.
fn groups(cards: &[&str]) -> BTreeSet<Vec<String>> {
    let cards = cards.iter().map(|names| names.split(' '));
    let cards = cards.map(|names| names.map(str::to_string).collect());
    cards.collect()
}

#[test]
#[ignore = "needs Moto"]
fn a_lab_is_made_and_deleted_without_leaving_anything() {
    let bench = Bench::new("cloud-life", "eu-west-1");
    let before = bench.everything();
    let more = |kind: &str, amount: usize| bench.has(kind, before[kind] + amount);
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
    let cards = amazon.cards(names[0]).unwrap();
    // The cloud says them in any order, with the one by which it is entered.
    let addresses: BTreeSet<_> = cards.iter().filter_map(Card::host).collect();
    assert_eq!(addresses.len(), 3);
    assert!(addresses.is_superset(&["10.30.0.10", "10.40.0.10"].into()));
    assert!(cards.iter().all(|card| card.hardware.len() == 12));
    assert_eq!(
        bench.groups("web"),
        groups(&["_space _space_outside", "front", "back"])
    );
    assert_eq!(bench.groups("store"), groups(&["_space", "back"]));

    amazon.start(&names, true).unwrap();
    assert_eq!(bench.power("web"), Power::On);
    assert!(bench.folder.join(format!("{}.address", names[0])).exists());
    more("DescribeAddresses", 2);
    amazon.eject(names[0]).unwrap();

    // A point, and back to it twice.
    amazon.add_point(&names, "one").unwrap();
    more("DescribeSnapshots", 4);
    // Another one right after it, which the cloud does not admit at first.
    amazon.add_point(&names, "two").unwrap();
    more("DescribeSnapshots", 8);
    for name in names {
        amazon.remove_point(name, "two").unwrap();
    }
    // They are still being made, so they are left for the end.
    more("DescribeSnapshots", 8);
    for _ in 0..2 {
        amazon.restore_point(&names, "one").unwrap();
        assert_eq!(bench.power("web"), Power::Off);
        more("DescribeVolumes", 4);
        more("DescribeAddresses", 0);
        amazon.start(&names, true).unwrap();
    }
    amazon.remove_point(names[0], "one").unwrap();
    more("DescribeSnapshots", 6);

    // Off, only its disks are left.
    amazon.save(&names).unwrap();
    assert_eq!(bench.power("store"), Power::Off);
    more("DescribeAddresses", 0);

    // With a copy that is still being made.
    amazon.add_point(&names, "last").unwrap();
    for name in names {
        amazon.remove_machine(name, &bench.folder).unwrap();
    }
    amazon.remove_rest(&bench.prefix).unwrap();
    settles(|| bench.everything(), before.clone());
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
    settles(|| bench.everything(), before.clone());

    // It turned itself off, and its address goes on costing.
    amazon
        .create_network(&bench.name("front"), "192.168.7.0/24")
        .unwrap();
    bench.make("server", &[("front", "192.168.7.10/24")], true);
    let name = bench.name("server");
    // Until it is written down how to reach it, it is not on, and it is turned on again.
    let address = bench.folder.join(format!("{name}.address"));
    fs::create_dir(&address).unwrap();
    amazon.start(&[&name], true).unwrap_err();
    assert_eq!(bench.power("server"), Power::Moving);
    fs::remove_dir(&address).unwrap();
    amazon.start(&[&name], true).unwrap();
    assert_eq!(bench.power("server"), Power::On);
    let addresses = before["DescribeAddresses"];
    bench.has("DescribeAddresses", addresses + 1);
    let by_hand = |action: &str, name: &str| {
        // Those that another run deleted are still in the list, with the same name.
        let fields = [
            ("Filter.1.Name", "tag:Name"),
            ("Filter.1.Value.1", name),
            ("Filter.2.Name", "instance-state-name"),
            ("Filter.2.Value.1", "running"),
        ];
        let found = bench.cloud.machines("DescribeInstances", &fields).unwrap();
        let id = found["reservationSet"][0]["instancesSet"][0]["instanceId"].clone();
        let fields = [("InstanceId.1", id.as_str().unwrap())];
        bench.cloud.machines(action, &fields)
    };
    by_hand("StopInstances", &name).unwrap();
    // The real one takes a while to turn it off.
    let rest = || {
        amazon.rest(&bench.prefix).unwrap();
        bench.everything()["DescribeAddresses"]
    };
    settles(rest, addresses);

    // Another lab of the same account is not touched.
    let other = accounts::lab("0a1b2c3e");
    fs::create_dir_all(bench.folder.with_file_name(&other)).unwrap();
    let other = common::prefix(&other);
    let front = format!("{other}front");
    amazon.create_network(&front, "192.168.7.0/24").unwrap();
    let with_other = bench.everything();
    amazon.remove_machine(&name, &bench.folder).unwrap();
    amazon.remove_rest(&bench.prefix).unwrap();
    bench.has("DescribeVpcs", with_other["DescribeVpcs"] - 1);
    amazon.remove_rest(&other).unwrap();
    settles(|| bench.everything(), before.clone());

    // Someone deletes it in the page of the cloud while its disk is being copied, and then that disk is
    // still there for a long time. There is nothing to do with it.
    amazon
        .create_network(&bench.name("front"), "192.168.7.0/24")
        .unwrap();
    // With the name of the other one, the cloud would take it for the same request.
    bench.make("web", &[("front", "192.168.7.10/24")], true);
    let name = bench.name("web");
    amazon.start(&[&name], true).unwrap();
    amazon.add_point(&[&name], "last").unwrap();
    while let Err(error) = by_hand("TerminateInstances", &name) {
        assert!(error.detail.contains("UnfinishedCopy"), "{error:?}");
        thread::sleep(Duration::from_millis(200));
    }
    amazon.remove_rest(&bench.prefix).unwrap();
    settles(|| amazon.names(&bench.prefix).unwrap(), Vec::new());
    settles(|| bench.everything(), before.clone());
}

#[test]
#[ignore = "needs Moto"]
fn a_machine_that_does_not_fit_is_said() {
    let bench = Bench::new("cloud-large", "eu-west-3");
    let reference = "123456789012/nothing";
    let target = bench.folder.join("other");
    let error = bench.amazon.pull(reference, &target, &mut |_| Ok(()));
    assert_eq!(error.unwrap_err().code, Code::InvalidImage);
    let missing = bench.amazon.start(&[&bench.name("none")], true);
    assert_eq!(missing.unwrap_err().code, Code::MissingMachine);
}

/// Only one looks at a time at the keys of the labs, which are the same in every region.
static ACCOUNT: Mutex<()> = Mutex::new(());

fn open_app(bench: &Bench, folder: &Path) -> Arc<App> {
    let folder = folder.join("app");
    let paths = Paths::create(&folder).unwrap();
    let connections = bench.connections.clone();
    let amazon = Amazon::new(&paths, connections.clone());
    let environments = Environments::new(vec![Arc::new(amazon)]);
    App::open_with(&folder, environments, connections, Box::new(Own)).unwrap()
}

/// Makes a network as a learner would, with something that says that it is of the tests.
fn make_network(cloud: &Aws, range: &str) -> String {
    let fields = [
        ("CidrBlock", range),
        ("TagSpecification.1.ResourceType", "vpc"),
        ("TagSpecification.1.Tag.1.Key", accounts::MARK),
        ("TagSpecification.1.Tag.1.Value", "1"),
    ];
    let made = cloud.machines("CreateVpc", &fields).unwrap();
    made["vpc"]["vpcId"].as_str().unwrap().to_string()
}

/// The same with a part of a network. An account admits very few networks.
fn make_part(cloud: &Aws, network: &str, range: &str) -> String {
    let fields = [
        ("VpcId", network),
        ("CidrBlock", range),
        ("TagSpecification.1.ResourceType", "subnet"),
        ("TagSpecification.1.Tag.1.Key", accounts::MARK),
        ("TagSpecification.1.Tag.1.Value", "1"),
    ];
    let made = cloud.machines("CreateSubnet", &fields).unwrap();
    made["subnet"]["subnetId"].as_str().unwrap().to_string()
}

/// The account is connected as the learner does it, and each mistake is said by its name.
#[test]
#[ignore = "needs a real account"]
fn connecting_says_what_is_wrong() {
    if accounts::is_only_real("what behaves like the cloud admits any key") {
        return;
    }
    let account = accounts::amazon("");
    let (folder, keys) = (
        common::workspace("cloud-connect"),
        common::Pocket::default(),
    );
    let connections = Connections::new(&Paths::create(&folder).unwrap(), Box::new(keys));
    let connections = Arc::new(connections);
    let environments = Environments::new(Vec::new());
    let app = App::open_with(&folder, environments, connections.clone(), Box::new(Own)).unwrap();
    let text = |name: &str| account.settings[name].as_str().unwrap();
    let (id, key, region) = (text("id"), account.key.reveal(), text("region"));
    let connect = |id: &str, key: &str, region: &str| {
        app.connect(NAME, &json!({ "id": id, "key": key, "region": region }))
    };
    let turned: String = key.chars().rev().collect();
    let unknown = format!("AKIA{}", "A".repeat(16));
    for (id, key, region, code) in [
        ("", key, region, Code::InvalidRequest),
        (id, key, "eu west", Code::InvalidRequest),
        (id, &turned, region, Code::NoCloudAccess),
        (&unknown, key, region, Code::NoCloudAccess),
        (id, key, "eu-nowhere-1", Code::Unreachable),
    ] {
        let error = connect(id, key, region).unwrap_err();
        assert_eq!(error.code, code, "{region}: {}", error.detail);
        assert!(!error.detail.contains(key), "the key is said");
        assert_eq!(connections.settings(NAME), None);
    }
    // As it is copied from a page.
    connect(&format!(" {id}"), &format!("{key}\n"), region).unwrap();
    let kept = connections.settings(NAME).unwrap();
    assert_eq!(kept, account.settings);
    // Without showing it if it is not the same.
    assert!(connections.key(NAME).unwrap().reveal() == key);
    // One that does not work does not take the place of the one that does.
    connect(id, &turned, region).unwrap_err();
    assert_eq!(connections.settings(NAME).unwrap(), kept);
    app.disconnect(NAME).unwrap();
    assert_eq!(connections.settings(NAME), None);
}

/// The certification that has a lab in the account. It returns its key.
fn install(app: &Arc<App>, catalog: &common::Catalog) -> String {
    app.link(&catalog.address).unwrap();
    common::wait(app);
    let key = catalog.key("other-environments");
    app.install(&key).unwrap();
    common::wait(app);
    key
}

/// What is deleted without a connection is deleted when there is one, without asking again.
#[test]
#[ignore = "needs Moto"]
fn without_a_connection_it_is_deleted_later() {
    let _turn = ACCOUNT.lock().unwrap_or_else(|broken| broken.into_inner());
    let mut bench = Bench::new("cloud-line", "eu-central-1");
    let is_cut = Arc::new(AtomicBool::new(false));
    accounts::way(&mut bench.account, is_cut.clone());
    let settings = bench.account.settings.clone();
    let saved = bench.connections.save(NAME, settings, &bench.account.key);
    saved.unwrap();
    let before = bench.everything();

    let folder = common::workspace("cloud-line-lab");
    let catalog = common::Catalog::serve(&folder);
    let app = open_app(&bench, &folder);
    let key = install(&app, &catalog);
    app.open_exercise(&key, "create-network", "es", None, true)
        .unwrap();
    common::wait(&app);
    let labs = || app.labs().unwrap()["labs"].clone();
    let id = labs()[0]["id"].as_str().unwrap().to_string();
    // The other key makes it, and while the lab is open it is of the lab.
    make_network(&bench.cloud, "10.20.0.0/16");
    app.grade(&id).unwrap();
    common::wait(&app);
    assert_ne!(bench.everything(), before);

    is_cut.store(true, Ordering::Relaxed);
    app.watch_remote();
    app.delete_lab(&id).unwrap();
    common::wait(&app);
    assert_eq!(labs()[0]["problem"]["error"], "unreachable", "{}", labs());
    assert_eq!(labs()[0]["complete"], false);
    is_cut.store(false, Ordering::Relaxed);
    let start = Instant::now();
    let limit = Duration::from_secs(90) + accounts::patience();
    while labs() != json!([]) {
        assert!(start.elapsed() < limit, "{}", labs());
        thread::sleep(Duration::from_millis(500));
    }
    settles(|| bench.everything(), before.clone());

    // One that cannot be reached any more can be forgotten, only after asking for its deletion.
    app.open_exercise(&key, "create-network", "es", None, true)
        .unwrap();
    common::wait(&app);
    let id = labs()[0]["id"].as_str().unwrap().to_string();
    let own = labs()[0]["space"]["own"].clone();
    assert_eq!(app.forget_lab(&id).unwrap_err().code, Code::InvalidRequest);
    is_cut.store(true, Ordering::Relaxed);
    app.delete_lab(&id).unwrap();
    common::wait(&app);
    app.forget_lab(&id).unwrap();
    common::wait(&app);
    assert_eq!(labs(), json!([]));
    // And it is still possible to see that it is there.
    is_cut.store(false, Ordering::Relaxed);
    assert_eq!(app.lost_labs(NAME).unwrap()[0]["id"], id);
    app.delete_lost(NAME, &id).unwrap();
    common::wait(&app);
    assert_eq!(app.lost_labs(NAME).unwrap(), json!([]));
    // What was in the account has no name of the lab, and whoever forgets it knows that it stays there.
    assert!(!list(&own).is_empty());
    for one in list(&own) {
        let fields = [("VpcId", one["id"].as_str().unwrap())];
        bench.cloud.machines("DeleteVpc", &fields).unwrap();
    }
    settles(|| bench.everything(), before);
}

/// The learner makes things in the account, with the key of the lab.
#[test]
#[ignore = "needs Moto"]
fn a_lab_in_the_account_only_deletes_what_is_its_own() {
    let _turn = ACCOUNT.lock().unwrap_or_else(|broken| broken.into_inner());
    let bench = Bench::new("cloud-account", "eu-north-1");
    let network = make_network;
    // The learner already had this one.
    let known = network(&bench.cloud, "10.99.0.0/16");
    let before = bench.everything();

    // With a role of its own, a certification could do anything in the account.
    let account = bench.amazon.account().unwrap();
    let instance = "AWS::EC2::Instance";
    let open = |kind: &str, others: &[&str]| {
        let others: Vec<_> = others
            .iter()
            .map(|id| (kind.into(), (*id).into()))
            .collect();
        account.open(
            &bench.prefix,
            &[kind.into()],
            &others.iter().collect::<Vec<_>>(),
        )
    };
    // Nor could the key of a lab give a role to what cannot exist without one.
    for kind in [
        "AWS::IAM::Role",
        "AWS::Lambda::Function",
        "AWS::SSM::Association",
    ] {
        assert_eq!(open(kind, &[]).unwrap_err().code, Code::RefusedKind);
        let refused = account.check_kinds(&[kind.into()]).unwrap_err();
        assert_eq!(refused.code, Code::RefusedKind);
    }
    // What already had one would lend it to whoever changed what it runs.
    if !accounts::is_only_simulated("machines that already had a role") {
        let refused = open(instance, &["i-plain", "i-role", "i-gone"]).unwrap_err();
        assert_eq!(refused.code, Code::RolesInAccount);
        assert_eq!(refused.detail, format!("{instance} i-role"));
        open(instance, &["i-plain", "i-gone"]).unwrap();
    }
    // Of a template, the cloud does not say what it has inside.
    let refused = open("AWS::EC2::LaunchTemplate", &["lt-1"]).unwrap_err();
    assert_eq!(refused.code, Code::RolesInAccount);
    account.close(&bench.prefix).unwrap();

    let folder = common::workspace("cloud-account-lab");
    let catalog = common::Catalog::serve(&folder);
    let open = || open_app(&bench, &folder);
    let app = open();
    let key = install(&app, &catalog);
    let places = app.connections().unwrap();
    let mut places = places.as_array().unwrap().iter();
    let amazon = places.find(|place| place["name"] == NAME).unwrap();
    let policy = amazon["texts"]["policy"].to_string();
    let roles = format!("role/{}-*", common::identifier());
    assert!(policy.contains(&roles), "{policy}");

    let look_at = |app: &App, exercise: &str| {
        common::wait(app);
        app.exercise(&key, exercise, "es").unwrap()
    };
    let look = |app: &App| look_at(app, "create-network");
    assert_eq!(look(&app)["problems"], json!([]));
    // Nobody knows what it will cost, and it says so before making anything.
    app.open_exercise(&key, "create-network", "es", None, false)
        .unwrap();
    let problem = look(&app)["problem"].clone();
    assert_eq!(problem["error"], "cost-not-accepted");
    assert_eq!(problem["facts"]["cost"], Value::Null);
    assert_eq!(
        problem["facts"]["resources"],
        json!(["AWS::EC2::Subnet", "AWS::EC2::VPC"])
    );
    let roles = || {
        let fields = [("MaxItems", "1000")];
        let found = bench
            .cloud
            .ask(platform::aws::IDENTITIES, "ListRoles", &fields)
            .unwrap();
        let roles = list(&found["ListRolesResult"]["Roles"]).iter();
        // A real account has others.
        let own = format!("{}-", common::identifier());
        let names = roles.filter_map(|role| role["RoleName"].as_str());
        names.filter(|name| name.starts_with(&own)).count()
    };
    settles(roles, 0);

    app.open_exercise(&key, "create-network", "es", None, true)
        .unwrap();
    let view = look(&app);
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    settles(roles, 1);
    // Nobody can do more with the key of a lab than with that of the application.
    let name = format!("{}space", common::prefix(&id));
    let asked = [("RoleName", name.as_str())];
    match bench
        .cloud
        .ask(platform::aws::IDENTITIES, "GetRole", &asked)
    {
        // The application does not need to look at it, so it is not in the permissions that it asks for.
        Err(error) if error.code == Code::NoCloudPermission && accounts::are_real() => {
            println!("this key cannot see the limit of the role");
        }
        found => {
            let found = found.unwrap();
            let limit = found["GetRoleResult"]["Role"]["PermissionsBoundary"].to_string();
            let own = format!("policy/{}", platform::labs::aws::policy_name());
            assert!(limit.contains(&own), "{found}");
        }
    }
    let entry = app.enter_space(&id).unwrap();
    let text = |name: &str| entry.variables[name].clone();
    let own = Key {
        id: text("AWS_ACCESS_KEY_ID"),
        secret: Secret::new(text("AWS_SECRET_ACCESS_KEY")),
        session: Some(Secret::new(text("AWS_SESSION_TOKEN"))),
    };
    let learner = bench.cloud.with_key(own);
    assert_eq!(text("AWS_DEFAULT_REGION"), learner.region);
    let grade_of = |app: &Arc<App>, exercise: &str| {
        app.grade(&id).unwrap();
        let view = look_at(app, exercise);
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view["attempt"]["points"].as_f64().unwrap()
    };
    let grade = |app: &Arc<App>| grade_of(app, "create-network");
    assert_eq!(grade(&app), 0.0);
    let name = |id: &str, name: &str| {
        let fields = [
            ("ResourceId.1", id),
            ("Tag.1.Key", "Name"),
            ("Tag.1.Value", name),
        ];
        learner.machines("CreateTags", &fields).unwrap();
    };
    let made = network(&learner, "10.20.0.0/16");
    name(&made, "lumen");
    assert_eq!(grade(&app), 1.0);
    let fields = [("VpcId", made.as_str()), ("CidrBlock", "10.20.30.0/24")];
    let part = learner.machines("CreateSubnet", &fields).unwrap();
    name(part["subnet"]["subnetId"].as_str().unwrap(), "offices");
    assert_eq!(grade(&app), 2.0);
    // With what was already made when it began.
    let own = |app: &App| list(&look(app)["lab"]["space"]["own"]).len();
    assert_eq!(own(&app), 3);

    // Another exercise goes on from the network that the learner has made.
    let grade = |app: &Arc<App>| grade_of(app, "divide-network");
    let divide = || {
        app.open_exercise(&key, "divide-network", "es", None, true)
            .unwrap();
        let view = look_at(&app, "divide-network");
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        assert_eq!((grade(&app), own(&app)), (1.0, 4));
    };
    divide();
    let fields = [("VpcId", made.as_str()), ("CidrBlock", "10.20.50.0/24")];
    let part = learner.machines("CreateSubnet", &fields).unwrap();
    name(part["subnet"]["subnetId"].as_str().unwrap(), "workshop");
    assert_eq!((grade(&app), own(&app)), (2.0, 5));
    // To begin it again, everything that it needs is made again without the learner.
    divide();
    let fields = [("Filter.1.Name", "vpc-id"), ("Filter.1.Value.1", &made)];
    let left = bench.cloud.all("DescribeSubnets", &fields, "subnetSet");
    assert!(left.unwrap().is_empty());

    // What another computer makes meanwhile for its own labs is not touched, and it is known that it is
    // there.
    let other = common::prefix("0abc1234");
    let foreign = network(&bench.cloud, "10.97.0.0/16");
    let fields = [
        ("ResourceId.1", foreign.as_str()),
        ("Tag.1.Key", "Name"),
        ("Tag.1.Value", &format!("{other}_space")),
    ];
    bench.cloud.machines("CreateTags", &fields).unwrap();
    let zone = format!("{}a", bench.cloud.region);
    let volume = [
        ("AvailabilityZone", zone.as_str()),
        ("Size", "1"),
        ("TagSpecification.1.ResourceType", "volume"),
        ("TagSpecification.1.Tag.1.Key", "Name"),
        ("TagSpecification.1.Tag.1.Value", &format!("{other}data")),
    ];
    bench.cloud.machines("CreateVolume", &volume).unwrap();
    assert_eq!((grade(&app), own(&app)), (1.0, 4));
    let names = json!([format!("{other}_space"), format!("{other}data")]);
    let lost = app.lost_labs("cloud:aws").unwrap();
    assert_eq!(lost, json!([{ "id": "0abc1234", "names": names }]));
    assert!(app.delete_lost("cloud:aws", &id).is_err());
    app.delete_lost("cloud:aws", "0abc1234").unwrap();
    common::wait(&app);
    assert_eq!(app.lost_labs("cloud:aws").unwrap(), json!([]));
    assert_eq!(list(&app.labs().unwrap()["labs"]).len(), 1);

    let record = folder.join("app/labs").join(&id).join("space.json");
    let change = |change: &dyn Fn(&mut Value)| {
        let mut written = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        change(&mut written);
        fs::write(&record, written.to_string()).unwrap();
    };
    let part = |id: &str| ("AWS::EC2::Subnet".to_string(), id.to_string());
    // What appears a moment after it is closed could have been made with its key, and the learner is asked.
    app.stop_labs().unwrap();
    let late = make_part(&bench.cloud, &known, "10.99.1.0/24");
    let app = open();
    app.enter_space(&id).unwrap();
    let asked = app.labs().unwrap()["labs"][0]["space"]["unclear"].clone();
    assert_eq!(asked[0]["id"], late.as_str(), "{asked}");
    app.claim_resources(&id, &[part(&late)], false).unwrap();
    // What appears later is not of the lab.
    app.stop_labs().unwrap();
    change(&|written| written["sealed"] = written["seen"].clone());
    let mine = make_part(&bench.cloud, &known, "10.99.2.0/24");
    let app = open();
    app.enter_space(&id).unwrap();
    // The computer loses its power, and nobody looks for a while.
    change(&|written| written["seen"] = json!(0));
    let unclear = make_part(&learner, &known, "10.99.3.0/24");
    app.delete_lab(&id).unwrap();
    common::wait(&app);
    let left = app.labs().unwrap()["labs"][0].clone();
    assert_eq!(left["problem"]["error"], "unclear-resources", "{left}");
    let asked = list(&left["space"]["unclear"]);
    assert_eq!((asked.len(), &asked[0]["id"]), (1, &json!(unclear)));
    // What was known is already deleted, and nobody can make anything else.
    assert_eq!(list(&left["space"]["own"]).len(), 0);
    settles(roles, 0);
    app.claim_resources(&id, &[part(&unclear)], true).unwrap();
    app.delete_lab(&id).unwrap();
    common::wait(&app);
    assert_eq!(app.labs().unwrap()["labs"], json!([]));
    for own in [&late, &mine] {
        let fields = [("SubnetId", own.as_str())];
        bench.cloud.machines("DeleteSubnet", &fields).unwrap();
    }
    settles(|| bench.everything(), before);
    let fields = [("VpcId", known.as_str())];
    bench.cloud.machines("DeleteVpc", &fields).unwrap();
}
