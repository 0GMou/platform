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

/// Copies a disk without format, whose size is only known at its end.
pub fn from_raw(
    source: &mut dyn Read,
    target: &Path,
    mut check: impl FnMut() -> Result<()>,
) -> Result<()> {
    let mut disk = Vhd::create(target)?;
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
    disk.finish(source.size)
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
        // The blocks are aligned after the sector that says which parts of them are used.
        let end = end + MIB - SECTOR as u64;
        file.seek(SeekFrom::Start(end))?;
        Ok(Vhd {
            file,
            table: Vec::new(),
            end,
        })
    }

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

    fn finish(mut self, size: u64) -> Result<()> {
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
    let entries = content.chunks_exact(8);
    Ok(entries
        .map(|entry| u64::from_be_bytes(entry.try_into().unwrap()))
        .collect())
}
