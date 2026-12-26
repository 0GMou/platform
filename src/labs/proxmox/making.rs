//! Making machines and networks, with numbers that nobody else uses.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use super::hardware::system_disk;
use super::machines::{Machine, size_mib};
use super::server::{Server, name, volume};
use super::{INSTALLED, NETWORK, Proxmox, server};
use crate::error::{Code, Error, Result};
use crate::labs::lab::mark;
use crate::paths::write_synced;

/// Name of the machine that keeps an installed system. The server only makes new machines from its disk,
/// so it is never deleted nor turned on. It does not begin as those of the labs, which are not to be kept.
fn installed_name(image: &str) -> String {
    format!("{INSTALLED}{}-{}", name(), &image[..image.len().min(16)])
}

impl Proxmox {
    /// Numbers of the networks that are being used, or are going to be.
    pub(super) fn used_numbers(&self, server: &Server) -> Result<BTreeSet<u32>> {
        let mut used = BTreeSet::new();
        for lab in fs::read_dir(&self.labs)?.flatten() {
            for file in fs::read_dir(lab.path()).into_iter().flatten().flatten() {
                if file.path().extension().is_some_and(|kind| kind == NETWORK) {
                    let written = fs::read_to_string(file.path()).unwrap_or_default();
                    used.extend(written.parse::<u32>());
                }
            }
        }
        // Another computer can have labs in the same server.
        for machine in Self::machines(server, &mark())? {
            let Some(settings) = Self::settings_if_any(server, &machine)? else {
                continue;
            };
            let cards = settings.as_object().into_iter().flatten();
            let parts = cards
                .filter(|(name, _)| name.starts_with("net"))
                .flat_map(|(_, card)| card.as_str().unwrap_or_default().split(','));
            used.extend(parts.filter_map(|part| part.strip_prefix("tag=")?.parse::<u32>().ok()));
        }
        Ok(used)
    }

    /// The first number that nothing has.
    fn next_number(server: &Server) -> Result<String> {
        Ok(match server.get("/cluster/nextid")? {
            Value::String(number) => number,
            number => number.to_string(),
        })
    }

    /// Makes a machine with a number that nothing else has.
    pub(super) fn make(
        &self,
        server: &Server,
        record: &Path,
        fields: server::Fields,
    ) -> Result<u64> {
        let _turn = self
            .turn
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let mut tries = 0;
        loop {
            let number = Self::next_number(server)?;
            // Written before it exists, there is always a way to find it.
            write_synced(record, number.as_bytes())?;
            let own = [&[("vmid", number.as_str())], fields].concat();
            tries += 1;
            match server.run("POST", "qemu", &own) {
                Ok(()) => return Ok(number.parse().unwrap_or(0)),
                // Someone else has taken it in the meantime.
                Err(error) if error.detail.contains("already exists") && tries < 10 => {}
                // The key has no permission over a machine that is not of the labs yet.
                Err(error)
                    if error.code == Code::NoProxmoxPermission
                        && tries < 10
                        && Self::next_number(server)? != number => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Makes the system disk as large as asked, if it was not.
    pub(super) fn grow(server: &Server, machine: &Machine, disk_gib: u64) -> Result<()> {
        let settings = Self::settings(server, machine)?;
        let (name, disk) = system_disk(&settings).unwrap_or_default();
        let size = disk.split(',').find_map(|part| part.strip_prefix("size="));
        if size
            .and_then(size_mib)
            .is_some_and(|size| size >= disk_gib * 1024)
        {
            return Ok(());
        }
        let size = format!("{disk_gib}G");
        let fields = [("disk", name), ("size", size.as_str())];
        server.run("PUT", &machine.path("resize"), &fields)
    }

    /// The disk of an image, as a new machine asks for it.
    pub(super) fn base(server: &Server, record: &Path) -> Result<String> {
        let kept = fs::read_to_string(record)?;
        if !kept.starts_with(INSTALLED) {
            return Ok(volume("import", &kept));
        }
        let missing = || Error::new(Code::MissingMachine, &kept);
        let machine = Self::installed(server, &kept)?.ok_or_else(missing)?;
        let settings = Self::settings(server, &machine)?;
        let (_, disk) = system_disk(&settings).ok_or_else(missing)?;
        Ok(disk.split(',').next().unwrap_or_default().to_string())
    }

    pub(super) fn installed(server: &Server, name: &str) -> Result<Option<Machine>> {
        let mut found = Self::machines(server, name)?.into_iter();
        Ok(found.find(|machine| machine.name == name))
    }

    /// Makes an image of a machine in which a system has been installed.
    pub(super) fn keep_installed(server: &Server, record: &Path, image: &str) -> Result<String> {
        let number: u64 = fs::read_to_string(record)?.parse().unwrap_or(0);
        let mut found = Self::machines(server, &mark())?.into_iter();
        let machine = found.find(|machine| machine.number == number);
        let machine = machine.ok_or_else(|| Error::new(Code::MissingMachine, number))?;
        let kept = installed_name(image);
        // One that was left halfway.
        if let Some(old) = Self::installed(server, &kept)? {
            Self::destroy(server, &old)?;
        }
        Self::configure(server, &machine, &[("delete", "ide0,ide2")])?;
        Self::configure(server, &machine, &[("name", &kept)])?;
        Ok(kept)
    }
}
