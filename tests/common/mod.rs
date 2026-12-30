//! What the tests of the whole application share. Each one uses a part.
#![allow(dead_code)]

pub mod accounts;
pub mod machines;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::backup;
use platform::connections::Connections;
use platform::embedded::BRAND;
use platform::error::Result;
use platform::labs::environments::Environments;
use platform::paths::{Paths, key, patiently};
use platform::system::keys::{KeyStore, Secret};
use platform::system::{Desktop, Own};
use standard::catalog::INDEX;
use web_server::{Body, Response};

/// Lets nobody read a file until it is dropped, as a program that does not share what it has open.
#[cfg(windows)]
pub fn take(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = fs::File::options();
    options.read(true).share_mode(0).open(path).unwrap()
}

/// There no program can do that, but the rights of a file can be lost. The administrator reads it anyway, so then
/// there is a folder in its place, which nobody can read as a file.
#[cfg(unix)]
pub fn take(path: &Path) -> Taken {
    allow(path, 0o000);
    if fs::read(path).is_ok() {
        fs::rename(path, path.with_extension("taken")).unwrap();
        fs::create_dir(path).unwrap();
    }
    Taken(path.into())
}

#[cfg(unix)]
pub struct Taken(PathBuf);

#[cfg(unix)]
impl Drop for Taken {
    fn drop(&mut self) {
        let away = self.0.with_extension("taken");
        if away.exists() {
            fs::remove_dir(&self.0).unwrap();
            fs::rename(away, &self.0).unwrap();
        }
        allow(&self.0, 0o600);
    }
}

#[cfg(unix)]
fn allow(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Copy of the test catalog, served on this computer.
pub struct Catalog {
    pub folder: PathBuf,
    pub address: String,
    pub online: Arc<AtomicBool>,
    /// Whether it stops in the middle of each file.
    pub silent: Arc<AtomicBool>,
}

impl Catalog {
    pub fn serve(test: &Path) -> Self {
        let original = env::var_os("TEST_CATALOG").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../mocks"),
            PathBuf::from,
        );
        assert!(
            original.join(INDEX).is_file(),
            "the tests need https://github.com/0GMou/mocks next to this repository, or its path in \
             TEST_CATALOG"
        );
        let folder = test.join("catalog");
        copy(
            &original.join("certifications"),
            &folder.join("certifications"),
        );
        fs::copy(original.join("catalog.toml"), folder.join("catalog.toml")).unwrap();
        fs::copy(original.join(INDEX), folder.join(INDEX)).unwrap();

        let listener = web_server::bind(0).unwrap();
        let address = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let online = Arc::new(AtomicBool::new(true));
        let silent = Arc::new(AtomicBool::new(false));
        let (root, is_online, is_silent) = (folder.clone(), online.clone(), silent.clone());
        thread::spawn(move || {
            web_server::serve(listener, move |request| {
                let failure = |status| Response {
                    status,
                    ..Response::new("text/plain", "")
                };
                if !is_online.load(Ordering::Relaxed) {
                    return failure(503);
                }
                // It can have just been written, and be open in another program of the system.
                let place = root.join(request.path.join("/"));
                match patiently(|| fs::read(&place)) {
                    Ok(content) if is_silent.load(Ordering::Relaxed) => {
                        let is_silent = is_silent.clone();
                        let begin = move |stream: &mut dyn Write| {
                            let (sent, rest) = content.split_at(content.len() / 2);
                            stream.write_all(sent)?;
                            while is_silent.load(Ordering::Relaxed) {
                                thread::sleep(Duration::from_millis(50));
                            }
                            stream.write_all(rest)
                        };
                        Response {
                            body: Body::Stream(Box::new(begin)),
                            ..Response::new("application/octet-stream", "")
                        }
                    }
                    Ok(content) => Response::new("application/octet-stream", content),
                    Err(_) => failure(404),
                }
            })
        });
        Catalog {
            folder,
            address,
            online,
            silent,
        }
    }

    pub fn key(&self, id: &str) -> String {
        key(&[&self.address, id])
    }

    /// Changes a text of a file and publishes the catalog again.
    pub fn publish(&self, file: &str, from: &str, to: &str) {
        self.publish_all(&[(file, from, to)]);
    }

    /// The same with several, which are only read once: reading all the certifications takes a while.
    pub fn publish_all(&self, changes: &[(&str, &str, &str)]) {
        for (file, from, to) in changes {
            self.change(file, from, to);
        }
        let report = standard::catalog::read(&self.folder);
        fs::write(
            self.folder.join(INDEX),
            report
                .index
                .unwrap_or_else(|| panic!("{:?}", report.diagnostics)),
        )
        .unwrap();
    }

    /// Publishes a certification as a later version, whatever the one it has.
    pub fn publish_later(&self, certification: &str) {
        let file = format!("certifications/{certification}/certification.toml");
        let content = fs::read_to_string(self.folder.join(&file)).unwrap();
        let mut lines = content.lines();
        let version = lines.find(|line| line.starts_with("version = "));
        self.publish(&file, version.unwrap(), "version = \"99.0.0\"");
    }

    /// How many certifications it has.
    pub fn amount(&self) -> usize {
        let index = fs::read(self.folder.join(INDEX)).unwrap();
        let index: serde_json::Value = serde_json::from_slice(&index).unwrap();
        index["certifications"].as_array().unwrap().len()
    }

    pub fn change(&self, file: &str, from: &str, to: &str) {
        let path = self.folder.join(file);
        // One that does not exist yet begins empty.
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let content = fs::read_to_string(&path).unwrap_or_default();
        assert!(content.contains(from), "{file}: {from}");
        fs::write(path, content.replacen(from, to, 1)).unwrap();
    }
}

/// How the name of everything that a lab makes begins.
pub fn prefix(lab: &str) -> String {
    format!("{}-{lab}-", identifier())
}

/// What the brand says that everything of the application is called.
pub fn identifier() -> &'static str {
    BRAND["identifier"].as_str().unwrap()
}

pub fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        match entry.path().is_dir() {
            true => copy(&entry.path(), &target),
            false => drop(fs::copy(entry.path(), target).unwrap()),
        }
    }
}

/// An empty folder for one test. Each program has its own, because several of them run at the same time.
pub fn workspace(name: &str) -> PathBuf {
    let program = Path::new(env!("CARGO_TARGET_TMPDIR")).join(env!("CARGO_CRATE_NAME"));
    let folder = program.join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// Checks that the last copy has everything that there is now.
pub fn assert_copied(app: &App) {
    let last = backup::list(&app.paths).unwrap()[0];
    let last = backup::read(&app.paths, last).unwrap();
    assert_eq!(
        last["tables"],
        backup::export(&app.store).unwrap()["tables"]
    );
}

/// Opens the application without the catalogs of the brand, which are on the internet.
pub fn open(folder: &Path) -> Arc<App> {
    open_with(folder, Environments::default())
}

pub fn open_with(folder: &Path, environments: Environments) -> Arc<App> {
    open_on(folder, environments, Box::new(Own))
}

pub fn open_on(folder: &Path, environments: Environments, desktop: Box<dyn Desktop>) -> Arc<App> {
    let app = App::open_with(folder, environments, connections(folder), desktop).unwrap();
    app.store
        .lock()
        .execute("DELETE FROM catalogs WHERE address LIKE 'https:%'", [])
        .unwrap();
    app
}

/// Without a server or an account.
pub fn connections(folder: &Path) -> Arc<Connections> {
    let paths = Paths::create(folder).unwrap();
    Arc::new(Connections::new(&paths, Box::new(Pocket::default())))
}

/// With the keys in the store of the system, where another run of the program also finds them.
pub fn shared_connections(folder: &Path) -> Arc<Connections> {
    let paths = Paths::create(folder).unwrap();
    Arc::new(Connections::new(
        &paths,
        Box::new(platform::system::keys::Own),
    ))
}

pub fn start(name: &str) -> (Arc<App>, Catalog, PathBuf) {
    let folder = workspace(name);
    let catalog = Catalog::serve(&folder);
    let app = open(&folder.join("app"));
    app.link(&catalog.address).unwrap();
    (app, catalog, folder)
}

/// After this, something has stopped. Some tests copy all the data in each change of the machines, which takes
/// long in a computer that is slow or busy.
pub const PATIENCE: Duration = Duration::from_secs(180);

pub fn wait(app: &App) {
    let start = Instant::now();
    while app.is_busy() {
        if start.elapsed() > PATIENCE + accounts::patience() * 5 {
            let mut tasks = platform::activity::list(&app.store).unwrap();
            tasks.retain(|task| task["state"] == "running");
            panic!("it does not finish: {tasks:#?}");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Installs a certification, or says why it could not be.
pub fn bring(app: &Arc<App>, key: &str) {
    app.install(key).unwrap();
    wait(app);
    let last = platform::activity::list(&app.store).unwrap().remove(0);
    assert_eq!(last["state"], "done", "{last:#}");
}

/// The cookie that a browser gets from the address that opens the application.
pub fn cookie(address: &str) -> String {
    let address = address.trim().strip_prefix("http://").unwrap();
    let (host, entry) = address.split_once('/').unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    write!(
        stream,
        "GET /{entry} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let mut headers = answer.lines();
    let cookie = headers.find_map(|line| line.strip_prefix("Set-Cookie: "));
    cookie.unwrap().split(';').next().unwrap().to_string()
}

/// Keys that only last as long as the test.
#[derive(Default)]
pub struct Pocket(Mutex<BTreeMap<String, Secret>>);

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

/// The way to the cloud, which can be cut, also for whoever was already talking.
pub fn line(target: &str, is_cut: Arc<AtomicBool>) -> String {
    let target = target.trim_start_matches("http://").to_string();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for near in listener.incoming().flatten() {
            if !is_cut.load(Ordering::Relaxed) {
                let far = TcpStream::connect(&target).unwrap();
                join(near, far, is_cut.clone());
            }
        }
    });
    address
}

/// Takes to each one what the other says, until it is cut.
fn join(near: TcpStream, far: TcpStream, is_cut: Arc<AtomicBool>) {
    let carry = |mut from: TcpStream, mut to: TcpStream, is_cut: Arc<AtomicBool>| {
        thread::spawn(move || {
            let mut piece = [0; 16 * 1024];
            while let Ok(size @ 1..) = from.read(&mut piece) {
                if is_cut.load(Ordering::Relaxed) {
                    let _ = from.shutdown(Shutdown::Both);
                    break;
                }
                if to.write_all(&piece[..size]).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(Shutdown::Write);
        });
    };
    let (way, back) = (near.try_clone().unwrap(), far.try_clone().unwrap());
    carry(way, back, is_cut.clone());
    carry(far, near, is_cut);
}

/// The lines that the learner copies to Oracle Cloud in one of the steps.
pub fn copied(step: &str) -> Vec<String> {
    let texts = platform::labs::oci::texts().unwrap();
    let lines = texts[step].as_str().unwrap().lines();
    lines.map(str::to_string).collect()
}
