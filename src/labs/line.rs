//! A conversation with a program of a machine through the port of the agent of QEMU. Whoever carries it
//! only knows how to ask that agent to run something and to say how it ended, so that is how it goes.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::error::{Code, Error, Result};
use crate::paths::random_bytes;

/// The most that Proxmox admits at once, as text.
const LIMIT: usize = 65536 / 4 * 3;
/// How often it asks whether there is something to read: often after some movement, and little if
/// nothing happens.
const FIRST_PAUSE: Duration = Duration::from_millis(10);
const LAST_PAUSE: Duration = Duration::from_millis(500);
/// How long a program of a machine has to end when whoever was talking with it leaves.
const PATIENCE_TO_LEAVE: Duration = Duration::from_secs(5);

/// The same failure for whoever reads or writes. If what is cut is the way to its server, it says nothing of the
/// machine.
fn failure(error: Error) -> io::Error {
    let kind = match error.code {
        Code::Unreachable => io::ErrorKind::HostUnreachable,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, error.to_string())
}

/// Takes the orders to the agent of a machine.
pub trait Carrier: Send + Sync {
    /// Asks it to run something. `content` is what it reads, as text.
    fn run(&self, command: &[&str], content: Option<&str>) -> Result<()>;
    /// Whether what it was running has ended, and what it has written since the last time, as text.
    fn state(&self, number: &str) -> Result<(bool, String)>;
}

pub struct Line {
    carrier: Arc<dyn Carrier>,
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
    carrier: Arc<dyn Carrier>,
    number: String,
}

impl End {
    fn say(&self, action: &str, content: Option<&[u8]>) -> Result<()> {
        let content = content.map(|content| STANDARD.encode(content));
        self.carrier
            .run(&[action, &self.number], content.as_deref())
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
    pub fn open(carrier: Arc<dyn Carrier>, port: u32, wait: Duration) -> Result<Self> {
        let number = u32::from_le_bytes(random_bytes()) >> 1;
        let (number, port) = (number.max(1).to_string(), port.to_string());
        carrier.run(&["open", &number, &port], None)?;
        Ok(Line {
            carrier,
            number,
            waiting: Vec::new(),
            arrived: io::Cursor::default(),
            is_over: false,
            wait,
        })
    }

    pub fn end(&self) -> End {
        End {
            carrier: self.carrier.clone(),
            number: self.number.clone(),
        }
    }

    /// What has arrived since the last time, which can be nothing.
    fn ask(&mut self) -> Result<Vec<u8>> {
        let (is_over, content) = self.carrier.state(&self.number)?;
        self.is_over = is_over;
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
        self.end().write(&content).map_err(failure)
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
            let content = self.ask().map_err(failure)?;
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

/// Takes the terminal of the learner to a port of a machine, until one of them ends.
pub fn enter(open: impl FnOnce(Duration) -> Result<Line>) -> Result<()> {
    // Someone who thinks does not say anything.
    let silence = Duration::from_secs(24 * 60 * 60);
    outlive_client();
    let mut line = open(silence)?;
    let end = line.end();
    let has_left = Arc::new(AtomicBool::new(false));
    let leaving = has_left.clone();
    thread::spawn(move || {
        let mut chunk = vec![0; 256 * 1024];
        let mut input = io::stdin().lock();
        loop {
            match input.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(size) if end.write(&chunk[..size]).is_err() => return,
                Ok(_) => {}
            }
        }
        leaving.store(true, Ordering::Relaxed);
        let _ = end.end();
        // The program of the machine ends by itself, unless it has not heard it.
        loop {
            thread::sleep(PATIENCE_TO_LEAVE);
            let _ = end.close();
        }
    });
    let mut output = io::stdout().lock();
    let mut chunk = vec![0; 256 * 1024];
    loop {
        let size = match line.read(&mut chunk) {
            Err(_) if has_left.load(Ordering::Relaxed) => 0,
            read => read?,
        };
        if size == 0 {
            return Ok(());
        }
        let written = output.write_all(&chunk[..size]);
        match written.and_then(|()| output.flush()) {
            // Nobody reads it anymore. The conversation is closed on the way out.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            result => result?,
        }
    }
}

/// The client of SSH kills the program that takes it to the machine as soon as it ends, and the machine
/// would keep the conversation open for a while. It only admits some of them at once.
fn outlive_client() {
    #[cfg(unix)]
    for signal in [libc::SIGHUP, libc::SIGINT] {
        // SAFETY: it only says that the signal is ignored, and nothing else in this process uses it.
        unsafe { libc::signal(signal, libc::SIG_IGN) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Cut;

    impl Carrier for Cut {
        fn run(&self, order: &[&str], _content: Option<&str>) -> Result<()> {
            match order[0] {
                "open" => Ok(()),
                _ => Err(Error::new(Code::Unreachable, "cut")),
            }
        }

        fn state(&self, _number: &str) -> Result<(bool, String)> {
            Err(Error::new(Code::Unreachable, "cut"))
        }
    }

    #[test]
    fn a_server_that_is_not_reached_is_told_from_a_machine_that_does_not_answer() {
        let mut line = Line::open(Arc::new(Cut), 1, Duration::ZERO).unwrap();
        line.write_all(b"order").unwrap();
        let written = line.flush().unwrap_err().kind();
        let read = line.read(&mut [0; 8]).unwrap_err().kind();
        assert_eq!([written, read], [io::ErrorKind::HostUnreachable; 2]);
    }
}
