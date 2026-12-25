//! What this computer has free, for the environments that take it from here.

use std::io;
use std::path::Path;
use std::thread::available_parallelism;

use super::provider::Capacity;
use crate::error::Result;

const MIB: u64 = 1024 * 1024;

/// `folder` tells which disk matters.
pub fn capacity(folder: &Path) -> Result<Capacity> {
    Ok(Capacity {
        memory_mib: free_memory()?,
        processors: available_parallelism()?.get() as u64,
        disk_mib: free_disk(folder)?,
    })
}

#[cfg(target_os = "linux")]
fn free_memory() -> Result<u64> {
    let facts = std::fs::read_to_string("/proc/meminfo")?;
    let mut lines = facts.lines();
    let free = lines.find_map(|line| line.strip_prefix("MemAvailable:"));
    let free = free.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
    let free = free.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    Ok(free / 1024)
}

#[cfg(unix)]
fn free_disk(folder: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let folder = std::ffi::CString::new(folder.as_os_str().as_bytes());
    let folder = folder.map_err(io::Error::other)?;
    // SAFETY: the text lives until the call ends, which only writes in the structure.
    let facts = unsafe {
        let mut facts: libc::statvfs = std::mem::zeroed();
        match libc::statvfs(folder.as_ptr(), &mut facts) {
            0 => facts,
            _ => return Err(io::Error::last_os_error().into()),
        }
    };
    // Their types are not the same in every system.
    #[allow(clippy::unnecessary_cast)]
    Ok(facts.f_bavail as u64 * facts.f_frsize as u64 / MIB)
}

#[cfg(windows)]
fn free_memory() -> Result<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the structure says its size, and the call only writes in it.
    unsafe {
        let mut facts: MEMORYSTATUSEX = std::mem::zeroed();
        facts.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        match GlobalMemoryStatusEx(&mut facts) {
            0 => Err(io::Error::last_os_error().into()),
            _ => Ok(facts.ullAvailPhys / MIB),
        }
    }
}

#[cfg(windows)]
fn free_disk(folder: &Path) -> Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let folder: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    let none = std::ptr::null_mut();
    // SAFETY: the text lives until the call ends, which only writes in the number.
    match unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut free, none, none) } {
        0 => Err(io::Error::last_os_error().into()),
        _ => Ok(free / MIB),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn free_memory() -> Result<u64> {
    Err(io::Error::from(io::ErrorKind::Unsupported).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(windows, target_os = "linux"))]
    fn this_computer_has_something_free() {
        let free = capacity(&std::env::temp_dir()).unwrap();
        assert!(free.memory_mib > 0 && free.processors > 0 && free.disk_mib > 0);
    }
}
