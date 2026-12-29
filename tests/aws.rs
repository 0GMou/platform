//! The labs in something that behaves like the cloud of Amazon, `../mocks/servers/cloud/server.py`. Its
//! machines are real, and what says that they exist is not: nothing here proves that the cloud admits
//! what is asked. The variable `MOTO` has its address. They only run when
//! they are asked for: `cargo test --test aws -- --ignored --nocapture --test-threads=1`.
//!
//! In a real account they cost some cents: `common/accounts.rs` says how.
#![cfg(any(windows, target_os = "linux"))]

#[path = "common/battery.rs"]
mod battery;
mod common;
#[path = "common/cloud.rs"]
mod computer;
