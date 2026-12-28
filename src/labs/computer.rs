//! What this computer has free, for the environments that take it from here.

use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::thread::available_parallelism;

use super::provider::Capacity;
use super::room;
use crate::error::{Code, Result};

const MIB: u64 = 1024 * 1024;

/// `folder` tells which disk matters.
pub fn capacity(folder: &Path) -> Result<Capacity> {
    Ok(Capacity {
        memory_mib: memory()?.free,
        processors: available_parallelism()?.get() as u64,
        disk_mib: free_disk(folder)?,
    })
}

/// All the memory of this computer in MiB, whoever has it.
pub fn whole_memory() -> Result<u64> {
    Ok(memory()?.whole)
}

/// In MiB.
struct Memory {
    free: u64,
    whole: u64,
}

/// Space in MiB that is left for the learner while something of unknown size is written.
const DISK_RESERVE: u64 = 2048;

/// Fails before a disk is full. What is compressed can say anything of its size.
pub fn check_disk(folder: &Path) -> Result<()> {
    room::check(Code::NotEnoughDisk, DISK_RESERVE, free_disk(folder)?)
}

#[cfg(target_os = "linux")]
fn memory() -> Result<Memory> {
    let facts = std::fs::read_to_string("/proc/meminfo")?;
    let find = |name: &str| {
        let line = facts.lines().find_map(|line| line.strip_prefix(name));
        let amount = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
        let amount = amount.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
        Ok::<_, io::Error>(amount / 1024)
    };
    Ok(Memory {
        free: find("MemAvailable:")?,
        whole: find("MemTotal:")?,
    })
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

/// The addresses of this computer. One of them could be public, and be reached through the internet.
#[cfg(target_os = "linux")]
pub fn own_addresses() -> Vec<Ipv4Addr> {
    addresses(&std::fs::read_to_string("/proc/net/fib_trie").unwrap_or_default())
}

#[cfg(not(target_os = "linux"))]
pub fn own_addresses() -> Vec<Ipv4Addr> {
    Vec::new()
}

/// In that file, the kind of an address goes in the line after it.
#[cfg(any(target_os = "linux", test))]
fn addresses(routes: &str) -> Vec<Ipv4Addr> {
    let lines = routes.lines().zip(routes.lines().skip(1));
    let own = lines.filter(|(_, kind)| kind.trim() == "/32 host LOCAL");
    own.filter_map(|(line, _)| line.trim().strip_prefix("|-- ")?.parse().ok())
        .collect()
}

#[cfg(windows)]
fn memory() -> Result<Memory> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the structure says its size, and the call only writes in it.
    unsafe {
        let mut facts: MEMORYSTATUSEX = std::mem::zeroed();
        facts.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        match GlobalMemoryStatusEx(&mut facts) {
            0 => Err(io::Error::last_os_error().into()),
            _ => Ok(Memory {
                free: facts.ullAvailPhys / MIB,
                whole: facts.ullTotalPhys / MIB,
            }),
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
fn memory() -> Result<Memory> {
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
        assert!(whole_memory().unwrap() > free.memory_mib);
    }

    #[test]
    fn the_addresses_of_this_computer_are_known() {
        let routes = "Main:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 203.0.113.0\n        /24 link UNICAST\n     \
                      |-- 203.0.113.7\n        /32 host LOCAL\n     |-- 203.0.113.255\n        \
                      /32 link BROADCAST\n";
        assert_eq!(addresses(routes), [Ipv4Addr::new(203, 0, 113, 7)]);
    }
}
