//! System images. Each one is downloaded, verified and converted once, and every lab that uses it
//! only keeps its own changes.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use standard::certification::{list, strings};

use super::disk::Format;
use super::provider::Provider;
use super::{Work, computer, disk, proxmox};
use crate::catalog::source;
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, hexadecimal, key, patiently, remove_folder, unique};

/// Longest silence of a server before giving up.
const SILENCE: Duration = Duration::from_secs(60);
/// Space that the preparation needs for each MiB of the download, which is compressed.
const GROWTH: u64 = 15;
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

fn sources<'a>(image: &'a Value, provider: &str) -> impl Iterator<Item = &'a Value> {
    let sources = list(&image["sources"]).iter();
    // The disks are converted here, and only from the formats that can be read.
    let is_known = move |format: &Value| match provider {
        proxmox::NAME => format == "raw" || format == "qcow2",
        _ => format != "iso",
    };
    sources.filter(move |source| match source["kind"].as_str() {
        Some("disk") => {
            is_known(&source["format"])
                && strings(&source["providers"]).any(|name| name == provider)
        }
        Some("container") => provider == "container",
        Some("cloud") => {
            let service = provider.strip_prefix("cloud:");
            service.is_some_and(|service| source["service"] == service)
        }
        _ => false,
    })
}

/// What tells an image from the others: its checksum, or the reference that has it. One that is in
/// another computer is not the same as the one that is in this one.
pub fn id(source: &Value, provider: &str) -> String {
    let own = source["checksum"].as_str().or(source["reference"].as_str());
    let own = own.unwrap_or_default();
    match provider {
        proxmox::NAME => key(&[own, provider]),
        _ => key(&[own]),
    }
}

/// The base of an image, when it is ready.
pub fn ready(paths: &Paths, source: &Value, provider: &str) -> Option<PathBuf> {
    let name = id(source, provider);
    let mut disks = disks(paths).ok()?;
    disks.find(|path| path.file_stem().is_some_and(|stem| *stem == *name))
}

/// The disks, without the files that describe them.
fn disks(paths: &Paths) -> Result<impl Iterator<Item = PathBuf>> {
    let files = fs::read_dir(&paths.images)?.flatten();
    let is_disk = |path: &PathBuf| path.extension().is_none_or(|kind| kind != DETAILS);
    Ok(files.map(|file| file.path()).filter(is_disk))
}

/// Space in MiB that getting an image needs for a while.
pub fn needed_disk(paths: &Paths, source: &Value, provider: &str) -> u64 {
    match ready(paths, source, provider) {
        Some(_) => 0,
        None => source["size-mib"].as_u64().unwrap_or(0) * GROWTH,
    }
}

pub fn ensure(
    paths: &Paths,
    provider: &dyn Provider,
    image: &Value,
    source: &Value,
    work: &Work,
) -> Result<PathBuf> {
    if let Some(ready) = ready(paths, source, provider.name()) {
        if provider.has(&ready)? {
            return Ok(ready);
        }
        // Someone has deleted it from there, or it is another server.
        fs::remove_file(ready)?;
    }
    let staging = paths.staging.join(unique());
    fs::create_dir_all(&staging)?;
    let result = bring(paths, provider, source, &staging, work);
    let _ = remove_folder(&staging);
    let path = result?;
    let title = image["title"].as_str().unwrap_or_default();
    let mut details = json!({ "title": title, "environment": provider.name() });
    // The file of a container only says which one it is.
    let size = (source["kind"] == "container").then(|| &source["size-mib"]);
    details["size-mib"] = json!(size);
    for name in ["url", "checksum", "reference"] {
        details[name] = source[name].clone();
    }
    // It is only for showing the list. Without it, the image still works.
    let _ = fs::write(path.with_extension(DETAILS), details.to_string());
    Ok(path)
}

fn bring(
    paths: &Paths,
    provider: &dyn Provider,
    source: &Value,
    staging: &Path,
    work: &Work,
) -> Result<PathBuf> {
    let text = |name: &str| source[name].as_str().unwrap_or_default();
    let packed = staging.join("download");
    work.stage("download");
    let keep = |imported: PathBuf| {
        let ready = paths.images.join(imported.file_name().unwrap_or_default());
        patiently(|| fs::rename(&imported, &ready))?;
        Ok(ready)
    };
    let own = id(source, provider.name());
    if source["kind"] == "container" || source["kind"] == "cloud" {
        let reference = text("reference");
        // The program that downloads it would take it as one of its options.
        if reference.starts_with('-') {
            return Err(Error::new(Code::InvalidImage, reference));
        }
        work.log(reference);
        return keep(provider.pull(reference, &staging.join(own), &mut |line| {
            if !line.is_empty() {
                work.log(line);
            }
            work.check()
        })?);
    }
    work.log(text("url"));
    download(source, &packed, work)?;
    work.log(text("checksum"));

    work.stage("unpack");
    let packaging = source["packaging"].as_str().unwrap_or("none");
    let check = || {
        work.check()?;
        computer::check_disk(staging)
    };
    let format = text("format");
    let wanted = provider.format();
    let disk = staging.join("disk").with_extension(match (format, wanted) {
        ("vhdx", _) => "vhdx",
        (_, Format::Vhd) => "vhd",
        (_, Format::Qcow2) => "qcow2",
    });
    match format {
        "raw" => disk::unpack(&packed, packaging, |read| {
            disk::from_raw(read, &disk, wanted, check)
        })?,
        "vhd" | "vhdx" => {
            copy_unpacked(&packed, packaging, &disk, check)?;
            // It could depend on another file, of this computer or of another one.
            disk::check_vhd(&disk, format == "vhdx")?;
        }
        "qcow2" if wanted == Format::Qcow2 => {
            copy_unpacked(&packed, packaging, &disk, check)?;
            // It could depend on another file of the server.
            disk::check_qcow2(&disk)?;
        }
        "qcow2" => {
            let unpacked = staging.join("disk.qcow2");
            copy_unpacked(&packed, packaging, &unpacked, check)?;
            disk::from_qcow2(&unpacked, &disk, check)?;
            fs::remove_file(unpacked)?;
        }
        other => return Err(Error::new(Code::InvalidImage, other)),
    }
    fs::remove_file(packed)?;

    work.stage("import");
    let mut say = |done, total| {
        work.progress(done, total);
        work.check()
    };
    keep(provider.import(&disk, &staging.join(own), &mut say)?)
}

fn copy_unpacked(
    packed: &Path,
    packaging: &str,
    target: &Path,
    check: impl Fn() -> Result<()>,
) -> Result<()> {
    disk::unpack(packed, packaging, |read| {
        let mut file = File::create(target)?;
        let mut chunk = vec![0; 1024 * 1024];
        loop {
            check()?;
            match read.read(&mut chunk)? {
                0 => return Ok(file.sync_all()?),
                size => file.write_all(&chunk[..size])?,
            }
        }
    })
}

/// Saves the download while it verifies it. The reading goes in its own thread, so that a server that
/// says nothing cannot prevent cancelling.
fn download(source: &Value, target: &Path, work: &Work) -> Result<()> {
    let url = source["url"].as_str().unwrap_or_default().to_string();
    let size = source["size-mib"].as_u64().unwrap_or(0) * 1024 * 1024;
    // The declared size is rounded.
    let limit = size + size / 10 + 2 * 1024 * 1024;
    let (sender, receiver) = sync_channel::<Result<Vec<u8>>>(16);
    thread::spawn(move || {
        let mut body = match source::stream(&url) {
            Ok(body) => body,
            Err(error) => return drop(sender.send(Err(error))),
        };
        loop {
            let mut chunk = vec![0; 256 * 1024];
            let message = match body.read(&mut chunk) {
                Ok(0) => return,
                Ok(read) => {
                    chunk.truncate(read);
                    Ok(chunk)
                }
                Err(error) => Err(Error::new(Code::Offline, format!("{url}: {error}"))),
            };
            let failed = message.is_err();
            if sender.send(message).is_err() || failed {
                return;
            }
        }
    });
    let mut file = File::create(target)?;
    let (mut short, mut long) = (Sha256::new(), Sha512::new());
    let is_long = source["checksum"]
        .as_str()
        .is_some_and(|sum| sum.starts_with("sha512:"));
    let (mut done, mut heard) = (0, Instant::now());
    loop {
        work.check()?;
        let chunk = match receiver.recv_timeout(Duration::from_millis(500)) {
            Ok(chunk) => chunk?,
            Err(RecvTimeoutError::Timeout) if heard.elapsed() < SILENCE => continue,
            Err(RecvTimeoutError::Timeout) => {
                return Err(Error::new(Code::Offline, "the server does not answer"));
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        heard = Instant::now();
        done += chunk.len() as u64;
        if done > limit {
            return Err(Error::new(Code::TooLarge, format!("more than {limit} B")));
        }
        match is_long {
            true => long.update(&chunk),
            false => short.update(&chunk),
        }
        file.write_all(&chunk)?;
        work.progress(done, size);
    }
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

/// Images on the disk, with their size.
pub fn list_ready(paths: &Paths) -> Result<Vec<Value>> {
    let mut images = Vec::new();
    for path in disks(paths)? {
        let details = fs::read(path.with_extension(DETAILS)).ok();
        let details: Value = details
            .and_then(|content| serde_json::from_slice(&content).ok())
            .unwrap_or_default();
        images.push(json!({
            "id": path.file_stem().map(|name| name.to_string_lossy()),
            "title": details["title"],
            "size": match details["size-mib"].as_u64() {
                Some(size) => size * 1024 * 1024,
                None => fs::metadata(&path)?.len(),
            },
        }));
    }
    images.sort_by_key(|image| image["title"].to_string());
    Ok(images)
}

/// The base of an image and the environment that prepared it.
pub fn origin(paths: &Paths, id: &str) -> Result<(PathBuf, String)> {
    let mut disks = disks(paths)?;
    let base = disks.find(|path| path.file_stem().is_some_and(|stem| *stem == *id));
    let base = base.ok_or_else(|| Error::new(Code::NotFound, id))?;
    let details = fs::read(base.with_extension(DETAILS)).unwrap_or_default();
    let details: Value = serde_json::from_slice(&details).unwrap_or_default();
    let environment = details["environment"].as_str().unwrap_or_default();
    Ok((base, environment.to_string()))
}

/// Deletes an image. The disks of the labs depend on it, so whoever calls has checked that none does.
pub fn remove(paths: &Paths, id: &str) -> Result<()> {
    let entries = fs::read_dir(&paths.images)?.flatten();
    let own = entries.filter(|entry| entry.path().file_stem().is_some_and(|stem| *stem == *id));
    let mut found = false;
    for entry in own {
        let mut permissions = entry.metadata()?.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(entry.path(), permissions)?;
        patiently(|| fs::remove_file(entry.path()))?;
        found = true;
    }
    match found {
        true => Ok(()),
        false => Err(Error::new(Code::NotFound, id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::http::{self, Response};

    #[test]
    fn a_download_is_only_accepted_if_it_is_the_announced_one() {
        let content = vec![7; 3 * 1024 * 1024];
        let listener = http::bind(0).unwrap();
        let url = format!("http://{}/disk", listener.local_addr().unwrap());
        let served = content.clone();
        thread::spawn(move || {
            http::serve(listener, move |_| {
                Response::new("application/octet-stream", served.clone())
            })
        });
        let folder = std::env::temp_dir().join(unique());
        let app = App::open(&folder).unwrap();
        let bring = |checksum: String, size: u64| {
            let source = json!({ "url": url, "checksum": checksum, "size-mib": size });
            let place = "test";
            let _reservation = app.reserve(place).unwrap();
            app.record("exercise", "", |task| {
                let work = Work {
                    app: &app,
                    task,
                    place,
                };
                work.stage("download");
                download(&source, &folder.join("download"), &work)
            })
        };
        let short = format!("sha256:{}", hexadecimal(&Sha256::digest(&content)));
        let long = format!("sha512:{}", hexadecimal(&Sha512::digest(&content)));
        bring(short.clone(), 3).unwrap();
        bring(long.to_uppercase().replace("SHA512", "sha512"), 3).unwrap();
        assert_eq!(fs::read(folder.join("download")).unwrap(), content);
        let wrong = bring(short.replace(['1', '2'], "3"), 3);
        assert_eq!(wrong.unwrap_err().code, Code::InvalidImage);
        assert_eq!(bring(short, 0).unwrap_err().code, Code::TooLarge);
        drop(app);
        let _ = remove_folder(&folder);
    }
}
