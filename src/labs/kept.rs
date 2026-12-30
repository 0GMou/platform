//! Labs whose preparation takes long are kept when it ends, and the next ones begin from there. It only
//! saves time: where it cannot be done, each lab is prepared.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use codes::hexadecimal;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use standard::certification::{list, strings};

use super::lab::{self, Lab, Machine};
use super::making::Groups;
use super::provider::Provider;
use super::{Work, agent, given, images, room, windows};
use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, key, patiently, read, unique, write_private};

const RECORD: &str = "lab.json";
/// How long it waits for the disks of the machines that were being kept.
const RELEASE_LIMIT: Duration = Duration::from_secs(15 * 60);
const PAUSE: Duration = Duration::from_millis(500);

/// The machines of a lab, off and just prepared.
#[derive(Debug, Deserialize, Serialize)]
pub struct Kept {
    pub title: String,
    pub environment: String,
    certification: String,
    /// Identifier of the lab in it.
    lab: String,
    /// Values of the groups of variables of the lab, which are inside the machines.
    pub values: Groups,
    /// Public key of its learner, which was deleted with it.
    pub learner: String,
    /// What the learner gave to prepare it, which can be left in the disks. Only its identifiers.
    data: Vec<String>,
    machines: Vec<Machine>,
    /// Files with the disks of each machine, the one of its system first.
    disks: BTreeMap<String, Vec<String>>,
}

impl Kept {
    pub fn read(paths: &Paths, id: &str) -> Result<Self> {
        let content = read(&paths.images.join(id).join(RECORD))?;
        Ok(serde_json::from_slice(&content)?)
    }

    pub fn machine(&self, id: &str) -> Result<&Machine> {
        let found = self.machines.iter().find(|machine| machine.id == id);
        found.ok_or_else(|| Error::new(Code::NotFound, id))
    }

    /// `folder` is its own.
    pub fn disks(&self, folder: &Path, machine: &str) -> Vec<PathBuf> {
        let files = self.disks.get(machine).into_iter().flatten();
        files.map(|file| folder.join(file)).collect()
    }

    fn is_whole(&self, folder: &Path) -> bool {
        let mut machines = self.machines.iter();
        machines.all(|machine| {
            let disks = self.disks(folder, &machine.id);
            !disks.is_empty() && disks.iter().all(|disk| disk.is_file())
        })
    }
}

/// The folders of all that are kept.
pub fn folders(paths: &Paths) -> io::Result<impl Iterator<Item = PathBuf>> {
    let entries = fs::read_dir(&paths.images)?.flatten();
    Ok(entries
        .map(|entry| entry.path())
        .filter(|path| path.is_dir()))
}

/// What tells a prepared lab from the others: all that decides how it ends. Nothing if it is not kept.
/// `version` is the folder of the certification.
fn id(
    certification: &str,
    declared: &Value,
    images: &Map<String, Value>,
    provider: &dyn Provider,
    version: &Path,
) -> Result<Option<String>> {
    // One with Windows would not have its settings in its new cards, and nobody would give them to one
    // that is only for the learner.
    let is_ready = |image: &Value| {
        images::can_prepare(image) && !windows::is_system(image) && !images::is_mute(image)
    };
    let is_ready = images.values().all(is_ready);
    if declared["keep-prepared"] != true || !provider.can_keep() || !is_ready {
        return Ok(None);
    }
    // It changes with the language.
    let mut own = declared.clone();
    own.as_object_mut().map(|own| own.remove("title"));
    let mut parts = vec![certification.to_string(), provider.name().to_string()];
    parts.push(own.to_string());
    for (name, image) in images {
        let Some(source) = images::source_for(image, provider) else {
            return Ok(None);
        };
        parts.push(format!("{name} {}", images::id(source, provider.name())));
    }
    let mut sum = Sha256::new();
    sum.update(agent::linux(provider.architecture()));
    for name in ["scripts", "files"] {
        add_folder(&version.join(name), &mut sum)?;
    }
    parts.push(hexadecimal(&sum.finalize()));
    let parts: Vec<_> = parts.iter().map(String::as_str).collect();
    Ok(Some(key(&parts)))
}

fn add_folder(folder: &Path, sum: &mut Sha256) -> io::Result<()> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Ok(());
    };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        sum.update(name.as_bytes());
        sum.update([0]);
        if path.is_dir() {
            add_folder(&path, sum)?;
        } else {
            let content = fs::read(&path)?;
            sum.update(content.len().to_le_bytes());
            sum.update(content);
        }
    }
    Ok(())
}

impl App {
    /// The name of a prepared lab, if it is kept. With another value of what the learner gives, it is
    /// another one.
    pub(super) fn id_to_keep(
        &self,
        certification: &str,
        declared: &Value,
        images: &Map<String, Value>,
        provider: &dyn Provider,
        version: &Path,
    ) -> Result<Option<String>> {
        let id = id(certification, declared, images, provider, version)?;
        let turns = given::turns(&self.connections, certification, declared);
        Ok(id.map(|id| key(&[&id, &turns])))
    }

    /// The lab from which a new one can begin. `given` are the values that it has to have.
    pub(super) fn find_kept(
        &self,
        id: Option<&str>,
        given: Option<&Groups>,
    ) -> Option<(String, Kept)> {
        let id = id?;
        let kept = Kept::read(&self.paths, id).ok()?;
        let has_same = |(group, values)| given.is_none_or(|given| given.get(group) == Some(values));
        let is_it = kept.values.iter().all(has_same) && kept.is_whole(&self.paths.images.join(id));
        is_it.then(|| (id.to_string(), kept))
    }

    /// Keeps the machines of a lab that has just been prepared, and leaves them on again. If it cannot,
    /// the lab goes on without it.
    pub(super) fn keep_lab(
        &self,
        lab: &mut Lab,
        id: &str,
        learner: &str,
        work: &Work,
    ) -> Result<()> {
        if let Err(error) = self.check_room_to_keep(lab) {
            work.log(&error.to_string());
            return Ok(());
        }
        self.turn_off(lab, work)?;
        work.stage("keep");
        let staging = self.paths.staging.join(unique());
        let result = self.copy_lab(lab, id, learner, &staging, work);
        // What copies the disks can go on with them after it has failed, and then the machines do not start.
        let start = Instant::now();
        while images::remove_all(&staging).is_err() && start.elapsed() < RELEASE_LIMIT {
            work.check()?;
            thread::sleep(PAUSE);
        }
        work.check()?;
        if let Err(error) = result.and_then(|()| self.remove_older(id)) {
            work.log(&error.to_string());
        }
        self.wake_all(lab, work)
    }

    /// Each disk takes at most what it has and what the one under it has.
    fn check_room_to_keep(&self, lab: &Lab) -> Result<()> {
        let provider = self.provider_of(lab)?;
        let machines = list(&lab.content["lab"]["machines"]).iter();
        let bases = machines.filter_map(|machine| {
            let image = &lab.content["images"][machine["image"].as_str()?];
            let source = images::source_for(image, provider)?;
            let base = images::ready(&self.paths, source, provider.name())?;
            Some(fs::metadata(base).ok()?.len())
        });
        let needed = (lab.size(&self.paths) + bases.sum::<u64>()) / (1024 * 1024);
        let free = provider.capacity(&self.paths.images)?.disk_mib;
        let free = free.saturating_sub(self.promised_disk(provider)?);
        room::check(Code::NotEnoughDisk, needed, free)
    }

    fn copy_lab(
        &self,
        lab: &Lab,
        id: &str,
        learner: &str,
        staging: &Path,
        work: &Work,
    ) -> Result<()> {
        let provider = self.provider_of(lab)?;
        fs::create_dir_all(staging)?;
        let mut disks = BTreeMap::new();
        for machine in &lab.machines {
            work.check()?;
            work.log(&machine.name);
            let target = staging.join(&machine.id);
            let made = provider.keep(&machine.name, &target, &mut |_, _| work.check())?;
            let names = made.iter().filter_map(|path| path.file_name());
            let names = names.map(|name| name.to_string_lossy().into_owned());
            disks.insert(machine.id.clone(), names.collect::<Vec<_>>());
        }
        let declared = &lab.content["lab"];
        let groups = strings(&declared["variables"]);
        let groups =
            groups.filter_map(|group| Some((group.into(), lab.values.get(group)?.clone())));
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let kept = Kept {
            title: text(&declared["title"]),
            environment: lab.environment.clone(),
            certification: lab.certification.clone(),
            lab: text(&lab.content["scenario"]["lab"]),
            values: groups.collect(),
            learner: learner.to_string(),
            data: strings(&declared["learner-data"])
                .map(str::to_string)
                .collect(),
            machines: lab.machines.clone(),
            disks,
        };
        // It has what the programs of the machines ask for.
        write_private(&staging.join(RECORD), &serde_json::to_vec_pretty(&kept)?)?;
        let folder = self.paths.images.join(id);
        let _turn = self.importing.wait(id)?;
        if Kept::read(&self.paths, id).is_ok_and(|kept| kept.is_whole(&folder)) {
            // Another lab has been prepared at the same time.
            return Ok(());
        }
        // One with other values can have the same name, and the labs that began from it need its disks.
        if self
            .images_of(&lab::every(&self.paths)?)
            .iter()
            .any(|used| used == id)
        {
            return Err(Error::new(Code::LabsExist, id));
        }
        images::remove_all(&folder)?;
        Ok(patiently(|| fs::rename(staging, &folder))?)
    }

    /// Deletes what was kept of the same lab before it changed, unless some lab depends on it.
    fn remove_older(&self, id: &str) -> Result<()> {
        let new = Kept::read(&self.paths, id)?;
        self.remove_kept(|name, old| {
            let is_same = (&old.certification, &old.lab, &old.environment)
                == (&new.certification, &new.lab, &new.environment);
            name != id && is_same
        })
    }

    /// Deletes what was prepared with something that the learner gave, or with anything of a
    /// certification, unless some lab depends on it.
    pub(super) fn remove_kept_with(&self, certification: &str, datum: Option<&str>) -> Result<()> {
        self.remove_kept(|_, kept| {
            let mut data = kept.data.iter();
            kept.certification == certification
                && data.any(|id| datum.is_none_or(|datum| datum == id))
        })
    }

    fn remove_kept(&self, is_wanted: impl Fn(&str, &Kept) -> bool) -> Result<()> {
        for folder in folders(&self.paths)? {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            let is_wanted = match Kept::read(&self.paths, &name) {
                // It could have what the learner is taking back.
                Err(error)
                    if error.code == Code::Files
                        && folder.join(RECORD).try_exists().unwrap_or(true) =>
                {
                    return Err(error);
                }
                kept => kept.is_ok_and(|kept| is_wanted(&name, &kept)),
            };
            if is_wanted {
                match self.remove_image(&name) {
                    Err(error) if error.code != Code::LabsExist => return Err(error),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_folder_has_decides_its_sum() {
        let root = std::env::temp_dir().join(unique());
        fs::create_dir_all(root.join("a")).unwrap();
        let sum = || {
            let mut sum = Sha256::new();
            add_folder(&root, &mut sum).unwrap();
            hexadecimal(&sum.finalize())
        };
        fs::write(root.join("a/one"), "1").unwrap();
        let first = sum();
        assert_eq!(sum(), first);
        fs::write(root.join("a/one"), "2").unwrap();
        assert_ne!(sum(), first);
        fs::write(root.join("a/one"), "1").unwrap();
        fs::rename(root.join("a/one"), root.join("a/two")).unwrap();
        assert_ne!(sum(), first);
        images::remove_all(&root.join("a")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
