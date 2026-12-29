//! What is different in the machines with Linux.

mod audit;
mod facts;
mod links;
mod netlink;
mod record;
mod renew;
mod run;
mod sessions;
mod written;

use std::ffi::CString;
use std::fmt::Display;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;
use std::{env, mem, process, thread};

use serde_json::{Value, json};

use crate::Result;
use crate::agent::Agent;
use crate::lease::Lease;
use crate::line::Lines;
use record::Record;

/// A conversation with another program of the machine.
pub type Talk = UnixStream;
/// What is given at once, before whoever carries it writes it as text.
pub const CHUNK: usize = 512 * 1024;
/// Where the one that believes to talk with the agent of QEMU does it.
const PORT: &str = "/dev/virtio-ports/org.qemu.guest_agent.0";

/// Where the temporary files go. The second place is in the memory, which something that never ends to
/// write would fill, so it is only for when the first one is full.
const TEMPORARY: [&str; 2] = ["/tmp", "/dev/shm"];
/// Bytes and files that a place has to admit to be used.
const ROOM: u64 = 4 * 1024 * 1024;
const FILES: u64 = 16;

pub struct System {
    record: Arc<Record>,
}

pub fn start() -> Result<()> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        // A place is a port of the internal channel, or a file if it is another program that brings what
        // is said. The seconds are those that a machine of another computer stays on without hearing from
        // the application.
        ["agent", folder, place] => serve(Path::new(folder), place, None),
        ["agent", folder, place, seconds] => {
            serve(Path::new(folder), place, Some(seconds.parse()?))
        }
        ["line", folder] => carry(Path::new(folder)),
        ["pipe", place] => join(Path::new(place)),
        // For a system that cannot hear the computer by itself.
        ["carry", port, place] => take(port.parse()?, Path::new(place)),
        // It is only started for the record to hear it.
        [record::PROBE, _] => Ok(()),
        [sessions::REHEARSAL, user, way] => sessions::enter(user, way),
        // It is for the tests.
        ["ask", folder] => agent(Path::new(folder), None).ask(),
        _ => Err("agent <folder> <place> [seconds] | line <folder> | pipe <place> | carry <port> <place>".into()),
    }
}

/// The system keeps it in its record.
pub fn complain(error: &dyn Display) {
    eprintln!("{error}");
}

/// `off` or `restart`.
pub fn power(how: &str) -> Result<()> {
    let order = match how {
        "restart" => "reboot",
        _ => "poweroff",
    };
    Command::new("systemctl").arg(order).status()?;
    Ok(())
}

/// What a tool of the system says, if it ends well.
fn said(program: &str, arguments: &[&str]) -> Result<Option<String>> {
    let done = Command::new(program)
        .args(arguments)
        .env("PATH", run::PATH)
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    let said = String::from_utf8_lossy(&done.stdout).trim().to_string();
    Ok(done.status.success().then_some(said))
}

impl System {
    pub fn new(folder: &Path) -> Self {
        System {
            record: Record::new(folder),
        }
    }

    pub fn answer(&self, action: &str, request: &Value, content: &[u8]) -> Result<Value> {
        match action {
            "hello" => Ok(json!({ "boot": boot()?, "records": true, "version": guest::VERSION })),
            "run" => run::command(request),
            "script" => run::script(request, content),
            "write" => facts::write(request, content),
            "file" => facts::file(request),
            "user" => facts::user(request),
            "group" => facts::group(request),
            "service" => facts::service(request),
            "port" => facts::port(request),
            "reach" => facts::reach(request),
            "record" => {
                match &request["programs"] {
                    Value::Null => self.record.stop()?,
                    programs => self.record.start(programs, request["learner"].as_str())?,
                }
                Ok(json!({}))
            }
            "procedure" => self.record.read(&request["programs"]),
            "links" => {
                links::wait()?;
                Ok(json!({}))
            }
            "renew" => {
                renew::renew(request)?;
                Ok(json!({}))
            }
            other => Err(format!("{other} is not known").into()),
        }
    }
}

fn agent(folder: &Path, limit: Option<u64>) -> Agent {
    let turn_off = || drop(power("off").inspect_err(|error| complain(error)));
    Agent {
        secret: fs::read_to_string(folder.join("secret")).unwrap_or_default(),
        lease: Lease::new(limit.map(Duration::from_secs), turn_off),
        system: Arc::new(System::new(folder)),
    }
}

/// What the system writes in to say that this program has to end.
static ENDING: AtomicI32 = AtomicI32::new(-1);

extern "C" fn end(_: i32) {
    // SAFETY: it is one of the few things that can be done here, and the place lives until the call ends.
    unsafe { libc::write(ENDING.load(Ordering::Relaxed), [0_u8].as_ptr().cast(), 1) };
}

/// Leaves the record whole when the system asks this program to end, whether the machine is turning off or
/// goes on without it.
fn end_well(record: Arc<Record>) -> io::Result<()> {
    let mut ends = [-1; 2];
    // SAFETY: the place lives until the call ends, the descriptors are new and the last one is never closed.
    let mut asked = unsafe {
        checked(libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC))?;
        ENDING.store(ends[1], Ordering::Relaxed);
        let end: extern "C" fn(i32) = end;
        libc::signal(libc::SIGTERM, end as libc::sighandler_t);
        File::from_raw_fd(ends[0])
    };
    thread::spawn(move || {
        let _ = asked.read_exact(&mut [0]);
        let state = Command::new("systemctl").arg("is-system-running").output();
        let is_stopping = state.is_ok_and(|state| state.stdout.starts_with(b"stopping"));
        record.close(!is_stopping);
        process::exit(0);
    });
    Ok(())
}

fn serve(folder: &Path, place: &str, limit: Option<u64>) -> Result<()> {
    let agent = Arc::new(agent(folder, limit));
    end_well(agent.system.record.clone())?;
    let next: Box<dyn Fn() -> io::Result<Option<UnixStream>>> = match place.parse() {
        Ok(port) => {
            let listener = listen_to_the_computer(port)?;
            Box::new(move || accept_from_the_computer(&listener))
        }
        Err(_) => {
            let listener = listen_in(Path::new(place))?;
            Box::new(move || Ok(Some(listener.accept()?.0)))
        }
    };
    loop {
        if let Some(connection) = next()? {
            let agent = agent.clone();
            thread::spawn(move || {
                if let Err(error) = agent.attend(connection) {
                    complain(&error);
                }
            });
        }
    }
}

/// Only the administrator of the machine can use it.
fn listen_in(place: &Path) -> io::Result<UnixListener> {
    fs::create_dir_all(place.parent().unwrap_or(Path::new("/")))?;
    if place.symlink_metadata().is_ok() {
        fs::remove_file(place)?;
    }
    // SAFETY: it only changes how the files of this process are made.
    let before = unsafe { libc::umask(0o177) };
    let listener = UnixListener::bind(place);
    // SAFETY: as before.
    unsafe { libc::umask(before) };
    listener
}

/// A socket of the kernel, of a kind that the library does not know.
fn socket(family: i32, kind: i32, protocol: i32) -> io::Result<OwnedFd> {
    // SAFETY: it only makes a descriptor, which belongs to nobody else.
    unsafe {
        let made = libc::socket(family, kind | libc::SOCK_CLOEXEC, protocol);
        checked(made)?;
        Ok(OwnedFd::from_raw_fd(made))
    }
}

fn checked(code: i32) -> io::Result<i32> {
    match code {
        -1 => Err(io::Error::last_os_error()),
        code => Ok(code),
    }
}

fn listen_to_the_computer(port: u32) -> io::Result<OwnedFd> {
    let listener = socket(libc::AF_VSOCK, libc::SOCK_STREAM, 0)?;
    // SAFETY: the address is whole and lives until the calls end.
    unsafe {
        let mut address: libc::sockaddr_vm = mem::zeroed();
        address.svm_family = libc::AF_VSOCK as libc::sa_family_t;
        address.svm_cid = libc::VMADDR_CID_ANY;
        address.svm_port = port;
        let size = size_of_val(&address) as libc::socklen_t;
        checked(libc::bind(
            listener.as_raw_fd(),
            (&raw const address).cast(),
            size,
        ))?;
        checked(libc::listen(listener.as_raw_fd(), 16))?;
    }
    Ok(listener)
}

/// Only the computer that runs the machine can give orders, never someone inside it.
fn accept_from_the_computer(listener: &OwnedFd) -> io::Result<Option<UnixStream>> {
    // SAFETY: the address and its size live until the call ends, and the descriptor is new.
    let (connection, computer) = unsafe {
        let mut address: libc::sockaddr_vm = mem::zeroed();
        let mut size = size_of_val(&address) as libc::socklen_t;
        let accepted = libc::accept4(
            listener.as_raw_fd(),
            (&raw mut address).cast(),
            &raw mut size,
            libc::SOCK_CLOEXEC,
        );
        (OwnedFd::from_raw_fd(checked(accepted)?), address.svm_cid)
    };
    // Reading, writing and closing are the same in both kinds.
    Ok((computer == libc::VMADDR_CID_HOST).then(|| UnixStream::from(connection)))
}

/// Joins each one that comes from the computer with a program of the machine that listens in a file.
fn take(port: u32, place: &Path) -> Result<()> {
    let listener = listen_to_the_computer(port)?;
    loop {
        if let Some(outside) = accept_from_the_computer(&listener)? {
            let place = place.to_path_buf();
            thread::spawn(move || {
                if let Err(error) = join_both(&outside, &place) {
                    complain(&error);
                }
            });
        }
    }
}

fn join_both(outside: &UnixStream, place: &Path) -> io::Result<()> {
    let inside = &UnixStream::connect(place)?;
    let carry = |mut from: &UnixStream, mut to: &UnixStream| {
        let _ = io::copy(&mut from, &mut to);
        // It has nothing more to say, but the other one can.
        let _ = to.shutdown(Shutdown::Write);
    };
    thread::scope(|scope| {
        scope.spawn(|| carry(outside, inside));
        carry(inside, outside);
        // Nobody listens anymore to what comes from outside.
        let _ = outside.shutdown(Shutdown::Both);
    });
    Ok(())
}

/// `folder` is where the programs of the application listen, each one in a file with the number of its port.
fn carry(folder: &Path) -> Result<()> {
    let folder = folder.to_path_buf();
    loop {
        let mut lines = Lines::new(|port| UnixStream::connect(folder.join(port.to_string())));
        let port = OpenOptions::new().read(true).write(true).open(PORT);
        if let Err(error) = port.and_then(|mut port| lines.attend(&mut port)) {
            complain(&error);
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// Joins whoever enters with a program of the machine that listens in a file.
fn join(place: &Path) -> Result<()> {
    let program = UnixStream::connect(place)?;
    let sending = program.try_clone()?;
    // SAFETY: nothing else in this process uses them.
    let (mut input, mut output) = unsafe { (File::from_raw_fd(0), File::from_raw_fd(1)) };
    thread::spawn(move || {
        let _ = io::copy(&mut input, &mut &sending);
        let _ = sending.shutdown(Shutdown::Write);
    });
    io::copy(&mut &program, &mut output)?;
    Ok(())
}

/// A file that only this process has, and that ends with it.
fn scratch() -> io::Result<File> {
    let place = temporary()?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&place)?;
    fs::remove_file(place)?;
    Ok(file)
}

/// A name that nothing has, among the temporary files.
fn temporary() -> io::Result<PathBuf> {
    let id = random()?;
    let [first, second] = TEMPORARY.map(Path::new);
    let place = match !has_room(first) && has_room(second) {
        true => second,
        false => first,
    };
    Ok(place.join(format!("lab-{id}")))
}

/// Whether anyone can write something more in a folder. The administrator can when others cannot.
fn has_room(folder: &Path) -> bool {
    let Ok(folder) = CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: it is only numbers, and all of them can be 0.
    let mut about: libc::statvfs = unsafe { mem::zeroed() };
    // SAFETY: the name and the place live until the call ends.
    let asked = checked(unsafe { libc::statvfs(folder.as_ptr(), &raw mut about) });
    // Some kinds of disks have no limit of files, and say that they have none.
    let has_files = about.f_files == 0 || about.f_favail >= FILES;
    asked.is_ok() && has_files && about.f_bavail.saturating_mul(about.f_frsize) >= ROOM
}

/// Changes with every start of the machine.
fn boot() -> io::Result<String> {
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    Ok(boot.trim().into())
}

fn random() -> io::Result<String> {
    let mut bytes = [0; 8];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn whoever_comes_is_joined_with_a_program_until_it_ends() {
        let place = PathBuf::from(format!("/tmp/joined-{}", std::process::id()));
        let program = listen_in(&place).unwrap();
        let (mut learner, outside) = UnixStream::pair().unwrap();
        thread::scope(|scope| {
            scope.spawn(|| join_both(&outside, &place).unwrap());
            let mut inside = program.accept().unwrap().0;
            learner.write_all(b"question").unwrap();
            let mut said = [0; 8];
            inside.read_exact(&mut said).unwrap();
            assert_eq!(&said, b"question");
            inside.write_all(b"answer").unwrap();
            // It ends although the learner has not said that they have nothing more to say.
            drop(inside);
            let mut answer = String::new();
            learner.read_to_string(&mut answer).unwrap();
            assert_eq!(answer, "answer");
        });
        fs::remove_file(place).unwrap();
    }

    #[test]
    fn a_place_without_room_is_known() {
        assert!(has_room(Path::new("/tmp")));
        // It is a disk without any size, and nowhere is none.
        assert!(!has_room(Path::new("/proc")) && !has_room(Path::new("/nowhere")));
    }
}
