//! With which accounts the tests of the clouds run. Without saying anything, they ask what behaves like
//! each cloud, whose address is in a variable. With `REAL_ACCOUNTS`, the folder of the data of an
//! application that is connected to them, they ask the real clouds: only one test at a time makes things
//! there, and each one deletes them. What a real cloud cannot be asked for is not tried in it.

use std::collections::HashSet;
use std::fmt::Debug;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use std::{env, thread};

use platform::aws::{Aws, Key};
use platform::connections::Connections;
use platform::labs::aws;
use platform::oci::Oci;
use platform::paths::{Paths, random_bytes};
use platform::system::keys::{Own, Secret};
use serde_json::{Value, json};
use signatures::oracle::Signer;

const FOLDER: &str = "REAL_ACCOUNTS";
/// What a test makes in an account as if it was the learner has this, so that it is possible to know
/// that it is of the tests.
pub const MARK: &str = "platform-tests";

/// How to enter an account: what an application knows of it, and its key.
pub struct Account {
    pub settings: Value,
    pub key: Secret,
}

/// The folder of the application whose accounts are used.
pub fn folder() -> Option<PathBuf> {
    env::var_os(FOLDER).map(PathBuf::from)
}

pub fn are_real() -> bool {
    folder().is_some()
}

/// Whether a test that cannot be asked to the real cloud ends here. It says why.
pub fn is_only_simulated(why: &str) -> bool {
    if are_real() {
        println!("not in a real account: {why}");
    }
    are_real()
}

/// Whether a test that only the real cloud can answer ends here. It says why.
pub fn is_only_real(why: &str) -> bool {
    if !are_real() {
        println!("only in a real account: {why}");
    }
    !are_real()
}

/// The real account that has a connection. Its key is only read.
pub fn real(name: &str) -> Option<Account> {
    let known = Connections::new(&Paths::create(&folder()?).unwrap(), Box::new(Own));
    proxy();
    let settings = known.settings(name);
    let settings = settings.unwrap_or_else(|| panic!("{name} is not connected there"));
    assert!(settings["endpoint"].is_null(), "{name} is not the real one");
    let key = known.key(name).unwrap();
    Some(Account { settings, key })
}

/// The regions of Amazon where the tests make things in the real account: that of its connection, or
/// those that `REAL_REGIONS` says, with a comma between them. Each one has its own limits.
pub fn regions(account: &Account) -> Vec<String> {
    let given = env::var("REAL_REGIONS").unwrap_or_else(|_| account.text("region").into());
    given.split(',').map(str::to_string).collect()
}

/// The account of Amazon, in a region. The real one is used in the first of its own.
pub fn amazon(region: &str) -> Account {
    if let Some(account) = real(aws::NAME) {
        return account.in_region(&regions(&account)[0]);
    }
    let endpoint = env::var("MOTO").expect("MOTO has the address of the server of the tests");
    let settings = json!({
        "id": "AKIDEXAMPLE", "region": region, "endpoint": endpoint, "account": "123456789012",
    });
    let key = Secret::new("secret");
    Account { settings, key }
}

impl Account {
    fn text(&self, name: &str) -> &str {
        self.settings[name].as_str().unwrap_or_default()
    }

    /// The same account in another region.
    pub fn in_region(&self, region: &str) -> Self {
        let (mut settings, key) = (self.settings.clone(), self.key.clone());
        settings["region"] = json!(region);
        Account { settings, key }
    }

    fn endpoint(&self) -> Option<&str> {
        self.settings["endpoint"].as_str()
    }

    pub fn aws(&self) -> Aws {
        let key = Key {
            id: self.text("id").into(),
            secret: self.key.clone(),
            session: None,
        };
        Aws::new(key, self.text("region"), self.endpoint())
    }

    pub fn oci(&self) -> Oci {
        let who = ["account", "user", "fingerprint"].map(|name| self.text(name));
        let signer = Signer::new(who.join("/"), self.key.reveal()).unwrap();
        Oci::new(signer, self.text("region"), self.endpoint())
    }
}

/// Deletes the keys that a test gave to the application of a folder, where another run of the program
/// found them.
pub fn forget(test: &Path) {
    let is_known = test.join("data").join("connections.json").exists();
    if folder().is_none_or(|own| own == test) || !is_known {
        return;
    }
    let known = Connections::new(&Paths::create(test).unwrap(), Box::new(Own));
    for name in known.names().unwrap() {
        known.remove(&name).unwrap();
    }
}

/// While it is kept, no other test makes anything in the real accounts: what one of them counts would be
/// of another one.
pub type Turn = Option<MutexGuard<'static, ()>>;

pub fn turn() -> Turn {
    static TURN: Mutex<()> = Mutex::new(());
    are_real().then(|| TURN.lock().unwrap_or_else(|broken| broken.into_inner()))
}

/// The identifier of a lab that a test makes without the application. A real cloud remembers for a while
/// what was asked for with each name.
pub fn lab(simulated: &str) -> String {
    match are_real() {
        true => codes::hexadecimal(&random_bytes::<4>()),
        false => simulated.into(),
    }
}

/// How long a real cloud can take to say what has already happened.
pub fn patience() -> Duration {
    Duration::from_secs(if are_real() { 120 } else { 0 })
}

/// Looks at something until it is as it should be.
#[track_caller]
pub fn settles<T: Debug + PartialEq>(look: impl Fn() -> T, wanted: T) {
    let start = Instant::now();
    loop {
        let now = look();
        if now == wanted {
            return;
        }
        assert!(
            start.elapsed() < patience(),
            "{now:?} instead of {wanted:?}"
        );
        thread::sleep(Duration::from_secs(2));
    }
}

/// The way to an account, which can be cut. That of a real one is a proxy that only this program uses.
pub fn way(account: &mut Account, is_cut: Arc<AtomicBool>) {
    if let Some(endpoint) = account.endpoint() {
        account.settings["endpoint"] = json!(super::line(endpoint, is_cut));
        return;
    }
    let proxy = proxy().expect("HTTPS_PROXY has a free address of this computer");
    *proxy.lock().unwrap() = is_cut;
}

/// The proxy that `HTTPS_PROXY` says, which is served here, and what says whether it is cut now.
fn proxy() -> Option<&'static Mutex<Arc<AtomicBool>>> {
    static PROXY: OnceLock<Arc<Mutex<Arc<AtomicBool>>>> = OnceLock::new();
    let place = env::var("HTTPS_PROXY").ok()?;
    let proxy = PROXY.get_or_init(|| {
        let listener = TcpListener::bind(place.trim_start_matches("http://")).unwrap();
        let proxy = Arc::<Mutex<Arc<AtomicBool>>>::default();
        let current = proxy.clone();
        thread::spawn(move || {
            for near in listener.incoming().flatten() {
                let is_cut = current.lock().unwrap().clone();
                if !is_cut.load(Ordering::Relaxed) {
                    thread::spawn(move || carry(near, is_cut));
                }
            }
        });
        proxy
    });
    Some(proxy)
}

/// Joins a program with the server for which it asks.
fn carry(mut near: TcpStream, is_cut: Arc<AtomicBool>) {
    let mut asked = Vec::new();
    let mut letter = [0];
    while !asked.ends_with(b"\r\n\r\n") {
        match near.read(&mut letter) {
            Ok(1) => asked.push(letter[0]),
            _ => return,
        }
    }
    let asked = String::from_utf8_lossy(&asked).into_owned();
    let target = asked.split(' ').nth(1).unwrap_or_default();
    if let Ok(far) = TcpStream::connect(target) {
        near.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
        super::join(near, far, is_cut);
    }
}

/// The labs that the applications of this computer have. They are not of the tests.
pub fn labs_of_others() -> HashSet<String> {
    let folders = [folder(), platform::paths::default_root()];
    let labs = folders.iter().flatten().map(|folder| folder.join("labs"));
    let labs = labs.filter_map(|labs| Path::read_dir(&labs).ok());
    let labs = labs.flat_map(|labs| labs.flatten());
    labs.map(|lab| lab.file_name().to_string_lossy().into_owned())
        .collect()
}
