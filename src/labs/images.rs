//! System images. Each one is downloaded, verified and converted once, and every lab that uses it
//! only keeps its own changes.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use codes::hexadecimal;
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use standard::certification::{list, strings};

use super::device::{self, Shell};
use super::kept::{self, Kept};
use super::lab::Lab;
use super::provider::Provider;
use super::{Work, computer, own, plain, proxmox, unattended, windows};
use crate::catalog::source;
use crate::error::{Code, Error, Result};
use crate::paths::{
    PARTIAL, Paths, folder_size, key, patiently, place_synced, read, remove_folder, unique,
    write_whole,
};
use disk::Format;

/// Space that the preparation needs for each MiB of the download, which is compressed.
const GROWTH: u64 = 15;
/// Whose turn it is to install a system. The name of an image is never like this.
const INSTALLATION: &str = "installation";
/// Extension of the file that says what each image is.
const DETAILS: &str = "json";

/// The processor for which a source of an image is.
pub fn architecture<'a>(image: &'a Value, source: &'a Value) -> &'a str {
    let own = source["architecture"].as_str();
    own.or(image["architecture"].as_str()).unwrap_or_default()
}

/// Where an image can be got for an environment. One for another processor is only given if there is no
/// better one.
pub fn source_for<'a>(image: &'a Value, provider: &dyn Provider) -> Option<&'a Value> {
    let sources: Vec<_> = sources(image, provider.name()).collect();
    let mut suitable = sources.iter();
    let suitable = suitable.find(|source| architecture(image, source) == provider.architecture());
    suitable.or(sources.first()).copied()
}

/// Whether the application knows how to prepare the machines of an image, if there is something to prepare.
pub fn can_prepare(image: &Value) -> bool {
    windows::can_prepare(image)
        || (image["os"] == "linux" && image["initialization"] == "cloud-init")
        || device::is_device(image)
        || plain::is_system(image)
}

/// Whether only the learner talks with the machines of an image, because it does not say how to do it.
pub fn is_mute(image: &Value) -> bool {
    device::is_device(image) && !Shell::is_in(image)
}

/// Whether the learner has to give the disk of an image for an environment.
pub fn is_for_learner(image: &Value, provider: &str) -> bool {
    list(&image["sources"]).iter().any(|source| {
        source["kind"] == "learner"
            && is_usable(source)
            && strings(&source["providers"]).any(|name| name == provider)
    })
}

/// Whether the application can use the file of a source. A disk of any format is converted here, but an
/// installer needs someone who says what to answer.
fn is_usable(source: &Value) -> bool {
    source["format"] != "iso" || source["installation"].is_object()
}

fn sources<'a>(image: &'a Value, provider: &str) -> impl Iterator<Item = &'a Value> {
    let sources = list(&image["sources"]).iter();
    sources.filter(move |source| match source["kind"].as_str() {
        Some("disk" | "own") => {
            is_usable(source) && strings(&source["providers"]).any(|name| name == provider)
        }
        Some("container") => provider == "container",
        Some("cloud") => {
            let service = provider.strip_prefix("cloud:");
            service.is_some_and(|service| source["service"] == service)
        }
        Some("simulator") => {
            let service = provider.strip_prefix("simulator:");
            service.is_some_and(|service| source["service"] == service)
        }
        _ => false,
    })
}

/// What tells an image from the others: its checksum, or the reference that has it. One that is in
/// another computer is not the same as the one that is in this one. One that is installed also depends on
/// how.
pub fn id(source: &Value, provider: &str) -> String {
    let own = ["checksum", "reference", "node"].iter();
    let mut own = own.filter_map(|name| source[name].as_str());
    let installation = source["installation"].to_string();
    let mut parts = vec![own.next().unwrap_or_default()];
    if source["format"] == "iso" {
        parts.push(&installation);
    }
    if provider == proxmox::NAME {
        parts.push(provider);
    }
    key(&parts)
}

/// The base of an image, when it is ready.
pub fn ready(paths: &Paths, source: &Value, provider: &str) -> Option<PathBuf> {
    let name = id(source, provider);
    let mut disks = disks(paths).ok()?;
    disks.find(|path| path.file_stem().is_some_and(|stem| *stem == *name))
}

/// What the disk of an image has, or will have, if it is known.
pub fn disk_mib(paths: &Paths, source: &Value, provider: &str) -> Option<u64> {
    let own = source["disk-mib"].as_u64();
    own.or_else(|| details(&ready(paths, source, provider)?)["disk-mib"].as_u64())
}

/// What was written of an image when it was prepared.
fn details(disk: &Path) -> Value {
    let details = read(&disk.with_extension(DETAILS)).unwrap_or_default();
    serde_json::from_slice(&details).unwrap_or_default()
}

/// The disks, without the files that describe them. One of those can be halfway, for a moment or since the
/// power was cut.
fn disks(paths: &Paths) -> Result<impl Iterator<Item = PathBuf>> {
    let files = fs::read_dir(&paths.images)?.flatten();
    let is_other = |kind: &OsStr| kind == DETAILS || kind == PARTIAL;
    let is_disk = move |path: &PathBuf| !path.extension().is_some_and(is_other) && !path.is_dir();
    Ok(files.map(|file| file.path()).filter(is_disk))
}

/// Space in MiB that getting an image needs for a while.
pub fn needed_disk(paths: &Paths, source: &Value, provider: &str) -> u64 {
    match ready(paths, source, provider) {
        Some(_) => 0,
        None => {
            let size = source["size-mib"].as_u64().unwrap_or(0);
            match source["disk-mib"].as_u64() {
                // The installer is read where it is, unless it is another computer that reads it.
                Some(disk) if source["format"] == "iso" => {
                    let file = Path::new(source["path"].as_str().unwrap_or_default());
                    let is_sent = provider == proxmox::NAME;
                    let sent = is_sent.then(|| fs::metadata(file).ok()).flatten();
                    disk + sent.map_or(0, |file| file.len() >> 20)
                }
                Some(disk) => size + disk,
                None => size * GROWTH,
            }
        }
    }
}

/// Memory in MiB that getting an image needs for a while.
pub fn needed_memory(source: &Value) -> u64 {
    match source["format"] == "iso" {
        true => unattended::memory_mib(&source["installation"]),
        false => 0,
    }
}

pub fn ensure(
    paths: &Paths,
    provider: &dyn Provider,
    image: &Value,
    source: &Value,
    lab: &Lab,
    work: &Work,
) -> Result<PathBuf> {
    if let Some(ready) = ready(paths, source, provider.name()) {
        if provider.has(&ready)? {
            return Ok(ready);
        }
        // Someone has deleted it from there, or it is another server.
        remove_disk(&ready)?;
    }
    let staging = paths.staging.join(unique());
    fs::create_dir_all(&staging)?;
    let made = bring(provider, source, &staging, lab, work);
    let placed = made.and_then(|made| place(paths, provider, image, source, made));
    let _ = remove_folder(&staging);
    placed
}

/// Puts an image with the others. What says which one it is goes first, because without it nobody would
/// know what it is, nor delete what it has elsewhere, and a power cut can come between the two.
fn place(
    paths: &Paths,
    provider: &dyn Provider,
    image: &Value,
    source: &Value,
    (made, disk): (PathBuf, Option<u64>),
) -> Result<PathBuf> {
    // One of the learner is not that of the certification, so it also says its file.
    let own = source["path"].as_str().map(Path::new);
    let own = own.and_then(|path| path.file_name()?.to_str());
    let title = [image["title"].as_str(), own];
    let title = title.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let mut details = json!({ "title": title, "environment": provider.name() });
    // The file of a container only says which one it is, and so does that of another computer.
    let size = (source["kind"] == "container").then(|| &source["size-mib"]);
    details["size-mib"] = json!(size);
    details["size"] = json!(provider.image_size(&made).unwrap_or(None));
    details["disk-mib"] = json!(disk);
    details["is-elsewhere"] = json!(provider.is_remote());
    for name in ["url", "checksum", "reference", "kind"] {
        details[name] = source[name].clone();
    }
    let path = paths.images.join(made.file_name().unwrap_or_default());
    let file = path.with_extension(DETAILS);
    write_whole(&file, details.to_string().as_bytes())?;
    place_synced(&made, &path)?;
    Ok(path)
}

/// Prepares an image apart. Gives also the MiB of its disk, if they are not known until it is here.
fn bring(
    provider: &dyn Provider,
    source: &Value,
    staging: &Path,
    lab: &Lab,
    work: &Work,
) -> Result<(PathBuf, Option<u64>)> {
    let text = |name: &str| source[name].as_str().unwrap_or_default();
    let packed = staging.join("download");
    let own = id(source, provider.name());
    if ["container", "cloud", "simulator"].contains(&text("kind")) {
        let reference = match text("kind") {
            "simulator" => text("node"),
            _ => text("reference"),
        };
        work.stage("download");
        // The program that downloads it would take it as one of its options.
        if reference.starts_with('-') {
            return Err(Error::new(Code::InvalidImage, reference));
        }
        work.log(reference);
        let pulled = provider.pull(reference, &staging.join(own), &mut |line| {
            if !line.is_empty() {
                work.log(line);
            }
            work.check()
        })?;
        return Ok((pulled, None));
    }
    let changed = |detail: String| Error::new(Code::ChangedImage, detail);
    if text("format") == "iso" {
        work.stage("verify");
        work.log(text("path"));
        let installer = Path::new(text("path"));
        let found = own::checksum(installer, work).map_err(|error| match error.code {
            Code::Files => changed(error.detail),
            _ => error,
        })?;
        if found.0 != text("checksum") {
            return Err(changed(found.0));
        }
        // It takes a lot of memory and of the disk.
        let _turn = work.turn(INSTALLATION)?;
        let installed = unattended::install(provider, source, &staging.join(own), lab, work)?;
        return Ok((installed, None));
    }
    if source["kind"] == "own" {
        work.stage("verify");
        work.log(text("path"));
        let file = File::open(text("path")).map_err(|error| changed(error.to_string()))?;
        let open = move |_: &str| Ok(file);
        save(text("path"), open, source, &packed, work).map_err(|error| match error.code {
            Code::InvalidImage => changed(error.detail),
            _ => error,
        })?;
    } else {
        work.stage("download");
        work.log(text("url"));
        save(text("url"), source::stream, source, &packed, work)?;
    }
    work.log(text("checksum"));

    work.stage("unpack");
    let packaging = source["packaging"].as_str().unwrap_or("none");
    let check = || {
        work.check()?;
        computer::check_disk(staging)
    };
    let format = text("format");
    let wanted = provider.format();
    let disk = staging.join("disk").with_extension(match (wanted, format) {
        (Format::Qcow2, _) => "qcow2",
        (Format::Vhd, "vhdx") => "vhdx",
        (Format::Vhd, _) => "vhd",
    });
    match format {
        "raw" => disk::unpack(&packed, packaging, check, |read| {
            Ok(disk::from_raw(read, &disk, wanted)?)
        })?,
        "vhd" | "vhdx" | "qcow2" => {
            let is_wanted = (format == "qcow2") == (wanted == Format::Qcow2);
            let unpacked = match is_wanted {
                true => disk.clone(),
                false => staging.join("unpacked"),
            };
            disk::unpack(&packed, packaging, check, |read| {
                let mut file = BufWriter::with_capacity(1024 * 1024, File::create(&unpacked)?);
                io::copy(read, &mut file)?;
                file.flush()?;
                Ok::<_, Error>(file.get_ref().sync_all()?)
            })?;
            // It could depend on another file, of this computer or of another one.
            match format {
                "qcow2" => disk::check_qcow2(&unpacked)?,
                _ => drop(disk::check_vhd(&unpacked, format == "vhdx")?),
            }
            if !is_wanted {
                disk::convert(&unpacked, &disk, wanted, check)?;
                work.discard(&unpacked);
            }
        }
        other => return Err(Error::new(Code::InvalidImage, other)),
    }
    work.discard(&packed);
    let size = disk::recognise(&disk).ok();
    let size = size.map(|found| found.size.div_ceil(1024 * 1024));

    work.stage("import");
    let mut say = |done, total| {
        work.progress(done, total);
        work.check()
    };
    let imported = provider.import(&disk, &staging.join(own), &mut say)?;
    Ok((imported, size))
}

/// Saves what there is in a place while it verifies it.
fn save<T: Read>(
    place: &str,
    open: impl FnOnce(&str) -> Result<T> + Send + 'static,
    source: &Value,
    target: &Path,
    work: &Work,
) -> Result<()> {
    let size = source["size-mib"].as_u64().unwrap_or(0) * 1024 * 1024;
    // The declared size is rounded.
    let limit = size + size / 10 + 2 * 1024 * 1024;
    let mut file = File::create(target)?;
    let (mut short, mut long) = (Sha256::new(), Sha512::new());
    let is_long = source["checksum"]
        .as_str()
        .is_some_and(|sum| sum.starts_with("sha512:"));
    let mut done = 0;
    let check = || work.check();
    source::pieces(place, open, check, |piece| {
        done += piece.len() as u64;
        if done > limit {
            return Err(Error::new(
                Code::InvalidImage,
                format!("more than {limit} B"),
            ));
        }
        match is_long {
            true => long.update(piece),
            false => short.update(piece),
        }
        file.write_all(piece)?;
        work.progress(done, size);
        Ok(())
    })?;
    let sum = match is_long {
        true => format!("sha512:{}", hexadecimal(&long.finalize())),
        false => format!("sha256:{}", hexadecimal(&short.finalize())),
    };
    if source["checksum"].as_str().map(str::to_lowercase) != Some(sum.clone()) {
        return Err(Error::new(
            Code::InvalidImage,
            format!("{} != {sum}", source["checksum"]),
        ));
    }
    Ok(file.sync_all()?)
}

/// Images on the disk and labs that are kept, with their size.
pub fn list_ready(paths: &Paths) -> Result<Vec<Value>> {
    let mut images = Vec::new();
    for path in disks(paths)? {
        let details = details(&path);
        // It can have just been deleted.
        let Ok(facts) = fs::metadata(&path) else {
            continue;
        };
        images.push(json!({
            "id": path.file_stem().map(|name| name.to_string_lossy()),
            "title": details["title"],
            "size": match (details["size"].as_u64(), details["size-mib"].as_u64()) {
                (Some(size), _) => json!(size),
                (_, Some(size)) => json!(size * 1024 * 1024),
                // The file here only says which one it is.
                _ if details["is-elsewhere"] == true => Value::Null,
                _ => json!(facts.len()),
            },
            // Those are of the account or of the simulator, and there is nothing to delete.
            "is-theirs": details["kind"] == "cloud" || details["kind"] == "simulator",
            "environment": details["environment"],
            // It is made again from the file of the learner, instead of being downloaded.
            "is-own": details["checksum"].is_string() && details["url"].is_null(),
        }));
    }
    for folder in kept::folders(paths)? {
        let id = folder.file_name().unwrap_or_default().to_string_lossy();
        images.push(json!({
            "id": id,
            "title": Kept::read(paths, &id).ok().map(|kept| kept.title),
            "size": folder_size(&folder),
            "is-lab": true,
        }));
    }
    images.sort_by_key(|image| image["title"].to_string());
    Ok(images)
}

/// The base of an image and the environment that prepared it, if it says so. It fails if it cannot be read now:
/// what it has in that environment would stay there.
pub fn origin(paths: &Paths, id: &str) -> Result<(PathBuf, String)> {
    let mut disks = disks(paths)?;
    let base = disks.find(|path| path.file_stem().is_some_and(|stem| *stem == *id));
    let base = base.ok_or_else(|| Error::new(Code::NotFound, id))?;
    let environment = match read(&base.with_extension(DETAILS)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => details(&base)["environment"].clone(),
    };
    Ok((base, environment.as_str().unwrap_or_default().to_string()))
}

/// Deletes an image. The disks of the labs depend on it, so whoever calls has checked that none does.
pub fn remove(paths: &Paths, id: &str) -> Result<()> {
    let entries = fs::read_dir(&paths.images)?.flatten();
    let own = entries.filter(|entry| entry.path().file_stem().is_some_and(|stem| *stem == *id));
    let mut found = false;
    for entry in own {
        match entry.path().is_dir() {
            true => remove_all(&entry.path())?,
            false => remove_disk(&entry.path())?,
        }
        found = true;
    }
    match found {
        true => Ok(()),
        false => Err(Error::new(Code::NotFound, id)),
    }
}

/// Deletes a file that can only be read.
fn remove_disk(path: &Path) -> Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)?;
    Ok(patiently(|| fs::remove_file(path))?)
}

/// Deletes a folder with files that can only be read, if it exists.
pub(super) fn remove_all(folder: &Path) -> Result<()> {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        remove_disk(&entry.path())?;
    }
    Ok(remove_folder(folder)?)
}

#[cfg(test)]
mod tests {
    use std::thread;

    use web_server::Response;

    use super::*;
    use crate::app::App;

    #[test]
    fn a_file_that_only_names_an_image_does_not_say_its_size() {
        let folder = std::env::temp_dir().join(unique());
        let app = App::open(&folder).unwrap();
        let write = |name: &str, details: Value| {
            let path = app.paths.images.join(name);
            fs::write(&path, "node-1").unwrap();
            fs::write(path.with_extension(DETAILS), details.to_string()).unwrap();
        };
        write("a.vhdx", json!({ "title": "a" }));
        write("b.name", json!({ "title": "b", "is-elsewhere": true }));
        write(
            "c.name",
            json!({ "title": "c", "is-elsewhere": true, "size": 7 }),
        );
        write(
            "d.name",
            json!({ "title": "d", "is-elsewhere": true, "kind": "cloud" }),
        );
        write("e.name", json!({ "title": "e", "kind": "simulator" }));
        let images = list_ready(&app.paths).unwrap();
        let sizes: Vec<_> = images.iter().map(|image| image["size"].clone()).collect();
        assert_eq!(sizes[..3], [json!(6), Value::Null, json!(7)]);
        // Nothing of those two is in any computer of the learner.
        let shown = app.labs().unwrap()["images"].clone();
        let shown: Vec<_> = list(&shown).iter().map(|image| &image["title"]).collect();
        assert_eq!(shown, ["a", "b", "c"]);
        drop(app);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_is_being_written_of_an_image_is_not_an_image() {
        let folder = std::env::temp_dir().join(unique());
        let paths = Paths::create(&folder).unwrap();
        let source = json!({ "checksum": "one" });
        let own = paths.images.join(id(&source, "hyper-v"));
        fs::write(own.with_extension(PARTIAL), "{").unwrap();
        assert!(ready(&paths, &source, "hyper-v").is_none());
        assert!(list_ready(&paths).unwrap().is_empty());
        let disk = own.with_extension("vhdx");
        fs::write(&disk, "disk").unwrap();
        assert_eq!(ready(&paths, &source, "hyper-v"), Some(disk));
        assert_eq!(list_ready(&paths).unwrap().len(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_download_is_only_accepted_if_it_is_the_announced_one() {
        let content = vec![7; 3 * 1024 * 1024];
        let listener = web_server::bind(0).unwrap();
        let url = format!("http://{}/disk", listener.local_addr().unwrap());
        let served = content.clone();
        thread::spawn(move || {
            web_server::serve(listener, move |_| {
                Response::new("application/octet-stream", served.clone())
            })
        });
        let folder = std::env::temp_dir().join(unique());
        let app = App::open(&folder).unwrap();
        let bring = |checksum: String, size: u64| {
            let source = json!({ "checksum": checksum, "size-mib": size });
            let place = "test";
            let _reservation = app.reserve(place).unwrap();
            app.record("exercise", "", |task| {
                let work = Work {
                    app: &app,
                    task,
                    place,
                    unreleased: &Default::default(),
                };
                work.stage("download");
                let target = folder.join("download");
                save(&url, source::stream, &source, &target, &work)
            })
        };
        let short = format!("sha256:{}", hexadecimal(&Sha256::digest(&content)));
        let long = format!("sha512:{}", hexadecimal(&Sha512::digest(&content)));
        bring(short.clone(), 3).unwrap();
        bring(long.to_uppercase().replace("SHA512", "sha512"), 3).unwrap();
        assert_eq!(fs::read(folder.join("download")).unwrap(), content);
        let wrong = bring(short.replace(['1', '2'], "3"), 3);
        assert_eq!(wrong.unwrap_err().code, Code::InvalidImage);
        assert_eq!(bring(short, 0).unwrap_err().code, Code::InvalidImage);
        drop(app);
        let _ = remove_folder(&folder);
    }
}
