//! The labs in this computer, with real machines. It needs Hyper-V, so it only runs when it
//! is asked for: `cargo test --test hyperv -- --ignored --nocapture`.
#![cfg(windows)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::error::Code;
use platform::paths::key;
use serde_json::Value;

struct Bench {
    folder: PathBuf,
    app: Arc<App>,
    certification: String,
    start: Instant,
}

/// Where the images stay from one run to the next. Each test works in a folder next to it.
fn folder() -> PathBuf {
    let own = || Path::new(env!("CARGO_MANIFEST_DIR")).join("target/hyperv");
    env::var_os("TEST_FOLDER").map_or_else(own, PathBuf::from)
}

impl Bench {
    fn open(folder: &Path) -> Self {
        let app = App::open(folder).unwrap();
        let catalog = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("mocks");
        let address = catalog.to_str().unwrap().to_string();
        let bench = Bench {
            folder: folder.to_path_buf(),
            app,
            certification: key(&[&address, "single-server"]),
            start: Instant::now(),
        };
        let _ = bench.app.link(&address);
        bench.app.refresh().unwrap();
        bench.wait();
        bench.app.install(&bench.certification).unwrap();
        bench.wait();
        bench
    }

    fn delete_labs(&self) {
        for lab in self.labs() {
            self.app.delete_lab(lab["id"].as_str().unwrap()).unwrap();
        }
        self.wait();
    }

    fn say(&self, text: &str) {
        println!("{:7.1} s  {text}", self.start.elapsed().as_secs_f64());
    }

    /// Waits until everything has ended, and shows the parts of the work.
    fn wait(&self) {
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

    fn labs(&self) -> Vec<Value> {
        self.app.labs().unwrap()["labs"].as_array().unwrap().clone()
    }

    fn exercise(&self, id: &str) -> Value {
        let view = self.app.exercise(&self.certification, id, "es").unwrap();
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view
    }

    fn open_exercise(&self, id: &str) -> Value {
        self.repeat(id, None)
    }

    fn repeat(&self, id: &str, attempt: Option<i64>) -> Value {
        self.say(&format!("open {id}"));
        self.app
            .open_exercise(&self.certification, id, "es", attempt)
            .unwrap();
        self.wait();
        self.exercise(id)
    }

    /// Runs something as the learner would, from its own terminal.
    fn learner(&self, exercise: &Value, command: &str) -> String {
        let access = exercise["lab"]["machines"][0]["access"].as_str().unwrap();
        let settings = access.split('"').nth(1).unwrap();
        let output = Command::new(r"C:\Windows\System32\OpenSSH\ssh.exe")
            .args(["-F", settings, "server", command])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let errors = String::from_utf8_lossy(&output.stderr).trim().to_string();
        self.say(&format!("$ {command}\n{text}{errors}"));
        text
    }

    fn grade(&self, id: &str) -> Value {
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

fn powershell(script: &str) -> String {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// What a folder has in Hyper-V, and its files. The other tests can be running.
fn assert_nothing_left(folder: &Path) {
    assert_eq!(in_hyperv(folder), "");
    assert_eq!(files_left(folder), 0);
    assert_eq!(without_record(), Vec::<String>::new());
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
    let found = powershell("(Get-VM).Name; (Get-VMSwitch).Name");
    known.extend(records());
    let ours = found.lines().filter_map(|name| {
        let id = name.strip_prefix("learning-platform-")?.split('-').next()?;
        (!known.iter().any(|known| known == id)).then(|| name.to_string())
    });
    ours.collect()
}

fn files_left(folder: &Path) -> usize {
    let count = |name: &str| fs::read_dir(folder.join(name)).map_or(0, Iterator::count);
    count("labs") + count("staging")
}

#[test]
#[ignore = "needs Hyper-V"]
fn an_exercise_from_beginning_to_end() {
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
    // The system does not always give the disks the same names.
    let find = "lsblk -dnpo NAME,TYPE,SIZE | awk '$2 == \"disk\" && $3 == \"1G\" { print $1 }'";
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

fn lab_team(bench: &Bench, view: &Value) -> String {
    let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
    lab.values["crew"]["team"].clone()
}

#[test]
#[ignore = "needs Hyper-V"]
fn the_life_of_a_lab() {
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
    assert_eq!(power("saved"), "saved");
    assert_eq!(power("on"), "on");
    assert_eq!(boot(&view), running);
    assert_eq!(power("off"), "off");
    assert_eq!(power("on"), "on");
    let again = boot(&view);
    assert_ne!(again, running);
    assert_eq!(power("restart"), "on");
    assert_ne!(boot(&view), again);
    assert_eq!(bench.learner(&view, "cat note"), "one");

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
    assert_eq!(power("saved"), "saved");
    assert_eq!(power("off"), "off");
    assert_eq!(power("on"), "on");
    assert_eq!(bench.learner(&view, "cat note"), "three");

    // Starting again takes back what was done.
    bench.grade("create-user");
    let view = bench.open_exercise("create-user");
    assert_eq!(bench.learner(&view, "cat note 2>/dev/null; echo ."), ".");
    assert_eq!(view["attempt"]["statement"], statement);

    // The image is in use.
    let images = bench.app.labs().unwrap()["images"].clone();
    let image = images[0]["id"].as_str().unwrap();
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
    let name = format!(
        "learning-platform-{}-server",
        view["lab"]["id"].as_str().unwrap()
    );
    powershell(&format!(
        "Stop-VM {name} -TurnOff -Force; Remove-VM {name} -Force"
    ));
    let view = bench.exercise("create-user");
    assert_eq!(view["lab"]["machines"][0]["power"], "missing");
    bench.delete_labs();

    // Cancelled halfway.
    for wait in [500, 2500, 5000, 9000] {
        bench
            .app
            .open_exercise(&bench.certification, "create-user", "es", None)
            .unwrap();
        thread::sleep(Duration::from_millis(wait));
        let labs = bench.labs();
        bench.say(&format!("cancel during {}", labs[0]["stage"]));
        bench.app.cancel(labs[0]["place"].as_str().unwrap());
        bench.wait();
        assert_eq!(files_left(&folder), 0);
    }
    assert_nothing_left(&folder);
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
    let other = folder().parent().unwrap().join(format!("hyperv-{name}"));
    fs::create_dir_all(other.join("images")).unwrap();
    for image in fs::read_dir(folder().join("images")).unwrap().flatten() {
        let target = other.join("images").join(image.file_name());
        if !target.exists() {
            fs::hard_link(image.path(), target).unwrap();
        }
    }
    other
}

/// The machines of a folder and how they are.
fn in_hyperv(folder: &Path) -> String {
    powershell(&format!(
        "Get-VM | Where-Object Path -like '{}\\*' | ForEach-Object {{ \"$($_.State)\" }}",
        folder.display()
    ))
}

/// The application as a program, to close it by force.
struct Program {
    process: Child,
    port: String,
    session: String,
    /// Address of the exercise in which it works.
    exercise: String,
}

impl Program {
    fn start(folder: &Path, certification: &str) -> Self {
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
        let (host, session) = address.trim().split_once("/?session=").unwrap();
        Program {
            process,
            port: host.rsplit_once(':').unwrap().1.to_string(),
            session: session.to_string(),
            exercise: format!("certifications/{certification}/exercises/create-user"),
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
             Cookie: session={}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.session,
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let body = answer.split_once("\r\n\r\n").unwrap().1;
        serde_json::from_str(body).unwrap_or_else(|_| panic!("{answer}"))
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
            let id = self.process.id().to_string();
            let mut kill = Command::new("taskkill");
            let kill = kill.args(["/F", "/T", "/PID", &id]);
            // Some of them end by themselves meanwhile, and it says so.
            kill.output().unwrap();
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
#[ignore = "needs Hyper-V"]
fn a_forced_close_leaves_nothing() {
    let lines = 8;
    thread::scope(|scope| {
        for line in 0..lines {
            scope.spawn(move || {
                let folder = other_folder(&format!("close-{line}"));
                let bench = Bench::open(&folder);
                bench.delete_labs();
                let certification = bench.certification.clone();
                drop(bench);
                for round in 0..4 {
                    let wait = 300 + 450 * (lines * round + line);
                    close_by_force(&folder, &certification, wait, line % 2 == 0);
                }
                assert_nothing_left(&folder);
            });
        }
    });
}

fn close_by_force(folder: &Path, certification: &str, wait: u64, guarded: bool) {
    let mut program = Program::start(folder, certification);
    program.ask("POST", &program.exercise);
    while files_left(folder) == 0 {
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(wait));
    let view = program.view();
    assert!(view["problem"].is_null(), "{}", view["problem"]);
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
            assert!(start.elapsed() < Duration::from_secs(90), "{wait} {stage}");
            thread::sleep(Duration::from_millis(500));
        }
    }
    let by_guard = start.elapsed().as_secs_f64();
    if guarded {
        assert!(["", "Saved"].contains(&in_hyperv(folder).as_str()));
    }
    let program = Program::start(folder, certification);
    program.wait();
    let labs = program.ask("GET", "labs")["labs"].clone();
    let labs = labs.as_array().unwrap();
    let states = in_hyperv(folder);
    println!(
        "{wait:6} ms, guard: {guarded:5}, during {stage}: {} labs [{states}] in {by_guard:.1} + {:.1} s",
        labs.len(),
        start.elapsed().as_secs_f64() - by_guard
    );
    // Either there is nothing, or the lab was already complete.
    match labs.first() {
        None => {
            assert_eq!(states, "");
            assert_eq!(files_left(folder), 0);
        }
        Some(lab) => {
            assert_eq!(lab["complete"], true);
            assert_eq!(states.lines().count(), 1);
            program.ask("DELETE", &format!("labs/{}", lab["id"].as_str().unwrap()));
            program.wait();
            assert_eq!(in_hyperv(folder), "");
            assert_eq!(files_left(folder), 0);
        }
    }
    program.close();
}

/// Closed by force while something happens to a lab that is complete, it can be used afterwards.
#[test]
#[ignore = "needs Hyper-V"]
fn a_complete_lab_survives_a_forced_close() {
    let operations = ["again", "point", "stop", "delete"];
    thread::scope(|scope| {
        for name in operations {
            scope.spawn(move || {
                let folder = other_folder(&format!("complete-{name}"));
                let bench = Bench::open(&folder);
                bench.delete_labs();
                let certification = &bench.certification.clone();
                drop(bench);
                for wait in [100, 700, 1500] {
                    let mut program = Program::start(&folder, certification);
                    program.wait();
                    if program.view()["attempt"].is_null() {
                        program.ask("POST", &program.exercise);
                        program.wait();
                    }
                    let lab = program.view()["lab"].clone();
                    let lab = format!("labs/{}", lab["id"].as_str().unwrap());
                    let (method, path, body) = match name {
                        "again" => ("POST", program.exercise.clone(), "{}"),
                        "point" => ("POST", format!("{lab}/points"), r#"{"title":"One"}"#),
                        "stop" => ("POST", format!("{lab}/power"), r#"{"power":"off"}"#),
                        _ => ("DELETE", lab, "{}"),
                    };
                    program.send(method, &path, body);
                    thread::sleep(Duration::from_millis(wait));
                    let stage = program.view()["stage"]["name"].clone();
                    program.kill(false);

                    let program = Program::start(&folder, certification);
                    program.wait();
                    let view = program.view();
                    println!(
                        "{wait:6} ms, {name} during {stage}: lab {}",
                        !view["lab"].is_null()
                    );
                    if name == "delete" {
                        assert_eq!(view["lab"], Value::Null);
                        assert_eq!(files_left(&folder), 0);
                        assert_eq!(in_hyperv(&folder), "");
                    } else {
                        // It can be graded as it is, unless it was between two attempts.
                        let id = view["lab"]["id"].as_str().unwrap();
                        if !view["attempt"].is_null() {
                            program.ask("POST", &format!("labs/{id}/grade"));
                            program.wait();
                            let view = program.view();
                            assert!(view["problem"].is_null(), "{}", view["problem"]);
                            assert_eq!(view["attempt"]["points"], 0.0);
                        }
                        program.ask("POST", &program.exercise);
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
