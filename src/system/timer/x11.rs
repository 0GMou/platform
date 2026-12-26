//! It as a window of X11, which every desktop of Linux still accepts, also those that only use Wayland:
//! there it is the only way to stay above the others. It speaks the protocol itself, with what it needs of
//! it, so it does not depend on any library: <https://www.x.org/releases/current/doc/xproto/x11protocol.html>.

use std::io::{self, ErrorKind, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{env, fs};

use super::{CORNER, Clock, HEIGHT, MARGIN, TEXT, TICK, WIDTH, colors, text};

/// Time for the screen to answer. In Wayland, the first program that asks for it starts it.
const PATIENCE: Duration = Duration::from_secs(5);
/// Size of the digits and of their strokes at 96 points per inch.
const DIGIT: (i32, i32) = (12, 22);
const STROKE: i32 = 3;
const GAP: i32 = 5;

// The orders of the protocol that it uses.
const CREATE_WINDOW: u8 = 1;
const MAP_WINDOW: u8 = 8;
const CONFIGURE_WINDOW: u8 = 12;
const CHANGE_PROPERTY: u8 = 18;
const GET_PROPERTY: u8 = 20;
const CREATE_PIXMAP: u8 = 53;
const CREATE_CONTEXT: u8 = 55;
const CHANGE_CONTEXT: u8 = 56;
const COPY_AREA: u8 = 62;
const FILL_RECTANGLES: u8 = 70;
const QUERY_EXTENSION: u8 = 98;
/// The one of its extension of screens that lists them.
const GET_MONITORS: u8 = 42;

// What it is told of.
const BUTTON_PRESS: u8 = 4;
const MOTION: u8 = 6;
const EXPOSE: u8 = 12;

// Names that the protocol already has.
const RESOURCES: u32 = 23;
const TEXT_KIND: u32 = 31;
const NAME: u32 = 39;

type Area = (i32, i32, i32, i32);

/// Whether there is a screen in which to show it.
pub fn is_possible() -> bool {
    Screen::open().is_ok()
}

pub fn show(title: &str, clock: Clock) {
    // Without it, the exam goes on with the clock of its page.
    let _ = Screen::open().and_then(|screen| screen.show(title, &clock));
}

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

/// Everything goes in groups of four bytes.
fn padded(size: usize) -> usize {
    size.next_multiple_of(4)
}

/// An order, whose size is written at the end.
struct Order(Vec<u8>);

impl Order {
    fn new(code: u8, detail: u8) -> Self {
        Order(vec![code, detail, 0, 0])
    }

    fn short(mut self, value: i32) -> Self {
        self.0.extend((value as u16).to_ne_bytes());
        self
    }

    fn long(mut self, value: u32) -> Self {
        self.0.extend(value.to_ne_bytes());
        self
    }

    fn bytes(mut self, content: &[u8]) -> Self {
        self.0.extend(content);
        self.0.resize(padded(self.0.len()), 0);
        self
    }

    fn area(self, (x, y, width, height): Area) -> Self {
        self.short(x).short(y).short(width).short(height)
    }

    fn finish(mut self) -> Vec<u8> {
        let size = (self.0.len() / 4) as u16;
        self.0[2..4].copy_from_slice(&size.to_ne_bytes());
        self.0
    }
}

/// The keys that the system leaves to the programs of the learner for a screen: the kind of each one, and
/// the key itself.
fn keys(mut content: &[u8], screen: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut found = Vec::new();
    // Each one has the kind of its address, the address, the number of its screen, its kind and itself.
    while let Some((_, rest)) = content.split_at_checked(2) {
        content = rest;
        let mut parts: [&[u8]; 4] = [&[]; 4];
        for part in &mut parts {
            let Some((size, rest)) = content.split_at_checked(2) else {
                return found;
            };
            let size = usize::from(u16::from_be_bytes([size[0], size[1]]));
            let Some((own, rest)) = rest.split_at_checked(size) else {
                return found;
            };
            (*part, content) = (own, rest);
        }
        let [_, number, kind, key] = parts;
        if number.is_empty() || number == screen.as_bytes() {
            found.push((kind.to_vec(), key.to_vec()));
        }
    }
    found
}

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

/// The strokes of a digit, from the top one and as the clock turns, and then the one in the middle.
fn strokes(digit: u8) -> [bool; 7] {
    let lit = match digit {
        b'0' => 0b111_1110,
        b'1' => 0b011_0000,
        b'2' => 0b110_1101,
        b'3' => 0b111_1001,
        b'4' => 0b011_0011,
        b'5' => 0b101_1011,
        b'6' => 0b101_1111,
        b'7' => 0b111_0000,
        b'8' => 0b111_1111,
        b'9' => 0b111_1011,
        _ => 0,
    };
    std::array::from_fn(|place| lit >> (6 - place) & 1 == 1)
}

/// What has to be filled to write something in the middle of an area, with everything `scale` times as
/// large. No letter is needed, so it does not depend on which ones the computer has.
fn drawing(text: &str, (width, height): (i32, i32), scale: impl Fn(i32) -> i32) -> Vec<Area> {
    let (wide, tall, stroke, gap) = (scale(DIGIT.0), scale(DIGIT.1), scale(STROKE), scale(GAP));
    let size = |byte: u8| match byte {
        b':' => stroke,
        _ => wide,
    };
    let whole: i32 = text.bytes().map(|byte| size(byte) + gap).sum::<i32>() - gap;
    let (mut x, y) = ((width - whole) / 2, (height - tall) / 2);
    let half = (tall - stroke) / 2;
    let mut areas = Vec::new();
    for byte in text.bytes() {
        if byte == b':' {
            areas.extend(
                [tall / 4, tall - tall / 4 - stroke].map(|down| (x, y + down, stroke, stroke)),
            );
        }
        let right = x + wide - stroke;
        let places = [
            (x, y, wide, stroke),
            (right, y, stroke, half + stroke),
            (right, y + half, stroke, tall - half),
            (x, y + tall - stroke, wide, stroke),
            (x, y + half, stroke, tall - half),
            (x, y, stroke, half + stroke),
            (x, y + half, wide, stroke),
        ];
        let lit = places.into_iter().zip(strokes(byte));
        areas.extend(lit.filter_map(|(place, is_lit)| is_lit.then_some(place)));
        x += size(byte) + gap;
    }
    areas
}

struct Screen {
    stream: UnixStream,
    /// The first identifier that is free for what it makes.
    free: u32,
    root: u32,
    depth: u8,
    size: (i32, i32),
}

impl Screen {
    fn open() -> io::Result<Self> {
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

    fn make(&mut self) -> u32 {
        self.free += 1;
        self.free
    }

    fn send(&mut self, orders: impl IntoIterator<Item = Order>) -> io::Result<()> {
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

    fn dots(&mut self) -> i32 {
        let order = Order::new(GET_PROPERTY, 0).long(self.root).long(RESOURCES);
        let answer = self.ask(order.long(TEXT_KIND).long(0).long(64 * 1024));
        let answer = answer.unwrap_or_default();
        dots(&String::from_utf8_lossy(
            answer.get(32..).unwrap_or_default(),
        ))
    }

    /// The screens that the learner has in front, and the main one first. Together they are the one of the
    /// protocol.
    fn monitors(&mut self) -> Vec<Area> {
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

    fn show(mut self, title: &str, clock: &Clock) -> io::Result<()> {
        let Some(mut left) = clock() else {
            return Ok(());
        };
        let dots = self.dots();
        let scale = |size: i32| size * dots / 96;
        let size = (scale(WIDTH), scale(HEIGHT));
        let monitors = self.monitors();
        // That screen may not be there anymore.
        let is_seen = |(x, y): &(i32, i32)| {
            let (x, y) = (x + size.0 / 2, y + size.1 / 2);
            let mut areas = monitors.iter();
            areas.any(|area| {
                (area.0..area.0 + area.2).contains(&x) && (area.1..area.1 + area.3).contains(&y)
            })
        };
        let main = monitors[0];
        let own = (
            main.0 + main.2 - size.0 - scale(MARGIN),
            main.1 + scale(MARGIN),
        );
        let last = *CORNER.lock().unwrap();
        let mut corner = last.filter(is_seen).unwrap_or(own);

        let (window, sheet, context) = (self.make(), self.make(), self.make());
        let place = Order::new(CREATE_WINDOW, 0).long(window).long(self.root);
        let place = place.area((corner.0, corner.1, size.0, size.1));
        // Without an edge, with pictures, and with the colors of the screen.
        let place = place.short(0).short(1).long(0);
        // Its color, that the desktop does not manage it, and what it wants to know: when it has to be
        // drawn and when it is dragged. As nobody manages it, it never receives the keyboard.
        let place = place.long(0x0002 | 0x0200 | 0x0800);
        let place = place
            .long(colors(left).0)
            .long(1)
            .long(0x0004 | 0x0100 | 0x8000);
        // Its title only admits these letters.
        let title = title
            .chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'));
        let title: Vec<u8> = title.collect();
        let name = Order::new(CHANGE_PROPERTY, 0).long(window).long(NAME);
        let name = name.long(TEXT_KIND).long(8).long(title.len() as u32);
        let paper = Order::new(CREATE_PIXMAP, self.depth)
            .long(sheet)
            .long(window);
        let paper = paper.short(size.0).short(size.1);
        let brush = Order::new(CREATE_CONTEXT, 0).long(context).long(window);
        // It is not told of each thing that is drawn.
        let brush = brush.long(0x0001_0000).long(0);
        let map = Order::new(MAP_WINDOW, 0).long(window);
        self.send([place, name.bytes(&title), paper, brush, map])?;

        let paint = |left: i64| {
            let (inside, edge) = colors(left);
            let line = scale(1);
            let inner = (line, line, size.0 - 2 * line, size.1 - 2 * line);
            let areas = [
                (edge, vec![(0, 0, size.0, size.1)]),
                (inside, vec![inner]),
                (TEXT, drawing(&text(left), size, scale)),
            ];
            // It is drawn aside and shown at once, so that it is never seen without the time.
            let mut orders = Vec::new();
            for (color, areas) in areas {
                let color = Order::new(CHANGE_CONTEXT, 0)
                    .long(context)
                    .long(0x0004)
                    .long(color);
                let fill = Order::new(FILL_RECTANGLES, 0).long(sheet).long(context);
                orders.extend([color, areas.into_iter().fold(fill, Order::area)]);
            }
            let copy = Order::new(COPY_AREA, 0)
                .long(sheet)
                .long(window)
                .long(context);
            orders.push(copy.short(0).short(0).area((0, 0, size.0, size.1)));
            orders
        };
        let move_to = |(x, y): (i32, i32)| {
            let order = Order::new(CONFIGURE_WINDOW, 0)
                .long(window)
                .short(0x0003)
                .short(0);
            order.long(x as u32).long(y as u32)
        };
        let raise = || {
            let order = Order::new(CONFIGURE_WINDOW, 0)
                .long(window)
                .short(0x0040)
                .short(0);
            order.long(0)
        };

        let tick = Duration::from_millis(TICK.into());
        let mut next = Instant::now() + tick;
        // Where it was held, from its corner.
        let mut held = (0, 0);
        let mut said = Vec::new();
        loop {
            let patience = next.saturating_duration_since(Instant::now());
            if patience.is_zero() {
                next = Instant::now() + tick;
                *CORNER.lock().unwrap() = Some(corner);
                // Closing the connection takes the window with it.
                let Some(now) = clock() else { return Ok(()) };
                if now != left {
                    left = now;
                    // Another window could have been put above since.
                    self.send(paint(left).into_iter().chain([raise()]))?;
                }
                continue;
            }
            self.stream
                .set_read_timeout(Some(patience.max(Duration::from_millis(1))))?;
            let mut part = [0; 1024];
            match self.stream.read(&mut part) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(size) => said.extend(&part[..size]),
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(error),
            }
            // Only the last place matters.
            let mut moved = false;
            let mut is_bare = false;
            while said.len() >= 32 {
                let event: Vec<u8> = said.drain(..32).collect();
                let pointer = (short(&event, 20), short(&event, 22));
                // The first bit tells that another program has sent it.
                match event[0] & 0x7f {
                    BUTTON_PRESS => held = (pointer.0 - corner.0, pointer.1 - corner.1),
                    MOTION => {
                        corner = (pointer.0 - held.0, pointer.1 - held.1);
                        moved = true;
                    }
                    EXPOSE => is_bare = true,
                    _ => {}
                }
            }
            if moved {
                self.send([move_to(corner)])?;
            }
            if is_bare {
                self.send(paint(left))?;
            }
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
    fn the_keys_of_other_screens_are_not_said() {
        let part = |content: &[u8]| [&(content.len() as u16).to_be_bytes(), content].concat();
        let one = |screen: &[u8], key: &[u8]| {
            let parts = [part(b"here"), part(screen), part(b"KIND"), part(key)].concat();
            [vec![1, 0], parts].concat()
        };
        let content = [one(b"0", b"a"), one(b"1", b"b"), one(b"", b"c")].concat();
        let own = |key: &[u8]| (b"KIND".to_vec(), key.to_vec());
        assert_eq!(keys(&content, "1"), [own(b"b"), own(b"c")]);
        // One that is not whole does not spoil the others.
        assert_eq!(keys(&content[..content.len() - 1], "0"), [own(b"a")]);
    }

    #[test]
    fn the_size_that_the_learner_has_chosen_is_followed() {
        assert_eq!(dots("Xft.antialias:\t1\nXft.dpi:\t192\n"), 192);
        assert_eq!(dots("Xft.dpi: wrong"), 96);
        assert_eq!(dots(""), 96);
    }

    #[test]
    fn the_time_fits_in_its_window() {
        for text in ["0:00:00", "88:88:88"] {
            for (x, y, width, height) in drawing(text, (WIDTH, HEIGHT), |size| size) {
                assert!(
                    x > 0 && y > 0 && x + width < WIDTH && y + height < HEIGHT,
                    "{text}"
                );
            }
        }
        // Two dots twice, and three strokes for a seven.
        assert_eq!(drawing("7:7:7", (WIDTH, HEIGHT), |size| size).len(), 13);
    }
}
