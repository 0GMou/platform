//! The serial port of a machine, through the server that has it. It is a WebSocket in which each thing
//! that is written says its size, and what is read arrives as it is.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::server::{Connection, Server};
use crate::error::{Code, Error, Result};
use crate::labs::frames::{BINARY, CLOSE, PING, PONG, frame, take_frame, wrong};
use crate::paths::random_bytes;

/// The server ends a conversation in which nothing is said for five minutes.
const GREETING_PAUSE: Duration = Duration::from_secs(30);
const GREETING: &[u8] = b"2";
/// Longest thing that is written at once.
const CHUNK: usize = 4096;
const HEAD_LIMIT: usize = 16 * 1024;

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
