//! Takes the disk out of the file in which it is published.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

use flate2::read::MultiGzDecoder;
use xz::XzReader;

use crate::{Error, MIB, invalid};

/// Opens a downloaded file and gives its only disk to `read`. `check` is asked all the time while something
/// is read, also what goes before the disk, and can end it with an error of its own.
pub fn unpack<T, E: From<Error> + From<io::Error>>(
    file: &Path,
    packaging: &str,
    check: impl FnMut() -> Result<(), E>,
    read: impl FnOnce(&mut dyn Read) -> Result<T, E>,
) -> Result<T, E> {
    let source = BufReader::with_capacity(MIB as usize, File::open(file)?);
    let mut archive;
    let inner: Box<dyn Read + '_> = match packaging {
        "none" => Box::new(source),
        "gzip" | "tar-gzip" => Box::new(MultiGzDecoder::new(source)),
        "xz" | "tar-xz" => Box::new(XzReader::new(source)),
        "zip" => {
            archive = zip::ZipArchive::new(source).map_err(invalid)?;
            let is_file = |index: &usize| {
                archive
                    .name_for_index(*index)
                    .and_then(|name| name.ok())
                    .is_some_and(|name| !name.ends_with('/'))
            };
            let index = (0..archive.len()).find(is_file);
            let index = index.ok_or_else(|| invalid("empty archive"))?;
            Box::new(archive.by_index(index).map_err(invalid)?)
        }
        other => return Err(invalid(other).into()),
    };
    let mut content = Checked {
        inner,
        check,
        left: 0,
        ended: None,
    };
    let result = match packaging.starts_with("tar-") {
        true => from_tar(&mut content, read),
        false => read(&mut content),
    };
    match content.ended {
        Some(error) => Err(error),
        None => result,
    }
}

/// Asks before each MiB whether to go on.
struct Checked<R, C, E> {
    inner: R,
    check: C,
    left: usize,
    /// Why it did not go on. A reader can only fail with errors of files.
    ended: Option<E>,
}

impl<R: Read, C: FnMut() -> Result<(), E>, E> Read for Checked<R, C, E> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            self.left = MIB as usize;
            if let Err(error) = (self.check)() {
                self.ended = Some(error);
                return Err(io::Error::other("it was ended"));
            }
        }
        let most = target.len().min(self.left);
        let size = self.inner.read(&mut target[..most])?;
        self.left -= size;
        Ok(size)
    }
}

fn from_tar<T, E: From<Error> + From<io::Error>>(
    source: impl Read,
    read: impl FnOnce(&mut dyn Read) -> Result<T, E>,
) -> Result<T, E> {
    let mut archive = tar::Archive::new(source);
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_file() || entry.header().entry_type().is_gnu_sparse() {
            // The library does not put the holes of this kind in their place, and does not say it either.
            // It also takes a value with several lines for something wrong, which does not matter here.
            for extension in entry.pax_extensions()?.into_iter().flatten().flatten() {
                if extension.key_bytes().starts_with(b"GNU.sparse.") {
                    return Err(invalid("a TAR of the POSIX format with holes").into());
                }
            }
            // Nor does it say that the file ends before the disk.
            let size = entry.size();
            return read(&mut Whole::new(entry, size));
        }
    }
    Err(invalid("empty archive").into())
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

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{Compression, write::GzEncoder};

    use super::*;
    use crate::SECTOR;
    use crate::tests::Folder;

    #[test]
    fn unpacking_can_be_ended_before_there_is_a_disk() {
        let mut archive = tar::Builder::new(Vec::new());
        // It is only told in a header, which can have any size.
        let name = "long".repeat(MIB as usize);
        let mut header = tar::Header::new_gnu();
        header.set_size(4);
        archive
            .append_data(&mut header, name, &b"disk"[..])
            .unwrap();
        let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
        packed.write_all(&archive.into_inner().unwrap()).unwrap();
        let folder = Folder::new();
        let path = folder.0.join("disk.tar.gz");
        std::fs::write(&path, packed.finish().unwrap()).unwrap();

        let unpack = |times: usize| {
            let mut left = 0..times;
            let check = || left.next().map(drop).ok_or(Error::NotADisk);
            unpack(&path, "tar-gzip", check, |disk| {
                Ok(io::read_to_string(disk)?)
            })
        };
        assert_eq!(unpack(100).unwrap(), "disk");
        assert!(matches!(unpack(2), Err(Error::NotADisk)));
    }

    #[test]
    fn a_tar_whose_holes_would_be_lost_is_rejected() {
        let unpacked = |key: &str, value: &[u8]| {
            let mut archive = tar::Builder::new(Vec::new());
            archive.append_pax_extensions([(key, value)]).unwrap();
            let mut header = tar::Header::new_ustar();
            header.set_size(4);
            archive
                .append_data(&mut header, "disk.raw", &b"disk"[..])
                .unwrap();
            let archive = archive.into_inner().unwrap();
            from_tar(&archive[..], |disk| {
                Ok::<_, Error>(io::read_to_string(disk)?)
            })
        };
        assert_eq!(unpacked("comment", b"1").unwrap(), "disk");
        assert_eq!(unpacked("comment", b"1\n2\n").unwrap(), "disk");
        assert!(unpacked("GNU.sparse.major", b"1").is_err());
    }

    #[test]
    fn a_tar_that_ends_before_its_disk_is_rejected() {
        let mut archive = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(1000);
        archive
            .append_data(&mut header, "disk.raw", &[1; 1000][..])
            .unwrap();
        let archive = archive.into_inner().unwrap();
        let size = |archive: &[u8]| {
            from_tar(archive, |disk| {
                let mut content = Vec::new();
                Ok::<_, Error>(disk.read_to_end(&mut content)?)
            })
        };
        assert_eq!(size(&archive).unwrap(), 1000);
        assert!(size(&archive[..SECTOR + 100]).is_err());
    }
}
