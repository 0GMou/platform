//! What is different in the machines with Windows. Here this same program also takes the terminal of the
//! learner to the SSH server that is only for that.

mod access;
mod channel;
mod facts;
mod logon;
mod native;
pub mod record;
mod run;
mod service;

use std::env;
use std::fmt::Display;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RegFlushKey};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX, SetSystemTime,
};
use windows_sys::Win32::System::Time::FileTimeToSystemTime;

use crate::Result;
use crate::agent::{Agent, text};
use crate::lease::Lease;
use crate::line::Lines;
use access::Access;
use native::{checked, registry, wide};
use record::Record;

/// A conversation with another program of the machine.
pub type Talk = TcpStream;
/// What is given at once. The port is slow, and Proxmox does not wait for long.
pub const CHUNK: usize = 32 * 1024;
/// Between 1601, when the time of Windows begins, and 1970, in its own units.
const BEFORE_1970: u64 = 116_444_736_000_000_000;
const DRIVE_FIXED: u32 = 3;

pub struct System {
    /// Changes with every start.
    pub boot: String,
    pub record: Record,
    pub access: Option<Arc<Access>>,
}

/// What the application has written for this machine.
struct Settings {
    folder: PathBuf,
    content: Value,
}

pub fn start() -> Result<()> {
    match env::args().nth(1).as_deref() {
        Some("service") => Ok(service::run(serve)?),
        // It is for the tests.
        Some("ask") => Settings::read()?.agent(None)?.ask(),
        _ => Err("service | ask".into()),
    }
}

pub fn complain(error: &dyn Display) {
    let place = folder().map(|folder| folder.join("agent.log"));
    let log = place.and_then(|place| OpenOptions::new().create(true).append(true).open(place));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    if let Ok(mut log) = log {
        let _ = writeln!(log, "{} {error}", now.as_secs());
    }
}

/// Where the program and what is its own are.
fn folder() -> io::Result<PathBuf> {
    let program = env::current_exe()?;
    let folder = program.parent().ok_or(ErrorKind::NotFound)?;
    Ok(folder.into())
}

fn system_folder() -> io::Result<PathBuf> {
    let mut place = [0; 512];
    // SAFETY: the size is the one of the place.
    let size = unsafe { GetSystemDirectoryW(place.as_mut_ptr(), place.len() as u32) };
    checked(size as i32)?;
    Ok(String::from_utf16_lossy(&place[..size as usize]).into())
}

/// Something that only a tool of the system does.
fn tool(program: &str, arguments: &[&str]) -> Result<()> {
    let ended = Command::new(system_folder()?.join(program))
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    match ended.success() {
        true => Ok(()),
        false => Err(format!("{program}: {ended}").into()),
    }
}

/// `off` or `restart`.
pub fn power(how: &str) -> Result<()> {
    let how = match how {
        "restart" => "/r",
        _ => "/s",
    };
    // The answer leaves before the machine does.
    Command::new(system_folder()?.join("shutdown.exe"))
        .args([how, "/f", "/t", "1"])
        .stdin(Stdio::null())
        .status()?;
    Ok(())
}

impl Settings {
    fn read() -> Result<Self> {
        let folder = folder()?;
        let content = fs::read_to_string(folder.join("agent.json"))?;
        let content = serde_json::from_str(content.trim_start_matches('\u{feff}'))?;
        Ok(Settings { folder, content })
    }

    fn number(&self, name: &str) -> Result<u32> {
        let found = self.content[name].as_u64();
        Ok(found.ok_or_else(|| format!("without {name}"))?.try_into()?)
    }

    fn agent(&self, access: Option<Arc<Access>>) -> Result<Agent> {
        let turn_off = || {
            if let Err(error) = power("off") {
                complain(&error);
            }
        };
        let lease = self.content["lease"]
            .as_u64()
            .filter(|seconds| *seconds > 0);
        Ok(Agent {
            secret: text(&self.content, "secret")?.into(),
            lease: Lease::new(lease.map(Duration::from_secs), turn_off),
            system: Arc::new(System {
                boot: boot(text(&self.content, "name")?)?,
                record: Record::new(self.folder.clone()),
                access,
            }),
        })
    }
}

/// What it is written in does not outlive the memory of the machine.
fn boot(name: &str) -> Result<String> {
    // Only the last one is forgotten: the others are of whoever installs something.
    registry::create(&format!(r"SOFTWARE\{name}"), false)?;
    let path = format!(r"SOFTWARE\{name}\Boot");
    registry::create(&path, true)?;
    if let Some(id) = registry::text(registry::MACHINE, &path, "id") {
        return Ok(id);
    }
    let id = native::random()?;
    registry::set_text(&path, "id", &id)?;
    Ok(id)
}

fn serve() -> Result<service::Stop> {
    let settings = Settings::read()?;
    let (port, access_port) = (
        settings.number("agent-port")?,
        settings.number("access-port")?,
    );
    let access = Access::new(&settings.folder, access_port.try_into()?);
    let agent = Arc::new(settings.agent(access.clone())?);
    let attend = move |connection: TcpStream| {
        if let Err(error) = agent.attend(connection) {
            complain(&error);
        }
    };
    let leader = access.clone();
    let lead = move |connection: TcpStream| {
        if let Some(access) = &leader
            && let Err(error) = access.lead(&connection)
        {
            complain(&error);
        }
    };
    if settings.content["line"].is_null() {
        listen(port, attend)?;
        if access.is_some() {
            listen(access_port, lead)?;
        }
    } else {
        thread::spawn(move || {
            carry(|asked| match asked {
                asked if asked == port => channel::join(attend.clone()),
                asked if asked == access_port => channel::join(lead.clone()),
                _ => Err(ErrorKind::NotFound.into()),
            })
        });
    }
    Ok(Box::new(move || {
        if let Some(access) = &access {
            access.close();
        }
    }))
}

fn listen(port: u32, attend: impl Fn(TcpStream) + Clone + Send + 'static) -> io::Result<()> {
    let listener = channel::Listener::new(port)?;
    thread::spawn(move || {
        loop {
            match listener.accept() {
                Ok(connection) => {
                    let attend = attend.clone();
                    thread::spawn(move || attend(connection));
                }
                Err(error) => {
                    complain(&error);
                    thread::sleep(Duration::from_secs(1));
                }
            }
        }
    });
    Ok(())
}

/// Attends to whoever can only talk with what it believes to be the agent of QEMU.
fn carry(reach: impl Fn(u32) -> io::Result<Talk>) {
    loop {
        let mut lines = Lines::new(&reach);
        if let Err(error) = channel::serial().and_then(|mut port| lines.attend(&mut port)) {
            complain(&error);
        }
        thread::sleep(Duration::from_secs(5));
    }
}

impl System {
    pub fn answer(&self, action: &str, request: &Value, content: &[u8]) -> Result<Value> {
        let done = json!({});
        Ok(match action {
            "hello" => {
                json!({ "boot": self.boot, "records": true, "version": guest::VERSION })
            }
            "run" => run::command(request)?,
            "script" => run::script(request, content)?,
            "write" => facts::write(request, content)?,
            "file" => facts::file(request)?,
            "user" => facts::user(request)?,
            "group" => facts::group(request)?,
            "service" => facts::service(request)?,
            "port" => facts::port(request)?,
            "reach" => facts::reach(request)?,
            "record" => {
                match request["on"] == true {
                    true => self.record.start()?,
                    false => self.record.stop()?,
                }
                done
            }
            "procedure" => {
                let programs = request["programs"].as_array();
                let used = self.record.read(programs.map_or(&[], Vec::as_slice))?;
                json!({ "used": used })
            }
            "access" => {
                if let Some(access) = &self.access {
                    access.change(text(request, "state")?)?;
                }
                done
            }
            "power" => {
                power(text(request, "how")?)?;
                done
            }
            "clock" => {
                set_clock(crate::agent::number(request, "now")?)?;
                done
            }
            "memory" => json!({ "available-mib": available_memory()? }),
            "sync" => {
                sync();
                done
            }
            other => return Err(format!("{other} is not known").into()),
        })
    }
}

fn set_clock(now: u64) -> io::Result<()> {
    let time = now * 10_000_000 + BEFORE_1970;
    let time = FILETIME {
        dwLowDateTime: time as u32,
        dwHighDateTime: (time >> 32) as u32,
    };
    let mut parts = SYSTEMTIME::default();
    // SAFETY: both times live until the calls end.
    unsafe {
        checked(FileTimeToSystemTime(&raw const time, &raw mut parts))?;
        checked(SetSystemTime(&raw const parts))
    }
}

/// In MiB.
fn available_memory() -> io::Result<u64> {
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: the place lives until the call ends, and it says its size.
    checked(unsafe { GlobalMemoryStatusEx(&raw mut memory) })?;
    Ok(memory.ullAvailPhys / (1024 * 1024))
}

/// Everything that is waiting is written in the disks.
fn sync() {
    // SAFETY: it is always open.
    unsafe { RegFlushKey(HKEY_LOCAL_MACHINE) };
    // SAFETY: it only gives a number, with a bit for each letter.
    let drives = unsafe { GetLogicalDrives() };
    for letter in (b'A'..=b'Z').filter(|letter| drives & 1 << (letter - b'A') != 0) {
        let letter = char::from(letter);
        // SAFETY: the text lives until the call ends.
        let kind = unsafe { GetDriveTypeW(wide(format!(r"{letter}:\")).as_ptr()) };
        let volume = || {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(format!(r"\\.\{letter}:"))
        };
        if kind == DRIVE_FIXED
            && let Ok(volume) = volume()
        {
            let _ = volume.sync_all();
        }
    }
}
