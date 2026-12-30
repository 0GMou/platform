//! Labs: the machines in which the exercises happen, from their creation until nothing is left.

mod account;
mod actions;
mod agent;
pub mod aws;
mod budget;
pub mod clean;
mod cloud;
pub mod cml;
mod computer;
pub mod consent;
pub mod console;
pub mod container;
pub mod device;
pub mod environments;
mod erase;
mod exams;
pub mod given;
pub mod guest;
#[cfg(windows)]
pub mod hyperv;
pub mod images;
pub mod kept;
mod keys;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod kvm;
pub mod lab;
mod line;
mod making;
pub mod oci;
pub mod own;
pub mod pages;
mod plain;
pub mod provider;
pub mod proxmox;
pub mod ranges;
mod remote;
mod room;
mod seed;
pub mod support;
pub mod trial;
mod turns;
mod unattended;
pub mod windows;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::{fs, io};

use crate::activity::Task;
use crate::app::App;
use crate::connections::Connections;
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, patiently};

use turns::Turn;
pub use turns::Turns;

/// The machines in which nothing can be looked at, and why.
pub type Silent = BTreeMap<String, Error>;

/// Ports of the internal channel in which a machine listens. Only its administrator can use them.
pub const AGENT_PORT: u32 = 1000;
pub const ACCESS_PORT: u32 = 1022;
/// The one of the simulator that the application installs.
pub const SIMULATOR_PORT: u32 = 1443;

/// Option with which the application takes the terminal of the learner to a machine of another
/// computer. It is what the settings of SSH call.
pub const ENTER_OPTION: &str = "--enter-remote";

/// Command that does it. `root` is the folder of the application.
fn enter_command(
    program: &Path,
    root: &Path,
    environment: &str,
    machine: &str,
    port: u32,
) -> String {
    let path = |path: &Path| {
        // A shell reads it after SSH.
        let path = keys::written(path);
        match cfg!(windows) {
            true => format!("\"{path}\""),
            false => format!("'{}'", path.replace('\'', r"'\''")),
        }
    };
    let (program, root) = (path(program), path(root));
    format!("{program} {ENTER_OPTION} {root} {environment} {machine} {port}")
}

/// What that command does.
pub fn enter(root: &Path, environment: &str, machine: &str, port: u32) -> Result<()> {
    let paths = Paths::create(root)?;
    let connections = Connections::new(&paths, Box::new(crate::system::keys::Own));
    match environment {
        proxmox::NAME => proxmox::Proxmox::new(&paths, Arc::new(connections)).enter(machine, port),
        aws::NAME => aws::Amazon::new(&paths, Arc::new(connections)).enter(machine, port),
        oci::NAME => oci::Oracle::new(&paths, Arc::new(connections)).enter(machine, port),
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        "kvm" => kvm::Kvm::new(&paths).enter(machine, port),
        _ => Err(Error::new(Code::NoEnvironment, environment)),
    }
}

/// Parts of the work with a lab, with the name they have in the texts of the interface.
pub const STAGES: [&str; 25] = [
    "cancel",
    "wait",
    "verify",
    "download",
    "install",
    "unpack",
    "import",
    "create",
    "start",
    "configure",
    "prepare",
    "solve",
    "apply",
    "keep",
    "point",
    "restore",
    "restart",
    "again",
    "check",
    "stop",
    "release",
    "delete",
    "copy",
    "set-up",
    "simulator",
];

/// The parts in which something that was cancelled is undone. They go on until the end.
pub const UNDOING: [&str; 3] = ["release", "restore", "delete"];

/// An operation with a lab while it runs.
pub struct Work<'a> {
    pub app: &'a App,
    pub task: &'a Task,
    /// What it keeps reserved.
    pub place: &'a str,
    /// Why what a deleted lab had outside could not be given back. It does not stop anything, but the
    /// learner has to know it at the end, whatever that is.
    pub unreleased: &'a Mutex<Option<Error>>,
}

impl Work<'_> {
    /// The same for what has to be done in any case, also when the learner has cancelled the rest.
    pub fn undoing(&self) -> Work<'_> {
        Work { place: "", ..*self }
    }

    /// Fails when the learner has cancelled it.
    pub fn check(&self) -> Result<()> {
        self.app.check_cancelled(self.place)
    }

    pub fn stage(&self, name: &str) {
        debug_assert!(STAGES.contains(&name), "{name}");
        self.app.set_stage(self.place, name, None);
    }

    /// Waits while another lab prepares the same thing. The learner sees it, and can cancel it.
    fn turn(&self, name: &str) -> Result<Turn<'_>> {
        self.app.importing.take(name, || {
            self.stage("wait");
            self.check()
        })
    }

    /// Without a total, nobody knows how much there is left, and nothing is shown.
    pub fn progress(&self, done: u64, total: u64) {
        if let Some(percent) = done.saturating_mul(100).checked_div(total) {
            self.app.set_progress(self.place, percent.min(100));
        }
    }

    pub fn log(&self, line: &str) {
        self.task.log(line);
    }

    /// Deletes a file that is not needed anymore. It can be left behind, because its folder is deleted later,
    /// and what has already been done is worth more.
    fn discard(&self, file: &Path) {
        match patiently(|| fs::remove_file(file)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                self.log(&format!("{}: {error}", file.display()));
            }
            _ => {}
        }
    }

    /// How it ends for the learner, with what could not be given back.
    fn end(&self, result: Result<()>) -> Result<()> {
        let unreleased = self.unreleased.lock().unwrap().take();
        let Some(unreleased) = unreleased else {
            return result;
        };
        match result {
            Err(mut error) if error.code != Code::Cancelled => {
                error.detail = format!("{}\n{}", error.detail, unreleased.detail);
                error.facts[Code::NotReleased.name()] = true.into();
                Err(error)
            }
            _ => Err(unreleased),
        }
    }
}
