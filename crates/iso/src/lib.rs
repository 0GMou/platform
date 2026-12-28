//! Writes the small disc with which a new machine configures itself: a few files in one folder, in
//! ISO 9660 with the Joliet names that every system reads. It also says what one that someone else wrote has.

use std::io::{self, Read, Seek, SeekFrom};

const SECTOR: usize = 2048;
/// Sectors before the files: 16 empty ones, three descriptors, four tables and two folders.
const FILES_START: usize = 25;
const PATH_TABLE: u32 = 10;

pub fn build(label: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut starts = Vec::new();
    let mut end = FILES_START;
    for (_, content) in files {
        starts.push(end);
        end += content.len().div_ceil(SECTOR);
    }
    let mut disc = vec![0; end * SECTOR];
    let mut put = |sector: usize, content: &[u8]| {
        disc[sector * SECTOR..][..content.len()].copy_from_slice(content);
    };
    put(16, &descriptor(1, label, end, 19, 23));
    put(17, &descriptor(2, label, end, 21, 24));
    put(18, b"\xffCD001\x01");
    for (sector, folder) in [(19, 23u32), (21, 24)] {
        for (offset, number) in [folder.to_le_bytes(), folder.to_be_bytes()]
            .iter()
            .enumerate()
        {
            let parent = if offset == 0 { [1, 0] } else { [0, 1] };
            put(
                sector + offset,
                &[&[1, 0][..], number, &parent, &[0, 0]].concat(),
            );
        }
    }
    for (sector, is_joliet) in [(23, false), (24, true)] {
        let itself = |name| entry(&[name], sector, SECTOR, true);
        let mut folder = [itself(0), itself(1)].concat();
        for (index, (name, content)) in files.iter().enumerate() {
            let name = match is_joliet {
                true => wide(name),
                false => format!("FILE{index}.;1").into_bytes(),
            };
            folder.extend(entry(&name, starts[index], content.len(), false));
        }
        assert!(folder.len() <= SECTOR, "too many files for one sector");
        put(sector, &folder);
    }
    for ((_, content), start) in files.iter().zip(&starts) {
        put(*start, content);
    }
    disc
}

/// Whether a disc has a file or a folder. Its path is written as in the shortest names of the format, such
/// as `EFI/BOOT/BOOTX64.EFI`.
pub fn has(disc: &mut (impl Read + Seek), path: &str) -> io::Result<bool> {
    /// Nobody writes a longer one, and what it says is not trusted.
    const LONGEST_FOLDER: u64 = 1 << 20;
    let mut folder = [0; 34];
    disc.seek(SeekFrom::Start(16 * SECTOR as u64 + 156))?;
    disc.read_exact(&mut folder)?;
    let mut folder = place(&folder);
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let mut content = Vec::new();
        disc.seek(SeekFrom::Start(folder.0))?;
        disc.by_ref()
            .take(folder.1.min(LONGEST_FOLDER))
            .read_to_end(&mut content)?;
        // An entry is never in two sectors.
        let found = content.chunks(SECTOR).find_map(|sector| {
            let mut rest = sector;
            loop {
                let length = usize::from(*rest.first()?);
                let entry = rest.get(..length).filter(|entry| entry.len() > 33)?;
                let name = entry.get(33..33 + usize::from(entry[32]))?;
                let name = name.split(|byte| *byte == b';').next().unwrap_or_default();
                let is_folder = entry[25] & 2 != 0;
                if name.eq_ignore_ascii_case(part.as_bytes())
                    && (is_folder || parts.peek().is_none())
                {
                    return Some(place(entry));
                }
                rest = &rest[length..];
            }
        });
        match found {
            Some(found) => folder = found,
            None => return Ok(false),
        }
    }
    Ok(true)
}

/// Where what an entry names begins, and its size.
fn place(entry: &[u8]) -> (u64, u64) {
    let number = |at: usize| {
        let bytes = [entry[at], entry[at + 1], entry[at + 2], entry[at + 3]];
        u64::from(u32::from_le_bytes(bytes))
    };
    (number(2) * SECTOR as u64, number(10))
}

/// Whether a disc says that it also has its files in UDF, as those with files too large for this format.
pub fn has_udf(disc: &mut (impl Read + Seek)) -> io::Result<bool> {
    let mut start = Vec::new();
    disc.seek(SeekFrom::Start(16 * SECTOR as u64))?;
    disc.by_ref()
        .take(16 * SECTOR as u64)
        .read_to_end(&mut start)?;
    let mut marks = start.chunks(SECTOR).filter_map(|sector| sector.get(1..5));
    Ok(marks.any(|mark| mark == b"NSR0"))
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// A number written in both orders, as the format asks.
fn both(number: usize) -> [u8; 8] {
    let number = number as u32;
    let mut bytes = [0; 8];
    bytes[..4].copy_from_slice(&number.to_le_bytes());
    bytes[4..].copy_from_slice(&number.to_be_bytes());
    bytes
}

fn entry(name: &[u8], sector: usize, size: usize, is_folder: bool) -> Vec<u8> {
    let length = (33 + name.len()).next_multiple_of(2);
    let mut entry = vec![length as u8, 0];
    entry.extend(both(sector));
    entry.extend(both(size));
    // 1 January 2000. The date of the disc says nothing.
    entry.extend([100, 1, 1, 0, 0, 0, 0]);
    entry.extend([if is_folder { 2 } else { 0 }, 0, 0, 1, 0, 0, 1]);
    entry.push(name.len() as u8);
    entry.extend(name);
    entry.resize(length, 0);
    entry
}

fn descriptor(kind: u8, label: &str, sectors: usize, table: u32, folder: usize) -> Vec<u8> {
    let is_joliet = kind == 2;
    let mut sector = vec![0; SECTOR];
    let mut put =
        |at: usize, content: &[u8]| sector[at..][..content.len()].copy_from_slice(content);
    let blank = |size: usize| match is_joliet {
        true => wide(&" ".repeat(size / 2)),
        false => vec![b' '; size],
    };
    put(0, &[kind]);
    put(1, b"CD001\x01");
    // System, set, publisher, preparer, application, and three files that do not exist.
    for (at, size) in [
        (8, 32),
        (40, 32),
        (190, 128),
        (318, 128),
        (446, 128),
        (574, 128),
    ] {
        put(at, &blank(size));
    }
    put(702, &blank(110));
    let label = if is_joliet { wide(label) } else { label.into() };
    put(40, &label);
    put(80, &both(sectors));
    if is_joliet {
        put(88, b"%/E");
    }
    for at in [120, 124] {
        put(at, &[1, 0, 0, 1]);
    }
    put(128, &[0, 8, 8, 0]);
    put(132, &both(PATH_TABLE as usize));
    put(140, &table.to_le_bytes());
    put(148, &(table + 1).to_be_bytes());
    put(156, &entry(&[0], folder, SECTOR, true));
    for at in [813, 830, 847, 864] {
        put(at, b"0000000000000000\0");
    }
    put(881, &[1]);
    sector
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_found_by_its_long_name() {
        let files: [(&str, &[u8]); 2] = [("user-data", b"one"), ("meta-data", &[7; 3000])];
        let disc = build("cidata", &files);
        let number = |at: usize| u32::from_le_bytes(disc[at..at + 4].try_into().unwrap()) as usize;
        let joliet = 17 * SECTOR;
        assert_eq!(disc[joliet..joliet + 6], *b"\x02CD001");
        assert_eq!(disc[joliet + 40..][..12], *wide("cidata"));
        assert_eq!(number(joliet + 80) * SECTOR, disc.len());
        let mut at = number(joliet + 156 + 2) * SECTOR;
        let mut found = Vec::new();
        while disc[at] > 0 {
            let name = &disc[at + 33..][..usize::from(disc[at + 32])];
            let content = &disc[number(at + 2) * SECTOR..][..number(at + 10)];
            found.push((name.to_vec(), content));
            at += usize::from(disc[at]);
        }
        // The first two are the folder itself and the one that has it.
        let wanted = files.map(|(name, content)| (wide(name), content));
        assert_eq!(found[2..], wanted);
    }

    #[test]
    fn what_a_disc_has_is_known() {
        // One with a folder inside another one, where the files of the first one were.
        let mut disc = build("one", &[("a", &[0; SECTOR]), ("b", &[0; SECTOR])]);
        let has = |disc: &[u8], path: &str| has(&mut io::Cursor::new(disc), path).unwrap();
        assert!(has(&disc, "FILE0."));
        assert!(!has(&disc, "FILE2.") && !has(&disc, "FILE0./FILE0."));
        let inside = [
            entry(&[0], FILES_START, SECTOR, true),
            entry(b"PXEBOOT", FILES_START + 1, SECTOR, true),
        ];
        disc[FILES_START * SECTOR..][..inside.concat().len()].copy_from_slice(&inside.concat());
        let images = entry(b"IMAGES", FILES_START, SECTOR, true);
        disc[23 * SECTOR + 68..][..images.len()].copy_from_slice(&images);
        assert!(has(&disc, "IMAGES") && has(&disc, "IMAGES/PXEBOOT"));
        assert!(!has(&disc, "PXEBOOT") && !has(&disc, "IMAGES/PXEBOOT/VMLINUZ"));
        // One that says that its folder is outside, or that is cut.
        disc[16 * SECTOR + 158..][..4].fill(0xff);
        assert!(!has(&disc, "IMAGES"));
        assert!(super::has(&mut io::Cursor::new(&disc[..SECTOR]), "IMAGES").is_err());

        let is_udf = |disc: &[u8]| has_udf(&mut io::Cursor::new(disc)).unwrap();
        assert!(!is_udf(&disc));
        disc[20 * SECTOR..][..6].copy_from_slice(b"\0NSR02");
        assert!(is_udf(&disc));
    }
}
