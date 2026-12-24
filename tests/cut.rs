//! The cut of internet of an exam, in this computer. It needs an administrator and leaves the
//! computer without internet for a moment, so it only runs when it is asked for:
//! `cargo test --test cut -- --ignored`.
#![cfg(windows)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use platform::system::Cut;
use platform::system::cut::{OPTION, with};

const WAIT: Duration = Duration::from_secs(3);

/// Cuts it as the application does, but without the question of Windows.
fn cut() -> (Box<dyn Cut>, Child) {
    let mut helper = None;
    let cut = with(|port, secret| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_platform"));
        command.args([OPTION, &port.to_string(), secret]);
        helper = Some(command.spawn()?);
        Ok(())
    });
    (cut.unwrap(), helper.unwrap())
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

#[test]
#[ignore = "it leaves the computer without internet"]
fn internet_comes_back_however_the_cut_ends() {
    let mut addresses = "github.com:80".to_socket_addrs().unwrap();
    let outside = addresses.find(SocketAddr::is_ipv4).unwrap();
    assert!(reaches(&outside));
    let inside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let inside = inside
        .local_addr()
        .map(|address| (inside, address))
        .unwrap();
    // One that was already open does not go on either.
    let mut open = TcpStream::connect(outside).unwrap();
    open.set_read_timeout(Some(WAIT)).unwrap();

    let (first, mut helper) = cut();
    assert!(first.is_on());
    assert!(!reaches(&outside));
    assert!(reaches(&inside.1));
    let _ = open.write_all(b"HEAD / HTTP/1.0\r\n\r\n");
    assert!(!open.read(&mut [0]).is_ok_and(|read| read > 0));

    // As when Windows ends it, or the learner does.
    helper.kill().unwrap();
    wait_until(|| !first.is_on());
    assert!(reaches(&outside));

    let (second, mut helper) = cut();
    assert!(!reaches(&outside));
    drop(second);
    assert!(helper.wait().unwrap().success());
    assert!(reaches(&outside));
}
