//! A console of the server. It goes by a web socket, as the one of its own page.

use std::io::{self, Read, Write};

use websocket::TEXT;

use crate::labs::provider::Stream;
use crate::paths::random_bytes;

pub struct Socket {
    inner: websocket::Socket<Box<dyn Stream>>,
    /// The start of a letter whose rest has not been written yet.
    waiting: Vec<u8>,
}

impl Socket {
    /// `stream` is already connected with the server. It can be silent for less than it takes to open.
    pub fn open(mut stream: Box<dyn Stream>, host: &str, path: &str) -> io::Result<Self> {
        let headers = websocket::headers(random_bytes());
        let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{headers}\r\n");
        stream.write_all(request.as_bytes())?;
        stream.flush()?;
        Ok(Socket {
            inner: websocket::Socket::open(stream, random_bytes)?,
            waiting: Vec::new(),
        })
    }
}

impl Read for Socket {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        self.inner.read(target)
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
            self.inner.send(TEXT, &text)?;
        }
        Ok(content.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.stream.flush()
    }
}
