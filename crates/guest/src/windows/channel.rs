//! The ways by which the application talks with the machine: the channel of Hyper-V, or a serial port.

use std::fs::{File, OpenOptions};
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawSocket, OwnedSocket};
use std::ptr::null_mut;
use std::thread;

use windows_sys::Win32::Devices::Communication::{
    COMMTIMEOUTS, DCB, GetCommState, NOPARITY, ONESTOPBIT, SetCommState, SetCommTimeouts, SetupComm,
};
use windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows_sys::Win32::Networking::WinSock::{
    INVALID_SOCKET, SOCK_STREAM, SOCKET, WSACleanup, WSADATA, WSAGetLastError, WSAStartup, accept,
    bind, listen, socket,
};
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegCloseKey, RegEnumValueW, RegOpenKeyExW,
};
use windows_sys::core::GUID;

use super::native::{checked, right, wide};

/// The family of the channel, and its only protocol.
const FAMILY: u16 = 34;
const PROTOCOL: i32 = 1;
/// Only the computer that runs the machine can connect with who listens like this.
const PARENT: GUID = GUID::from_u128(0xa42e7cda_d03f_480c_9cc2_a4de20abb878);

/// An address in the channel. A port is the first part of a fixed identifier.
#[repr(C)]
struct Place {
    family: u16,
    reserved: u16,
    machine: GUID,
    service: GUID,
}

fn failure() -> io::Error {
    // SAFETY: it only gives a number.
    io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
}

fn worked(code: i32) -> io::Result<()> {
    match code {
        0 => Ok(()),
        _ => Err(failure()),
    }
}

fn owned(made: SOCKET) -> io::Result<OwnedSocket> {
    match made {
        INVALID_SOCKET => Err(failure()),
        // SAFETY: it has just been made, so it belongs to nobody else.
        made => Ok(unsafe { OwnedSocket::from_raw_socket(made as _) }),
    }
}

/// Where a port of the machine is waited in the channel.
pub struct Listener(OwnedSocket);

impl Listener {
    pub fn new(port: u32) -> io::Result<Self> {
        let place = Place {
            family: FAMILY,
            reserved: 0,
            machine: PARENT,
            service: GUID {
                data1: port,
                ..GUID::from_u128(0x00000000_facb_11e6_bd58_64006a7986d3)
            },
        };
        // SAFETY: the places live until the calls end.
        unsafe {
            let mut about: WSADATA = std::mem::zeroed();
            match WSAStartup(0x0202, &raw mut about) {
                0 => {}
                code => return Err(io::Error::from_raw_os_error(code)),
            }
            let listener =
                owned(socket(FAMILY.into(), SOCK_STREAM, PROTOCOL)).inspect_err(|_| {
                    WSACleanup();
                })?;
            let own = listener.as_raw_socket() as SOCKET;
            worked(bind(
                own,
                (&raw const place).cast(),
                size_of_val(&place) as i32,
            ))?;
            worked(listen(own, 16))?;
            Ok(Listener(listener))
        }
    }

    pub fn accept(&self) -> io::Result<TcpStream> {
        // SAFETY: the listener is open.
        let accepted = unsafe { accept(self.0.as_raw_socket() as SOCKET, null_mut(), null_mut()) };
        // Reading, writing and closing are the same in both kinds.
        owned(accepted).map(TcpStream::from)
    }
}

/// The two ends of a connection inside this program. Nobody else can take the other one.
pub fn join(attend: impl FnOnce(TcpStream) + Send + 'static) -> io::Result<TcpStream> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let near = TcpStream::connect(listener.local_addr()?)?;
    let far = loop {
        let (far, who) = listener.accept()?;
        if who == near.local_addr()? {
            break far;
        }
    };
    thread::spawn(move || attend(far));
    Ok(near)
}

/// The names of the serial ports that there are.
fn serial_ports() -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    // SAFETY: the places live until the calls end, with the sizes that are said.
    unsafe {
        let mut key = null_mut();
        let path = wide(r"HARDWARE\DEVICEMAP\SERIALCOMM");
        right(RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            0,
            KEY_READ,
            &raw mut key,
        ))?;
        for place in 0.. {
            let (mut name, mut value) = ([0_u16; 256], [0_u16; 256]);
            let (mut name_size, mut size) = (name.len() as u32, size_of_val(&value) as u32);
            let mut kind = 0;
            let code = RegEnumValueW(
                key,
                place,
                name.as_mut_ptr(),
                &raw mut name_size,
                null_mut(),
                &raw mut kind,
                value.as_mut_ptr().cast(),
                &raw mut size,
            );
            if code == ERROR_NO_MORE_ITEMS {
                break;
            }
            if let Err(error) = right(code) {
                RegCloseKey(key);
                return Err(error);
            }
            if kind == REG_SZ {
                let value = String::from_utf16_lossy(&value[..size as usize / 2]);
                names.push(value.trim_end_matches('\0').to_string());
            }
        }
        RegCloseKey(key);
    }
    Ok(names)
}

/// Where the one that believes to talk with the agent of QEMU does it. It is a serial port because that is
/// what Windows has a driver for. Reading from it gives nothing if nothing arrives in a while.
pub fn serial() -> io::Result<File> {
    // The first one is that of the console, and the name of the other depends on the environment.
    let name = serial_ports()?.into_iter().find(|name| name != "COM1");
    let name = name.ok_or_else(|| io::Error::other("there is no serial port"))?;
    let port = OpenOptions::new()
        .read(true)
        .write(true)
        .open(format!(r"\\.\{name}"))?;
    let own = port.as_raw_handle();
    // SAFETY: the port is open, and the places live until the calls end.
    unsafe {
        checked(SetupComm(own, 1024 * 1024, 64 * 1024))?;
        let mut settings: DCB = std::mem::zeroed();
        settings.DCBlength = size_of_val(&settings) as u32;
        checked(GetCommState(own, &raw mut settings))?;
        settings.BaudRate = 115_200;
        settings.ByteSize = 8;
        settings.Parity = NOPARITY;
        settings.StopBits = ONESTOPBIT;
        // Any byte goes, and none of them, nor any signal, stops the others.
        settings._bitfield = 1;
        checked(SetCommState(own, &raw const settings))?;
        // What there is, or the first thing that arrives.
        let patience = COMMTIMEOUTS {
            ReadIntervalTimeout: u32::MAX,
            ReadTotalTimeoutMultiplier: u32::MAX,
            ReadTotalTimeoutConstant: 1000,
            WriteTotalTimeoutMultiplier: 0,
            WriteTotalTimeoutConstant: 0,
        };
        checked(SetCommTimeouts(own, &raw const patience))?;
    }
    Ok(port)
}
