//! The files of the disks of a machine.

use std::fs::{self};
use std::path::Path;

use serde_json::Value;
use standard::certification::list;

use super::programs::{failed, run};
use super::{DISK_TOOL, firmware};
use crate::error::{Code, Error, Result};

pub(super) fn text(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::new(Code::Files, path.display()))
}

pub(super) fn create_disk(path: &str, size_gib: u64) -> Result<()> {
    let size = format!("{size_gib}G");
    run(DISK_TOOL, &["create", "-q", "-f", "qcow2", path, &size]).map(drop)
}

/// A disk that only has what changes from another one. Without a size, it has the same.
pub(super) fn create_disk_over(base: &Path, path: &str, size: &[&str]) -> Result<()> {
    let base = text(base)?;
    let arguments = [
        "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", base, path,
    ];
    run(DISK_TOOL, &[&arguments, size].concat()).map(drop)
}

/// Leaves a disk as the base of others. Its tool ends before everything is really in the disk of the computer,
/// and after a power cut nobody would notice what is missing.
pub(super) fn protect(disk: &Path) -> Result<()> {
    fs::File::open(disk)?.sync_all()?;
    let mut permissions = fs::metadata(disk)?.permissions();
    permissions.set_readonly(true);
    Ok(fs::set_permissions(disk, permissions)?)
}

/// What the firmware of a machine remembers, which begins as its template.
pub(super) fn write_settings(template: &firmware::File, path: &str) -> Result<()> {
    let (from, format) = (text(&template.path)?, &template.format);
    let arguments = ["convert", "-f", format, "-O", "qcow2", from, path];
    run(DISK_TOOL, &arguments).map(drop)
}

pub(super) fn facts(disk: &Path) -> Result<Value> {
    // A machine that is on can be using it.
    let said = run(DISK_TOOL, &["info", "-U", "--output=json", text(disk)?])?;
    serde_json::from_str(&said).map_err(|error| failed(DISK_TOOL, error))
}

pub(super) fn has_moment(disk: &Path, tag: &str) -> Result<bool> {
    let facts = facts(disk)?;
    Ok(list(&facts["snapshots"])
        .iter()
        .any(|moment| moment["name"] == tag))
}
