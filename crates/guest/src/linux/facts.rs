//! What there is in the machine. The users are asked to the tools of the system, which know the ones that
//! are in other places, such as a directory.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, TcpStream};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, chown};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use super::said;
use crate::Result;
use crate::agent::{number, text};

/// Where the system looks for how to start its services.
const UNITS: [&str; 4] = [
    "/etc/systemd/system",
    "/run/systemd/system",
    "/usr/lib/systemd/system",
    "/lib/systemd/system",
];
const FILE_LIMIT: u64 = 8 * 1024 * 1024;
/// Whoever tries to reach something waits this long.
const PATIENCE: Duration = Duration::from_secs(3);

pub struct User {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
    pub shell: String,
}

/// A line of what the system knows, by a name or by a number.
fn entry(kind: &str, key: &str) -> Result<Option<Vec<String>>> {
    let line = said("getent", &[kind, "--", key])?;
    Ok(line.map(|line| line.split(':').map(str::to_string).collect()))
}

impl User {
    pub fn find(name: &str) -> Result<Option<Self>> {
        let Some(line) = entry("passwd", name)? else {
            return Ok(None);
        };
        // The tool also takes a number, which is not the name of anyone.
        if line[0] != name && name.parse::<u32>().is_ok() {
            return Ok(None);
        }
        let [name, _, uid, gid, _, home, shell] = &line[..] else {
            return Err(format!("{name} is not whole").into());
        };
        Ok(Some(User {
            name: name.clone(),
            uid: uid.parse()?,
            gid: gid.parse()?,
            home: home.clone(),
            shell: shell.clone(),
        }))
    }

    pub fn groups(&self) -> Result<Vec<u32>> {
        let groups = said("id", &["-G", "--", &self.name])?.unwrap_or_default();
        let groups = groups.split_whitespace().map(str::parse);
        Ok(groups.collect::<std::result::Result<_, _>>()?)
    }

    /// Nothing if the machine has no way to know it.
    fn has_password(&self, password: &str) -> Result<Option<bool>> {
        let mut checkers = guest::PASSWORD_CHECKERS.into_iter();
        let Some(checker) = checkers.find(|path| Path::new(path).exists()) else {
            return Ok(None);
        };
        let mut child = Command::new(checker)
            .args([&self.name, "nonull"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let written = [password.as_bytes(), b"\0"].concat();
        if let Some(mut input) = child.stdin.take() {
            // It does not read it if the user has none.
            let _ = input.write_all(&written);
        }
        Ok(Some(child.wait()?.success()))
    }
}

/// The name of a number, or the number itself if it has none.
fn name(kind: &str, number: u32) -> Result<String> {
    let number = number.to_string();
    let found = entry(kind, &number)?;
    Ok(found.map_or(number, |line| line[0].clone()))
}

pub fn user(request: &Value) -> Result<Value> {
    let Some(user) = User::find(text(request, "name")?)? else {
        return Ok(json!({ "exists": false }));
    };
    let groups = user.groups()?.into_iter().map(|group| name("group", group));
    let has_password = match request["password"].as_str().filter(|one| !one.is_empty()) {
        Some(password) => user.has_password(password)?,
        None => Some(false),
    };
    Ok(json!({
        "exists": true,
        "uid": user.uid,
        "group": name("group", user.gid)?,
        "groups": groups.collect::<Result<Vec<_>>>()?,
        "home": user.home,
        "shell": user.shell,
        "password": has_password,
    }))
}

pub fn group(request: &Value) -> Result<Value> {
    let name = text(request, "name")?;
    let is_name = |line: &Vec<String>| line[0] == name || name.parse::<u32>().is_err();
    let Some(line) = entry("group", name)?.filter(is_name) else {
        return Ok(json!({ "exists": false }));
    };
    let gid: u32 = line.get(2).ok_or("it is not whole")?.parse()?;
    Ok(json!({ "exists": true, "gid": gid }))
}

/// What the system says of a service. It also says it with how it ends, which is not a failure.
fn ask_of(name: &str, question: &[&str]) -> Result<String> {
    let done = Command::new("systemctl")
        .args(question)
        .args(["--", name])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    Ok(String::from_utf8_lossy(&done.stdout).trim().to_string())
}

pub fn service(request: &Value) -> Result<Value> {
    let name = text(request, "name")?;
    let ask = |question: &[&str]| ask_of(name, question);
    let mut enabled = ask(&["is-enabled"])?;
    // It only says that it is another name of a service, which can be enabled or not.
    let own = match enabled.as_str() {
        "alias" => ask(&["show", "-p", "Id"])?.replacen("Id=", "", 1),
        _ => String::new(),
    };
    if !own.is_empty() {
        enabled = ask_of(&own, &["is-enabled"])?;
    }
    // It does not matter to the system that what has to start it does not exist.
    if enabled == "enabled" {
        let names = names(&ask)?;
        let mut starters = starters(&UNITS.map(Path::new), &names);
        let is_missing = |starter: &String| {
            ask_of(starter, &["show", "-p", "LoadState"])
                .is_ok_and(|state| state.ends_with("=not-found"))
        };
        if !starters.is_empty() && starters.iter().all(is_missing) {
            enabled = format!(
                "{enabled} ({}: not-found)",
                starters.pop_first().unwrap_or_default()
            );
        }
    }
    // It says the same of what is lost when the machine is turned off and of what is made in every start.
    if enabled == "enabled-runtime" {
        let names = names(&ask)?;
        if is_generated(Path::new("/run/systemd"), names.iter().map(String::as_str)) {
            enabled = "generated".into();
        }
    }
    Ok(json!({ "running": ask(&["is-active"])?, "enabled": enabled }))
}

/// All the names of a service.
fn names(ask: &impl Fn(&[&str]) -> Result<String>) -> Result<Vec<String>> {
    let names = ask(&["show", "-p", "Names"])?;
    let names = names.trim_start_matches("Names=").split_whitespace();
    Ok(names.map(str::to_string).collect())
}

/// What has to start a service, which is what the folders where its links are belong to.
fn starters(folders: &[&Path], names: &[String]) -> BTreeSet<String> {
    let all = folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok());
    let has_it = |folder: &Path| names.iter().any(|name| folder.join(name).is_symlink());
    let all = all
        .flatten()
        .flatten()
        .filter(|entry| has_it(&entry.path()));
    let starter = |entry: fs::DirEntry| {
        let name = entry.file_name().into_string().ok()?;
        let (starter, how) = name.rsplit_once('.')?;
        ["wants", "requires"]
            .contains(&how)
            .then(|| starter.to_string())
    };
    all.filter_map(starter).collect()
}

/// Whether a program that the system asks in every start makes something else start a service, which can
/// have several names.
fn is_generated<'a>(folder: &Path, mut names: impl Iterator<Item = &'a str>) -> bool {
    let places = ["generator", "generator.early", "generator.late"];
    let starts = places.iter().map(|place| fs::read_dir(folder.join(place)));
    let starts: Vec<_> = starts.flatten().flatten().flatten().collect();
    names.any(|name| {
        let mut starts = starts.iter();
        starts.any(|starts| starts.path().join(name).is_symlink())
    })
}

pub fn write(request: &Value, content: &[u8]) -> Result<Value> {
    let path = Path::new(text(request, "path")?);
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    // A large one comes in several parts.
    let is_part = request["append"] == true;
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .append(is_part)
        .truncate(!is_part)
        .open(path)?;
    file.write_all(content)?;
    if let Some(owner) = request["owner"].as_str().filter(|owner| !owner.is_empty()) {
        let user = User::find(owner)?.ok_or_else(|| format!("without the user {owner}"))?;
        chown(path, Some(user.uid), Some(user.gid))?;
    }
    // At the end, because a new owner takes away the special ones.
    if let Some(mode) = request["mode"].as_str().filter(|mode| !mode.is_empty()) {
        let mode = u32::from_str_radix(mode, 8)?;
        fs::set_permissions(path, Permissions::from_mode(mode))?;
    }
    Ok(json!({}))
}

pub fn file(request: &Value) -> Result<Value> {
    let path = Path::new(text(request, "path")?);
    let mut about = match path.symlink_metadata() {
        Ok(about) => about,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(json!({ "exists": false }));
        }
        Err(error) => return Err(error.into()),
    };
    let mut facts = json!({ "exists": true });
    let kind = about.file_type();
    facts["type"] = json!(match () {
        () if kind.is_symlink() => "link",
        () if kind.is_dir() => "directory",
        () if kind.is_file() => "file",
        () => "other",
    });
    if kind.is_symlink() {
        facts["target"] = json!(fs::read_link(path)?.to_string_lossy());
        // Everything else is of what it leads to, if it is there.
        about = path.metadata().unwrap_or(about);
    }
    facts["mode"] = json!(format!("{:o}", about.mode() & 0o7777));
    facts["owner"] = json!(name("passwd", about.uid())?);
    facts["group"] = json!(name("group", about.gid())?);
    // Only a regular file has an end: a device or a pipe could keep the reading waiting.
    let kind = about.file_type();
    if request["content"] == true && kind.is_file() && !kind.is_fifo() {
        let mut content = Vec::new();
        File::open(path)?
            .take(FILE_LIMIT)
            .read_to_end(&mut content)?;
        facts["content"] = json!(String::from_utf8_lossy(&content));
    }
    Ok(facts)
}

pub fn port(request: &Value) -> Result<Value> {
    let (protocol, port) = (text(request, "protocol")?, number(request, "port")?);
    // A machine can be without one of the two kinds of addresses.
    let is_open = ["", "6"].iter().any(|kind| {
        let sockets = fs::read_to_string(format!("/proc/net/{protocol}{kind}"));
        sockets.is_ok_and(|sockets| guest::is_open(&sockets, protocol, port))
    });
    Ok(json!({ "open": is_open }))
}

/// Refused, without a way to it or without an answer: for whoever tries, it is closed.
pub fn reach(request: &Value) -> Result<Value> {
    let (address, port) = (
        text(request, "address")?,
        number(request, "port")?.try_into()?,
    );
    let places: Vec<IpAddr> = match address.parse() {
        Ok(place) => vec![place],
        // The system can know its names by ways that this program does not.
        Err(_) => {
            let known = said("getent", &["ahosts", "--", address])?.unwrap_or_default();
            let known = known
                .lines()
                .filter_map(|line| line.split_whitespace().next());
            known.filter_map(|place| place.parse().ok()).collect()
        }
    };
    let is_open =
        |place: &IpAddr| TcpStream::connect_timeout(&(*place, port).into(), PATIENCE).is_ok();
    let mut places = places;
    places.dedup();
    Ok(json!({ "open": places.iter().any(is_open) }))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::super::temporary;
    use super::*;

    #[test]
    fn the_special_permissions_go_on_with_an_owner() {
        let own = said("id", &["-un"]).unwrap();
        let path = temporary().unwrap();
        let request = json!({ "path": path, "mode": "6750", "owner": own });
        write(&request, b"#!/bin/sh\n").unwrap();
        let facts = file(&request).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(facts["mode"], "6750");
    }

    #[test]
    fn what_starts_a_service_is_what_has_its_link() {
        let folder = temporary().unwrap();
        for (place, name) in [
            ("etc/multiuser.target.wants", "lost.service"),
            ("etc/multi-user.target.wants", "own.service"),
            ("run/other.service.requires", "nick.service"),
            // It is only a change of the service.
            ("etc/lost.service.d", "lost.service"),
        ] {
            let place = folder.join(place);
            fs::create_dir_all(&place).unwrap();
            symlink("/usr/lib/systemd/system/some.service", place.join(name)).unwrap();
        }
        // It has no link.
        fs::create_dir_all(folder.join("etc/timers.target.wants")).unwrap();
        fs::write(folder.join("etc/timers.target.wants/lost.service"), "").unwrap();
        let [etc, run, none] = ["etc", "run", "none"].map(|name| folder.join(name));
        let starters = |names: &[&str]| {
            let names: Vec<_> = names.iter().map(|name| name.to_string()).collect();
            let found = starters(&[&etc, &run, &none], &names);
            found.into_iter().collect::<Vec<_>>()
        };
        assert_eq!(starters(&["lost.service"]), ["multiuser.target"]);
        let both = ["multi-user.target", "other.service"];
        assert_eq!(starters(&["own.service", "nick.service"]), both);
        assert!(starters(&["unknown.service"]).is_empty());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn what_a_generator_starts_is_told_apart() {
        let folder = temporary().unwrap();
        for (place, name) in [
            ("generator/multi-user.target.wants", "made.service"),
            ("system/multi-user.target.wants", "lost.service"),
        ] {
            let place = folder.join(place);
            fs::create_dir_all(&place).unwrap();
            symlink("/usr/lib/systemd/system/some.service", place.join(name)).unwrap();
        }
        let is_generated = |names: &str| is_generated(&folder, names.split(' '));
        assert!(is_generated("made.service") && is_generated("other.service made.service"));
        assert!(!is_generated("lost.service"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
