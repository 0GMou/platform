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

/// Takes out of a disk the memory of the moment to which it has just gone back, when no machine is going to go on
/// from it. It would only take room, and the next one would be slow to keep.
pub(super) fn free_memory(disk: &Path, memory: u64) -> Result<()> {
    let (size, grown) = sizes(&facts(disk)?, memory).ok_or_else(|| failed(DISK_TOOL, "info"))?;
    let resize = |size: u64| {
        let size = size.to_string();
        let order = ["resize", "-q", "-f", "qcow2", "--shrink"];
        run(DISK_TOOL, &[&order[..], &[text(disk)?, &size]].concat())
    };
    // If it cannot grow, the memory only stays there. With another size it would be another disk.
    let _ = resize(grown);
    resize(size).map(drop)
}

/// Size of a disk, and the one with which it covers the memory that is kept after its end. That memory
/// begins where a table of its format does. Each table is a cluster with an entry of 8 bytes for each cluster.
pub(super) fn sizes(image: &Value, memory: u64) -> Option<(u64, u64)> {
    let size = image["virtual-size"].as_u64()?;
    let cluster = image["cluster-size"].as_u64()?;
    let table = cluster * (cluster / 8);
    // With the memory goes how its devices are, which is much less than a table.
    let own = memory + table;
    let kept = list(&image["snapshots"]).iter();
    let kept = kept.filter_map(|moment| moment["vm-state-size"].as_u64());
    let longest = kept.fold(own, u64::max);
    let grown = size.next_multiple_of(table) + longest.next_multiple_of(table);
    Some((size, grown))
}

pub(super) fn has_moment(disk: &Path, tag: &str) -> Result<bool> {
    let facts = facts(disk)?;
    Ok(list(&facts["snapshots"])
        .iter()
        .any(|moment| moment["name"] == tag))
}
