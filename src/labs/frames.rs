//! The frames of a WebSocket, which is how some servers give the console of a machine.

use std::io;

/// Longest frame that is accepted.
const FRAME_LIMIT: u64 = 1024 * 1024;

// Kinds of frames, as RFC 6455 numbers them.
pub const TEXT: u8 = 1;
pub const BINARY: u8 = 2;
pub const CLOSE: u8 = 8;
pub const PING: u8 = 9;
pub const PONG: u8 = 10;

pub fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// One whole frame. Those that go to a server are mixed with a mask.
pub fn frame(kind: u8, content: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut frame = vec![0x80 | kind];
    match content.len() {
        size @ 0..126 => frame.push(0x80 | size as u8),
        size @ 126..0x1_0000 => {
            frame.push(0x80 | 126);
            frame.extend((size as u16).to_be_bytes());
        }
        size => {
            frame.push(0x80 | 127);
            frame.extend((size as u64).to_be_bytes());
        }
    }
    frame.extend(mask);
    let mixed = content.iter().zip(mask.iter().cycle());
    frame.extend(mixed.map(|(byte, mask)| byte ^ mask));
    frame
}

/// Takes the first frame out of what has arrived, if it is whole.
pub fn take_frame(arrived: &mut Vec<u8>) -> io::Result<Option<(u8, Vec<u8>)>> {
    let [first, second, ..] = arrived[..] else {
        return Ok(None);
    };
    if second & 0x80 != 0 {
        return Err(wrong("a frame with a mask"));
    }
    let long = match second {
        126 => 2,
        127 => 8,
        _ => 0,
    };
    let start = 2 + long;
    let Some(digits) = arrived.get(2..start) else {
        return Ok(None);
    };
    let size = match long {
        0 => u64::from(second),
        _ => digits
            .iter()
            .fold(0, |size, byte| size << 8 | u64::from(*byte)),
    };
    if size > FRAME_LIMIT {
        return Err(wrong("a long frame"));
    }
    let end = start + size as usize;
    if arrived.len() < end {
        return Ok(None);
    }
    let content = arrived[start..end].to_vec();
    arrived.drain(..end);
    Ok(Some((first & 0x0f, content)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_only_taken_when_it_is_whole() {
        for size in [0, 5, 126, 70_000] {
            let content = vec![b'a'; size];
            // Those of the server have no mask.
            let mut sent = frame(BINARY, &content, [0; 4]);
            sent[1] &= 0x7f;
            let start = sent.len() - size - 4;
            sent.drain(start..start + 4);
            let mut arrived = Vec::new();
            for byte in &sent[..sent.len() - 1] {
                arrived.push(*byte);
                if arrived.len() < 20 {
                    assert!(take_frame(&mut arrived).unwrap().is_none());
                }
            }
            assert!(take_frame(&mut arrived).unwrap().is_none());
            arrived.extend([sent[sent.len() - 1], 0x80]);
            assert_eq!(take_frame(&mut arrived).unwrap(), Some((BINARY, content)));
            assert_eq!(arrived, [0x80]);
        }
    }

    #[test]
    fn what_goes_to_the_server_is_mixed_with_its_mask() {
        // The example of RFC 6455, in 5.7.
        let sent = frame(1, b"Hello", [0x37, 0xfa, 0x21, 0x3d]);
        let known = [
            0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58,
        ];
        assert_eq!(sent, known);
    }
}
