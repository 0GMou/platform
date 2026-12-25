//! A conversation with a program of a machine, through the server that has it. The server only knows
//! how to ask the agent of QEMU to run something and to say how it ended, so that is how it goes.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::server::Server;
use crate::error::Result;
use crate::paths::random_bytes;

/// The most that the server admits at once, as text.
const LIMIT: usize = 65536 / 4 * 3;
/// How often it asks whether there is something to read: often after some movement, and little if
/// nothing happens.
const FIRST_PAUSE: Duration = Duration::from_millis(10);
const LAST_PAUSE: Duration = Duration::from_millis(500);

pub struct Line {
    server: Arc<Server>,
    path: String,
    number: String,
    waiting: Vec<u8>,
    arrived: io::Cursor<Vec<u8>>,
    is_over: bool,
    /// Longest silence.
    wait: Duration,
}

/// Which conversation of which machine it is, to use it from two places.
#[derive(Clone)]
pub struct End {
    server: Arc<Server>,
    path: String,
    number: String,
}

impl End {
    fn say(&self, action: &str, content: Option<&[u8]>) -> Result<()> {
        let mut fields = vec![("command", action), ("command", self.number.as_str())];
        let content = content.map(|content| STANDARD.encode(content));
        fields.extend(
            content
                .iter()
                .map(|content| ("input-data", content.as_str())),
        );
        self.server
            .ask("POST", &format!("{}/exec", self.path), &fields)
            .map(drop)
    }

    pub fn write(&self, content: &[u8]) -> Result<()> {
        content
            .chunks(LIMIT)
            .try_for_each(|chunk| self.say("write", Some(chunk)))
    }

    /// Says that nothing more will be written.
    pub fn end(&self) -> Result<()> {
        self.say("end", None)
    }

    /// Ends the conversation without waiting for the program.
    pub fn close(&self) -> Result<()> {
        self.say("close", None)
    }
}

impl Line {
    /// `path` is that of the agent of the machine.
    pub fn open(server: Arc<Server>, path: String, port: u32, wait: Duration) -> Result<Self> {
        let number = u32::from_le_bytes(random_bytes()) >> 1;
        let (number, port) = (number.max(1).to_string(), port.to_string());
        let fields = [
            ("command", "open"),
            ("command", number.as_str()),
            ("command", port.as_str()),
        ];
        server.ask("POST", &format!("{path}/exec"), &fields)?;
        Ok(Line {
            server,
            path,
            number,
            waiting: Vec::new(),
            arrived: io::Cursor::default(),
            is_over: false,
            wait,
        })
    }

    pub fn end(&self) -> End {
        End {
            server: self.server.clone(),
            path: self.path.clone(),
            number: self.number.clone(),
        }
    }

    /// What has arrived since the last time, which can be nothing.
    fn ask(&mut self) -> Result<Vec<u8>> {
        let path = format!("{}/exec-status", self.path);
        let answer = self
            .server
            .ask("GET", &path, &[("pid", self.number.as_str())])?;
        self.is_over = answer["exited"] == 1 || answer["exited"] == true;
        let content = answer["out-data"].as_str().unwrap_or_default();
        STANDARD
            .decode(content)
            .map_err(|error| io::Error::other(error).into())
    }
}

impl Write for Line {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.waiting.extend(content);
        Ok(content.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let content = std::mem::take(&mut self.waiting);
        self.end()
            .write(&content)
            .map_err(|error| io::Error::other(error.to_string()))
    }
}

impl Read for Line {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        let start = Instant::now();
        let mut pause = FIRST_PAUSE;
        loop {
            let size = self.arrived.read(target)?;
            if size > 0 || self.is_over || target.is_empty() {
                return Ok(size);
            }
            let content = self.ask();
            let content = content.map_err(|error| io::Error::other(error.to_string()))?;
            if !content.is_empty() || self.is_over {
                self.arrived = io::Cursor::new(content);
                continue;
            }
            if start.elapsed() > self.wait {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(pause);
            pause = (pause * 5 / 4).min(LAST_PAUSE);
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        // The machine also forgets it by itself after a while.
        if !self.is_over {
            let _ = self.end().close();
        }
    }
}
