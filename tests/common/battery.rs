//! The labs with real machines. They are the same tests wherever the machines are, because an exercise
//! has to give the same result in all the places. `computer` knows how to look at each one.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::connections::Connections;
use platform::error::Code;
use platform::exam;
use platform::labs::console::{self, Console};
use platform::labs::environments::Environments;
use platform::labs::images;
use platform::labs::lab::Lab;
use platform::paths::{Paths, key};
use platform::system::keys;
use serde_json::{Value, json};
use standard::catalog::INDEX;

use crate::common::accounts::{self, settles};
use crate::{common, computer};

/// One of the tests measures the memory of the computer, so it does not run with the others.
static MEMORY: RwLock<()> = RwLock::new(());

pub fn with_others() -> impl Drop {
    MEMORY.read().unwrap_or_else(|broken| broken.into_inner())
}

fn alone() -> impl Drop {
    MEMORY.write().unwrap_or_else(|broken| broken.into_inner())
}

pub struct Bench {
    folder: PathBuf,
    pub app: Arc<App>,
    /// Where its catalog is.
    address: String,
    pub certification: String,
    start: Instant,
}

/// Where the images stay from one run to the next. Each test works in a folder next to it.
fn folder() -> PathBuf {
    let own = || {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(computer::ENVIRONMENT)
    };
    env::var_os("TEST_FOLDER").map_or_else(own, PathBuf::from)
}

/// A Windows Server does not have the switch that gives it to the machines.
fn can_have_internet() -> bool {
    env::var_os("WITHOUT_INTERNET").is_none()
}

pub fn mocks() -> PathBuf {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
    repository.parent().unwrap().join("mocks")
}

/// The catalog of the tests with some texts changed, in the folder of a test, and with what the disk of
/// the learner needs.
fn changed_catalog(folder: &Path, changes: &[(&str, &str, &str)]) -> PathBuf {
    let catalog = folder.join("catalog");
    let _ = fs::remove_dir_all(&catalog);
    common::copy(
        &mocks().join("certifications"),
        &catalog.join("certifications"),
    );
    fs::copy(mocks().join("catalog.toml"), catalog.join("catalog.toml")).unwrap();
    let own: &[&[_]] = match own_disk() {
        Some(disk) if is_installer(&disk) => &[&LARGE, &INSTALLED],
        Some(_) => &[&LARGE],
        None => &[],
    };
    for (file, from, to) in own.iter().copied().flatten().chain(changes) {
        let file = catalog.join("certifications").join(file);
        // Without anything to change, it goes at the end.
        let content = match from.is_empty() {
            true => fs::read_to_string(&file).unwrap_or_default() + to,
            false => fs::read_to_string(&file).unwrap().replace(from, to),
        };
        assert!(content.contains(to), "{from}");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    let index = standard::catalog::read(&catalog).index;
    fs::write(catalog.join(INDEX), index.expect("a valid catalog")).unwrap();
    catalog
}

/// A disk of the learner, or the installer of a system of the Red Hat family, to do the same tests with
/// another system.
fn own_disk() -> Option<PathBuf> {
    env::var_os("TEST_DISK").map(PathBuf::from)
}

fn is_installer(disk: &Path) -> bool {
    disk.extension().is_some_and(|kind| kind == "iso")
}

/// Its machines have what the large systems need to start.
const LARGE: [(&str, &str, &str); 5] = [
    ("lighthouse/labs/tower.toml", LITTLE, MUCH),
    ("single-server/labs/server.toml", LITTLE, MUCH),
    ("small-network/labs/cable.toml", LITTLE, MUCH),
    ("small-network/labs/network.toml", LITTLE, MUCH),
    (
        "small-network/labs/network.toml",
        "minimum = 512, ideal = 2048",
        MUCH,
    ),
];
/// How the system of that installer is installed.
const INSTALLED: [(&str, &str, &str); 7] = [
    ("single-server/images/debian.toml", "", SOURCE),
    ("single-server/files/system.ks", "", ANSWERS),
    ("small-network/images/debian.toml", "", SOURCE),
    ("small-network/files/system.ks", "", ANSWERS),
    ("single-server/labs/server.toml", "disk-gib = 8", ROOM),
    ("small-network/labs/cable.toml", "disk-gib = 4", ROOM),
    ("small-network/labs/network.toml", "disk-gib = 4", ROOM),
];
/// The disk that an installer needs if its file does not say another.
const ROOM: &str = "disk-gib = 20";
const SOURCE: &str = r#"
[[sources]]
kind = "learner"
id = "installer"
providers = ["hyper-v", "kvm"]
url = "https://example.com/"
format = "iso"
instructions = "Download it."
installation = { kickstart = "files/system.ks" }
"#;
const ANSWERS: &str = include_str!("system.ks");
const LITTLE: &str = "minimum = 512, ideal = 1024";
const MUCH: &str = "minimum = 2048, ideal = 2048";

impl Bench {
    pub fn open(folder: &Path) -> Self {
        Self::open_with(folder, &mocks(), "single-server")
    }

    pub fn open_with(folder: &Path, catalog: &Path, certification: &str) -> Self {
        let larger;
        let catalog = match own_disk() {
            Some(_) if *catalog == mocks() => {
                larger = changed_catalog(folder, &[]);
                &larger
            }
            _ => catalog,
        };
        let address = catalog.to_str().unwrap().to_string();
        let mut bench = Bench {
            folder: folder.to_path_buf(),
            app: computer::open(folder),
            address,
            certification: String::new(),
            start: Instant::now(),
        };
        // A run that failed can have left one, and nothing can be done meanwhile.
        if let Some(open) = exam::open(&bench.app.store).unwrap() {
            exam::forget(&bench.app.store, open.id).unwrap();
            bench.delete_labs();
        }
        let _ = bench.app.link(&bench.address);
        bench.app.refresh().unwrap();
        bench.wait();
        bench.install(certification);
        bench
    }

    /// The exercises that are opened after this are those of this certification.
    pub fn install(&mut self, certification: &str) {
        self.certification = key(&[&self.address, certification]);
        self.app.install(&self.certification).unwrap();
        self.wait();
        if let Some(disk) = own_disk() {
            let disk = disk.to_str().unwrap();
            let chosen = self.app.choose_image(&self.certification, "debian", disk);
            chosen.unwrap();
            self.wait();
        }
    }

    pub fn delete_labs(&self) {
        for lab in self.labs() {
            self.app.delete_lab(lab["id"].as_str().unwrap()).unwrap();
        }
        self.wait();
    }

    pub fn say(&self, text: &str) {
        println!("{:7.1} s  {text}", self.start.elapsed().as_secs_f64());
    }

    /// Waits until everything has ended, and shows the parts of the work.
    pub fn wait(&self) {
        let mut last = Value::Null;
        while self.app.is_busy() {
            for lab in self.labs() {
                if lab["stage"]["name"] != last && !lab["stage"].is_null() {
                    last = lab["stage"]["name"].clone();
                    self.say(&format!("  {last}"));
                }
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    pub fn labs(&self) -> Vec<Value> {
        self.app.labs().unwrap()["labs"].as_array().unwrap().clone()
    }

    pub fn exercise(&self, id: &str) -> Value {
        let view = self.app.exercise(&self.certification, id, "es").unwrap();
        if !view["problem"].is_null() {
            let done = platform::activity::list(&self.app.store).unwrap();
            println!("{}", done[0]["log"].as_str().unwrap_or_default());
        }
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view
    }

    pub fn open_exercise(&self, id: &str) -> Value {
        self.repeat(id, None)
    }

    pub fn repeat(&self, id: &str, attempt: Option<i64>) -> Value {
        self.say(&format!("open {id}"));
        self.app
            .open_exercise(&self.certification, id, "es", attempt, true)
            .unwrap();
        self.wait();
        self.exercise(id)
    }

    /// Runs something as the learner would, from its own terminal.
    pub fn learner(&self, exercise: &Value, command: &str) -> String {
        self.learner_in(exercise, 0, command)
    }

    pub fn learner_in(&self, exercise: &Value, machine: usize, command: &str) -> String {
        let output = enter(exercise, machine, command);
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let errors = String::from_utf8_lossy(&output.stderr).trim().to_string();
        self.say(&format!("$ {command}\n{text}{errors}"));
        // It is that of the program of SSH when it is the one that fails.
        if output.status.code() == Some(255) || output.status.code().is_none() {
            self.say(&format!("it has not entered: {}", output.status));
        }
        text
    }

    /// The command is the one that the page shows, in each terminal that this computer has.
    pub fn enter_from_every_terminal(&self, exercise: &Value) {
        let access = exercise["lab"]["machines"][0]["access"].as_str().unwrap();
        let command = format!("{access} hostname");
        for (terminal, mut program) in computer::in_every_terminal(&command) {
            let output = program.output().unwrap();
            let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            self.say(&format!("{terminal}: {text}"));
            assert_eq!(
                text,
                "server",
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    pub fn grade(&self, id: &str) -> Value {
        let lab = self.exercise(id)["lab"]["id"].as_str().unwrap().to_string();
        self.app.grade(&lab).unwrap();
        self.wait();
        let attempt = self.exercise(id)["attempt"].clone();
        self.say(&format!(
            "{id}: {} / {}",
            attempt["points"], attempt["maximum"]
        ));
        attempt
    }
}

/// Runs something in a machine of the lab of an exercise, with the program of SSH of the learner.
fn enter(exercise: &Value, machine: usize, command: &str) -> Output {
    let machine = &exercise["lab"]["machines"][machine];
    let access = machine["access"].as_str().unwrap();
    let settings = access.split('"').nth(1).unwrap();
    Command::new(computer::SSH)
        .args(["-F", settings, machine["id"].as_str().unwrap(), command])
        .output()
        .unwrap()
}

/// A test that fails does not leave its machines on, because the others need the memory, and says all
/// that was done. If the start of one only ended the second time, what it said the first one stays in the
/// output and in the summary of GitHub. One that the learner had to repair may never end.
impl Drop for Bench {
    fn drop(&mut self) {
        for done in platform::activity::list(&self.app.store).unwrap_or_default() {
            let log = done["log"].as_str().unwrap_or_default();
            let signs = ["it is made again", "it answers the second time"];
            if signs.iter().any(|sign| log.contains(sign)) {
                println!("::warning::The start of a machine did not end\n{log}");
            } else if thread::panicking() {
                println!("{}\n{log}", done["kind"]);
            }
        }
        if thread::panicking() {
            let _ = self.app.stop_labs();
        }
    }
}

/// What a folder has in this computer, and its files. The other tests can be running.
pub fn assert_nothing_left(folder: &Path) {
    settles(|| computer::states(folder), String::new());
    assert_eq!(files_left(folder), 0);
    settles(without_record, Vec::<String>::new());
}

/// Machines and networks of the application that no lab of any test knows.
fn without_record() -> Vec<String> {
    let records = || -> Vec<String> {
        let tests = fs::read_dir(folder().parent().unwrap()).unwrap().flatten();
        let labs = tests.filter_map(|test| fs::read_dir(test.path().join("labs")).ok());
        let labs = labs.flat_map(|labs| labs.flatten());
        labs.map(|lab| lab.file_name().to_string_lossy().into_owned())
            .collect()
    };
    // Some can appear or go away meanwhile.
    let mut known = records();
    let found = computer::names();
    known.extend(records());
    let ours = found.iter().filter_map(|name| {
        let id = name.strip_prefix(common::identifier())?.strip_prefix('-')?;
        let id = id.split('-').next()?;
        (!known.iter().any(|known| known == id)).then(|| name.clone())
    });
    ours.collect()
}

fn files_left(folder: &Path) -> usize {
    let count = |name: &str| fs::read_dir(folder.join(name)).map_or(0, Iterator::count);
    count("labs") + count("staging")
}

#[test]
#[ignore = "needs real machines"]
fn an_exercise_from_beginning_to_end() {
    let _turn = with_others();
    let bench = Bench::open(&other_folder("exercise"));
    bench.delete_labs();
    let view = bench.open_exercise("create-user");
    assert_eq!(bench.grade("create-user")["points"], 0.0);

    let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
    let value = |name: &str| lab.values["crew"][name].clone();
    let solve = format!(
        "sudo useradd -m -u {} -G {} {}",
        value("number"),
        value("team"),
        value("user")
    );
    bench.learner(&view, &solve);
    let attempt = bench.grade("create-user");
    assert_eq!(attempt["points"], attempt["maximum"]);

    let view = bench.open_exercise("mount-disk");
    // The system does not always give the disks the same names, nor all the places the same sizes.
    let find = "for disk in $(lsblk -dnpo NAME,TYPE | awk '$2 == \"disk\" { print $1 }'); do \
                [ $(lsblk -no NAME $disk | wc -l) = 1 ] && echo $disk; done";
    let disk = bench.learner(&view, find);
    let solve = format!(
        "sudo mkfs.ext4 -q {disk} && sudo mkdir -p /srv/{0} && echo \"UUID=$(sudo blkid -s UUID -o value {disk}) /srv/{0} ext4 defaults 0 2\" | sudo tee -a /etc/fstab && sudo mount -a",
        lab_team(&bench, &view)
    );
    bench.learner(&view, "lsblk; id; uptime; ip -brief address");
    bench.learner(&view, &solve);
    let attempt = bench.grade("mount-disk");
    assert_eq!(attempt["points"], attempt["maximum"], "{attempt}");

    bench.delete_labs();
    bench.say("deleted");
    assert_nothing_left(&bench.folder);
}

/// Some systems, as those of many routers, cannot start in any other way. The one of the tests admits both.
#[test]
#[ignore = "needs real machines"]
fn a_system_starts_with_bios() {
    let _turn = with_others();
    let folder = other_folder("bios");
    let changes = [(
        "single-server/images/debian.toml",
        "initialization = \"cloud-init\"",
        "initialization = \"cloud-init\"\nfirmware = \"bios\"",
    )];
    let catalog = changed_catalog(&folder, &changes);
    let bench = Bench::open_with(&folder, &catalog, "single-server");
    bench.delete_labs();
    let view = bench.open_exercise("mount-disk");
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    let firmware = "[ -d /sys/firmware/efi ] && echo uefi || echo bios";
    assert_eq!(bench.learner(&view, firmware), "bios");
    // Its own and the one of the exercise. It can also have a place for floppies.
    let disks = "lsblk -e 1,2 -dno TYPE | grep -c disk";
    assert_eq!(bench.learner(&view, disks), "2");

    // Its points and its starts are those of any other.
    bench.learner(&view, "echo one > note; sync");
    bench.app.save_point(&id, "Before").unwrap();
    bench.wait();
    bench.learner(&view, "echo two > note; sync");
    let points = bench.exercise("mount-disk")["lab"]["points"].clone();
    let point = points[0]["id"].as_str().unwrap();
    bench.app.restore_point(&id, point).unwrap();
    bench.wait();
    for power in ["saved", "on", "off", "on"] {
        bench.say(power);
        bench.app.change_power(&id, power).unwrap();
        bench.wait();
    }
    let view = bench.exercise("mount-disk");
    assert_eq!(bench.learner(&view, "cat note"), "one");
    assert_eq!(bench.learner(&view, disks), "2");
    assert_eq!(bench.grade("mount-disk")["points"], 0.0);
    bench.delete_labs();
    assert_nothing_left(&folder);
}

fn lab_team(bench: &Bench, view: &Value) -> String {
    let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
    lab.values["crew"]["team"].clone()
}

#[test]
#[ignore = "needs real machines"]
fn the_life_of_a_lab() {
    let _turn = with_others();
    let folder = other_folder("life");
    let bench = Bench::open(&folder);
    bench.delete_labs();
    let view = bench.open_exercise("create-user");
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    let first = view["attempt"]["id"].as_i64().unwrap();
    let statement = view["attempt"]["statement"].clone();
    let power = |wanted: &str| {
        bench.say(wanted);
        bench.app.change_power(&id, wanted).unwrap();
        bench.wait();
        let view = bench.exercise("create-user");
        view["lab"]["machines"][0]["power"]
            .as_str()
            .unwrap()
            .to_string()
    };

    // Saved, it continues where it was. Off, it starts again.
    let boot = |view: &Value| bench.learner(view, "cat /proc/sys/kernel/random/boot_id");
    bench.learner(&view, "echo one > note; sync");
    let running = boot(&view);
    let saved = if computer::KEEPS_MEMORY {
        "saved"
    } else {
        "off"
    };
    assert_eq!(power("saved"), saved);
    assert_eq!(power("on"), "on");
    assert_eq!(boot(&view) == running, computer::KEEPS_MEMORY);
    assert_eq!(power("off"), "off");
    assert_eq!(power("on"), "on");
    let again = boot(&view);
    assert_ne!(again, running);
    assert_eq!(power("restart"), "on");
    assert_ne!(boot(&view), again);
    assert_eq!(bench.learner(&view, "cat note"), "one");

    // Each entry ends when whoever makes it leaves: a machine only admits some of them at once.
    for _ in 0..20 {
        assert_eq!(bench.learner(&view, "echo in"), "in");
    }
    let count = "systemctl list-units --plain --no-legend '*-access@*' 2>/dev/null | wc -l";
    let open: usize = bench.learner(&view, count).parse().unwrap();
    assert!(open < 10, "{open}");

    // From any terminal, and also if a version before 0.5 wrote how to enter.
    bench.enter_from_every_terminal(&view);
    let settings = folder.join("labs").join(&id).join("ssh");
    fs::write(&settings, "Host other\n").unwrap();
    assert_eq!(power("saved"), saved);
    assert_eq!(power("on"), "on");
    bench.enter_from_every_terminal(&view);

    // A point of the learner.
    bench.app.save_point(&id, " Antes ").unwrap();
    bench.wait();
    bench.learner(&view, "echo two > note; sync");
    let points = bench.exercise("create-user")["lab"]["points"].clone();
    assert_eq!(points.as_array().unwrap().len(), 1);
    assert_eq!(points[0]["title"], "Antes");
    let point = points[0]["id"].as_str().unwrap();
    bench.app.restore_point(&id, point).unwrap();
    bench.wait();
    let view = bench.exercise("create-user");
    assert_eq!(view["attempt"]["id"], first);
    assert_eq!(bench.learner(&view, "cat note"), "one");
    bench.app.remove_point(&id, point).unwrap();
    bench.wait();
    let view = bench.exercise("create-user");
    assert_eq!(view["lab"]["points"], Value::Array(Vec::new()));

    // Off after being saved, it does not lose anything either.
    bench.learner(&view, "echo three > note");
    assert_eq!(power("saved"), saved);
    assert_eq!(power("off"), "off");
    assert_eq!(power("on"), "on");
    assert_eq!(bench.learner(&view, "cat note"), "three");

    // Starting again takes back what was done.
    bench.grade("create-user");
    let view = bench.open_exercise("create-user");
    assert_eq!(bench.learner(&view, "cat note 2>/dev/null; echo ."), ".");
    assert_eq!(view["attempt"]["statement"], statement);

    // The image is in use. That of an account is not shown, as there is nothing of the learner to delete.
    let lab = bench.app.lab(&id).unwrap();
    let sources = lab.content["images"]["debian"]["sources"].clone();
    let own = |image: &&Value| {
        let mut sources = sources.as_array().unwrap().iter();
        sources.any(|source| image["id"] == images::id(source, &lab.environment))
    };
    let ready = images::list_ready(&bench.app.paths).unwrap();
    let image = ready.iter().find(own).unwrap();
    let shown = bench.app.labs().unwrap()["images"].clone();
    match shown.as_array().unwrap().iter().find(own) {
        Some(shown) => assert_eq!(shown["used"], true),
        None => assert_eq!(image["is-theirs"], true),
    }
    let image = image["id"].as_str().unwrap();
    assert_eq!(
        bench.app.remove_image(image).unwrap_err().code,
        Code::LabsExist
    );

    // An exercise that undoes another one, and then that one again.
    let view = bench.open_exercise("delete-user");
    assert_eq!(view["lab"]["done"].as_array().unwrap().len(), 2);
    assert_eq!(view["lab"]["id"], id);
    let user = bench.app.lab(&id).unwrap().values["crew"]["user"].clone();
    bench.learner(&view, &format!("sudo userdel -r {user}"));
    let attempt = bench.grade("delete-user");
    assert_eq!(attempt["points"], attempt["maximum"], "{attempt}");
    let view = bench.open_exercise("create-user");
    assert_ne!(view["lab"]["id"], id);
    assert_eq!(view["attempt"]["statement"], statement);

    // The same values in another lab, long after.
    bench.delete_labs();
    let view = bench.repeat("create-user", Some(first));
    assert_eq!(view["attempt"]["statement"], statement);
    bench.delete_labs();
    let view = bench.open_exercise("create-user");
    assert_ne!(view["attempt"]["statement"], statement);

    // The machine is deleted by other means.
    let name = common::prefix(view["lab"]["id"].as_str().unwrap()) + "server";
    computer::remove_machine(&folder, &name);
    let view = bench.exercise("create-user");
    assert_eq!(view["lab"]["machines"][0]["power"], "missing");
    bench.delete_labs();

    // Cancelled halfway.
    for wait in [500, 2500, 5000, 9000] {
        bench
            .app
            .open_exercise(&bench.certification, "create-user", "es", None, true)
            .unwrap();
        thread::sleep(Duration::from_millis(wait));
        // A cloud is asked for what there is in it before there is a lab.
        while bench.labs().is_empty() && bench.app.is_busy() {
            thread::sleep(Duration::from_millis(100));
        }
        let labs = bench.labs();
        bench.say(&format!("cancel during {}", labs[0]["stage"]));
        bench.app.cancel(labs[0]["place"].as_str().unwrap());
        bench.wait();
        // On a fast computer, what is cancelled can be the exercise of a lab that is already complete.
        let left = bench.labs();
        assert!(left.iter().all(|lab| lab["complete"] == true));
        bench.delete_labs();
        assert_eq!(files_left(&folder), 0);
    }
    assert_nothing_left(&folder);
}

/// Next to the others, without any image.
pub fn empty_folder(name: &str) -> PathBuf {
    let name = format!("{}-{name}", computer::ENVIRONMENT);
    folder().parent().unwrap().join(name)
}

/// A folder of its own for a test, with the image, which is only downloaded the first time.
fn other_folder(name: &str) -> PathBuf {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap();
    if fs::read_dir(folder().join("images")).map_or(0, Iterator::count) == 0 {
        let bench = Bench::open(&folder());
        bench.open_exercise("create-user");
        bench.delete_labs();
    }
    let other = empty_folder(name);
    // The application only uses a folder that is its own or empty.
    Paths::create(&other).unwrap();
    for image in fs::read_dir(folder().join("images")).unwrap().flatten() {
        let target = other.join("images").join(image.file_name());
        if !target.exists() {
            fs::hard_link(image.path(), target).unwrap();
        }
    }
    other
}

/// The application as a program, to close it by force.
struct Program {
    process: Child,
    port: String,
    cookie: String,
    /// Address of the exercise in which it works.
    exercise: String,
}

/// The one with three machines asks for little here, because the tests make many labs at once.
const SEVERAL: [(&str, &str, &str); 3] = [
    ONE_PROCESSOR,
    (
        "small-network/labs/network.toml",
        "ideal = 1024",
        "ideal = 512",
    ),
    (
        "small-network/labs/network.toml",
        "ideal = 2048",
        "ideal = 512",
    ),
];
const ONE_PROCESSOR: (&str, &str, &str) = (
    "small-network/labs/network.toml",
    "ideal = 2 }",
    "ideal = 1 }",
);
/// Nobody does what is asked in it, so there is nothing to wait for when it is graded.
const IMPATIENT: (&str, &str, &str) = (
    "small-network/checks/published.toml",
    "retry-seconds = 30",
    "retry-seconds = 1",
);

/// A certification and one of its exercises.
/// The learner has seen what it costs.
const OPEN: &str = r#"{"accepts-cost":true}"#;

fn target(folder: &Path, several: bool) -> (Bench, String) {
    let (bench, exercise) = match several {
        true => {
            // The large systems need all their memory.
            let changes = match own_disk() {
                Some(_) => &[ONE_PROCESSOR][..],
                None => &SEVERAL,
            };
            let catalog = changed_catalog(folder, &[changes, &[IMPATIENT]].concat());
            (
                Bench::open_with(folder, &catalog, "small-network"),
                "publish-notice",
            )
        }
        false => (Bench::open(folder), "create-user"),
    };
    bench.delete_labs();
    let address = format!(
        "certifications/{}/exercises/{exercise}",
        bench.certification
    );
    (bench, address)
}

impl Program {
    fn start(folder: &Path, exercise: &str) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_platform"))
            .args(["--no-browser", "--folder"])
            .arg(folder)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(process.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        assert!(process.try_wait().unwrap().is_none(), "it is already open");
        let (host, _) = address.split_once("/?").unwrap();
        Program {
            process,
            port: host.rsplit_once(':').unwrap().1.to_string(),
            cookie: common::cookie(&address),
            exercise: exercise.to_string(),
        }
    }

    fn ask(&self, method: &str, path: &str) -> Value {
        self.send(method, path, "{}")
    }

    fn send(&self, method: &str, path: &str, body: &str) -> Value {
        let host = format!("127.0.0.1:{}", self.port);
        let mut stream = TcpStream::connect(&host).unwrap();
        write!(
            stream,
            "{method} /api/{path}?language=es HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
             Cookie: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.cookie,
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let body = answer.split_once("\r\n\r\n").unwrap().1;
        serde_json::from_str(body).unwrap_or_else(|_| panic!("{answer}"))
    }

    /// The same, until it does it. One that has just been opened can still find that it has to turn on what
    /// another one left halfway, and meanwhile it refuses everything else.
    fn insist(&self, method: &str, path: &str, body: &str) {
        let start = Instant::now();
        loop {
            self.wait();
            let answer = self.send(method, path, body);
            if answer["error"].is_null() {
                return;
            }
            let is_late = start.elapsed() > Duration::from_secs(300);
            assert!(answer["error"] == "busy" && !is_late, "{answer}");
            thread::sleep(Duration::from_millis(200));
        }
    }

    fn open_exercise(&self) {
        self.send("POST", &self.exercise, OPEN);
    }

    fn wait(&self) {
        while self.is_busy() {
            thread::sleep(Duration::from_millis(200));
        }
    }

    /// Alone, or with everything it has started.
    fn kill(&mut self, alone: bool) {
        if alone {
            self.process.kill().unwrap();
        } else {
            computer::kill_all(&self.process);
        }
        self.process.wait().unwrap();
    }

    fn close(mut self) {
        self.ask("POST", "close");
        self.process.wait().unwrap();
    }

    fn is_busy(&self) -> bool {
        self.view()["busy"] == true
    }

    fn view(&self) -> Value {
        self.ask("GET", &self.exercise)
    }
}

/// A test that fails does not leave it open.
impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.process.kill();
    }
}

/// Closed by force at any moment, nothing is left halfway: neither when its guard sees it, nor when
/// the guard also dies and it is opened again.
#[test]
#[ignore = "needs real machines"]
fn a_forced_close_leaves_nothing() {
    let _turn = with_others();
    // Half of them have three machines.
    let lines = if computer::free_memory_mib() > 16 * 1024 && own_disk().is_none() {
        8
    } else {
        4
    };
    // A real account has few addresses for all of its machines, and makes a lab more slowly.
    let (turns, step) = match (accounts::are_real(), computer::ENVIRONMENT) {
        // Only those with one machine fit in what is free, and one at a time.
        (true, "oci") => (vec![vec![2], vec![3]], 1800),
        (true, _) => (vec![vec![0, 2], vec![1, 3]], 1800),
        (false, _) => (vec![(0..lines).collect()], 450),
    };
    let lines = turns.concat().len() as u64;
    for turn in turns {
        thread::scope(|scope| {
            for line in turn {
                scope.spawn(move || {
                    let folder = other_folder(&format!("close-{line}"));
                    let (bench, exercise) = target(&folder, line % 4 < 2);
                    drop(bench);
                    for round in 0..32 / lines {
                        let wait = 300 + step * (lines * round + line);
                        close_by_force(&folder, &exercise, wait, line % 2 == 0);
                    }
                    assert_nothing_left(&folder);
                });
            }
        });
    }
}

fn close_by_force(folder: &Path, exercise: &str, wait: u64, guarded: bool) {
    let mut program = Program::start(folder, exercise);
    let start = Instant::now();
    let view = loop {
        program.open_exercise();
        let mut view = program.view();
        while files_left(folder) == 0 && view["problem"].is_null() {
            assert!(start.elapsed() < Duration::from_secs(300), "{view}");
            thread::sleep(Duration::from_millis(10));
            view = program.view();
        }
        if view["problem"].is_null() {
            thread::sleep(Duration::from_millis(wait));
            view = program.view();
        }
        if view["problem"].is_null() {
            break view;
        }
        // The other tests are other applications, which do not give their memory to this one.
        let is_full = view["problem"]["error"] == "not-enough-memory";
        let is_late = start.elapsed() > Duration::from_secs(300);
        assert!(is_full && !is_late, "{}", view["problem"]);
        program.wait();
        thread::sleep(Duration::from_secs(1));
    };
    let stage = view["stage"]["name"].clone();
    program.kill(guarded);
    let start = Instant::now();
    if guarded {
        // The guard deletes the address when it has the lock, and has it until it ends.
        let is_done = || {
            if folder.join("address").exists() {
                return false;
            }
            let lock = fs::File::create(folder.join("lock")).unwrap();
            lock.try_lock().is_ok()
        };
        while !is_done() {
            let guard = fs::read_to_string(folder.join("guard"));
            assert!(
                start.elapsed() < Duration::from_secs(90) + accounts::patience(),
                "{wait} {stage}, guard: {guard:?}"
            );
            thread::sleep(Duration::from_millis(500));
        }
    }
    let by_guard = start.elapsed().as_secs_f64();
    if guarded {
        let states = computer::states(folder);
        assert!(
            states.lines().all(|state| state == computer::SAVED),
            "{states}"
        );
    }
    let program = Program::start(folder, exercise);
    program.wait();
    let labs = program.ask("GET", "labs")["labs"].clone();
    let labs = labs.as_array().unwrap();
    let states = computer::states(folder);
    println!(
        "{wait:6} ms, guard: {guarded:5}, during {stage}: {} labs [{states}] in {by_guard:.1} + {:.1} s",
        labs.len(),
        start.elapsed().as_secs_f64() - by_guard
    );
    // Either there is nothing, or the lab was already complete.
    match labs.first() {
        None => {
            settles(|| computer::states(folder), String::new());
            assert_eq!(files_left(folder), 0);
        }
        Some(lab) => {
            let done = || program.ask("GET", "activity");
            assert_eq!(lab["complete"], true, "{lab}\n{}", done());
            let machines = lab["machines"].as_array().unwrap();
            assert_eq!(states.lines().count(), machines.len());
            let lab = lab["id"].as_str().unwrap();
            program.insist("DELETE", &format!("labs/{lab}"), "{}");
            program.wait();
            settles(|| computer::states(folder), String::new());
            assert_eq!(files_left(folder), 0);
        }
    }
    program.close();
}

/// The computer of the learner is turned off without time for anything, and nobody comes back. A machine
/// that costs turns itself off, and it is as it was left.
#[test]
#[ignore = "needs real machines"]
fn a_machine_that_nobody_uses_turns_itself_off() {
    if accounts::is_only_real("it takes half an hour, and only there it costs") {
        return;
    }
    let _turn = with_others();
    let folder = other_folder("alone");
    let (bench, exercise) = target(&folder, false);
    drop(bench);
    let mut program = Program::start(&folder, &exercise);
    program.open_exercise();
    program.wait();
    let view = program.view();
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    let written = enter(&view, 0, "echo one > note");
    assert!(written.status.success(), "{written:?}");
    program.kill(false);
    let start = Instant::now();
    match computer::ENVIRONMENT {
        // It does not say it until the application, once it is open again, tells it.
        "oci" => {
            thread::sleep(Duration::from_secs(35 * 60));
            assert!(!enter(&view, 0, "true").status.success());
        }
        _ => {
            while computer::states(&folder) != computer::SAVED {
                assert!(start.elapsed() < Duration::from_secs(45 * 60));
                thread::sleep(Duration::from_secs(10));
            }
            println!("off after {} s", start.elapsed().as_secs());
            // Whoever only goes away for a while does not lose what was open.
            assert!(start.elapsed() > Duration::from_secs(20 * 60));
        }
    }

    let bench = Bench::open(&folder);
    bench.app.watch_remote();
    let again = Instant::now();
    let view = loop {
        let view = bench.exercise("create-user");
        if view["lab"]["machines"][0]["power"] == "off" {
            break view;
        }
        assert!(again.elapsed() < Duration::from_secs(10 * 60));
        thread::sleep(Duration::from_secs(10));
    };
    bench.say("seen off");
    let id = view["lab"]["id"].as_str().unwrap();
    bench.app.change_power(id, "on").unwrap();
    bench.wait();
    let view = bench.exercise("create-user");
    // It says when it turned itself off.
    bench.learner(&view, "sudo journalctl --list-boots --no-pager; date");
    assert_eq!(bench.learner(&view, "cat note"), "one");
    assert_eq!(bench.grade("create-user")["points"], 0.0);
    bench.delete_labs();
    assert_nothing_left(&folder);
}

/// Closed by force while something happens to a lab that is complete, it can be used afterwards. They are
/// several tests because each one takes long.
#[test]
#[ignore = "needs real machines"]
fn a_forced_close_while_it_is_opened_again_or_kept_leaves_it_whole() {
    close_a_complete_lab(&["again", "point"]);
}

#[test]
#[ignore = "needs real machines"]
fn a_forced_close_while_it_stops_or_is_deleted_leaves_it_whole_or_gone() {
    close_a_complete_lab(&["stop", "delete"]);
}

#[test]
#[ignore = "needs real machines"]
fn a_forced_close_while_it_goes_back_leaves_it_whole() {
    close_a_complete_lab(&["restore"]);
}

fn close_a_complete_lab(operations: &[&str]) {
    let _turn = with_others();
    // Each one has several machines, and all of them start at the same time.
    let together = match own_disk() {
        None if !accounts::are_real() => {
            thread::available_parallelism().map_or(1, |all| all.get() / 2)
        }
        _ => 1,
    };
    // Each of them takes longer in a real cloud.
    let waits = match accounts::are_real() {
        true => [700, 7000, 30000],
        false => [100, 700, 1500],
    };
    for group in operations.chunks(together.max(1)) {
        thread::scope(|scope| {
            for &name in group {
                scope.spawn(move || {
                    let folder = other_folder(&format!("complete-{name}"));
                    let (bench, exercise) = target(&folder, true);
                    drop(bench);
                    let exercise = &exercise;
                    for wait in waits {
                        let mut program = Program::start(&folder, exercise);
                        program.wait();
                        if program.view()["attempt"].is_null() {
                            program.insist("POST", exercise, OPEN);
                            program.wait();
                        }
                        let view = program.view();
                        let lab = view["lab"]["id"].as_str();
                        let lab = lab.unwrap_or_else(|| panic!("{name}: {}", view["problem"]));
                        let lab = format!("labs/{lab}");
                        let mut point = String::new();
                        if name == "restore" {
                            program.insist("POST", &format!("{lab}/points"), r#"{"title":"Two"}"#);
                            program.wait();
                            let points = program.view()["lab"]["points"].clone();
                            point = points[0]["id"].as_str().unwrap().to_string();
                        }
                        let (method, path, body) = match name {
                            "again" => ("POST", program.exercise.clone(), OPEN),
                            "point" => ("POST", format!("{lab}/points"), r#"{"title":"One"}"#),
                            "restore" => ("POST", format!("{lab}/points/{point}"), "{}"),
                            "stop" => ("POST", format!("{lab}/power"), r#"{"power":"off"}"#),
                            _ => ("DELETE", lab, "{}"),
                        };
                        program.insist(method, &path, body);
                        thread::sleep(Duration::from_millis(wait));
                        let stage = program.view()["stage"]["name"].clone();
                        program.kill(false);

                        let program = Program::start(&folder, exercise);
                        program.wait();
                        let view = program.view();
                        println!(
                            "{wait:6} ms, {name} during {stage}: lab {}",
                            !view["lab"].is_null()
                        );
                        // Closed before it began, the lab is as it was.
                        let is_deleted = stage == "delete" || view["lab"].is_null();
                        if name == "delete" && is_deleted {
                            assert_eq!(view["lab"], Value::Null);
                            assert_eq!(files_left(&folder), 0);
                            assert_eq!(computer::states(&folder), "");
                        } else {
                            // It can be graded as it is, unless it was between two attempts.
                            let id = view["lab"]["id"].as_str().unwrap();
                            if !view["attempt"].is_null() {
                                program.insist("POST", &format!("labs/{id}/grade"), "{}");
                                program.wait();
                                let view = program.view();
                                assert!(view["problem"].is_null(), "{}", view["problem"]);
                                assert_eq!(view["attempt"]["points"], 0.0);
                            }
                            program.insist("POST", exercise, OPEN);
                            program.wait();
                            let view = program.view();
                            assert!(view["problem"].is_null(), "{}", view["problem"]);
                        }
                        program.close();
                    }
                    Bench::open(&folder).delete_labs();
                    assert_nothing_left(&folder);
                });
            }
        });
    }
}

/// A lab with three machines and two networks, in its first exercise.
fn several_machines(name: &str) -> (Bench, Value) {
    let folder = other_folder(name);
    let bench = Bench::open_with(&folder, &mocks(), "small-network");
    bench.delete_labs();
    let view = bench.open_exercise("copy-notice");
    (bench, view)
}

/// Program that shows the original notice, which only the machine in the middle can reach.
fn read_notice(lab: &Lab) -> String {
    let address = lab.address("storage").unwrap();
    let port = &lab.values["notice"]["storage-port"];
    format!(
        "python3 -c 'import urllib.request as r; print(r.urlopen(\"http://{address}:{port}/notice.txt\", timeout=5).read().decode(), end=\"\")' 2>/dev/null"
    )
}

/// The machines of a lab stay together when they are frozen, when they go back and when they are saved.
#[test]
#[ignore = "needs real machines"]
fn several_machines_stay_together() {
    let _turn = with_others();
    let (bench, view) = several_machines("several");
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    let lab = bench.app.lab(&id).unwrap();
    let web = lab.address("web").unwrap();
    let read = read_notice(&lab);
    assert_eq!(bench.learner_in(&view, 0, &read), "");
    let notice = format!("Notice {}", lab.values["notice"]["code"]);
    assert_eq!(bench.learner_in(&view, 1, &read), notice);
    assert_eq!(bench.learner_in(&view, 0, "ip route show default"), "");
    let copy = format!("sudo mkdir -p /srv/web && {read} | sudo tee /srv/web/notice.txt");

    // A connection that is open goes on after freezing them all, and after saving them. The network
    // works from the first moment.
    let boots = |view: &Value| -> Vec<String> {
        let boot = |machine| bench.learner_in(view, machine, "cat /proc/sys/kernel/random/boot_id");
        (0..2).map(boot).collect()
    };
    let before = boots(&view);
    let listen = "nohup python3 -c 'import socket,time; s=socket.create_server((\"\",7000)); c=s.accept()[0]; [c.sendall(b\"x\") or time.sleep(0.2) for _ in range(100000)]' >/dev/null 2>&1 &";
    bench.learner_in(&view, 1, listen);
    thread::sleep(Duration::from_secs(1));
    let count = format!(
        "nohup python3 -c 'import socket; s=socket.create_connection((\"{web}\",7000)); s.settimeout(20); n=0\nwhile s.recv(1): n+=1; open(\"/tmp/count\",\"w\").write(str(n))' >/dev/null 2>&1 &"
    );
    bench.learner_in(&view, 0, &count);
    let counted = || {
        let text = bench.learner_in(&view, 0, "cat /tmp/count");
        text.parse::<u64>().unwrap_or(0)
    };
    let goes_on = |what: &str| {
        // What was on its way when it stopped is sent again after a few seconds.
        // The file is empty for a moment each time that it is written, and it could be frozen then.
        let mut first = 0;
        let goes_on = (0..20).any(|_| {
            if first == 0 {
                first = counted();
            }
            thread::sleep(Duration::from_secs(1));
            first > 0 && counted() > first
        });
        assert!(goes_on, "{what}");
    };
    thread::sleep(Duration::from_secs(1));
    goes_on("before");
    bench.app.save_point(&id, "Antes").unwrap();
    bench.wait();
    goes_on("frozen");
    let point = bench.exercise("copy-notice")["lab"]["points"][0]["id"].clone();
    bench.learner_in(&view, 1, &copy);
    let passed = bench.grade("copy-notice");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    bench
        .app
        .restore_point(&id, point.as_str().unwrap())
        .unwrap();
    bench.wait();
    let has_network = |what: &str| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(12) {
            assert_eq!(bench.learner_in(&view, 1, &read), notice, "{what}");
        }
    };
    let is_as_it_was = |what: &str| match computer::KEEPS_MEMORY {
        true => {
            has_network(what);
            goes_on(what);
            assert_eq!(boots(&view), before);
        }
        false => assert_eq!(counted(), 0, "{what}"),
    };
    is_as_it_was("restored");
    assert_eq!(bench.grade("copy-notice")["points"], 0.0);
    for power in ["saved", "on"] {
        bench.app.change_power(&id, power).unwrap();
        bench.wait();
    }
    is_as_it_was("saved");
    bench.delete_labs();
    assert_nothing_left(&bench.folder);
}

/// Each exercise goes on where the previous one ended, also after restarting all the machines.
#[test]
#[ignore = "needs real machines"]
fn the_exercises_of_several_machines_are_linked() {
    let _turn = with_others();
    let (bench, view) = several_machines("linked");
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    let lab = bench.app.lab(&id).unwrap();
    let (notice, web) = (&lab.values["notice"], lab.address("web").unwrap());
    let read = read_notice(&lab);
    let copy = format!("sudo mkdir -p /srv/web && {read} | sudo tee /srv/web/notice.txt");
    bench.learner_in(&view, 1, &copy);
    let passed = bench.grade("copy-notice");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    let view = bench.open_exercise("publish-notice");
    let service = format!(
        "printf '[Service]\\nExecStart=/usr/bin/python3 -m http.server {} --directory /srv/web\\n[Install]\\nWantedBy=multi-user.target\\n' | sudo tee /etc/systemd/system/web.service",
        notice["web-port"]
    );
    bench.learner_in(&view, 1, &service);
    // It works now, but it would not after a restart.
    bench.learner_in(&view, 1, "sudo systemctl start web");
    assert_eq!(bench.grade("publish-notice")["points"], 0.0);
    bench.learner_in(&view, 1, "sudo systemctl enable --now web");
    let passed = bench.grade("publish-notice");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    let view = bench.exercise("publish-notice");
    assert_eq!(view["next"]["id"], "name-server");
    let view = bench.open_exercise("name-server");
    assert_eq!(view["lab"]["id"], id);
    let name = format!("echo '{web} {}' | sudo tee -a /etc/hosts", notice["host"]);
    bench.learner_in(&view, 0, &name);
    let passed = bench.grade("name-server");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    let view = bench.open_exercise("retire-notice");
    bench.learner_in(&view, 1, "sudo systemctl disable --now web");
    let passed = bench.grade("retire-notice");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");

    bench.delete_labs();
    // The last one at once, with everything before it already solved.
    let view = bench.open_exercise("retire-notice");
    assert_eq!(view["lab"]["done"].as_array().unwrap().len(), 2);
    bench.delete_labs();
    assert_nothing_left(&bench.folder);
}

/// A lab that takes long to prepare begins the second time from how it was left the first one, with its
/// disks, and it is a new one for everything else.
#[test]
#[ignore = "needs real machines"]
fn what_takes_long_to_prepare_is_done_once() {
    let _turn = with_others();
    let folder = other_folder("kept");
    let lab = "small-network/labs/network.toml";
    // What behaves like a cloud does not take the machines out of its networks.
    let goes_out = computer::ENVIRONMENT != "aws" || accounts::are_real();
    let has_internet = can_have_internet() && goes_out;
    let front = format!("cidr = \"{{{{var.front}}}}\"\ninternet = {has_internet}");
    let changes = [
        (
            lab,
            "title = \"Two networks\"",
            "title = \"Two networks\"\nkeep-prepared = true",
        ),
        (lab, "cidr = \"{{var.front}}\"", &front),
        (
            lab,
            "id = \"web\"",
            "id = \"web\"\nextra-disks = [{ size-gib = 1 }]",
        ),
        (lab, "", PREPARED),
    ];
    let catalog = changed_catalog(&folder, &changes);
    let bench = Bench::open_with(&folder, &catalog, "small-network");
    bench.delete_labs();
    let kept = || {
        let images = bench.app.labs().unwrap()["images"].clone();
        let mut kept = images.as_array().unwrap().clone();
        kept.retain(|image| image["is-lab"] == true);
        kept
    };
    // From another run.
    for image in kept() {
        bench
            .app
            .remove_image(image["id"].as_str().unwrap())
            .unwrap();
    }
    let mut seen = Vec::new();
    for _ in 0..2 {
        let start = Instant::now();
        let view = bench.open_exercise("copy-notice");
        bench.say(&format!("ready in {} s", start.elapsed().as_secs()));
        let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
        assert_eq!(kept().len(), usize::from(computer::KEEPS_LABS));
        let web = lab.address("web").unwrap();
        let found = bench.learner_in(&view, 1, "cat /kept/when");
        assert!(!found.is_empty());
        // For the other machine, it is still the one that it knew.
        let same = format!(
            "ssh-keyscan -t ed25519 {web} 2>/dev/null | sudo diff - /root/known_hosts && echo same"
        );
        assert_eq!(bench.learner_in(&view, 0, &same), "same");
        let state = "sudo systemctl is-system-running; cat /etc/machine-id; ip -br address";
        bench.learner_in(&view, 1, state);
        let outside = "curl --silent --head --max-time 20 https://github.com | head -1";
        if has_internet {
            assert!(bench.learner_in(&view, 1, outside).contains("200"));
        }
        let copy = format!(
            "sudo mkdir -p /srv/web && {} | sudo tee /srv/web/notice.txt",
            read_notice(&lab)
        );
        bench.learner_in(&view, 1, &copy);
        let passed = bench.grade("copy-notice");
        assert_eq!(passed["points"], passed["maximum"], "{passed}");
        seen.push((found, lab.kept.is_some(), lab.values["notice"].clone()));
        bench.delete_labs();
        assert_nothing_left(&bench.folder);
    }
    // Where it cannot be kept, it is prepared again.
    assert_eq!(seen[0].0 == seen[1].0, computer::KEEPS_LABS);
    assert_eq!([seen[0].1, seen[1].1], [false, computer::KEEPS_LABS]);
    assert_ne!(seen[0].2, seen[1].2);
    for image in kept() {
        bench
            .app
            .remove_image(image["id"].as_str().unwrap())
            .unwrap();
    }
    assert!(kept().is_empty());
}

/// It uses another disk, and one machine knows the other.
const PREPARED: &str = r#"
[[prepare]]
machine = "web"
run = """
set -e
disk=$(lsblk --noheadings --nodeps --paths --bytes --output NAME,SIZE | awk '$2 == 1073741824 { print $1 }')
mkfs.ext4 -q -L kept "$disk"
mkdir /kept
echo 'LABEL=kept /kept ext4 defaults 0 2' >> /etc/fstab
mount /kept
date +%s%N > /kept/when
"""

[[prepare]]
machine = "client"
run = """
set -e
ssh-keyscan -t ed25519 {{machine.web.address}} > /root/known_hosts
test -s /root/known_hosts
"""
"#;

/// What the certification answers to an installer has a mistake. Nobody waits for a machine that waits
/// for someone. Only with the installer of a system.
#[test]
#[ignore = "needs real machines"]
fn an_installation_with_a_mistake_ends() {
    let Some(disc) = own_disk().filter(|disk| is_installer(disk)) else {
        return;
    };
    let _turn = with_others();
    for (name, right, wrong) in [
        ("order", "rootpw --lock", "rootpw --lock --nothing"),
        ("package", "@^minimal-environment", "no-such-package"),
    ] {
        let name = format!("{}-wrong-{name}", computer::ENVIRONMENT);
        let folder = folder().with_file_name(name);
        let answers = ("single-server/files/system.ks", right, wrong);
        let catalog = changed_catalog(&folder, &[answers]);
        let bench = Bench::open_with(&folder, &catalog, "single-server");
        let id = "create-user";
        let opened = bench
            .app
            .open_exercise(&bench.certification, id, "es", None, true);
        opened.unwrap();
        bench.wait();
        let view = bench.app.exercise(&bench.certification, id, "es").unwrap();
        bench.say(&view["problem"].to_string());
        assert_eq!(view["problem"]["error"], "failed-installation");
        assert!(bench.labs().is_empty());
        assert_eq!(bench.app.labs().unwrap()["images"], json!([]));
        assert!(bench.start.elapsed() < Duration::from_secs(20 * 60));
        assert_nothing_left(&folder);
    }
    assert!(disc.is_file());
}

/// Two machines joined by a link: nobody gives them an address, and they reach each other when the
/// learner does it.
#[test]
#[ignore = "needs real machines"]
fn a_link_only_joins_its_machines() {
    let _turn = with_others();
    let folder = other_folder("link");
    let bench = Bench::open_with(&folder, &mocks(), "small-network");
    bench.delete_labs();
    if computer::ENVIRONMENT == "aws" {
        // In a cloud, every card has the address that the cloud gives it.
        assert_eq!(bench.exercise("join-machines")["problems"], json!(["link"]));
        return;
    }
    let view = bench.open_exercise("join-machines");
    let known = &view["lab"]["machines"][0]["addresses"];
    assert_eq!(*known, json!({ "cable": null }));
    let addresses = "ip -4 -brief address | grep -v '^lo' | grep -c /; true";
    assert_eq!(bench.learner(&view, addresses).trim(), "0");
    assert_eq!(bench.grade("join-machines")["points"], 0.0);
    for (machine, address) in ["10.50.0.1", "10.50.0.2"].into_iter().enumerate() {
        let give = format!(
            "card=$(ls /sys/class/net | grep -v '^lo$'); sudo ip link set $card up; \
             sudo ip address add {address}/24 dev $card"
        );
        bench.learner_in(&view, machine, &give);
    }
    let passed = bench.grade("join-machines");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    bench.delete_labs();
    assert_nothing_left(&bench.folder);
}

/// Two labs on at the same time: the memory is shared without passing any minimum, and with internet
/// they do not see each other, nor this computer, nor its network.
#[test]
#[ignore = "needs real machines"]
fn two_labs_live_together() {
    // In the cloud, what a lab takes is not taken from any other.
    if !computer::KEEPS_MEMORY {
        return;
    }
    let _turn = alone();
    const LAB: &str = "single-server/labs/server.toml";
    const MINIMUM: u64 = 1024;
    let folder = other_folder("together");
    let has_internet = can_have_internet();
    let network = format!("cidr = \"10.30.0.0/24\"\ninternet = {has_internet}");
    let changes = [
        (
            LAB,
            "minimum = 512, ideal = 1024",
            "minimum = 1024, ideal = 4096",
        ),
        (LAB, "cidr = \"10.30.0.0/24\"", &network),
    ];
    let catalog = changed_catalog(&folder, &changes);
    let bench = Bench::open_with(&folder, &catalog, "single-server");
    bench.delete_labs();
    let before = computer::networks();
    // As if the computer only had this much for the labs.
    let budget = 4096 + 200;
    let free = computer::free_memory_mib();
    assert!(free > budget + 2048, "this test needs more free memory");
    let reserve = json!({ "memory-reserve-mib": free - budget });
    bench.app.change_settings(&reserve).unwrap();

    let first = bench.open_exercise("create-user");
    let memory = |view: &Value| view["lab"]["machines"][0]["memory-mib"].as_u64().unwrap();
    let alone = memory(&first);
    bench.say(&format!("alone: {alone} MiB"));
    assert!(alone > 3 * MINIMUM);
    let second = bench.open_exercise("mount-disk");
    let first = bench.exercise("create-user");
    let shared = [memory(&first), memory(&second)];
    bench.say(&format!("together: {shared:?} MiB"));
    assert!(shared[0] < alone && shared.iter().all(|memory| *memory >= MINIMUM));
    let inside = "awk '/^MemTotal/ { print int($2 / 1024) }' /proc/meminfo";
    for view in [&first, &second] {
        assert_eq!(view["lab"]["machines"][0]["power"], "on");
        // The system itself keeps a part, which depends on the most that it could have.
        let total: u64 = bench.learner(view, inside).parse().unwrap();
        assert!(total > MINIMUM - 256, "{total}");
        assert_eq!(
            bench.learner(view, "sudo journalctl -qk | grep -ci 'out of memory'"),
            "0"
        );
    }

    // Internet, and nothing else.
    let card = "ip -4 -o address show | awk '$4 !~ /^(127|10[.]30)[.]/ { print $4 }' | cut -d/ -f1";
    let addresses = [&first, &second].map(|view| bench.learner(view, card));
    let are_near = has_internet && computer::SHARES_INTERNET;
    assert!(addresses.iter().all(|one| one.is_empty() != has_internet));
    assert_eq!(addresses[0] != addresses[1], are_near);
    let tries = |address: &str, port: u16| {
        format!("timeout 3 bash -c '</dev/tcp/{address}/{port}' 2>/dev/null && echo yes || echo no")
    };
    let goes_out = if has_internet { "yes" } else { "no" };
    let hidden = computer::hidden();
    for (view, other) in [(&first, &addresses[1]), (&second, &addresses[0])] {
        assert_eq!(bench.learner(view, &tries("deb.debian.org", 443)), goes_out);
        if are_near {
            assert_eq!(bench.learner(view, &tries(other, 22)), "no");
            let ping = format!("ping -c 2 -W 2 {other} > /dev/null && echo yes || echo no");
            assert_eq!(bench.learner(view, &ping), "no");
        }
        if has_internet {
            let gateway = bench.learner(view, "ip route show default | awk '{ print $3 }'");
            assert_eq!(bench.learner(view, &tries(&gateway, 445)), "no");
        }
        for (address, port) in &hidden {
            assert_eq!(bench.learner(view, &tries(address, *port)), "no");
        }
        // The own addresses are the same in both, and each one only finds itself.
        let host = bench.learner(view, "ip neigh show | grep -c '10[.]30' ");
        assert_eq!(host, "0");
    }

    // Saved and turned on again, it still has internet, and the other one is still hidden. The other one does
    // not lose it either, even if the network had the address of the card that goes away.
    let id = first["lab"]["id"].as_str().unwrap();
    for power in ["saved", "on"] {
        bench.app.change_power(id, power).unwrap();
        bench.wait();
        assert_eq!(
            bench.learner(&second, &tries("deb.debian.org", 443)),
            goes_out
        );
    }
    let first = bench.exercise("create-user");
    assert!(memory(&first) >= MINIMUM);
    if has_internet {
        let wait = format!(
            "for i in $(seq 20); do {}; sleep 1; done | grep -m1 yes",
            tries("deb.debian.org", 443)
        );
        assert_eq!(bench.learner(&first, &wait), "yes");
    }
    if are_near {
        assert_eq!(bench.learner(&first, &tries(&addresses[1], 22)), "no");
    }
    assert_eq!(bench.grade("create-user")["points"], 0.0);
    assert_eq!(bench.grade("mount-disk")["points"], 0.0);

    // Without room for the minimum of both, nothing of the first one changes.
    bench
        .app
        .delete_lab(second["lab"]["id"].as_str().unwrap())
        .unwrap();
    bench.wait();
    assert_eq!(
        bench.learner(&first, &tries("deb.debian.org", 443)),
        goes_out
    );
    let had = memory(&bench.exercise("create-user"));
    let reserve = json!({ "memory-reserve-mib": free });
    bench.app.change_settings(&reserve).unwrap();
    bench
        .app
        .open_exercise(&bench.certification, "mount-disk", "es", None, true)
        .unwrap();
    bench.wait();
    let view = bench
        .app
        .exercise(&bench.certification, "mount-disk", "es")
        .unwrap();
    bench.say(&view["problem"].to_string());
    assert_eq!(view["problem"]["error"], "not-enough-memory");
    assert_eq!(view["problem"]["labs"][0]["id"], id);
    assert!(view["lab"].is_null());
    assert_eq!(memory(&bench.exercise("create-user")), had);

    bench.delete_labs();
    assert_nothing_left(&folder);
    assert_eq!(computer::networks(), before);
}

/// A server that gives by the network what an empty machine needs, and how it ends installed.
const ROLLOUT: [(&str, &str, &str); 4] = [
    (
        "small-network/labs/rollout.toml",
        "",
        r#"title = "Rollout"
[[networks]]
id = "rack"
cidr = "10.80.0.0/24"

[[machines]]
id = "server"
image = "debian"
cpus = { minimum = 1, ideal = 2 }
memory-mib = { minimum = 1024, ideal = 1024 }
disk-gib = 8
interfaces = [{ network = "rack" }]

[[machines]]
id = "blank"
empty = true
cpus = { minimum = 1, ideal = 2 }
memory-mib = { minimum = 1024, ideal = 1024 }
disk-gib = 8
interfaces = [{ network = "rack", address = "10.80.0.20" }]
"#,
    ),
    (
        "small-network/scenarios/rollout.toml",
        "",
        r#"title = "Rollout"
lab = "rollout"

[[prepare]]
script = "scripts/serve.sh"
timeout-seconds = 300
"#,
    ),
    (
        "small-network/exercises/install.toml",
        "",
        r#"block = "services"
title = "Install"
scenario = "rollout"
statement = "Install `blank`, whose card is `{{machine.blank.mac}}`."

[[objectives]]
id = "installed"
title = "It answers"
checks = [{ kind = "port", machine = "blank", from = "server", port = 22, retry-seconds = 300 }]
"#,
    ),
    (
        "small-network/scripts/serve.sh",
        "",
        include_str!("serve.sh"),
    ),
];

/// An empty machine starts by the network, is installed, and then starts from its disk.
#[test]
#[ignore = "needs real machines"]
fn an_empty_machine_is_installed_by_the_network() {
    let _turn = with_others();
    let folder = other_folder("empty");
    let catalog = changed_catalog(&folder, &ROLLOUT);
    let bench = Bench::open_with(&folder, &catalog, "small-network");
    bench.delete_labs();
    if bench.exercise("install")["problems"] == json!(["network-start"]) {
        return;
    }
    let view = bench.open_exercise("install");
    assert!(view["problem"].is_null(), "{}", view["problem"]);
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    let said = || {
        bench.learner_in(
            &view,
            0,
            "sudo journalctl --no-pager --output cat -u net-server",
        )
    };
    // It could have given up before the server was ready.
    bench.app.press_power(&id, "blank").unwrap();
    bench.wait();
    let start = Instant::now();
    let mut seen = String::new();
    while !seen.contains("serves") && start.elapsed() < Duration::from_secs(400) {
        // Some environments close it when the machine restarts.
        let mut screen = Screen::open(&bench, &view, 1);
        while !screen.seen.contains("serves")
            && start.elapsed() < Duration::from_secs(400)
            && screen.try_read().is_ok()
        {}
        seen += &screen.seen;
    }
    bench.say(&format!("{seen}\n{}", said()));
    let check = || {
        let passed = bench.grade("install");
        let told = said();
        assert_eq!(passed["points"], passed["maximum"], "{passed}\n{told}");
        told
    };
    let told = check();
    assert!(told.contains("PXEClient") && told.contains("disk"));

    // From now on it only needs its disk, also after going back.
    bench.learner_in(&view, 0, "sudo rm /srv/net/net.efi /srv/net/disk");
    bench.app.save_point(&id, "Installed").unwrap();
    bench.wait();
    for wanted in ["restart", "saved", "on"] {
        bench.app.change_power(&id, wanted).unwrap();
        bench.wait();
    }
    bench.say(&check());
    let point = bench.labs()[0]["points"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    bench.app.restore_point(&id, &point).unwrap();
    bench.wait();
    check();
    bench.delete_labs();
    assert_nothing_left(&bench.folder);
}

/// The learner in front of the console of a machine, as the one that the command of the page opens.
struct Screen<'a> {
    bench: &'a Bench,
    console: Console,
    seen: String,
}

impl<'a> Screen<'a> {
    fn open(bench: &'a Bench, view: &Value, machine: usize) -> Self {
        let paths = &bench.app.paths;
        let connections = Connections::new(paths, Box::new(keys::Own));
        let environments = Environments::of_the_learner(paths, &Arc::new(connections));
        let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
        let provider = environments.get(&lab.environment).unwrap();
        let wait = Duration::from_millis(200);
        let folder = lab.folder(paths);
        let console = console::take(provider, &folder, &lab.machines[machine].name, wait);
        Screen {
            bench,
            console: console.unwrap(),
            seen: String::new(),
        }
    }

    /// Reads until there is a silence.
    fn read(&mut self) {
        if let Err(error) = self.try_read() {
            panic!("{error}\n{}", self.seen);
        }
    }

    fn try_read(&mut self) -> std::io::Result<()> {
        let mut part = [0; 4096];
        loop {
            match self.console.read(&mut part) {
                Ok(0) => return Ok(()),
                Ok(size) => self.seen += &String::from_utf8_lossy(&part[..size]),
                Err(error) if console::is_silence(&error) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
    }

    /// The menu of a machine that is starting loses the keys that arrive together.
    fn press(&mut self, keys: &str) {
        for key in keys.bytes() {
            self.console.write_all(&[key]).unwrap();
            self.console.flush().unwrap();
            self.read();
        }
    }

    /// Waits for a text, and forgets what came before it. If there is something to `press`, it is
    /// repeated until the text appears.
    fn wait(&mut self, text: &str, press: Option<&str>) {
        let start = Instant::now();
        let mut pressed = start;
        while !self.seen.contains(text) {
            if start.elapsed() > Duration::from_secs(180) {
                panic!("{text} does not appear\n{}", self.seen);
            }
            self.read();
            if let Some(keys) = press
                && pressed.elapsed() > Duration::from_secs(3)
            {
                self.press(keys);
                pressed = Instant::now();
            }
        }
        self.bench.say(&format!("console: {text}"));
        self.seen.clear();
    }
}

/// What the learner does before there is a system, and in one that does not end its start.
#[test]
#[ignore = "needs real machines"]
fn a_start_is_repaired_from_its_console() {
    let _turn = with_others();
    let folder = other_folder("start");
    let bench = Bench::open_with(&folder, &mocks(), "broken-start");
    bench.delete_labs();
    if bench.exercise("recover-root")["problems"] == json!(["console"]) {
        return;
    }
    let view = bench.open_exercise("recover-root");
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    let password = bench.app.lab(&id).unwrap().values["keys"]["key"].clone();
    bench.app.press_power(&id, "server").unwrap();
    bench.wait();

    let mut screen = Screen::open(&bench, &view, 0);
    screen.wait("automatically in", None);
    screen.press("e");
    // The line of the kernel is the third one from the end. These are the keys of Emacs.
    let (down, up, end, boot) = ("\x0e", "\x10", "\x05", "\x18");
    screen.press(&down.repeat(40));
    screen.press(&up.repeat(3));
    screen.press(&format!("{end} init=/bin/bash{boot}"));
    screen.wait("entered", Some("echo en''tered\n"));
    screen.press(&format!(
        "mount -o remount,rw / && echo root:{password} | chpasswd && sync && echo chan''ged\n"
    ));
    screen.wait("changed", None);
    drop(screen);
    let attempt = bench.grade("recover-root");
    assert_eq!(attempt["points"], attempt["maximum"], "{attempt}");
    // The learner enters again as always.
    assert_eq!(
        bench.learner(&bench.exercise("recover-root"), "hostname"),
        "server"
    );

    let view = bench.open_exercise("repair-mounts");
    let mut screen = Screen::open(&bench, &view, 0);
    // The rest of the message is not the same in all the versions.
    screen.wait("Control-D", None);
    let password = bench.app.lab(&id).unwrap().values["keys"]["key"].clone();
    screen.press(&format!("{password}\n"));
    screen.wait("entered", Some("echo en''tered\n"));
    screen.press("sed -i '/archive/d' /etc/fstab && sync && echo repai''red\n");
    screen.wait("repaired", None);
    drop(screen);
    let attempt = bench.grade("repair-mounts");
    assert_eq!(attempt["points"], attempt["maximum"], "{attempt}");
    bench.delete_labs();
    assert_nothing_left(&bench.folder);
}

/// What the author of a certification has, and what only the machines of another exercise can show.
#[test]
#[ignore = "needs real machines"]
fn what_an_author_writes_is_tried_and_seen() {
    let _turn = with_others();
    if computer::ENVIRONMENT == "oci" {
        // It has no system for the processor of what Oracle gives for free.
        return;
    }
    let bench = Bench::open_with(&other_folder("author"), &mocks(), "lighthouse");
    bench.delete_labs();
    // Whoever has a paid environment has already accepted what the lab costs.
    bench.open_exercise("automate-beacon");
    let is_right = bench.app.try_all(&mocks(), Some("lighthouse"), |line| {
        bench.say(line);
    });
    assert!(is_right.unwrap());

    let view = bench.open_exercise("automate-beacon");
    let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
    let value = |name: &str| lab.values["tower"][name].clone();
    let by_hand = format!("sudo groupadd {}; sudo touch /etc/by-hand", value("team"));
    bench.learner_in(&view, 1, &by_hand);
    let failed = bench.grade("automate-beacon");
    assert_eq!(failed["points"], 0.0, "{failed}");
    let script = format!(
        "printf 'groupadd {}\\necho {} > /etc/signature\\n' > /srv/setup/setup.sh",
        value("team"),
        value("signature")
    );
    bench.learner_in(&view, 0, &script);
    let passed = bench.grade("automate-beacon");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    // Everything is as the learner left it.
    let view = bench.exercise("automate-beacon");
    assert_eq!(
        bench.learner_in(&view, 1, "ls /etc/by-hand /etc/signature"),
        "/etc/by-hand"
    );

    let view = bench.open_exercise("publish-panel");
    let service = format!(
        "sed 's/8000/{}/; s/setup/panel/' /etc/systemd/system/setup.service | \
         sudo tee /etc/systemd/system/panel.service > /dev/null && \
         sudo systemctl enable --now panel",
        value("panel-port")
    );
    bench.learner_in(&view, 0, &service);
    let passed = bench.grade("publish-panel");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    let page = bench.app.open_page(&lab.id, "control", "panel").unwrap();
    let address = page["address"].as_str().unwrap();
    let port = address.trim_matches(|c: char| !c.is_ascii_digit());
    for _ in 0..3 {
        let start = Instant::now();
        let mut browser = TcpStream::connect(format!("localhost:{port}")).unwrap();
        browser.write_all(b"GET / HTTP/1.0\r\n\r\n").unwrap();
        let mut said = String::new();
        browser.read_to_string(&mut said).unwrap();
        bench.say(&format!("{:?} {said}", start.elapsed()));
        assert!(said.contains(&value("signature")));
    }
    bench.delete_labs();
    assert_nothing_left(&bench.folder);
}

/// Those whose machine does not end its start until it is repaired are tried too, with the others of their
/// certification. Waiting for that start is most of what this takes.
#[test]
#[ignore = "needs real machines"]
fn those_about_the_start_are_tried_too() {
    let _turn = with_others();
    let bench = Bench::open_with(&other_folder("trial"), &mocks(), "broken-start");
    bench.delete_labs();
    // Whoever has a paid environment has already accepted what the lab costs.
    bench.open_exercise("leave-notice");
    let wanted = Some("broken-start");
    let is_right = bench.app.try_all(&mocks(), wanted, |line| bench.say(line));
    assert!(is_right.unwrap());
    assert_nothing_left(&bench.folder);
}

/// An exam that is being done, with real machines.
struct Exam {
    bench: Bench,
    id: i64,
}

impl Exam {
    fn prepare(
        folder: &str,
        certification: &str,
        name: &str,
        changes: &[(&str, &str, &str)],
    ) -> Self {
        let folder = other_folder(folder);
        let catalog = changed_catalog(&folder, changes);
        let bench = Bench::open_with(&folder, &catalog, certification);
        bench.say("prepare");
        let id = bench.app.open_exam(&bench.certification, name, "es", None);
        let exam = Exam {
            id: id.unwrap(),
            bench,
        };
        exam.bench.wait();
        // If it fails, the attempt does not exist anymore.
        let app = &exam.bench.app;
        let before = app.exam(&exam.bench.certification, name, "es").unwrap();
        assert!(before["problem"].is_null(), "{}", before["problem"]);
        assert_eq!(exam.look()["phase"], "ready");
        exam
    }

    fn look(&self) -> Value {
        self.bench.wait();
        let view = self.bench.app.exam_attempt(self.id).unwrap();
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view
    }

    fn begin(&self) -> Value {
        self.bench.say("begin");
        self.bench.app.begin_exam(self.id, false, 0).unwrap();
        self.look()
    }

    fn visit(&self, position: usize) -> Value {
        self.bench.say(&format!("visit {position}"));
        self.bench.app.visit_exam(self.id, position, false).unwrap();
        let view = self.look();
        self.bench.say("there");
        view
    }

    /// Hands it in, and returns the points and the most that they can be of each exercise.
    fn finish(&self) -> Vec<(f64, f64)> {
        self.bench.say("hand in");
        self.bench.app.hand_in(self.id).unwrap();
        let store = &self.bench.app.store;
        while exam::clock(store, self.id).unwrap().is_some() {
            thread::sleep(Duration::from_millis(200));
            let view = self.bench.app.exam_attempt(self.id).unwrap();
            assert!(view["problem"].is_null(), "{}", view["problem"]);
            assert!(self.bench.start.elapsed() < Duration::from_secs(1800));
        }
        self.bench.wait();
        let results = exam::read(store, self.id).unwrap().state.results;
        self.bench.say(&json!(results).to_string());
        let points = results.values();
        points
            .map(|graded| (graded.points, graded.maximum))
            .collect()
    }
}

/// Each exercise has its own machine as it was left, without internet, and the programs that the
/// learner used are known.
#[test]
#[ignore = "needs real machines"]
fn an_exam_from_beginning_to_end() {
    // Without it there are no mock exams.
    if !computer::KEEPS_MEMORY {
        return;
    }
    let _turn = with_others();
    let has_internet = can_have_internet();
    let network = format!("cidr = \"10.30.0.0/24\"\ninternet = {has_internet}");
    let internet = (
        "single-server/labs/server.toml",
        "cidr = \"10.30.0.0/24\"",
        network.as_str(),
    );
    let exam = Exam::prepare("exam", "single-server", "accounts", &[internet]);
    let bench = &exam.bench;
    let view = exam.begin();
    let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
    let value = |name: &str| lab.values["crew"][name].clone();
    let [team, user, number, folder] = ["team", "user", "number", "folder"].map(value);
    let reach =
        "timeout 5 bash -c 'echo > /dev/tcp/1.1.1.1/443' 2>/dev/null && echo yes || echo no";
    assert_eq!(bench.learner(&view, reach), "no");
    bench.learner(&view, &format!("sudo groupadd {team}; echo one > note"));

    let view = exam.visit(1);
    assert_eq!(bench.learner(&view, "cat note 2>/dev/null; echo ."), ".");
    assert_eq!(bench.learner(&view, reach), "no");
    let create = format!("sudo useradd -m -u {number} -G {team} {user}");
    bench.learner(&view, &create);
    // Going back, it goes on where it was, without having been restarted.
    let view = exam.visit(0);
    assert_eq!(bench.learner(&view, "cat note"), "one");
    let view = exam.visit(2);
    let share = format!("sudo install -d -o {user} -g {team} -m 770 {folder}");
    bench.learner(&view, &share);
    assert_eq!(bench.learner(&view, reach), "no");

    let points = exam.finish();
    assert_eq!(points, [(1.0, 1.0), (4.0, 4.0), (1.0, 1.0)]);
    assert_nothing_left(&bench.folder);
}

/// All the exercises happen in the same machine, which is restarted once to grade them.
#[test]
#[ignore = "needs real machines"]
fn an_exam_on_the_same_machine() {
    // Without it there are no mock exams.
    if !computer::KEEPS_MEMORY {
        return;
    }
    let _turn = with_others();
    let shared = (
        "single-server/exams/accounts.toml",
        "feedback = \"full\"",
        "feedback = \"full\"\nshared-machines = true\nreboot = true",
    );
    let exam = Exam::prepare("shared", "single-server", "accounts", &[shared]);
    let bench = &exam.bench;
    let view = exam.begin();
    let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
    let value = |name: &str| lab.values["crew"][name].clone();
    let [team, user, number, folder] = ["team", "user", "number", "folder"].map(value);
    bench.learner(&view, &format!("sudo groupadd {team}"));
    let view = exam.visit(1);
    let create = format!("sudo useradd -m -u {number} -G {team} {user}");
    bench.learner(&view, &create);
    // Without opening the last one.
    let share = format!("sudo install -d -o {user} -g {team} -m 770 {folder}");
    bench.learner(&view, &share);
    let points = exam.finish();
    assert_eq!(points, [(1.0, 1.0), (4.0, 4.0), (1.0, 1.0)]);
    assert_nothing_left(&bench.folder);
}

/// Several machines are kept together when handing it in, and restarted to grade them.
#[test]
#[ignore = "needs real machines"]
fn an_exam_of_several_machines_is_graded_after_a_restart() {
    // Without it there are no mock exams.
    if !computer::KEEPS_MEMORY {
        return;
    }
    let _turn = with_others();
    let tasks = (
        "small-network/exams/network.toml",
        "\"copy-notice\", \"publish-notice\", \"name-server\", \"retire-notice\"]\ncount = 3",
        "\"copy-notice\", \"retire-notice\"]",
    );
    let exam = Exam::prepare("exam-several", "small-network", "network", &[tasks]);
    let bench = &exam.bench;
    let view = exam.begin();
    let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
    let read = read_notice(&lab);
    let copy = format!("sudo mkdir -p /srv/web && {read} | sudo tee /srv/web/notice.txt");
    assert_ne!(bench.learner_in(&view, 1, &copy), "");
    // While the clock is stopped, nobody can work in the machines.
    bench.app.visit_exam(exam.id, 1, false).unwrap();
    let is_held = || bench.app.exam_attempt(exam.id).unwrap()["held"] == true;
    while !is_held() {
        assert!(bench.app.is_busy());
        thread::sleep(Duration::from_millis(20));
    }
    let mut tries = 0;
    while bench.app.is_busy() {
        let before = is_held();
        let inside = bench.learner_in(&view, 1, "sleep 2; echo inside");
        assert!(!before || !is_held() || inside.is_empty());
        tries += usize::from(before);
    }
    assert!(tries > 0);
    // Going back to the start of an exercise only loses what was done in it.
    let view = exam.look();
    bench.learner_in(&view, 1, "sudo systemctl disable --now web");
    bench.app.restart_task(exam.id).unwrap();
    let view = exam.look();
    assert_eq!(
        bench.learner_in(&view, 1, "systemctl is-active web"),
        "active"
    );
    // It is stopped now, but it starts again with the machine.
    bench.learner_in(&view, 1, "sudo systemctl stop web");

    let points = exam.finish();
    assert_eq!(points[0].0, points[0].1);
    assert_eq!(points[1].0, 0.0);
    assert_nothing_left(&bench.folder);
}
