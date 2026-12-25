//! Machines in KVM. Each one is a process of QEMU of the learner, without any service nor any
//! administrator, and everything it has is in the folder of its lab.

mod agent;
mod firmware;
mod machine;
pub mod network;
mod qmp;
mod socket;

use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{io, thread};

use serde_json::{Value, json};
use standard::certification::list;

use super::computer;
use super::line::{self, Line};
use super::provider::{
    Capacity, Found, Installer, Inventory, Key, NewMachine, Power, Provider, Stream,
};
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, random_bytes};
use crate::system::package;
use agent::Agent;
use machine::{Card, LINE, Machine, Point, SAVED, SCREEN, SERIAL};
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

fn failed(what: &str, detail: impl std::fmt::Display) -> Error {
    Error::new(Code::Hypervisor, format!("{what}: {detail}"))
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

fn run(program: &str, arguments: &[&str]) -> Result<String> {
    once_free(|| run_now(program, arguments))
}

/// Runs a program and returns what it says.
fn run_now(program: &str, arguments: &[&str]) -> Result<String> {
    let mut command = Command::new(program);
    let command = command.args(arguments).stdin(Stdio::null());
    let output = command.output().map_err(|error| failed(program, error))?;
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        false => Err(failed(
            program,
            String::from_utf8_lossy(&output.stderr).trim(),
        )),
    }
}

fn text(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::new(Code::Files, path.display()))
}

/// Version of QEMU, from what it says of itself.
fn version(said: &str) -> Option<(u32, u32)> {
    let version = said.split("version ").nth(1)?;
    let mut parts = version.split(|c: char| !c.is_ascii_digit());
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// The newest model of a modern computer, by its exact name.
fn model(said: &str) -> Option<&str> {
    let name = said.split("(alias of ").skip(1);
    let mut names = name.filter_map(|rest| rest.split(')').next());
    names.find(|name| name.starts_with("pc-q35-"))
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

    /// Starts the process of a machine, which stays stopped until it is told to go on.
    fn launch(folder: &Path, machine: &Machine) -> Result<Control> {
        for socket in ["qmp", SERIAL, LINE] {
            let _ = fs::remove_file(folder.join(machine.file(socket)));
        }
        // What it says goes to a file, because the process that stays would keep a pipe open.
        let said = folder.join(machine.file("log"));
        let log = File::create(&said)?;
        let mut process = Command::new(EMULATOR)
            .args(machine.arguments(folder))
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            // Closing the terminal from which the application was opened does not end it.
            .process_group(0)
            .spawn()
            .map_err(|error| failed(EMULATOR, error))?;
        let start = Instant::now();
        let control = loop {
            match Self::control(folder, machine) {
                Ok(control) => break Ok(control),
                Err(error) if start.elapsed() > PATIENCE => {
                    let _ = process.kill();
                    break Err(error);
                }
                Err(_) => thread::sleep(PAUSE),
            }
            if let Some(status) = process.try_wait()? {
                let said = fs::read_to_string(&said).unwrap_or_default();
                let error = failed(&machine.name, format!("{status}\n{}", said.trim()));
                return Err(match said.contains("Cannot allocate memory") {
                    true => Error::new(Code::NotEnoughMemory, error.detail),
                    false => error,
                });
            }
        };
        reap(process);
        control
    }

    /// The same, in the moment in which it has to go on.
    fn launch_saved(&self, folder: &Path, machine: &Machine) -> Result<Control> {
        let mut control = once_free(|| Self::launch(folder, machine))?;
        if let Some(moment) = &machine.resume
            && let Err(error) = control.work("snapshot-load", machine.moment(moment))
        {
            control.quit();
            Self::end(folder, machine)?;
            return Err(error);
        }
        Ok(control)
    }

    /// Waits until the process of a machine ends, and otherwise kills it.
    fn end(folder: &Path, machine: &Machine) -> Result<()> {
        let start = Instant::now();
        while let Some(process) = machine.process(folder) {
            if start.elapsed() > PATIENCE {
                return Err(failed(&machine.name, "it does not end"));
            }
            if start.elapsed() > PATIENCE / 4 {
                kill(process);
            }
            thread::sleep(PAUSE);
        }
        Ok(())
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

    fn cut(folder: &Path, machine: &Machine) -> Result<()> {
        if let Some(process) = machine.process(folder) {
            kill(process);
        }
        Self::end(folder, machine)
    }

    /// Makes sure that the process of the networks of a lab is alive. It stays so while what this
    /// returns exists.
    fn carry_networks(&self, folder: &Path) -> Result<UnixStream> {
        let greet = || -> io::Result<UnixStream> {
            let mut stream = open_socket(folder, network::CONTROL)?;
            stream.set_read_timeout(Some(PATIENCE))?;
            let mut said = [0; network::READY.len()];
            stream.read_exact(&mut said)?;
            Ok(stream)
        };
        if let Ok(stream) = greet() {
            return Ok(stream);
        }
        let what = "networks";
        let mut process = Command::new(&self.program)
            .arg(network::OPTION)
            .arg(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|error| failed(what, error))?;
        let start = Instant::now();
        let stream = loop {
            match greet() {
                Ok(stream) => break stream,
                Err(error) if start.elapsed() > PATIENCE => return Err(failed(what, error)),
                Err(_) => thread::sleep(PAUSE),
            }
            if let Some(status) = process.try_wait()? {
                return Err(failed(what, status));
            }
        };
        reap(process);
        Ok(stream)
    }

    /// Deletes from the disks the moments that nothing needs.
    fn tidy(&self, folder: &Path, machine: &mut Machine) -> Result<()> {
        self.tidy_with(folder, machine, None)
    }

    /// The same when there is already a conversation with the machine, because there can only be one.
    fn tidy_with(
        &self,
        folder: &Path,
        machine: &mut Machine,
        mut control: Option<&mut Control>,
    ) -> Result<()> {
        let mut stale = machine.stale.clone();
        stale.retain(|tag| machine.resume.as_ref() != Some(tag));
        for tag in stale {
            if machine.process(folder).is_some() {
                let mut order = machine.moment(&tag);
                order.as_object_mut().map(|order| order.remove("vmstate"));
                match &mut control {
                    Some(control) => control.work("snapshot-delete", order)?,
                    None => Self::control(folder, machine)?.work("snapshot-delete", order)?,
                }
            } else {
                for (_, file) in machine.disks() {
                    let disk = folder.join(file);
                    if has_moment(&disk, &tag)? {
                        run(DISK_TOOL, &["snapshot", "-d", &tag, text(&disk)?])?;
                    }
                }
            }
            self.change(folder, machine, |machine| {
                machine.stale.retain(|stale| *stale != tag);
            })?;
        }
        Ok(())
    }

    /// Keeps how a machine is now, with its memory. It has to be stopped.
    fn keep(
        &self,
        folder: &Path,
        machine: &mut Machine,
        control: &mut Control,
        tag: &str,
    ) -> Result<()> {
        if machine.stale.iter().any(|stale| stale == tag) {
            self.tidy_with(folder, machine, Some(control))?;
        }
        // Until it is whole, it is something to delete.
        self.change(folder, machine, |machine| {
            machine.stale.push(tag.to_string());
        })?;
        control.work("snapshot-save", machine.moment(tag))
    }

    fn freeze(&self, machines: &mut [(PathBuf, Machine)]) -> Result<()> {
        for (folder, machine) in machines.iter_mut() {
            if machine.process(folder).is_some() {
                self.change(folder, machine, |machine| machine.frozen = true)?;
            }
        }
        for (folder, machine) in machines.iter() {
            if machine.process(folder).is_some() {
                Self::control(folder, machine)?.ask("stop", json!({}))?;
            }
        }
        Ok(())
    }

    fn unfreeze(&self, machines: &mut [(PathBuf, Machine)]) -> Result<()> {
        for (folder, machine) in machines.iter_mut() {
            if machine.process(folder).is_some() {
                Self::control(folder, machine)?.ask("cont", json!({}))?;
            }
        }
        for (folder, machine) in machines.iter_mut() {
            self.change(folder, machine, |machine| machine.frozen = false)?;
        }
        Ok(())
    }

    fn keep_all(&self, machines: &mut [(PathBuf, Machine)], point: &str) -> Result<()> {
        for (folder, machine) in machines {
            let is_on = machine.process(folder).is_some();
            let has_memory = is_on || machine.resume.is_some();
            if is_on {
                let mut control = Self::control(folder, machine)?;
                self.keep(folder, machine, &mut control, point)?;
            } else if has_memory {
                let _networks = self.carry_networks(folder)?;
                let mut control = self.launch_saved(folder, machine)?;
                let kept = self.keep(folder, machine, &mut control, point);
                control.quit();
                Self::end(folder, machine)?;
                kept?;
            } else {
                self.change(folder, machine, |machine| {
                    machine.stale.push(point.to_string());
                })?;
                for (_, file) in machine.disks() {
                    let disk = folder.join(file);
                    run(DISK_TOOL, &["snapshot", "-c", point, text(&disk)?])?;
                }
            }
            self.change(folder, machine, |machine| {
                machine.stale.retain(|stale| stale != point);
                machine.points.push(Point {
                    name: point.to_string(),
                    has_memory,
                });
            })?;
        }
        Ok(())
    }
}

fn newest_model() -> Result<String> {
    let models = run(EMULATOR, &["-machine", "help"])?;
    let model = model(&models).ok_or_else(|| failed(EMULATOR, "no pc-q35"))?;
    Ok(model.to_string())
}

/// Number of a machine in the internal channel. The first ones are reserved, and the last half too in
/// some systems.
fn new_number() -> u32 {
    (u32::from_le_bytes(random_bytes()) >> 1).max(1024)
}

fn create_disk(path: &str, size_gib: u64) -> Result<()> {
    let size = format!("{size_gib}G");
    run(DISK_TOOL, &["create", "-q", "-f", "qcow2", path, &size]).map(drop)
}

/// A disk that only has what changes from another one. Without a size, it has the same.
fn create_disk_over(base: &Path, path: &str, size: &[&str]) -> Result<()> {
    let base = text(base)?;
    let arguments = [
        "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", base, path,
    ];
    run(DISK_TOOL, &[&arguments, size].concat()).map(drop)
}

fn protect(disk: &Path) -> Result<()> {
    let mut permissions = fs::metadata(disk)?.permissions();
    permissions.set_readonly(true);
    Ok(fs::set_permissions(disk, permissions)?)
}

/// What the firmware of a machine remembers, which begins as its template.
fn write_settings(template: &firmware::File, path: &str) -> Result<()> {
    let (from, format) = (text(&template.path)?, &template.format);
    let arguments = ["convert", "-f", format, "-O", "qcow2", from, path];
    run(DISK_TOOL, &arguments).map(drop)
}

fn viewer() -> Option<PathBuf> {
    let folders = std::env::var_os("PATH")?;
    let mut programs = std::env::split_paths(&folders).map(|folder| folder.join(VIEWER));
    programs.find(|program| program.is_file())
}

/// Someone has to know that a process ends, or it would stay as one that does nothing.
fn reap(mut process: Child) {
    thread::spawn(move || process.wait());
}

fn kill(process: i32) {
    // SAFETY: it only sends a signal.
    unsafe { libc::kill(process, libc::SIGKILL) };
}

fn facts(disk: &Path) -> Result<Value> {
    // A machine that is on can be using it.
    let said = run(DISK_TOOL, &["info", "-U", "--output=json", text(disk)?])?;
    serde_json::from_str(&said).map_err(|error| failed(DISK_TOOL, error))
}

fn has_moment(disk: &Path, tag: &str) -> Result<bool> {
    let facts = facts(disk)?;
    Ok(list(&facts["snapshots"])
        .iter()
        .any(|moment| moment["name"] == tag))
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

impl Provider for Kvm {
    fn name(&self) -> &'static str {
        "kvm"
    }

    fn check(&self) -> Result<()> {
        let mut missing = Vec::new();
        let said = run(EMULATOR, &["--version"]).unwrap_or_default();
        match version(&said) {
            Some(found) if found >= OLDEST => {}
            Some((large, small)) => missing.push(format!(
                "QEMU {}.{} (< {}.{})",
                large, small, OLDEST.0, OLDEST.1
            )),
            None => missing.push(EMULATOR.to_string()),
        }
        if run(DISK_TOOL, &["--version"]).is_err() {
            missing.push(DISK_TOOL.to_string());
        }
        if firmware::find().is_none() {
            missing.push("OVMF".to_string());
        }
        let mut refused = Vec::new();
        for device in ["/dev/kvm", "/dev/vhost-vsock"] {
            match File::options().read(true).write(true).open(device) {
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                    refused.push(device);
                }
                Err(_) => missing.push(device.to_string()),
                Ok(_) => {}
            }
        }
        match (&missing[..], &refused[..]) {
            ([], []) => Ok(()),
            ([], _) => Err(Error::new(Code::NoKvmPermission, refused.join(", "))),
            _ => Err(Error::new(Code::NoKvm, missing.join(", "))),
        }
    }

    fn capacity(&self, folder: &Path) -> Result<Capacity> {
        computer::capacity(folder)
    }

    fn promised_memory(&self) -> Result<u64> {
        let machines = self.machines("")?;
        let on = machines.iter().filter_map(|(folder, machine)| {
            let has = Machine::resident_mib(machine.process(folder)?);
            Some(machine.memory_mib.saturating_sub(has))
        });
        Ok(on.sum())
    }

    fn import(
        &self,
        disk: &Path,
        target: &Path,
        _: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let target = target.with_extension("qcow2");
        let file = json!({ "driver": "file", "filename": disk });
        let source = match disk.extension().and_then(|kind| kind.to_str()) {
            Some(kind @ ("vhdx" | "qcow2")) => json!({ "driver": kind, "file": file }),
            // Without this, it would deduce the size from the geometry of an old disk.
            _ => json!({
                "driver": "vpc",
                "force_size_calc": "current_size",
                "file": file,
            }),
        };
        let source = format!("json:{source}");
        let arguments = ["convert", "-O", "qcow2", &source, text(&target)?];
        run(DISK_TOOL, &arguments).map_err(|error| Error::new(Code::InvalidImage, error.detail))?;
        protect(&target)?;
        Ok(target)
    }

    fn check_internet(&self) -> Result<()> {
        let kinds = run(EMULATOR, &["-netdev", "help"])?;
        match kinds.lines().any(|kind| kind.trim() == "user") {
            true => Ok(()),
            false => Err(Error::new(Code::NoKvmInternet, "-netdev user")),
        }
    }

    /// The process that carries the networks makes them when some machine is turned on.
    fn create_network(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }

    fn create_machine(&self, new: &NewMachine) -> Result<String> {
        let model = newest_model()?;
        let firmware = firmware::find().ok_or_else(|| Error::new(Code::NoKvm, "OVMF"))?;
        let machine = Machine {
            name: new.name.to_string(),
            number: new_number(),
            model,
            firmware: firmware.code,
            memory_mib: new.memory_mib,
            // Windows cannot give back its memory while it is on.
            memory_limit_mib: match new.is_windows {
                true => new.memory_mib,
                false => new.memory_limit_mib,
            },
            processors: new.processors,
            nested: new.nested,
            extra_disks: new.extra_disks_gib.len(),
            cards: new
                .cards
                .iter()
                .map(|card| Card {
                    network: card.network.to_string(),
                    hardware: card.hardware.to_string(),
                })
                .collect(),
            internet: new.internet.map(str::to_string),
            disc: new.seed.map(Path::to_path_buf),
            installer: None,
            points: Vec::new(),
            resume: None,
            stale: Vec::new(),
            frozen: false,
            serial: true,
            windows: new.is_windows,
            by_network: new.by_network,
        };
        machine.save(new.folder)?;
        for (name, file) in machine.disks() {
            let path = new.folder.join(file);
            let path = text(&path)?;
            let extra = name
                .strip_prefix("extra")
                .and_then(|number| number.parse::<usize>().ok()?.checked_sub(1));
            if name == "settings" {
                write_settings(&firmware.settings, path)?;
            } else if let Some(number) = extra {
                match new.extra_bases.get(number) {
                    Some(base) => create_disk_over(base, path, &[])?,
                    None => create_disk(path, new.extra_disks_gib[number])?,
                }
            } else if let Some(base) = new.base {
                let least = facts(base)?["virtual-size"].as_u64().unwrap_or(0);
                let size = (new.disk_gib * 1024 * 1024 * 1024).max(least);
                create_disk_over(base, path, &[&size.to_string()])?;
            } else {
                create_disk(path, new.disk_gib)?;
            }
        }
        Ok(machine.number.to_string())
    }

    fn create_installer(
        &self,
        new: &Installer,
        _: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let firmware = firmware::find().ok_or_else(|| Error::new(Code::NoKvm, "OVMF"))?;
        let machine = Machine {
            name: new.name.to_string(),
            number: new_number(),
            model: newest_model()?,
            firmware: firmware.code,
            memory_mib: new.memory_mib,
            memory_limit_mib: new.memory_mib,
            processors: new.processors,
            nested: false,
            extra_disks: 0,
            cards: Vec::new(),
            internet: None,
            disc: Some(new.seed.to_path_buf()),
            installer: Some(new.disc.to_path_buf()),
            points: Vec::new(),
            serial: true,
            by_network: false,
            resume: None,
            stale: Vec::new(),
            frozen: false,
            windows: new.is_windows,
        };
        machine.save(new.folder)?;
        let disk = new.folder.join(machine.file("disk.qcow2"));
        create_disk(text(&disk)?, new.disk_gib)?;
        let settings = new.folder.join(machine.file("settings.qcow2"));
        write_settings(&firmware.settings, text(&settings)?)?;
        Ok(disk)
    }

    fn can_keep(&self) -> bool {
        true
    }

    fn keep(&self, machine: &str, target: &Path) -> Result<Vec<PathBuf>> {
        let (folder, machine) = self.find(machine)?;
        let disks = machine.disks().into_iter();
        let disks = disks.filter(|(name, _)| name != "settings");
        let disks = disks.map(|(name, file)| {
            let copy = target.with_extension(format!("{name}.qcow2"));
            let disk = folder.join(file);
            let arguments = ["convert", "-f", "qcow2", "-O", "qcow2"];
            run(
                DISK_TOOL,
                &[&arguments[..], &[text(&disk)?, text(&copy)?]].concat(),
            )?;
            protect(&copy)?;
            Ok(copy)
        });
        disks.collect()
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let machines = self.machines(prefix)?.into_iter();
        let machines = machines.map(|(folder, machine)| Found {
            power: match (machine.process(&folder), &machine.resume) {
                (Some(_), None) if !machine.frozen => Power::On,
                (Some(_), _) => Power::Moving,
                (None, Some(_)) => Power::Saved,
                (None, None) => Power::Off,
            },
            id: machine.number.to_string(),
            memory_mib: machine.memory_mib,
            points: machine.points.into_iter().map(|point| point.name).collect(),
            name: machine.name,
        });
        Ok(Inventory {
            machines: machines.collect(),
            networks: Vec::new(),
            silent: Vec::new(),
        })
    }

    fn start(&self, machines: &[&str], internet: bool) -> Result<()> {
        let mut machines = self.find_all(machines)?;
        let mut networks = Vec::new();
        for (folder, machine) in &mut machines {
            networks.push(self.carry_networks(folder)?);
            self.change(folder, machine, |machine| machine.frozen = true)?;
            let mut control = match machine.process(folder) {
                Some(_) => Self::control(folder, machine)?,
                None => self.launch_saved(folder, machine)?,
            };
            if !machine.windows {
                let memory = machine.memory_mib * 1024 * 1024;
                control.ask("balloon", json!({ "value": memory }))?;
            }
            if machine.internet.is_some() {
                // As with a cable, it asks for its address again, which could no longer be valid.
                control.ask("set_link", json!({ "name": "outside", "up": false }))?;
                if internet {
                    control.ask("set_link", json!({ "name": "outside", "up": true }))?;
                }
            }
            // From here on, what is in the disk is newer than what was kept.
            self.change(folder, machine, |machine| machine.resume = None)?;
        }
        self.unfreeze(&mut machines)?;
        for (folder, machine) in &mut machines {
            self.tidy(folder, machine)?;
        }
        Ok(())
    }

    fn cut_internet(&self, machines: &[&str]) -> Result<()> {
        for (folder, machine) in self.find_all(machines)? {
            let mut control = Self::control(&folder, &machine)?;
            control.ask("set_link", json!({ "name": "outside", "up": false }))?;
        }
        Ok(())
    }

    fn save(&self, machines: &[&str]) -> Result<()> {
        let mut machines = self.find_all(machines)?;
        // Frozen all at once, none notices that another one is no longer there.
        self.freeze(&mut machines)?;
        for (folder, machine) in &mut machines {
            if machine.process(folder).is_none() {
                continue;
            }
            let mut control = Self::control(folder, machine)?;
            self.keep(folder, machine, &mut control, SAVED)?;
            self.change(folder, machine, |machine| {
                machine.resume = Some(SAVED.to_string());
                machine.frozen = false;
            })?;
            control.quit();
            Self::end(folder, machine)?;
        }
        Ok(())
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        let (folder, mut machine) = self.find(machine)?;
        Self::cut(&folder, &machine)?;
        self.change(&folder, &mut machine, |machine| {
            machine.resume = None;
            machine.frozen = false;
        })?;
        self.tidy(&folder, &mut machine)
    }

    fn has_network_start(&self) -> bool {
        true
    }

    fn press_button(&self, machine: &str) -> Result<()> {
        let (folder, machine) = self.find(machine)?;
        let mut control = Self::control(&folder, &machine)?;
        control.ask("system_powerdown", json!({})).map(drop)
    }

    fn eject(&self, machine: &str) -> Result<()> {
        let (folder, mut machine) = self.find(machine)?;
        if machine.process(&folder).is_some() {
            let order = json!({ "id": "drive", "force": true });
            Self::control(&folder, &machine)?.ask("eject", order)?;
        }
        self.change(&folder, &mut machine, |machine| machine.disc = None)
    }

    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()> {
        let (folder, mut machine) = self.find(machine)?;
        if machine.windows {
            // It has all of it from its start, and goes on in each point with what it had there.
            let is_kept = machine.points.iter().any(|point| point.has_memory);
            if is_kept || machine.resume.is_some() || machine.process(&folder).is_some() {
                return Ok(());
            }
            return self.change(&folder, &mut machine, |machine| {
                machine.memory_mib = memory_mib;
                machine.memory_limit_mib = memory_mib;
            });
        }
        let memory_mib = memory_mib.min(machine.memory_limit_mib);
        if machine.process(&folder).is_some() {
            let order = json!({ "value": memory_mib * 1024 * 1024 });
            Self::control(&folder, &machine)?.ask("balloon", order)?;
        }
        self.change(&folder, &mut machine, |machine| {
            machine.memory_mib = memory_mib;
        })
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let mut machines = self.find_all(machines)?;
        let kept = self
            .freeze(&mut machines)
            .and_then(|()| self.keep_all(&mut machines, point));
        self.unfreeze(&mut machines)?;
        kept
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let mut machines = self.find_all(machines)?;
        for (folder, machine) in &machines {
            Self::cut(folder, machine)?;
        }
        for (folder, machine) in &mut machines {
            let known = machine.points.iter().find(|known| known.name == point);
            let known = known.ok_or_else(|| failed(&machine.name, "no such point"))?;
            let resume = known.has_memory.then(|| point.to_string());
            for (_, file) in machine.disks() {
                let disk = folder.join(file);
                run(DISK_TOOL, &["snapshot", "-a", point, text(&disk)?])?;
            }
            self.change(folder, machine, |machine| {
                machine.resume = resume;
                machine.frozen = false;
            })?;
            self.tidy(folder, machine)?;
        }
        Ok(())
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        let (folder, mut machine) = self.find(machine)?;
        // If it is where the machine has to go on, it is deleted once it has gone on.
        self.change(&folder, &mut machine, |machine| {
            let count = machine.points.len();
            machine.points.retain(|known| known.name != point);
            if machine.points.len() < count {
                machine.stale.push(point.to_string());
            }
        })?;
        self.tidy(&folder, &mut machine)
    }

    fn remove_machine(&self, machine: &str, folder: &Path) -> Result<()> {
        let machine = match Machine::read(folder, machine) {
            Ok(machine) => machine,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        Self::cut(folder, &machine)?;
        Ok(machine.remove_files(folder)?)
    }

    fn remove_network(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn connect(&self, id: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>> {
        if let Some(agent) = self.agent(id)? {
            return Ok(Box::new(Line::open(Arc::new(agent), port, wait)?));
        }
        let silent = |error| Error::new(Code::NoAnswer, error);
        let number = id.parse().map_err(|_| Error::new(Code::NotFound, id))?;
        let stream = socket::connect(number, port, PATIENCE_TO_CONNECT).map_err(silent)?;
        stream.set_read_timeout(Some(wait))?;
        stream.set_write_timeout(Some(wait))?;
        Ok(Box::new(stream))
    }

    fn runs_windows(&self) -> bool {
        true
    }

    fn has_line(&self) -> bool {
        true
    }

    fn resizes_windows(&self) -> bool {
        false
    }

    fn press_key(&self, machine: &str, key: Key) -> Result<()> {
        let (folder, machine) = self.find(machine)?;
        let keys = json!([{ "type": "qcode", "data": key.name() }]);
        let mut control = Self::control(&folder, &machine)?;
        control.ask("send-key", json!({ "keys": keys })).map(drop)
    }

    fn has_screens(&self) -> bool {
        viewer().is_some()
    }

    fn show_screen(&self, machine: &str) -> Result<()> {
        let (folder, machine) = self.find(machine)?;
        let viewer = viewer().ok_or_else(|| failed(VIEWER, "it is not installed"))?;
        // The path of a socket cannot be long.
        let process = Command::new(viewer)
            .arg(format!("./{}", machine.file(SCREEN)))
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // It goes on when the application is closed.
            .process_group(0)
            .spawn();
        process.map(reap).map_err(|error| failed(VIEWER, error))
    }

    fn has_console(&self) -> bool {
        true
    }

    fn console(&self, machine: &str, wait: Duration) -> Result<Box<dyn Stream>> {
        let (folder, machine) = self.find(machine)?;
        let stream = open_socket(&folder, &machine.file(SERIAL))
            .and_then(|stream| {
                stream.set_read_timeout(Some(wait))?;
                stream.set_write_timeout(Some(PATIENCE_TO_CONNECT))?;
                Ok(stream)
            })
            .map_err(|error| Error::new(Code::NoAnswer, error))?;
        Ok(Box::new(stream))
    }

    fn proxy(&self, machine: &str, port: u32) -> String {
        if self.agent(machine).is_ok_and(|agent| agent.is_some()) {
            return super::enter_command(&self.program, &self.root, self.name(), machine, port);
        }
        // SSH gives it to a shell, after changing what goes after each "%".
        let program = self.program.display().to_string();
        let program = program.replace('\'', r"'\''").replace('%', "%%");
        format!("'{program}' {ENTER_OPTION} {machine} {port}")
    }

    fn keeps_clock(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_qemu_says_of_itself_is_understood() {
        let said = "QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)\nCopyright";
        assert_eq!(version(said), Some((8, 2)));
        assert_eq!(version("QEMU emulator version 10.2.1"), Some((10, 2)));
        assert_eq!(version(""), None);
        let said = "pc                   Standard PC (i440FX + PIIX, 1996) (alias of pc-i440fx-8.2)\n\
                    q35                  Standard PC (Q35 + ICH9, 2009) (alias of pc-q35-8.2)\n\
                    pc-q35-8.2           Standard PC (Q35 + ICH9, 2009)\n";
        assert_eq!(model(said), Some("pc-q35-8.2"));
        assert_eq!(model("none"), None);
    }
}
