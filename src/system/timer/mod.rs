//! The clock of an exam, in a small window that stays above the others, even with a program in full
//! screen. It can be dragged, and it never takes the keyboard from what the learner is using.

use std::sync::Mutex;

use super::Clock;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{is_possible, show};
#[cfg(windows)]
pub use windows::show;

/// Size at 96 points per inch, and distance to the edges of the screen.
const WIDTH: i32 = 148;
const HEIGHT: i32 = 48;
const MARGIN: i32 = 16;
/// How often it looks at the time, in milliseconds.
const TICK: u32 = 200;
/// Seconds before the end in which it changes its color.
const HURRY: i64 = 5 * 60;

// The colors of the interface: red, green, blue.
const BACKGROUND: u32 = 0x0d0d0d;
const TEXT: u32 = 0xf2f2f2;
const EDGE: u32 = 0x4a4a4a;
const ACCENT: u32 = 0xe02d2d;

/// Where the learner left the last one.
static CORNER: Mutex<Option<(i32, i32)>> = Mutex::new(None);

/// What it says when these seconds are left.
fn text(left: i64) -> String {
    let (hours, minutes, seconds) = (left / 3600, left / 60 % 60, left % 60);
    format!("{hours}:{minutes:02}:{seconds:02}")
}

/// The colors of its inside and of its edge.
fn colors(left: i64) -> (u32, u32) {
    match left <= HURRY {
        true => (ACCENT, ACCENT),
        false => (BACKGROUND, EDGE),
    }
}
