//! Certifications on the disk. Each one has a folder with its versions and a file that says which
//! one is in use, so an operation that stops halfway changes nothing.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::{fs, io, thread};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use standard::certification::{self, Certification};
use standard::diagnostic::Diagnostics;
use standard::{catalog, resolution};

use crate::activity::Task;
use crate::catalog::folder::told;
use crate::catalog::index::{Entry, File};
use crate::catalog::source::{Check, Source};
use crate::error::{Code, Error, Result};
use crate::paths::{
    self, Paths, digest, is_unique, patiently, remove_folder, unique, write_synced, write_whole,
};

const STATE: &str = "state.json";
const DOWNLOADS_AT_ONCE: usize = 6;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Installed {
    pub catalog: String,
    pub id: String,
    pub title: String,
    pub current: Version,
    pub previous: Option<Version>,
    /// Version that the learner has rejected by going back. It is not installed on its own.
    pub rejected: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Version {
    pub version: String,
    /// Name of its folder.
    pub folder: String,
}

impl Installed {
    /// What is kept of a version, or what is in use if it is not said which one.
    pub fn kept(&self, version: Option<&str>) -> Option<&Version> {
        let mut all = std::iter::once(&self.current).chain(&self.previous);
        all.find(|kept| version.is_none_or(|version| version == kept.version))
    }
}

/// What is installed, or none if there is nothing usable.
pub fn read(paths: &Paths, key: &str) -> Option<Installed> {
    look(paths, key).ok()?
}

/// The same for whoever is about to replace it. It fails if there is something that cannot be read now.
fn look(paths: &Paths, key: &str) -> io::Result<Option<Installed>> {
    let file = paths.certifications.join(key).join(STATE);
    let mut before = Vec::new();
    loop {
        let content = match paths::read(&file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            content => content?,
        };
        let Ok(installed) = serde_json::from_slice::<Installed>(&content) else {
            return Ok(None);
        };
        if folder(paths, key, &installed.current).is_dir() {
            return Ok(Some(installed));
        }
        // Another one can have taken its place since it was read, and its folder is already deleted.
        if before == content {
            return Ok(None);
        }
        before = content;
    }
}

/// Keys of everything installed.
pub fn list(paths: &Paths) -> Result<Vec<String>> {
    let entries = fs::read_dir(&paths.certifications)?.flatten();
    let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
    let mut keys: Vec<_> = names.filter(|key| read(paths, key).is_some()).collect();
    keys.sort();
    Ok(keys)
}

pub fn folder(paths: &Paths, key: &str, version: &Version) -> PathBuf {
    paths.certifications.join(key).join(&version.folder)
}

fn write(paths: &Paths, key: &str, installed: &Installed) -> Result<()> {
    let content = serde_json::to_vec_pretty(installed)?;
    Ok(write_whole(
        &paths.certifications.join(key).join(STATE),
        &content,
    )?)
}

/// Downloads a version, verifies it and only then puts it in use. The one in use becomes the previous.
/// It can be stopped until then.
pub fn install(
    paths: &Paths,
    catalog: &str,
    source: &Source,
    entry: &Entry,
    task: &Task,
    check: Check,
) -> Result<Installed> {
    entry.check()?;
    let staging = paths.staging.join(unique());
    fs::create_dir_all(&staging)?;
    let result = download(source, entry, &staging, task, check)
        .and_then(|()| verify(&staging, entry, task))
        .and_then(|title| check().map(|()| title))
        .and_then(|title| activate(paths, catalog, entry, &staging, title));
    let _ = remove_folder(&staging);
    result
}

fn download(
    source: &Source,
    entry: &Entry,
    target: &Path,
    task: &Task,
    check: Check,
) -> Result<()> {
    let next = AtomicUsize::new(0);
    let failure: Mutex<Option<Error>> = Mutex::new(None);
    // When one fails, the others are of no use, and they can be in the middle of a large file.
    let check = || {
        if failure.lock().unwrap().is_some() {
            return Err(Code::Cancelled.into());
        }
        check()
    };
    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..DOWNLOADS_AT_ONCE.min(entry.files.len()) {
            let sender = sender.clone();
            let (next, failure, check) = (&next, &failure, &check);
            scope.spawn(move || {
                while let Some(file) = entry.files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let place = format!("{}/{}", entry.folder, file.path);
                    let result = source.read(&place, file.size, check).and_then(|content| {
                        if digest(&content) != file.digest {
                            return Err(Error::new(Code::ChangedContent, &file.path));
                        }
                        let path = target.join(&file.path);
                        fs::create_dir_all(path.parent().unwrap_or(target))?;
                        Ok(write_synced(&path, &content)?)
                    });
                    if let Err(error) = result {
                        failure.lock().unwrap().get_or_insert(error);
                        return;
                    }
                    let _ = sender.send(file);
                }
            });
        }
        drop(sender);
        // The record is written about a hundred times, whatever the number of files.
        let together = entry.files.len().div_ceil(100);
        let mut lines = Vec::new();
        for (done, file) in receiver.iter().enumerate() {
            lines.push(format!(
                "{} · {} B · SHA-256 {}",
                file.path,
                file.size,
                &file.digest[..12]
            ));
            if lines.len() == together {
                task.log_all(&lines);
                lines.clear();
            }
            task.progress(done + 1, entry.files.len());
        }
        if !lines.is_empty() {
            task.log_all(&lines);
        }
    });
    match failure.into_inner().unwrap() {
        // A file that grew is a file that changed.
        Some(error) if error.code == Code::TooLarge => {
            Err(Error::new(Code::ChangedContent, error.detail))
        }
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Reads the whole certification with the rules of the standard. Returns its title.
fn verify(staging: &Path, entry: &Entry, task: &Task) -> Result<String> {
    let certification = open(staging)?;
    let manifest = &certification.manifest.value;
    for (name, expected) in [
        ("id", &entry.id),
        ("version", &entry.version),
        ("standard", &entry.standard),
    ] {
        if manifest[name] != expected.as_str() {
            let detail = format!("{name}: {} != {expected}", manifest[name]);
            return Err(Error::new(Code::ChangedContent, detail));
        }
    }
    promised(&certification, entry)?;
    task.log(&format!("{} {}", entry.id, entry.version));
    Ok(manifest["title"].as_str().unwrap_or(&entry.id).to_string())
}

/// Checks that a certification asks for what the learner accepted, which is what its catalog said.
fn promised(certification: &Certification, entry: &Entry) -> Result<()> {
    const NEEDS: [&str; 13] = [
        "id",
        "providers",
        "machines",
        "cpus",
        "memory-mib",
        "disk-gib",
        "internet",
        "nested-virtualization",
        "cloud",
        "architecture",
        "cpu-level",
        "sources",
        "license",
    ];
    let different = |what: &str| Err(Error::new(Code::ChangedContent, what));
    if certification.manifest.value["license"] != entry.card["license"] {
        return different("license");
    }
    let needs = catalog::needs(&resolution::resolve(certification, None));
    for kind in ["labs", "images"] {
        let own = certification::list(&needs[kind]);
        let said = certification::list(&entry.card[kind]);
        if own.len() != said.len() {
            return different(kind);
        }
        for (own, said) in own.iter().zip(said) {
            if let Some(name) = NEEDS.iter().find(|name| own.get(name) != said.get(name)) {
                return different(&format!("{kind}, {}: {name}", own["id"]));
            }
        }
    }
    let translations = catalog::translations(certification);
    let all = |value: &Value| value.as_object().cloned().unwrap_or_default();
    for (language, card) in all(&entry.card["translations"]) {
        for (lab, said) in all(&card["labs"]) {
            let own = &translations[&language]["labs"][&lab];
            // The one that is not there was shown in the original language.
            if let Some(said) = said.get("permissions")
                && own.get("permissions") != Some(said)
            {
                return different(&format!("labs, {lab}: permissions, {language}"));
            }
        }
    }
    Ok(())
}

pub fn open(folder: &Path) -> Result<Certification> {
    let report = certification::check(folder);
    report.certification.ok_or_else(|| {
        let problems = report.diagnostics.iter().filter(|found| found.is_error());
        Error::new(Code::InvalidCertification, told(problems))
    })
}

fn activate(
    paths: &Paths,
    catalog: &str,
    entry: &Entry,
    staging: &Path,
    title: String,
) -> Result<Installed> {
    let old = look(paths, &entry.key)?;
    let current = Version {
        version: entry.version.clone(),
        folder: format!("{}-{}", entry.version, unique()),
    };
    let target = folder(paths, &entry.key, &current);
    fs::create_dir_all(paths.certifications.join(&entry.key))?;
    patiently(|| fs::rename(staging, &target))?;
    // Installing the same version again repairs it, and there is no reason to go back to it.
    let previous = old.and_then(|old| match old.current.version == current.version {
        true => old.previous,
        false => Some(old.current),
    });
    let installed = Installed {
        catalog: catalog.to_string(),
        id: entry.id.clone(),
        title,
        current,
        previous,
        rejected: None,
    };
    write(paths, &entry.key, &installed)?;
    Ok(installed)
}

/// Whether what is installed has the same files as an entry of its catalog.
pub fn is_same(paths: &Paths, key: &str, installed: &Installed, entry: &Entry) -> bool {
    let folder = folder(paths, key, &installed.current);
    let same = |file: &File| {
        fs::read(folder.join(&file.path)).is_ok_and(|content| digest(&content) == file.digest)
    };
    let files = standard::folder::list(&folder, &mut Diagnostics::default());
    files.len() == entry.files.len() && entry.files.iter().all(same)
}

/// Goes back to the previous version, once.
pub fn roll_back(paths: &Paths, key: &str) -> Result<Installed> {
    let mut installed = read(paths, key).ok_or_else(|| Error::new(Code::NotFound, key))?;
    let previous = installed.previous.take();
    let previous = previous.filter(|version| folder(paths, key, version).is_dir());
    let previous = previous.ok_or(Code::NoPreviousVersion)?;
    installed.rejected = Some(installed.current.version);
    installed.current = previous;
    write(paths, key, &installed)?;
    Ok(installed)
}

pub fn remove(paths: &Paths, key: &str) -> Result<()> {
    let folder = paths.certifications.join(key);
    // Without this file it is no longer installed, even if deleting the rest fails.
    match patiently(|| fs::remove_file(folder.join(STATE))) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let _ = remove_folder(&folder);
    Ok(())
}

/// Deletes what an interrupted operation left behind.
pub fn sweep(paths: &Paths) -> Result<()> {
    // What is called in another way has not been made by the application.
    for entry in fs::read_dir(&paths.staging)?.flatten() {
        if is_unique(&entry.file_name().to_string_lossy()) {
            let _ = remove_folder(&entry.path());
        }
    }
    for entry in fs::read_dir(&paths.certifications)?.flatten() {
        let key = entry.file_name().to_string_lossy().into_owned();
        if is_unique(&key) {
            sweep_versions(paths, &key, |_| false);
        }
    }
    Ok(())
}

/// Deletes the versions that are neither the current one nor the previous one, unless someone is reading
/// their folder.
pub fn sweep_versions(paths: &Paths, key: &str, is_read: impl Fn(&str) -> bool) {
    let root = paths.certifications.join(key);
    let kept: Vec<String> = match paths::read(&root.join(STATE)) {
        Ok(state) => match serde_json::from_slice::<Installed>(&state) {
            Ok(installed) => std::iter::once(installed.current)
                .chain(installed.previous)
                .map(|version| version.folder)
                .collect(),
            // Deleting could destroy something recoverable.
            Err(_) => return,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        // Another program has it, and what is installed is still there.
        Err(_) => return,
    };
    for entry in fs::read_dir(&root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // Each one is called as its version and something that nothing else has.
        let is_own = name.rsplit_once('-').is_some_and(|(_, end)| is_unique(end));
        let is_kept = kept.contains(&name) || is_read(&name);
        if is_own && entry.path().is_dir() && !is_kept {
            let _ = remove_folder(&entry.path());
        }
    }
    if kept.is_empty() {
        let _ = remove_folder(&root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_installed_again_is_never_missing_meanwhile() {
        let folder = std::env::temp_dir().join(format!("install-{}", unique()));
        let paths = Paths::create(&folder).unwrap();
        let own = || "own".to_string();
        let entry = Entry {
            key: own(),
            id: own(),
            folder: own(),
            version: "1.0.0".into(),
            standard: "1.0".into(),
            files: Vec::new(),
            card: Value::Null,
        };
        let again = || {
            let staging = paths.staging.join(unique());
            fs::create_dir_all(&staging).unwrap();
            activate(&paths, "own", &entry, &staging, own()).unwrap();
            sweep_versions(&paths, &entry.key, |_| false);
        };
        again();
        let has_ended = std::sync::atomic::AtomicBool::new(false);
        let missing = thread::scope(|scope| {
            let look = || {
                let mut missing = 0;
                while !has_ended.load(Ordering::Relaxed) {
                    missing += usize::from(read(&paths, &entry.key).is_none());
                }
                missing
            };
            let lookers = [(); 4].map(|()| scope.spawn(look));
            (0..300).for_each(|_| again());
            has_ended.store(true, Ordering::Relaxed);
            lookers.map(|one| one.join().unwrap())
        });
        assert_eq!(missing, [0; 4]);
        fs::remove_dir_all(folder).unwrap();
    }
}
