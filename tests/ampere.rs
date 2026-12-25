//! The labs in something that behaves like the cloud of Oracle, `tests/cloud-server/oracle.py`. Its
//! machines are real, with an emulated processor of Arm, and what says that they exist is not: nothing
//! here proves that the cloud admits what is asked. The variable `ORACLE` has its address. Those with
//! several machines never fit in what is free, so only two of the tests are for it: `cargo test --test
//! ampere -- --ignored --nocapture --test-threads=1 an_exercise the_life`.
#![cfg(target_os = "linux")]

#[path = "common/battery.rs"]
mod battery;
mod common;
#[path = "common/oracle.rs"]
mod computer;
