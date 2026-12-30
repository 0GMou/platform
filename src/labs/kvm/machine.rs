//! The record of each machine, next to its disks, and the order that turns it on. QEMU has no list of
//! machines: one exists while its record does, and is on while its process lives.

use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::firmware::File;
use super::programs;
use crate::error::Result;
use crate::labs::lab::written_hardware;
use crate::paths::write_whole;

const RECORD: &str = "machine";
/// The number of its process.
pub const NUMBER: &str = "pid";

/// The sockets of its serial ports, that of its console and the one for the agent of QEMU, and that of its
/// screen.
pub const SERIAL: &str = "serial";
pub const LINE: &str = "line";
pub const SCREEN: &str = "screen";
/// Its first disk, as QEMU calls it, which is also the one that keeps what it has in its memory.
pub const MEMORY: &str = "disk";

/// Most disks and discs of each controller for Windows.
const PLACES: usize = 6;

/// Name of the memory that is kept when a machine is saved, among its points.
pub const SAVED: &str = "saved";

/// Addresses of the network with which a machine goes to the internet, which is only its own.
pub const OUTSIDE: Outside = Outside {
    network: "172.29.0.0/24",
    router: [172, 29, 0, 2],
    names: [172, 29, 0, 3],
};

pub struct Outside {
    pub network: &'static str,
    pub router: [u8; 4],
    pub names: [u8; 4],
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Machine {
    pub name: String,
    /// Number of the machine in the internal channel.
    pub number: u32,
    /// Exact model of the computer, so that a new version of QEMU does not change it.
    pub model: String,
    /// Its UEFI. Without it, it starts with the BIOS of QEMU.
    pub firmware: Option<File>,
    pub memory_mib: u64,
    /// The memory that its system believes it has. The balloon keeps what it should not use.
    pub memory_limit_mib: u64,
    pub processors: u64,
    pub nested: bool,
    pub extra_disks: usize,
    pub cards: Vec<Card>,
    /// Address of the card that goes to the internet.
    pub internet: Option<String>,
    /// Disc with which it configures itself.
    pub disc: Option<PathBuf>,
    /// Disc from which its system is installed.
    #[serde(default)]
    pub installer: Option<PathBuf>,
    pub points: Vec<Point>,
    /// Moment in which it has to go on. Without it, a machine without a process is off.
    pub resume: Option<String>,
    /// Moments that nothing needs, and are still in the disks.
    pub stale: Vec<String>,
    /// It is stopped for a moment while something is kept.
    pub frozen: bool,
    /// It has a serial port. Those made before 1.0 do not, and could not go on where they were if they
    /// had it.
    #[serde(default)]
    pub serial: bool,
    /// Its system is Windows, which does not know the devices that only exist in virtual machines.
    #[serde(default)]
    pub windows: bool,
    /// It starts by its networks while its disk cannot.
    #[serde(default)]
    pub by_network: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Card {
    pub network: String,
    pub hardware: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Point {
    pub name: String,
    /// Without it, the machine was off.
    pub has_memory: bool,
    /// What it had then, with which it goes on. Those made before do not say it.
    #[serde(default)]
    pub memory_mib: Option<u64>,
}

/// Every record of a folder.
pub fn all(folder: &Path) -> Vec<Machine> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let records = files.map(|file| file.path());
    let records = records.filter(|path| path.extension().is_some_and(|kind| kind == RECORD));
    let read = |path: PathBuf| serde_json::from_slice(&fs::read(path).ok()?).ok();
    let mut machines: Vec<Machine> = records.filter_map(read).collect();
    machines.sort_by(|one, other| one.name.cmp(&other.name));
    machines
}

/// Name of the socket of a network, in the folder of the lab.
pub fn network_socket(network: &str) -> String {
    format!("net-{network}")
}

pub fn written(address: [u8; 4]) -> String {
    std::net::Ipv4Addr::from(address).to_string()
}

impl Machine {
    pub fn read(folder: &Path, name: &str) -> io::Result<Self> {
        let content = fs::read(folder.join(format!("{name}.{RECORD}")))?;
        Ok(serde_json::from_slice(&content)?)
    }

    pub fn save(&self, folder: &Path) -> Result<()> {
        let path = folder.join(self.file(RECORD));
        Ok(write_whole(&path, &serde_json::to_vec_pretty(self)?)?)
    }

    /// Its files start with its name and a dot, which no name has.
    pub fn file(&self, kind: &str) -> String {
        format!("{}.{kind}", self.name)
    }

    /// The disks that it writes, with the name that each one has inside QEMU.
    pub fn disks(&self) -> Vec<(String, String)> {
        let extra = (1..=self.extra_disks).map(|number| format!("extra{number}"));
        let names = [MEMORY.to_string()].into_iter().chain(extra);
        let settings = self.firmware.is_some().then(|| "settings".to_string());
        let names = names.chain(settings);
        names
            .map(|name| {
                let file = self.file(&format!("{name}.qcow2"));
                (name, file)
            })
            .collect()
    }

    /// The arguments of QEMU. It starts stopped, and the sockets are relative to the folder, because
    /// their paths cannot be long.
    pub fn arguments(&self, folder: &Path) -> Vec<String> {
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let mut arguments: Vec<String> = Vec::new();
        let mut add = |option: &str, value: String| {
            arguments.extend([format!("-{option}"), value]);
        };
        let block = |name: &str, format: &str, path: String, is_read: bool| {
            let discard = if is_read { "ignore" } else { "unmap" };
            json!({
                "driver": format,
                "node-name": name,
                "read-only": is_read,
                "discard": discard,
                "file": { "driver": "file", "filename": path, "discard": discard },
            })
            .to_string()
        };
        add("name", self.name.clone());
        add(
            "machine",
            match self.firmware {
                Some(_) => format!("{},accel=kvm,pflash0=firmware,pflash1=settings", self.model),
                None => format!("{},accel=kvm", self.model),
            },
        );
        let nested = if self.nested { "" } else { ",vmx=off,svm=off" };
        // Windows expects them from any hypervisor, and is much slower without them.
        let helps = match self.windows {
            true => {
                ",hv-relaxed=on,hv-vapic=on,hv-spinlocks=0x1fff,hv-vpindex=on,hv-runtime=on,\
                 hv-synic=on,hv-time=on,hv-stimer=on"
            }
            false => "",
        };
        add("cpu", format!("host{nested}{helps}"));
        add("smp", self.processors.to_string());
        add("m", self.memory_limit_mib.to_string());
        add("rtc", "base=utc".into());
        add("display", "none".into());
        if let Some(firmware) = &self.firmware {
            add(
                "blockdev",
                block("firmware", &firmware.format, text(&firmware.path), true),
            );
        }
        // The discs go in the last places, which do not change with the disks.
        let discs = self.extra_disks + 1;
        match self.windows {
            true => {
                for number in 0..(discs + 2).div_ceil(PLACES) {
                    add("device", format!("ich9-ahci,id=sata{number}"));
                }
            }
            false => add("device", "virtio-scsi-pci,id=scsi".into()),
        }
        let place = |kind: &str, number: usize, other: usize| match self.windows {
            true => format!("ide-{kind},bus=sata{}.{}", number / PLACES, number % PLACES),
            false => format!("scsi-{kind},bus=scsi.0,scsi-id={other}"),
        };
        for (index, (name, file)) in self.disks().into_iter().enumerate() {
            add(
                "blockdev",
                block(&name, "qcow2", text(&folder.join(file)), false),
            );
            if name != "settings" {
                let first = if index == 0 { ",bootindex=1" } else { "" };
                let place = place("hd", index, index);
                add("device", format!("{place},drive={name}{first}"));
            }
        }
        // The drive is always there, so that the machine does not change when the disc is taken out.
        let mut drive = format!("{},id=drive", place("cd", discs, 100));
        if let Some(disc) = &self.disc {
            add("blockdev", block("disc", "raw", text(disc), true));
            drive.push_str(",drive=disc");
        }
        add("device", drive);
        if let Some(installer) = &self.installer {
            // It starts from it because its disk has nothing yet. The firmware does not look further than 31.
            add("blockdev", block("installer", "raw", text(installer), true));
            let place = place("cd", discs + 1, 30);
            add("device", format!("{place},drive=installer,bootindex=2"));
        }
        let wire = |name: &str, socket: String| {
            json!({
                "type": "stream",
                "id": name,
                "server": false,
                "addr": { "type": "unix", "path": socket },
            })
            .to_string()
        };
        let kind = if self.windows {
            "e1000e"
        } else {
            "virtio-net-pci"
        };
        for (index, card) in self.cards.iter().enumerate() {
            let name = format!("card{index}");
            add("netdev", wire(&name, network_socket(&card.network)));
            let hardware = written_hardware(&card.hardware);
            let mut device = format!("{kind},id=nic{index},netdev={name},mac={hardware},romfile=");
            if self.by_network {
                // The firmware does it, after trying with the disk.
                device.push_str(&format!(",bootindex={}", index + 2));
            }
            add("device", device);
        }
        if let Some(address) = &self.internet {
            // What goes out passes first through the process that carries the networks, which decides
            // whether it can.
            add("netdev", wire("internet", self.file("in")));
            let hardware = written_hardware(address);
            let device = format!("{kind},id=outside,netdev=internet,mac={hardware},romfile=");
            add("device", device);
            add("netdev", wire("allowed", self.file("out")));
            add(
                "netdev",
                format!(
                    "user,id=nat,ipv6=off,net={},host={},dns={}",
                    OUTSIDE.network,
                    written(OUTSIDE.router),
                    written(OUTSIDE.names)
                ),
            );
            for (index, end) in ["allowed", "nat"].iter().enumerate() {
                add(
                    "netdev",
                    format!("hubport,id=end{index},hubid=0,netdev={end}"),
                );
            }
        }
        if self.windows || self.firmware.is_none() {
            // Neither Windows nor what starts with BIOS gets to the end without a screen.
            add("device", "VGA".into());
        }
        if self.windows {
            add("vnc", format!("unix:{}", self.file(SCREEN)));
            // A mouse that is where the learner has theirs.
            add("device", "qemu-xhci".into());
            add("device", "usb-tablet".into());
        } else {
            add(
                "device",
                format!("vhost-vsock-pci,guest-cid={}", self.number),
            );
            add(
                "device",
                "virtio-balloon-pci,id=balloon,free-page-reporting=on".into(),
            );
            add("device", "virtio-rng-pci".into());
        }
        add(
            "chardev",
            format!(
                "socket,id=control,path={},server=on,wait=off",
                self.file("qmp")
            ),
        );
        add("mon", "chardev=control,mode=control".into());
        let ports = [(SERIAL, self.serial), (LINE, self.windows)].into_iter();
        for (index, (name, _)) in ports.enumerate().filter(|(_, (_, has))| *has) {
            let socket = self.file(name);
            add(
                "chardev",
                format!("socket,id={name},path={socket},server=on,wait=off"),
            );
            // The firmware takes as keys what the first two ports of a computer receive, and the menu of the
            // start of Windows would open. The third one has the interruption of the second.
            let place = ["", ",index=2,irq=3"][index];
            add("device", format!("isa-serial,chardev={name}{place}"));
        }
        add(
            "sandbox",
            "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny".into(),
        );
        for option in ["-nodefaults", "-no-user-config", "-S"] {
            arguments.push(option.into());
        }
        arguments
    }

    /// What an order about the points of a machine that is on needs to know.
    pub fn moment(&self, tag: &str) -> Value {
        let disks: Vec<_> = self.disks().into_iter().map(|(name, _)| name).collect();
        json!({ "tag": tag, "vmstate": MEMORY, "devices": disks })
    }

    /// Number of its process, if it lives.
    pub fn process(&self, folder: &Path) -> Option<i32> {
        let process = self.number(folder)?;
        let order = fs::read(format!("/proc/{process}/cmdline")).ok()?;
        // The number could now belong to any other program.
        let mut words = order.split(|byte| *byte == 0);
        words
            .any(|word| word == self.name.as_bytes())
            .then_some(process)
    }

    /// Whether its process has ended, but its memory is not free yet.
    pub fn is_leaving(&self, folder: &Path) -> bool {
        self.number(folder).is_some_and(programs::is_leaving)
    }

    /// The number that its process has, or had.
    fn number(&self, folder: &Path) -> Option<i32> {
        let written = fs::read_to_string(folder.join(self.file(NUMBER))).ok()?;
        written.trim().parse().ok()
    }

    /// MiB that its process has of the memory of this computer.
    pub fn resident_mib(process: i32) -> u64 {
        let facts = fs::read_to_string(format!("/proc/{process}/status")).unwrap_or_default();
        let mut lines = facts.lines();
        let own = lines.find_map(|line| line.strip_prefix("VmRSS:"));
        let own = own.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
        own.unwrap_or(0) / 1024
    }

    pub fn remove_files(&self, folder: &Path) -> io::Result<()> {
        let start = self.file("");
        let record = self.file(RECORD);
        for entry in fs::read_dir(folder)?.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(&start) && *name != *record {
                fs::remove_file(entry.path())?;
            }
        }
        // The last one, so that what is left can still be deleted.
        fs::remove_file(folder.join(record))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::labs::kvm::{EMULATOR, Kvm, PATIENCE, PAUSE};
    use crate::labs::provider::{Power, Provider};
    use crate::paths::{Paths, unique};

    fn machine() -> Machine {
        Machine {
            name: "lab-web".into(),
            number: 7,
            model: "pc-q35-8.2".into(),
            firmware: Some(File {
                path: "/firmware.fd".into(),
                format: "raw".into(),
            }),
            memory_mib: 512,
            memory_limit_mib: 1024,
            processors: 1,
            nested: false,
            extra_disks: 1,
            cards: vec![Card {
                network: "lab-office".into(),
                hardware: "02AABBCCDDEE".into(),
            }],
            internet: None,
            installer: None,
            disc: Some("/a, strange \"folder\"/web.iso".into()),
            points: Vec::new(),
            resume: None,
            stale: Vec::new(),
            frozen: false,
            serial: true,
            windows: false,
            by_network: false,
        }
    }

    /// A process that ends loses its order at once, and gives back its memory later.
    #[test]
    fn a_machine_is_off_when_it_gives_back_its_memory() {
        let root = std::env::temp_dir().join(unique());
        let paths = Paths::create(&root).unwrap();
        let folder = paths.labs.join("lab");
        fs::create_dir(&folder).unwrap();
        let machine = machine();
        machine.save(&folder).unwrap();
        let kvm = Kvm::with_program(&paths, PathBuf::new());
        let power = || kvm.list(&machine.name).unwrap().machines[0].power;
        assert_eq!(power(), Power::Off);
        // One without an order, which ends when nobody writes to it.
        let program = root.join(EMULATOR);
        std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        let mut process = Command::new(&program)
            .arg0("")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        fs::write(folder.join(machine.file(NUMBER)), process.id().to_string()).unwrap();
        // It has its name a little after it starts.
        let start = Instant::now();
        while power() != Power::Moving {
            assert!(start.elapsed() < PATIENCE);
            thread::sleep(PAUSE);
        }
        let input = process.stdin.take();
        let time = Duration::from_millis(300);
        let start = Instant::now();
        thread::spawn(move || {
            thread::sleep(time);
            drop(input);
        });
        Kvm::end(&folder, &machine).unwrap();
        // Nobody has asked yet how it ended, and that does not matter.
        assert!(start.elapsed() >= time && process.try_wait().unwrap().is_some());
        assert_eq!(power(), Power::Off);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_machine_is_the_same_without_its_disc() {
        let mut machine = machine();
        let devices = |machine: &Machine| {
            let arguments = machine.arguments(Path::new("/labs/a"));
            let pairs = arguments.windows(2).filter(|pair| pair[0] == "-device");
            let devices = pairs.map(|pair| pair[1].replace(",drive=disc", ""));
            devices.collect::<Vec<_>>()
        };
        let with = devices(&machine);
        machine.disc = None;
        assert_eq!(devices(&machine), with);
        assert!(
            with.iter()
                .any(|device| device.contains("mac=02:aa:bb:cc:dd:ee"))
        );
    }

    #[test]
    fn with_bios_there_is_nothing_of_the_other_firmware() {
        let mut machine = machine();
        let has = |machine: &Machine, text: &str| {
            let arguments = machine.arguments(Path::new("/labs/a"));
            arguments.iter().any(|argument| argument.contains(text))
        };
        assert!(has(&machine, "pflash") && has(&machine, "web.settings.qcow2"));
        assert!(!has(&machine, "VGA"));
        machine.firmware = None;
        assert!(has(&machine, "VGA") && !has(&machine, "vnc"));
        assert!(!has(&machine, "firmware") && !has(&machine, "settings"));
        assert_eq!(machine.disks().len(), 2);
    }

    #[test]
    fn windows_only_has_what_it_knows() {
        let mut machine = machine();
        machine.windows = true;
        machine.extra_disks = 5;
        machine.installer = Some("/windows.iso".into());
        let arguments = machine.arguments(Path::new("/labs/a"));
        assert!(!arguments.iter().any(|argument| argument.contains("virtio")));
        let has = |text: &str| arguments.iter().any(|argument| argument.contains(text));
        // The firmware does not know the port of the agent.
        let ports = arguments.iter().filter(|one| one.starts_with("isa-serial"));
        let ports: Vec<_> = ports.collect();
        assert_eq!(
            ports,
            [
                "isa-serial,chardev=serial",
                "isa-serial,chardev=line,index=2,irq=3"
            ]
        );
        // Each one in its place, with the discs after the disks.
        for place in [
            "ide-hd,bus=sata0.0,drive=disk,bootindex=1",
            "ide-hd,bus=sata0.5,drive=extra5",
            "ide-cd,bus=sata1.0,id=drive,drive=disc",
            "ide-cd,bus=sata1.1,drive=installer,bootindex=2",
        ] {
            assert!(has(place), "{place}: {arguments:?}");
        }
    }

    #[test]
    fn a_path_cannot_add_options() {
        let arguments = machine().arguments(Path::new("/labs/one,two"));
        let blocks = arguments.windows(2).filter(|pair| pair[0] == "-blockdev");
        let blocks: Vec<Value> = blocks
            .map(|pair| serde_json::from_str(&pair[1]).unwrap())
            .collect();
        let of = |name: &str| {
            let found = blocks.iter().find(|block| block["node-name"] == name);
            found.unwrap()["file"]["filename"].clone()
        };
        assert_eq!(of("disc"), "/a, strange \"folder\"/web.iso");
        assert_eq!(of("disk"), "/labs/one,two/lab-web.disk.qcow2");
        assert_eq!(of("extra1"), "/labs/one,two/lab-web.extra1.qcow2");
    }

    #[test]
    fn deleting_a_machine_leaves_the_others() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        fs::create_dir(&folder).unwrap();
        let machine = machine();
        machine.save(&folder).unwrap();
        for name in [
            "lab-web.disk.qcow2",
            "lab-web-two.disk.qcow2",
            "net-lab-web",
        ] {
            fs::write(folder.join(name), "").unwrap();
        }
        assert_eq!(all(&folder).len(), 1);
        machine.remove_files(&folder).unwrap();
        let mut left: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["lab-web-two.disk.qcow2", "net-lab-web"]);
        fs::remove_dir_all(folder).unwrap();
    }
}
