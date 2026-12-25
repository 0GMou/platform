//! Connections with a machine by the internal channel of Hyper-V, which the standard library does not
//! have. Once open, one works as any other connection.

use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::windows::io::{FromRawSocket, RawSocket};
use std::sync::Once;
use std::time::{Duration, Instant};

use windows_sys::Win32::Networking::WinSock::{
    AF_HYPERV, INVALID_SOCKET, SOCK_STREAM, SOCKADDR, WSA_FLAG_NO_HANDLE_INHERIT,
    WSA_FLAG_OVERLAPPED, WSADATA, WSASocketW, WSAStartup, connect as connect_socket, setsockopt,
};
use windows_sys::core::GUID;

const RAW_PROTOCOL: i32 = 1;
const CONNECT_TIMEOUT: i32 = 1;

/// Address of a program inside a machine, as `hvsocket.h` defines it.
#[repr(C)]
struct Address {
    family: u16,
    reserved: u16,
    machine: GUID,
    service: GUID,
}

/// The clock of a silence is not exact, and it can end a little earlier.
const MARGIN: Duration = Duration::from_millis(50);

/// Something open whose silences are seen as those of any other connection: in this channel, the system
/// says that they have broken it, although it goes on.
pub struct Line<S> {
    stream: S,
    wait: Duration,
}

impl Line<TcpStream> {
    /// Each reading gives up after `wait`.
    pub fn new(stream: TcpStream, wait: Duration) -> io::Result<Self> {
        stream.set_read_timeout(Some(wait))?;
        stream.set_write_timeout(Some(wait))?;
        Ok(Line { stream, wait })
    }
}

impl<S: Read> Read for Line<S> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        let start = Instant::now();
        self.stream.read(target).map_err(|error| {
            let has_waited = start.elapsed() + MARGIN >= self.wait;
            match error.kind() {
                ErrorKind::ConnectionAborted if has_waited => ErrorKind::TimedOut.into(),
                _ => error,
            }
        })
    }
}

impl<S: Write> Write for Line<S> {
    fn write(&mut self, content: &[u8]) -> io::Result<usize> {
        self.stream.write(content)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// Services of Linux machines: the port is the first part of a fixed identifier.
const LINUX: u128 = 0x00000000_facb_11e6_bd58_64006a7986d3;

pub fn connect(machine: &str, port: u32, wait: Duration) -> io::Result<TcpStream> {
    let id = u128::from_str_radix(&machine.replace('-', ""), 16);
    let id = id.map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "machine"))?;
    let address = Address {
        family: AF_HYPERV,
        reserved: 0,
        machine: GUID::from_u128(id),
        service: GUID::from_u128(LINUX | u128::from(port) << 96),
    };
    static START: Once = Once::new();
    // SAFETY: every pointer is to a local value of the size that is given with it, and the socket
    // passes to its new owner as soon as it exists.
    unsafe {
        START.call_once(|| {
            let mut data: WSADATA = std::mem::zeroed();
            WSAStartup(0x0202, &mut data);
        });
        let flags = WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT;
        let socket = WSASocketW(
            i32::from(AF_HYPERV),
            SOCK_STREAM,
            RAW_PROTOCOL,
            std::ptr::null(),
            0,
            flags,
        );
        if socket == INVALID_SOCKET {
            return Err(io::Error::last_os_error());
        }
        let stream = TcpStream::from_raw_socket(socket as RawSocket);
        let wait = wait.as_millis() as u32;
        let (value, size) = ((&raw const wait).cast(), size_of::<u32>() as i32);
        setsockopt(socket, RAW_PROTOCOL, CONNECT_TIMEOUT, value, size);
        let (address, size) = (
            (&raw const address).cast::<SOCKADDR>(),
            size_of::<Address>() as i32,
        );
        match connect_socket(socket, address, size) {
            0 => Ok(stream),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It breaks after a while.
    struct Broken(Duration);

    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(self.0);
            Err(ErrorKind::ConnectionAborted.into())
        }
    }

    #[test]
    fn a_silence_is_not_a_cut() {
        let wait = Duration::from_millis(300);
        for (after, kind) in [
            (wait, ErrorKind::TimedOut),
            (Duration::ZERO, ErrorKind::ConnectionAborted),
        ] {
            let stream = Broken(after);
            let error = Line { stream, wait }.read(&mut [0]).unwrap_err();
            assert_eq!(error.kind(), kind);
        }
    }
}
