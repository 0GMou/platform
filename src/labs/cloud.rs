//! What the labs in a cloud have in common, whichever it is: how a machine prepares itself, and the way
//! to it, by SSH to an address that only the learner can reach.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};

use super::lab::{self, host, mark, written_hardware};
use super::provider::{NewMachine, Outside, Stream};
use super::{agent, keys, seed};
use crate::client::{self, Trust};
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, read};

/// What each machine does first.
const FIRST: &str = include_str!("../../guest/cloud.py");
/// The most that all the clouds admit for it.
const FIRST_LIMIT: usize = 16 * 1024;
/// Extension of the file with the address of a machine.
const ADDRESS: &str = "address";
/// Time without the application after which a machine turns itself off.
pub const LEASE: Duration = Duration::from_secs(30 * 60);
/// Time that a cloud can take to show everywhere what it has just made.
pub const SETTLING: Duration = Duration::from_secs(60);
const TASK_LIMIT: Duration = Duration::from_secs(20 * 60);
/// Each time it waits longer to ask again, up to the last one.
const FIRST_PAUSE: Duration = Duration::from_millis(250);
const PAUSE: Duration = Duration::from_secs(2);
const PATIENCE_TO_CONNECT: Duration = Duration::from_secs(5);
/// How often it looks, at most, whether the learner is in another place.
const LOOK: Duration = Duration::from_secs(30);
/// Who tells the address with which the learner goes out.
const MIRROR: &str = "https://checkip.amazonaws.com/";
/// The one that is said to something that only behaves like a cloud.
pub const SIMULATED_ADDRESS: &str = "203.0.113.1";
/// The machine changes these for the ones that the cloud has given it.
pub const OUTSIDE: Outside = Outside {
    address: [192, 0, 2, 1],
    size: 32,
    router: [192, 0, 2, 2],
    names: [[9, 9, 9, 9], [1, 1, 1, 1]],
};

/// Start of the names of a lab, by the name of something of it.
pub fn prefix(name: &str) -> String {
    let id = name.strip_prefix(&mark()).unwrap_or(name);
    format!("{}{}-", mark(), id.split('-').next().unwrap_or_default())
}

fn wait(pause: &mut Duration) {
    thread::sleep(*pause);
    *pause = (*pause * 2).min(PAUSE);
}

/// Asks again until something is as it should. What it says meanwhile is how it is now.
pub fn until(look: impl Fn() -> Result<std::result::Result<(), String>>) -> Result<()> {
    let (start, mut pause) = (Instant::now(), FIRST_PAUSE);
    loop {
        match look()? {
            Ok(()) => return Ok(()),
            Err(now) if start.elapsed() > TASK_LIMIT => return Err(Error::new(Code::Cloud, now)),
            Err(_) => wait(&mut pause),
        }
    }
}

/// Asks for something again while it is refused only because something else has not ended.
pub fn insist<T>(ask: impl Fn() -> Result<T>, is_occupied: impl Fn(&Error) -> bool) -> Result<T> {
    insist_for(TASK_LIMIT, ask, is_occupied)
}

/// The same, for a while.
pub fn insist_for<T>(
    limit: Duration,
    ask: impl Fn() -> Result<T>,
    is_occupied: impl Fn(&Error) -> bool,
) -> Result<T> {
    let (start, mut pause) = (Instant::now(), FIRST_PAUSE);
    loop {
        match ask() {
            Err(error) if is_occupied(&error) && start.elapsed() < limit => {
                wait(&mut pause);
            }
            result => return result,
        }
    }
}

/// The address with which the learner goes out to the internet.
pub fn own_address() -> Result<String> {
    let unreachable = |error| Error::new(Code::Unreachable, format!("{MIRROR}: {error}"));
    let answer = client::agent(&Trust::System, Duration::from_secs(20))
        .get(MIRROR)
        .call();
    let said = answer.and_then(|mut answer| answer.body_mut().read_to_string());
    let said = said.map_err(unreachable)?;
    let address: std::result::Result<std::net::Ipv4Addr, _> = said.trim().parse();
    let address = address.map_err(|error| Error::new(Code::Unreachable, error))?;
    Ok(address.to_string())
}

/// What a machine runs first, which takes to it what the others read from a disc. `cards` is how it asks
/// its cloud what it has.
pub fn first(new: &NewMachine, cards: &str) -> Result<String> {
    let files = new.files.iter();
    let files = files.map(|(name, content)| (name.to_string(), json!(STANDARD.encode(content))));
    let files: serde_json::Map<_, _> = files.collect();
    let addresses = new.cards.iter();
    let addresses = addresses.map(|card| {
        (
            host(card.address).to_string(),
            json!(written_hardware(card.hardware)),
        )
    });
    let addresses: serde_json::Map<_, _> = addresses.collect();
    let script = FIRST
        .replace("@cards@", cards.trim_end())
        .replace("@files@", &Value::Object(files).to_string())
        .replace("@addresses@", &Value::Object(addresses).to_string())
        .replace("@agent@", &agent::unit())
        .replace(
            "@access@",
            &written_hardware(new.internet.unwrap_or(seed::ENTRANCE)),
        );
    let mut packed = GzEncoder::new(Vec::new(), Compression::best());
    // The first line makes it run before anything else is done with the machine.
    packed.write_all(b"#cloud-boothook\n")?;
    packed.write_all(script.as_bytes())?;
    let packed = packed.finish()?;
    if packed.len() > FIRST_LIMIT {
        return Err(Error::new(Code::Cloud, format!("{} bytes", packed.len())));
    }
    Ok(STANDARD.encode(packed))
}

type Answering = Arc<Mutex<BTreeSet<String>>>;

/// The way from this computer to the machines of a cloud.
pub struct Way {
    environment: &'static str,
    root: PathBuf,
    labs: PathBuf,
    program: PathBuf,
    looked: Mutex<Option<Instant>>,
    /// Machines that answered the last time that something was said to them.
    answering: Answering,
}

impl Way {
    pub fn new(environment: &'static str, paths: &Paths, program: PathBuf) -> Self {
        Way {
            environment,
            root: paths.data.parent().unwrap_or(&paths.data).to_path_buf(),
            labs: paths.labs.clone(),
            program,
            looked: Mutex::default(),
            answering: Answering::default(),
        }
    }

    pub fn folder_of(&self, name: &str) -> Result<PathBuf> {
        lab::folder_of(&self.labs, name)
    }

    fn address_file(&self, machine: &str) -> Result<PathBuf> {
        Ok(self
            .folder_of(machine)?
            .join(format!("{machine}.{ADDRESS}")))
    }

    pub fn write_address(&self, machine: &str, address: &str) -> Result<()> {
        let file = self.address_file(machine)?;
        Ok(crate::paths::write_whole(&file, address.as_bytes())?)
    }

    /// Without it, nobody knows how to reach the machine.
    pub fn has_address(&self, machine: &str) -> bool {
        let address = self.address_of(machine);
        !address.is_err_and(|error| error.code == Code::NoAnswer)
    }

    pub fn forget_address(&self, machine: &str) -> Result<()> {
        match fs::remove_file(self.address_file(machine)?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// It fails in another way if it cannot be read now: whoever does not answer is turned off without asking.
    fn address_of(&self, machine: &str) -> Result<String> {
        let address = match read(&self.address_file(machine)?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            address => address.unwrap_or_default(),
        };
        match String::from_utf8(address) {
            Ok(address) if !address.is_empty() => Ok(address),
            _ => Err(Error::new(Code::NoAnswer, machine)),
        }
    }

    /// Goes to a port of a machine. `admit` opens the way again for the address that the learner has
    /// now, if it had another one.
    pub fn reach(
        &self,
        machine: &str,
        port: u32,
        admit: impl FnOnce() -> Result<()>,
    ) -> Result<TcpStream> {
        let silent = |error: &dyn std::fmt::Display| {
            Error::new(Code::NoAnswer, format!("{machine}: {error}"))
        };
        let address = format!("{}:{port}", self.address_of(machine)?);
        let address: SocketAddr = address.parse().map_err(|error| silent(&error))?;
        TcpStream::connect_timeout(&address, PATIENCE_TO_CONNECT).map_err(|error| {
            // Nobody says no: the way is closed for this address.
            if error.kind() == io::ErrorKind::TimedOut && self.is_time_to_look() {
                let _ = admit();
            }
            silent(&error)
        })
    }

    fn is_time_to_look(&self) -> bool {
        let mut looked = self
            .looked
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if looked.is_some_and(|looked| looked.elapsed() < LOOK) {
            return false;
        }
        *looked = Some(Instant::now());
        true
    }

    /// Takes the terminal of the learner to a port of a machine, until one of them ends.
    pub fn enter(
        &self,
        machine: &str,
        port: u32,
        admit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let stream = self.reach(machine, port, admit)?;
        Ok(join(stream, io::stdin(), &mut io::stdout().lock())?)
    }

    /// Command that does it.
    pub fn command(&self, machine: &str, port: u32) -> String {
        super::enter_command(&self.program, &self.root, self.environment, machine, port)
    }

    /// Talks with the program of the application in a machine.
    pub fn connect(
        &self,
        name: &str,
        port: u32,
        wait: Duration,
        admit: impl FnOnce() -> Result<()>,
    ) -> Result<Box<dyn Stream>> {
        // The tool of SSH does not say why it does not enter. But whoever opens many connections
        // without entering by them is left out for a while by the machine itself.
        let is_known = answers(&self.answering).contains(name);
        if !is_known {
            drop(self.reach(name, port, admit)?);
        }
        let folder = self.folder_of(name)?;
        let option = |name: &str, value: &Path| format!("{name}=\"{}\"", keys::written(value));
        let mut command = Command::new(keys::client());
        command
            .args(["-T", "-F", if cfg!(windows) { "NUL" } else { "/dev/null" }])
            .args(["-p", &port.to_string()])
            .args(["-o", &option("IdentityFile", &folder.join("learner"))])
            .args([
                "-o",
                &option("UserKnownHostsFile", &folder.join("known_hosts")),
            ])
            .args(["-o", "HostKeyAlias=lab", "-o", "StrictHostKeyChecking=yes"])
            .args(["-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes"])
            .args(["-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15"])
            .arg(format!("root@{}", self.address_of(name)?))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, super::hyperv::AHEAD);
        let missing = |error| Error::new(Code::NoAccessTool, error);
        let mut child = command.spawn().map_err(missing)?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let child = Arc::new(Mutex::new(child));
        let watched = Arc::downgrade(&child);
        thread::spawn(move || {
            thread::sleep(wait);
            if let Some(child) = watched.upgrade() {
                let _ = child.lock().map(|mut child| child.kill());
            }
        });
        Ok(Box::new(Conversation {
            child,
            input: input.ok_or(Code::NoAnswer)?,
            output: output.ok_or(Code::NoAnswer)?,
            machine: name.to_string(),
            answering: self.answering.clone(),
        }))
    }
}
/// What is said with a machine by means of the client of SSH.
struct Conversation {
    child: Arc<Mutex<Child>>,
    input: ChildStdin,
    output: ChildStdout,
    machine: String,
    answering: Answering,
}

fn answers(answering: &Answering) -> MutexGuard<'_, BTreeSet<String>> {
    answering
        .lock()
        .unwrap_or_else(|broken| broken.into_inner())
}

impl Read for Conversation {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        let size = self.output.read(target)?;
        let mut answering = answers(&self.answering);
        match size {
            0 => answering.remove(&self.machine),
            _ => answering.insert(self.machine.clone()),
        };
        Ok(size)
    }
}

impl Write for Conversation {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.input.write(content).inspect_err(|_| {
            answers(&self.answering).remove(&self.machine);
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.input.flush()
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Sends what is read to a connection, and writes what arrives, until the other end closes it.
fn join(
    stream: TcpStream,
    mut input: impl Read + Send + 'static,
    output: &mut impl Write,
) -> io::Result<()> {
    // Both share it. In Windows, a copy of a connection that has just been opened may not admit being
    // closed, and the machine would wait forever for more.
    let stream = Arc::new(stream);
    let sending = stream.clone();
    thread::spawn(move || {
        let _ = io::copy(&mut input, &mut &*sending);
        let _ = sending.shutdown(Shutdown::Write);
    });
    let mut chunk = vec![0; 64 * 1024];
    loop {
        match (&*stream).read(&mut chunk)? {
            0 => return Ok(()),
            size => output
                .write_all(&chunk[..size])
                .and_then(|()| output.flush())?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn the_machine_knows_that_the_learner_has_finished() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            for connection in listener.incoming() {
                let mut connection = connection.unwrap();
                let mut received = Vec::new();
                connection.read_to_end(&mut received).unwrap();
                connection.write_all(&received).unwrap();
            }
        });
        // It only failed in some of them.
        for _ in 0..500 {
            let stream = TcpStream::connect_timeout(&address, PATIENCE_TO_CONNECT).unwrap();
            stream.set_read_timeout(Some(PATIENCE_TO_CONNECT)).unwrap();
            let mut output = Vec::new();
            join(stream, &b"one"[..], &mut output).unwrap();
            assert_eq!(output, b"one");
        }
    }
}
