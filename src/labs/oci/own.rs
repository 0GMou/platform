//! What the labs already take in the account.

use serde_json::Value;

use super::free::Amount;
use super::{COPY, Cloud, DISK, FIRST_COPY, FIRST_DISK, MACHINE, free};
use crate::error::Result;

/// What the labs have, as the cloud says it.
pub(super) struct Own {
    pub(super) machines: Vec<Value>,
    first_disks: Vec<Value>,
    pub(super) disks: Vec<Value>,
    pub(super) copies: Vec<Value>,
}

impl Own {
    /// What the part of it that is wanted takes.
    pub(super) fn amount(&self, is_wanted: impl Fn(&Value) -> bool) -> Amount {
        let machines = self.machines.iter().filter(|one| is_wanted(one));
        let sizes = machines.clone().map(size_of);
        // One that has just been asked for may not have its disk yet.
        let promised = machines.map(|one| &one["sourceDetails"]["bootVolumeSizeInGBs"]);
        let promised = promised.map(|size| free::disk(size.as_u64().unwrap_or(0)));
        let sum = |disks: &[Value]| -> u64 {
            let wanted = disks.iter().filter(|one| is_wanted(one));
            let sizes = wanted.map(|one| one["sizeInGBs"].as_u64().unwrap_or(0));
            sizes.map(free::disk).sum()
        };
        Amount {
            disk_gib: sum(&self.first_disks).max(promised.sum()) + sum(&self.disks),
            copies: self.copies.iter().filter(|one| is_wanted(one)).count() as u64,
            ..sizes.fold(Amount::default(), Amount::plus)
        }
    }
}

/// The processors and the memory of a machine.
pub(super) fn size_of(machine: &Value) -> Amount {
    let size = |name: &str| machine["shapeConfig"][name].as_f64().unwrap_or(0.0).ceil() as u64;
    Amount {
        processors: size("ocpus"),
        memory_gib: size("memoryInGBs"),
        ..Amount::default()
    }
}

impl Cloud {
    /// Everything that the labs have and that is free only up to a point.
    pub(super) fn own(&self) -> Result<Own> {
        Ok(Own {
            machines: self.all(MACHINE, "")?,
            first_disks: self.all(FIRST_DISK, "")?,
            disks: self.all(DISK, "")?,
            copies: [self.all(FIRST_COPY, "")?, self.all(COPY, "")?].concat(),
        })
    }
}
