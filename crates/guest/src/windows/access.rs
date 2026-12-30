//! The way in for the learner: an SSH server apart from the one of the machine, which can be part of an
//! exercise. It only listens inside, and the internal channel leads to it.

use std::fs;
use std::io;
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use super::complain;
use super::logon;
use super::native::{Child, Environment};

const HOLD_LIMIT: Duration = Duration::from_secs(60);
/// The server could be starting.
const ATTEMPTS: usize = 20;

#[derive(Default)]
struct State {
    is_open: bool,
    held_until: Option<Instant>,
    server: Option<Child>,
    /// Each one with its number.
    connections: Vec<(u64, TcpStream)>,
    count: u64,
}

pub struct Access {
    folder: PathBuf,
    port: u16,
    state: Mutex<State>,
}

impl Access {
    /// Nothing if the machine has no server for it.
    pub fn new(folder: &Path, port: u16) -> Option<Arc<Self>> {
        if !folder.join("sshd_config").exists() {
            return None;
        }
        let access = Arc::new(Access {
            folder: folder.into(),
            port,
            state: Mutex::default(),
        });
        access.lock().is_open = !access.is_closed();
        let watched = access.clone();
        thread::spawn(move || {
            loop {
                watched.look();
                thread::sleep(Duration::from_secs(1));
            }
        });
        Some(access)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    /// For good, even if the machine starts again.
    fn is_closed(&self) -> bool {
        self.folder.join("closed").exists()
    }

    pub fn change(&self, state: &str) -> io::Result<()> {
        let mut own = self.lock();
        own.is_open = state == "open";
        own.held_until = (state == "held").then(|| Instant::now() + HOLD_LIMIT);
        if state == "closed" {
            fs::write(self.folder.join("closed"), "")?;
        }
        if !own.is_open {
            own.close();
        }
        Ok(())
    }

    pub fn close(&self) {
        self.lock().close();
    }

    /// The server is there while someone can enter.
    fn look(&self) {
        let mut state = self.lock();
        // If nobody opens it again, it does it by itself, unless it has been closed for good.
        let is_over = state.held_until.is_some_and(|until| Instant::now() > until);
        if !state.is_open && is_over && !self.is_closed() {
            state.is_open = true;
        }
        if state.is_open && state.server.as_ref().is_none_or(Child::has_ended) {
            // With what is left of the previous one.
            if let Some(server) = state.server.take() {
                server.end();
            }
            let server = self.folder.join(r"ssh\sshd.exe");
            let settings = self.folder.join("sshd_config");
            let command = format!("\"{}\" -D -f \"{}\"", server.display(), settings.display());
            let folder = self.folder.display().to_string();
            match Child::start(None, &command, &folder, &Environment::own(), None) {
                Ok(server) => state.server = Some(server),
                Err(error) => complain(&error),
            }
        }
    }

    /// Takes a connection to the server, until one of them ends.
    pub fn lead(&self, connection: &TcpStream) -> io::Result<()> {
        let number = {
            let mut state = self.lock();
            if !state.is_open {
                return Ok(());
            }
            let copy = connection.try_clone()?;
            state.count += 1;
            let number = state.count;
            state.connections.push((number, copy));
            number
        };
        // Whoever enters again does it with what they are now, as the groups that they have just been given.
        logon::forget();
        let done = self.join(connection);
        self.lock()
            .connections
            .retain(|(other, _)| *other != number);
        done
    }

    fn join(&self, connection: &TcpStream) -> io::Result<()> {
        let connect = || TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
        let mut server = connect();
        for _ in 0..ATTEMPTS {
            if server.is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(250));
            server = connect();
        }
        let server = server?;
        server.set_nodelay(true)?;
        thread::scope(|scope| {
            scope.spawn(|| copy(&server, connection));
            copy(connection, &server);
        });
        Ok(())
    }
}

/// If one of them fails, both end.
fn copy(mut from: &TcpStream, mut to: &TcpStream) {
    if io::copy(&mut from, &mut to).is_ok() {
        let _ = to.shutdown(Shutdown::Write);
    } else {
        for one in [from, to] {
            let _ = one.shutdown(Shutdown::Both);
        }
    }
}

impl State {
    fn close(&mut self) {
        for (_, connection) in self.connections.drain(..) {
            let _ = connection.shutdown(Shutdown::Both);
        }
        // With everything that the learner has open.
        if let Some(server) = self.server.take() {
            server.end();
        }
    }
}
