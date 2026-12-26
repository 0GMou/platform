//! A window that is above the others and can be dragged. It never takes the keyboard.

use std::io::{self, ErrorKind, Read};
use std::time::Duration;

use crate::order::Order;
use crate::{Area, Screen, short};

// The orders of the protocol that it uses.
const CREATE_WINDOW: u8 = 1;
const MAP_WINDOW: u8 = 8;
const CONFIGURE_WINDOW: u8 = 12;
const CHANGE_PROPERTY: u8 = 18;
const CREATE_PIXMAP: u8 = 53;
const CREATE_CONTEXT: u8 = 55;
const CHANGE_CONTEXT: u8 = 56;
const COPY_AREA: u8 = 62;
const FILL_RECTANGLES: u8 = 70;

// What it is told of.
const BUTTON_PRESS: u8 = 4;
const MOTION: u8 = 6;
const EXPOSE: u8 = 12;

// Names that the protocol already has.
const TEXT_KIND: u32 = 31;
const NAME: u32 = 39;

/// Size of each thing that it is told.
const EVENT: usize = 32;

/// It goes away with this value, because its connection is closed.
pub struct Window {
    screen: Screen,
    window: u32,
    /// Where it is drawn before it is shown.
    sheet: u32,
    context: u32,
    corner: (i32, i32),
    size: (i32, i32),
    /// Where it was held, from its corner.
    held: (i32, i32),
    /// What the screen has told and is not whole yet.
    said: Vec<u8>,
}

impl Window {
    /// Opens it, with a color until it is painted.
    pub fn open(mut screen: Screen, title: &str, place: Area, color: u32) -> io::Result<Self> {
        let (x, y, width, height) = place;
        let (window, sheet, context) = (screen.make(), screen.make(), screen.make());
        let place = Order::new(CREATE_WINDOW, 0).long(window).long(screen.root);
        let place = place.area((x, y, width, height));
        // Without an edge, with pictures, and with the colors of the screen.
        let place = place.short(0).short(1).long(0);
        // Its color, that the desktop does not manage it, and what it wants to know: when it has to be
        // drawn and when it is dragged. As nobody manages it, it never receives the keyboard.
        let place = place.long(0x0002 | 0x0200 | 0x0800);
        let place = place.long(color).long(1).long(0x0004 | 0x0100 | 0x8000);
        // Its title only admits these letters.
        let title = title
            .chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'));
        let title: Vec<u8> = title.collect();
        let name = Order::new(CHANGE_PROPERTY, 0).long(window).long(NAME);
        let name = name.long(TEXT_KIND).long(8).long(title.len() as u32);
        let paper = Order::new(CREATE_PIXMAP, screen.depth)
            .long(sheet)
            .long(window);
        let paper = paper.short(width).short(height);
        let brush = Order::new(CREATE_CONTEXT, 0).long(context).long(window);
        // It is not told of each thing that is drawn.
        let brush = brush.long(0x0001_0000).long(0);
        let map = Order::new(MAP_WINDOW, 0).long(window);
        screen.send([place, name.bytes(&title), paper, brush, map])?;
        Ok(Window {
            screen,
            window,
            sheet,
            context,
            corner: (x, y),
            size: (width, height),
            held: (0, 0),
            said: Vec::new(),
        })
    }

    /// Where the learner has it now.
    pub fn corner(&self) -> (i32, i32) {
        self.corner
    }

    /// Fills some areas with each color, the last ones above the others. It is drawn aside and shown at
    /// once, so that it is never seen halfway.
    pub fn paint(&mut self, parts: impl IntoIterator<Item = (u32, Vec<Area>)>) -> io::Result<()> {
        let mut orders = Vec::new();
        for (color, areas) in parts {
            let color = Order::new(CHANGE_CONTEXT, 0)
                .long(self.context)
                .long(0x0004)
                .long(color);
            let fill = Order::new(FILL_RECTANGLES, 0)
                .long(self.sheet)
                .long(self.context);
            orders.extend([color, areas.into_iter().fold(fill, Order::area)]);
        }
        let copy = Order::new(COPY_AREA, 0)
            .long(self.sheet)
            .long(self.window)
            .long(self.context);
        orders.push(
            copy.short(0)
                .short(0)
                .area((0, 0, self.size.0, self.size.1)),
        );
        self.screen.send(orders)
    }

    /// Puts it above any other that has come since.
    pub fn raise(&mut self) -> io::Result<()> {
        self.configure(0x0040, &[0])
    }

    /// Changes what the bits say, each one with its value.
    fn configure(&mut self, what: i32, values: &[u32]) -> io::Result<()> {
        let order = Order::new(CONFIGURE_WINDOW, 0).long(self.window);
        let order = order.short(what).short(0);
        let order = values.iter().fold(order, |order, value| order.long(*value));
        self.screen.send([order])
    }

    /// Lets the learner drag it, for this time at most. It says whether it has to be painted again.
    pub fn attend(&mut self, patience: Duration) -> io::Result<bool> {
        let patience = patience.max(Duration::from_millis(1));
        self.screen.stream.set_read_timeout(Some(patience))?;
        let mut part = [0; 1024];
        match self.screen.stream.read(&mut part) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(size) => self.said.extend(&part[..size]),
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
        while self.said.len() >= EVENT {
            let event: Vec<u8> = self.said.drain(..EVENT).collect();
            let pointer = (short(&event, 20), short(&event, 22));
            // The first bit tells that another program has sent it.
            match event[0] & 0x7f {
                BUTTON_PRESS => {
                    self.held = (pointer.0 - self.corner.0, pointer.1 - self.corner.1);
                }
                MOTION => {
                    self.corner = (pointer.0 - self.held.0, pointer.1 - self.held.1);
                    moved = true;
                }
                EXPOSE => is_bare = true,
                _ => {}
            }
        }
        if moved {
            self.configure(0x0003, &[self.corner.0 as u32, self.corner.1 as u32])?;
        }
        Ok(is_bare)
    }
}
