//! The disks that Hyper-V and others have always had. Those that grow only take space for the blocks with
//! something.

use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use crate::{BLOCK, DEPENDS, Growing, MIB, Result, SECTOR, SIZE_LIMIT, fill, invalid};

const NO_BLOCK: u32 = u32::MAX;

/// Fails if it depends on another one. Gives the bytes of the disk.
pub fn check(file: &mut File, start: &[u8; SECTOR]) -> Result<u64> {
    let size = file.seek(SeekFrom::End(0))?;
    let mut end = [0; SECTOR];
    file.seek(SeekFrom::Start(size.saturating_sub(SECTOR as u64)))?;
    fill(file, &mut end)?;
    // One that grows has its description twice.
    let known = [start, &end].into_iter();
    let mut known = known
        .filter(|part| part.starts_with(b"conectix"))
        .peekable();
    let Some(first) = known.peek() else {
        return Err(invalid("not a VHD disk"));
    };
    let size = u64::from_be_bytes(first[48..56].try_into().unwrap());
    // Fixed or growing.
    match known.all(|part| matches!(part[60..64], [0, 0, 0, 2 | 3])) {
        true => Ok(size),
        false => Err(invalid(DEPENDS)),
    }
}

/// A growing disk in VHD format: only the blocks with something take space.
pub struct Vhd {
    file: File,
    /// Sector of each block.
    table: Vec<u32>,
    end: u64,
}

impl Vhd {
    const TABLE_START: u64 = 3 * SECTOR as u64;

    pub fn create(path: &Path) -> Result<Self> {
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
    footer[68..76].copy_from_slice(&random());
    footer[76..84].copy_from_slice(&random());
    seal(&mut footer, 64);
    footer
}

/// Writes the sum that protects a header.
fn seal(header: &mut [u8], at: usize) {
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[at..at + 4].copy_from_slice(&(!sum).to_be_bytes());
}

/// Part of an identifier that no other disk has. It is not a secret.
pub fn random() -> [u8; 8] {
    // Each one of these is made with random numbers of the system.
    RandomState::new().hash_one(0).to_be_bytes()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::tests::{Folder, nothing};
    use crate::{Format, check_vhd, from_raw};

    /// What a machine would read in a disk.
    pub fn read_vhd(path: &Path) -> Vec<u8> {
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
    fn a_vhd_that_depends_on_another_is_rejected() {
        let folder = Folder::new();
        let path = folder.0.join("disk.vhd");
        from_raw(&mut &[1; 5][..], &path, Format::Vhd, nothing).unwrap();
        check_vhd(&path, false).unwrap();
        assert!(check_vhd(&path, true).is_err());
        let right = std::fs::read(&path).unwrap();
        // Any of the two copies of its description.
        for at in [63, right.len() - SECTOR + 63] {
            let mut wrong = right.clone();
            wrong[at] = 4;
            std::fs::write(&path, wrong).unwrap();
            assert!(
                check_vhd(&path, false)
                    .unwrap_err()
                    .to_string()
                    .contains(DEPENDS)
            );
        }
        std::fs::write(&path, [0; 2 * SECTOR]).unwrap();
        assert!(check_vhd(&path, false).is_err());
    }

    #[test]
    fn a_raw_disk_keeps_its_content_and_not_its_holes() {
        let folder = Folder::new();
        let mut content = vec![0; 3 * BLOCK + 5];
        content[10] = 1;
        content[3 * BLOCK + 4] = 2;
        let target = folder.0.join("disk.vhd");
        from_raw(&mut &content[..], &target, Format::Vhd, nothing).unwrap();
        let disk = read_vhd(&target);
        assert_eq!(disk.len(), 4 * BLOCK);
        assert!(disk[..content.len()] == content);
        assert!(disk[content.len()..].iter().all(|byte| *byte == 0));
        // Two of the four blocks, and the space for the table.
        assert!(target.metadata().unwrap().len() < 8 * MIB + 2 * BLOCK as u64);
        assert!(from_raw(&mut &[][..], &target, Format::Vhd, nothing).is_err());
    }
}
