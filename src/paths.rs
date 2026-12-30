//! Folders of the application, and the few operations with files that several parts share.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
#[cfg(not(unix))]
use std::sync::LazyLock;
use std::sync::Mutex;
#[cfg(not(unix))]
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs, io, thread};

use codes::hexadecimal;
use sha2::{Digest, Sha256};

use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::system::package;

/// The file that says that a folder is of the application. It also tells it apart from any other one.
const MARK: &str = "folder";
/// The data of the learner, in its own folder.
pub const DATA: &str = "data.sqlite";

/// The learner's data never goes in the same folder as the certifications.
#[derive(Clone, Debug)]
pub struct Paths {
    /// Tells this folder apart from any other one that the learner has.
    pub id: String,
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
    /// Opens the folder of the application, or makes it its own if it is new.
    pub fn create(root: &Path) -> Result<Self> {
        // Other programs receive these paths, and compare them.
        let mut paths = Paths::at(&std::path::absolute(root)?);
        paths.admit()?;
        fs::create_dir_all(paths.root())?;
        paths.id = match paths.read_mark()? {
            Some(id) => id,
            None => {
                let id = unique();
                let mark = format!("{}{id}", owner());
                write_whole(&paths.root().join(MARK), mark.as_bytes())?;
                id
            }
        };
        for folder in paths.all() {
            fs::create_dir_all(folder)?;
            // What the learner does is only for them, and the keys of the machines are there.
            #[cfg(unix)]
            fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        }
        Ok(paths)
    }

    pub fn at(root: &Path) -> Self {
        Paths {
            id: String::new(),
            data: root.join("data"),
            backups: root.join("backups"),
            certifications: root.join("certifications"),
            staging: root.join("staging"),
            labs: root.join("labs"),
            images: root.join("images"),
            cache: root.join("cache"),
        }
    }

    fn admit(&self) -> Result<bool> {
        // The mark can be damaged, and the first versions had none.
        if self.read_mark()?.is_some() || is_own_data(&self.data.join(DATA))? {
            return Ok(true);
        }
        let is_free = |path: &Path| match fs::read_dir(path) {
            Ok(mut inside) => inside.next().is_none(),
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        };
        let mark = self.root().join(MARK);
        let mut names = self.all().into_iter().chain([mark.as_path()]);
        match names.find(|path| !is_free(path)) {
            None => Ok(false),
            Some(taken) => Err(Error::new(Code::FolderTaken, taken.display())),
        }
    }

    /// Nothing if there is none, or if it is damaged.
    fn read_mark(&self) -> io::Result<Option<String>> {
        let mark = match patiently(|| fs::read(self.root().join(MARK))) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            mark => String::from_utf8_lossy(&mark?).into_owned(),
        };
        let id = mark.strip_prefix(&owner()).map(str::trim);
        Ok(id.filter(|id| is_unique(id)).map(str::to_string))
    }

    /// Says that the folder is no longer of the application, when nothing of it is left inside.
    pub fn leave(&self) -> io::Result<()> {
        fs::remove_file(self.root().join(MARK))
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

/// How the mark of a folder begins.
fn owner() -> String {
    format!("{} ", BRAND["identifier"].as_str().unwrap_or_default())
}

/// The number that SQLite keeps in the header of a file to say which application it is of.
pub fn data_mark() -> i32 {
    let digest = Sha256::digest(owner());
    i32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
}

/// Whether a file has the data of the application, and not those of another program. It is only read:
/// opening it as a database could leave something next to what is of someone else.
fn is_own_data(path: &Path) -> io::Result<bool> {
    const START: &[u8] = b"SQLite format 3\0";
    const MARK_AT: usize = 68;
    let read = patiently(|| {
        let mut header = [0; MARK_AT + 4];
        io::Read::read_exact(&mut fs::File::open(path)?, &mut header)?;
        Ok(header)
    });
    match read {
        Ok(header) => {
            Ok(header.starts_with(START) && header[MARK_AT..] == data_mark().to_be_bytes())
        }
        Err(error) => match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::UnexpectedEof => Ok(false),
            _ => Err(error),
        },
    }
}

/// Whether a folder is already of the application. It fails with one in which someone else has something with
/// the names that the application uses: it would end up deleting it.
pub fn admit(root: &Path) -> Result<bool> {
    Paths::at(&std::path::absolute(root)?).admit()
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
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Foundation::GENERIC_WRITE;
        use windows_sys::Win32::Storage::FileSystem::WRITE_DAC;
        // Nobody else can open it until it is closed.
        options.access_mode(GENERIC_WRITE | WRITE_DAC).share_mode(0);
    }
    let mut file = options.open(path)?;
    // Some disks, such as those of a camera, have no rights.
    #[cfg(windows)]
    let _ = crate::system::private::keep(&file);
    io::Write::write_all(&mut file, content)?;
    file.sync_all()
}

/// Writes a file that is in the disk when this ends, and not only in the memory of the system. One that
/// is not would be there after a power cut, but empty.
pub fn write_synced(path: &Path, content: &[u8]) -> io::Result<()> {
    // The one of a moment ago can still be held.
    let mut file = patiently(|| fs::File::create(path))?;
    io::Write::write_all(&mut file, content)?;
    file.sync_all()
}

/// Extension of a file until it is whole.
pub const PARTIAL: &str = "partial";

/// Writes a file so that a power cut leaves either the old content or the new one.
pub fn write_whole(path: &Path, content: &[u8]) -> io::Result<()> {
    let partial = path.with_extension(PARTIAL);
    let written = write_synced(&partial, content);
    let placed = written.and_then(|()| place_synced(&partial, path));
    if placed.is_err() {
        // With the disk full, it would keep the last room there is.
        let _ = fs::remove_file(&partial);
    }
    placed
}

/// Puts in its place a file that is in the disk. What comes next, as making a machine in another computer,
/// counts on finding it there after a power cut.
pub fn place_synced(file: &Path, place: &Path) -> io::Result<()> {
    patiently(|| fs::rename(file, place))?;
    #[cfg(unix)]
    if let Some(folder) = place.parent() {
        fs::File::open(folder)?.sync_all()?;
    }
    Ok(())
}

/// Repeats an operation that an antivirus or an indexer can block for a moment on Windows.
pub fn patiently<T>(operation: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let mut wait = Duration::from_millis(20);
    loop {
        match operation() {
            Err(error) if is_held(&error) && wait < Duration::from_secs(2) => {
                thread::sleep(wait);
                wait *= 2;
            }
            result => return result,
        }
    }
}

/// Files for which it was waited in vain. Until they can be read, nobody waits for them again.
static HELD: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Reads a file that another program can have open for a moment. One that cannot be read is not one that does
/// not exist: whoever is about to delete or replace something because of it has to tell them apart.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let read = || fs::read(path);
    let is_known = HELD.lock().unwrap().contains(path);
    let content = if is_known { read() } else { patiently(read) };
    let mut held = HELD.lock().unwrap();
    match content.as_ref().is_err_and(is_held) {
        true => held.insert(path.to_path_buf()),
        false => held.remove(path),
    };
    content
}

/// Whether another program has it. Depending on how it does, Windows says it in two ways.
pub fn is_held(error: &io::Error) -> bool {
    const IN_USE: i32 = 32;
    let is_in_use = cfg!(windows) && error.raw_os_error() == Some(IN_USE);
    is_in_use || error.kind() == io::ErrorKind::PermissionDenied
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

/// Whether a text is one of those that `hexadecimal` makes, of a length.
pub fn is_code(text: &str, length: usize) -> bool {
    text.len() == length && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// Whether it is a name that `unique` has made.
pub fn is_unique(name: &str) -> bool {
    is_code(name, 16)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_be_written_leaves_nothing() {
        let folder = std::env::temp_dir().join(format!("paths-{}", unique()));
        // Nothing can take the place of a folder that has something.
        fs::create_dir_all(folder.join("data.json/inside")).unwrap();
        assert!(write_whole(&folder.join("data.json"), b"{}").is_err());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }
}
