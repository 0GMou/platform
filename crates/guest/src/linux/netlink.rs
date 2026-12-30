//! The messages of the kernel.

use std::io::{self, ErrorKind};
use std::mem;
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::Duration;

use super::{checked, socket};

const HEADER: usize = 16;
/// It is a request that wants an answer.
const REQUEST: u16 = 5;
// The kinds that every message can have: how a request has ended, the end of a list, and that something
// has not arrived.
const ANSWER: u16 = 2;
const DONE: u16 = 3;
pub const LOST: u16 = 4;
const PATIENCE: Duration = Duration::from_secs(10);

pub struct Kernel(OwnedFd);

pub struct Message {
    pub kind: u16,
    pub content: Vec<u8>,
}

impl Kernel {
    pub fn open(protocol: i32) -> io::Result<Self> {
        socket(libc::AF_NETLINK, libc::SOCK_RAW, protocol).map(Kernel)
    }

    /// Hears what the kernel tells to everyone about something.
    pub fn join(&self, groups: u32) -> io::Result<()> {
        // SAFETY: the address is whole and lives until the call ends.
        unsafe {
            let mut address: libc::sockaddr_nl = mem::zeroed();
            address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            address.nl_groups = groups;
            let size = size_of_val(&address) as libc::socklen_t;
            checked(libc::bind(
                self.0.as_raw_fd(),
                (&raw const address).cast(),
                size,
            ))?;
        }
        Ok(())
    }

    /// Room for what has not been heard yet, more than what the system gives.
    pub fn widen(&self, size: i32) -> io::Result<()> {
        // SAFETY: the number lives until the call ends.
        unsafe {
            checked(libc::setsockopt(
                self.0.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVBUFFORCE,
                (&raw const size).cast(),
                size_of_val(&size) as libc::socklen_t,
            ))?;
        }
        Ok(())
    }

    /// Nothing if nothing is said in that time.
    pub fn receive(&self, wait: Option<Duration>) -> io::Result<Option<Message>> {
        let wait = wait.map_or(-1, |wait| wait.as_millis() as i32);
        let mut place = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let mut content = vec![0; 64 * 1024];
        // SAFETY: both places live until the calls end, and the size is the one of the place.
        let size = unsafe {
            match checked(libc::poll(&raw mut place, 1, wait)) {
                Ok(0) => return Ok(None),
                Err(error) if error.kind() == ErrorKind::Interrupted => return Ok(None),
                ready => ready?,
            };
            libc::recv(place.fd, content.as_mut_ptr().cast(), content.len(), 0)
        };
        if size < 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                // It has said more than there was room for.
                Some(libc::ENOBUFS) => Ok(Some(Message {
                    kind: LOST,
                    content: Vec::new(),
                })),
                Some(libc::EINTR) => Ok(None),
                _ => Err(error),
            };
        }
        content.truncate(size as usize);
        if content.len() < HEADER {
            return Err(ErrorKind::InvalidData.into());
        }
        let kind = u16::from_ne_bytes([content[4], content[5]]);
        content.drain(..HEADER);
        Ok(Some(Message { kind, content }))
    }

    /// Asks for something, and says whether it has been done.
    pub fn ask(&self, kind: u16, content: &[u8]) -> io::Result<()> {
        self.send(kind, content)?;
        while !self.answer()?.0 {}
        Ok(())
    }

    /// Asks for something that comes in one message, of the same kind as the request.
    pub fn look(&self, kind: u16) -> io::Result<Vec<u8>> {
        self.send(kind, &[])?;
        loop {
            // That the request has ended can be said before.
            let (_, message) = self.answer()?;
            if message.kind == kind {
                return Ok(message.content);
            }
        }
    }

    /// Asks for a list, whose parts are of the same kind as the request.
    pub fn list(&self, kind: u16) -> io::Result<Vec<Vec<u8>>> {
        self.send(kind, &[])?;
        let mut parts = Vec::new();
        loop {
            let (_, message) = self.answer()?;
            match message.kind {
                DONE => return Ok(parts),
                one if one == kind => parts.push(message.content),
                _ => {}
            }
        }
    }

    /// The next part of an answer, and whether it says that what was asked for is done.
    fn answer(&self) -> io::Result<(bool, Message)> {
        let message = self.receive(Some(PATIENCE))?.ok_or(ErrorKind::TimedOut)?;
        match (message.kind, number(&message.content, 0)) {
            (LOST, _) => Err(io::Error::from_raw_os_error(libc::ENOBUFS)),
            (ANSWER, code) if code != 0 => Err(io::Error::from_raw_os_error(-code)),
            (kind, _) => Ok((kind == ANSWER, message)),
        }
    }

    fn send(&self, kind: u16, content: &[u8]) -> io::Result<()> {
        let mut request = ((HEADER + content.len()) as u32).to_ne_bytes().to_vec();
        request.extend(kind.to_ne_bytes());
        request.extend(REQUEST.to_ne_bytes());
        // Which one it is, and of whom.
        request.extend([1_u32, 0].map(u32::to_ne_bytes).as_flattened());
        request.extend(content);
        // SAFETY: the request lives until the call ends.
        let sent = unsafe {
            libc::send(
                self.0.as_raw_fd(),
                request.as_ptr().cast(),
                request.len(),
                0,
            )
        };
        match sent {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

/// The number that is in a place of a message.
pub fn number(content: &[u8], place: usize) -> i32 {
    let bytes = content
        .get(place..place + 4)
        .and_then(|bytes| bytes.try_into().ok());
    bytes.map_or(0, i32::from_ne_bytes)
}
