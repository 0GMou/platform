//! A small web server for this computer only. Each request has its own thread and connection.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use crate::error::{Code, Error};

pub mod routes;

const HEAD_LIMIT: usize = 16 * 1024;
const BODY_LIMIT: usize = 512 * 1024 * 1024;
const CONNECTIONS_LIMIT: usize = 64;

pub struct Request {
    pub method: String,
    /// Parts of the path, decoded.
    pub path: Vec<String>,
    pub query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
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
        let body = serde_json::json!({ "error": error.code.name(), "detail": error.detail });
        Response {
            status: error.code.status(),
            ..Response::json(&body)
        }
    }

    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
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

    fn read(stream: &mut TcpStream) -> io::Result<Result<Self, Error>> {
        let invalid = |detail: &str| Ok(Err(Error::new(Code::InvalidRequest, detail)));
        let mut received = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let size = stream.read(&mut chunk)?;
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
                body: received[end..].to_vec(),
            };
            let length = match request.header("content-length").map(str::parse::<usize>) {
                None => 0,
                Some(Ok(length)) if length <= BODY_LIMIT => length,
                Some(_) => return invalid("content-length"),
            };
            let missing = length.saturating_sub(request.body.len());
            stream.take(missing as u64).read_to_end(&mut request.body)?;
            if request.body.len() != length {
                return invalid("body");
            }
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

/// Answers requests until the program ends.
pub fn serve(
    listener: TcpListener,
    respond: impl Fn(&Request) -> Response + Send + Sync + 'static,
) {
    let respond = Arc::new(respond);
    let connections = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        if connections.load(Ordering::Relaxed) >= CONNECTIONS_LIMIT {
            continue;
        }
        connections.fetch_add(1, Ordering::Relaxed);
        let (respond, connections) = (respond.clone(), connections.clone());
        thread::spawn(move || {
            // The page may have closed: there is nobody to tell.
            let _ = attend(stream, &*respond);
            connections.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn attend(mut stream: TcpStream, respond: &dyn Fn(&Request) -> Response) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    stream.set_nodelay(true)?;
    let response = match Request::read(&mut stream)? {
        Ok(request) => respond(&request),
        Err(error) => Response::error(&error),
    };
    let mut head = format!("HTTP/1.1 {} -\r\nConnection: close\r\n", response.status);
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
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
    fn addresses_are_decoded() {
        assert_eq!(decode("a%20b%C3%B1").as_deref(), Some("a bñ"));
        for wrong in ["%", "%2", "%zz", "%ff"] {
            assert_eq!(decode(wrong), None, "{wrong}");
        }
        assert_eq!(pairs("a=1&b").unwrap()[1], ("b".into(), String::new()));
    }
}
