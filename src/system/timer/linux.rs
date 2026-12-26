//! It in Linux, drawn with a few rectangles.

use std::io;
use std::time::{Duration, Instant};

use x11::{Area, Screen, Window};

use super::{CORNER, Clock, HEIGHT, MARGIN, TEXT, TICK, WIDTH, colors, text};

/// Size of the digits and of their strokes at 96 points per inch.
const DIGIT: (i32, i32) = (12, 22);
const STROKE: i32 = 3;
const GAP: i32 = 5;

/// Whether there is a screen in which to show it.
pub fn is_possible() -> bool {
    Screen::open().is_ok()
}

pub fn show(title: &str, clock: Clock) {
    // Without it, the exam goes on with the clock of its page.
    let _ = Screen::open().and_then(|screen| run(screen, title, &clock));
}

fn run(mut screen: Screen, title: &str, clock: &Clock) -> io::Result<()> {
    let Some(mut left) = clock() else {
        return Ok(());
    };
    let dots = screen.dots();
    let scale = |size: i32| size * dots / 96;
    let size = (scale(WIDTH), scale(HEIGHT));
    let monitors = screen.monitors();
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
    let (x, y) = last.filter(is_seen).unwrap_or(own);
    let place = (x, y, size.0, size.1);
    let mut window = Window::open(screen, title, place, colors(left).0)?;

    let parts = |left: i64| {
        let (inside, edge) = colors(left);
        let line = scale(1);
        let inner = (line, line, size.0 - 2 * line, size.1 - 2 * line);
        [
            (edge, vec![(0, 0, size.0, size.1)]),
            (inside, vec![inner]),
            (TEXT, drawing(&text(left), size, scale)),
        ]
    };
    let tick = Duration::from_millis(TICK.into());
    let mut next = Instant::now() + tick;
    loop {
        let patience = next.saturating_duration_since(Instant::now());
        if !patience.is_zero() {
            if window.attend(patience)? {
                window.paint(parts(left))?;
            }
            continue;
        }
        next = Instant::now() + tick;
        *CORNER.lock().unwrap() = Some(window.corner());
        let Some(now) = clock() else { return Ok(()) };
        if now != left {
            left = now;
            window.paint(parts(left))?;
            // Another window could have been put above since.
            window.raise()?;
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
