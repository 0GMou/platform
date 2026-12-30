//! The newest disks of Hyper-V. They are only read, never written.

use std::fs::File;
use std::io::{Seek, SeekFrom};

use crate::{DEPENDS, Disk, KIB, MIB, Result, SECTOR};
use crate::{cut, fill, invalid, read_at, read_blocks, read_table};

/// Names of the parts of a VHDX disk, as they are written in it.
const METADATA: [u8; 16] = *b"\x06\xa2\x7c\x8b\x90\x47\x9a\x4b\xb8\xfe\x57\x5f\x05\x0f\x88\x6e";
const PARAMETERS: [u8; 16] = *b"\x37\x67\xa1\xca\x36\xfa\x43\x4d\xb3\xb6\x33\xf0\xaa\x44\xe7\x6b";
const SIZE: [u8; 16] = *b"\x24\x42\xa5\x2f\x1b\xcd\x76\x48\xb2\x11\x5d\xbe\xd8\x3b\xf4\xb8";
const PARENT: [u8; 16] = *b"\x2d\x5f\xd3\xa8\x0b\xb3\x4d\x45\xab\xf7\xd3\xd8\x48\x34\xab\x0c";
const LOGICAL_SECTOR: [u8; 16] =
    *b"\x1d\xbf\x41\x81\x6f\xa9\x09\x47\xba\x47\xf2\x33\xa8\xfa\xab\x5f";
const TABLE: [u8; 16] = *b"\x66\x77\xc2\x2d\x23\xf6\x00\x42\x9d\x64\x11\x5e\x9b\xfd\x4a\x08";

/// Sizes that a block can have.
const BLOCKS: std::ops::RangeInclusive<u64> = MIB..=256 * MIB;
/// Sectors that each part of the map of a disk that depends on another tells apart.
const MAPPED: u64 = 1 << 23;

/// What a disk says of itself.
struct Found {
    size: u64,
    block: u64,
    sector: u64,
    /// Where the table of its blocks is.
    table: Option<u64>,
}

/// Fails if it depends on another one, or was not closed well. Every copy of each part has to be right, so
/// it does not matter which one the system uses.
fn look(file: &mut File) -> Result<Found> {
    let mut read = |at: u64, size: u64| -> Result<Vec<u8>> {
        let mut content = vec![0; size as usize];
        file.seek(SeekFrom::Start(at))?;
        fill(file, &mut content)?;
        Ok(content)
    };
    let small = |part: &[u8]| u32::from_le_bytes(part[..4].try_into().unwrap());
    let large = |part: &[u8]| u64::from_le_bytes(part[..8].try_into().unwrap());

    // What is pending in its record would change the rest when it is opened.
    let mut headers = Vec::new();
    for at in [64 * KIB, 128 * KIB] {
        let mut header = read(at, 4 * KIB)?;
        let sum = small(&header[4..]);
        header[4..8].fill(0);
        if header.starts_with(b"head") && sum == checksum(&header) {
            headers.push((
                large(&header[8..]),
                header[48..64].iter().any(|byte| *byte != 0),
            ));
        }
    }
    match headers.iter().max() {
        Some((_, false)) => {}
        Some((_, true)) => return Err(invalid("it was not closed well")),
        None => return Err(invalid("not a VHDX disk")),
    }

    let (mut size, mut block, mut table_at) = (None, None, None);
    let mut sector = SECTOR as u64;
    for at in [192 * KIB, 256 * KIB] {
        let regions = read(at, 64 * KIB)?;
        for region in regions[16..].as_chunks::<32>().0 {
            if region[..16] == TABLE {
                table_at = Some(large(&region[16..]));
            }
            if region[..16] != METADATA {
                continue;
            }
            let place = large(&region[16..]);
            let table = read(place, 64 * KIB)?;
            for item in table[32..].as_chunks::<32>().0 {
                if item[..16] == PARENT {
                    return Err(invalid(DEPENDS));
                }
                let place = place.saturating_add(small(&item[16..]).into());
                if item[..16] == SIZE {
                    size = Some(large(&read(place, 8)?));
                }
                if item[..16] == LOGICAL_SECTOR {
                    sector = small(&read(place, 4)?).into();
                }
                if item[..16] != PARAMETERS {
                    continue;
                }
                let parameters = read(place, 8)?;
                block = Some(small(&parameters).into());
                if small(&parameters[4..]) & 2 != 0 {
                    return Err(invalid(DEPENDS));
                }
            }
        }
    }
    let (Some(size), Some(block)) = (size, block) else {
        return Err(invalid("not a VHDX disk"));
    };
    Ok(Found {
        size,
        block,
        sector,
        table: table_at,
    })
}

/// Reader of the newest disks of Hyper-V.
pub struct Vhdx {
    file: File,
    size: u64,
    /// Bytes of each block.
    block: u64,
    /// Where each block is, if it has something.
    table: Vec<Option<u64>>,
}

impl Vhdx {
    /// Fails if it is not whole by itself.
    pub fn open(mut file: File) -> Result<Self> {
        let Found {
            size,
            block,
            sector,
            table,
        } = look(&mut file)?;
        let is_right = block.is_power_of_two() && BLOCKS.contains(&block);
        let table = table.filter(|_| is_right && [512, 4096].contains(&sector));
        let table = table.ok_or_else(|| invalid("not a VHDX disk"))?;
        let end = file.metadata()?.len();
        // After some blocks goes the map of what the disk has of its own, which is of no use here.
        let group = MAPPED * sector / block;
        let blocks = size.div_ceil(block);
        let place = |index: u64| index + index / group;
        let needed = blocks.checked_sub(1).map_or(0, |last| place(last) + 1);
        let content = read_table(&mut file, table, needed * 8)?;
        let entries = content.as_chunks::<8>().0;
        let find = |index| {
            let entry = u64::from_le_bytes(entries[place(index) as usize]);
            let at = entry & !(MIB - 1);
            match entry & 7 {
                0..=3 => Ok(None),
                6 if at.saturating_add(block.min(size - index * block)) > end => Err(cut()),
                6 => Ok(Some(at)),
                state => Err(invalid(format!("a block in an unknown state ({state})"))),
            }
        };
        let table = (0..blocks).map(find).collect::<Result<_>>()?;
        Ok(Vhdx {
            file,
            size,
            block,
            table,
        })
    }
}

impl Disk for Vhdx {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&mut self, offset: u64, target: &mut [u8]) -> Result<bool> {
        read_blocks(offset, self.block, target, |index, start, part| match self
            .table
            .get(index as usize)
        {
            Some(Some(place)) => read_at(&mut self.file, place + start, part).map(|()| true),
            _ => Ok(false),
        })
    }
}

/// The sum that protects the parts of a VHDX disk: CRC-32C.
fn checksum(content: &[u8]) -> u32 {
    let step = |sum: u32, _| match sum & 1 {
        1 => (sum >> 1) ^ 0x82f6_3b78,
        _ => sum >> 1,
    };
    let sum = content.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), step)
    });
    !sum
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::tests::Folder;
    use crate::tests::nothing;
    use crate::{BLOCK, Format, check_vhd, convert, open};

    /// The least that a VHDX disk needs to be looked at.
    pub fn vhdx(flags: u32, item: [u8; 16], pending: u8) -> Vec<u8> {
        let mut disk = vec![0; 2 * MIB as usize];
        let mut put = |at: u64, value: &[u8]| {
            disk[at as usize..at as usize + value.len()].copy_from_slice(value);
        };
        put(0, b"vhdxfile");
        let mut header = vec![0; 4096];
        header[..4].copy_from_slice(b"head");
        header[8] = 7;
        header[48] = pending;
        let sum = checksum(&header);
        header[4..8].copy_from_slice(&sum.to_le_bytes());
        put(128 * KIB, &header);
        put(256 * KIB, b"regi");
        put(256 * KIB + 16, &TABLE);
        put(256 * KIB + 32, &(MIB + 256 * KIB).to_le_bytes());
        put(256 * KIB + 48, &METADATA);
        put(256 * KIB + 64, &MIB.to_le_bytes());
        put(MIB, b"metadata");
        put(MIB + 32, &PARAMETERS);
        put(MIB + 48, &(64 * KIB as u32).to_le_bytes());
        put(MIB + 64, &item);
        put(MIB + 64 * KIB, &(MIB as u32).to_le_bytes());
        put(MIB + 64 * KIB + 4, &flags.to_le_bytes());
        put(MIB + 96, &SIZE);
        put(MIB + 112, &(64 * KIB as u32 + 8).to_le_bytes());
        put(MIB + 64 * KIB + 8, &(3 * MIB).to_le_bytes());
        disk
    }

    /// The same with something in the table of its blocks, and their size.
    fn with_table(size: u64, block: u64, sector: u32, table: &[(u64, u64)]) -> Vec<u8> {
        let mut disk = vhdx(0, LOGICAL_SECTOR, 0);
        let mut put = |at: u64, value: &[u8]| {
            disk[at as usize..at as usize + value.len()].copy_from_slice(value);
        };
        put(MIB + 64 * KIB, &(block as u32).to_le_bytes());
        put(MIB + 64 * KIB + 8, &size.to_le_bytes());
        put(MIB + 80, &(128 * KIB as u32).to_le_bytes());
        put(MIB + 128 * KIB, &sector.to_le_bytes());
        for (index, entry) in table {
            put(MIB + 256 * KIB + index * 8, &entry.to_le_bytes());
        }
        disk
    }

    #[test]
    fn a_vhdx_can_be_made_into_a_disk_of_qemu() {
        let folder = Folder::new();
        let [source, target] = ["disk.vhdx", "disk.qcow2"].map(|name| folder.0.join(name));
        // The last block goes first in the file. The second one says that it is empty.
        let table = [(0, (3 * MIB) | 6), (1, (2 * MIB) | 2), (2, (2 * MIB) | 6)];
        let size = 2 * MIB + 512 * KIB;
        let mut content = with_table(size, MIB, 512, &table);
        content.extend([vec![8; MIB as usize], vec![5; MIB as usize]].concat());
        std::fs::write(&source, &content).unwrap();
        convert(&source, &target, Format::Qcow2, nothing).unwrap();
        let mut disk = open(&target).unwrap();
        let mut read = vec![7; disk.size() as usize];
        assert!(disk.read(0, &mut read).unwrap());
        let has = |from: u64, to: u64, value: u8| {
            let part = &read[from as usize..to as usize];
            part.iter().all(|byte| *byte == value)
        };
        assert!(has(0, MIB, 5) && has(MIB, 2 * MIB, 0));
        // What there is after its end is not of the disk.
        assert!(has(2 * MIB, size, 8) && has(size, 3 * MIB, 0));

        // One that is cut, one with a block that is of another disk, and one whose table could never fit.
        let cut = content[..3 * MIB as usize].to_vec();
        let of_another = with_table(size, MIB, 512, &[(0, 7)]);
        let huge = with_table(u64::MAX, MIB, 512, &[]);
        assert!(check_vhd(&source, true).is_ok());
        for wrong in [cut, of_another, huge] {
            std::fs::write(&source, wrong).unwrap();
            assert!(check_vhd(&source, true).is_err());
            assert!(convert(&source, &target, Format::Qcow2, nothing).is_err());
        }

        // Between the blocks of a large disk there is something else.
        let (block, sector) = (256 * MIB, 512);
        let table = [(16, (9 * MIB) | 6), (17, (2 * MIB) | 6)];
        let mut content = with_table(16 * block + BLOCK as u64, block, sector, &table);
        content.extend(vec![4; BLOCK]);
        std::fs::write(&source, &content).unwrap();
        let mut disk = open(&source).unwrap();
        let mut read = vec![7; BLOCK];
        assert!(!disk.read(15 * block, &mut read).unwrap() && read == vec![0; BLOCK]);
        assert!(disk.read(16 * block, &mut read).unwrap() && read == vec![4; BLOCK]);
    }

    #[test]
    fn a_vhdx_that_depends_on_another_is_rejected() {
        assert_eq!(checksum(b"123456789"), 0xe306_9283);
        let folder = Folder::new();
        let path = folder.0.join("disk.vhdx");
        let check = |content: Vec<u8>| {
            std::fs::write(&path, content).unwrap();
            check_vhd(&path, true).map_err(|error| error.to_string())
        };
        assert_eq!(check(vhdx(1, [0; 16], 0)), Ok(3 * MIB));
        assert_eq!(check(vhdx(2, [0; 16], 0)), Err(DEPENDS.into()));
        assert_eq!(check(vhdx(0, PARENT, 0)), Err(DEPENDS.into()));
        assert!(check(vhdx(0, [0; 16], 1)).unwrap_err().contains("closed"));
        assert!(check(b"vhdxfile".to_vec()).is_err());
        assert!(check(vec![0; 100]).is_err());

        // One made by another program, where there is one.
        let tool = std::process::Command::new("qemu-img")
            .args(["create", "-q", "-f", "vhdx"])
            .args([path.to_str().unwrap(), "64M"])
            .status();
        if tool.is_ok_and(|status| status.success()) {
            assert_eq!(check_vhd(&path, true).unwrap(), 64 * MIB);
        }
    }
}
