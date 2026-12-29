//! Orders to a machine that is on, by the control channel of QEMU: one JSON per line.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};
use std::{io, thread};

use serde_json::{Value, json};

use crate::error::{Code, Error, Result};
use crate::labs::provider::PATIENCE_WITH_MEMORY;

const PATIENCE: Duration = Duration::from_secs(120);
const PAUSE: Duration = Duration::from_millis(20);

pub struct Control {
    stream: BufReader<UnixStream>,
}

impl Control {
    pub fn new(stream: UnixStream) -> Result<Self> {
        // Another conversation with the same machine can be going on, and it is one at a time.
        stream.set_read_timeout(Some(PATIENCE_WITH_MEMORY))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut control = Control {
            stream: BufReader::new(stream),
        };
        control.read()?;
        control.stream.get_ref().set_read_timeout(Some(PATIENCE))?;
        control.ask("qmp_capabilities", json!({}))?;
        control.settle()?;
        Ok(control)
    }

    /// Waits for the work that an application that was killed left halfway. It can only be that,
    /// because whoever starts one stays until it ends.
    fn settle(&mut self) -> Result<()> {
        let start = Instant::now();
        loop {
            let jobs = self.ask("query-jobs", json!({}))?;
            let jobs = jobs.as_array().cloned().unwrap_or_default();
            for job in &jobs {
                if job["status"] == "concluded" {
                    self.ask("job-dismiss", json!({ "id": job["id"] }))?;
                }
            }
            if jobs.is_empty() {
                return Ok(());
            }
            if start.elapsed() > PATIENCE_WITH_MEMORY {
                return Err(Error::new(Code::NoAnswer, "query-jobs"));
            }
            thread::sleep(PAUSE);
        }
    }

    fn read(&mut self) -> Result<Value> {
        let mut line = String::new();
        let read = self.stream.read_line(&mut line);
        match read.and_then(|size| match size {
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            _ => Ok(serde_json::from_str(&line)?),
        }) {
            Ok(value) => Ok(value),
            Err(error) => {
                let code = match error.kind() {
                    io::ErrorKind::WouldBlock => Code::NoAnswer,
                    _ => Code::Hypervisor,
                };
                Err(Error::new(code, format!("QEMU: {error}")))
            }
        }
    }

    pub fn ask(&mut self, order: &str, arguments: Value) -> Result<Value> {
        let id = crate::paths::unique();
        let line = json!({ "execute": order, "arguments": arguments, "id": id });
        let sent = self
            .stream
            .get_mut()
            .write_all(format!("{line}\n").as_bytes());
        sent.map_err(|error| Error::new(Code::Hypervisor, format!("{order}: {error}")))?;
        loop {
            // What happens meanwhile also arrives here, and the answer to what an application that was
            // killed had asked.
            let mut answer = self.read()?;
            if answer["id"] != *id {
                continue;
            }
            if let Some(error) = answer["error"]["desc"].as_str() {
                return Err(Error::new(Code::Hypervisor, format!("{order}: {error}")));
            }
            if answer.get("return").is_some() {
                return Ok(answer["return"].take());
            }
        }
    }

    /// Runs something long and waits until it ends.
    pub fn work(&mut self, order: &str, mut arguments: Value) -> Result<()> {
        let id = format!("job-{}", crate::paths::unique());
        arguments["job-id"] = json!(id);
        // It does not answer anything while it reads or writes the memory of the machine.
        let stream = self.stream.get_ref();
        stream.set_read_timeout(Some(PATIENCE_WITH_MEMORY))?;
        self.ask(order, arguments)?;
        let start = Instant::now();
        loop {
            let jobs = self.ask("query-jobs", json!({}))?;
            let own = jobs.as_array().into_iter().flatten();
            let own = own.into_iter().find(|job| job["id"] == *id);
            let Some(job) = own else {
                return Err(Error::new(Code::Hypervisor, format!("{order}: lost")));
            };
            if job["status"] == "concluded" {
                self.ask("job-dismiss", json!({ "id": id }))?;
                return match job["error"].as_str() {
                    Some(error) => Err(Error::new(Code::Hypervisor, format!("{order}: {error}"))),
                    None => Ok(()),
                };
            }
            if start.elapsed() > PATIENCE_WITH_MEMORY {
                return Err(Error::new(Code::NoAnswer, order));
            }
            thread::sleep(PAUSE);
        }
    }

    /// Ends the machine at once. It does not always have time to answer.
    pub fn quit(mut self) {
        let _ = self.stream.get_ref().set_read_timeout(Some(PATIENCE));
        let _ = self.ask("quit", json!({}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The machine answers late to an application that was killed, and still has its work.
    #[test]
    fn what_another_application_left_halfway_is_not_mixed() {
        let (own, other) = UnixStream::pair().unwrap();
        let machine = thread::spawn(move || {
            let mut writer = other.try_clone().unwrap();
            let mut say = |line: Value| writeln!(writer, "{line}").unwrap();
            say(json!({ "QMP": {} }));
            say(json!({ "return": {}, "id": "other" }));
            let mut left = 2;
            for line in BufReader::new(other).lines().map_while(io::Result::ok) {
                let asked: Value = serde_json::from_str(&line).unwrap();
                say(json!({ "event": "STOP" }));
                let answer = match asked["execute"].as_str().unwrap() {
                    "query-jobs" if left > 0 => {
                        let status = if left == 2 { "running" } else { "concluded" };
                        left -= 1;
                        json!([{ "id": "lost", "status": status }])
                    }
                    "query-jobs" => json!([]),
                    "job-dismiss" => {
                        assert_eq!(asked["arguments"]["id"], "lost");
                        json!({})
                    }
                    "wrong" => {
                        say(json!({ "error": { "desc": "no" }, "id": asked["id"] }));
                        continue;
                    }
                    order => json!(order),
                };
                say(json!({ "return": answer, "id": asked["id"] }));
            }
            left
        });
        let mut control = Control::new(own).unwrap();
        assert_eq!(control.ask("status", json!({})).unwrap(), "status");
        assert_eq!(
            control.ask("wrong", json!({})).unwrap_err().detail,
            "wrong: no"
        );
        drop(control);
        assert_eq!(machine.join().unwrap(), 0);
    }
}
