//! The port of the agent of QEMU in a machine, where one JSON goes in each line. QEMU only lets one in at
//! once, so whoever asks something leaves as soon as it has its answer.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::error::{Code, Error, Result};
use crate::labs::line::Carrier;
use crate::paths::random_bytes;

/// The port is slow, and there can be others in front.
const PATIENCE: Duration = Duration::from_secs(20);
/// This byte begins a conversation, whatever was left of the previous one.
const START: u8 = 0xff;
/// Longest line. The agent keeps at most 16 MB of what an order says, and encodes it.
const LINE_LIMIT: u64 = 32 * 1024 * 1024;

pub struct Agent {
    pub folder: PathBuf,
    pub socket: String,
}

impl Agent {
    fn ask(&self, order: &str, content: Value) -> Result<Value> {
        let silent = |error: std::io::Error| Error::new(Code::NoAnswer, error);
        let mut stream = super::open_socket(&self.folder, &self.socket).map_err(silent)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let number = u32::from_le_bytes(random_bytes()) >> 1;
        let first = json!({ "execute": "guest-sync-delimited", "arguments": { "id": number } });
        let order = json!({ "execute": order, "arguments": content });
        let mut said = vec![START];
        said.extend(format!("{first}\n{order}\n").into_bytes());
        stream.write_all(&said).map_err(silent)?;
        find_answer(&mut BufReader::new(stream), number)
    }
}

/// Reads until what answers to whoever began with this number, and then the answer itself.
fn find_answer(stream: &mut impl BufRead, number: u32) -> Result<Value> {
    let silent = |error: std::io::Error| Error::new(Code::NoAnswer, error);
    let start = Instant::now();
    let mut is_own = false;
    loop {
        let mut line = Vec::new();
        let mut limited = (&mut *stream).take(LINE_LIMIT);
        let size = limited.read_until(b'\n', &mut line).map_err(silent)?;
        if size == 0 || start.elapsed() > PATIENCE {
            return Err(Error::new(Code::NoAnswer, "the agent"));
        }
        let place = line.iter().rposition(|byte| *byte == START);
        let line = &line[place.map_or(0, |place| place + 1)..];
        let mut said: Value = serde_json::from_slice(line).unwrap_or_default();
        if is_own {
            return match said["error"]["desc"].as_str() {
                Some(problem) => Err(Error::new(Code::NoAnswer, problem)),
                None => Ok(said.get_mut("return").map(Value::take).unwrap_or_default()),
            };
        }
        is_own = place.is_some() && said["return"] == number;
    }
}

/// What Proxmox does with what it is given and with what it receives.
impl Carrier for Agent {
    fn run(&self, command: &[&str], content: Option<&str>) -> Result<()> {
        let (path, parts) = command.split_first().unwrap_or((&"", &[]));
        let mut order = json!({ "path": path, "arg": parts });
        if let Some(content) = content {
            order["input-data"] = json!(STANDARD.encode(content));
        }
        self.ask("guest-exec", order).map(drop)
    }

    fn state(&self, number: &str) -> Result<(bool, String)> {
        let wrong = |error: &dyn std::fmt::Display| Error::new(Code::NoAnswer, error);
        let number: u32 = number.parse().map_err(|error| wrong(&error))?;
        let answer = self.ask("guest-exec-status", json!({ "pid": number }))?;
        let content = answer["out-data"].as_str().unwrap_or_default();
        let content = STANDARD.decode(content).map_err(|error| wrong(&error))?;
        let content = String::from_utf8(content).map_err(|error| wrong(&error))?;
        Ok((answer["exited"] == true, content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_for_another_is_not_an_answer() {
        let read = |said: &[u8]| find_answer(&mut &said[..], 7);
        let mut said =
            b"half\"}\n\xff{\"return\":6}\n{\"return\":\"wrong\"}\nx\xff{\"return\":7}\n".to_vec();
        assert!(read(&said).is_err());
        said.extend(b"{\"return\":\"right\"}\n");
        assert_eq!(read(&said).unwrap(), "right");
        let failed = b"\xff{\"return\":7}\n{\"error\":{\"desc\":\"off\"}}\n";
        assert_eq!(read(failed).unwrap_err().detail, "off");
        // One that has no shape.
        assert_eq!(read(b"\xff{\"return\":7}\n[]\n").unwrap(), Value::Null);
        // One that never ends its line.
        assert!(find_answer(&mut BufReader::new(std::io::repeat(b'x')), 7).is_err());
    }
}
