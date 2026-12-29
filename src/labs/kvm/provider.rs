//! What the application asks of any provider, done with QEMU.

use std::fs::File;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::files::{
    create_disk, create_disk_over, facts, free_memory, has_moment, protect, text, write_settings,
};
use super::machine::{Card, MEMORY, Machine, SAVED, SCREEN, SERIAL};
use super::programs::{failed, newest_model, reap, run, run_while, version, viewer};
use super::{
    DISK_TOOL, EMULATOR, ENTER_OPTION, Kvm, OLDEST, PATIENCE_TO_CONNECT, VIEWER, firmware,
    new_number, open_socket, socket,
};
use crate::error::{Code, Error, Result};
use crate::labs::computer;
use crate::labs::line::Line;
use crate::labs::provider::{
    Capacity, Firmware, Found, Installer, Inventory, Key, NewMachine, Power, Provider, Stream,
};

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

    fn shows_limit(&self) -> bool {
        true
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
        say: &mut dyn FnMut(u64, u64) -> Result<()>,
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
        run_while(DISK_TOOL, &arguments, || say(0, 0)).map_err(|error| match error.code {
            Code::Hypervisor => Error::new(Code::InvalidImage, error.detail),
            _ => error,
        })?;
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
        let uefi = match new.firmware {
            Firmware::Bios => None,
            _ => Some(firmware::find().ok_or_else(|| Error::new(Code::NoKvm, "OVMF"))?),
        };
        let machine = Machine {
            name: new.name.to_string(),
            number: new_number(),
            model,
            firmware: uefi.as_ref().map(|uefi| uefi.code.clone()),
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
                if let Some(uefi) = &uefi {
                    write_settings(&uefi.settings, path)?;
                }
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
            firmware: Some(firmware.code),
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
        let disk = new.folder.join(machine.file(&format!("{MEMORY}.qcow2")));
        create_disk(text(&disk)?, new.disk_gib)?;
        let settings = new.folder.join(machine.file("settings.qcow2"));
        write_settings(&firmware.settings, text(&settings)?)?;
        Ok(disk)
    }

    fn can_keep(&self) -> bool {
        true
    }

    fn keep(
        &self,
        machine: &str,
        target: &Path,
        say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<Vec<PathBuf>> {
        let (folder, machine) = self.find(machine)?;
        let disks = machine.disks().into_iter();
        let disks = disks.filter(|(name, _)| name != "settings");
        let disks = disks.map(|(name, file)| {
            let copy = target.with_extension(format!("{name}.qcow2"));
            let disk = folder.join(file);
            let arguments = ["convert", "-f", "qcow2", "-O", "qcow2"];
            let arguments = [&arguments[..], &[text(&disk)?, text(&copy)?]].concat();
            run_while(DISK_TOOL, &arguments, || say(0, 0))?;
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
                // Whoever waits for it to be off can need its memory.
                (None, None) if machine.is_leaving(&folder) => Power::Moving,
                (None, None) => Power::Off,
            },
            id: machine.number.to_string(),
            memory_mib: machine.memory_mib,
            points: machine.points.into_iter().map(|point| point.name).collect(),
            name: machine.name,
        });
        Ok(Inventory {
            machines: machines.collect(),
            ..Inventory::default()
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
        if let Some(moment) = &machine.resume {
            // It has nothing newer than that, but turning it on could have stopped with its disk bigger.
            for (name, file) in machine.disks() {
                let disk = folder.join(file);
                if has_moment(&disk, moment)? {
                    run(DISK_TOOL, &["snapshot", "-a", moment, text(&disk)?])?;
                    if name == MEMORY {
                        free_memory(&disk, machine.memory_limit_mib * 1024 * 1024)?;
                    }
                }
            }
        }
        self.change(&folder, &mut machine, |machine| {
            machine.resume = None;
            machine.frozen = false;
        })?;
        self.tidy(&folder, &mut machine)
    }

    /// QEMU does not promise that a processor goes on well where it was if it had machines inside.
    fn keeps_nested(&self) -> bool {
        false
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
            let memory_mib = known.memory_mib.unwrap_or(machine.memory_mib);
            for (_, file) in machine.disks() {
                let disk = folder.join(file);
                run(DISK_TOOL, &["snapshot", "-a", point, text(&disk)?])?;
            }
            self.change(folder, machine, |machine| {
                machine.resume = resume;
                machine.memory_mib = memory_mib;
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

    fn press(&self, machine: &str, key: Key) -> Result<()> {
        let (folder, machine) = self.find(machine)?;
        let code = match key {
            Key::Enter => "ret",
            Key::Up => "up",
        };
        let keys = json!([{ "type": "qcode", "data": code }]);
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
            return crate::labs::enter_command(
                &self.program,
                &self.root,
                self.name(),
                machine,
                port,
            );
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
