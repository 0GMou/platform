//! The disks that Hyper-V and others have always had. Those that grow only take space for the blocks with
//! something.

use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use crate::{BLOCK, DEPENDS, Disk, Growing, MIB, Result, SECTOR, SIZE_LIMIT, TOO_LARGE};
use crate::{cut, fill, invalid, read_at, read_blocks, read_table};

const NO_BLOCK: u32 = u32::MAX;
/// Sizes that a block can have.
const BLOCKS: std::ops::RangeInclusive<u64> = SECTOR as u64..=256 * MIB;

/// Fails if it depends on another one. Gives the bytes of the disk.
fn look(file: &mut File, start: &[u8; SECTOR]) -> Result<u64> {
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

/// Reader of the disks in VHD format, fixed or growing.
pub struct Vhd {
    file: File,
    size: u64,
    /// Nothing in a fixed one, which is as if it had no format until its end.
    blocks: Option<Blocks>,
}

struct Blocks {
    size: u64,
    /// Sector of each one.
    table: Vec<u32>,
    /// Which sectors of the last one that was read have been written, a bit for each.
    used: Vec<u8>,
    last: Option<u64>,
}

impl Vhd {
    /// `start` is its first sector. Fails if it is not whole by itself.
    pub fn open(mut file: File, start: &[u8; SECTOR]) -> Result<Self> {
        let size = look(&mut file, start)?;
        let end = file.metadata()?.len();
        let mut vhd = Vhd {
            file,
            size,
            blocks: None,
        };
        if !start.starts_with(b"conectix") {
            return match end >= size.saturating_add(SECTOR as u64) {
                true => Ok(vhd),
                false => Err(cut()),
            };
        }
        let large = |part: &[u8]| u64::from_be_bytes(part[..8].try_into().unwrap());
        let small = |part: &[u8]| u32::from_be_bytes(part[..4].try_into().unwrap());
        let mut header = [0; 1024];
        read_at(&mut vhd.file, large(&start[16..]), &mut header)?;
        let block = u64::from(small(&header[32..]));
        let known = u64::from(small(&header[28..]));
        let is_right = header.starts_with(b"cxsparse") && block.is_power_of_two();
        if !is_right
            || !BLOCKS.contains(&block)
            || size > SIZE_LIMIT
            || known < size.div_ceil(block)
        {
            return Err(invalid("not a VHD disk"));
        }
        let table = read_table(
            &mut vhd.file,
            large(&header[16..]),
            size.div_ceil(block) * 4,
        )?;
        let places = table.as_chunks::<4>().0.iter().map(|at| small(at));
        let used = (block as usize)
            .div_ceil(8 * SECTOR)
            .next_multiple_of(SECTOR);
        let blocks = Blocks {
            size: block,
            table: places.collect(),
            used: vec![0; used],
            last: None,
        };
        for (index, place) in (0..).zip(&blocks.table) {
            let needed = used as u64 + block.min(size - index * block);
            if *place != NO_BLOCK && u64::from(*place) * SECTOR as u64 + needed > end {
                return Err(cut());
            }
        }
        vhd.blocks = Some(blocks);
        Ok(vhd)
    }
}

impl Disk for Vhd {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&mut self, offset: u64, target: &mut [u8]) -> Result<bool> {
        let file = &mut self.file;
        let Some(blocks) = &mut self.blocks else {
            read_at(file, offset, target)?;
            return Ok(true);
        };
        read_blocks(offset, blocks.size, target, |index, start, part| {
            let place = blocks.table.get(index as usize);
            let Some(place) = place.filter(|place| **place != NO_BLOCK) else {
                return Ok(false);
            };
            let place = u64::from(*place) * SECTOR as u64;
            if blocks.last != Some(index) {
                read_at(file, place, &mut blocks.used)?;
                blocks.last = Some(index);
            }
            read_at(file, place + blocks.used.len() as u64 + start, part)?;
            // Whatever there is in a sector that was never written, it is empty.
            for (sector, part) in part.chunks_mut(SECTOR).enumerate() {
                let sector = start as usize / SECTOR + sector;
                if blocks.used[sector / 8] & (0x80 >> (sector % 8)) == 0 {
                    part.fill(0);
                }
            }
            Ok(true)
        })
    }
}

/// A growing disk in VHD format: only the blocks with something take space.
pub struct NewVhd {
    file: File,
    /// Sector of each block.
    table: Vec<u32>,
    end: u64,
}

impl NewVhd {
    const TABLE_START: u64 = 3 * SECTOR as u64;

    pub fn create(path: &Path) -> Result<Self> {
        let mut file = File::create(path)?;
        // The size is not known yet, so there is room for the largest table.
        let table = SIZE_LIMIT / BLOCK as u64 * 4;
        let end = (Self::TABLE_START + table).next_multiple_of(MIB);
        // The first block goes after the sector that says which parts of it are used.
        let end = end + MIB - SECTOR as u64;
        file.seek(SeekFrom::Start(end))?;
        Ok(NewVhd {
            file,
            table: Vec::new(),
            end,
        })
    }
}

impl Growing for NewVhd {
    fn write(&mut self, index: u64, block: &[u8]) -> Result<()> {
        let index = index as usize;
        if (index as u64 + 1) * BLOCK as u64 > SIZE_LIMIT {
            return Err(invalid(TOO_LARGE));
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
    use crate::{Format, check_vhd, convert, from_raw, open};

    /// What a machine would read in a disk.
    pub fn read_vhd(path: &Path) -> Vec<u8> {
        let content = std::fs::read(path).unwrap();
        let small = |at: usize| u32::from_be_bytes(content[at..at + 4].try_into().unwrap());
        assert_eq!(&content[..8], b"conectix");
        assert_eq!(content[..SECTOR], content[content.len() - SECTOR..]);
        assert_eq!(&content[SECTOR..SECTOR + 8], b"cxsparse");
        let table = NewVhd::TABLE_START as usize;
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
    fn a_vhd_can_be_made_into_a_disk_of_qemu() {
        let folder = Folder::new();
        let mut content = vec![0; 3 * BLOCK + MIB as usize];
        content[10] = 1;
        content[2 * BLOCK + 3 * SECTOR + 7] = 2;
        content[3 * BLOCK + MIB as usize - 1] = 3;
        let [growing, fixed, target] =
            ["growing.vhd", "fixed.vhd", "disk.qcow2"].map(|name| folder.0.join(name));
        from_raw(&mut &content[..], &growing, Format::Vhd, nothing).unwrap();
        let mut end = footer(content.len() as u64);
        end[60..64].copy_from_slice(&2u32.to_be_bytes());
        std::fs::write(&fixed, [&content[..], &end].concat()).unwrap();
        let converted = |source: &Path| {
            convert(source, &target, Format::Qcow2, nothing)?;
            let mut disk = open(&target)?;
            let mut read = vec![7; disk.size() as usize];
            disk.read(0, &mut read)?;
            Ok::<_, crate::Error>(read)
        };
        for source in [&growing, &fixed] {
            assert!(converted(source).unwrap() == content);
            check_vhd(source, false).unwrap();
        }
        // The second block takes nothing.
        assert!(target.metadata().unwrap().len() < BLOCK as u64);

        // What was never written in a block is of no use, whatever there is in its place.
        let mut written = std::fs::read(&growing).unwrap();
        let at = NewVhd::TABLE_START as usize;
        let first = u32::from_be_bytes(written[at..at + 4].try_into().unwrap()) as usize;
        written[first * SECTOR] = 0x7f;
        std::fs::write(&growing, written).unwrap();
        content[10] = 0;
        assert!(converted(&growing).unwrap() == content);

        // One that is not whole is not taken for a disk with holes.
        let whole = std::fs::read(&fixed).unwrap();
        std::fs::write(&fixed, &whole[SECTOR..]).unwrap();
        assert!(converted(&fixed).is_err() && check_vhd(&fixed, false).is_err());
        // One that grows also says what it is at its beginning, which is never missing.
        let whole = std::fs::read(&growing).unwrap();
        std::fs::write(&growing, &whole[..whole.len() - BLOCK]).unwrap();
        assert!(check_vhd(&growing, false).is_err());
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
