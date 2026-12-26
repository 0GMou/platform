//! Machines in KVM. Each one is a process of QEMU of the learner, without any service nor any
//! administrator, and everything it has is in the folder of its lab.

mod agent;
mod files;
mod firmware;
mod machine;
pub mod network;
mod points;
mod power;
mod programs;
mod provider;
mod qmp;
mod socket;

use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{io, thread};

use super::line::{self, Line};
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, random_bytes};
use crate::system::package;
use agent::Agent;
use machine::{LINE, Machine};
use programs::failed;
use qmp::Control;

const EMULATOR: &str = "qemu-system-x86_64";
const DISK_TOOL: &str = "qemu-img";
/// The program that shows the screen of a machine. It is the one of TigerVNC, which can open a socket.
const VIEWER: &str = "vncviewer";
/// The first version that has everything that the machines use.
const OLDEST: (u32, u32) = (7, 2);
const PATIENCE_TO_CONNECT: Duration = Duration::from_secs(5);
/// Time for a process to end, or for that of the networks to be ready.
const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(20);
/// Option with which the application takes the terminal of the learner to a machine. It is what the
/// settings of SSH call.
pub const ENTER_OPTION: &str = "--enter-machine";

pub struct Kvm {
    root: PathBuf,
    labs: PathBuf,
    /// The application itself, which also carries the networks and takes the terminal to a machine.
    program: PathBuf,
    /// The records are read, changed and written by one at a time.
    records: Mutex<()>,
}

/// Does something with disks that a machine that has just ended can still have for an instant.
fn once_free<T>(mut work: impl FnMut() -> Result<T>) -> Result<T> {
    let start = Instant::now();
    loop {
        match work() {
            Err(error) if error.detail.contains(" lock") && start.elapsed() < PATIENCE => {
                thread::sleep(PAUSE);
            }
            done => return done,
        }
    }
}

/// Opens a socket of a folder, however long its path is.
fn open_socket(folder: &Path, name: &str) -> io::Result<UnixStream> {
    let folder = File::open(folder)?;
    UnixStream::connect(format!("/proc/self/fd/{}/{name}", folder.as_raw_fd()))
}

impl Kvm {
    pub fn new(paths: &Paths) -> Self {
        let own = package::program();
        Kvm::with_program(paths, own)
    }

    pub fn with_program(paths: &Paths, program: PathBuf) -> Self {
        Kvm {
            root: paths.data.parent().unwrap_or(&paths.data).to_path_buf(),
            labs: paths.labs.clone(),
            program,
            records: Mutex::default(),
        }
    }

    /// Machines whose name starts like this, with the folder of each one.
    fn machines(&self, prefix: &str) -> Result<Vec<(PathBuf, Machine)>> {
        let folders = fs::read_dir(&self.labs)?.flatten().map(|lab| lab.path());
        let machines = folders.flat_map(|folder| {
            let machines = machine::all(&folder).into_iter();
            machines.map(move |machine| (folder.clone(), machine))
        });
        let machines = machines.filter(|(_, machine)| machine.name.starts_with(prefix));
        Ok(machines.collect())
    }

    fn find(&self, name: &str) -> Result<(PathBuf, Machine)> {
        let machines = self.machines(name)?;
        let found = machines
            .into_iter()
            .find(|(_, machine)| machine.name == name);
        found.ok_or_else(|| Error::new(Code::MissingMachine, name))
    }

    /// Some machines, to do something with them. One that has a process and still has to go on was
    /// being turned on by an application that was killed, so it has not changed yet: it starts again.
    fn find_all(&self, names: &[&str]) -> Result<Vec<(PathBuf, Machine)>> {
        let machines = names.iter().map(|name| self.find(name));
        let machines = machines.collect::<Result<Vec<_>>>()?;
        for (folder, machine) in &machines {
            if machine.resume.is_some() {
                Self::cut(folder, machine)?;
            }
        }
        Ok(machines)
    }

    /// Changes the record of a machine, as it is now.
    fn change(
        &self,
        folder: &Path,
        machine: &mut Machine,
        change: impl FnOnce(&mut Machine),
    ) -> Result<()> {
        let _turn = self
            .records
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        *machine = Machine::read(folder, &machine.name)?;
        change(machine);
        machine.save(folder)
    }

    fn control(folder: &Path, machine: &Machine) -> Result<Control> {
        let stream = open_socket(folder, &machine.file("qmp"));
        Control::new(stream.map_err(|error| failed(&machine.name, error))?)
    }

    /// The port of the agent of a machine with Windows, by the number of the machine. The others do not
    /// have it.
    fn agent(&self, id: &str) -> Result<Option<Agent>> {
        let id = id.parse().ok();
        let mut machines = self.machines("")?.into_iter();
        let found = machines.find(|(_, machine)| machine.windows && Some(machine.number) == id);
        Ok(found.map(|(folder, machine)| Agent {
            socket: machine.file(LINE),
            folder,
        }))
    }

    /// Takes the terminal of the learner to a machine with Windows.
    pub fn enter(&self, id: &str, port: u32) -> Result<()> {
        let agent = self.agent(id)?;
        let agent = Arc::new(agent.ok_or_else(|| Error::new(Code::NotFound, id))?);
        line::enter(|silence| Line::open(agent, port, silence))
    }
}

/// Number of a machine in the internal channel. The first ones are reserved, and the last half too in
/// some systems.
fn new_number() -> u32 {
    (u32::from_le_bytes(random_bytes()) >> 1).max(1024)
}

/// Takes the terminal of the learner to a port of a machine, until one of them ends.
pub fn enter(machine: u32, port: u32) -> io::Result<()> {
    let stream = socket::connect(machine, port, PATIENCE_TO_CONNECT)?;
    let mut writer = stream.try_clone()?;
    thread::spawn(move || {
        let _ = copy(&mut io::stdin().lock(), &mut writer);
        let _ = writer.shutdown(std::net::Shutdown::Write);
    });
    copy(&mut &stream, &mut io::stdout().lock())
}

/// Each thing is delivered as soon as it arrives.
fn copy(from: &mut impl Read, to: &mut impl io::Write) -> io::Result<()> {
    let mut chunk = vec![0; 64 * 1024];
    loop {
        match from.read(&mut chunk)? {
            0 => return Ok(()),
            size => to.write_all(&chunk[..size]).and_then(|()| to.flush())?,
        }
    }
}
