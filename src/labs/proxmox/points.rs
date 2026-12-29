//! The points of a lab, which are taken with the machines in the same moment.

use super::machines::Machine;
use super::server::Server;
use super::{Proxmox, START, TO_DISK, server};
use crate::error::{Code, Error, Result};
use crate::labs::provider::Power;

/// The points of the server cannot begin with a digit.
pub(super) fn point_name(point: &str) -> String {
    format!("p{point}")
}

/// Whether a saved machine does not go on because of its memory, which is only of use whole and with the
/// same processor.
fn is_memory_lost(said: &str) -> bool {
    let others = ["Cannot allocate memory", "Failed to get"];
    let is_refused = said.contains("QEMU exited") && !others.iter().any(|one| said.contains(one));
    let is_missing = |line: &str| {
        ["volume '", "-state-", "does not exist"]
            .iter()
            .all(|part| line.contains(part))
    };
    is_refused || said.lines().any(is_missing)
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
        Self::go_on_saved(server, &those(Power::Saved))?;
        Self::run_all(server, &those(Power::Moving), "status/resume", &[])
    }

    fn go_on_saved(server: &Server, machines: &[Machine]) -> Result<()> {
        if machines.is_empty() {
            return Ok(());
        }
        Self::run_all(server, machines, START, &[]).map_err(|error| {
            match is_memory_lost(&error.detail) {
                true => Error::new(Code::LostMemory, error.detail),
                false => error,
            }
        })?;
        // With a damaged memory, the server says that it has gone on, and finding the machine turns it off.
        let names: Vec<_> = machines.iter().map(|one| one.name.as_str()).collect();
        let mut found = Self::find_all(server, &names)?.into_iter();
        match found.find(|machine| machine.power == Power::Off) {
            Some(off) => Err(Error::new(Code::LostMemory, off.name)),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_memory_is_only_lost_when_it_is_what_fails() {
        // What a real server says.
        let resumed = "Resuming suspended VM\nactivating and using 'labs:100/vm-100-state-suspend-2026-12-29.raw' as vmstate\n";
        let ends =
            |why: &str| format!("{resumed}kvm: {why}\nstart failed: QEMU exited with code 1");
        assert!(is_memory_lost(&ends(
            "Host doesn't support requested features"
        )));
        assert!(is_memory_lost(&ends(
            "Restoring resisters after init: Failed to set special registers: Invalid argument"
        )));
        assert!(is_memory_lost(
            "Resuming suspended VM\nvolume 'labs:100/vm-100-state-suspend-2026-12-29.raw' does not exist"
        ));
        assert!(!is_memory_lost(&ends(
            "cannot set up guest memory 'pc.ram': Cannot allocate memory"
        )));
        assert!(!is_memory_lost(&ends(
            "-blockdev: Failed to get \"write\" lock"
        )));
        assert!(!is_memory_lost(&format!(
            "{resumed}bridge 'labs' does not exist"
        )));
        assert!(!is_memory_lost(
            "volume 'labs:100/vm-100-disk-1.qcow2' does not exist"
        ));
    }
}
