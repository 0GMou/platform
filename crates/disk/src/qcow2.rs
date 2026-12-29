//! The disks of QEMU.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::read::DeflateDecoder;

use crate::{BLOCK, DEPENDS, Disk, Growing, MIB, Result, SECTOR, SIZE_LIMIT, TOO_LARGE};
use crate::{cut, fill, invalid, read_blocks, read_table};

const CLUSTER_BITS: u32 = 16;
const CLUSTER: usize = 1 << CLUSTER_BITS;
/// Only one place of the disk uses it, so it is changed there.
const COPIED: u64 = 1 << 63;

/// Fails if a disk of QEMU is not whole by itself.
pub fn check(disk: &Path) -> Result<()> {
    Qcow2::open(disk).map(drop)
}

/// A growing disk of QEMU: only the clusters with something take space. Its tables go after them.
pub struct NewQcow2 {
    file: File,
    /// Where each cluster is.
    table: Vec<u64>,
    /// Clusters that have been written, with the header.
    clusters: u64,
}

impl NewQcow2 {
    pub fn create(path: &Path) -> Result<Self> {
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
            return Err(invalid(TOO_LARGE));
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
pub struct Qcow2 {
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

/// Where the content of a cluster is in the file.
enum Place {
    Nowhere,
    Whole(u64),
    /// Compressed, with its size, which is only known in sectors.
    Packed(u64, u64),
}

impl Qcow2 {
    /// Fails if it is not whole by itself.
    pub fn open(path: &Path) -> Result<Self> {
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
            return Err(invalid(DEPENDS));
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
        let first = read_numbers(&mut file, large(40), needed)?;
        let mut disk = Qcow2 {
            file,
            size,
            cluster_bits,
            first,
            second: Vec::new(),
            second_at: 0,
        };
        disk.check()?;
        Ok(disk)
    }

    /// Fails if something of the disk would be after the end of its file.
    fn check(&mut self) -> Result<()> {
        // Neither the last cluster nor the last sector has to be whole.
        let end = self.file.metadata()?.len();
        for index in 0..self.first.len() {
            if !self.go_to(index)? {
                continue;
            }
            let is_cut = |entry: &u64| match self.place(*entry) {
                Place::Nowhere => false,
                Place::Whole(at) => at >= end,
                Place::Packed(at, size) => at + size > end.next_multiple_of(SECTOR as u64),
            };
            if self.second.iter().any(is_cut) {
                return Err(cut());
            }
        }
        Ok(())
    }

    /// Reads one of the second tables, if it is not the last one that was read. It returns false if there
    /// is none.
    fn go_to(&mut self, index: usize) -> Result<bool> {
        let at = self.first.get(index).map_or(0, |entry| entry & OFFSET);
        if at != 0 && at != self.second_at {
            self.second = read_numbers(&mut self.file, at, 1 << (self.cluster_bits - 3))?;
            self.second_at = at;
        }
        Ok(at != 0)
    }

    fn place(&self, entry: u64) -> Place {
        if entry & COMPRESSED != 0 {
            let split = 62 - (self.cluster_bits - 8);
            let at = entry & ((1 << split) - 1);
            let sectors = ((entry & !(3 << 62)) >> split) + 1;
            Place::Packed(at, sectors * SECTOR as u64 - at % SECTOR as u64)
        } else if entry & OFFSET != 0 && entry & ZERO == 0 {
            Place::Whole(entry & OFFSET)
        } else {
            Place::Nowhere
        }
    }

    /// `start` is where to begin in the cluster.
    fn read_cluster(&mut self, cluster: u64, start: u64, part: &mut [u8]) -> Result<bool> {
        part.fill(0);
        let entries = self.cluster_bits - 3;
        if !self.go_to((cluster >> entries) as usize)? {
            return Ok(false);
        }
        match self.place(self.second[cluster as usize & ((1 << entries) - 1)]) {
            Place::Nowhere => return Ok(false),
            Place::Whole(at) => {
                self.file.seek(SeekFrom::Start(at + start))?;
                fill(&mut self.file, part)?;
            }
            Place::Packed(at, size) => {
                self.file.seek(SeekFrom::Start(at))?;
                let packed = (&self.file).take(size);
                let mut whole = DeflateDecoder::new(BufReader::new(packed));
                io::copy(&mut (&mut whole).take(start), &mut io::sink())?;
                if fill(&mut whole, part)? != part.len() {
                    return Err(cut());
                }
            }
        }
        Ok(true)
    }
}

impl Disk for Qcow2 {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&mut self, offset: u64, block: &mut [u8]) -> Result<bool> {
        let size = 1 << self.cluster_bits;
        read_blocks(offset, size, block, |cluster, start, part| {
            self.read_cluster(cluster, start, part)
        })
    }
}

fn read_numbers(file: &mut File, at: u64, entries: u64) -> Result<Vec<u64>> {
    let content = read_table(file, at, entries * 8)?;
    let (entries, _) = content.as_chunks();
    Ok(entries
        .iter()
        .map(|entry| u64::from_be_bytes(*entry))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Folder, nothing};
    use crate::vhd::tests::read_vhd;
    use crate::{Error, Format, check_qcow2, convert, from_raw, recognise};

    #[test]
    fn a_raw_disk_is_the_same_as_one_of_qemu() {
        let folder = Folder::new();
        let mut content = vec![0; 3 * BLOCK + 5];
        content[10] = 1;
        content[BLOCK + CLUSTER..BLOCK + 3 * CLUSTER].fill(3);
        content[3 * BLOCK + 4] = 2;
        let target = folder.0.join("disk.qcow2");
        from_raw(&mut &content[..], &target, Format::Qcow2, nothing).unwrap();
        // The header, four clusters, the two tables and the two that count.
        assert_eq!(target.metadata().unwrap().len(), 9 * CLUSTER as u64);
        let mut disk = Qcow2::open(&target).unwrap();
        assert_eq!(disk.size, (content.len() as u64).next_multiple_of(MIB));
        let mut read = vec![7; 4 * BLOCK];
        disk.read(0, &mut read).unwrap();
        assert!(read[..content.len()] == content);
        assert!(read[content.len()..].iter().all(|byte| *byte == 0));
        assert!(from_raw(&mut &[][..], &target, Format::Qcow2, nothing).is_err());

        // Whoever knows best, if it is here.
        from_raw(&mut &content[..], &target, Format::Qcow2, nothing).unwrap();
        let tool = std::process::Command::new("qemu-img")
            .arg("check")
            .arg(&target)
            .output();
        if let Ok(tool) = tool {
            assert!(tool.status.success(), "{tool:?}");
        }
    }

    /// A disk of four clusters as other programs write it, with its tables before what they lead to: one as
    /// it is, one with nothing, one compressed at the end of the file, and one that is empty although it has
    /// a place, which is not in the file.
    fn sample() -> Vec<u8> {
        use flate2::{Compression, write::DeflateEncoder};
        let cluster = CLUSTER;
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
            (9 * cluster as u64) | ZERO,
        ];
        let mut second = vec![0; cluster];
        for (index, entry) in entries.iter().enumerate() {
            second[index * 8..index * 8 + 8].copy_from_slice(&entry.to_be_bytes());
        }
        let last = [vec![0; 100], packed].concat();
        [header, first, second, vec![5; cluster], last].concat()
    }

    #[test]
    fn a_qcow2_disk_that_is_not_whole_is_rejected() {
        let folder = Folder::new();
        let path = folder.0.join("disk.qcow2");
        let whole = sample();
        // It does not end in a whole sector, as those of some programs.
        assert!(!whole.len().is_multiple_of(SECTOR));
        let look = |content: &[u8]| {
            std::fs::write(&path, content).unwrap();
            let checked = check_qcow2(&path).is_ok();
            assert_eq!(recognise(&path).is_ok(), checked);
            checked
        };
        assert!(look(&whole));
        // Without the end of what is compressed, without the first cluster, and without the second table.
        for size in [4 * CLUSTER, 3 * CLUSTER, 2 * CLUSTER + SECTOR] {
            assert!(!look(&whole[..size]), "{size}");
        }
    }

    #[test]
    fn a_qcow2_disk_is_read_and_cannot_depend_on_another() {
        let cluster = CLUSTER;
        let mut content = sample();
        let folder = Folder::new();
        let (source, target) = (folder.0.join("disk.qcow2"), folder.0.join("disk.vhd"));
        std::fs::write(&source, &content).unwrap();
        convert(&source, &target, Format::Vhd, nothing).unwrap();
        let disk = read_vhd(&target);
        for (index, expected) in [5, 0, 9, 0].into_iter().enumerate() {
            let part = &disk[index * cluster..(index + 1) * cluster];
            assert!(part.iter().all(|byte| *byte == expected), "{index}");
        }

        content[8..16].copy_from_slice(&200u64.to_be_bytes());
        std::fs::write(&source, &content).unwrap();
        let refused = convert(&source, &target, Format::Vhd, nothing).unwrap_err();
        assert!(matches!(refused, Error::Invalid(_)));
    }
}
