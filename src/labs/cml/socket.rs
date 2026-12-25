//! A console of the server. It goes by a web socket, as the one of its own page.

use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rustls::{ClientConnection, StreamOwned};

use crate::client::{self, Trust};
use crate::labs::frames::{CLOSE, PING, PONG, TEXT, frame, take_frame, wrong};
use crate::paths::random_bytes;

const PATIENCE_TO_OPEN: Duration = Duration::from_secs(10);
/// Longest header of an answer.
const HEADER_LIMIT: usize = 16 * 1024;

pub struct Socket {
    stream: StreamOwned<ClientConnection, TcpStream>,
    /// What has come and is not a whole message yet.
    left: Vec<u8>,
    arrived: io::Cursor<Vec<u8>>,
    /// The start of a letter whose rest has not been written yet.
    waiting: Vec<u8>,
    is_over: bool,
}

impl Socket {
    /// `wait` is the longest time of each reading.
    pub fn open(url: &str, trust: &Trust, path: &str, wait: Duration) -> io::Result<Self> {
        let mut stream = client::connect(url, trust, PATIENCE_TO_OPEN)?;
        let host = url.trim_start_matches("https://");
        let key = STANDARD.encode(random_bytes::<16>());
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes())?;
        stream.flush()?;
        let mut left = Vec::new();
        let start = Instant::now();
        let end = loop {
            if let Some(end) = left.windows(4).position(|part| part == b"\r\n\r\n") {
                break end + 4;
            }
            let mut chunk = [0; 1024];
            let size = stream.read(&mut chunk)?;
            if size == 0 || left.len() > HEADER_LIMIT || start.elapsed() > PATIENCE_TO_OPEN {
                return Err(wrong("the server does not open the console"));
            }
            left.extend(&chunk[..size]);
        };
        let header: Vec<_> = left.drain(..end).collect();
        let header = String::from_utf8_lossy(&header);
        let first = header.lines().next().unwrap_or_default();
        if first.split(' ').nth(1) != Some("101") {
            return Err(wrong(first));
        }
        stream.sock.set_read_timeout(Some(wait))?;
        Ok(Socket {
            stream,
            left,
            arrived: io::Cursor::default(),
            waiting: Vec::new(),
            is_over: false,
        })
    }

    fn say(&mut self, kind: u8, content: &[u8]) -> io::Result<()> {
        self.stream.write_all(&frame(kind, content, random_bytes()))
    }
}

impl Read for Socket {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        loop {
            let size = self.arrived.read(target)?;
            if size > 0 || self.is_over || target.is_empty() {
                return Ok(size);
            }
            if let Some((kind, content)) = take_frame(&mut self.left)? {
                match kind {
                    CLOSE => self.is_over = true,
                    PING => {
                        self.say(PONG, &content)?;
                        self.stream.flush()?;
                    }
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

impl Write for Socket {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.waiting.extend(content);
        // The server only takes text, and a letter can come in two parts.
        let whole = match std::str::from_utf8(&self.waiting) {
            Ok(text) => text.len(),
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            // It is not text at all, so it goes as well as it can.
            Err(_) => {
                self.waiting = String::from_utf8_lossy(&self.waiting).into_owned().into();
                self.waiting.len()
            }
        };
        let text: Vec<_> = self.waiting.drain(..whole).collect();
        if !text.is_empty() {
            self.say(TEXT, &text)?;
        }
        Ok(content.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}
