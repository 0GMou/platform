//! The labs in this computer: in Hyper-V on Windows, and in KVM on Linux. They only run when they are
//! asked for: `cargo test --test real -- --ignored --nocapture`.
#![cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]

#[path = "common/battery.rs"]
mod battery;
mod common;
#[path = "common/computer.rs"]
mod computer;
#[cfg(target_os = "linux")]
#[path = "common/kvm.rs"]
mod kvm;
#[path = "common/windows.rs"]
mod windows;
