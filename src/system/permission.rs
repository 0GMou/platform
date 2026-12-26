//! The permission to use Hyper-V. Whoever has it can do almost as much as an administrator, so the
//! application remembers that it gave it, to take it back when the learner leaves.

use std::fs;
use std::path::PathBuf;

use crate::app::App;
use crate::error::Result;
use crate::paths::{Paths, write_whole};

/// What preparing Hyper-V has done.
pub struct Prepared {
    /// What is left for the learner to do.
    pub next: &'static str,
    /// Whether the learner did not have the permission.
    pub is_new: bool,
}

fn mark(paths: &Paths) -> PathBuf {
    paths.data.join("hyper-v")
}

/// Whether the learner has the permission because of the application.
pub fn is_given(paths: &Paths) -> bool {
    mark(paths).is_file()
}

/// Takes it back. Windows asks the learner, who can say no.
#[cfg(windows)]
pub fn take_back(paths: &Paths) -> Result<()> {
    if is_given(paths) {
        crate::labs::hyperv::prepare::leave()?;
        fs::remove_file(mark(paths))?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn take_back(_: &Paths) -> Result<()> {
    Ok(())
}

impl App {
    /// Turns Hyper-V on, and returns what is left for the learner to do.
    pub fn prepare_hyper_v(&self) -> Result<&'static str> {
        let done = self.desktop.prepare_hyper_v()?;
        if done.is_new {
            write_whole(&mark(&self.paths), b"")?;
        }
        Ok(done.next)
    }
}
