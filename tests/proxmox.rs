//! The labs in a server of Proxmox VE, that `guest/proxmox.sh` has prepared. The variables
//! `PROXMOX_ADDRESS`, `PROXMOX_TOKEN` and `PROXMOX_KEY` have what it says at the end. They only run when
//! they are asked for: `cargo test --test proxmox -- --ignored --nocapture`.
#![cfg(target_os = "linux")]

#[path = "common/battery.rs"]
mod battery;
mod common;
#[path = "common/server.rs"]
mod computer;
#[path = "common/windows.rs"]
mod windows;
