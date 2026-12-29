//! Launching the process of a machine, ending it and going on with one that was kept.

use std::fs::{self, File};
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;
use std::{io, thread};

use super::machine::{LINE, MEMORY, Machine, NUMBER, SERIAL};
use super::programs::{failed, kill, reap};
use super::qmp::Control;
use super::{EMULATOR, Kvm, PATIENCE, PAUSE, network, once_free, open_socket};
use crate::error::{Code, Error, Result};

impl Kvm {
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
        // QEMU can write it too, but it deletes it before its memory is free.
        let number = folder.join(machine.file(NUMBER));
        if let Err(error) = fs::write(number, process.id().to_string()) {
            // Without it, nobody would know that this machine is on.
            process.kill()?;
            process.wait()?;
            return Err(error.into());
        }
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
    pub(super) fn launch_saved(&self, folder: &Path, machine: &Machine) -> Result<Control> {
        let mut control = once_free(|| Self::launch(folder, machine))?;
        let Some(moment) = &machine.resume else {
            return Ok(control);
        };
        let loaded = control.work("snapshot-load", machine.moment(moment));
        // With a memory that is of no use to it, QEMU says so or ends.
        let loaded = loaded.map_err(|error| match error.code {
            Code::Hypervisor => Error::new(Code::LostMemory, error.detail),
            _ => error,
        });
        // If this is cut, the machine still has to go on from the same moment, with which its disk has its size.
        let ready = loaded.and_then(|()| control.free_memory(MEMORY));
        if let Err(error) = ready {
            control.quit();
            Self::end(folder, machine)?;
            return Err(error);
        }
        Ok(control)
    }

    /// Waits until the process of a machine ends, and otherwise kills it.
    pub(super) fn end(folder: &Path, machine: &Machine) -> Result<()> {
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
        // Whatever comes next could need the memory that it had.
        while machine.is_leaving(folder) && start.elapsed() < PATIENCE {
            thread::sleep(PAUSE);
        }
        Ok(())
    }

    pub(super) fn cut(folder: &Path, machine: &Machine) -> Result<()> {
        if let Some(process) = machine.process(folder) {
            kill(process);
        }
        Self::end(folder, machine)
    }

    /// Makes sure that the process of the networks of a lab is alive. It stays so while what this
    /// returns exists.
    pub(super) fn carry_networks(&self, folder: &Path) -> Result<UnixStream> {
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
}
