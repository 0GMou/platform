//! What answers the application from inside a machine. It gives facts and runs what it is told to: the
//! application is the one that decides whether a result is right. It only uses the internal channel, so
//! the network of the machine is all for the learner.

mod agent;
#[cfg(any(target_os = "linux", test))]
mod journal;
mod lease;
mod line;
mod uses;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as system;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// What is wrong, to say it to the application.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn main() {
    if let Err(error) = system::start() {
        system::complain(&error);
        std::process::exit(1);
    }
}
