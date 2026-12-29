//! What the page asks.

use std::cell::RefCell;
use std::io::{self, Cursor, Read};
use std::net::TcpStream;
use std::rc::Rc;

use codes::decode;

use crate::{Error, Result};

/// With room for the cookies that other programs of this computer leave in the same address.
const HEAD_LIMIT: usize = 64 * 1024;
/// What is left unread up to here is read before closing, or the page could lose the answer.
const LEFT_LIMIT: u64 = 1024 * 1024;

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
    pub fn read(&self, limit: u64) -> Result<Vec<u8>> {
        if self.size > limit {
            return Err(Error::TooLarge(self.size));
        }
        let mut content = Vec::new();
        self.left.borrow_mut().read_to_end(&mut content)?;
        match content.len() as u64 == self.size {
            true => Ok(content),
            false => Err(Error::Invalid("body")),
        }
    }

    pub(crate) fn discard(&self) -> io::Result<()> {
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

    pub(crate) fn read(stream: &Rc<TcpStream>) -> io::Result<Result<Self>> {
        let invalid = |part| Ok(Err(Error::Invalid(part)));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_does_not_come_whole_is_not_read() {
        let cut = Content::new(5, Cursor::new("cut"));
        assert!(matches!(cut.read(8), Err(Error::Invalid("body"))));
        assert!(matches!(cut.read(4), Err(Error::TooLarge(5))));
    }

    #[test]
    fn the_question_of_an_address_is_read() {
        assert_eq!(pairs("a=1&b").unwrap()[1], ("b".into(), String::new()));
        assert_eq!(pairs("a=%zz"), None);
    }
}
