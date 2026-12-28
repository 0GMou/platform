//! What the application asks of any provider, done in this server.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;
use standard::certification::list;

use super::hardware::{Hardware, borrowed, bus, installer_disc, outside};
use super::machines::Machine;
use super::points::point_name;
use super::server::{file_name, name, owner, taken, volume};
use super::{
    INSIDE, INSTALLED, LEASE, MIB, NAME, NETWORK, NUMBER, NUMBERS, OUTSIDE, Proxmox, RECORD,
    SHUTDOWN, START, STOP, console,
};
use crate::error::{Code, Error, Result};
use crate::labs::lab::{self, mark, written_hardware};
use crate::labs::provider::{
    Capacity, Channel, Firmware, Found, Installer, Inventory, Key, NewMachine, Outside, Power,
    Provider, Stream,
};
use crate::paths::{random_bytes, write_synced};
use disk::Format;

impl Provider for Proxmox {
    fn name(&self) -> &'static str {
        NAME
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn is_set_up(&self) -> bool {
        self.connections.settings(NAME).is_some()
    }

    fn check(&self) -> Result<()> {
        self.server()?.get("status").map(drop)
    }

    fn first_start(&self) -> Option<Duration> {
        Some(Duration::from_secs(180))
    }

    fn capacity(&self, _: &Path) -> Result<Capacity> {
        let server = self.server()?;
        let facts = server.get("status")?;
        let disk = server.get(&format!("storage/{}/status", name()))?;
        let memory = &facts["memory"];
        let free = memory["available"].as_u64().or(memory["free"].as_u64());
        Ok(Capacity {
            memory_mib: free.unwrap_or(0) / MIB,
            processors: facts["cpuinfo"]["cpus"].as_u64().unwrap_or(1),
            disk_mib: disk["avail"].as_u64().unwrap_or(0) / MIB,
        })
    }

    fn whole_memory(&self) -> Result<u64> {
        let facts = self.server()?.get("status")?;
        Ok(facts["memory"]["total"].as_u64().unwrap_or(0) / MIB)
    }

    fn shows_limit(&self) -> bool {
        true
    }

    fn promised_memory(&self) -> Result<u64> {
        let machines = Self::machines(&*self.server()?, &mark())?.into_iter();
        let on = machines.filter(|machine| matches!(machine.power, Power::On | Power::Moving));
        let left = on.map(|machine| machine.memory_mib.saturating_sub(machine.used_mib));
        Ok(left.sum())
    }

    fn sizes(&self, age: Duration) -> Result<Option<BTreeMap<String, u64>>> {
        // The server looks inside every disk to say it.
        let mut known = self
            .sizes
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if let Some((asked, sizes)) = &*known
            && asked.elapsed() < age
        {
            return Ok(Some(sizes.clone()));
        }
        let server = self.server()?;
        let disks = server.contents("images")?;
        let mut sizes = BTreeMap::new();
        for machine in Self::machines(&server, "")? {
            let own = disks
                .iter()
                .filter(|disk| owner(disk) == Some(machine.number));
            sizes.insert(machine.name, own.map(taken).sum());
        }
        *known = Some((Instant::now(), sizes.clone()));
        Ok(Some(sizes))
    }

    fn image_size(&self, base: &Path) -> Result<Option<u64>> {
        let file = fs::read_to_string(base)?;
        if file.starts_with(INSTALLED) {
            let sizes = self.sizes(Duration::ZERO)?.unwrap_or_default();
            return Ok(sizes.get(&file).copied());
        }
        let files = self.server()?.contents("import")?;
        let is_it = |one: &&Value| file_name(one) == Some(file.as_str());
        Ok(files.iter().find(is_it).map(taken))
    }

    fn format(&self) -> Format {
        Format::Qcow2
    }

    fn import(
        &self,
        disk: &Path,
        target: &Path,
        say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let server = self.server()?;
        let image = target.file_name().unwrap_or_default().to_string_lossy();
        // The disk of an installed system is already there.
        let file = match disk.extension().is_some_and(|kind| kind == NUMBER) {
            true => Self::keep_installed(&server, disk, &image)?,
            false => {
                let file = format!("{image}.qcow2");
                let size = fs::metadata(disk)?.len();
                server.upload("import", &file, disk, |done| say(done, size))?;
                file
            }
        };
        // The image stays in the server. This only says which one it is.
        let target = target.with_extension(RECORD);
        write_synced(&target, file.as_bytes())?;
        Ok(target)
    }

    fn has(&self, base: &Path) -> Result<bool> {
        let file = fs::read_to_string(base)?;
        let server = self.server()?;
        match file.starts_with(INSTALLED) {
            true => Ok(Self::installed(&server, &file)?.is_some()),
            false => Ok(server.files("import")?.contains(&file)),
        }
    }

    fn forget(&self, base: &Path) -> Result<()> {
        let file = fs::read_to_string(base)?;
        let server = self.server()?;
        if file.starts_with(INSTALLED) {
            let machine = Self::installed(&server, &file)?;
            return machine.map_or(Ok(()), |machine| Self::destroy(&server, &machine));
        }
        match server.files("import")?.contains(&file) {
            true => server.remove_file("import", &file),
            false => Ok(()),
        }
    }

    fn check_internet(&self) -> Result<()> {
        // It was prepared with the rest.
        Ok(())
    }

    /// A network is only a number that its machines share, so there is nothing to make in the server
    /// and nothing that could be left in it.
    fn create_network(&self, name: &str, _: &str) -> Result<()> {
        let _turn = self
            .turn
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let used = self.used_numbers(&*self.server()?)?;
        let free: Vec<u32> = NUMBERS.filter(|number| !used.contains(number)).collect();
        let chosen = u32::from_le_bytes(random_bytes()) as usize % free.len().max(1);
        let number = free.get(chosen).ok_or(Code::NetworkInUse)?;
        let file = lab::folder_of(&self.labs, name)?.join(format!("{name}.{NETWORK}"));
        Ok(write_synced(&file, number.to_string().as_bytes())?)
    }

    fn create_machine(&self, new: &NewMachine) -> Result<String> {
        let server = self.server()?;
        let storage = name();
        let disk = match new.base {
            Some(base) => {
                let base = Self::base(&server, base)?;
                format!("{storage}:0,import-from={base},format=qcow2,discard=on")
            }
            None => format!("{storage}:{},format=qcow2,discard=on", new.disk_gib),
        };
        let common = Hardware {
            name: new.name,
            is_windows: new.is_windows,
            has_bios: new.firmware == Firmware::Bios,
            is_nested: new.nested,
            processors: new.processors,
            memory_mib: new.memory_mib,
            memory_limit_mib: new.memory_limit_mib,
        };
        let (bus, card_kind, agent) = match new.is_windows {
            // It talks with the application by a serial port.
            true => (bus(true), "e1000e", "enabled=1,type=isa"),
            false => (bus(false), "virtio", "enabled=1"),
        };
        let mut fields = common.fields();
        fields.extend([(format!("{bus}0"), disk)]);
        if let Some(seed) = new.seed {
            let disc = format!("{}.iso", new.name);
            server.upload("iso", &disc, seed, |_| Ok(()))?;
            let drive = format!("{},media=cdrom", volume("iso", &disc));
            fields.push(("ide2".into(), drive));
        }
        let mut start = vec![format!("{bus}0")];
        if new.by_network {
            start.extend((0..new.cards.len()).map(|index| format!("net{index}")));
        } else {
            // Without it, the server presses the power button.
            fields.push(("agent".into(), agent.into()));
        }
        fields.push(("boot".into(), format!("order={}", start.join(";"))));
        for (index, size) in new.extra_disks_gib.iter().enumerate() {
            let disk = format!("{storage}:{size},format=qcow2,discard=on");
            fields.push((format!("{bus}{}", index + 1), disk));
        }
        let mut cards = Vec::new();
        for card in &new.cards {
            let file = new.folder.join(format!("{}.{NETWORK}", card.network));
            let number = fs::read_to_string(file)?;
            let address = written_hardware(card.hardware);
            cards.push(format!(
                "{card_kind}={address},bridge={INSIDE},tag={number}"
            ));
        }
        cards.extend(new.internet.map(|address| {
            let address = written_hardware(address);
            format!("{card_kind}={address},bridge={OUTSIDE},link_down=1")
        }));
        for (index, card) in cards.into_iter().enumerate() {
            fields.push((format!("net{index}"), card));
        }
        let record = new.folder.join(format!("{}.{NUMBER}", new.name));
        let number = self.make(&server, &record, &borrowed(&fields))?;
        let machine = Self::find(&server, new.name)?;
        Self::grow(&server, &machine, new.disk_gib)?;
        Ok(number.to_string())
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        let server = self.server()?;
        let machines = Self::machines(&server, prefix)?.into_iter();
        let machines = machines.map(|machine| Found {
            id: machine.number.to_string(),
            name: machine.name,
            power: machine.power,
            memory_mib: machine.memory_mib,
            points: Vec::new(),
        });
        Ok(Inventory {
            machines: machines.collect(),
            networks: Vec::new(),
            silent: Vec::new(),
        })
    }

    fn start(&self, machines: &[&str], internet: bool) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, machines)?;
        let (saved, others): (Vec<_>, Vec<_>) = machines
            .iter()
            .cloned()
            .partition(|machine| machine.power == Power::Saved);
        // A saved one does not admit changes until it is on. What was cut stayed so when it was saved.
        for machine in &others {
            Self::connect_outside(&server, machine, internet)?;
        }
        let is_frozen = |machine: &Machine| machine.power == Power::Moving;
        let off: Vec<_> = others.into_iter().filter(|one| !is_frozen(one)).collect();
        Self::run_all(&server, &off, START, &[])?;
        Self::go_on(&server, &machines)?;
        for machine in &saved {
            Self::connect_outside(&server, machine, internet)?;
        }
        Ok(())
    }

    fn cut_internet(&self, machines: &[&str]) -> Result<()> {
        let server = self.server()?;
        for machine in Self::find_all(&server, machines)? {
            Self::connect_outside(&server, &machine, false)?;
        }
        Ok(())
    }

    fn save(&self, machines: &[&str]) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, machines)?;
        let on = |machine: &Machine| matches!(machine.power, Power::On | Power::Moving);
        let machines: Vec<_> = machines.into_iter().filter(on).collect();
        Self::save_all(&server, &machines)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, &[machine])?;
        if machines[0].power == Power::Saved {
            // What it had in its memory is only forgotten when it goes on.
            Self::run_all(&server, &machines, START, &[])?;
        }
        Self::run_all(&server, &machines, STOP, &[])
    }

    /// QEMU does not promise that a processor goes on well where it was if it had machines inside.
    fn keeps_nested(&self) -> bool {
        false
    }

    fn has_network_start(&self) -> bool {
        true
    }

    fn press_button(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, &[machine])?;
        Self::run_all(&server, &machines, SHUTDOWN, &[("timeout", "15")])
    }

    fn eject(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let machine = Self::find(&server, machine)?;
        Self::configure(&server, &machine, &[("ide2", "none,media=cdrom")])?;
        server.remove_file("iso", &format!("{}.iso", machine.name))
    }

    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()> {
        let server = self.server()?;
        let machine = Self::find(&server, machine)?;
        let memory = memory_mib.to_string();
        Self::configure(&server, &machine, &[("balloon", &memory)])
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let server = self.server()?;
        let machines = Self::find_all(&server, machines)?;
        let (off, on): (Vec<_>, Vec<_>) = machines
            .iter()
            .cloned()
            .partition(|machine| machine.power == Power::Off);
        Self::awake(&server, &machines, || {
            let point = point_name(point);
            let fields = [("snapname", point.as_str()), ("vmstate", "1")];
            if on.len() < 2 {
                return Self::run_all(&server, &machines, "snapshot", &fields);
            }
            Self::run_all(&server, &off, "snapshot", &fields)?;
            Self::add_common_point(&server, &on, &fields)
        })
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let server = self.server()?;
        for name in machines {
            if Self::find(&server, name)?.power != Power::Off {
                self.cut_power(name)?;
            }
        }
        let machines = Self::find_all(&server, machines)?;
        let path = format!("snapshot/{}/rollback", point_name(point));
        Self::run_all(&server, &machines, &path, &[])?;
        // Those that were on go on by themselves. They wait until all of them are asked to.
        let on = |machine: &Machine| machine.power == Power::On;
        let names: Vec<_> = machines.iter().map(|one| one.name.as_str()).collect();
        let machines = Self::find_all(&server, &names)?;
        let on: Vec<_> = machines.into_iter().filter(on).collect();
        Self::run_all(&server, &on, "status/suspend", &[])
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        let server = self.server()?;
        let machine = Self::find(&server, machine)?;
        let known = server.get(&machine.path("snapshot"))?;
        let point = point_name(point);
        if !list(&known).iter().any(|known| known["name"] == point) {
            return Ok(());
        }
        let path = machine.path(&format!("snapshot/{point}"));
        Self::awake(&server, &[machine], || server.run("DELETE", &path, &[]))
    }

    fn remove_machine(&self, machine: &str, folder: &Path) -> Result<()> {
        let server = self.server()?;
        let disc = format!("{machine}.iso");
        // The application could have ended without knowing that the server was still making it. Until
        // that ends, the key does not even see it.
        let written = fs::read_to_string(folder.join(format!("{machine}.{NUMBER}")));
        if let Some(number) = written.ok().and_then(|number| number.parse().ok()) {
            Self::settle(&server, &[number])?;
        }
        for found in Self::machines(&server, machine)? {
            if found.name != machine {
                continue;
            }
            if Self::settle(&server, &[found.number])? {
                return self.remove_machine(machine, folder);
            }
            if found.is_locked {
                Self::ask_to_stop(&server, &found)?;
            } else if matches!(found.power, Power::On | Power::Moving) {
                let _ = server.run("POST", &found.path(STOP), &[]);
            }
            Self::destroy(&server, &found)?;
        }
        let kept = server.files("iso")?;
        let discs = [disc, installer_disc(machine)].into_iter();
        discs
            .filter(|disc| kept.contains(disc))
            .try_for_each(|disc| server.remove_file("iso", &disc))
    }

    fn remove_network(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn names(&self, prefix: &str) -> Result<Vec<String>> {
        let server = self.server()?;
        let discs = server.files("iso")?.into_iter();
        let discs = discs.filter_map(|disc| Some(disc.strip_suffix(".iso")?.to_string()));
        let discs = discs.filter(|disc| disc.starts_with(prefix));
        let machines = Self::machines(&server, prefix)?.into_iter();
        Ok(machines
            .map(|machine| machine.name)
            .chain(discs)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect())
    }

    fn connect(&self, id: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>> {
        Ok(Box::new(Self::line(self.server()?, id, port, wait)?))
    }

    fn proxy(&self, machine: &str, port: u32) -> String {
        crate::labs::enter_command(&self.program, &self.root, NAME, machine, port)
    }

    fn create_installer(
        &self,
        new: &Installer,
        say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let server = self.server()?;
        let (disc, answers) = (installer_disc(new.name), format!("{}.iso", new.name));
        let size = fs::metadata(new.disc)?.len();
        server.upload("iso", &disc, new.disc, |done| say(done, size))?;
        server.upload("iso", &answers, new.seed, |_| Ok(()))?;

        let common = Hardware {
            name: new.name,
            is_windows: new.is_windows,
            has_bios: false,
            is_nested: false,
            processors: new.processors,
            memory_mib: new.memory_mib,
            memory_limit_mib: new.memory_mib,
        };
        let disk = format!("{}0", bus(new.is_windows));
        let mut fields = common.fields();
        // While its disk is empty, it starts from the disc.
        fields.push(("boot".into(), format!("order={disk};ide0")));
        let content = format!("{}:{},format=qcow2,discard=on", name(), new.disk_gib);
        fields.push((disk, content));
        for (place, disc) in [("ide0", disc), ("ide2", answers)] {
            let content = format!("{},media=cdrom", volume("iso", &disc));
            fields.push((place.into(), content));
        }
        // Whoever imports it knows by this which machine has the disk.
        let record = new.folder.join(format!("{}.{NUMBER}", new.name));
        self.make(&server, &record, &borrowed(&fields))?;
        Ok(record)
    }

    fn runs_windows(&self) -> bool {
        true
    }

    fn resizes_windows(&self) -> bool {
        false
    }

    fn has_nosy_firmware(&self) -> bool {
        true
    }

    fn press(&self, machine: &str, key: Key) -> Result<()> {
        let key = match key {
            Key::Enter => "ret",
            Key::Up => "up",
        };
        let server = self.server()?;
        let machine = Self::find(&server, machine)?;
        server.run("PUT", &machine.path("sendkey"), &[("key", key)])
    }

    fn has_screens(&self) -> bool {
        true
    }

    /// In its own page, because the key of the application cannot be given to another program.
    fn show_screen(&self, machine: &str) -> Result<()> {
        let server = self.server()?;
        let found = Self::find(&server, machine)?;
        crate::system::open(&server.screen(found.number, machine)).map_err(Error::from)
    }

    fn has_console(&self) -> bool {
        true
    }

    fn console(&self, machine: &str, wait: Duration) -> Result<Box<dyn Stream>> {
        let server = self.server()?;
        let found = Self::find(&server, machine)?;
        if found.power != Power::On {
            // The server would only say it inside the conversation.
            return Err(Error::new(Code::NoAnswer, machine));
        }
        let path = format!("qemu/{}", found.number);
        Ok(Box::new(console::Console::open(server, &path, wait)?))
    }

    fn channel(&self) -> Channel {
        Channel::Line
    }

    fn lease(&self) -> Option<Duration> {
        Some(LEASE)
    }

    fn outside(&self, hardware: &str) -> Option<Outside> {
        Some(Outside {
            address: outside(hardware),
            size: 16,
            router: [172, 29, 0, 1],
            // Its own network does not lead to that of the learner, not even for the names.
            names: [[9, 9, 9, 9], [1, 1, 1, 1]],
        })
    }

    fn keeps_clock(&self) -> bool {
        false
    }
}
