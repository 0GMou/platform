//! A whole exercise in this computer, with a real machine. It needs Hyper-V, so it only runs when it
//! is asked for: `cargo test --test hyperv -- --ignored --nocapture`.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::paths::key;
use serde_json::Value;

struct Bench {
    app: Arc<App>,
    certification: String,
    start: Instant,
}

/// The images stay from one run to the next.
fn folder() -> PathBuf {
    let own = || Path::new(env!("CARGO_MANIFEST_DIR")).join("target/hyperv");
    env::var_os("TEST_FOLDER").map_or_else(own, PathBuf::from)
}

impl Bench {
    fn open() -> Self {
        let app = App::open(&folder()).unwrap();
        let catalog = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("mocks");
        let address = catalog.to_str().unwrap().to_string();
        let bench = Bench {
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
        self.say(&format!("open {id}"));
        self.app
            .open_exercise(&self.certification, id, "es", None)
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

/// Everything in Hyper-V, and the files of the labs.
fn left() -> String {
    let script = "(Get-VM).Name; (Get-VMSwitch).Name";
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .output()
        .unwrap();
    let files = fs::read_dir(folder().join("labs")).map_or(0, Iterator::count);
    format!("{}{files} labs", String::from_utf8_lossy(&output.stdout))
}

#[test]
#[ignore = "needs Hyper-V"]
fn an_exercise_from_beginning_to_end() {
    let bench = Bench::open();
    bench.delete_labs();
    let before = left();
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
    let solve = format!(
        "sudo mkfs.ext4 -q /dev/sdb && sudo mkdir -p /srv/{0} && echo \"UUID=$(sudo blkid -s UUID -o value /dev/sdb) /srv/{0} ext4 defaults 0 2\" | sudo tee -a /etc/fstab && sudo mount -a",
        lab_team(&bench, &view)
    );
    bench.learner(&view, "lsblk; id; uptime; ip -brief address");
    bench.learner(&view, &solve);
    let attempt = bench.grade("mount-disk");
    assert_eq!(attempt["points"], attempt["maximum"], "{attempt}");

    bench.delete_labs();
    bench.say("deleted");
    assert_eq!(before, left());
}

fn lab_team(bench: &Bench, view: &Value) -> String {
    let lab = bench.app.lab(view["lab"]["id"].as_str().unwrap()).unwrap();
    lab.values["crew"]["team"].clone()
}
