//! The screen of the learner: how to enter in it, and what it is like.

use std::io::{self, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::time::Duration;
use std::{env, fs};

use crate::keys::keys;
use crate::order::{Order, padded};
use crate::{Area, long, short, wrong};

/// Time for the screen to answer. In Wayland, the first program that asks for it starts it.
const PATIENCE: Duration = Duration::from_secs(5);

// The orders of the protocol that it uses.
const GET_PROPERTY: u8 = 20;
const QUERY_EXTENSION: u8 = 98;
/// The one of its extension of screens that lists them.
const GET_MONITORS: u8 = 42;

// Names that the protocol already has.
const RESOURCES: u32 = 23;
const TEXT_KIND: u32 = 31;

/// The number of the screen of this computer that a name like `:0.0` says.
fn number(name: &str) -> Option<&str> {
    let (computer, rest) = name.rsplit_once(':')?;
    let number = rest.split('.').next()?;
    let is_own = computer.is_empty() || computer == "unix";
    let is_number = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    (is_own && is_number).then_some(number)
}

/// The points per inch that the learner has chosen, if the desktop says it.
fn dots(resources: &str) -> i32 {
    let mut lines = resources.lines();
    let dots = lines.find_map(|line| line.strip_prefix("Xft.dpi:"));
    let dots = dots.and_then(|dots| dots.trim().parse::<f32>().ok());
    dots.map_or(96, |dots| dots.clamp(96.0, 960.0) as i32)
}

pub struct Screen {
    pub(crate) stream: UnixStream,
    /// The first identifier that is free for what it makes.
    free: u32,
    pub(crate) root: u32,
    pub(crate) depth: u8,
    size: (i32, i32),
}

impl Screen {
    pub fn open() -> io::Result<Self> {
        let name = env::var("DISPLAY").map_err(|_| wrong("no screen"))?;
        let number = number(&name).ok_or_else(|| wrong("not of this computer"))?;
        let file = env::var_os("XAUTHORITY").map(PathBuf::from);
        let file = file.or_else(|| Some(env::home_dir()?.join(".Xauthority")));
        let known = file.and_then(|file| fs::read(file).ok());
        let known = keys(&known.unwrap_or_default(), number);
        // Some screens let in every program of who started them.
        let known = known.into_iter().chain([Default::default()]);
        let mut last = wrong("no key");
        for (kind, key) in known {
            match Screen::enter(number, &kind, &key) {
                Ok(screen) => return Ok(screen),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn enter(number: &str, kind: &[u8], key: &[u8]) -> io::Result<Self> {
        let path = format!("/tmp/.X11-unix/X{number}");
        let stream = UnixStream::connect(&path).or_else(|_| {
            let address = SocketAddr::from_abstract_name(&path)?;
            UnixStream::connect_addr(&address)
        })?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut screen = Screen {
            stream,
            free: 0,
            root: 0,
            depth: 0,
            size: (0, 0),
        };
        let order = match cfg!(target_endian = "big") {
            true => b'B',
            false => b'l',
        };
        // The version, and the sizes of the key.
        let hello = Order(vec![order, 0]).short(11).short(0);
        let hello = hello.short(kind.len() as i32).short(key.len() as i32);
        let hello = hello.short(0).bytes(kind).bytes(key);
        screen.stream.write_all(&hello.0)?;
        let mut start = [0; 8];
        screen.stream.read_exact(&mut start)?;
        let mut facts = vec![0; short(&start, 6) as u16 as usize * 4];
        screen.stream.read_exact(&mut facts)?;
        if start[0] != 1 {
            return Err(wrong("refused"));
        }
        let (vendor, formats) = (short(&facts, 16) as u16, facts.get(21).unwrap_or(&0));
        let first = 32 + padded(usize::from(vendor)) + usize::from(*formats) * 8;
        screen.free = long(&facts, 4);
        screen.root = long(&facts, first);
        screen.size = (short(&facts, first + 20), short(&facts, first + 22));
        screen.depth = *facts.get(first + 38).unwrap_or(&0);
        match screen.depth {
            // Its colors are written as they are.
            24.. => Ok(screen),
            _ => Err(wrong("few colors")),
        }
    }

    /// A new identifier.
    pub(crate) fn make(&mut self) -> u32 {
        self.free += 1;
        self.free
    }

    pub(crate) fn send(&mut self, orders: impl IntoIterator<Item = Order>) -> io::Result<()> {
        let all: Vec<u8> = orders.into_iter().flat_map(Order::finish).collect();
        self.stream.write_all(&all)
    }

    /// Asks something before there is any window, so nothing else is said meanwhile.
    fn ask(&mut self, order: Order) -> io::Result<Vec<u8>> {
        self.send([order])?;
        loop {
            let mut answer = vec![0; 32];
            self.stream.read_exact(&mut answer)?;
            match answer[0] {
                0 => return Err(wrong("not understood")),
                1 => {
                    answer.resize(32 + long(&answer, 4) as usize * 4, 0);
                    self.stream.read_exact(&mut answer[32..])?;
                    return Ok(answer);
                }
                // All the programs are told of some things.
                _ => {}
            }
        }
    }

    /// The points per inch that the learner has chosen, from 96.
    pub fn dots(&mut self) -> i32 {
        let order = Order::new(GET_PROPERTY, 0).long(self.root).long(RESOURCES);
        let answer = self.ask(order.long(TEXT_KIND).long(0).long(64 * 1024));
        let answer = answer.unwrap_or_default();
        dots(&String::from_utf8_lossy(
            answer.get(32..).unwrap_or_default(),
        ))
    }

    /// The screens that the learner has in front, and the main one first. Together they are the one of the
    /// protocol.
    pub fn monitors(&mut self) -> Vec<Area> {
        let whole = vec![(0, 0, self.size.0, self.size.1)];
        let name = b"RANDR";
        let order = Order::new(QUERY_EXTENSION, 0)
            .short(name.len() as i32)
            .short(0);
        let code = match self.ask(order.bytes(name)) {
            Ok(answer) if answer[8] == 1 => answer[9],
            _ => return whole,
        };
        let Ok(answer) = self.ask(Order::new(code, GET_MONITORS).long(self.root).long(1)) else {
            return whole;
        };
        let mut found = Vec::new();
        let mut at = 32;
        for _ in 0..long(&answer, 12) {
            let is_main = answer.get(at + 4) == Some(&1);
            let area = [8, 10, 12, 14].map(|place| short(&answer, at + place));
            found.push((!is_main, (area[0], area[1], area[2], area[3])));
            at += 24 + short(&answer, at + 6) as usize * 4;
        }
        found.sort_by_key(|(is_other, _)| *is_other);
        match found.is_empty() {
            true => whole,
            false => found.into_iter().map(|(_, area)| area).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_screens_of_this_computer_are_used() {
        assert_eq!(number(":0"), Some("0"));
        assert_eq!(number("unix:12.1"), Some("12"));
        for other in ["", ":", "other:0", "localhost:10.0", ":a", ":../x"] {
            assert_eq!(number(other), None, "{other}");
        }
    }

    #[test]
    fn the_size_that_the_learner_has_chosen_is_followed() {
        assert_eq!(dots("Xft.antialias:\t1\nXft.dpi:\t192\n"), 192);
        assert_eq!(dots("Xft.dpi: wrong"), 96);
        assert_eq!(dots(""), 96);
    }
}
