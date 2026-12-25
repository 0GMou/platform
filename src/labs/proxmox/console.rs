//! The serial port of a machine, through the server that has it. It is a WebSocket in which each thing
//! that is written says its size, and what is read arrives as it is.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::server::{Connection, Server};
use crate::error::{Code, Error, Result};
use crate::paths::random_bytes;

/// The server ends a conversation in which nothing is said for five minutes.
const GREETING_PAUSE: Duration = Duration::from_secs(30);
const GREETING: &[u8] = b"2";
/// Longest thing that is written at once, and longest frame that is accepted.
const CHUNK: usize = 4096;
const FRAME_LIMIT: u64 = 1024 * 1024;
const HEAD_LIMIT: usize = 16 * 1024;

// Kinds of frames, as RFC 6455 numbers them.
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

pub struct Console {
    stream: Connection,
    /// What has arrived and is not a whole frame yet.
    arrived: Vec<u8>,
    content: io::Cursor<Vec<u8>>,
    greeted: Instant,
    is_over: bool,
}

impl Console {
    /// `path` is that of the machine in the server.
    pub fn open(server: &Server, path: &str, wait: Duration) -> Result<Self> {
        let port = ("serial", "serial0");
        let given = server.ask("POST", &format!("{path}/termproxy"), &[port])?;
        let text = |name: &str| match &given[name] {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let (port, ticket) = (text("port"), text("ticket"));
        let key = STANDARD.encode(random_bytes::<16>());
        let stream = server.converse(
            &format!("{path}/vncwebsocket"),
            &[("port", &port), ("vncticket", &ticket)],
            &format!(
                "Connection: Upgrade\r\n\
                 Upgrade: websocket\r\n\
                 Sec-WebSocket-Version: 13\r\n\
                 Sec-WebSocket-Protocol: binary\r\n\
                 Sec-WebSocket-Key: {key}\r\n"
            ),
        )?;
        let mut console = Console {
            stream,
            arrived: Vec::new(),
            content: io::Cursor::default(),
            greeted: Instant::now(),
            is_over: false,
        };
        let silent = |error: io::Error| Error::new(Code::NoAnswer, error);
        console.read_head().map_err(silent)?;
        let login = format!("{}:{ticket}\n", text("user"));
        console.send(BINARY, login.as_bytes()).map_err(silent)?;
        let mut said = [0; 2];
        // A server that does not admit a key here ends the conversation: those before 9.1.
        match console.read_exact(&mut said) {
            Ok(()) if said == *b"OK" => {}
            _ => return Err(Error::new(Code::NoAnswer, "the server refuses the ticket")),
        }
        console
            .stream
            .sock
            .set_read_timeout(Some(wait))
            .map_err(silent)?;
        Ok(console)
    }

    /// Reads what the server says before the frames begin.
    fn read_head(&mut self) -> io::Result<()> {
        const END: &[u8] = b"\r\n\r\n";
        let end = loop {
            let found = self.arrived.windows(END.len()).position(|part| part == END);
            match found {
                Some(end) => break end + END.len(),
                None if self.arrived.len() > HEAD_LIMIT => return Err(wrong("a long answer")),
                None => self.receive()?,
            }
        };
        let head: Vec<u8> = self.arrived.drain(..end).collect();
        let head = String::from_utf8_lossy(&head);
        match head.split_whitespace().nth(1) {
            Some("101") => Ok(()),
            _ => Err(wrong(head.lines().next().unwrap_or_default())),
        }
    }

    fn receive(&mut self) -> io::Result<()> {
        let mut chunk = [0; 16 * 1024];
        match self.stream.read(&mut chunk)? {
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            size => {
                self.arrived.extend_from_slice(&chunk[..size]);
                Ok(())
            }
        }
    }

    fn send(&mut self, kind: u8, content: &[u8]) -> io::Result<()> {
        self.stream
            .write_all(&frame(kind, content, random_bytes()))?;
        self.stream.flush()
    }
}

fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// One whole frame. Those that go to a server are mixed with a mask.
fn frame(kind: u8, content: &[u8], mask: [u8; 4]) -> Vec<u8> {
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
fn take_frame(arrived: &mut Vec<u8>) -> io::Result<Option<(u8, Vec<u8>)>> {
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

impl Read for Console {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        loop {
            let size = self.content.read(target)?;
            if size > 0 || target.is_empty() || self.is_over {
                return Ok(size);
            }
            if self.greeted.elapsed() > GREETING_PAUSE {
                self.greeted = Instant::now();
                self.send(BINARY, GREETING)?;
            }
            match take_frame(&mut self.arrived)? {
                Some((CLOSE, _)) => self.is_over = true,
                Some((PING, content)) => self.send(PONG, &content)?,
                Some((PONG, _)) => {}
                Some((_, content)) => self.content = io::Cursor::new(content),
                None => match self.receive() {
                    Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                        self.is_over = true;
                    }
                    done => done?,
                },
            }
        }
    }
}

impl Write for Console {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        let part = &content[..content.len().min(CHUNK)];
        let message = [format!("0:{}:", part.len()).as_bytes(), part].concat();
        self.send(BINARY, &message)?;
        Ok(part.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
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
