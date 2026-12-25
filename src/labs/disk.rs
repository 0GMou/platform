//! System images: unpacks them and copies their blocks into a disk that the environment can import.
//! A downloaded disk is never mounted in the learner's system.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::read::{DeflateDecoder, MultiGzDecoder};
use lzma_rust2::XzReader;

use crate::error::{Code, Error, Result};

const MIB: u64 = 1024 * 1024;
/// Largest disk of the VHD format.
const SIZE_LIMIT: u64 = 2040 * 1024 * MIB;

fn invalid(detail: impl std::fmt::Display) -> Error {
    Error::new(Code::InvalidImage, detail)
}

/// Opens a downloaded file and gives its only disk to `read`.
pub fn unpack<T>(
    file: &Path,
    packaging: &str,
    read: impl FnOnce(&mut dyn Read) -> Result<T>,
) -> Result<T> {
    let source = BufReader::with_capacity(MIB as usize, File::open(file)?);
    match packaging {
        "none" => read(&mut { source }),
        "gzip" => read(&mut MultiGzDecoder::new(source)),
        "xz" => read(&mut XzReader::new(source, true)),
        "tar-gzip" => from_tar(MultiGzDecoder::new(source), read),
        "tar-xz" => from_tar(XzReader::new(source, true), read),
        "zip" => {
            let mut archive = zip::ZipArchive::new(source).map_err(invalid)?;
            let is_file = |index: &usize| {
                archive
                    .name_for_index(*index)
                    .and_then(|name| name.ok())
                    .is_some_and(|name| !name.ends_with('/'))
            };
            let index = (0..archive.len()).find(is_file);
            let index = index.ok_or_else(|| invalid("empty archive"))?;
            read(&mut archive.by_index(index).map_err(invalid)?)
        }
        other => Err(invalid(other)),
    }
}

fn from_tar<T>(source: impl Read, read: impl FnOnce(&mut dyn Read) -> Result<T>) -> Result<T> {
    let mut archive = tar::Archive::new(source);
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_file() || entry.header().entry_type().is_gnu_sparse() {
            return read(&mut entry);
        }
    }
    Err(invalid("empty archive"))
}

/// A kind of disk that an environment can import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Vhd,
    Qcow2,
}

/// A disk that is being written, from its beginning to its end.
trait Growing {
    fn write(&mut self, index: u64, block: &[u8]) -> Result<()>;
    fn finish(self: Box<Self>, size: u64) -> Result<()>;
}

/// Copies a disk without format, whose size is only known at its end.
pub fn from_raw(
    source: &mut dyn Read,
    target: &Path,
    format: Format,
    mut check: impl FnMut() -> Result<()>,
) -> Result<()> {
    let mut disk: Box<dyn Growing> = match format {
        Format::Vhd => Box::new(Vhd::create(target)?),
        Format::Qcow2 => Box::new(NewQcow2::create(target)?),
    };
    let mut block = vec![0; BLOCK];
    let mut size = 0;
    loop {
        check()?;
        let read = fill(source, &mut block)?;
        block[read..].fill(0);
        disk.write(size / BLOCK as u64, &block)?;
        size += read as u64;
        if read < BLOCK {
            return disk.finish(size);
        }
    }
}

pub fn from_qcow2(
    source: &Path,
    target: &Path,
    mut check: impl FnMut() -> Result<()>,
) -> Result<()> {
    let mut source = Qcow2::open(source)?;
    let mut disk = Vhd::create(target)?;
    let mut block = vec![0; BLOCK];
    for index in 0..source.size.div_ceil(BLOCK as u64) {
        check()?;
        source.read(index * BLOCK as u64, &mut block)?;
        disk.write(index, &block)?;
    }
    Box::new(disk).finish(source.size)
}

/// Fails if a disk of QEMU is not whole by itself.
pub fn check_qcow2(disk: &Path) -> Result<()> {
    Qcow2::open(disk).map(drop)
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

const BLOCK: usize = 2 * MIB as usize;
const SECTOR: usize = 512;
const NO_BLOCK: u32 = u32::MAX;

/// A growing disk in VHD format: only the blocks with something take space.
struct Vhd {
    file: File,
    /// Sector of each block.
    table: Vec<u32>,
    end: u64,
}

impl Vhd {
    const TABLE_START: u64 = 3 * SECTOR as u64;

    fn create(path: &Path) -> Result<Self> {
        let mut file = File::create(path)?;
        // The size is not known yet, so there is room for the largest table.
        let table = SIZE_LIMIT / BLOCK as u64 * 4;
        let end = (Self::TABLE_START + table).next_multiple_of(MIB);
        // The first block goes after the sector that says which parts of it are used.
        let end = end + MIB - SECTOR as u64;
        file.seek(SeekFrom::Start(end))?;
        Ok(Vhd {
            file,
            table: Vec::new(),
            end,
        })
    }
}

impl Growing for Vhd {
    fn write(&mut self, index: u64, block: &[u8]) -> Result<()> {
        let index = index as usize;
        if (index as u64 + 1) * BLOCK as u64 > SIZE_LIMIT {
            return Err(invalid("larger than 2040 GiB"));
        }
        if self.table.len() <= index {
            self.table.resize(index + 1, NO_BLOCK);
        }
        if block.iter().all(|byte| *byte == 0) {
            return Ok(());
        }
        self.table[index] = (self.end / SECTOR as u64) as u32;
        self.file.write_all(&[0xff; SECTOR])?;
        self.file.write_all(block)?;
        self.end += (SECTOR + BLOCK) as u64;
        Ok(())
    }

    fn finish(mut self: Box<Self>, size: u64) -> Result<()> {
        if size == 0 {
            return Err(invalid("empty disk"));
        }
        let size = size.next_multiple_of(MIB);
        let blocks = size.div_ceil(BLOCK as u64) as usize;
        self.table.resize(blocks, NO_BLOCK);
        let footer = footer(size);
        self.file.write_all(&footer)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&footer)?;
        let mut header = [0; 1024];
        header[..8].copy_from_slice(b"cxsparse");
        header[8..16].fill(0xff);
        header[16..24].copy_from_slice(&Self::TABLE_START.to_be_bytes());
        header[24..28].copy_from_slice(&0x1_0000u32.to_be_bytes());
        header[28..32].copy_from_slice(&(blocks as u32).to_be_bytes());
        header[32..36].copy_from_slice(&(BLOCK as u32).to_be_bytes());
        seal(&mut header, 36);
        self.file.write_all(&header)?;
        let mut table: Vec<u8> = self.table.iter().flat_map(|at| at.to_be_bytes()).collect();
        table.resize(table.len().next_multiple_of(SECTOR), 0xff);
        self.file.write_all(&table)?;
        Ok(self.file.sync_all()?)
    }
}

fn footer(size: u64) -> [u8; SECTOR] {
    let mut footer = [0; SECTOR];
    footer[..8].copy_from_slice(b"conectix");
    footer[8..12].copy_from_slice(&2u32.to_be_bytes());
    footer[12..16].copy_from_slice(&0x1_0000u32.to_be_bytes());
    footer[16..24].copy_from_slice(&(SECTOR as u64).to_be_bytes());
    footer[28..32].copy_from_slice(b"copy");
    footer[32..36].copy_from_slice(&0x1_0000u32.to_be_bytes());
    footer[36..40].copy_from_slice(b"Wi2k");
    footer[40..48].copy_from_slice(&size.to_be_bytes());
    footer[48..56].copy_from_slice(&size.to_be_bytes());
    // Cylinders, heads and sectors. Only very old systems look at them.
    let cylinders = (size / SECTOR as u64 / (16 * 63)).min(65535) as u16;
    footer[56..58].copy_from_slice(&cylinders.to_be_bytes());
    footer[58..60].copy_from_slice(&[16, 63]);
    footer[60..64].copy_from_slice(&3u32.to_be_bytes());
    footer[68..84].copy_from_slice(&crate::paths::random_bytes::<16>());
    seal(&mut footer, 64);
    footer
}

/// Writes the sum that protects a header.
fn seal(header: &mut [u8], at: usize) {
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[at..at + 4].copy_from_slice(&(!sum).to_be_bytes());
}

const CLUSTER_BITS: u32 = 16;
const CLUSTER: usize = 1 << CLUSTER_BITS;
/// Only one place of the disk uses it, so it is changed there.
const COPIED: u64 = 1 << 63;

/// A growing disk of QEMU: only the clusters with something take space. Its tables go after them.
struct NewQcow2 {
    file: File,
    /// Where each cluster is.
    table: Vec<u64>,
    /// Clusters that have been written, with the header.
    clusters: u64,
}

impl NewQcow2 {
    fn create(path: &Path) -> Result<Self> {
        let mut file = File::create(path)?;
        file.write_all(&[0; CLUSTER])?;
        Ok(NewQcow2 {
            file,
            table: Vec::new(),
            clusters: 1,
        })
    }

    /// Writes some numbers in whole clusters, and returns where they begin.
    fn add_table<const SIZE: usize>(
        &mut self,
        numbers: impl Iterator<Item = [u8; SIZE]>,
    ) -> Result<u64> {
        let mut content: Vec<u8> = numbers.flatten().collect();
        content.resize(content.len().next_multiple_of(CLUSTER), 0);
        self.file.write_all(&content)?;
        let start = self.clusters * CLUSTER as u64;
        self.clusters += (content.len() / CLUSTER) as u64;
        Ok(start)
    }
}

impl Growing for NewQcow2 {
    fn write(&mut self, index: u64, block: &[u8]) -> Result<()> {
        if (index + 1) * BLOCK as u64 > SIZE_LIMIT {
            return Err(invalid("larger than 2040 GiB"));
        }
        self.table.resize(index as usize * (BLOCK / CLUSTER), 0);
        for cluster in block.chunks(CLUSTER) {
            if cluster.iter().all(|byte| *byte == 0) {
                self.table.push(0);
                continue;
            }
            self.file.write_all(cluster)?;
            self.table.push((self.clusters * CLUSTER as u64) | COPIED);
            self.clusters += 1;
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>, size: u64) -> Result<()> {
        if size == 0 {
            return Err(invalid("empty disk"));
        }
        let size = size.next_multiple_of(MIB);
        let entries = CLUSTER / 8;
        let mut table = std::mem::take(&mut self.table);
        table.resize((size as usize).div_ceil(CLUSTER), 0);
        let mut first = Vec::new();
        for part in table.chunks(entries) {
            first.push(match part.iter().all(|at| *at == 0) {
                true => 0,
                false => self.add_table(part.iter().map(|at| at.to_be_bytes()))? | COPIED,
            });
        }
        let first_at = self.add_table(first.iter().map(|at| at.to_be_bytes()))?;
        // How many times each cluster is used: once, also those that say it.
        let counted = CLUSTER as u64 / 2;
        let mut counts = 0;
        let list = loop {
            let list = (counts * 8u64).div_ceil(CLUSTER as u64);
            let needed = (self.clusters + counts + list).div_ceil(counted);
            if needed == counts {
                break list;
            }
            counts = needed;
        };
        let total = self.clusters + counts + list;
        let counts_at = self.add_table((0..total).map(|_| 1u16.to_be_bytes()))?;
        let places = (0..counts).map(|index| counts_at + index * CLUSTER as u64);
        let list_at = self.add_table(places.map(u64::to_be_bytes))?;

        let mut header = [0; 104];
        let mut put = |at: usize, value: &[u8]| header[at..at + value.len()].copy_from_slice(value);
        put(0, b"QFI\xfb");
        put(4, &3u32.to_be_bytes());
        put(20, &CLUSTER_BITS.to_be_bytes());
        put(24, &size.to_be_bytes());
        put(36, &(first.len() as u32).to_be_bytes());
        put(40, &first_at.to_be_bytes());
        put(48, &list_at.to_be_bytes());
        put(56, &(list as u32).to_be_bytes());
        put(96, &4u32.to_be_bytes());
        put(100, &104u32.to_be_bytes());
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        Ok(self.file.sync_all()?)
    }
}

/// Reader of the disks of QEMU, versions 2 and 3.
struct Qcow2 {
    file: File,
    size: u64,
    cluster_bits: u32,
    /// Where each part of the second table is.
    first: Vec<u64>,
    second: Vec<u64>,
    second_at: u64,
}

const OFFSET: u64 = 0x00ff_ffff_ffff_fe00;
const COMPRESSED: u64 = 1 << 62;
const ZERO: u64 = 1;

impl Qcow2 {
    fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let mut header = [0; 104];
        fill(&mut file, &mut header)?;
        let small = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap());
        let large = |at: usize| u64::from_be_bytes(header[at..at + 8].try_into().unwrap());
        let version = small(4);
        if &header[..4] != b"QFI\xfb" || !(2..=3).contains(&version) {
            return Err(invalid("not a qcow2 disk"));
        }
        // It could make the application read another file of the learner.
        if large(8) != 0 {
            return Err(invalid("it depends on another disk"));
        }
        let cluster_bits = small(20);
        let size = large(24);
        // The first feature only says that it was not closed well.
        let features = if version == 3 { large(72) & !1 } else { 0 };
        if small(32) != 0 || features != 0 {
            return Err(invalid(format!(
                "encrypted or with unknown features ({features:x})"
            )));
        }
        if !(12..=21).contains(&cluster_bits) || size == 0 || size > SIZE_LIMIT {
            return Err(invalid(format!(
                "size {size}, clusters of 2^{cluster_bits}"
            )));
        }
        let needed = size.div_ceil(1 << (2 * cluster_bits - 3));
        let first = read_table(&mut file, large(40), needed as usize)?;
        Ok(Qcow2 {
            file,
            size,
            cluster_bits,
            first,
            second: Vec::new(),
            second_at: 0,
        })
    }

    /// Fills the block with what the disk has from an offset, and with zeros after its end.
    fn read(&mut self, offset: u64, block: &mut [u8]) -> Result<()> {
        let cluster = 1usize << self.cluster_bits;
        for (index, part) in block.chunks_mut(cluster).enumerate() {
            self.read_cluster(offset + (index * cluster) as u64, part)?;
        }
        Ok(())
    }

    fn read_cluster(&mut self, offset: u64, part: &mut [u8]) -> Result<()> {
        part.fill(0);
        let bits = self.cluster_bits;
        let entries = bits - 3;
        let Some(first) = self.first.get((offset >> (bits + entries)) as usize) else {
            return Ok(());
        };
        let second_at = first & OFFSET;
        if second_at == 0 {
            return Ok(());
        }
        if second_at != self.second_at {
            self.second = read_table(&mut self.file, second_at, 1 << entries)?;
            self.second_at = second_at;
        }
        let entry = self.second[(offset >> bits) as usize & ((1 << entries) - 1)];
        if entry & COMPRESSED != 0 {
            let split = 62 - (bits - 8);
            let at = entry & ((1 << split) - 1);
            let sectors = ((entry & !(3 << 62)) >> split) + 1;
            self.file.seek(SeekFrom::Start(at))?;
            let packed = (&self.file).take(sectors * SECTOR as u64 - at % SECTOR as u64);
            fill(&mut DeflateDecoder::new(BufReader::new(packed)), part)?;
        } else if entry & OFFSET != 0 && entry & ZERO == 0 {
            self.file.seek(SeekFrom::Start(entry & OFFSET))?;
            fill(&mut self.file, part)?;
        }
        Ok(())
    }
}

fn read_table(file: &mut File, at: u64, entries: usize) -> Result<Vec<u64>> {
    let mut content = vec![0; entries * 8];
    file.seek(SeekFrom::Start(at))?;
    if fill(file, &mut content)? != content.len() {
        return Err(invalid("a table is cut"));
    }
    let (entries, _) = content.as_chunks();
    Ok(entries
        .iter()
        .map(|entry| u64::from_be_bytes(*entry))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::unique;

    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(unique());
            std::fs::create_dir_all(&folder).unwrap();
            Folder(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What a machine would read in a disk.
    fn read_vhd(path: &Path) -> Vec<u8> {
        let content = std::fs::read(path).unwrap();
        let small = |at: usize| u32::from_be_bytes(content[at..at + 4].try_into().unwrap());
        assert_eq!(&content[..8], b"conectix");
        assert_eq!(content[..SECTOR], content[content.len() - SECTOR..]);
        assert_eq!(&content[SECTOR..SECTOR + 8], b"cxsparse");
        let table = Vhd::TABLE_START as usize;
        let blocks = small(SECTOR + 28) as usize;
        let read = |index: usize| match small(table + index * 4) {
            NO_BLOCK => vec![0; BLOCK],
            sector => {
                let at = sector as usize * SECTOR;
                content[at + SECTOR..at + SECTOR + BLOCK].to_vec()
            }
        };
        (0..blocks).flat_map(read).collect()
    }

    #[test]
    fn a_raw_disk_keeps_its_content_and_not_its_holes() {
        let folder = Folder::new();
        let mut content = vec![0; 3 * BLOCK + 5];
        content[10] = 1;
        content[3 * BLOCK + 4] = 2;
        let target = folder.0.join("disk.vhd");
        from_raw(&mut &content[..], &target, Format::Vhd, || Ok(())).unwrap();
        let disk = read_vhd(&target);
        assert_eq!(disk.len(), 4 * BLOCK);
        assert!(disk[..content.len()] == content);
        assert!(disk[content.len()..].iter().all(|byte| *byte == 0));
        // Two of the four blocks, and the space for the table.
        assert!(target.metadata().unwrap().len() < 8 * MIB + 2 * BLOCK as u64);
        assert!(from_raw(&mut &[][..], &target, Format::Vhd, || Ok(())).is_err());
    }

    #[test]
    fn a_raw_disk_is_the_same_as_one_of_qemu() {
        let folder = Folder::new();
        let mut content = vec![0; 3 * BLOCK + 5];
        content[10] = 1;
        content[BLOCK + CLUSTER..BLOCK + 3 * CLUSTER].fill(3);
        content[3 * BLOCK + 4] = 2;
        let target = folder.0.join("disk.qcow2");
        from_raw(&mut &content[..], &target, Format::Qcow2, || Ok(())).unwrap();
        // The header, four clusters, the two tables and the two that count.
        assert_eq!(target.metadata().unwrap().len(), 9 * CLUSTER as u64);
        let mut disk = Qcow2::open(&target).unwrap();
        assert_eq!(disk.size, (content.len() as u64).next_multiple_of(MIB));
        let mut read = vec![7; 4 * BLOCK];
        disk.read(0, &mut read).unwrap();
        assert!(read[..content.len()] == content);
        assert!(read[content.len()..].iter().all(|byte| *byte == 0));
        assert!(from_raw(&mut &[][..], &target, Format::Qcow2, || Ok(())).is_err());

        // Whoever knows best, if it is here.
        from_raw(&mut &content[..], &target, Format::Qcow2, || Ok(())).unwrap();
        let tool = std::process::Command::new("qemu-img")
            .arg("check")
            .arg(&target)
            .output();
        if let Ok(tool) = tool {
            assert!(tool.status.success(), "{tool:?}");
        }
    }

    #[test]
    fn a_qcow2_disk_is_read_and_cannot_depend_on_another() {
        use flate2::{Compression, write::DeflateEncoder};
        let cluster = 1usize << 16;
        let mut header = vec![0; cluster];
        let mut put = |at: usize, value: &[u8]| header[at..at + value.len()].copy_from_slice(value);
        put(0, b"QFI\xfb");
        put(4, &3u32.to_be_bytes());
        put(20, &16u32.to_be_bytes());
        put(24, &(4 * cluster as u64).to_be_bytes());
        put(36, &1u32.to_be_bytes());
        put(40, &(cluster as u64).to_be_bytes());
        // The first table, the second one, a cluster as it is and another one compressed.
        let mut first = vec![0; cluster];
        first[..8].copy_from_slice(&((2 * cluster as u64) | (1 << 63)).to_be_bytes());
        let packed = {
            let mut packed = DeflateEncoder::new(Vec::new(), Compression::default());
            packed.write_all(&vec![9; cluster]).unwrap();
            packed.finish().unwrap()
        };
        let at = 4 * cluster as u64 + 100;
        let sectors = (at % 512 + packed.len() as u64 - 1) / 512;
        let entries = [
            (3 * cluster as u64) | (1 << 63),
            0,
            COMPRESSED | (sectors << 54) | at,
            (3 * cluster as u64) | ZERO,
        ];
        let mut second = vec![0; cluster];
        for (index, entry) in entries.iter().enumerate() {
            second[index * 8..index * 8 + 8].copy_from_slice(&entry.to_be_bytes());
        }
        let mut last = vec![0; 100];
        last.extend(packed);
        last.resize(cluster, 0);
        let mut content = [header, first, second, vec![5; cluster], last].concat();

        let folder = Folder::new();
        let (source, target) = (folder.0.join("disk.qcow2"), folder.0.join("disk.vhd"));
        std::fs::write(&source, &content).unwrap();
        from_qcow2(&source, &target, || Ok(())).unwrap();
        let disk = read_vhd(&target);
        for (index, expected) in [5, 0, 9, 0].into_iter().enumerate() {
            let part = &disk[index * cluster..(index + 1) * cluster];
            assert!(part.iter().all(|byte| *byte == expected), "{index}");
        }

        content[8..16].copy_from_slice(&200u64.to_be_bytes());
        std::fs::write(&source, &content).unwrap();
        let refused = from_qcow2(&source, &target, || Ok(())).unwrap_err();
        assert_eq!(refused.code, Code::InvalidImage);
    }
}
