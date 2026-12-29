//! The disks of virtual machines: what a file has inside, whether it is whole by itself, and copies of it in
//! the format that another program can import. Nothing is ever mounted in the computer.

mod qcow2;
mod unpack;
mod vhd;
mod vhdx;

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

pub use qcow2::check as check_qcow2;
use qcow2::{NewQcow2, Qcow2};
pub use unpack::{Whole, unpack};
use vhd::{NewVhd, Vhd};
use vhdx::Vhdx;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;
/// Largest disk of the VHD format, and so of any.
const SIZE_LIMIT: u64 = 2040 * 1024 * MIB;
/// What is read and written at once.
const BLOCK: usize = 2 * MIB as usize;
const SECTOR: usize = 512;
const DEPENDS: &str = "it depends on another disk";
const TOO_LARGE: &str = "larger than 2040 GiB";

/// Why a file cannot be used.
#[derive(Debug)]
pub enum Error {
    /// It is not what it should be, or not whole.
    Invalid(String),
    /// Nobody could start a machine with it.
    NotADisk,
    /// It is packed, so there is still something to do with it.
    Packed,
    Files(io::Error),
}

type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Invalid(what) => f.write_str(what),
            Error::NotADisk => f.write_str("it is not a disk"),
            Error::Packed => f.write_str("it is packed"),
            Error::Files(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Files(error)
    }
}

fn invalid(detail: impl fmt::Display) -> Error {
    Error::Invalid(detail.to_string())
}

/// A kind of disk that an environment can import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Vhd,
    Qcow2,
}

/// A disk that is being written, from its beginning to its end.
trait Growing {
    /// The blocks that are not written are empty.
    fn write(&mut self, index: u64, block: &[u8]) -> Result<()>;
    fn finish(self: Box<Self>, size: u64) -> Result<()>;
}

fn create(target: &Path, format: Format) -> Result<Box<dyn Growing>> {
    Ok(match format {
        Format::Vhd => Box::new(NewVhd::create(target)?),
        Format::Qcow2 => Box::new(NewQcow2::create(target)?),
    })
}

/// A disk that depends on no other one, and can be read from any place.
trait Disk {
    fn size(&self) -> u64;
    /// Fills the block with what the disk has from an offset. It returns false if there is nothing there.
    fn read(&mut self, offset: u64, block: &mut [u8]) -> Result<bool>;
}

/// Fails if it is not whole by itself.
fn open(source: &Path) -> Result<Box<dyn Disk>> {
    let mut file = File::open(source)?;
    let mut start = [0; SECTOR];
    fill(&mut file, &mut start)?;
    // Only one that grows says what it is at its beginning.
    Ok(if start.starts_with(b"QFI\xfb") {
        Box::new(Qcow2::open(source)?)
    } else if start.starts_with(b"vhdxfile") {
        Box::new(Vhdx::open(file)?)
    } else {
        Box::new(Vhd::open(file, &start)?)
    })
}

/// Fills what is asked of a disk that keeps its content in blocks of some size. `read` receives which
/// one it is, where to begin in it and what to fill, and returns false if there is nothing there.
fn read_blocks(
    offset: u64,
    size: u64,
    target: &mut [u8],
    mut read: impl FnMut(u64, u64, &mut [u8]) -> Result<bool>,
) -> Result<bool> {
    let (mut done, mut has_something) = (0, false);
    while done < target.len() {
        let at = offset + done as u64;
        let left = (size - at % size).min((target.len() - done) as u64) as usize;
        let part = &mut target[done..done + left];
        match read(at / size, at % size, part)? {
            true => has_something = true,
            false => part.fill(0),
        }
        done += left;
    }
    Ok(has_something)
}

/// Fills a part with what a file has in a place.
fn read_at(file: &mut File, at: u64, part: &mut [u8]) -> Result<()> {
    file.seek(SeekFrom::Start(at))?;
    match fill(file, part)? == part.len() {
        true => Ok(()),
        false => Err(cut()),
    }
}

/// Reads a table whose size is only what the disk says of itself, so the file must have it before asking
/// for the memory.
fn read_table(file: &mut File, at: u64, size: u64) -> Result<Vec<u8>> {
    if at.saturating_add(size) > file.metadata()?.len() {
        return Err(cut());
    }
    let mut table = vec![0; size as usize];
    read_at(file, at, &mut table)?;
    Ok(table)
}

fn cut() -> Error {
    invalid("it is cut")
}

/// Copies a disk without format, whose size is only known at its end.
/// `check` is asked before each block, and can end it with an error of its own.
pub fn from_raw<E: From<Error> + From<io::Error>>(
    source: &mut dyn Read,
    target: &Path,
    format: Format,
    mut check: impl FnMut() -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    let mut disk = create(target, format)?;
    let mut block = vec![0; BLOCK];
    let mut size = 0;
    loop {
        check()?;
        let read = fill(source, &mut block)?;
        block[read..].fill(0);
        disk.write(size / BLOCK as u64, &block)?;
        size += read as u64;
        if read < BLOCK {
            return Ok(disk.finish(size)?);
        }
    }
}

/// Copies a disk of any format, apart from those without one, into another. `check` does the same as
/// above.
pub fn convert<E: From<Error>>(
    source: &Path,
    target: &Path,
    format: Format,
    mut check: impl FnMut() -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    let mut source = open(source)?;
    let mut disk = create(target, format)?;
    let mut block = vec![0; BLOCK];
    let size = source.size();
    if size > SIZE_LIMIT {
        return Err(invalid(TOO_LARGE).into());
    }
    for index in 0..size.div_ceil(BLOCK as u64) {
        check()?;
        let offset = index * BLOCK as u64;
        let left = (size - offset).min(BLOCK as u64) as usize;
        if source.read(offset, &mut block[..left])? {
            block[left..].fill(0);
            disk.write(index, &block)?;
        }
    }
    Ok(disk.finish(size)?)
}

/// What a file has inside, whatever its name says.
pub struct Recognised {
    /// It is `iso` in an installer, which is not a disk yet.
    pub format: &'static str,
    /// Bytes of the disk, which are more than those of the file when it grows.
    pub size: u64,
}

/// Fails if a file is neither a whole disk that a machine can start nor an installer.
pub fn recognise(path: &Path) -> Result<Recognised> {
    /// Where the discs say what they are.
    const DISC: usize = 32769;
    // Opening something else, as a pipe, could never end.
    if !std::fs::metadata(path)?.is_file() {
        return Err(Error::NotADisk);
    }
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let mut start = [0; DISC + 5];
    fill(&mut file, &mut start)?;
    let mut end = [0; 8];
    file.seek(SeekFrom::Start(length.saturating_sub(SECTOR as u64)))?;
    fill(&mut file, &mut end)?;

    let packed: [&[u8]; 6] = [
        b"\x1f\x8b",
        b"\xfd7zXZ",
        b"PK\x03\x04",
        b"7z\xbc\xaf",
        b"\x28\xb5\x2f\xfd",
        b"BZh",
    ];
    if packed.iter().any(|mark| start.starts_with(mark)) {
        return Err(Error::Packed);
    }
    let (format, size) = if start.ends_with(b"CD001") {
        // It can also be started from a disk, so it has the mark of the disks too.
        ("iso", length)
    } else if start.starts_with(b"QFI\xfb") {
        ("qcow2", Qcow2::open(path)?.size())
    } else if start.starts_with(b"vhdxfile") {
        ("vhdx", check_vhd(path, true)?)
    } else if start.starts_with(b"conectix") || end == *b"conectix" {
        ("vhd", check_vhd(path, false)?)
    } else if start[510..512] == [0x55, 0xaa] {
        // Without format, it begins with the table of its parts.
        ("raw", length)
    } else {
        return Err(Error::NotADisk);
    };
    Ok(Recognised { format, size })
}

/// Fails if a disk of Hyper-V is not whole by itself. Opening one that depends on another is enough for
/// the system to look for the other one, wherever it says that it is. Gives the bytes of the disk.
pub fn check_vhd(disk: &Path, is_new: bool) -> Result<u64> {
    let mut file = File::open(disk)?;
    let mut start = [0; SECTOR];
    fill(&mut file, &mut start)?;
    // The system looks at what a disk has inside, and not at its name.
    if start.starts_with(b"vhdxfile") != is_new {
        return Err(invalid("it is not of the format that it says"));
    }
    Ok(match is_new {
        true => Vhdx::open(file)?.size(),
        false => Vhd::open(file, &start)?.size(),
    })
}

/// Reads until the block is full or the source ends.
fn fill(source: &mut dyn Read, block: &mut [u8]) -> io::Result<usize> {
    let mut done = 0;
    while done < block.len() {
        match source.read(&mut block[done..])? {
            0 => break,
            read => done += read,
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vhd::random;
    use crate::vhdx::tests::vhdx;

    /// A check that lets everything go on.
    pub fn nothing() -> Result<()> {
        Ok(())
    }

    /// One for a test, that is deleted with it.
    pub struct Folder(pub std::path::PathBuf);

    impl Folder {
        pub fn new() -> Self {
            let folder =
                std::env::temp_dir().join(format!("disk-{:x}", u64::from_be_bytes(random())));
            std::fs::create_dir_all(&folder).unwrap();
            Folder(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_is_recognised_by_what_it_has_inside() {
        let folder = Folder::new();
        let path = folder.0.join("disk.qcow2");
        let recognise = |content: &[u8]| {
            std::fs::write(&path, content).unwrap();
            let found = super::recognise(&path);
            found
                .map(|found| (found.format, found.size))
                .map_err(|error| error.to_string())
        };
        let not_a_disk = Err(Error::NotADisk.to_string());
        let mut raw = vec![0; 3 * MIB as usize];
        assert_eq!(recognise(&raw), not_a_disk.clone());
        raw[510..512].copy_from_slice(&[0x55, 0xaa]);
        assert_eq!(recognise(&raw), Ok(("raw", 3 * MIB)));
        raw[32769..32774].copy_from_slice(b"CD001");
        assert_eq!(recognise(&raw), Ok(("iso", 3 * MIB)));
        assert_eq!(recognise(&vhdx(0, [0; 16], 0)), Ok(("vhdx", 3 * MIB)));
        assert_eq!(
            recognise(b"\xfd7zXZ\0 and more"),
            Err(Error::Packed.to_string())
        );
        assert_eq!(recognise(b""), not_a_disk.clone());

        raw[32769..32774].fill(0);
        for (format, name) in [(Format::Vhd, "vhd"), (Format::Qcow2, "qcow2")] {
            from_raw(&mut &raw[..], &path, format, nothing).unwrap();
            let content = std::fs::read(&path).unwrap();
            assert_eq!(recognise(&content), Ok((name, 3 * MIB)));
        }
    }
}
