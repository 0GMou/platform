//! What happens when the application is killed and the system takes a while to release its lock.

mod common;

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::workspace;
use platform::backup;
use platform::paths::{DATA, Paths};
use platform::store::Store;
use serde_json::json;

/// Longer than the pauses between attempts.
const A_WHILE: Duration = Duration::from_millis(700);
/// Nobody is there: the port is never given to a program.
const OLD: &str = "http://127.0.0.1:1/?session=old";

fn run(folder: &Path, option: &str) -> Child {
    Command::new(env!("CARGO_BIN_EXE_platform"))
        .args([option, "--folder"])
        .arg(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

/// The folder as a killed run leaves it, while the system still keeps its lock.
fn killed(test: &str) -> (PathBuf, File) {
    let folder = workspace(test);
    Paths::create(&folder).unwrap();
    fs::write(folder.join("address"), OLD).unwrap();
    let lock = File::create(folder.join("lock")).unwrap();
    lock.try_lock().unwrap();
    (folder, lock)
}

fn record(folder: &Path) -> String {
    fs::read_to_string(folder.join("guard")).unwrap_or_default()
}

fn wait_for(folder: &Path, text: &str) {
    let start = Instant::now();
    while !record(folder).contains(text) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{}",
            record(folder)
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_guard_waits_until_the_lock_is_released() {
    let (folder, lock) = killed("guard-waits");
    let mut guard = run(&folder, "--guard");
    wait_for(&folder, "waiting for the application");
    drop(guard.stdin.take());
    wait_for(&folder, "waiting for the lock");
    thread::sleep(A_WHILE);
    assert!(guard.try_wait().unwrap().is_none());
    assert!(folder.join("address").exists());
    drop(lock);
    guard.wait().unwrap();
    assert!(!folder.join("address").exists());
    assert!(record(&folder).starts_with("done"), "{}", record(&folder));
}

#[test]
fn an_address_that_could_not_be_read_is_not_that_of_a_new_run() {
    let (folder, lock) = killed("guard-address");
    let taken = common::take(&folder.join("address"));
    let mut guard = run(&folder, "--guard");
    wait_for(&folder, "waiting for the application");
    drop(taken);
    drop(guard.stdin.take());
    wait_for(&folder, "waiting for the lock");
    thread::sleep(A_WHILE);
    assert!(guard.try_wait().unwrap().is_none(), "{}", record(&folder));
    drop(lock);
    guard.wait().unwrap();
    assert!(record(&folder).starts_with("done"), "{}", record(&folder));
}

#[test]
fn the_guard_leaves_it_to_a_new_run() {
    let (folder, _lock) = killed("guard-leaves");
    let mut guard = run(&folder, "--guard");
    wait_for(&folder, "waiting for the application");
    drop(guard.stdin.take());
    wait_for(&folder, "waiting for the lock");
    fs::write(folder.join("address"), "http://127.0.0.1:1/?session=new").unwrap();
    guard.wait().unwrap();
    assert!(folder.join("address").exists());
    assert!(
        record(&folder).contains("opened again"),
        "{}",
        record(&folder)
    );
}

#[test]
fn opening_it_again_does_not_lead_to_the_killed_run() {
    let (folder, lock) = killed("guard-reopen");
    let mut program = run(&folder, "--no-browser");
    thread::sleep(A_WHILE);
    drop(lock);
    let mut address = String::new();
    let mut output = BufReader::new(program.stdout.take().unwrap());
    output.read_line(&mut address).unwrap();
    let is_open = program.try_wait().unwrap().is_none();
    program.kill().unwrap();
    program.wait().unwrap();
    assert!(is_open);
    assert!(address.starts_with("http://127.0.0.1:"), "{address}");
    assert_ne!(address.trim(), OLD);
}

fn is_done(folder: &Path, option: &str) -> bool {
    run(folder, option).wait().unwrap().success()
}

#[test]
fn another_run_can_close_the_open_one() {
    let folder = workspace("close");
    // Without anything open there is nothing to do.
    assert!(is_done(&folder, "--close"));
    let mut program = run(&folder, "--no-browser");
    let mut address = String::new();
    let mut output = BufReader::new(program.stdout.take().unwrap());
    output.read_line(&mut address).unwrap();
    let paths = Paths::create(&folder).unwrap();
    let store = Store::open(&paths.data.join(DATA)).unwrap();
    store
        .set_setting("memory-reserve-mib", &json!(777))
        .unwrap();
    drop(store);
    assert!(is_done(&folder, "--close"));
    assert!(program.wait().unwrap().success());
    let last = backup::read(&paths, backup::list(&paths).unwrap()[0]).unwrap();
    assert!(last["tables"]["settings"].to_string().contains("777"));
    assert!(!folder.join("close").exists() && !folder.join("address").exists());
}

#[test]
fn erasing_does_not_forget_the_trials_that_it_cannot_look_at() {
    let folder = workspace("erase-trials");
    let trials = folder.join("trials");
    Paths::create(&folder).unwrap();
    Paths::create(&trials).unwrap();
    let taken = common::take(&trials.join("folder"));
    assert!(!is_done(&folder, "--erase"));
    assert!(folder.join("data").exists());
    drop(taken);
    assert!(is_done(&folder, "--erase"));
    assert!(!folder.exists());
    // It can also be something of the learner.
    Paths::create(&folder).unwrap();
    fs::write(&trials, "").unwrap();
    assert!(is_done(&folder, "--erase"));
    assert!(trials.exists());
}

#[test]
fn erasing_deletes_what_the_application_made_and_nothing_else() {
    let folder = workspace("erase-guard");
    let own = folder.join("of the learner");
    fs::write(&own, "").unwrap();
    assert!(is_done(&folder, "--erase"));
    let left: Vec<_> = fs::read_dir(&folder).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "{left:?}");
    fs::remove_file(own).unwrap();
    assert!(is_done(&folder, "--erase"));
    assert!(!folder.exists());
    assert!(is_done(&folder, "--erase"));
    assert!(!folder.exists());
}
