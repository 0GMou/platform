//! A small web server for this computer only. Each connection has its own thread, and brings one request after
//! another. With one for each request, a browser that chooses its ports at random sometimes takes one that Windows
//! does not give it, and what it asked for is lost.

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
/// With more than these, each one ends with its answer, so that those that wait for another request leave room.
const KEPT_LIMIT: usize = 32;
/// Time without anything sent or received after which a connection ends.
const PATIENCE: Duration = Duration::from_secs(30);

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

impl Place {
    fn is_crowded(&self) -> bool {
        self.0.load(Ordering::Relaxed) > KEPT_LIMIT
    }
}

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
    serve_within(PATIENCE, listener, respond);
}

fn serve_within(
    patience: Duration,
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
            // The page may have closed: there is nobody to tell.
            let _ = attend(stream, patience, &place, &*respond);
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

/// Answers one request after another, for as long as each one ends where it says.
fn attend(
    stream: TcpStream,
    patience: Duration,
    place: &Place,
    respond: &dyn Fn(&Request) -> Response,
) -> io::Result<()> {
    stream.set_read_timeout(Some(patience))?;
    stream.set_write_timeout(Some(patience))?;
    stream.set_nodelay(true)?;
    let stream = Rc::new(stream);
    while answer(&stream, place, respond)? {}
    Ok(())
}

/// Answers the next one. It says whether there can be another one after it.
fn answer(
    stream: &Rc<TcpStream>,
    place: &Place,
    respond: &dyn Fn(&Request) -> Response,
) -> io::Result<bool> {
    let (response, mut keeps) = match Request::read(stream)? {
        Ok((request, keeps)) => {
            let response = respond(&request);
            let is_whole = request.content.finish()?;
            (response, keeps && is_whole)
        }
        Err(error) => (Response::refusal(&error), false),
    };
    // What is refused can come from another page, which would take all the places that there are for those that
    // wait. And no browser goes on before it is answered, so whatever has arrived is not another request.
    keeps = keeps
        && response.status < 400
        && matches!(response.body, Body::Whole(_))
        && !place.is_crowded()
        && is_silent(stream)?;
    let connection = if keeps { "keep-alive" } else { "close" };
    let status = response.status;
    let mut head = format!("HTTP/1.1 {status} -\r\nConnection: {connection}\r\n");
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    let mut stream = stream.as_ref();
    match response.body {
        Body::Whole(content) => {
            head.push_str(&format!("Content-Length: {}\r\n\r\n", content.len()));
            stream.write_all(head.as_bytes())?;
            stream.write_all(&content)?;
        }
        Body::Stream(write) => {
            head.push_str("\r\n");
            stream.write_all(head.as_bytes())?;
            write(&mut stream)?;
        }
    }
    Ok(keeps)
}

/// Whether nothing else has arrived, for now.
fn is_silent(stream: &TcpStream) -> io::Result<bool> {
    stream.set_nonblocking(true)?;
    let next = stream.peek(&mut [0]);
    stream.set_nonblocking(false)?;
    Ok(next.is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read};
    use std::net::Shutdown;
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Instant;

    use super::*;

    const HIDDEN: &str = "GET /hidden HTTP/1.1\r\n\r\n";
    /// More than what the system keeps for whoever does not read it.
    const LARGE: usize = 64 * 1024 * 1024;

    /// What arrives at a server that answers with the content it reads.
    struct Desk {
        place: std::net::SocketAddr,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Desk {
        fn open() -> Self {
            Self::open_with(PATIENCE, |_| {})
        }

        /// `begin` runs before each answer.
        fn open_with(patience: Duration, begin: impl Fn(&str) + Send + Sync + 'static) -> Self {
            let listener = bind(0).unwrap();
            let place = listener.local_addr().unwrap();
            let asked = Arc::new(Mutex::new(Vec::new()));
            let known = asked.clone();
            let respond = move |request: &Request| {
                let path = request.path.join("/");
                known.lock().unwrap().push(path.clone());
                begin(&path);
                match path.as_str() {
                    "unread" => Response::new("text/plain", "unread"),
                    "stream" => Response {
                        body: Body::Stream(Box::new(|output| output.write_all(b"streamed"))),
                        ..Response::new("text/plain", "")
                    },
                    "large" => Response {
                        body: Body::Stream(Box::new(|output| {
                            (0..LARGE / 1024).try_for_each(|_| output.write_all(&[b'a'; 1024]))
                        })),
                        ..Response::new("text/plain", "")
                    },
                    _ => match request.content.read(8) {
                        Ok(content) => Response::new("text/plain", content),
                        Err(error) => Response::refusal(&error),
                    },
                }
            };
            thread::spawn(move || serve_within(patience, listener, respond));
            Desk { place, asked }
        }

        fn enter(&self) -> Line {
            let stream = TcpStream::connect(self.place).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(20)))
                .unwrap();
            Line(BufReader::new(stream))
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }

        fn waits_for(&self, path: &str) {
            while !self.asked().iter().any(|asked| asked == path) {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    struct Line(BufReader<TcpStream>);

    impl Line {
        fn send(&mut self, written: &str) {
            self.0.get_mut().write_all(written.as_bytes()).unwrap();
        }

        /// The next answer: its status, its content and whether another one can come. It is nothing if the
        /// connection has ended.
        fn read(&mut self) -> Option<(u16, String, bool)> {
            let (mut status, mut size, mut keeps) = (0, None, false);
            loop {
                let mut line = String::new();
                // What the server has not read makes the system end it at once.
                if self.0.read_line(&mut line).unwrap_or(0) == 0 {
                    return None;
                }
                match line.trim_end().split_once(' ') {
                    None => break,
                    Some(("Content-Length:", given)) => size = Some(given.parse().unwrap()),
                    Some(("Connection:", given)) => keeps = given == "keep-alive",
                    Some(("HTTP/1.1", given)) => status = given[..3].parse().unwrap(),
                    Some(_) => {}
                }
            }
            let mut content = String::new();
            let read = match size {
                Some(size) => self.0.by_ref().take(size).read_to_string(&mut content),
                None => self.0.read_to_string(&mut content),
            };
            read.is_ok().then_some((status, content, keeps))
        }
    }

    #[test]
    fn a_connection_brings_one_request_after_another() {
        let desk = Desk::open();
        let mut line = desk.enter();
        let whole = |content: &str| Some((200, content.to_string(), true));
        for (written, expected) in [
            ("GET /1 HTTP/1.1\r\n\r\n", ""),
            (
                "POST /2 HTTP/1.1\r\nContent-Length: 5\r\n\r\nwhole",
                "whole",
            ),
            // What nobody reads is not the beginning of the next one.
            (
                "POST /unread HTTP/1.1\r\nContent-Length: 5\r\n\r\nGET /",
                "unread",
            ),
            (
                "PUT /3 HTTP/1.1\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n",
                "",
            ),
        ] {
            line.send(written);
            assert_eq!(line.read(), whole(expected), "{written}");
        }
        // It can arrive in pieces.
        for piece in ["POST /4 HTTP/1.1\r\nContent-", "Length: 4\r\n\r\nlo", "ng"] {
            line.send(piece);
            thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(line.read(), whole("long"));
        assert_eq!(desk.asked(), ["1", "2", "unread", "3", "4"]);
    }

    #[test]
    fn what_does_not_end_where_it_says_ends_the_connection() {
        for (head, status, keeps) in [
            // It says less than what comes, or nothing.
            ("POST /a HTTP/1.1\r\nContent-Length: 0\r\n", 200, true),
            ("POST /a HTTP/1.1\r\n", 200, true),
            ("GET /a HTTP/1.1\r\nHost: own\r\n", 200, true),
            // It is not a size, or it is more than one.
            ("POST /a HTTP/1.1\r\nContent-Length: +0\r\n", 400, false),
            ("POST /a HTTP/1.1\r\nContent-Length: -1\r\n", 400, false),
            ("POST /a HTTP/1.1\r\nContent-Length: 0x0\r\n", 400, false),
            ("POST /a HTTP/1.1\r\nContent-Length: 0, 0\r\n", 400, false),
            ("POST /a HTTP/1.1\r\nContent-Length:\r\n", 400, false),
            (
                "POST /a HTTP/1.1\r\nContent-Length: 18446744073709551616\r\n",
                400,
                false,
            ),
            (
                "POST /a HTTP/1.1\r\nContent-Length: 0\r\nContent-Length: 0\r\n",
                400,
                false,
            ),
            (
                "POST /a HTTP/1.1\r\nContent-Length: 0\r\ncontent-length: 26\r\n",
                400,
                false,
            ),
            (
                "POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\n",
                400,
                false,
            ),
            (
                "POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\nContent-Length: 0\r\n",
                400,
                false,
            ),
            (
                "POST /a HTTP/1.1\r\nTransfer-Encoding: identity\r\n",
                400,
                false,
            ),
            // Each one who reads it could take another one of them.
            (
                "GET /a HTTP/1.1\r\nHost: own\r\nHost: other\r\n",
                400,
                false,
            ),
            (
                "GET /a HTTP/1.1\r\nOrigin: own\r\nOrigin: other\r\n",
                400,
                false,
            ),
            ("GET /a HTTP/1.1\r\nContent-Length : 0\r\n", 400, false),
            ("GET /a\r\n", 400, false),
            // They ask for it, or do not know that it can go on.
            (
                "GET /a HTTP/1.1\r\nConnection: other, Close\r\n",
                200,
                false,
            ),
            (
                "GET /a HTTP/1.1\r\nConnection: keep-alive\r\nConnection: close\r\n",
                200,
                false,
            ),
            ("GET /a HTTP/1.0\r\nConnection: keep-alive\r\n", 200, false),
            ("HEAD /a HTTP/1.1\r\n", 200, false),
            ("OTHER /a HTTP/1.1\r\n", 200, false),
            ("GET /stream HTTP/1.1\r\n", 200, false),
        ] {
            let desk = Desk::open();
            let mut line = desk.enter();
            line.send(&format!("{head}\r\n{HIDDEN}"));
            // The system can end it before the answer arrives, because of what is left unread.
            if let Some((known, _, keeps)) = line.read() {
                assert_eq!((known, keeps), (status, false), "{head}");
            }
            assert_eq!(line.read(), None, "{head}");
            assert!(!desk.asked().contains(&"hidden".into()), "{head}");
            // Alone, only those that are well written let another one come.
            let mut line = desk.enter();
            line.send(&format!("{head}\r\n"));
            let alone = line.read().map(|(known, _, keeps)| (known, keeps));
            assert_eq!(alone, Some((status, keeps)), "{head}");
            assert!(keeps || line.read().is_none(), "{head}");
        }
    }

    #[test]
    fn what_comes_before_the_answer_is_not_another_request() {
        let (sender, receiver): (Sender<()>, Receiver<()>) = channel();
        let receiver = Mutex::new(receiver);
        let desk = Desk::open_with(PATIENCE, move |_| receiver.lock().unwrap().recv().unwrap());
        for head in [
            "GET /a HTTP/1.1\r\n\r\n",
            "POST /a HTTP/1.1\r\nContent-Length: 2\r\n\r\nab",
        ] {
            let mut line = desk.enter();
            line.send(head);
            thread::sleep(Duration::from_millis(50));
            line.send(HIDDEN);
            thread::sleep(Duration::from_millis(50));
            sender.send(()).unwrap();
            if let Some((_, _, keeps)) = line.read() {
                assert!(!keeps);
            }
            assert_eq!(line.read(), None);
        }
        assert_eq!(desk.asked(), ["a", "a"]);
    }

    #[test]
    fn an_error_halfway_ends_the_connection() {
        let desk = Desk::open();
        // It is too much for that place.
        let mut line = desk.enter();
        line.send("POST /a HTTP/1.1\r\nContent-Length: 9\r\n\r\ntoo large");
        assert_eq!(line.read(), Some((400, "9".into(), false)));
        assert_eq!(line.read(), None);
        // It ends before all of it has come.
        let mut line = desk.enter();
        line.send("POST /b HTTP/1.1\r\nContent-Length: 6\r\n\r\nhal");
        desk.waits_for("b");
        line.0.get_ref().shutdown(Shutdown::Write).unwrap();
        assert_eq!(line.read(), Some((400, "body".into(), false)));
        assert_eq!(line.read(), None);
        // The one who answers fails.
        let failing = Desk::open_with(PATIENCE, |path| assert_ne!(path, "fails"));
        let mut line = failing.enter();
        line.send("GET /fails HTTP/1.1\r\n\r\n");
        assert_eq!(line.read(), None);
        // None of them takes the place of others.
        let mut line = failing.enter();
        line.send("GET /a HTTP/1.1\r\n\r\n");
        assert!(line.read().is_some());
    }

    #[test]
    fn what_comes_late_is_not_another_request() {
        let patience = Duration::from_secs(1);
        let desk = Desk::open_with(patience, |_| {});
        for path in ["a", "unread"] {
            let mut line = desk.enter();
            line.send(&format!(
                "POST /{path} HTTP/1.1\r\nContent-Length: 6\r\n\r\nhal"
            ));
            assert_eq!(line.read(), None, "{path}");
        }
        // The rest comes when it had already been refused.
        let mut line = desk.enter();
        line.send("POST /b HTTP/1.1\r\nContent-Length: 6\r\n\r\nhal");
        desk.waits_for("b");
        thread::sleep(patience * 3 / 2);
        let _ = line.0.get_mut().write_all(b"f12");
        let answer = line.read();
        assert!(answer.is_none_or(|(status, _, keeps)| status == 200 || !keeps));
        // The answer does not wait for so much that nobody reads.
        let desk = Desk::open();
        let mut line = desk.enter();
        let read = 1024 * 1024;
        let size = read + HIDDEN.len();
        line.send(&format!(
            "POST /unread HTTP/1.1\r\nContent-Length: {size}\r\n\r\n"
        ));
        line.send(&"a".repeat(read));
        assert_eq!(line.read(), Some((200, "unread".into(), false)));
        let _ = line.0.get_mut().write_all(HIDDEN.as_bytes());
        assert_eq!(line.read(), None);
        assert_eq!(desk.asked(), ["unread"]);
    }

    #[test]
    fn a_connection_that_does_nothing_ends() {
        let patience = Duration::from_secs(1);
        let desk = Desk::open_with(patience, |_| {});
        let begin = |written| {
            let mut line = desk.enter();
            line.send(written);
            line
        };
        let mut deaf = begin("GET /large HTTP/1.1\r\n\r\n");
        let mut kept = begin("GET /a HTTP/1.1\r\n\r\n");
        assert_eq!(kept.read(), Some((200, String::new(), true)));
        let start = Instant::now();
        for mut line in [begin(""), begin("GET /b HTTP/1.1\r\nHost"), kept] {
            assert_eq!(line.read(), None);
        }
        assert!(start.elapsed() > patience / 2);
        assert!(start.elapsed() < PATIENCE / 2);
        // Nor does whoever does not read what they have asked for make it wait.
        desk.waits_for("large");
        thread::sleep(patience * 2);
        let mut content = Vec::new();
        let _ = deaf.0.read_to_end(&mut content);
        assert!(content.len() < LARGE, "{}", content.len());
    }

    #[test]
    fn those_that_only_wait_leave_room_for_the_others() {
        let desk = Desk::open();
        let enter = || {
            let mut line = desk.enter();
            // It can have ended already.
            let _ = line.0.get_mut().write_all(b"GET /a HTTP/1.1\r\n\r\n");
            let answer = line.read();
            (line, answer)
        };
        let answered = |keeps| Some((200, String::new(), keeps));
        let mut kept = Vec::new();
        for number in 0..CONNECTIONS_LIMIT {
            let (mut line, answer) = enter();
            let keeps = number < KEPT_LIMIT;
            assert_eq!(answer, answered(keeps), "{number}");
            match keeps {
                true => kept.push(line),
                false => assert_eq!(line.read(), None),
            }
        }
        // With all of the places taken nobody else enters, until one of them goes away.
        let becomes = |expected| {
            let start = Instant::now();
            while enter().1 != expected {
                assert!(start.elapsed() < PATIENCE / 2, "{expected:?}");
                thread::sleep(Duration::from_millis(20));
            }
        };
        let mut busy: Vec<_> = (KEPT_LIMIT..CONNECTIONS_LIMIT)
            .map(|_| desk.enter())
            .collect();
        becomes(None);
        busy.pop();
        becomes(answered(false));
    }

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
                "POST {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {size}\r\n\r\n{content}"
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
        let head =
            format!("GET / HTTP/1.1\r\nConnection: close\r\nCookie: {others}own=mine\r\n\r\n");
        stream.write_all(head.as_bytes()).unwrap();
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
        stream
            .write_all(b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut answer = String::new();
        let read = stream.read_to_string(&mut answer);
        let mut program = started.recv().unwrap();
        program.kill().unwrap();
        program.wait().unwrap();
        read.unwrap();
        assert!(answer.ends_with("done"));
    }
}
