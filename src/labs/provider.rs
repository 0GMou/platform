//! What the application needs from whatever runs the machines. Each environment implements it in its
//! own folder, and the rest of the application does not know which one it is using.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::error::Result;

pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

pub trait Provider: Send + Sync {
    /// Its name in the standard.
    fn name(&self) -> &'static str;

    /// Fails with what the learner has to do before using it.
    fn check(&self) -> Result<()>;

    /// What is free now. `folder` tells which disk matters.
    fn capacity(&self, folder: &Path) -> Result<Capacity>;

    /// Turns a disk into a base that is only read, and returns its size. The target has no extension:
    /// each environment has its own.
    fn import(&self, disk: &Path, target: &Path) -> Result<PathBuf>;

    /// Fails if it cannot give internet to a machine.
    fn check_internet(&self) -> Result<()>;

    fn create_network(&self, name: &str) -> Result<()>;
    /// Creates a machine that is off, and returns its identifier.
    fn create_machine(&self, machine: &NewMachine) -> Result<String>;
    /// Everything whose name starts like this.
    fn list(&self, prefix: &str) -> Result<Inventory>;

    /// Turns on several machines at once. Those that are saved or frozen go on where they were. Without
    /// `internet`, what was cut stays cut.
    fn start(&self, machines: &[&str], internet: bool) -> Result<()>;
    /// Takes the internet away from some machines that are on.
    fn cut_internet(&self, machines: &[&str]) -> Result<()>;
    /// Keeps the memory of the machines on the disk and turns them off, all in the same moment.
    fn save(&self, machines: &[&str]) -> Result<()>;
    /// As pulling the plug.
    fn cut_power(&self, machine: &str) -> Result<()>;
    /// Takes out the disc with which the machine has configured itself.
    fn eject(&self, machine: &str) -> Result<()>;

    /// Changes the memory of a machine that is on or off, but not saved.
    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()>;

    /// Freezes the machines while it keeps how they are, so that all of them stay in the same moment.
    fn add_point(&self, machines: &[&str], point: &str) -> Result<()>;
    /// Stops all the machines before any of them goes back: one that stayed on would notice it and
    /// break its connections. It leaves them as they were, and off or saved.
    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()>;
    fn remove_point(&self, machine: &str, point: &str) -> Result<()>;

    /// Deletes a machine only if its files are inside the folder.
    fn remove_machine(&self, machine: &str, folder: &Path) -> Result<()>;
    fn remove_network(&self, name: &str) -> Result<()>;

    /// Talks to a program of the machine without using its network.
    fn connect(&self, id: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>>;
    /// Command that takes the terminal of the learner to a port of the machine in the same way.
    fn proxy(&self, machine: &str, port: u32) -> String;
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Capacity {
    pub memory_mib: u64,
    pub processors: u64,
    pub disk_mib: u64,
}

pub struct NewMachine<'a> {
    pub name: &'a str,
    pub folder: &'a Path,
    pub base: &'a Path,
    pub seed: &'a Path,
    pub memory_mib: u64,
    pub processors: u64,
    pub disk_gib: u64,
    pub extra_disks_gib: Vec<u64>,
    /// Name of each network and address of the card, as twelve hexadecimal digits.
    pub cards: Vec<(&'a str, &'a str)>,
    /// Address of the card that goes to the internet and to nothing else, if it has one.
    pub internet: Option<&'a str>,
    pub nested: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Inventory {
    pub machines: Vec<Found>,
    pub networks: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Found {
    pub name: String,
    pub id: String,
    pub power: Power,
    /// What it has, or what it will need to go on.
    pub memory_mib: u64,
    pub points: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Power {
    On,
    Off,
    Saved,
    /// Changing from one to another.
    Moving,
}

impl Power {
    pub fn name(self) -> &'static str {
        match self {
            Power::On => "on",
            Power::Off => "off",
            Power::Saved => "saved",
            Power::Moving => "moving",
        }
    }
}
