//! Takes to the programs of the application in the machine what it says through whoever can only talk with
//! what it believes to be the agent of QEMU. It does not use the network of the machine.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::Result;
use crate::agent::{number, text};
use crate::system::{self, CHUNK, Talk};

/// A conversation that nobody listens to anymore. Whoever has one open asks much more often.
const SILENCE: Duration = Duration::from_secs(60);
/// After something is heard, more is expected.
const SOON: Duration = Duration::from_millis(2);
const LATER: Duration = Duration::from_millis(50);
const WHILE: Duration = Duration::from_secs(2);
/// This byte begins a conversation, whatever was left of the previous one.
const START: u8 = 0xff;

const KNOWN: [&str; 8] = [
    "guest-ping",
    "guest-sync",
    "guest-sync-delimited",
    "guest-info",
    "guest-fsfreeze-status",
    "guest-exec",
    "guest-exec-status",
    "guest-shutdown",
];

#[derive(Default)]
struct Waiting {
    content: Vec<u8>,
    is_over: bool,
}

/// What a program has said and nobody has asked for yet.
#[derive(Default)]
struct Heard {
    waiting: Mutex<Waiting>,
    change: Condvar,
}

impl Heard {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    fn listen(&self, mut program: Talk) {
        let mut part = vec![0; 64 * 1024];
        loop {
            let size = program.read(&mut part).unwrap_or(0);
            let mut waiting = self.lock();
            waiting.content.extend(&part[..size]);
            if size == 0 {
                waiting.is_over = true;
                return;
            }
            // Without this, a program that says a lot would fill the memory.
            let is_full = |waiting: &mut Waiting| waiting.content.len() >= 4 * CHUNK;
            drop(self.change.wait_while(waiting, is_full));
        }
    }

    /// Something of it, and whether there will be nothing more.
    fn take(&self) -> (Vec<u8>, bool) {
        let mut waiting = self.lock();
        let size = waiting.content.len().min(CHUNK);
        let content = waiting.content.drain(..size).collect();
        self.change.notify_all();
        (content, waiting.is_over && waiting.content.is_empty())
    }
}

/// A conversation with a program, whose answer waits until it is asked for.
struct Line {
    program: Talk,
    heard: Arc<Heard>,
    used: Instant,
}

impl Line {
    fn open(program: Talk) -> io::Result<Self> {
        let heard = Arc::new(Heard::default());
        let (listener, listened) = (heard.clone(), program.try_clone()?);
        thread::spawn(move || listener.listen(listened));
        Ok(Line {
            program,
            heard,
            used: Instant::now(),
        })
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let _ = self.program.shutdown(Shutdown::Both);
        self.heard.lock().content.clear();
        self.heard.change.notify_all();
    }
}

/// All the conversations, each one with the number that the application has given it.
pub struct Lines<F> {
    open: BTreeMap<u64, Line>,
    /// Reaches the program that listens in a port.
    reach: F,
}

impl<F: Fn(u32) -> io::Result<Talk>> Lines<F> {
    pub fn new(reach: F) -> Self {
        Lines {
            open: BTreeMap::new(),
            reach,
        }
    }

    fn line(&mut self, number: u64) -> Result<&mut Line> {
        let line = self.open.get_mut(&number);
        let line = line.ok_or_else(|| format!("without the conversation {number}"))?;
        line.used = Instant::now();
        Ok(line)
    }

    fn execute(&mut self, request: &Value) -> Result<Value> {
        let arguments = request["arg"].as_array().map_or(&[][..], Vec::as_slice);
        let argument = |place: usize| -> Result<u64> {
            let written = arguments.get(place).and_then(Value::as_str);
            Ok(written.unwrap_or_default().parse()?)
        };
        let number = argument(0)?;
        match text(request, "path")? {
            "open" => {
                let program = (self.reach)(argument(1)?.try_into()?)?;
                self.open.insert(number, Line::open(program)?);
            }
            "write" => {
                // Once by whoever carries it, and once so that it is text.
                let content = STANDARD.decode(text(request, "input-data")?)?;
                let content = STANDARD.decode(content)?;
                self.line(number)?.program.write_all(&content)?;
            }
            "end" => self.line(number)?.program.shutdown(Shutdown::Write)?,
            "close" => drop(self.open.remove(&number)),
            other => return Err(format!("{other} is not supported").into()),
        }
        Ok(json!({ "pid": number }))
    }

    fn state(&mut self, request: &Value) -> Result<Value> {
        let number = number(request, "pid")?;
        let (content, is_over) = self.line(number)?.heard.take();
        // Proxmox takes out one of the two, and what is left has to be text.
        let said = STANDARD.encode(STANDARD.encode(content));
        let mut facts = json!({ "exited": is_over, "out-data": said });
        if is_over {
            facts["exitcode"] = json!(0);
            self.open.remove(&number);
        }
        Ok(facts)
    }

    /// Nothing if it does not expect an answer.
    fn obey(&mut self, order: &Value) -> Result<Option<Value>> {
        let request = &order["arguments"];
        Ok(Some(match text(order, "execute")? {
            "guest-ping" => json!({}),
            "guest-sync" | "guest-sync-delimited" => request["id"].clone(),
            "guest-info" => {
                let known = KNOWN
                    .map(|name| json!({ "name": name, "enabled": true, "success-response": true }));
                json!({ "version": "0", "supported_commands": known })
            }
            "guest-fsfreeze-status" => json!("thawed"),
            "guest-exec" => self.execute(request)?,
            "guest-exec-status" => self.state(request)?,
            "guest-shutdown" => {
                let how = match request["mode"].as_str() {
                    Some("reboot") => "restart",
                    _ => "off",
                };
                system::power(how)?;
                return Ok(None);
            }
            other => return Err(format!("{other} is not supported").into()),
        }))
    }

    /// What has to be written after reading an order.
    fn answer(&mut self, order: &[u8]) -> Option<Vec<u8>> {
        let order = order.trim_ascii();
        if order.is_empty() {
            return None;
        }
        let order: Value = serde_json::from_slice(order).unwrap_or_default();
        let answer = match self.obey(&order) {
            Ok(None) => return None,
            Ok(Some(answer)) => json!({ "return": answer }),
            Err(error) => {
                json!({ "error": { "class": "GenericError", "desc": error.to_string() } })
            }
        };
        let is_marked = order["execute"] == "guest-sync-delimited";
        let mut said: Vec<u8> = is_marked.then_some(START).into_iter().collect();
        said.extend(format!("{answer}\n").as_bytes());
        Some(said)
    }

    /// Attends to a port until it fails. Reading from it gives nothing when there is nothing.
    pub fn attend(&mut self, port: &mut (impl Read + Write)) -> io::Result<()> {
        let mut heard: Option<Instant> = None;
        let (mut part, mut message) = (vec![0; 64 * 1024], Vec::new());
        loop {
            let size = port.read(&mut part)?;
            self.open.retain(|_, line| line.used.elapsed() < SILENCE);
            if size == 0 {
                let is_soon = heard.is_some_and(|heard| heard.elapsed() < WHILE);
                thread::sleep(if is_soon { SOON } else { LATER });
                continue;
            }
            heard = Some(Instant::now());
            for byte in &part[..size] {
                match *byte {
                    START => message.clear(),
                    b'\n' => {
                        if let Some(said) = self.answer(&message) {
                            port.write_all(&said)?;
                            port.flush()?;
                        }
                        message.clear();
                    }
                    byte => message.push(byte),
                }
            }
        }
    }
}
