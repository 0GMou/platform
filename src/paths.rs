//! Folders of the application, and the few operations with files that several parts share.

use std::io::Read;
use std::path::{Path, PathBuf};
#[cfg(not(unix))]
use std::sync::LazyLock;
#[cfg(not(unix))]
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs, io, thread};

use sha2::{Digest, Sha256};

use crate::embedded::BRAND;
use crate::system::package;

/// The learner's data never goes in the same folder as the certifications.
#[derive(Clone, Debug)]
pub struct Paths {
    pub data: PathBuf,
    pub backups: PathBuf,
    pub certifications: PathBuf,
    /// Downloads that are not complete yet.
    pub staging: PathBuf,
    /// Labs that exist, each one with its machines.
    pub labs: PathBuf,
    /// Systems from which the machines are made.
    pub images: PathBuf,
    /// Copies of the catalogs. Everything here can be downloaded again.
    pub cache: PathBuf,
}

impl Paths {
    pub fn create(root: &Path) -> io::Result<Self> {
        // Other programs receive these paths, and compare them.
        let root = std::path::absolute(root)?;
        let paths = Paths {
            data: root.join("data"),
            backups: root.join("backups"),
            certifications: root.join("certifications"),
            staging: root.join("staging"),
            labs: root.join("labs"),
            images: root.join("images"),
            cache: root.join("cache"),
        };
        for folder in paths.all() {
            fs::create_dir_all(folder)?;
            // What the learner does is only for them, and the keys of the machines are there.
            #[cfg(unix)]
            fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        }
        Ok(paths)
    }

    /// The folder that has the others.
    pub fn root(&self) -> &Path {
        self.data.parent().unwrap_or(&self.data)
    }

    pub fn all(&self) -> [&Path; 7] {
        [
            &self.data,
            &self.backups,
            &self.certifications,
            &self.staging,
            &self.labs,
            &self.images,
            &self.cache,
        ]
    }
}

/// Folder that each system reserves for the data of a program.
pub fn default_root() -> Option<PathBuf> {
    let name = BRAND["identifier"].as_str()?;
    let from = |variable: &str| env::var_os(variable).map(PathBuf::from);
    let absolute = |path: &PathBuf| path.is_absolute();
    let home = || from("HOME").filter(absolute);
    if package::family().is_some() {
        // Hyper-V would not find the disks among the data of the applications. Here the progress is
        // not deleted with the program either.
        return from("USERPROFILE").map(|home| home.join(format!(".{name}")));
    }
    let base = if cfg!(windows) {
        from("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library/Application Support"))
    } else {
        from("XDG_DATA_HOME")
            .filter(absolute)
            .or_else(|| home().map(|home| home.join(".local/share")))
    };
    base.map(|base| base.join(name))
}

/// Writes a file that only its user can read.
pub fn write_private(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut options = fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    io::Write::write_all(&mut file, content)?;
    file.sync_all()
}

/// Writes a file that is in the disk when this ends, and not only in the memory of the system. One that
/// is not would be there after a power cut, but empty.
pub fn write_synced(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    io::Write::write_all(&mut file, content)?;
    file.sync_all()
}

/// Writes a file so that a power cut leaves either the old content or the new one.
pub fn write_whole(path: &Path, content: &[u8]) -> io::Result<()> {
    let partial = path.with_extension("partial");
    write_synced(&partial, content)?;
    patiently(|| fs::rename(&partial, path))?;
    // What comes next, as making a machine in another computer, counts on finding this again.
    #[cfg(unix)]
    if let Some(folder) = path.parent() {
        fs::File::open(folder)?.sync_all()?;
    }
    Ok(())
}

/// Repeats an operation that an antivirus or an indexer can block for a moment on Windows.
pub fn patiently<T>(operation: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let mut wait = Duration::from_millis(20);
    loop {
        match operation() {
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied
                    && wait < Duration::from_secs(2) =>
            {
                thread::sleep(wait);
                wait *= 2;
            }
            result => return result,
        }
    }
}

/// Reads exactly a size. Something that ends before is an error, and not a shorter content.
pub struct Whole<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Whole<R> {
    pub fn new(inner: R, size: u64) -> Self {
        Whole { inner, left: size }
    }
}

impl<R: Read> Read for Whole<R> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        let most = target.len().min(self.left.try_into().unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        match self.inner.read(&mut target[..most])? {
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            size => {
                self.left -= size as u64;
                Ok(size)
            }
        }
    }
}

pub fn remove_folder(path: &Path) -> io::Result<()> {
    match patiently(|| fs::remove_dir_all(path)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// What a folder takes from the disk, in bytes.
pub fn folder_size(folder: &Path) -> u64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.metadata() {
            Ok(data) if data.is_dir() => folder_size(&entry.path()),
            Ok(data) => data.len(),
            Err(_) => 0,
        })
        .sum()
}

pub fn digest(content: &[u8]) -> String {
    hexadecimal(&Sha256::digest(content))
}

pub fn hexadecimal(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Short and stable name for something identified by its texts, valid in a path and in an address.
pub fn key(parts: &[&str]) -> String {
    let mut key = digest(parts.join("\n").as_bytes());
    key.truncate(16);
    key
}

/// A name that nothing else has.
pub fn unique() -> String {
    hexadecimal(&random_bytes::<8>())
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    aws_lc_rs::rand::fill(&mut bytes).expect("the system gives random numbers");
    bytes
}

/// Seconds since 1970.
pub fn now() -> i64 {
    wall().as_secs() as i64
}

fn wall() -> Duration {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.unwrap_or_default()
}

/// Milliseconds that the clock of the system goes ahead of another one that nobody can change. Both go
/// on while the computer is asleep, so it only varies when someone puts the clock at another time.
pub fn clock_offset() -> i64 {
    wall().as_millis() as i64 - steady().as_millis() as i64
}

/// The one of `Instant` stops with the computer.
#[cfg(target_os = "linux")]
const STEADY: libc::clockid_t = libc::CLOCK_BOOTTIME;
#[cfg(all(unix, not(target_os = "linux")))]
const STEADY: libc::clockid_t = libc::CLOCK_MONOTONIC;

#[cfg(unix)]
fn steady() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: it only writes in the time that it is given.
    unsafe { libc::clock_gettime(STEADY, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[cfg(not(unix))]
fn steady() -> Duration {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed()
}
