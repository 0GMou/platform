//! The cut of internet of an exam, in this computer. It needs an administrator and leaves the
//! computer without internet for a moment, so it only runs when it is asked for:
//! `cargo test --test cut -- --ignored`.
#![cfg(any(windows, target_os = "linux"))]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use common::{Catalog, workspace};
use platform::system::Cut;
#[cfg(windows)]
use platform::system::cut::{OPTION, with};
#[cfg(target_os = "linux")]
use platform::system::nft::{OPTION, with};
use serde_json::{Value, json};

static TURN: Mutex<()> = Mutex::new(());
const WAIT: Duration = Duration::from_secs(3);

/// Cuts it as the application does, but without the question of the system. It also returns how to
/// end the process that does it.
#[cfg(target_os = "linux")]
fn cut() -> (Box<dyn Cut>, impl FnOnce()) {
    let mut command = Command::new("sudo");
    command.args(["--non-interactive", "nft", OPTION]);
    let kill = || {
        let mut kill = Command::new("sudo");
        let killed = kill.args(["pkill", "-9", "-x", "nft"]).status();
        assert!(killed.unwrap().success());
    };
    (with(command).unwrap(), kill)
}

#[cfg(windows)]
fn cut() -> (Box<dyn Cut>, impl FnOnce()) {
    let mut helper = None;
    let cut = with(|port, secret| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_platform"));
        command.args([OPTION, &port.to_string(), secret]);
        helper = Some(command.spawn()?);
        Ok(())
    });
    let mut helper: Child = helper.unwrap();
    let kill = move || {
        helper.kill().unwrap();
        helper.wait().unwrap();
    };
    (cut.unwrap(), kill)
}

fn reaches(address: &SocketAddr) -> bool {
    TcpStream::connect_timeout(address, WAIT).is_ok()
}

fn wait_until(is_ready: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_ready() {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(50));
    }
}

fn outside() -> SocketAddr {
    let mut addresses = "github.com:80".to_socket_addrs().unwrap();
    addresses.find(SocketAddr::is_ipv4).unwrap()
}

#[test]
#[ignore = "it leaves the computer without internet"]
fn internet_comes_back_however_the_cut_ends() {
    // One test at a time.
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    let outside = outside();
    assert!(reaches(&outside));
    let inside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let inside = inside
        .local_addr()
        .map(|address| (inside, address))
        .unwrap();
    // One that was already open does not go on either.
    let mut open = TcpStream::connect(outside).unwrap();
    open.set_read_timeout(Some(WAIT)).unwrap();

    let (first, kill) = cut();
    assert!(first.is_on());
    assert!(!reaches(&outside));
    assert!(reaches(&inside.1));
    let _ = open.write_all(b"HEAD / HTTP/1.0\r\n\r\n");
    assert!(!open.read(&mut [0]).is_ok_and(|read| read > 0));

    // As when the system ends it, or the learner does.
    kill();
    wait_until(|| !first.is_on());
    assert!(reaches(&outside));

    let (second, _) = cut();
    assert!(!reaches(&outside));
    drop(second);
    wait_until(|| reaches(&outside));
}

/// The whole application, as the learner runs it, with the requests of its page.
struct Running {
    process: Child,
    host: String,
    session: String,
}

impl Running {
    fn ask(&self, method: &str, path: &str, body: &Value) -> Value {
        let Self { host, session, .. } = self;
        let port = host.rsplit(':').next().unwrap();
        let body = body.to_string();
        let mut stream = TcpStream::connect(host).unwrap();
        write!(
            stream,
            "{method} /api/{path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
             Cookie: platform-session-{port}={session}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{path}: {answer}");
        let (_, content) = answer.split_once("\r\n\r\n").unwrap();
        serde_json::from_str(content).unwrap()
    }
}

/// The helper starts as the system starts it. An administrator who is not asked gets no window.
#[test]
#[ignore = "it leaves the computer without internet"]
fn internet_comes_back_if_the_application_is_killed_in_an_exam() {
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    let outside = outside();
    let folder = workspace("cut");
    let catalog = Catalog::serve(&folder);
    let exam = "certifications/reading-room/exams/general.toml";
    let cut = "timer = \"floating\"\ninternet = \"computer-offline\"";
    catalog.publish(exam, "timer = \"page\"", cut);
    let mut process = Command::new(env!("CARGO_BIN_EXE_platform"))
        .args(["--no-browser", "--folder"])
        .arg(folder.join("app"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    let mut output = BufReader::new(process.stdout.take().unwrap());
    output.read_line(&mut address).unwrap();
    let address = address.trim().strip_prefix("http://").unwrap();
    let (host, session) = address.split_once("/?session=").unwrap();
    let (host, session) = (host.to_string(), session.to_string());
    let mut app = Running {
        process,
        host,
        session,
    };
    let key = catalog.key("reading-room");
    app.ask("POST", "catalogs", &json!({ "address": catalog.address }));
    app.ask("POST", &format!("certifications/{key}/install"), &json!({}));
    let is_installed = || {
        let certifications = app.ask("GET", "certifications", &json!({}));
        let mut certifications = certifications.as_array().unwrap().iter();
        certifications.any(|one| one["key"] == key && one["busy"] == false)
    };
    wait_until(is_installed);
    let prepared = app.ask(
        "POST",
        &format!("certifications/{key}/exams/general"),
        &json!({}),
    );
    let start = format!("attempts/{}/start", prepared["id"]);
    let view = app.ask("POST", &start, &json!({ "whole-computer": true }));
    assert_eq!(view["cut"]["on"], true);
    assert!(!reaches(&outside));

    app.process.kill().unwrap();
    let _ = app.process.wait();
    wait_until(|| reaches(&outside));
}
