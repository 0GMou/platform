//! The labs in something that behaves like the cloud of Oracle, `../mocks/servers/cloud/oracle.py`. Its
//! machines are real, with an emulated processor of Arm, and what says that they exist is not: nothing
//! here proves that the cloud admits what is asked. The variable `ORACLE` has its address. Those with
//! several machines never fit in what is free, so only two of the tests are for it: `cargo test --test
//! ampere -- --ignored --nocapture --test-threads=1 an_exercise the_life`.
//!
//! An emulated processor takes about six minutes to be ready, even with the minimal image of Ubuntu, and
//! the application waits less than that (`START_LIMIT`), so it has to be raised only to run them. In a
//! real account it does not have to: `common/accounts.rs` says how.
#![cfg(any(windows, target_os = "linux"))]

#[path = "common/battery.rs"]
mod battery;
mod common;
#[path = "common/oracle.rs"]
mod computer;
