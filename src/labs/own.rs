//! Disks that the learner gives for the machines: because the certification cannot share them, or
//! because they want another system. It can also be the installer of a system that the certification says
//! how to install. The application never changes the file, only reads it.

use std::fmt::Display;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use codes::hexadecimal;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use standard::certification::{list, strings};

use super::provider::Inventory;
use super::{Work, images, plain};
use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::paths::read;
use crate::store::Store;
use crate::{exam, library};

const MIB: u64 = 1024 * 1024;
/// Endings of the files that can be a disk or an installer.
pub const ENDINGS: &[&str] = &["qcow2", "vhdx", "vhd", "raw", "img", "iso"];
/// Environments that can start a disk of the learner.
const PROVIDERS: [&str; 3] = ["hyper-v", "kvm", "proxmox"];

/// The format of an installer.
const INSTALLER: &str = "iso";

/// The disk that the learner has chosen for an image of a certification.
struct Choice {
    image: String,
    path: String,
    format: String,
    checksum: String,
    size: i64,
    disk: i64,
}

fn choices(store: &Store, certification: &str) -> Result<Vec<Choice>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT image, path, format, checksum, size, disk FROM own_images WHERE certification = ?",
    )?;
    let choices = query.query_map([certification], |row| {
        Ok(Choice {
            image: row.get(0)?,
            path: row.get(1)?,
            format: row.get(2)?,
            checksum: row.get(3)?,
            size: row.get(4)?,
            disk: row.get(5)?,
        })
    })?;
    Ok(choices.collect::<rusqlite::Result<_>>()?)
}

/// Puts the disks of the learner in a certification, in place of those that would be downloaded. `folder`
/// is that of its files.
pub fn put_in(
    store: &Store,
    certification: &str,
    folder: &Path,
    resolved: &mut Value,
) -> Result<()> {
    for choice in choices(store, certification)? {
        let Some(image) = resolved["images"].get_mut(&choice.image) else {
            continue;
        };
        // The certification could have changed after it was chosen.
        if check_admitted(image, &choice.format, &choice.checksum).is_err() {
            continue;
        }
        let mut providers: Vec<_> = from_learner(image, &choice.format)
            .flat_map(|source| strings(&source["providers"]))
            .collect();
        if providers.is_empty() {
            providers = PROVIDERS.to_vec();
        }
        let mut own = json!({
            "kind": "own",
            "providers": providers,
            "path": choice.path,
            "format": choice.format,
            "checksum": choice.checksum,
            "size-mib": mebibytes(choice.size),
            "disk-mib": mebibytes(choice.disk),
        });
        if choice.format == INSTALLER {
            let Some(installation) = installation(image) else {
                continue;
            };
            let disk = installation["disk-gib"].as_u64().unwrap_or_default();
            own["disk-mib"] = json!(disk.saturating_mul(1024));
            own["installation"] = match installation["kickstart"].as_str() {
                None => installation.clone(),
                Some(file) => {
                    // One that is damaged already says so when it is opened.
                    let answers = match read(&folder.join(file)) {
                        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                        answers => answers?,
                    };
                    let Ok(answers) = String::from_utf8(answers) else {
                        continue;
                    };
                    json!({ "answers": answers, "disk-gib": disk })
                }
            };
        }
        if let Some(sources) = image["sources"].as_array_mut() {
            sources.retain(|source| source["kind"] != "disk");
            sources.insert(0, own);
        }
    }
    Ok(())
}

fn mebibytes(size: i64) -> u64 {
    size.unsigned_abs().div_ceil(MIB)
}

/// The sources of an image that the learner can give with a file of a format. An installer is not a disk.
fn from_learner<'a>(image: &'a Value, format: &str) -> impl Iterator<Item = &'a Value> {
    let is_installer = format == INSTALLER;
    let sources = list(&image["sources"]).iter();
    sources.filter(move |source| {
        source["kind"] == "learner" && (source["format"] == INSTALLER) == is_installer
    })
}

/// How the system of an image is installed, if the certification says it.
fn installation(image: &Value) -> Option<&Value> {
    from_learner(image, INSTALLER).find_map(|source| source.get("installation"))
}

/// Fails if an installer would never read the answers of a certification, which is only known after
/// waiting for a long time: it is of another family of systems, or for another processor.
fn check_family(path: &Path, image: &Value, installation: &Value) -> Result<()> {
    let mut disc = File::open(path)?;
    let start = match image["architecture"] == "arm64" {
        true => "EFI/BOOT/BOOTAA64.EFI",
        false => "EFI/BOOT/BOOTX64.EFI",
    };
    let mut has = |path| iso::has(&mut disc, path);
    let is_right = match installation["kickstart"].is_string() {
        // The smallest ones have the installer and not the system, which is asked of the internet.
        true => {
            let mut with_system = false;
            for folder in ["BASEOS", "MINIMAL", "PACKAGES"] {
                with_system |= has(folder)?;
            }
            with_system && has("IMAGES/PXEBOOT")? && has(start)?
        }
        // Those of Windows leave a single file out of UDF, unless someone has made them again.
        false => has("SOURCES")? || iso::has_udf(&mut disc)?,
    };
    match is_right {
        true => Ok(()),
        false => Err(Error::new(Code::ForeignInstaller, path.display())),
    }
}

/// The only files that the certification admits in place of one of a format, if it says so. One that only
/// asks for an installer does not admit any disk instead, nor the other way round.
fn admitted<'a>(image: &'a Value, format: &str) -> Vec<&'a Value> {
    let has_own = from_learner(image, format).next().is_some();
    let other = if format == INSTALLER { "" } else { INSTALLER };
    let sources = from_learner(image, if has_own { format } else { other });
    sources
        .flat_map(|source| list(&source["admitted"]))
        .collect()
}

fn check_admitted(image: &Value, format: &str, checksum: &str) -> Result<()> {
    let admitted = admitted(image, format);
    if admitted.is_empty() || admitted.iter().any(|file| file["checksum"] == checksum) {
        return Ok(());
    }
    let names: Vec<_> = admitted.iter().map(|file| file["name"].clone()).collect();
    Err(Error::new(Code::NotAdmitted, checksum).with(json!({ "names": names })))
}

fn place(certification: &str, image: &str) -> String {
    format!("image/{certification}/{image}")
}

impl App {
    /// The systems of the installed certifications, with the disk of the learner that each one uses.
    pub fn own_images(&self, language: &str) -> Result<Value> {
        let mut views = Vec::new();
        for record in library::records(&self.store)? {
            if !record.in_library {
                continue;
            }
            // One that cannot be read already says so in the library.
            let Ok(content) = self.declared_content(&record.key, language) else {
                continue;
            };
            let choices = choices(&self.store, &record.key)?;
            for (id, image) in content.resolved["images"].as_object().into_iter().flatten() {
                if !images::can_prepare(image) {
                    continue;
                }
                let sources = list(&image["sources"]).iter();
                // Without answers, an installer is of no use.
                let given = sources.clone().filter(|source| {
                    source["kind"] == "learner"
                        && (source["format"] != INSTALLER || source["installation"].is_object())
                });
                let options = given.map(|source| {
                    let instructions = source["instructions"].as_str().unwrap_or_default();
                    let admitted = list(&source["admitted"]).iter();
                    json!({
                        "format": source["format"],
                        "providers": source["providers"],
                        "url": source["url"],
                        "instructions": markdown::render(instructions, &record.key),
                        "admitted": admitted.map(|file| file["name"].clone()).collect::<Vec<_>>(),
                    })
                });
                let options: Vec<_> = options.collect();
                let has_disk = sources.clone().any(|source| source["kind"] == "disk");
                if options.is_empty() && !has_disk {
                    continue;
                }
                let own = choices.iter().find(|choice| choice.image == *id);
                let mut view = self.operation(&place(&record.key, id), &Inventory::default());
                for (name, value) in [
                    ("certification", json!(record.key)),
                    ("language", json!(content.language)),
                    (
                        "certification-title",
                        content.resolved["certification"]["title"].clone(),
                    ),
                    ("id", json!(id)),
                    ("title", image["title"].clone()),
                    ("os", image["os"].clone()),
                    ("plain", json!(plain::is_system(image))),
                    ("ready", json!(self.is_ready(image))),
                    // Without it, there is no lab.
                    ("needed", json!(!has_disk)),
                    // Any of them is enough.
                    ("options", json!(options)),
                    ("installs", json!(installation(image).is_some())),
                    (
                        "own",
                        json!(own.map(|own| json!({
                            "path": own.path,
                            "size": own.size,
                            "admitted": check_admitted(image, &own.format, &own.checksum).is_ok(),
                        }))),
                    ),
                ] {
                    view[name] = value;
                }
                views.push(view);
            }
        }
        Ok(json!(views))
    }

    /// Whether what a certification says to download is already in some of the environments.
    fn is_ready(&self, image: &Value) -> bool {
        self.environments.iter().any(|provider| {
            let source = images::source_for(image, provider);
            source.is_some_and(|one| images::ready(&self.paths, one, provider.name()).is_some())
        })
    }

    /// Uses a file of the learner for an image. What it has inside is looked at before answering, and
    /// its checksum after that.
    pub fn choose_image(self: &Arc<Self>, key: &str, id: &str, path: &str) -> Result<()> {
        exam::refuse_open(&self.store, Some(key))?;
        let content = self.declared_content(key, &self.language())?;
        let image = content.resolved["images"][id].clone();
        if !images::can_prepare(&image) {
            return Err(Error::new(Code::NotFound, id));
        }
        let path = own_path(path)?;
        let mut found = disk::recognise(&path)?;
        if found.format == INSTALLER {
            let installation = installation(&image);
            let installation =
                installation.ok_or_else(|| Error::new(Code::InstallerImage, path.display()))?;
            check_family(&path, &image, installation)?;
            found.size = installation["disk-gib"]
                .as_u64()
                .unwrap_or_default()
                .saturating_mul(1024 * MIB);
        }
        let title = image["title"].as_str().unwrap_or(id).to_string();
        let (key, id) = (key.to_string(), id.to_string());
        self.operate("image-choose", place(&key, &id), title, move |app, work| {
            work.stage("verify");
            work.log(&path.display().to_string());
            let (checksum, size) = checksum(&path, work)?;
            work.log(&checksum);
            check_admitted(&image, found.format, &checksum)?;
            app.store.lock().execute(
                "INSERT OR REPLACE INTO own_images
                 (certification, image, path, format, checksum, size, disk)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
                (
                    &key,
                    &id,
                    &path.to_string_lossy(),
                    found.format,
                    &checksum,
                    size as i64,
                    found.size as i64,
                ),
            )?;
            Ok(())
        })
    }

    /// Goes back to what the certification says. The labs that already exist go on as they are.
    pub fn leave_image(&self, key: &str, id: &str) -> Result<()> {
        exam::refuse_open(&self.store, Some(key))?;
        let sql = "DELETE FROM own_images WHERE certification = ? AND image = ?";
        self.store.lock().execute(sql, (key, id))?;
        self.events.changed("labs");
        Ok(())
    }
}

pub(super) fn checksum(path: &Path, work: &Work) -> Result<(String, u64)> {
    let mut file = File::open(path)?;
    let total = file.metadata()?.len();
    let (mut sum, mut done) = (Sha256::new(), 0);
    let mut chunk = vec![0; MIB as usize];
    loop {
        work.check()?;
        match file.read(&mut chunk)? {
            0 => break,
            read => {
                sum.update(&chunk[..read]);
                done += read as u64;
                work.progress(done, total);
            }
        }
    }
    Ok((format!("sha256:{}", hexadecimal(&sum.finalize())), done))
}

/// A path as the learner writes it, of something that is there. Windows copies them between quotes.
fn own_path(text: &str) -> Result<PathBuf> {
    let path = PathBuf::from(text.trim().trim_matches('"'));
    let unreachable = |why: &dyn Display| Error::new(Code::NoPath, format!("{text}: {why}"));
    if !path.is_absolute() {
        return Err(unreachable(&"it is not a whole path"));
    }
    match fs::metadata(&path) {
        Ok(_) => Ok(path),
        Err(error) => Err(unreachable(&error)),
    }
}

/// The folders of a folder and its files with these endings, so that the learner can look for theirs. Without one, it is
/// that of the downloads.
pub fn browse(folder: Option<&str>, endings: &[&str]) -> Result<Value> {
    let folder = match folder {
        Some("") => {
            return Ok(json!({ "folder": "", "parent": null, "folders": roots(), "files": [] }));
        }
        Some(folder) => own_path(folder)?,
        None => first_folder(),
    };
    let (mut folders, mut files) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(&folder)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // A link counts as what it leads to.
        let Ok(about) = fs::metadata(entry.path()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let ending = entry.path().extension().map(|end| end.to_ascii_lowercase());
        let path = entry.path().display().to_string();
        if about.is_dir() {
            folders.push(json!({ "name": name, "path": path }));
        } else if endings
            .iter()
            .any(|known| ending.as_deref() == Some(known.as_ref()))
        {
            files.push(json!({ "name": name, "path": path, "size": about.len() }));
        }
    }
    for list in [&mut folders, &mut files] {
        list.sort_by_key(|one| one["name"].as_str().unwrap_or_default().to_lowercase());
    }
    let parent = folder.parent().map(|parent| parent.display().to_string());
    // Above a unit of Windows, there are the others.
    let parent = parent.or(cfg!(windows).then(String::new));
    Ok(json!({
        "folder": folder.display().to_string(),
        "parent": parent,
        "folders": folders,
        "files": files,
    }))
}

fn first_folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let downloads = home.join("Downloads");
    match downloads.is_dir() {
        true => downloads,
        false => home,
    }
}

/// The units of Windows, or the only one of the others.
fn roots() -> Vec<Value> {
    let roots: Vec<String> = match cfg!(windows) {
        true => ('A'..='Z').map(|unit| format!("{unit}:\\")).collect(),
        false => vec!["/".to_string()],
    };
    let exist = roots.into_iter().filter(|root| Path::new(root).is_dir());
    exist
        .map(|root| json!({ "name": root, "path": root }))
        .collect()
}
