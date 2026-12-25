//! Connections with a machine by the internal channel of Linux (vsock), which the standard library
//! does not have. Once open, one works as any other connection.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::Duration;
use std::{io, mem};

/// From `linux/vm_sockets.h`.
const CONNECT_TIMEOUT: libc::c_int = 6;

pub fn connect(machine: u32, port: u32, wait: Duration) -> io::Result<UnixStream> {
    // SAFETY: every pointer is to a local value of the size that is given with it, and the socket
    // passes to its new owner as soon as it exists.
    unsafe {
        let socket = libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        if socket < 0 {
            return Err(io::Error::last_os_error());
        }
        let socket = OwnedFd::from_raw_fd(socket);
        let wait = libc::timeval {
            tv_sec: wait.as_secs() as libc::time_t,
            tv_usec: libc::suseconds_t::from(wait.subsec_micros() as i32),
        };
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::AF_VSOCK,
            CONNECT_TIMEOUT,
            (&raw const wait).cast(),
            size_of_val(&wait) as libc::socklen_t,
        );
        let mut address: libc::sockaddr_vm = mem::zeroed();
        address.svm_family = libc::AF_VSOCK as libc::sa_family_t;
        address.svm_cid = machine;
        address.svm_port = port;
        match libc::connect(
            socket.as_raw_fd(),
            (&raw const address).cast(),
            size_of_val(&address) as libc::socklen_t,
        ) {
            0 => Ok(UnixStream::from(socket)),
            _ => Err(io::Error::last_os_error()),
        }
    }
}
