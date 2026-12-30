//! The interface of a server of Proxmox VE: how to ask it for something, and to wait until it does it.

use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use codes::{encode, form};
use serde_json::Value;
use standard::certification::list;
use ureq::Agent;
use ureq::http::Request;

use super::LIST_LIMIT;
use crate::client::{self, Fingerprint, Trust};
use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::system::keys::Secret;
use disk::Whole;

/// Longest silence to something that is answered at once. The largest files go apart.
const PATIENCE: Duration = Duration::from_secs(60);
const TASK_LIMIT: Duration = Duration::from_secs(15 * 60);
const UPLOAD_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
const FIRST_PAUSE: Duration = Duration::from_millis(50);
const LAST_PAUSE: Duration = Duration::from_secs(1);
/// When a machine goes off, the server cleans what it leaves in its own time and without saying it. If
/// the machine is on again before that, nothing else can be done with it for half a minute.
const CLEANING: Duration = Duration::from_secs(3);
const BUSY_LIMIT: Duration = Duration::from_secs(2 * 60);
/// The server cuts an upload in which it reads nothing for five seconds, as happens when its disk cannot
/// keep up with the network. Each time it is sent again at half the speed.
const UPLOADS: usize = 5;
/// In bytes per second, below which it is not the disk that cannot keep up.
const SLOWEST_UPLOAD: f64 = 1e7;

/// Where it is and how to enter, as the learner writes it.
#[derive(Clone)]
pub struct Address {
    /// As `https://server:8006`.
    pub url: String,
    /// As `user@realm!token`.
    pub token: String,
    pub trust: Trust,
}

pub struct Server {
    address: Address,
    secret: Secret,
    agent: Agent,
    uploads: Agent,
    /// The one that has the storage of the labs.
    pub node: String,
    /// When the last machine went off.
    went_off: Mutex<Option<Instant>>,
}

/// Whether something has not even begun because the server was busy with the machine.
fn is_busy(error: &Error) -> bool {
    let is_waiting = |text: &str| error.detail.contains(text);
    is_waiting("start worker failed") || is_waiting("can't lock file") && is_waiting("got timeout")
}

/// Whether something has begun, although the server says that it could not: it was so busy that it did not
/// manage to add it to the list of what it is doing, which is the last thing that it does before answering.
fn is_not_listed(error: &Error) -> bool {
    error.detail.contains("tasks/.active.lock")
}

/// Whether the server has failed because a machine or its disk went away while it looked at all of them.
pub fn is_gone(error: &Error) -> bool {
    let says = |text: &str| error.detail.contains(text);
    says("Configuration file") && says("does not exist")
        || says("qemu-img: Could not open") && says("No such file or directory")
}

pub type Connection = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

/// Pairs of names and values.
pub type Fields<'a> = &'a [(&'a str, &'a str)];

/// Reads the address of a server: without a protocol nor a port, they are those of Proxmox.
pub fn parse_address(written: &str) -> Result<String> {
    let invalid = || Error::new(Code::InvalidAddress, written);
    let written = written.trim().trim_end_matches('/');
    let host = match written.split_once("://") {
        Some(("https", host)) => host,
        Some(_) => return Err(invalid()),
        None => written,
    };
    // What someone copies from the address bar has the rest of the page after it.
    let host = host.split(['/', '#', '?']).next().unwrap_or_default();
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-._:[]".contains(c);
    if host.is_empty() || !host.chars().all(is_plain) {
        return Err(invalid());
    }
    let after_name = host.rsplit(']').next().unwrap_or_default();
    let host = match after_name.contains(':') {
        true => host.to_string(),
        false => format!("{host}:8006"),
    };
    let url = format!("https://{}", host.to_lowercase());
    match url.parse::<ureq::http::Uri>() {
        Ok(_) => Ok(url),
        Err(_) => Err(invalid()),
    }
}

/// Everything of the application there has this name.
pub fn name() -> &'static str {
    BRAND["identifier"].as_str().unwrap_or_default()
}

fn unreachable(error: ureq::Error) -> Error {
    Error::new(Code::Unreachable, error)
}

impl Server {
    /// Enters in a server and finds what was prepared in it.
    pub fn enter(address: Address, secret: Secret) -> Result<Self> {
        let mut server = Server {
            agent: client::agent(&address.trust, PATIENCE),
            uploads: client::agent(&address.trust, UPLOAD_LIMIT),
            address,
            secret,
            node: String::new(),
            went_off: Mutex::default(),
        };
        let nodes = server.get("/nodes")?;
        for node in list(&nodes) {
            let node = node["node"].as_str().unwrap_or_default();
            let storages = server.get(&format!("/nodes/{node}/storage"));
            let is_own = |storage: &Value| storage["storage"] == name() && storage["active"] == 1;
            // One of the nodes can be off.
            if storages.is_ok_and(|storages| list(&storages).iter().any(is_own)) {
                server.node = node.to_string();
                return Ok(server);
            }
        }
        Err(Error::new(Code::NoProxmox, name()))
    }

    /// The certificate of a server, when the system does not trust it.
    pub fn unknown_certificate(url: &str) -> Result<Option<Fingerprint>> {
        let agent = client::agent(&Trust::System, PATIENCE);
        // Without a key it answers that it does not know who asks, which is enough.
        match agent.get(url).call() {
            Ok(_) => Ok(None),
            Err(_) => client::fingerprint(url).map(Some).map_err(unreachable),
        }
    }

    fn path(&self, path: &str) -> String {
        // With a bar at the beginning, it is not of a node.
        match path.strip_prefix('/') {
            Some(path) => format!("{}/api2/json/{path}", self.address.url),
            None => format!("{}/api2/json/nodes/{}/{path}", self.address.url, self.node),
        }
    }

    fn key(&self) -> String {
        format!(
            "PVEAPIToken={}={}",
            self.address.token,
            self.secret.reveal()
        )
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        self.ask("GET", path, &[])
    }

    /// Everything of one kind. It fails if any of them is being deleted while the server looks at it, so then
    /// it is asked again.
    pub fn all(&self, path: &str, fields: Fields) -> Result<Vec<Value>> {
        let start = Instant::now();
        loop {
            match self.ask("GET", path, fields) {
                Err(error) if is_gone(&error) && start.elapsed() < LIST_LIMIT => {
                    thread::sleep(Duration::from_millis(200));
                }
                found => return Ok(list(&found?).to_vec()),
            }
        }
    }

    pub fn ask(&self, method: &str, path: &str, fields: Fields) -> Result<Value> {
        let has_body = matches!(method, "POST" | "PUT");
        let mut url = self.path(path);
        if !has_body && !fields.is_empty() {
            url = format!("{url}?{}", form(fields));
        }
        let request = Request::builder()
            .method(method)
            .uri(url)
            .header("Authorization", self.key());
        let sent = match has_body {
            true => {
                let request = request.header("Content-Type", "application/x-www-form-urlencoded");
                self.agent.run(request.body(form(fields)).map_err(wrong)?)
            }
            false => self.agent.run(request.body(()).map_err(wrong)?),
        };
        answer(path, sent)
    }

    /// The page of the server with the screen of a machine. Whoever has not entered in it before has to.
    pub fn screen(&self, number: u64, machine: &str) -> String {
        let number = number.to_string();
        let fields = form(&[
            ("console", "kvm"),
            ("novnc", "1"),
            ("vmid", &number),
            ("vmname", machine),
            ("node", &self.node),
            ("resize", "scale"),
        ]);
        format!("{}/?{fields}", self.address.url)
    }

    /// Asks for a conversation of its own. What the server answers has not been read yet.
    pub fn converse(&self, path: &str, fields: Fields, headers: &str) -> Result<Connection> {
        let failed = |error: std::io::Error| Error::new(Code::Unreachable, error);
        let mut stream =
            client::connect(&self.address.url, &self.address.trust, PATIENCE).map_err(failed)?;
        let url = self.path(path);
        let target = url.strip_prefix(&self.address.url).unwrap_or_default();
        let host = self.address.url.trim_start_matches("https://");
        let question = format!(
            "GET {target}?{} HTTP/1.1\r\nHost: {host}\r\nAuthorization: {}\r\n{headers}\r\n",
            form(fields),
            self.key()
        );
        stream.write_all(question.as_bytes()).map_err(failed)?;
        Ok(stream)
    }

    /// Asks for something that takes a while, and returns the task that does it.
    pub fn launch(&self, method: &str, path: &str, fields: Fields) -> Result<String> {
        let start = Instant::now();
        let asked = self.ask(method, path, fields);
        if asked.as_ref().is_err_and(is_not_listed) {
            let new = fields.iter().find(|(name, _)| *name == "vmid");
            let number = new.map(|(_, number)| *number);
            let number = number.or_else(|| path.strip_prefix("qemu/")?.split('/').next());
            // Asked for again, it would be done twice: there would be two machines with the same name.
            if let Some(number) = number
                && let Some(task) = self.last_task(number, start)?
            {
                return Ok(task);
            }
        }
        Ok(asked?.as_str().unwrap_or_default().to_string())
    }

    /// The last task of a machine that has begun since then, as the log of the server says.
    fn last_task(&self, number: &str, since: Instant) -> Result<Option<String>> {
        // Its clock can be another one, and it only counts whole seconds.
        let now = self.get("time")?["time"].as_u64().unwrap_or(0);
        let since = now.saturating_sub(since.elapsed().as_secs() + 1);
        let log = self.get("/cluster/log?max=200")?;
        let messages = list(&log).iter().filter_map(|entry| entry["msg"].as_str());
        let begun = messages.filter_map(|message| {
            let task = message.strip_prefix("starting task ")?;
            let parts: Vec<_> = task.split(':').collect();
            let start = u64::from_str_radix(parts.get(4)?, 16).ok()?;
            (*parts.get(6)? == number && start >= since).then(|| (start, task.to_string()))
        });
        Ok(begun.max().map(|(_, task)| task))
    }

    /// The same, until it ends.
    pub fn run(&self, method: &str, path: &str, fields: Fields) -> Result<()> {
        let start = Instant::now();
        loop {
            let done = self.launch(method, path, fields);
            match done.and_then(|task| self.wait(&task)) {
                Err(error) if is_busy(&error) && start.elapsed() < BUSY_LIMIT => {}
                done => return done,
            }
        }
    }

    /// The same for several places at once. Returns what has happened in each one.
    pub fn run_all(&self, method: &str, paths: &[String], fields: Fields) -> Vec<Result<()>> {
        let launched = paths.iter().map(|path| self.launch(method, path, fields));
        let launched: Vec<_> = launched.collect();
        let done = paths.iter().zip(launched);
        let done = done.map(
            |(path, task)| match task.and_then(|task| self.wait(&task)) {
                Err(error) if is_busy(&error) => self.run(method, path, fields),
                done => done,
            },
        );
        done.collect()
    }

    /// Says that a machine has gone off.
    pub fn note_off(&self) {
        *self.off_time() = Some(Instant::now());
    }

    /// Waits, before a machine goes on, until those that went off are clean.
    pub fn let_clean(&self) {
        let last = *self.off_time();
        if let Some(last) = last {
            thread::sleep(CLEANING.saturating_sub(last.elapsed()));
        }
    }

    fn off_time(&self) -> MutexGuard<'_, Option<Instant>> {
        self.went_off
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    /// Waits for a task, and fails with what it says at the end.
    pub fn wait(&self, task: &str) -> Result<()> {
        // Some things are done at once, and have no task.
        if !task.starts_with("UPID:") {
            return Ok(());
        }
        let node = task.split(':').nth(1).unwrap_or(&self.node);
        let path = format!("/nodes/{node}/tasks/{}", encode(task));
        let start = Instant::now();
        let mut pause = FIRST_PAUSE;
        loop {
            let state = self.get(&format!("{path}/status"))?;
            if state["status"] == "stopped" {
                let end = state["exitstatus"].as_str().unwrap_or_default();
                if end == "OK" || end.starts_with("WARNINGS") {
                    return Ok(());
                }
                let log = self.ask("GET", &format!("{path}/log"), &[("limit", "500")]);
                let log = log.unwrap_or_default();
                let lines = list(&log).iter().filter_map(|line| line["t"].as_str());
                let lines: Vec<_> = lines.collect();
                let last = &lines[lines.len().saturating_sub(10)..];
                let detail = format!("{end}\n{}", last.join("\n"));
                return Err(Error::new(Code::Hypervisor, detail.trim()));
            }
            if start.elapsed() > TASK_LIMIT {
                return Err(Error::new(
                    Code::Hypervisor,
                    format!("it does not end: {task}"),
                ));
            }
            thread::sleep(pause);
            pause = (pause * 2).min(LAST_PAUSE);
        }
    }

    /// Leaves a file in the storage of the labs.
    pub fn upload(
        &self,
        kind: &str,
        file: &str,
        content: &Path,
        mut say: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let start = Instant::now();
        let mut cuts = 0;
        let mut speed = f64::INFINITY;
        loop {
            let mut begun = Instant::now();
            let mut sent = 0;
            let result = self.send_file(kind, file, content, |done| {
                if done == 0 {
                    begun = Instant::now();
                }
                sent = done;
                let due = Duration::from_secs_f64(done as f64 / speed);
                thread::sleep(due.saturating_sub(begun.elapsed()));
                say(done)
            });
            match result {
                Err(error) if is_busy(&error) && start.elapsed() < BUSY_LIMIT => {}
                Err(error)
                    if error.code == Code::Unreachable
                        && sent > 0
                        && cuts + 1 < UPLOADS
                        && start.elapsed() < UPLOAD_LIMIT =>
                {
                    cuts += 1;
                    let half = sent as f64 / begun.elapsed().as_secs_f64() / 2.0;
                    speed = half.max(SLOWEST_UPLOAD);
                }
                done => return done,
            }
        }
    }

    fn send_file(
        &self,
        kind: &str,
        file: &str,
        content: &Path,
        say: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let edge = codes::hexadecimal(&crate::paths::random_bytes::<16>());
        let start = format!(
            "--{edge}\r\nContent-Disposition: form-data; name=\"content\"\r\n\r\n{kind}\r\n\
             --{edge}\r\nContent-Disposition: form-data; name=\"filename\"; filename=\"{file}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        );
        let end = format!("\r\n--{edge}--\r\n");
        let content = File::open(content)?;
        let length = content.metadata()?.len();
        let size = (start.len() + end.len()) as u64 + length;
        // If it became shorter, the library would wait forever for the rest.
        let content = Whole::new(content, length);
        let failure = std::cell::RefCell::new(None);
        let mut body = Watched {
            inner: Cursor::new(start).chain(content).chain(Cursor::new(end)),
            done: 0,
            say,
            failure: &failure,
        };
        let path = format!("storage/{}/upload", name());
        let sent = self
            .uploads
            .post(self.path(&path))
            .header("Authorization", self.key())
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={edge}"),
            )
            // It does not admit a body whose size is not said.
            .header("Content-Length", size.to_string())
            .send(ureq::SendBody::from_reader(&mut body));
        if let Some(error) = failure.take() {
            return Err(error);
        }
        let task = answer(&path, sent)?;
        self.wait(task.as_str().unwrap_or_default())
    }

    /// What there is in the storage of the labs, of one kind.
    pub fn contents(&self, kind: &str) -> Result<Vec<Value>> {
        let path = format!("storage/{}/content", name());
        self.all(&path, &[("content", kind)])
    }

    /// Names of its files, of one kind.
    pub fn files(&self, kind: &str) -> Result<Vec<String>> {
        let files = self.contents(kind)?;
        let names = files.iter().filter_map(file_name);
        Ok(names.map(str::to_string).collect())
    }

    pub fn remove_file(&self, kind: &str, file: &str) -> Result<()> {
        let volume = encode(&volume(kind, file));
        self.run(
            "DELETE",
            &format!("storage/{}/content/{volume}", name()),
            &[],
        )
    }
}

/// The name of a file, as the storage lists it.
pub fn file_name(listed: &Value) -> Option<&str> {
    let (_, name) = listed["volid"].as_str()?.split_once('/')?;
    Some(name)
}

/// The machine of a disk. Some versions of the server write its number between quotes.
pub fn owner(listed: &Value) -> Option<u64> {
    let number = &listed["vmid"];
    number.as_u64().or_else(|| number.as_str()?.parse().ok())
}

/// Bytes that a file really takes, if the storage knows it.
pub fn taken(listed: &Value) -> u64 {
    let known = listed["used"].as_u64().or(listed["size"].as_u64());
    known.unwrap_or(0)
}

/// How a machine names a file of the storage of the labs.
pub fn volume(kind: &str, file: &str) -> String {
    format!("{}:{kind}/{file}", name())
}

/// Says how much of something has been read, and stops if whoever listens fails.
struct Watched<'a, T, F> {
    inner: T,
    done: u64,
    say: F,
    failure: &'a std::cell::RefCell<Option<Error>>,
}

impl<T: Read, F: FnMut(u64) -> Result<()>> Read for Watched<'_, T, F> {
    fn read(&mut self, target: &mut [u8]) -> std::io::Result<usize> {
        if let Err(error) = (self.say)(self.done) {
            self.failure.replace(Some(error));
            return Err(std::io::Error::other("cancelled"));
        }
        let size = self.inner.read(target)?;
        self.done += size as u64;
        Ok(size)
    }
}

fn wrong(error: ureq::http::Error) -> Error {
    Error::new(Code::InvalidRequest, error)
}

type Sent = std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>;

fn answer(path: &str, sent: Sent) -> Result<Value> {
    let mut response = sent.map_err(unreachable)?;
    let status = response.status();
    let body = response.body_mut().read_to_string().map_err(unreachable)?;
    let mut said: Value = serde_json::from_str(&body).unwrap_or_default();
    if status.is_success() {
        // It is always there, although it is nothing. Without it, someone else has answered.
        let start = || body.chars().take(200).collect::<String>();
        let data = said.get_mut("data").map(Value::take);
        return data
            .ok_or_else(|| Error::new(Code::Unreachable, format!("{path}: {status} {}", start())));
    }
    let message = said["message"].as_str().unwrap_or_default().trim();
    let problems = match &said["errors"] {
        Value::Null => String::new(),
        problems => format!(" {problems}"),
    };
    let detail = format!("{path}: {status} {message}{problems}");
    let code = match status.as_u16() {
        401 => Code::NoProxmoxAccess,
        403 => Code::NoProxmoxPermission,
        // Its door answers, but not the service behind it.
        502..=504 | 595..=599 => Code::Unreachable,
        _ => Code::Hypervisor,
    };
    Err(Error::new(code, detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_understood_as_it_is_copied() {
        for (written, url) in [
            ("192.168.1.10", "https://192.168.1.10:8006"),
            (
                " https://Server.lan:8006/#v1:0:18 ",
                "https://server.lan:8006",
            ),
            ("server:443", "https://server:443"),
            ("[fd00::1]", "https://[fd00::1]:8006"),
            ("https://[fd00::1]:8006/", "https://[fd00::1]:8006"),
        ] {
            assert_eq!(parse_address(written).unwrap(), url, "{written}");
        }
        for wrong in ["", "http://server", "user@server", "a b", "server:port:x"] {
            assert!(parse_address(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn what_a_disk_takes_is_what_the_storage_says_and_not_what_it_can_grow() {
        let listed = serde_json::json!({
            "volid": "labs:100/vm-100-disk-0.qcow2", "size": 9000, "used": 300, "vmid": "100",
        });
        assert_eq!((owner(&listed), taken(&listed)), (Some(100), 300));
        let listed = serde_json::json!({ "volid": "labs:import/a.qcow2", "size": 20 });
        assert_eq!((owner(&listed), taken(&listed)), (None, 20));
        assert_eq!(file_name(&listed), Some("a.qcow2"));
    }

    #[test]
    fn the_page_of_someone_else_is_not_an_answer_with_nothing() {
        for (said, is_known) in [("<html>", false), ("{}", false), (r#"{"data":null}"#, true)] {
            let url = client::serve(move |_| web_server::Response::new("text/plain", said));
            let answered = answer("nodes", ureq::get(url).call());
            match is_known {
                true => assert_eq!(answered.unwrap(), Value::Null),
                false => assert_eq!(answered.unwrap_err().code, Code::Unreachable, "{said}"),
            }
        }
    }

    #[test]
    fn what_is_sent_cannot_add_fields() {
        let sent = form(&[("name", "a&b=c d"), ("other", "ñ:/")]);
        assert_eq!(sent, "name=a%26b%3Dc%20d&other=%C3%B1%3A%2F");
    }

    #[test]
    fn a_file_that_became_shorter_does_not_hang_the_upload() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut server, _) = listener.accept().unwrap();
            let _ = std::io::copy(&mut server, &mut std::io::sink());
        });
        let (say, said) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut body = Whole::new(&[1; 100][..], 1000);
            let sent = ureq::post(url)
                .header("Content-Length", "1000")
                .send(ureq::SendBody::from_reader(&mut body));
            let _ = say.send(sent.is_err());
        });
        assert_eq!(said.recv_timeout(Duration::from_secs(10)), Ok(true));
    }
}
