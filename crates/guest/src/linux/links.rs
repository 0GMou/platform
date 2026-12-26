//! Waits until the network cards of a machine that has just gone on stop losing their connection.
//!
//! Hyper-V tells each card several times, all at once, that it has been disconnected and connected again.
//! Linux attends to one of those notices every two seconds, and each one ends in a message of the kernel,
//! also when it changes nothing. So a longer silence means that there are none left.

use std::fs;
use std::io;
use std::time::{Duration, Instant};

use super::netlink::{Kernel, number};

const QUIET: Duration = Duration::from_secs(3);
const LIMIT: Duration = Duration::from_secs(40);
const LINKS: u32 = 1;

pub fn wait() -> io::Result<()> {
    let kernel = Kernel::open(libc::NETLINK_ROUTE)?;
    kernel.join(LINKS)?;
    let start = Instant::now();
    let mut last = start;
    while start.elapsed() < LIMIT && last.elapsed() < QUIET {
        let Some(message) = kernel.receive(Some(Duration::from_millis(100)))? else {
            continue;
        };
        if is_card(number(&message.content, 4)) {
            last = Instant::now();
        }
    }
    Ok(())
}

/// Those that the learner may have made inside do not count.
fn is_card(index: i32) -> bool {
    let cards = fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten();
    cards.map(|card| card.path()).any(|card| {
        let own = fs::read_to_string(card.join("ifindex")).unwrap_or_default();
        own.trim().parse() == Ok(index) && card.join("device").exists()
    })
}
