//! What is asked to the cloud of Oracle, against something that behaves like it, in the address that
//! `ORACLE` has. Nothing there turns on a real machine nor costs anything, and so it does not prove that
//! the real cloud admits it: `../mocks/servers/cloud/oracle.py - <folder> 5003`, and then
//! `ORACLE=http://127.0.0.1:5003 cargo test --test oracle -- --ignored`.
//!
//! In a real account only what is free is made: `common/accounts.rs` says how, and `cloud.rs` what
//! `HTTPS_PROXY` is for.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::connections::Connections;
use platform::error::Code;
use platform::labs::environments::Environments;
use platform::labs::lab::Card;
use platform::labs::oci::{NAME, Oracle, texts, try_settings_in};
use platform::labs::provider::{Firmware, NewCard, NewMachine, Power, Provider};
use platform::oci::{CORE, Oci};
use platform::paths::Paths;
use platform::system::Own;
use platform::system::keys::Secret;
use serde_json::{Value, json};
use signatures::oracle::make_key;

use common::accounts::{self, Account, Turn, settles};

struct Bench {
    account: Account,
    connections: Arc<Connections>,
    oracle: Oracle,
    cloud: Oci,
    place: String,
    /// Of the lab.
    folder: PathBuf,
    base: PathBuf,
    prefix: String,
    /// Another lab of the same account.
    other: String,
    _turn: Turn,
}

const IMAGE: &str = "Canonical-Ubuntu-24.04-aarch64";

const KINDS: [&str; 9] = [
    "/instances",
    "/bootVolumes",
    "/volumes",
    "/bootVolumeBackups",
    "/volumeBackups",
    "/vcns",
    "/subnets",
    "/networkSecurityGroups",
    "/internetGateways",
];

/// An account of its own in what behaves like the cloud, with what the learner prepares once.
fn make_account(name: &str) -> Account {
    let endpoint = env::var("ORACLE").expect("the address of what behaves like the cloud");
    let (secret, public) = make_key().unwrap();
    let account = format!("{name}-{}", &platform::paths::key(&[&public])[..8]);
    let place = format!("{account}-place");
    let asked = json!({
        "who": format!("{account}/user/00:11"), "public": public, "place": place,
        "policy": common::copied("policy"),
    });
    tell(&endpoint, "keys", &asked);
    let quotas = json!({ "place": place, "statements": common::copied("quotas") });
    tell(&endpoint, "quotas", &quotas);
    let settings = json!({
        "account": account, "user": "user", "fingerprint": "00:11", "region": "eu-madrid-1",
        "place": place, "endpoint": endpoint,
    });
    let key = Secret::new(secret);
    Account { settings, key }
}

fn tell(endpoint: &str, what: &str, asked: &Value) -> Value {
    let agent = ureq::Agent::new_with_defaults();
    let address = format!("{endpoint}/test/{what}");
    let mut answer = agent.post(address).send(asked.to_string()).unwrap();
    serde_json::from_str(&answer.body_mut().read_to_string().unwrap()).unwrap_or_default()
}

impl Bench {
    /// Each one uses an account of its own, so the tests do not see each other. In a real one they wait
    /// for each other.
    fn new(name: &str) -> Self {
        let turn = accounts::turn();
        let account = accounts::real(NAME).unwrap_or_else(|| make_account(name));
        let paths = Paths::create(&common::workspace(name)).unwrap();
        let connections = Connections::new(&paths, Box::new(common::Pocket::default()));
        let settings = account.settings.clone();
        let place = settings["place"].as_str().unwrap().to_string();
        connections.save(NAME, settings, &account.key).unwrap();
        let cloud = account.oci();
        let connections = Arc::new(connections);
        let oracle = Oracle::new(&paths, connections.clone());
        oracle.check().unwrap();
        let target = paths.images.join("image");
        let base = oracle.pull(IMAGE, &target, &mut |_| Ok(())).unwrap();
        assert!(oracle.has(&base).unwrap());
        let [lab, other] = ["0a1b2c3d", "0a1b2c3e"].map(accounts::lab);
        for id in [&lab, &other] {
            fs::create_dir_all(paths.labs.join(id)).unwrap();
        }
        let bench = Bench {
            account,
            connections,
            oracle,
            cloud,
            place,
            folder: paths.labs.join(&lab),
            base,
            prefix: common::prefix(&lab),
            other: common::prefix(&other),
            _turn: turn,
        };
        // Nobody else can have anything there while it is counted.
        assert_eq!(bench.everything(), BTreeMap::new());
        bench
    }

    /// Changes something in what behaves like the cloud.
    fn tell(&self, what: &str, asked: &Value) {
        let endpoint = self.account.settings["endpoint"].as_str().unwrap();
        tell(endpoint, what, asked);
    }

    fn name(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }

    fn all(&self, kind: &str) -> Vec<Value> {
        let place = [("compartmentId", self.place.as_str())];
        let mut found = self.cloud.all(CORE, kind, &place).unwrap();
        found.retain(|one| one["lifecycleState"] != "TERMINATED");
        // They are copies until the cloud ends making them, and also when it has not been able to.
        found.retain(|one| one["lifecycleState"] != "DELETED");
        found
    }

    /// Waits until the account has some things of a kind, and no more.
    #[track_caller]
    fn has(&self, kind: &str, amount: usize) {
        settles(|| self.all(kind).len(), amount);
    }

    #[track_caller]
    fn is_empty(&self) {
        settles(|| self.everything(), BTreeMap::new());
    }

    /// Everything that the account has, as many of each kind.
    fn everything(&self) -> BTreeMap<&'static str, usize> {
        let count = |kind: &&'static str| (*kind, self.all(kind).len());
        KINDS
            .iter()
            .map(count)
            .filter(|(_, count)| *count > 0)
            .collect()
    }

    /// Nothing has gone beyond what is free, not even for a moment. The real cloud does not say it, and
    /// refuses it with its quotas.
    fn check_free(&self) {
        let Some(endpoint) = self.account.settings["endpoint"].as_str() else {
            return;
        };
        let agent = ureq::Agent::new_with_defaults();
        let address = format!("{endpoint}/test/charged");
        let mut said = agent.get(address).call().unwrap();
        let said: Value = serde_json::from_str(&said.body_mut().read_to_string().unwrap()).unwrap();
        let own = said
            .as_array()
            .unwrap()
            .iter()
            .find(|one| one[0] == self.account.settings["account"]);
        assert_eq!(own, None);
    }

    fn make(
        &self,
        name: &str,
        network: &str,
        address: &str,
        size: (u64, u64),
        extra: &[u64],
    ) -> platform::error::Result<()> {
        let network = self.name(network);
        let name = self.name(name);
        let new = NewMachine {
            name: &name,
            host: "machine",
            folder: &self.folder,
            base: Some(&self.base),
            seed: Some(&self.folder.join("machine.iso")),
            files: &[("user-data", "#cloud-config\n".into())],
            memory_mib: size.1,
            memory_limit_mib: size.1,
            firmware: Firmware::Signed,
            is_windows: false,
            processors: size.0,
            disk_gib: 8,
            extra_disks_gib: extra.to_vec(),
            extra_bases: &[],
            cards: vec![NewCard {
                network: &network,
                hardware: "020102030405",
                address,
            }],
            internet: Some("020102030406"),
            nested: false,
            by_network: false,
        };
        self.oracle.create_machine(&new).map(drop)
    }

    fn power(&self, name: &str) -> Power {
        let found = self.oracle.list(&self.prefix).unwrap().machines;
        let name = self.name(name);
        found
            .iter()
            .find(|machine| machine.name == name)
            .unwrap()
            .power
    }

    /// The names of the disks that a machine has at hand, without the first one.
    fn joined(&self, machine: &str) -> Vec<String> {
        let machines = self.all("/instances");
        let machine = machines.iter().find(|one| one["displayName"] == machine);
        let place = [
            ("compartmentId", self.place.as_str()),
            ("instanceId", machine.unwrap()["id"].as_str().unwrap()),
        ];
        let links = self.cloud.all(CORE, "/volumeAttachments", &place).unwrap();
        let joined = links
            .iter()
            .filter(|link| link["lifecycleState"] == "ATTACHED");
        let joined: Vec<_> = joined.map(|link| &link["volumeId"]).collect();
        let mut disks = self.all("/volumes");
        disks.retain(|disk| joined.contains(&&disk["id"]));
        let names = disks.iter().map(|disk| disk["displayName"].as_str());
        names.map(|name| name.unwrap().to_string()).collect()
    }

    fn remove(&self, prefix: &str) {
        for machine in self.oracle.list(prefix).unwrap().machines {
            self.oracle
                .remove_machine(&machine.name, &self.folder)
                .unwrap();
        }
        self.oracle.remove_rest(prefix).unwrap();
    }
}

/// A test that fails in a real account does not leave there what takes the room of the next one.
impl Drop for Bench {
    fn drop(&mut self) {
        if thread::panicking() && accounts::are_real() {
            for machine in self.all("/instances") {
                let name = machine["displayName"].as_str().unwrap_or_default();
                let _ = self.oracle.remove_machine(name, &self.folder);
            }
            println!("deleted: {:?}", self.oracle.remove_rest(&self.prefix));
        }
    }
}

/// The names of the disks that a machine has now, and of which copy each one comes.
fn disks(bench: &Bench) -> BTreeSet<(String, bool)> {
    let all = ["/bootVolumes", "/volumes"]
        .into_iter()
        .flat_map(|kind| bench.all(kind));
    let all = all.map(|disk| {
        let name = disk["displayName"].as_str().unwrap();
        // The cloud writes something behind the name of those that it makes with a machine.
        let name = name.split(" (").next().unwrap().to_string();
        (name, disk["sourceDetails"]["id"].is_string())
    });
    all.collect()
}

/// Another program holds the file for a moment, and the power of a machine that does not answer is cut.
#[test]
#[ignore = "needs what behaves like the cloud"]
fn a_machine_whose_address_cannot_be_read_keeps_its_power() {
    let bench = Bench::new("oracle-address");
    let name = bench.name("front");
    bench.oracle.create_network(&name, "10.30.0.0/24").unwrap();
    bench
        .make("web", "front", "10.30.0.10/24", (1, 6000), &[])
        .unwrap();
    let name = bench.name("web");
    let names = [name.as_str()];
    bench.oracle.start(&names, true).unwrap();
    let taken = common::take(&bench.folder.join(format!("{name}.address")));
    let failed = bench.oracle.save(&names).unwrap_err();
    assert_eq!(failed.code, Code::Files);
    assert_eq!(bench.power("web"), Power::On);
    drop(taken);
    bench.remove(&bench.prefix);
    bench.is_empty();
}

#[test]
#[ignore = "needs what behaves like the cloud"]
fn a_lab_is_made_and_deleted_without_leaving_anything() {
    let bench = Bench::new("oracle-life");
    let oracle = &bench.oracle;
    oracle
        .create_network(&bench.name("front"), "10.30.0.0/24")
        .unwrap();
    bench
        .make("web", "front", "10.30.0.10/24", (1, 6000), &[1])
        .unwrap();
    bench
        .make("store", "front", "10.30.0.11/24", (1, 1024), &[])
        .unwrap();
    let names = [bench.name("web"), bench.name("store")];
    let names = names.each_ref().map(String::as_str);
    let cards = oracle.cards(names[0]).unwrap();
    let mut addresses = cards.iter().filter_map(Card::host);
    assert!(addresses.any(|address| address == "10.30.0.10"));
    assert!(cards.iter().all(|card| card.hardware.len() == 12));
    let machines = bench.all("/instances");
    let web = machines.iter().find(|one| one["displayName"] == names[0]);
    // The real cloud says more of it.
    let size = &web.unwrap()["shapeConfig"];
    let size = ["ocpus", "memoryInGBs"].map(|what| size[what].as_f64().unwrap());
    assert_eq!(size, [1.0, 6.0]);
    assert_eq!(bench.power("web"), Power::Moving);

    // Only the learner enters, and only the machines of a network talk in it.
    let groups = bench.all("/networkSecurityGroups");
    let rules = |name: &str| {
        let name = bench.name(name);
        let group = groups
            .iter()
            .find(|group| group["displayName"] == name)
            .unwrap();
        let id = group["id"].as_str().unwrap().to_string();
        let path = format!("/networkSecurityGroups/{id}/securityRules");
        (id, bench.cloud.all(CORE, &path, &[]).unwrap())
    };
    let (_, entrance) = rules("_space");
    let ports = entrance.iter().filter(|rule| rule["protocol"] == "6");
    let ports = ports.map(|rule| {
        // Of a real one it is only known that it is a single address.
        let source = rule["source"].as_str().unwrap();
        let own = accounts::are_real() || source.starts_with("203.0.113.1/");
        assert!(own && source.ends_with("/32"), "{source}");
        rule["tcpOptions"]["destinationPortRange"]["min"]
            .as_u64()
            .unwrap()
    });
    assert_eq!(ports.collect::<BTreeSet<_>>(), [1000, 1022].into());
    assert!(entrance.iter().all(|rule| rule["direction"] == "INGRESS"));
    let (own, front) = rules("front");
    assert_eq!(front.len(), 2);
    assert!(
        front
            .iter()
            .all(|rule| rule["source"] == own.as_str() || rule["destination"] == own.as_str())
    );

    oracle.start(&names, true).unwrap();
    assert_eq!(bench.power("web"), Power::On);
    assert!(bench.folder.join(format!("{}.address", names[0])).exists());

    // A point, and back to it twice.
    oracle.add_point(&names, "one").unwrap();
    bench.has("/bootVolumeBackups", 2);
    bench.has("/volumeBackups", 1);
    for _ in 0..2 {
        oracle.restore_point(&names, "one").unwrap();
        assert_eq!(bench.power("web"), Power::Off);
        let wanted = ["web", "web_disk1", "store"].map(|name| (bench.name(name), true));
        settles(|| disks(&bench), wanted.into());
        // It has not been on with its new disks, and the point has all of them.
        oracle.remove_point(names[0], "one").unwrap();
        oracle.add_point(&names[..1], "one").unwrap();
        bench.has("/volumeBackups", 1);
        oracle.start(&names, true).unwrap();
        assert_eq!(bench.joined(names[0]), [bench.name("web_disk1")]);
    }
    // There is no place for another one like that.
    let error = oracle.add_point(&names, "two").unwrap_err();
    assert_eq!(
        (error.code, &error.facts["what"]),
        (Code::FreeLimit, &json!("copies"))
    );
    oracle.remove_point(names[0], "one").unwrap();
    // Each disk is only copied once at a time, and what has just been deleted is counted for a while.
    oracle.remove_point(names[1], "one").unwrap();
    for point in ["two", "three"] {
        oracle.add_point(&names[..1], point).unwrap();
    }
    oracle.remove_point(names[0], "two").unwrap();
    oracle.add_point(&names, "four").unwrap();
    bench.has("/bootVolumeBackups", 3);
    // One alone, and without other disks that leave their room.
    oracle.restore_point(&names[1..], "four").unwrap();
    for name in &names {
        oracle.remove_point(name, "four").unwrap();
    }
    bench.has("/bootVolumeBackups", 1);

    oracle.save(&names).unwrap();
    assert_eq!(bench.power("store"), Power::Off);
    assert!(
        oracle
            .names(&bench.prefix)
            .unwrap()
            .contains(&bench.name("_space"))
    );
    bench.remove(&bench.prefix);
    bench.is_empty();
    assert!(oracle.names(&bench.prefix).unwrap().is_empty());
    // Again, there is nothing to do.
    oracle.remove_rest(&bench.prefix).unwrap();
    bench.check_free();
}

/// Whatever is asked, and however many ask at once, nothing goes beyond what is free.
#[test]
#[ignore = "needs what behaves like the cloud"]
fn only_what_is_free_is_made() {
    let bench = Bench::new("oracle-free");
    let oracle = &bench.oracle;
    let what = |result: platform::error::Result<()>| {
        let error = result.unwrap_err();
        assert_eq!(error.code, Code::FreeLimit, "{error}");
        error.facts["what"].as_str().unwrap().to_string()
    };
    oracle
        .create_network(&bench.name("front"), "10.30.0.0/24")
        .unwrap();
    let make = |name: &str, last: u8, size, extra: &[u64]| {
        bench.make(name, "front", &format!("10.30.0.{last}/24"), size, extra)
    };
    assert_eq!(what(make("large", 9, (3, 1024), &[])), "processors");
    assert_eq!(what(make("large", 9, (1, 12 * 1024 + 1), &[])), "memory");
    assert_eq!(what(make("large", 9, (1, 1024), &[151])), "disk");
    assert_eq!(bench.all("/instances"), Vec::<Value>::new());

    // Three at the same time, and only two of them fit.
    let made: Vec<_> = thread::scope(|scope| {
        let make = &make;
        let tries = [10, 11, 12]
            .map(|last| scope.spawn(move || make(&format!("machine{last}"), last, (1, 1024), &[])));
        tries.map(|one| one.join().unwrap()).into()
    });
    assert_eq!(made.iter().filter(|made| made.is_ok()).count(), 2);
    assert_eq!(
        what(made.into_iter().find(|made| made.is_err()).unwrap()),
        "processors"
    );
    let found = oracle.list(&bench.prefix).unwrap().machines;
    let names: Vec<_> = found.iter().map(|machine| machine.name.as_str()).collect();
    oracle.start(&names, true).unwrap();

    // Off, Oracle goes on counting them, and they can always be turned on again.
    oracle.save(&names).unwrap();
    assert_eq!(what(make("other", 20, (1, 1024), &[])), "processors");
    oracle.start(&names[..1], true).unwrap();
    oracle.remove_machine(names[1], &bench.folder).unwrap();
    // The cloud goes on counting for a while what has been deleted, and it is known.
    while oracle.names(names[1]).unwrap() != Vec::<String>::new() {
        thread::sleep(Duration::from_millis(200));
    }
    make("other", 20, (1, 1024), &[]).unwrap();
    let names = [names[0], &bench.name("other")];
    oracle.start(&names, true).unwrap();
    bench.remove(&bench.prefix);

    // What someone else has in the account counts too.
    if accounts::is_only_simulated("something that is not of the labs") {
        return bench.is_empty();
    }
    let others = json!({ "processors": 1, "memory": 6, "disk": 60, "copies": 4 });
    let account = &bench.account.settings["account"];
    bench.tell("others", &json!({ "account": account, "used": others }));
    thread::sleep(Duration::from_secs(4));
    oracle
        .create_network(&bench.name("front"), "10.30.0.0/24")
        .unwrap();
    assert_eq!(what(make("web", 9, (2, 1024), &[])), "processors");
    assert_eq!(what(make("web", 9, (1, 7 * 1024), &[])), "memory");
    assert_eq!(what(make("web", 9, (1, 1024), &[1, 1])), "disk");
    make("web", 9, (1, 1024), &[1]).unwrap();
    assert_eq!(
        what(oracle.add_point(&[&bench.name("web")], "one")),
        "copies"
    );
    bench.remove(&bench.prefix);
    assert_eq!(bench.everything(), BTreeMap::new());
    bench.check_free();
}

#[test]
#[ignore = "needs what behaves like the cloud"]
fn whatever_is_halfway_is_deleted_too() {
    let bench = Bench::new("oracle-halfway");
    let oracle = &bench.oracle;
    let domains = |domains: Value| {
        bench.tell("full", &json!({ "place": bench.place, "domains": domains }));
    };
    oracle
        .create_network(&bench.name("front"), "192.168.7.0/24")
        .unwrap();
    oracle.remove_rest(&bench.prefix).unwrap();
    bench.is_empty();

    // One part of the region has no room, and the other one says it when it has already begun.
    oracle
        .create_network(&bench.name("front"), "192.168.7.0/24")
        .unwrap();
    if !accounts::is_only_simulated("a region without room") {
        domains(json!({ "1": "refuses", "2": "ends" }));
        let error = bench
            .make("server", "front", "192.168.7.10/24", (1, 1024), &[1])
            .unwrap_err();
        assert_eq!(error.code, Code::CloudBusy);
        domains(json!({ "1": "ends" }));
    }
    bench
        .make("server", "front", "192.168.7.10/24", (1, 1024), &[1])
        .unwrap();
    let name = bench.name("server");

    // Until it is written down how to reach it, it is not on, and it is turned on again.
    let written = bench.folder.join(format!("{name}.partial"));
    fs::create_dir(&written).unwrap();
    oracle.start(&[&name], true).unwrap_err();
    assert_eq!(bench.power("server"), Power::Moving);
    fs::remove_dir(&written).unwrap();
    oracle.start(&[&name], true).unwrap();
    assert_eq!(bench.power("server"), Power::On);

    // Another lab of the same account is not touched.
    let other = &bench.other;
    oracle
        .create_network(&format!("{other}front"), "192.168.7.0/24")
        .unwrap();
    oracle.cut_power(&name).unwrap();
    bench.remove(&bench.prefix);
    bench.has("/vcns", 1);
    oracle.remove_rest(other).unwrap();
    bench.is_empty();
    bench.check_free();

    let target = bench.folder.join("other");
    let error = oracle.pull("Windows-Server-2025-Standard-aarch64", &target, &mut |_| {
        Ok(())
    });
    assert_eq!(error.unwrap_err().code, Code::InvalidImage);
    let missing = oracle.start(&[&bench.name("none")], true);
    assert_eq!(missing.unwrap_err().code, Code::MissingMachine);
}

/// What is copied and pasted in each step is enough, and without any of them it says which one.
#[test]
#[ignore = "needs what behaves like the cloud"]
fn connecting_says_what_is_missing() {
    if accounts::is_only_simulated("a user without some of what the learner prepares") {
        return;
    }
    let endpoint = env::var("ORACLE").expect("the address of what behaves like the cloud");
    let shown = texts().unwrap();
    let account = format!("connecting-{}", platform::paths::key(&[&shown.to_string()]));
    let place = format!("{account}-place");
    let asked = json!({ "account": account, "user": "user", "public": shown["key"] });
    let answer = tell(&endpoint, "preview", &asked);
    let connect = || try_settings_in(&json!({ "answer": answer }), Some(&endpoint));
    let refuse = |code: Code| {
        let error = connect().unwrap_err();
        assert_eq!(error.code, code, "{}", error.detail);
    };
    refuse(Code::NoCloudAccess);

    let mark = answer.as_str().unwrap().lines().nth(2).unwrap();
    let mark = mark.strip_prefix("fingerprint=").unwrap();
    let mut key = json!({
        "who": format!("{account}/user/{mark}"), "public": shown["key"], "place": place, "policy": [],
    });
    tell(&endpoint, "keys", &key);
    refuse(Code::NoCloudPermission);
    key["policy"] = json!(common::copied("policy"));
    tell(&endpoint, "keys", &key);
    refuse(Code::NoCloudPlace);
    key["name"] = shown["place"].clone();
    tell(&endpoint, "keys", &key);
    refuse(Code::NoQuota);
    let quotas = json!({ "place": place, "statements": common::copied("quotas") });
    tell(&endpoint, "quotas", &quotas);

    let (settings, _) = connect().unwrap();
    assert_eq!(settings["account"], json!(account));
    assert_eq!(settings["place"], json!(place));
    // The main one, although the web was showing another.
    assert_eq!(settings["region"], "eu-madrid-1");
    assert_ne!(texts().unwrap()["key"], shown["key"]);
}

/// If Oracle would not refuse what is paid for, or would refuse everything, nothing is made nor turned on.
/// What there is can still be deleted.
#[test]
#[ignore = "needs what behaves like the cloud"]
fn without_quotas_nothing_is_made() {
    if accounts::is_only_simulated("other quotas, with which something could be paid") {
        return;
    }
    let bench = Bench::new("oracle-quotas");
    let oracle = &bench.oracle;
    let quotas = common::copied("quotas");
    let say = |statements: &[String]| {
        let asked = json!({ "place": bench.place, "statements": statements });
        bench.tell("quotas", &asked);
    };
    let without = |name: &str| -> Vec<_> {
        let kept = quotas.iter().filter(|quota| !quota.contains(name));
        kept.cloned().collect()
    };
    oracle
        .create_network(&bench.name("front"), "10.30.0.0/24")
        .unwrap();
    let make = || bench.make("web", "front", "10.30.0.9/24", (1, 1024), &[]);
    let refuse = |statements: &[String]| {
        say(statements);
        let error = make().unwrap_err();
        assert_eq!(error.code, Code::NoQuota, "{statements:#?}");
    };
    refuse(&[]);
    // Those that are copied are the only ones that say an amount.
    let amounts: Vec<_> = quotas
        .iter()
        .filter(|quota| quota.starts_with("set "))
        .collect();
    assert_eq!(amounts.len(), 6);
    for quota in amounts {
        let words: Vec<_> = quota.split(' ').collect();
        // Each machine needs all of them, and without this one what is said for the whole family stays.
        refuse(&without(&format!(" {} ", words[3])));
        let more = format!("to {}", words[5].parse::<u64>().unwrap() + 1);
        let more = quota.replace(&format!("to {}", words[5]), &more);
        refuse(&[quotas.clone(), vec![more]].concat());
    }
    assert_eq!(bench.all("/instances"), Vec::<Value>::new());

    // A smaller one is of the learner, and Oracle says it.
    let less = quotas
        .iter()
        .map(|quota| quota.replace("total-storage-gb to 200", "total-storage-gb to 49"));
    say(&less.collect::<Vec<_>>());
    assert_eq!(make().unwrap_err().code, Code::CloudLimit);
    say(&quotas);
    make().unwrap();
    let name = bench.name("web");
    oracle.start(&[&name], true).unwrap();
    oracle.save(&[&name]).unwrap();
    say(&[]);
    let error = oracle.start(&[&name], true).unwrap_err();
    assert_eq!(error.code, Code::NoQuota);
    let error = oracle.add_point(&[&name], "one").unwrap_err();
    assert_eq!(error.code, Code::NoQuota);
    bench.remove(&bench.prefix);
    assert_eq!(bench.everything(), BTreeMap::new());
}

/// Without a connection in the middle of making a lab, what there already was is deleted when there is
/// one, without asking again.
#[test]
#[ignore = "needs what behaves like the cloud"]
fn cut_at_any_moment_nothing_is_left() {
    let mut bench = Bench::new("oracle-cut");
    let is_cut = Arc::new(AtomicBool::new(false));
    accounts::way(&mut bench.account, is_cut.clone());
    let settings = bench.account.settings.clone();
    let saved = bench.connections.save(NAME, settings, &bench.account.key);
    saved.unwrap();

    let folder = common::workspace("oracle-cut-lab");
    let catalog = common::Catalog::serve(&folder);
    let folder = folder.join("app");
    let connections = bench.connections.clone();
    let oracle = Oracle::new(&Paths::create(&folder).unwrap(), connections.clone());
    let environments = Environments::new(vec![Arc::new(oracle)]);
    let app = App::open_with(&folder, environments, connections, Box::new(Own)).unwrap();
    app.link(&catalog.address).unwrap();
    common::wait(&app);
    let key = catalog.key("single-server");
    common::bring(&app, &key);
    app.watch_remote();
    for seconds in [1, 4, 12] {
        app.open_exercise(&key, "create-user", "es", None, true)
            .unwrap();
        // The cloud is asked for what there is in it before there is a lab.
        while app.labs().unwrap()["labs"] == json!([]) {
            assert!(app.is_busy());
            thread::sleep(Duration::from_millis(100));
        }
        thread::sleep(Duration::from_secs(seconds));
        println!("{seconds} s: {:?}", bench.everything());
        is_cut.store(true, Ordering::Relaxed);
        common::wait(&app);
        assert_eq!(app.labs().unwrap()["labs"][0]["complete"], false);
        is_cut.store(false, Ordering::Relaxed);
        let start = Instant::now();
        // The real one takes several minutes to delete a machine that is still being made.
        let limit = Duration::from_secs(90) + accounts::patience() * 5;
        while app.labs().unwrap()["labs"] != json!([]) {
            assert!(start.elapsed() < limit);
            thread::sleep(Duration::from_millis(500));
        }
        bench.is_empty();
    }
    bench.check_free();
}
