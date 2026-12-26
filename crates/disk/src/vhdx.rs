//! The newest disks of Hyper-V. They are only checked, never written.

use std::fs::File;
use std::io::{Seek, SeekFrom};

use crate::{DEPENDS, KIB, Result, fill, invalid};

/// Names of the parts of a VHDX disk, as they are written in it.
const METADATA: [u8; 16] = *b"\x06\xa2\x7c\x8b\x90\x47\x9a\x4b\xb8\xfe\x57\x5f\x05\x0f\x88\x6e";
const PARAMETERS: [u8; 16] = *b"\x37\x67\xa1\xca\x36\xfa\x43\x4d\xb3\xb6\x33\xf0\xaa\x44\xe7\x6b";
const SIZE: [u8; 16] = *b"\x24\x42\xa5\x2f\x1b\xcd\x76\x48\xb2\x11\x5d\xbe\xd8\x3b\xf4\xb8";
const PARENT: [u8; 16] = *b"\x2d\x5f\xd3\xa8\x0b\xb3\x4d\x45\xab\xf7\xd3\xd8\x48\x34\xab\x0c";

/// Every copy of each part has to be right, so it does not matter which one the system uses.
pub fn check(file: &mut File) -> Result<u64> {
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

    let (mut is_described, mut size) = (false, None);
    for at in [192 * KIB, 256 * KIB] {
        let regions = read(at, 64 * KIB)?;
        for region in regions[16..].as_chunks::<32>().0 {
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
                if item[..16] != PARAMETERS {
                    continue;
                }
                is_described = true;
                if small(&read(place, 8)?[4..]) & 2 != 0 {
                    return Err(invalid(DEPENDS));
                }
            }
        }
    }
    let size = size.filter(|_| is_described);
    size.ok_or_else(|| invalid("not a VHDX disk"))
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
    use crate::{MIB, check_vhd};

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
        put(256 * KIB + 48, &METADATA);
        put(256 * KIB + 64, &MIB.to_le_bytes());
        put(MIB, b"metadata");
        put(MIB + 32, &PARAMETERS);
        put(MIB + 48, &(64 * KIB as u32).to_le_bytes());
        put(MIB + 64, &item);
        put(MIB + 64 * KIB + 4, &flags.to_le_bytes());
        put(MIB + 96, &SIZE);
        put(MIB + 112, &(64 * KIB as u32 + 8).to_le_bytes());
        put(MIB + 64 * KIB + 8, &(3 * MIB).to_le_bytes());
        disk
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
