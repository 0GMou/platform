//! A small web server for this computer only. Each request has its own thread and connection.

mod request;
mod response;

use std::fmt;
use std::io::{self, Write};
#[cfg(target_os = "linux")]
use std::net::SocketAddr;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

pub use request::{Content, Request};
pub use response::{Body, Response};

const CONNECTIONS_LIMIT: usize = 64;

/// Why what is sent cannot be read.
#[derive(Debug)]
pub enum Error {
    /// It is larger than what is admitted there.
    TooLarge(u64),
    /// This part of it is not as the protocol says.
    Invalid(&'static str),
    Files(io::Error),
}

type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::TooLarge(size) => size.fmt(f),
            Error::Invalid(part) => f.write_str(part),
            Error::Files(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Files(error)
    }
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
        if !is_own(&stream) {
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
fn is_own(stream: &TcpStream) -> bool {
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
fn is_own(_: &TcpStream) -> bool {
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
    // They are written one after the other, and there can be thousands of lines.
    let conversation = format!(" {} {} {ESTABLISHED} ", written(from)?, written(to)?);
    let (_, rest) = sockets.split_once(&conversation)?;
    // Before the user there are its queues, its timers and its attempts.
    rest.split_whitespace().nth(3)?.parse().ok()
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
        Err(error) => Response::refusal(&error),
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
    use std::io::Read;

    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn whoever_connects_is_known() {
        let listener = bind(0).unwrap();
        let place = listener.local_addr().unwrap();
        let client = TcpStream::connect(place).unwrap();
        let (server, peer) = listener.accept().unwrap();
        assert!(is_own(&server));
        // A program that is being started by another test has for an instant all that is open here.
        client.shutdown(std::net::Shutdown::Both).unwrap();
        assert!(!is_own(&server));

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
                    Err(error) => Response::refusal(&error),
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
        assert!(ask("/a", 9, "too large").contains("HTTP/1.1 400"));
        assert!(ask("/", 5, "whole").ends_with("unread"));
    }

    #[test]
    fn the_cookies_of_other_programs_leave_room() {
        let listener = bind(0).unwrap();
        let place = listener.local_addr().unwrap();
        thread::spawn(|| {
            serve(listener, |request| {
                let own = request.cookie("own").unwrap_or_default();
                Response::new("text/plain", own.to_string())
            })
        });
        let mut stream = TcpStream::connect(place).unwrap();
        let others = "other=0123456789; ".repeat(3_000);
        write!(stream, "GET / HTTP/1.1\r\nCookie: {others}own=mine\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.ends_with("\r\n\r\nmine"), "{answer}");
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
}
