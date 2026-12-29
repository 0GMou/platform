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
use crate::paths::{key, write_synced};

/// Name of the machine that keeps an installed system. The server only makes new machines from its disk,
/// so it is never deleted nor turned on. It does not begin as those of the labs, which are not to be kept.
fn installed_name(image: &str) -> String {
    format!("{INSTALLED}{}-{image}", name())
}

impl Proxmox {
    /// How this installation calls an image in the server. Those of another computer are left alone, even if
    /// they are of the same system: it could be making a machine from one of them, and the server writes over
    /// a file while it is read, and says that everything went well.
    pub(super) fn own_name(&self, image: &str) -> String {
        key(&[image, &self.id])
    }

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
        let machine = Self::named(server, &kept)?.pop().ok_or_else(missing)?;
        let settings = Self::settings(server, &machine)?;
        let (_, disk) = system_disk(&settings).ok_or_else(missing)?;
        Ok(disk.split(',').next().unwrap_or_default().to_string())
    }

    /// Makes an image of a machine in which a system has been installed.
    pub(super) fn keep_installed(server: &Server, record: &Path, image: &str) -> Result<String> {
        let number: u64 = fs::read_to_string(record)?.parse().unwrap_or(0);
        let mut found = Self::machines(server, &mark())?.into_iter();
        let machine = found.find(|machine| machine.number == number);
        let machine = machine.ok_or_else(|| Error::new(Code::MissingMachine, number))?;
        let kept = installed_name(image);
        // One that was left halfway.
        Self::destroy(server, &kept, None)?;
        Self::configure(server, &machine, &[("delete", "ide0,ide2")])?;
        Self::configure(server, &machine, &[("name", &kept)])?;
        Ok(kept)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use serde_json::json;
    use web_server::{Request, Response};

    use super::super::NAME;
    use super::*;
    use crate::connections::Connections;
    use crate::labs::provider::Provider;
    use crate::paths::{Paths, unique};
    use crate::system::keys::{Nowhere, Secret};

    /// A server that only keeps files, by their name.
    fn storage() -> String {
        let listener = web_server::bind(0).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let files = Mutex::new(BTreeSet::new());
        let respond = move |request: &Request| {
            let mut files = files.lock().unwrap();
            let last = request.path.last().unwrap().as_str();
            let mut data = Value::Null;
            match (request.method.as_str(), last) {
                ("GET", "nodes") => data = json!([{ "node": "one" }]),
                ("GET", "storage") => data = json!([{ "storage": name(), "active": 1 }]),
                ("GET", _) => {
                    let files = files.iter().map(|file: &String| volume("import", file));
                    data = files.map(|file| json!({ "volid": file })).collect();
                }
                ("DELETE", file) => {
                    files.retain(|kept| volume("import", kept) != file);
                }
                _ => {
                    let sent = request.content.read(1 << 20).unwrap();
                    let sent = String::from_utf8(sent).unwrap();
                    let file = sent.split("; filename=\"").nth(1).unwrap();
                    files.insert(file.split('"').next().unwrap().to_string());
                }
            }
            Response::new("application/json", json!({ "data": data }).to_string())
        };
        thread::spawn(move || web_server::serve(listener, respond));
        url
    }

    #[test]
    fn a_computer_does_not_touch_the_images_of_another_one() {
        let folder = std::env::temp_dir().join(unique());
        let address = storage();
        let computers = ["one", "other"].map(|computer| {
            let paths = Paths::create(&folder.join(computer)).unwrap();
            let connections = Connections::new(&paths, Box::new(Nowhere));
            let settings = json!({ "address": address });
            let key = Secret::new("a key");
            connections.save(NAME, settings, &key).unwrap();
            let disk = paths.staging.join("disk.qcow2");
            fs::write(&disk, "a system").unwrap();
            let target = paths.images.join("system");
            (Proxmox::new(&paths, Arc::new(connections)), disk, target)
        });
        let bring = |(proxmox, disk, target): &(Proxmox, PathBuf, PathBuf)| {
            proxmox.import(disk, target, &mut |_, _| Ok(())).unwrap()
        };
        let images = computers.each_ref().map(bring);
        // What one of them left halfway is written again, instead of being left there for ever.
        let again = bring(&computers[0]);
        let name = |record: &Path| fs::read_to_string(record).unwrap();
        assert_eq!(name(&again), name(&images[0]));
        computers[0].0.forget(&images[0]).unwrap();
        assert!(!computers[0].0.has(&images[0]).unwrap());
        assert!(computers[1].0.has(&images[1]).unwrap());
        fs::remove_dir_all(folder).unwrap();
    }
}
