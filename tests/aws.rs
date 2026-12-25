//! The labs in something that behaves like the cloud of Amazon, `tests/cloud-server/server.py`. Its
//! machines are real, and what says that they exist is not: nothing here proves that the cloud admits
//! what is asked. The variable `MOTO` has its address, and `MOTO_FOLDER` its folder. They only run when
//! they are asked for: `cargo test --test aws -- --ignored --nocapture --test-threads=1`.
#![cfg(target_os = "linux")]

#[path = "common/battery.rs"]
mod battery;
mod common;
#[path = "common/cloud.rs"]
mod computer;
