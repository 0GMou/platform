//! What is asked to the cloud of Amazon, against something that behaves like it, in the address that
//! `MOTO` has. Nothing here turns on a real machine nor costs anything, and so it does not prove that the
//! real cloud admits it: `tests/cloud-server/server.py - <folder> 5000`, and then
//! `MOTO=http://127.0.0.1:5000 cargo test --test cloud -- --ignored`.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::aws::{Aws, IDENTITIES, Key};
use platform::connections::Connections;
use platform::error::Code;
use platform::labs::aws::{Amazon, NAME, scripts, try_settings_in};
use platform::labs::environments::Environments;
use platform::labs::provider::{NewCard, NewMachine, Power, Provider};
use platform::paths::Paths;
use platform::system::Own;
use platform::system::keys::Secret;
use serde_json::{Value, json};
use standard::certification::list;

struct Bench {
    endpoint: String,
    connections: Arc<Connections>,
    cloud: Aws,
    amazon: Amazon,
    /// Of the lab.
    folder: PathBuf,
    base: PathBuf,
    prefix: String,
}

/// The one of the server of the tests.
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
    /// Each one uses a region of its own, so the tests do not see each other.
    fn new(name: &str, region: &str) -> Self {
        let endpoint = env::var("MOTO").expect("the address of Moto");
        let root = common::workspace(name);
        let paths = Paths::create(&root).unwrap();
        let secret = Secret::new("secret");
        let settings = json!({ "id": "AKIDEXAMPLE", "region": region, "endpoint": endpoint, "account": "123456789012" });
        let connections = Connections::new(&paths, Box::new(common::Pocket::default()));
        connections.save(NAME, settings, &secret).unwrap();
        let key = Key {
            id: "AKIDEXAMPLE".into(),
            secret,
            session: None,
        };
        let cloud = Aws::new(key, region, Some(&endpoint));
        let connections = Arc::new(connections);
        let amazon = Amazon::new(&paths, connections.clone());
        let target = paths.images.join("image");
        let base = amazon.pull(IMAGE, &target, &mut |_| Ok(())).unwrap();
        assert!(amazon.has(&base).unwrap());
        let folder = paths.labs.join("0a1b2c3d");
        fs::create_dir_all(&folder).unwrap();
        Bench {
            endpoint,
            connections,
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
            base: Some(&self.base),
            seed: Some(Path::new("")),
            files: &[("user-data", "#cloud-config\n{}".into())],
            memory_mib: 1024,
            memory_limit_mib: 4096,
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
        // Its name has been seen, and the cloud stops showing it once more.
        assert!(self.amazon.list(&name).unwrap().machines.is_empty());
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
    // Another one right after it, which the cloud does not admit at first.
    amazon.add_point(&names, "two").unwrap();
    assert_eq!(bench.everything()["DescribeSnapshots"], 8);
    for name in names {
        amazon.remove_point(name, "two").unwrap();
    }
    // They are still being made, so they are left for the end.
    assert_eq!(bench.everything()["DescribeSnapshots"], 8);
    for _ in 0..2 {
        amazon.restore_point(&names, "one").unwrap();
        assert_eq!(bench.power("web"), Power::Off);
        let now = bench.everything();
        assert_eq!((now["DescribeVolumes"], now["DescribeAddresses"]), (4, 0));
        amazon.start(&names, true).unwrap();
    }
    amazon.remove_point(names[0], "one").unwrap();
    assert_eq!(bench.everything()["DescribeSnapshots"], 6);

    // Off, only its disks are left.
    amazon.save(&names).unwrap();
    assert_eq!(bench.power("store"), Power::Off);
    assert_eq!(bench.everything()["DescribeAddresses"], 0);

    // With a copy that is still being made.
    amazon.add_point(&names, "last").unwrap();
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
    // Until it is written down how to reach it, it is not on, and it is turned on again.
    let address = bench.folder.join(format!("{name}.address"));
    fs::create_dir(&address).unwrap();
    amazon.start(&[&name], true).unwrap_err();
    assert_eq!(bench.power("server"), Power::Moving);
    fs::remove_dir(&address).unwrap();
    amazon.start(&[&name], true).unwrap();
    assert_eq!(bench.power("server"), Power::On);
    assert_eq!(bench.everything()["DescribeAddresses"], 1);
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
    let bench = Bench::new("cloud-line", "eu-central-1");
    let is_cut = Arc::new(AtomicBool::new(false));
    let mut settings = bench.connections.settings(NAME).unwrap();
    settings["endpoint"] = json!(common::line(&bench.endpoint, is_cut.clone()));
    let secret = Secret::new("secret");
    bench.connections.save(NAME, settings, &secret).unwrap();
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
    let made = bench
        .cloud
        .machines("CreateVpc", &[("CidrBlock", "10.20.0.0/16")]);
    made.unwrap();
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
    while labs() != json!([]) {
        assert!(start.elapsed() < Duration::from_secs(90), "{}", labs());
        thread::sleep(Duration::from_millis(500));
    }
    assert_eq!(bench.everything(), before);

    // One that cannot be reached any more can be forgotten, only after asking for its deletion.
    app.open_exercise(&key, "create-network", "es", None, true)
        .unwrap();
    common::wait(&app);
    let id = labs()[0]["id"].as_str().unwrap().to_string();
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
}

/// The learner makes things in the account, with the key of the lab.
#[test]
#[ignore = "needs Moto"]
fn a_lab_in_the_account_only_deletes_what_is_its_own() {
    let _turn = ACCOUNT.lock().unwrap_or_else(|broken| broken.into_inner());
    let bench = Bench::new("cloud-account", "eu-north-1");
    let network = |cloud: &Aws, range: &str| -> String {
        let made = cloud
            .machines("CreateVpc", &[("CidrBlock", range)])
            .unwrap();
        made["vpc"]["vpcId"].as_str().unwrap().to_string()
    };
    // The learner already had this one.
    network(&bench.cloud, "10.99.0.0/16");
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
        assert_eq!(open(kind, &[]).unwrap_err().code, Code::NotSupported);
    }
    // What already had one would lend it to whoever changed what it runs.
    let refused = open(instance, &["i-plain", "i-role", "i-gone"]).unwrap_err();
    assert_eq!(refused.code, Code::RolesInAccount);
    assert_eq!(refused.detail, format!("{instance} i-role"));
    open(instance, &["i-plain", "i-gone"]).unwrap();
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
    let script = amazon["texts"]["prepare"].to_string();
    assert!(script.contains("role/learning-platform-*"), "{script}");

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
        let found = bench
            .cloud
            .ask(platform::aws::IDENTITIES, "ListRoles", &[])
            .unwrap();
        list(&found["ListRolesResult"]["Roles"]).len()
    };
    assert_eq!(roles(), 0);

    app.open_exercise(&key, "create-network", "es", None, true)
        .unwrap();
    let view = look(&app);
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    assert_eq!(roles(), 1);
    let entry = app.enter_space(&id).unwrap();
    let text = |name: &str| entry.variables[name].clone();
    let own = Key {
        id: text("AWS_ACCESS_KEY_ID"),
        secret: Secret::new(text("AWS_SECRET_ACCESS_KEY")),
        session: Some(Secret::new(text("AWS_SESSION_TOKEN"))),
    };
    let learner = Aws::new(own, &text("AWS_DEFAULT_REGION"), Some(&bench.endpoint));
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
    let other = "learning-platform-0abc1234-";
    let foreign = network(&bench.cloud, "10.97.0.0/16");
    let fields = [
        ("ResourceId.1", foreign.as_str()),
        ("Tag.1.Key", "Name"),
        ("Tag.1.Value", &format!("{other}_space")),
    ];
    bench.cloud.machines("CreateTags", &fields).unwrap();
    let volume = [
        ("AvailabilityZone", "eu-north-1a"),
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

    // Once closed, what appears is not of the lab.
    app.stop_labs().unwrap();
    let mine = network(&bench.cloud, "10.98.0.0/16");
    let app = open();
    app.enter_space(&id).unwrap();
    // The computer loses its power, and nobody looks for a while.
    let record = folder.join("app/labs").join(&id).join("space.json");
    let mut written: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    written["seen"] = json!(0);
    fs::write(&record, written.to_string()).unwrap();
    let unclear = network(&learner, "10.21.0.0/16");
    app.delete_lab(&id).unwrap();
    common::wait(&app);
    let left = app.labs().unwrap()["labs"][0].clone();
    assert_eq!(left["problem"]["error"], "unclear-resources", "{left}");
    assert_eq!(left["space"]["unclear"][0]["id"], unclear.as_str());
    // What was known is already deleted, and nobody can make anything else.
    assert_eq!((list(&left["space"]["own"]).len(), roles()), (0, 0));
    let names = [("AWS::EC2::VPC".to_string(), unclear.clone())];
    app.claim_resources(&id, &names, true).unwrap();
    app.delete_lab(&id).unwrap();
    common::wait(&app);
    assert_eq!(app.labs().unwrap()["labs"], json!([]));
    bench
        .cloud
        .machines("DeleteVpc", &[("VpcId", &mine)])
        .unwrap();
    assert_eq!(bench.everything(), before);
}

/// Pastes a text in something that behaves like the terminal of the cloud. Returns what it says.
fn paste(script: &Value, endpoint: &str) -> (bool, String) {
    let shell = Command::new("bash")
        .args(["-c", script.as_str().unwrap()])
        .env("AWS_ENDPOINT_URL", endpoint)
        .env("AWS_REGION", "eu-south-2")
        .env("AWS_ACCESS_KEY_ID", "administrator")
        .env("AWS_SECRET_ACCESS_KEY", "administrator")
        .output()
        .unwrap();
    let said = [shell.stdout, shell.stderr].concat();
    (
        shell.status.success(),
        String::from_utf8_lossy(&said).into(),
    )
}

#[test]
#[ignore = "needs Moto and the command of AWS"]
fn the_script_gives_a_key_and_takes_everything_away() {
    let endpoint = env::var("MOTO").expect("the address of Moto");
    let services = BTreeSet::from(["s3".to_string()]);
    let enter = || {
        let texts = scripts(&services).unwrap();
        let (is_done, said) = paste(&texts["prepare"], &endpoint);
        assert!(is_done, "{said}");
        let written = json!({ "answer": said });
        let (settings, key) = try_settings_in(&written, Some(&endpoint)).unwrap();
        // Nobody who looks at the terminal has the key.
        assert!(!said.contains(key.reveal()));
        assert_eq!(settings["region"], "eu-south-2");
        assert_eq!(settings["account"], "123456789012");
        let used = Key {
            id: settings["id"].as_str().unwrap().into(),
            secret: key,
            session: None,
        };
        Aws::new(used, "eu-south-2", Some(&endpoint))
    };
    enter();
    // Again, the first key is of no use.
    let cloud = enter();
    let user = [("UserName", "learning-platform")];
    let keys = cloud.ask(IDENTITIES, "ListAccessKeys", &user).unwrap();
    let keys = &keys["ListAccessKeysResult"]["AccessKeyMetadata"];
    assert_eq!(list(keys).len(), 1, "{keys}");

    let fields = [
        ("CidrBlock", "10.9.0.0/16"),
        ("TagSpecification.1.ResourceType", "vpc"),
        ("TagSpecification.1.Tag.1.Key", "Name"),
        (
            "TagSpecification.1.Tag.1.Value",
            "learning-platform-0a1b2c3f-_space",
        ),
    ];
    let lab = cloud.machines("CreateVpc", &fields).unwrap();
    let remove = || paste(&scripts(&services).unwrap()["remove"], &endpoint);
    let (is_done, said) = remove();
    assert!(!is_done && said.contains("There are still labs"), "{said}");
    let network = [("VpcId", lab["vpc"]["vpcId"].as_str().unwrap())];
    cloud.machines("DeleteVpc", &network).unwrap();
    // The other tests have labs in the same account for a while.
    let start = Instant::now();
    let said = loop {
        let (is_done, said) = remove();
        if is_done || start.elapsed() > Duration::from_secs(240) {
            break said;
        }
    };
    assert!(said.contains("Nothing is left"), "{said}");
    let gone = cloud.ask(IDENTITIES, "GetUser", &user).unwrap_err();
    assert!(gone.detail.contains("NoSuchEntity"), "{gone:?}");
}
