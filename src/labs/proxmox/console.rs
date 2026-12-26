//! The serial port of a machine, through the server that has it. It is a WebSocket in which each thing
//! that is written says its size, and what is read arrives as it is.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use websocket::{BINARY, Socket};

use super::server::{Connection, Server};
use crate::error::{Code, Error, Result};
use crate::paths::random_bytes;

/// The server ends a conversation in which nothing is said for five minutes.
const GREETING_PAUSE: Duration = Duration::from_secs(30);
const GREETING: &[u8] = b"2";
/// Longest thing that is written at once.
const CHUNK: usize = 4096;

pub struct Console {
    socket: Socket<Connection>,
    greeted: Instant,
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
        let headers = websocket::headers(random_bytes());
        let stream = server.converse(
            &format!("{path}/vncwebsocket"),
            &[("port", &port), ("vncticket", &ticket)],
            &format!("{headers}Sec-WebSocket-Protocol: binary\r\n"),
        )?;
        let silent = |error: io::Error| Error::new(Code::NoAnswer, error);
        let mut socket = Socket::open(stream, random_bytes).map_err(silent)?;
        let login = format!("{}:{ticket}\n", text("user"));
        socket.send(BINARY, login.as_bytes()).map_err(silent)?;
        let mut said = [0; 2];
        // A server that does not admit a key here ends the conversation: those before 9.1.
        match socket.read_exact(&mut said) {
            Ok(()) if said == *b"OK" => {}
            _ => return Err(Error::new(Code::NoAnswer, "the server refuses the ticket")),
        }
        let connection = &socket.stream.sock;
        connection.set_read_timeout(Some(wait)).map_err(silent)?;
        Ok(Console {
            socket,
            greeted: Instant::now(),
        })
    }
}

impl Read for Console {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if self.greeted.elapsed() > GREETING_PAUSE {
            self.greeted = Instant::now();
            self.socket.send(BINARY, GREETING)?;
        }
        self.socket.read(target)
    }
}

impl Write for Console {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        let part = &content[..content.len().min(CHUNK)];
        let message = [format!("0:{}:", part.len()).as_bytes(), part].concat();
        self.socket.send(BINARY, &message)?;
        Ok(part.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.stream.flush()
    }
}
