//! The messages of the kernel.

use std::io::{self, ErrorKind};
use std::mem;
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::Duration;

use super::{checked, socket};

const HEADER: usize = 16;
/// It is a request that wants an answer.
const REQUEST: u16 = 5;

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
            if checked(libc::poll(&raw mut place, 1, wait))? == 0 {
                return Ok(None);
            }
            libc::recv(place.fd, content.as_mut_ptr().cast(), content.len(), 0)
        };
        if size < 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                // It has said more than there was room for.
                Some(libc::ENOBUFS | libc::EINTR) => Ok(None),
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
        if sent < 0 {
            return Err(io::Error::last_os_error());
        }
        let answer = self.receive(Some(Duration::from_secs(10)))?;
        let answer = answer.ok_or(ErrorKind::TimedOut)?;
        match number(&answer.content, 0) {
            0 => Ok(()),
            code => Err(io::Error::from_raw_os_error(-code)),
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
