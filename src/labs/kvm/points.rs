//! The points of a lab, which are taken with the machines in the same moment.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::files::{has_moment, text};
use super::machine::{Machine, Point};
use super::programs::run;
use super::qmp::Control;
use super::{DISK_TOOL, Kvm};
use crate::error::Result;

impl Kvm {
    /// Deletes from the disks the moments that nothing needs.
    pub(super) fn tidy(&self, folder: &Path, machine: &mut Machine) -> Result<()> {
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
    pub(super) fn keep(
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

    pub(super) fn freeze(&self, machines: &mut [(PathBuf, Machine)]) -> Result<()> {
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

    pub(super) fn unfreeze(&self, machines: &mut [(PathBuf, Machine)]) -> Result<()> {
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

    pub(super) fn keep_all(&self, machines: &mut [(PathBuf, Machine)], point: &str) -> Result<()> {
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
                    memory_mib: Some(machine.memory_mib),
                });
            })?;
        }
        Ok(())
    }
}
