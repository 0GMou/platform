//! Labs: the machines in which the exercises happen, from their creation until nothing is left.

mod actions;
pub mod disk;
mod exams;
pub mod guest;
#[cfg(windows)]
pub mod hyperv;
pub mod images;
pub mod iso;
mod keys;
pub mod lab;
mod making;
pub mod provider;
mod room;
mod seed;
pub mod support;

use std::sync::Arc;

use crate::activity::Task;
use crate::app::App;
use crate::error::Result;
use provider::Provider;

/// Ports of the internal channel in which a machine listens. Only its administrator can use them.
pub const AGENT_PORT: u32 = 1000;
pub const ACCESS_PORT: u32 = 1022;

/// Parts of the work with a lab, with the name they have in the texts of the interface.
pub const STAGES: [&str; 13] = [
    "download",
    "unpack",
    "import",
    "create",
    "start",
    "configure",
    "prepare",
    "point",
    "restore",
    "restart",
    "check",
    "stop",
    "delete",
];

/// The environment of this computer, if there is one.
pub fn default_provider() -> Option<Arc<dyn Provider>> {
    #[cfg(windows)]
    return Some(Arc::new(hyperv::HyperV::default()));
    #[cfg(not(windows))]
    None
}

/// An operation with a lab while it runs.
pub struct Work<'a> {
    pub app: &'a App,
    pub task: &'a Task,
    /// What it keeps reserved.
    pub place: &'a str,
}

impl Work<'_> {
    /// Fails when the learner has cancelled it.
    pub fn check(&self) -> Result<()> {
        self.app.check_cancelled(self.place)
    }

    pub fn stage(&self, name: &str) {
        debug_assert!(STAGES.contains(&name), "{name}");
        self.app.set_stage(self.place, name, None);
    }

    pub fn progress(&self, done: u64, total: u64) {
        let percent = (done * 100).checked_div(total).unwrap_or(0).min(100);
        self.app.set_progress(self.place, percent);
    }

    pub fn log(&self, line: &str) {
        self.task.log(line);
    }
}
