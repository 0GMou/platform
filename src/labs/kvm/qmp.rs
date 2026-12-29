//! Orders to a machine that is on, by the control channel of QEMU: one JSON per line.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};
use std::{io, thread};

use serde_json::{Value, json};
use standard::certification::list;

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
        self.wait_for_memory()?;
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

    /// From here on, it can take as long as moving the memory of the machine.
    fn wait_for_memory(&self) -> Result<()> {
        let stream = self.stream.get_ref();
        Ok(stream.set_read_timeout(Some(PATIENCE_WITH_MEMORY))?)
    }

    /// Takes out of a disk the memory that has just been loaded from it, of a machine that has not gone on yet.
    /// QEMU leaves it there, shared with the point that it comes from, and the next time it copies each piece
    /// before writing over it, waiting twice for the disk of the computer. The memory begins after the end of
    /// the disk, so growing over it and going back to the same size frees it.
    pub fn free_memory(&mut self, node: &str) -> Result<()> {
        self.wait_for_memory()?;
        let memory = self.ask("query-memory-size-summary", json!({}))?;
        let nodes = self.ask("query-named-block-nodes", json!({ "flat": true }))?;
        let mut nodes = list(&nodes).iter();
        let disk = nodes.find(|disk| disk["node-name"] == node);
        let sizes = disk.and_then(|disk| sizes(&disk["image"], &memory));
        let lost = || Error::new(Code::Hypervisor, format!("query-named-block-nodes: {node}"));
        let (size, grown) = sizes.ok_or_else(lost)?;
        let mut resize = |size| {
            let order = json!({ "node-name": node, "size": size });
            self.ask("block_resize", order)
        };
        // If it cannot grow, only the next time is slow. With another size it cannot go on.
        let _ = resize(grown);
        resize(size).map(drop)
    }

    /// Ends the machine at once. It does not always have time to answer.
    pub fn quit(mut self) {
        let _ = self.stream.get_ref().set_read_timeout(Some(PATIENCE));
        let _ = self.ask("quit", json!({}));
    }
}

/// Size of a disk, and the one with which it covers the memory that is kept after its end. That memory
/// begins where a table of its format does. Each table is a cluster with an entry of 8 bytes for each cluster.
fn sizes(image: &Value, memory: &Value) -> Option<(u64, u64)> {
    let size = image["virtual-size"].as_u64()?;
    let cluster = image["cluster-size"].as_u64()?;
    let table = cluster * (cluster / 8);
    // With the memory goes how its devices are, which is much less than a table.
    let own = memory["base-memory"].as_u64()? + table;
    let kept = list(&image["snapshots"]).iter();
    let kept = kept.filter_map(|moment| moment["vm-state-size"].as_u64());
    let longest = kept.fold(own, u64::max);
    let grown = size.next_multiple_of(table) + longest.next_multiple_of(table);
    Some((size, grown))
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

    /// A machine whose disk is of 4 GiB and a bit, which fails each time that it is told to have the size given.
    fn free(refused: Option<u64>) -> (Result<()>, Vec<u64>) {
        const GIB: u64 = 1024 * 1024 * 1024;
        let (own, other) = UnixStream::pair().unwrap();
        let machine = thread::spawn(move || {
            let mut writer = other.try_clone().unwrap();
            writeln!(writer, "{}", json!({ "QMP": {} })).unwrap();
            let mut sizes = Vec::new();
            for line in BufReader::new(other).lines().map_while(io::Result::ok) {
                let asked: Value = serde_json::from_str(&line).unwrap();
                let mut answer = json!({ "return": {}, "id": asked["id"] });
                match asked["execute"].as_str().unwrap() {
                    "query-jobs" => answer["return"] = json!([]),
                    "query-memory-size-summary" => {
                        answer["return"] = json!({ "base-memory": GIB });
                    }
                    "query-named-block-nodes" => {
                        let points =
                            json!([{ "vm-state-size": 3 * GIB + 1 }, { "vm-state-size": 0 }]);
                        let image = json!({
                            "virtual-size": 4 * GIB + 512, "cluster-size": 65536, "snapshots": points,
                        });
                        let other = json!({ "node-name": "settings", "image": {} });
                        answer["return"] = json!([other, { "node-name": "disk", "image": image }]);
                    }
                    "block_resize" => {
                        let size = asked["arguments"]["size"].as_u64().unwrap();
                        sizes.push(size);
                        if refused == Some(size) {
                            answer = json!({ "error": { "desc": "full" }, "id": asked["id"] });
                        }
                    }
                    _ => {}
                }
                writeln!(writer, "{answer}").unwrap();
            }
            sizes
        });
        let mut control = Control::new(own).unwrap();
        let freed = control.free_memory("disk");
        drop(control);
        (freed, machine.join().unwrap())
    }

    #[test]
    fn the_disk_ends_with_its_size_when_its_memory_is_freed() {
        let half = 512 * 1024 * 1024;
        let (size, grown) = (8 * half + 512, (9 + 7) * half);
        let (freed, sizes) = free(None);
        assert_eq!(sizes, [grown, size]);
        freed.unwrap();
        // That it does not grow only makes the next time slow, but it cannot go on with another size.
        let (freed, sizes) = free(Some(grown));
        assert_eq!(sizes, [grown, size]);
        freed.unwrap();
        assert_eq!(free(Some(size)).0.unwrap_err().detail, "block_resize: full");
    }
}
