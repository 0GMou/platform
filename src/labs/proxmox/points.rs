//! The points of a lab, which are taken with the machines in the same moment.

use super::machines::Machine;
use super::server::Server;
use super::{Proxmox, START, TO_DISK, server};
use crate::error::Result;
use crate::labs::provider::Power;

/// The points of the server cannot begin with a digit.
pub(super) fn point_name(point: &str) -> String {
    format!("p{point}")
}

impl Proxmox {
    pub(super) fn save_all(server: &Server, machines: &[Machine]) -> Result<()> {
        // Frozen all at once, none notices that another one is no longer there.
        Self::run_all(server, machines, "status/suspend", &[])?;
        Self::run_all(server, machines, "status/suspend", TO_DISK)
    }

    /// Makes a point of several machines that are on. The server keeps each one when it ends copying
    /// it, and what one of them had already received from another one would be missing in the other.
    /// Frozen before, all of them are kept as they were at the same time.
    pub(super) fn add_common_point(
        server: &Server,
        machines: &[Machine],
        fields: server::Fields,
    ) -> Result<()> {
        Self::run_all(server, machines, "status/suspend", &[])?;
        let done = Self::run_all(server, machines, "snapshot", fields);
        let names: Vec<_> = machines.iter().map(|one| one.name.as_str()).collect();
        // It takes them out of where the server leaves them, whether or not there is a point.
        let machines = Self::find_all(server, &names)?;
        Self::go_on(server, &machines)?;
        done
    }

    /// Makes machines that are saved or frozen go on where they were.
    pub(super) fn go_on(server: &Server, machines: &[Machine]) -> Result<()> {
        let those = |power: Power| -> Vec<Machine> {
            let those = machines.iter().filter(|machine| machine.power == power);
            those.cloned().collect()
        };
        Self::run_all(server, &those(Power::Saved), START, &[])?;
        Self::run_all(server, &those(Power::Moving), "status/resume", &[])
    }
}
