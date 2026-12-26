//! A small web server for this computer only. Each request has its own thread and connection.

use std::cell::RefCell;
use std::io::{self, Cursor, Read, Write};
#[cfg(target_os = "linux")]
use std::net::SocketAddr;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use crate::error::{Code, Error};

pub mod routes;

const HEAD_LIMIT: usize = 16 * 1024;
/// What is left unread up to here is read before closing, or the page could lose the answer.
const LEFT_LIMIT: u64 = 1024 * 1024;
const CONNECTIONS_LIMIT: usize = 64;

pub struct Request {
    pub method: String,
    /// Parts of the path, decoded.
    pub path: Vec<String>,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub content: Content,
}

/// What comes after the head. It is only read when someone who can ask for it is going to use it, so
/// another page cannot fill the memory.
pub struct Content {
    size: u64,
    left: RefCell<Box<dyn Read>>,
}

impl Content {
    fn new(size: u64, source: impl Read + 'static) -> Self {
        Content {
            size,
            left: RefCell::new(Box::new(source.take(size))),
        }
    }

    /// All of it, up to a size.
    pub fn read(&self, limit: u64) -> Result<Vec<u8>, Error> {
        if self.size > limit {
            return Err(Error::new(Code::TooLarge, self.size));
        }
        let mut content = Vec::new();
        self.left.borrow_mut().read_to_end(&mut content)?;
        match content.len() as u64 == self.size {
            true => Ok(content),
            false => Err(Error::new(Code::InvalidRequest, "body")),
        }
    }

    fn discard(&self) -> io::Result<()> {
        let mut left = self.left.borrow_mut();
        io::copy(&mut (&mut *left).take(LEFT_LIMIT), &mut io::sink()).map(drop)
    }
}

impl From<Vec<u8>> for Content {
    fn from(content: Vec<u8>) -> Self {
        Content::new(content.len() as u64, Cursor::new(content))
    }
}

/// A connection that is still being read while it is answered. It is not duplicated: in Windows the
/// programs started meanwhile would have the copy, and the page would wait for the end of the answer
/// until they ended.
struct Shared(Rc<TcpStream>);

impl Read for Shared {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.as_ref().read(buffer)
    }
}

type Writer = dyn FnOnce(&mut dyn Write) -> io::Result<()> + Send;

pub enum Body {
    Whole(Vec<u8>),
    /// Writes until the page closes.
    Stream(Box<Writer>),
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
}

impl Response {
    pub fn new(kind: &str, content: impl Into<Vec<u8>>) -> Self {
        Response {
            status: 200,
            headers: vec![("Content-Type", kind.to_string())],
            body: Body::Whole(content.into()),
        }
    }

    pub fn json(value: &Value) -> Self {
        Response::new("application/json", value.to_string())
    }

    pub fn error(error: &Error) -> Self {
        let body = error.view();
        Response {
            status: error.code.status(),
            ..Response::json(&body)
        }
    }

    /// Only the bytes that are asked for, which is how a browser moves inside a video. Anything that is
    /// not a single part is answered whole, as the protocol allows.
    pub fn part(mut self, asked: Option<&str>) -> Self {
        self = self.with("Accept-Ranges", "bytes");
        let Body::Whole(content) = &mut self.body else {
            return self;
        };
        let size = content.len();
        let Some((first, last)) = asked.and_then(|asked| limits(asked, size)) else {
            return self;
        };
        *content = content[first..=last].to_vec();
        self.status = 206;
        self.with("Content-Range", format!("bytes {first}-{last}/{size}"))
    }

    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

/// First and last byte of `bytes=<first>-<last>`, where one of them can be missing.
fn limits(asked: &str, size: usize) -> Option<(usize, usize)> {
    let (first, last) = asked.strip_prefix("bytes=")?.split_once('-')?;
    let end = size.checked_sub(1)?;
    let (first, last) = match (first, last) {
        ("", last) => (size.saturating_sub(last.parse().ok()?), end),
        (first, "") => (first.parse().ok()?, end),
        (first, last) => (first.parse().ok()?, last.parse::<usize>().ok()?.min(end)),
    };
    (first <= last).then_some((first, last))
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut headers = self.headers.iter();
        let found = headers.find(|(known, _)| known.eq_ignore_ascii_case(name))?;
        Some(&found.1)
    }

    pub fn query(&self, name: &str) -> Option<&str> {
        let found = self.query.iter().find(|(known, _)| known == name)?;
        Some(&found.1)
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        let cookies = self.header("cookie")?.split(';');
        cookies
            .filter_map(|cookie| cookie.trim().split_once('='))
            .find(|(known, _)| *known == name)
            .map(|(_, value)| value)
    }

    fn read(stream: &Rc<TcpStream>) -> io::Result<Result<Self, Error>> {
        let invalid = |detail: &str| Ok(Err(Error::new(Code::InvalidRequest, detail)));
        let mut received = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let size = stream.as_ref().read(&mut chunk)?;
            if size == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            received.extend_from_slice(&chunk[..size]);
            let mut headers = [httparse::EMPTY_HEADER; 64];
            let mut parsed = httparse::Request::new(&mut headers);
            let end = match parsed.parse(&received) {
                Ok(httparse::Status::Complete(end)) => end,
                Ok(httparse::Status::Partial) if received.len() < HEAD_LIMIT => continue,
                _ => return invalid("head"),
            };
            let target = parsed.path.unwrap_or("/");
            let (path, query) = target.split_once('?').unwrap_or((target, ""));
            let path = path.split('/').filter(|part| !part.is_empty()).map(decode);
            let (Some(path), Some(query)) = (path.collect(), pairs(query)) else {
                return invalid("path");
            };
            let headers = parsed.headers.iter().map(|header| {
                let value = String::from_utf8_lossy(header.value).into_owned();
                (header.name.to_string(), value)
            });
            let mut request = Request {
                method: parsed.method.unwrap_or_default().to_string(),
                path,
                query,
                headers: headers.collect(),
                content: Vec::new().into(),
            };
            let size = match request.header("content-length").map(str::parse) {
                None => 0,
                Some(Ok(size)) => size,
                Some(Err(_)) => return invalid("content-length"),
            };
            let begun = Cursor::new(received[end..].to_vec());
            request.content = Content::new(size, begun.chain(Shared(stream.clone())));
            return Ok(Ok(request));
        }
    }
}

fn pairs(query: &str) -> Option<Vec<(String, String)>> {
    let pairs = query.split('&').filter(|pair| !pair.is_empty());
    pairs
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            Some((decode(name)?, decode(value)?))
        })
        .collect()
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        if *first == b'%' {
            let code = std::str::from_utf8(tail.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(code, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

/// Listens on a free port of this computer.
pub fn bind(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
}

/// One of the connections that there can be at once. It is given back however it ends.
struct Place(Arc<AtomicUsize>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Answers requests until the program ends.
pub fn serve(
    listener: TcpListener,
    respond: impl Fn(&Request) -> Response + Send + Sync + 'static,
) {
    let respond = Arc::new(respond);
    let connections = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            // There are too many files open, and asking again at once would only take the processor.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        if !is_from_the_learner(&stream) {
            continue;
        }
        if connections.load(Ordering::Relaxed) >= CONNECTIONS_LIMIT {
            continue;
        }
        connections.fetch_add(1, Ordering::Relaxed);
        let (respond, place) = (respond.clone(), Place(connections.clone()));
        thread::spawn(move || {
            let _place = place;
            // The page may have closed: there is nobody to tell.
            let _ = attend(stream, &*respond);
        });
    }
}

/// Whether whoever connects is the same user. In Linux the others can see with which address the browser
/// was opened, and that address gives access to the application.
#[cfg(target_os = "linux")]
fn is_from_the_learner(stream: &TcpStream) -> bool {
    let (Ok(peer), Ok(own)) = (stream.peer_addr(), stream.local_addr()) else {
        return false;
    };
    // SAFETY: it only returns a number.
    let user = unsafe { libc::geteuid() };
    match std::fs::read_to_string("/proc/net/tcp") {
        // The administrator can do anything anyway.
        Ok(sockets) => owner(&sockets, peer, own).is_some_and(|owner| owner == user || owner == 0),
        Err(_) => true,
    }
}

/// In the other systems nobody else can see it.
#[cfg(not(target_os = "linux"))]
fn is_from_the_learner(_: &TcpStream) -> bool {
    true
}

/// The user that has one of the ends of a conversation, in the list of the kernel. Once it is closed it
/// belongs to nobody, and it is written as if it were of the administrator.
#[cfg(target_os = "linux")]
fn owner(sockets: &str, from: SocketAddr, to: SocketAddr) -> Option<u32> {
    const ESTABLISHED: &str = "01";
    let written = |place: SocketAddr| match place {
        SocketAddr::V4(place) => {
            let address = u32::from_ne_bytes(place.ip().octets());
            Some(format!("{address:08X}:{:04X}", place.port()))
        }
        SocketAddr::V6(_) => None,
    };
    let (from, to) = (written(from)?, written(to)?);
    sockets.lines().find_map(|line| {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let is_it = *parts.get(1)? == from && parts[2] == to && parts[3] == ESTABLISHED;
        is_it.then(|| parts.get(7)?.parse().ok())?
    })
}

fn attend(stream: TcpStream, respond: &dyn Fn(&Request) -> Response) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    stream.set_nodelay(true)?;
    let stream = Rc::new(stream);
    let response = match Request::read(&stream)? {
        Ok(request) => {
            let response = respond(&request);
            request.content.discard()?;
            response
        }
        Err(error) => Response::error(&error),
    };
    let mut head = format!("HTTP/1.1 {} -\r\nConnection: close\r\n", response.status);
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    let mut stream = stream.as_ref();
    match response.body {
        Body::Whole(content) => {
            head.push_str(&format!("Content-Length: {}\r\n\r\n", content.len()));
            stream.write_all(head.as_bytes())?;
            stream.write_all(&content)
        }
        Body::Stream(write) => {
            head.push_str("\r\n");
            stream.write_all(head.as_bytes())?;
            write(&mut stream)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_file_is_answered() {
        let ask = |asked| {
            let response = Response::new("video/webm", "0123456789").part(asked);
            let range = response
                .headers
                .iter()
                .find(|(name, _)| *name == "Content-Range");
            let range = range.map(|(_, value)| value.clone()).unwrap_or_default();
            let Body::Whole(content) = response.body else {
                panic!("it is whole");
            };
            (response.status, range, String::from_utf8(content).unwrap())
        };
        for (asked, range, content) in [
            ("bytes=0-", "bytes 0-9/10", "0123456789"),
            ("bytes=2-4", "bytes 2-4/10", "234"),
            ("bytes=8-99", "bytes 8-9/10", "89"),
            ("bytes=-3", "bytes 7-9/10", "789"),
        ] {
            let expected = (206, range.to_string(), content.to_string());
            assert_eq!(ask(Some(asked)), expected, "{asked}");
        }
        for asked in [
            None,
            Some("bytes=10-"),
            Some("bytes=4-2"),
            Some("bytes=0-1,3-4"),
            Some("lines=1-2"),
        ] {
            assert_eq!(
                ask(asked),
                (200, String::new(), "0123456789".into()),
                "{asked:?}"
            );
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn whoever_connects_is_known() {
        let listener = bind(0).unwrap();
        let place = listener.local_addr().unwrap();
        let client = TcpStream::connect(place).unwrap();
        let (server, peer) = listener.accept().unwrap();
        assert!(is_from_the_learner(&server));
        drop(client);
        assert!(!is_from_the_learner(&server));

        let list = |state: &str, user: u32| {
            let (from, to) = (peer.port(), place.port());
            format!(
                "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid\n   \
                 0: 0100007F:{to:04X} 0100007F:{from:04X} 01 0:0 00:0 0 7 0 1\n   \
                 1: 0100007F:{from:04X} 0100007F:{to:04X} {state} 0:0 00:0 0 {user} 0 2\n"
            )
        };
        assert_eq!(owner(&list("01", 1000), peer, place), Some(1000));
        assert_eq!(owner(&list("05", 0), peer, place), None);
        assert_eq!(owner("", peer, place), None);
    }

    #[test]
    fn what_is_sent_is_only_read_when_it_is_used() {
        let listener = bind(0).unwrap();
        let place = listener.local_addr().unwrap();
        thread::spawn(|| {
            serve(listener, |request| match request.path.is_empty() {
                true => Response::new("text/plain", "unread"),
                false => match request.content.read(8) {
                    Ok(content) => Response::new("text/plain", content),
                    Err(error) => Response::error(&error),
                },
            })
        });
        let ask = |path: &str, size: u64, content: &str| {
            let mut stream = TcpStream::connect(place).unwrap();
            write!(
                stream,
                "POST {path} HTTP/1.1\r\nContent-Length: {size}\r\n\r\n{content}"
            )
            .unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        };
        assert!(ask("/a", 5, "whole").ends_with("whole"));
        assert!(ask("/a", 9, "too large").contains("too-large"));
        assert!(ask("/", 5, "whole").ends_with("unread"));
        let cut = Content::new(5, Cursor::new("cut"));
        assert_eq!(cut.read(8).unwrap_err().code, Code::InvalidRequest);
    }

    #[test]
    fn an_answer_ends_even_if_a_program_was_started_meanwhile() {
        let listener = bind(0).unwrap();
        let place = listener.local_addr().unwrap();
        let (sender, started) = std::sync::mpsc::channel();
        thread::spawn(move || {
            serve(listener, move |_| {
                // It waits for something to sort.
                let mut program = std::process::Command::new("sort");
                program.stdin(std::process::Stdio::piped());
                sender.send(program.spawn().unwrap()).unwrap();
                Response::new("text/plain", "done")
            })
        });
        let mut stream = TcpStream::connect(place).unwrap();
        let limit = Some(Duration::from_secs(10));
        stream.set_read_timeout(limit).unwrap();
        stream.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        let read = stream.read_to_string(&mut answer);
        let mut program = started.recv().unwrap();
        program.kill().unwrap();
        program.wait().unwrap();
        read.unwrap();
        assert!(answer.ends_with("done"));
    }

    #[test]
    fn addresses_are_decoded() {
        assert_eq!(decode("a%20b%C3%B1").as_deref(), Some("a bñ"));
        for wrong in ["%", "%2", "%zz", "%ff"] {
            assert_eq!(decode(wrong), None, "{wrong}");
        }
        assert_eq!(pairs("a=1&b").unwrap()[1], ("b".into(), String::new()));
    }
}
