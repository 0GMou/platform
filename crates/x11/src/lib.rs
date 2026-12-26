//! A small window that stays above the others, in every desktop of Linux: also those that only use Wayland
//! accept X11, and there it is the only way to do it. It speaks the protocol itself, with what it needs of
//! it, so it does not depend on any library: <https://www.x.org/releases/current/doc/xproto/x11protocol.html>.
#![cfg(target_os = "linux")]

mod keys;
mod order;
mod screen;
mod window;

use std::io::{self, ErrorKind};

pub use screen::Screen;
pub use window::Window;

/// Where it begins, to the right and down, and its width and height.
pub type Area = (i32, i32, i32, i32);

fn wrong(what: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what)
}

fn short(content: &[u8], at: usize) -> i32 {
    let bytes = content.get(at..at + 2).unwrap_or(&[0; 2]);
    i32::from(i16::from_ne_bytes([bytes[0], bytes[1]]))
}

fn long(content: &[u8], at: usize) -> u32 {
    let bytes = content.get(at..at + 4).unwrap_or(&[0; 4]);
    u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}
