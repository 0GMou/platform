//! Talks with a server by a WebSocket, over a connection that is already open. Whoever uses it chooses how
//! that connection is made and which random numbers it has.

mod frame;

use std::io::{self, ErrorKind, Read, Write};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

pub use frame::{BINARY, TEXT};
use frame::{CLOSE, PING, PONG, frame, take_frame};

const PATIENCE_TO_OPEN: Duration = Duration::from_secs(10);
/// Longest header of an answer.
const HEADER_LIMIT: usize = 16 * 1024;

fn wrong(what: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what)
}

/// The headers with which it is asked for. `key` is random.
pub fn headers(key: [u8; 16]) -> String {
    let key = STANDARD.encode(key);
    format!(
        "Upgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
    )
}

/// Reading it gives what the server says, without where each message ends.
pub struct Socket<S> {
    pub stream: S,
    /// Gives a new random mask for each message.
    mask: fn() -> [u8; 4],
    /// What has arrived and is not a whole message yet.
    left: Vec<u8>,
    arrived: io::Cursor<Vec<u8>>,
    is_over: bool,
}

impl<S: Read + Write> Socket<S> {
    /// Waits for the answer of the server, which has already been asked. `stream` can be silent for less
    /// than it takes to open.
    pub fn open(mut stream: S, mask: fn() -> [u8; 4]) -> io::Result<Self> {
        const END: &[u8] = b"\r\n\r\n";
        let mut left = Vec::new();
        let start = Instant::now();
        let end = loop {
            if let Some(end) = left.windows(END.len()).position(|part| part == END) {
                break end + END.len();
            }
            let mut chunk = [0; 1024];
            let is_late = left.len() > HEADER_LIMIT || start.elapsed() > PATIENCE_TO_OPEN;
            match stream.read(&mut chunk) {
                Err(error) if is_silence(&error) && !is_late => {}
                Ok(size) if size > 0 && !is_late => left.extend(&chunk[..size]),
                Err(error) => return Err(error),
                Ok(_) => return Err(wrong("the server does not open the conversation")),
            }
        };
        let header: Vec<_> = left.drain(..end).collect();
        let header = String::from_utf8_lossy(&header);
        let first = header.lines().next().unwrap_or_default();
        if first.split(' ').nth(1) != Some("101") {
            return Err(wrong(first));
        }
        Ok(Socket {
            stream,
            mask,
            left,
            arrived: io::Cursor::default(),
            is_over: false,
        })
    }

    /// Sends a whole message, which is [`TEXT`] or [`BINARY`].
    pub fn send(&mut self, kind: u8, content: &[u8]) -> io::Result<()> {
        self.stream
            .write_all(&frame(kind, content, (self.mask)()))?;
        self.stream.flush()
    }
}

impl<S: Read + Write> Read for Socket<S> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        loop {
            let size = self.arrived.read(target)?;
            if size > 0 || self.is_over || target.is_empty() {
                return Ok(size);
            }
            if let Some((kind, content)) = take_frame(&mut self.left)? {
                match kind {
                    CLOSE => self.is_over = true,
                    PING => self.send(PONG, &content)?,
                    PONG => {}
                    _ => self.arrived = io::Cursor::new(content),
                }
                continue;
            }
            let mut chunk = [0; 16 * 1024];
            match self.stream.read(&mut chunk) {
                Ok(0) => self.is_over = true,
                Ok(size) => self.left.extend(&chunk[..size]),
                // It went away without saying it.
                Err(error) if error.kind() == ErrorKind::UnexpectedEof => self.is_over = true,
                Err(error) => return Err(error),
            }
        }
    }
}

/// Whether nothing has arrived yet, and it can be read again.
fn is_silence(error: &io::Error) -> bool {
    use ErrorKind::{Interrupted, TimedOut, WouldBlock};
    matches!(error.kind(), TimedOut | WouldBlock | Interrupted)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that has already said everything.
    struct Server {
        says: io::Cursor<Vec<u8>>,
        hears: Vec<u8>,
    }

    impl Read for Server {
        fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
            self.says.read(target)
        }
    }

    impl Write for Server {
        fn write(&mut self, content: &[u8]) -> io::Result<usize> {
            self.hears.write(content)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn open(says: &[u8]) -> io::Result<Socket<Server>> {
        let server = Server {
            says: io::Cursor::new(says.to_vec()),
            hears: Vec::new(),
        };
        Socket::open(server, || [0; 4])
    }

    #[test]
    fn a_conversation_is_read_as_one_text() {
        let mut says = b"HTTP/1.1 101 Yes\r\n\r\n".to_vec();
        says.extend(b"\x81\x02ab\x89\x01p\x82\x01c\x88\x00\x81\x01d");
        let mut socket = open(&says).unwrap();
        let mut heard = String::new();
        socket.read_to_string(&mut heard).unwrap();
        assert_eq!(heard, "abc");
        assert_eq!(socket.stream.hears, b"\x8a\x81\0\0\0\0p");
    }

    #[test]
    fn a_server_that_refuses_is_not_listened_to() {
        let refused = open(b"HTTP/1.1 403 No\r\n\r\n").err().unwrap();
        assert_eq!(refused.to_string(), "HTTP/1.1 403 No");
        assert!(open(b"HTTP/1.1 101").is_err());
    }
}
