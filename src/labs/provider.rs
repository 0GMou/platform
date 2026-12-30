//! What the application needs from whatever runs the machines. Each environment implements it in its
//! own folder, and the rest of the application does not know which one it is using.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::account::Name;
use super::computer;
use super::lab::Card;
use super::ranges::Rules;
use crate::error::{Code, Error, Result};
use disk::Format;

/// How long an environment of this computer has to write or read the memory of the machines.
pub const PATIENCE_WITH_MEMORY: Duration = Duration::from_secs(900);

pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// What a machine of an environment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// With its own system, which starts, records and keeps its memory as any computer.
    Computer,
    /// Some programs of another system. It has files of its own, and nothing of it stays in memory.
    Container,
}

/// The way in to a machine that does not use the networks of its lab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// The one that the computer has with its machines. It can need a part of the system that has to be
    /// asked for.
    Direct(Option<&'static str>),
    /// The one that is for the agent of QEMU.
    Line,
    /// A card of the machine that only the computer of the learner can reach, by SSH.
    Entrance,
}

/// How a machine goes to the internet when nobody gives it an address.
pub struct Outside {
    pub address: [u8; 4],
    /// Bits of its network.
    pub size: u8,
    pub router: [u8; 4],
    pub names: [[u8; 4]; 2],
}

/// Something in the account of the learner.
#[derive(Clone, Debug)]
pub struct Resource {
    /// As the cloud calls it.
    pub kind: String,
    pub id: String,
    pub properties: Value,
}

/// How the learner enters in a lab of the account.
#[derive(Debug, Serialize)]
pub struct Entry {
    /// It opens the console of the cloud.
    pub address: String,
    /// With which the tools of the terminal enter.
    pub variables: BTreeMap<&'static str, String>,
}

/// The account of the learner in a cloud, for the labs that happen in it. `prefix` begins the name of
/// everything that the application makes for a lab.
pub trait Account {
    /// Whether a key never manages a kind of things, whatever there is in the account.
    fn refuses(&self, _kind: &str) -> bool {
        false
    }
    /// Fails if a key could not manage some kinds of things, before making it.
    fn check_kinds(&self, _kinds: &[String]) -> Result<()> {
        Ok(())
    }
    /// Makes a key that can only manage some kinds of things. It fails if they could not be deleted, or
    /// if one of `others`, which are not of the lab, would lend its permissions to whoever has the key.
    fn open(&self, prefix: &str, kinds: &[String], others: &[&Name]) -> Result<()>;
    fn enter(&self, prefix: &str) -> Result<Entry>;
    /// Takes away everything from the key, without deleting it.
    fn seal(&self, prefix: &str) -> Result<()>;
    fn close(&self, prefix: &str) -> Result<()>;
    /// Everything of some kinds, of whomever it is, except what the application itself has made.
    fn list(&self, kinds: &[String]) -> Result<Vec<Resource>>;
    /// One of them by its name, with all that is known about it.
    fn find(&self, resources: &[Resource], kind: &str, name: &str) -> Result<Option<Resource>>;
    /// Makes something with that name, and returns what identifies it. It is done with the key of the
    /// lab, so a certification cannot do anything that the learner has not accepted.
    fn make(&self, prefix: &str, kind: &str, name: &str, properties: &Value) -> Result<String>;
    fn remove(&self, resources: &[Resource]) -> Result<()>;
    /// Name of the key of a lab.
    fn key(&self, prefix: &str) -> String;
}

#[derive(Clone, Copy)]
pub enum Key {
    Enter,
    Up,
}

pub trait Provider: Send + Sync {
    /// Its name in the standard.
    fn name(&self) -> &'static str;

    /// Whether its machines are in another computer. They take nothing from this one, and they stay
    /// there whatever happens here.
    fn is_remote(&self) -> bool {
        false
    }
    /// Whether its machines are rented, so that they take nothing from any computer of the learner.
    fn is_rented(&self) -> bool {
        self.name().starts_with("cloud:")
    }
    /// The processor of its machines, as the standard calls it.
    fn architecture(&self) -> &'static str {
        match std::env::consts::ARCH {
            _ if self.is_remote() => "x86-64",
            "x86_64" => "x86-64",
            "aarch64" => "arm64",
            other => other,
        }
    }
    /// Whether the learner uses it. Those of this computer do not need to be asked for.
    fn is_set_up(&self) -> bool {
        true
    }

    fn kind(&self) -> Kind {
        Kind::Computer
    }

    /// Whether it could ever have some machines at once, with nothing else in it.
    fn admits(&self, _machines: &[Needs]) -> bool {
        true
    }
    /// Fails if some machines do not fit now in what it gives, before making any of them.
    fn check_room(&self, _machines: &[Needs]) -> Result<()> {
        Ok(())
    }
    /// Whether its machines receive only what they need, because it is paid for or there is little.
    fn is_scarce(&self) -> bool {
        self.is_paid()
    }
    /// Whether it only has place for a few points, so the ones that could be spared are not kept.
    fn has_few_points(&self) -> bool {
        false
    }

    /// Fails with what the learner has to do before using it.
    fn check(&self) -> Result<()>;

    /// What is free now. `folder` tells which disk matters.
    fn capacity(&self, folder: &Path) -> Result<Capacity>;
    /// Fails if its machines have a processor below a level of those of the standard. The one of this
    /// computer is known without asking anyone.
    fn check_level(&self, _level: &str) -> Result<()> {
        Ok(())
    }
    /// Memory in MiB of the computer in which its machines are, used or not.
    fn whole_memory(&self) -> Result<u64> {
        computer::whole_memory()
    }
    /// Whether the system of a machine sees from its start all the memory that it could have later, and
    /// what it still does not have is only kept from it.
    fn shows_limit(&self) -> bool {
        false
    }
    /// Memory that its machines have been given and still have not taken, so it only seems free.
    fn promised_memory(&self) -> Result<u64> {
        Ok(0)
    }
    /// What is left for its machines of the memory that it has for all of them, if it can be less than that
    /// of its computer.
    fn own_memory(&self) -> Result<Option<u64>> {
        Ok(None)
    }

    /// What the disks of its machines take in bytes, by name, if it is not known by the files of this
    /// computer. It can have been looked at as long ago as `age`.
    fn sizes(&self, _age: Duration) -> Result<Option<BTreeMap<String, u64>>> {
        Ok(None)
    }

    /// What an image takes in bytes, with the same condition.
    fn image_size(&self, _base: &Path) -> Result<Option<u64>> {
        Ok(None)
    }

    /// Turns a disk into a base that is only read. The target has no extension: each environment has
    /// its own. `say` receives how much is done, and of how much, and stops it if it fails.
    fn import(
        &self,
        disk: &Path,
        _target: &Path,
        _say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        Err(Error::new(Code::NotSupported, disk.display()))
    }
    /// The kind of disk that it can import.
    fn format(&self) -> Format {
        Format::Vhd
    }
    /// Whether a base is still where it was left.
    fn has(&self, _base: &Path) -> Result<bool> {
        Ok(true)
    }
    /// The same with an image that the environment itself downloads and verifies. `say` receives
    /// what it is doing, and stops it if it fails.
    fn pull(
        &self,
        reference: &str,
        _target: &Path,
        _say: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<PathBuf> {
        Err(Error::new(Code::NotSupported, reference))
    }
    /// Forgets what a base needs outside its file.
    fn forget(&self, _base: &Path) -> Result<()> {
        Ok(())
    }

    /// Fails if it cannot give internet to a machine.
    fn check_internet(&self) -> Result<()>;

    /// What it asks of the ranges of the networks of a lab, if it does not admit any of them.
    fn network_rules(&self) -> Option<&Rules> {
        None
    }
    /// Receives the ranges of all the networks of a lab, before making the first one. `prefix` begins their
    /// names.
    fn prepare_networks(&self, _prefix: &str, _ranges: &[&str]) -> Result<()> {
        Ok(())
    }
    /// Whether the addresses of its networks can be of IPv6.
    fn has_ipv6(&self) -> bool {
        true
    }
    /// Whether the machines of a network can use all its addresses.
    fn has_full_networks(&self) -> bool {
        true
    }
    /// `range` is that of its addresses, as `10.20.30.0/24`. It is empty in one that is only a link.
    fn create_network(&self, name: &str, range: &str) -> Result<()>;
    /// The cards that a machine has, if they are not as they were asked for: one by which it is reached, or
    /// other hardware addresses.
    fn cards(&self, _machine: &str) -> Result<Vec<Card>> {
        Ok(Vec::new())
    }
    /// Creates a machine that is off, and returns its identifier.
    fn create_machine(&self, machine: &NewMachine) -> Result<String>;
    /// Creates a machine that is off, with an empty disk and the installer of a system. Returns the disk,
    /// or what `import` understands as it. `say` receives how much of the disc has been sent, where the
    /// machine is in another computer, and stops it if it fails.
    fn create_installer(
        &self,
        machine: &Installer,
        _say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        Err(Error::new(Code::NotSupported, machine.name))
    }
    /// Whether its machines can have Windows.
    fn runs_windows(&self) -> bool {
        false
    }
    /// Whether those are talked to by the port of the agent of QEMU, because their system does not have
    /// what the internal channel needs.
    fn has_line(&self) -> bool {
        self.channel() == Channel::Line
    }
    /// Whether the memory of one with Windows can change while it is on. Otherwise it is always the one
    /// with which it started first.
    fn resizes_windows(&self) -> bool {
        true
    }
    /// Whether the firmware takes as keys what is said by that port, which can open the menu of the start
    /// of Windows. It waits there forever while it hears something.
    fn has_nosy_firmware(&self) -> bool {
        false
    }
    /// Presses a key of a machine, for the menus that it shows before its system starts.
    fn press(&self, machine: &str, _: Key) -> Result<()> {
        Err(Error::new(Code::NotSupported, machine))
    }
    /// Whether it can show the screen of a machine.
    fn has_screens(&self) -> bool {
        false
    }
    /// Opens a window with the screen of a machine, in the desktop of the learner.
    fn show_screen(&self, machine: &str) -> Result<()> {
        Err(Error::new(Code::NotSupported, machine))
    }
    /// Whether the processor of its machines lets them have others inside.
    fn can_nest(&self) -> bool {
        true
    }
    /// Whether it can keep the disks of a machine for others.
    fn can_keep(&self) -> bool {
        false
    }
    /// Copies the disks of a machine that is off, without points, so that they do not depend on any
    /// other. Returns them, and the one of its system goes first. `target` begins their names. `say` receives
    /// how much is done of each one, and of how much, and stops it if it fails.
    fn keep(
        &self,
        machine: &str,
        _target: &Path,
        _say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<Vec<PathBuf>> {
        Err(Error::new(Code::NotSupported, machine))
    }
    /// Everything whose name starts like this.
    fn list(&self, prefix: &str) -> Result<Inventory>;

    /// Turns on several machines at once. Those that are saved or frozen go on where they were. Without
    /// `internet`, what was cut stays cut.
    fn start(&self, machines: &[&str], internet: bool) -> Result<()>;
    /// Fails if a machine has been stopped because there is no room for what it writes. It does not go on
    /// until there is.
    fn check_disk(&self, _machine: &str) -> Result<()> {
        Ok(())
    }
    /// Takes the internet away from some machines that are on.
    fn cut_internet(&self, machines: &[&str]) -> Result<()>;
    /// Keeps the memory of the machines on the disk and turns them off, all in the same moment.
    fn save(&self, machines: &[&str]) -> Result<()>;
    /// Asks the environment to stop a machine. It says no when that has to be asked to its system.
    fn stop(&self, _machine: &str) -> Result<bool> {
        Ok(false)
    }
    /// Whether a machine turned itself off and the environment does not know it, so it has to be cut
    /// before turning it on.
    fn is_lost(&self, _machine: &str) -> Result<bool> {
        Ok(false)
    }
    /// Whether its machines can start by their networks, with nothing in their disks.
    fn has_network_start(&self) -> bool {
        false
    }
    /// The command with which the learner sees the screen of a machine, if there is a better way than its
    /// serial port. An installer does not always write in it.
    fn screen(&self, _machine: &str) -> Option<String> {
        None
    }
    /// As pressing the power button of a machine that is on. What it does depends on its system.
    fn press_button(&self, machine: &str) -> Result<()> {
        Err(Error::new(Code::NotSupported, machine))
    }
    /// As pulling the plug.
    fn cut_power(&self, machine: &str) -> Result<()>;
    /// Takes out the disc with which the machine has configured itself.
    fn eject(&self, machine: &str) -> Result<()>;

    /// Changes the memory of a machine that is on or off, but not saved.
    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()>;

    /// Freezes the machines while it keeps how they are, so that all of them stay in the same moment.
    fn add_point(&self, machines: &[&str], point: &str) -> Result<()>;
    /// Fails if it is already known that some machines cannot go back to a point now. It changes nothing.
    fn check_point(&self, _machines: &[&str], _point: &str) -> Result<()> {
        Ok(())
    }
    /// Stops all the machines before any of them goes back: one that stayed on would notice it and
    /// break its connections. It leaves them as they were, and off or saved.
    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()>;
    fn remove_point(&self, machine: &str, point: &str) -> Result<()>;

    /// Deletes a machine only if its files are inside the folder.
    fn remove_machine(&self, machine: &str, folder: &Path) -> Result<()>;
    fn remove_network(&self, name: &str) -> Result<()>;
    /// Deletes what a lab has that is neither a machine nor a network. `prefix` begins all its names.
    fn remove_rest(&self, _prefix: &str) -> Result<()> {
        Ok(())
    }
    /// The names of everything that begins like this, also of what is neither a machine nor a network.
    fn names(&self, prefix: &str) -> Result<Vec<String>> {
        let found = self.list(prefix)?;
        let machines = found.machines.into_iter().map(|machine| machine.name);
        Ok(machines.chain(found.networks).collect())
    }
    /// Whether what makes the machines of a lab, whose folder it receives, is not even installed. Then
    /// nobody can say that there are none, nor use or delete them.
    fn is_absent(&self, _folder: &Path) -> bool {
        false
    }
    /// Gives back what is paid for although the machines of a lab are off.
    fn rest(&self, _prefix: &str) -> Result<()> {
        Ok(())
    }

    /// Talks to a program of the machine without using its network.
    fn connect(&self, id: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>>;
    /// Command that takes the terminal of the learner to a port of the machine in the same way.
    fn proxy(&self, machine: &str, port: u32) -> String;
    /// Command with which the learner enters, if it is not by that port.
    fn access(&self, _machine: &str) -> Option<String> {
        None
    }
    /// Command that joins what it receives and says with a port of the machine, if the way in does not do it.
    fn reach_port(&self, _machine: &str, _port: u64) -> Option<Command> {
        None
    }
    /// Fails if that command could not work in this machine, because of what its image has.
    fn refuse_without_ports(&self, _machine: &str) -> Result<()> {
        Ok(())
    }
    /// Whether each of its links is a cable, which only has two ends.
    fn has_cables(&self) -> bool {
        false
    }
    /// Whether its machines have a serial port, where what happens before their system starts is seen.
    fn has_console(&self) -> bool {
        false
    }
    /// Opens the serial port of a machine that is on, by its name. Only one can have it open at once,
    /// and reading fails with `TimedOut` or `WouldBlock` when nothing arrives in the time of `wait`.
    fn console(&self, machine: &str, _wait: Duration) -> Result<Box<dyn Stream>> {
        Err(Error::new(Code::NotSupported, machine))
    }

    fn channel(&self) -> Channel {
        Channel::Direct(None)
    }
    /// Time that a machine stays on when it does not hear from the application. The one of the learner
    /// could have lost its power or its connection, and nobody else would turn it off.
    fn lease(&self) -> Option<Duration> {
        None
    }
    /// Without it, the card that goes to the internet asks for its address. It is received by its
    /// hardware address.
    fn outside(&self, _hardware: &str) -> Option<Outside> {
        None
    }
    /// Whether a machine goes on with what it had in its memory. Without that, what was running in it
    /// is lost when it is saved.
    fn keeps_memory(&self) -> bool {
        true
    }
    /// Whether that is also so for a machine that has others inside. Otherwise it is turned off first.
    fn keeps_nested(&self) -> bool {
        true
    }
    /// Whether an exam can leave a machine and come back to it. Without its memory, it has to be enough
    /// with what it has kept.
    fn keeps_work(&self) -> bool {
        self.keeps_memory()
    }
    /// Receives the configuration that a device has now, and the one with which it was going to start, if
    /// it is known. Without its memory, it is all that a point has of it.
    fn keep_configuration(
        &self,
        machine: &str,
        _configuration: &str,
        _saved: Option<&str>,
    ) -> Result<()> {
        Err(Error::new(Code::NotSupported, machine))
    }
    /// The device is about to be turned off, and has to be given the last configuration that was received from it.
    /// If that cannot be done afterwards, it is done before the next time that it starts.
    fn expect_configuration(&self, _machine: &str) -> Result<()> {
        Ok(())
    }
    /// Gives a device that is off the last configuration that was received from it, as if it was new.
    fn give_configuration(&self, machine: &str) -> Result<()> {
        Err(Error::new(Code::NotSupported, machine))
    }
    /// Gives a device that has gone back to a point only what the learner had saved in it by then, if it is
    /// known.
    fn give_saved(&self, _machine: &str, _point: &str) -> Result<()> {
        Ok(())
    }
    /// The account in which there can be labs without machines.
    fn account(&self) -> Option<&dyn Account> {
        None
    }
    /// Whether each hour of a machine costs money.
    fn is_paid(&self) -> bool {
        false
    }
    /// What some machines cost, if they are paid.
    fn cost(&self, _machines: &[Needs]) -> Result<Option<Cost>> {
        Ok(None)
    }
    /// What is left to use for free in its account, if it is known by asking.
    fn balance(&self) -> Result<Option<Value>> {
        Ok(None)
    }
    /// Whether the cards of a machine that has just been turned on lose their connection for a while.
    fn drops_links(&self) -> bool {
        false
    }
    /// Time that a new machine has to answer. Now and then the system of one does not get to the end,
    /// and then it is made again or, if the learner has already worked in it, turned off and on.
    /// Without it, its power is left alone and it is only waited for, as in a cloud.
    fn first_start(&self) -> Option<Duration> {
        let is_here = self.kind() == Kind::Computer && !self.is_remote();
        is_here.then_some(Duration::from_secs(120))
    }
    /// Whether the clock of a machine that goes on where it was is put right by itself.
    fn keeps_clock(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Capacity {
    pub memory_mib: u64,
    pub processors: u64,
    pub disk_mib: u64,
}

/// What a machine takes from its environment.
#[derive(Clone, Debug)]
pub struct Needs<'a> {
    /// The image, as the environment calls it.
    pub image: &'a str,
    pub memory_mib: u64,
    pub processors: u64,
    /// In networks of its lab.
    pub cards: u64,
    pub disk_gib: u64,
    pub extra_disks_gib: Vec<u64>,
}

/// In dollars, before taxes. What goes in and out to the internet is not here, because nobody knows it
/// before.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Cost {
    /// Everything on, for an hour.
    pub on_hour: f64,
    /// What goes on being paid with everything off, for a month.
    pub off_month: f64,
    /// Each GiB that is kept in a point, for a month.
    pub copy_month: f64,
}

impl Cost {
    /// Whether it is not more than another one in anything.
    pub fn is_within(&self, other: &Cost) -> bool {
        // The sums are not exact.
        let is_within = |new: f64, old: f64| new <= old + 1e-9;
        is_within(self.on_hour, other.on_hour)
            && is_within(self.off_month, other.off_month)
            && is_within(self.copy_month, other.copy_month)
    }
}

/// How a machine starts its disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firmware {
    /// UEFI. If the environment looks at signatures, those of its system are known.
    Signed,
    /// UEFI, and nothing that has no signature can be refused.
    Any,
    Bios,
}

pub struct NewMachine<'a> {
    pub name: &'a str,
    /// Name that the machine has for itself.
    pub host: &'a str,
    pub folder: &'a Path,
    /// What its disk has. It is empty without it.
    pub base: Option<&'a Path>,
    /// The disc with which it configures itself, and what it has.
    pub seed: Option<&'a Path>,
    pub files: &'a [(&'static str, String)],
    pub memory_mib: u64,
    /// The most that it can have later, which its computer has to have.
    pub memory_limit_mib: u64,
    pub processors: u64,
    pub disk_gib: u64,
    pub extra_disks_gib: Vec<u64>,
    /// What each of them already has. They are empty without it.
    pub extra_bases: &'a [PathBuf],
    pub cards: Vec<NewCard<'a>>,
    /// Address of the card that goes to the internet and to nothing else, if it has one.
    pub internet: Option<&'a str>,
    pub nested: bool,
    pub firmware: Firmware,
    pub is_windows: bool,
    /// Whether it starts by its networks while its disk cannot. It has no agent, and any system can be
    /// installed in it.
    pub by_network: bool,
}

/// A machine that only exists while a system is installed. It has no card, so what the certification
/// answers cannot reach anything.
pub struct Installer<'a> {
    pub name: &'a str,
    pub folder: &'a Path,
    /// The disc of the learner, which is only read.
    pub disc: &'a Path,
    /// The disc with the answers.
    pub seed: &'a Path,
    pub memory_mib: u64,
    pub processors: u64,
    pub disk_gib: u64,
    pub is_windows: bool,
}

pub struct NewCard<'a> {
    /// Name of its network.
    pub network: &'a str,
    /// As twelve hexadecimal digits.
    pub hardware: &'a str,
    /// With the size of its network. It is empty in a link.
    pub address: &'a str,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Inventory {
    pub machines: Vec<Found>,
    pub networks: Vec<String>,
    /// Labs of which nothing is known, by their identifiers, because what makes them has not answered.
    #[serde(skip)]
    pub silent: Vec<String>,
    /// Why the first one of those has not.
    #[serde(skip)]
    pub problem: Option<Error>,
}

impl Inventory {
    /// Adds what one of those that make them has said of some labs.
    pub fn add(&mut self, labs: Vec<String>, said: Result<Inventory>) {
        let said = said.unwrap_or_else(|error| Inventory {
            silent: labs,
            problem: Some(error),
            ..Inventory::default()
        });
        self.machines.extend(said.machines);
        self.networks.extend(said.networks);
        self.silent.extend(said.silent);
        self.problem = self.problem.take().or(said.problem);
    }

    /// Fails if nothing is known of any of the labs, by how many they are.
    pub fn answered(mut self, labs: usize) -> Result<Self> {
        match self.problem.take_if(|_| self.silent.len() == labs) {
            Some(error) => Err(error),
            None => Ok(self),
        }
    }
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
