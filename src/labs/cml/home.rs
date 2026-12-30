//! The Cisco Modeling Labs that the application installs in this computer, from what the learner has
//! downloaded with their own account of Cisco. It is a lab like any other one, with a machine in which the
//! devices of the others are, so it is turned on, turned off and deleted as they are. It is only on while
//! someone uses it.

use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use codes::hexadecimal;
use serde_json::{Value, json};

use super::NAME;
use super::server::{Address, Server, Way};
use crate::app::App;
use crate::client::Fingerprint;
use crate::client::behind::{self, Door};
use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::install::{Installed, Version};
use crate::labs::guest::{self, Guest};
use crate::labs::lab::{self, Lab, Machine};
use crate::labs::provider::{Inventory, Kind, Power, Provider};
use crate::labs::{SIMULATOR_PORT, Work};
use crate::library::Content;
use crate::paths::random_bytes;
use crate::system::keys::Secret;

/// The lab, in the complete form of a certification.
const PLAN: &str = include_str!("../../../guest/simulator.json");
const SCRIPT: &str = include_str!("../../../guest/simulator.sh");
/// Name of the scenario in it.
const SCENARIO: &str = "simulator";
const USER: &str = "admin";
/// Folder of the machine in which the installation happens.
const FOLDER: &str = "/var/tmp/simulator";
const INSTALL_LIMIT: Duration = Duration::from_secs(60 * 60);
const START_LIMIT: Duration = Duration::from_secs(10 * 60);
/// How long the machine can say nothing while it is installed: its network starts again.
const SILENCE: Duration = Duration::from_secs(2 * 60);
const PAUSE: Duration = Duration::from_secs(2);
/// How long it stays on when nobody uses it.
const IDLE: Duration = Duration::from_secs(5 * 60);
const PART: usize = 8 * 1024 * 1024;
const LAST_LINES: usize = 20;

/// How the names of those files end.
pub const ENDINGS: &[&str] = &["zip", "pkg", "iso"];

/// What the learner downloads from Cisco: the program, and the images of the devices.
pub struct Files {
    program: PathBuf,
    images: PathBuf,
}

impl Files {
    /// Looks for them in a folder, by the names with which Cisco gives them.
    pub fn find(folder: &Path) -> Result<Self> {
        let entries = fs::read_dir(folder)?.flatten().map(|entry| entry.path());
        let mut paths: Vec<_> = entries.filter(|path| path.is_file()).collect();
        // With several versions, the last one.
        paths.sort();
        let find = |start: &str, endings: [&str; 2]| {
            let mut paths = paths.iter().rev();
            let found = paths.find(|path| {
                let name = path.file_name().unwrap_or_default();
                let name = name.to_string_lossy().to_lowercase();
                name.starts_with(start) && endings.iter().any(|ending| name.ends_with(ending))
            });
            found.cloned()
        };
        let program = find("cml2_", [".pkg", "pkg.zip"]);
        let images = find("refplat", [".iso", "iso.zip"]);
        match (program, images) {
            (Some(program), Some(images)) => Ok(Files { program, images }),
            (program, _) => {
                let missing = if program.is_none() {
                    "cml2_…pkg.zip"
                } else {
                    "refplat…iso.zip"
                };
                Err(Error::new(Code::NoCmlFiles, missing))
            }
        }
    }
}

/// Reads a file of Cisco, which can still be as it was downloaded: with its signature, in a ZIP.
fn open<T>(
    path: &Path,
    ending: &str,
    read: impl FnOnce(&mut dyn Read, u64) -> Result<T>,
) -> Result<T> {
    let invalid = |error: &dyn std::fmt::Display| {
        Error::new(Code::NoCmlFiles, format!("{}: {error}", path.display()))
    };
    let mut file = BufReader::new(File::open(path)?);
    if path
        .extension()
        .is_none_or(|end| !end.eq_ignore_ascii_case("zip"))
    {
        let size = file.get_ref().metadata()?.len();
        return read(&mut file, size);
    }
    let mut archive = zip::ZipArchive::new(file).map_err(|error| invalid(&error))?;
    let is_it = |index: &usize| {
        let name = archive.name_for_index(*index).and_then(|name| name.ok());
        name.is_some_and(|name| name.to_lowercase().ends_with(ending))
    };
    let index = (0..archive.len()).find(is_it);
    let index = index.ok_or_else(|| invalid(&ending))?;
    let mut entry = archive.by_index(index).map_err(|error| invalid(&error))?;
    let size = entry.size();
    read(&mut entry, size)
}

fn plan() -> Result<Content> {
    Ok(Content {
        key: String::new(),
        installed: Installed {
            catalog: String::new(),
            id: String::new(),
            title: String::new(),
            current: Version {
                version: String::new(),
                folder: String::new(),
            },
            previous: None,
            rejected: None,
        },
        language: String::new(),
        languages: Vec::new(),
        in_use: Arc::default(),
        resolved: serde_json::from_str(PLAN)?,
    })
}

/// How to reach the one of a lab, without using its network.
fn door(computer: Arc<dyn Provider>, machine: &Machine) -> Door {
    let key = machine.key.clone().unwrap_or_default();
    Arc::new(move |wait| {
        let opened = computer.connect(&key, SIMULATOR_PORT, wait);
        opened.map_err(|error| std::io::Error::other(error.detail))
    })
}

/// Where the one that the settings say is. `computers` are the environments of this computer.
pub fn address(labs: &Path, computers: &[Arc<dyn Provider>], settings: &Value) -> Result<Address> {
    let text = |name: &str| settings[name].as_str().unwrap_or_default();
    let missing = || Error::new(Code::NoConnection, NAME);
    let lab = Lab::read(&labs.join(text("lab"))).map_err(|_| missing())?;
    let mut computers = computers.iter();
    let computer = computers.find(|one| one.name() == lab.environment);
    let computer = computer.ok_or_else(missing)?.clone();
    let machine = lab.machines.first().ok_or_else(missing)?;
    let shown = Fingerprint::parse(text("fingerprint")).ok_or_else(missing)?;
    Ok(Address {
        way: Way::Inside(door(computer, machine), shown),
        user: text("user").to_string(),
    })
}

impl App {
    /// How the one of this computer is, with what is being done with it.
    pub(in crate::labs) fn simulator_view(&self, lab: Option<&Lab>) -> Value {
        let mut view = self.operation(&lab::place("", SCENARIO), &Inventory::default());
        view["lab"] = json!(lab.map(|lab| &lab.id));
        view["complete"] = json!(lab.is_some_and(|lab| lab.complete));
        view
    }

    /// The lab in which the one of this computer is, if it is whole.
    pub(in crate::labs) fn simulator(&self) -> Result<Option<Lab>> {
        let labs = lab::all(&self.paths)?.into_iter();
        Ok(labs.filter(|lab| lab.complete).find(Lab::is_simulator))
    }

    /// Installs it with the files that are in a folder.
    pub fn install_simulator(self: &Arc<Self>, folder: &str) -> Result<()> {
        let folder = PathBuf::from(folder.trim().trim_matches('"'));
        if !folder.is_absolute() {
            return Err(Error::new(Code::NotFound, folder.display()));
        }
        let files = Files::find(&folder)?;
        // The labs that are in another one would be lost.
        self.refuse_labs(NAME)?;
        if lab::every(&self.paths)?.iter().any(Lab::is_simulator) {
            return Err(Error::new(Code::LabsExist, NAME));
        }
        self.connections.check()?;
        let title = plan()?.resolved["certification"]["title"].clone();
        let title = title.as_str().unwrap_or_default().to_string();
        let place = lab::place("", SCENARIO);
        self.operate("simulator-install", place, title, move |app, work| {
            app.make_simulator(&files, work)
        })
    }

    fn make_simulator(&self, files: &Files, work: &Work) -> Result<()> {
        for file in [&files.program, &files.images] {
            work.log(&file.display().to_string());
        }
        let content = plan()?;
        let own = &content.resolved["labs"][SCENARIO]["providers"];
        let mut computers = self.environments.shared().filter(|one| {
            let is_own = standard::certification::strings(own).any(|name| name == one.name());
            is_own && one.kind() == Kind::Computer
        });
        let computer = computers.next();
        let computer = computer.ok_or_else(|| Error::new(Code::NoEnvironment, own))?;
        computer.check()?;
        let mut lab = self.describe_lab(&content, SCENARIO, None, &**computer)?;
        lab.save(&self.paths)?;
        let made = self
            .make_lab(&content, &mut lab, &**computer, guest::START_LIMIT, work)
            .and_then(|()| {
                // It is not whole yet, whatever happens to the application now.
                lab.complete = false;
                lab.save(&self.paths)?;
                self.fill_simulator(&lab, computer, files, work)?;
                lab.complete = true;
                lab.save(&self.paths)
            });
        if let Err(error) = made {
            if let Err(left) = self.destroy_lab(&lab, work) {
                work.log(&left.to_string());
            }
            return Err(error);
        }
        Ok(())
    }

    /// Puts the program in its machine, which is on, and keeps how to enter.
    fn fill_simulator(
        &self,
        lab: &Lab,
        computer: &Arc<dyn Provider>,
        files: &Files,
        work: &Work,
    ) -> Result<()> {
        let folder = lab.folder(&self.paths);
        let machine = &lab.machines[0];
        let guest = Guest::new(&**computer, lab, machine, &folder);
        work.stage("copy");
        for (file, ending, name) in [
            (&files.program, ".pkg", "program.pkg"),
            (&files.images, ".iso", "images.iso"),
        ] {
            open(file, ending, |read, size| {
                send(&guest, read, size, &format!("{FOLDER}/{name}"), work)
            })?;
        }

        work.stage("set-up");
        let word = || hexadecimal(&random_bytes::<16>());
        let key = Secret::new(word());
        let settings = settings(&key, &word(), &word(), &machine.id);
        let script = SCRIPT
            .replace("@name@", BRAND["identifier"].as_str().unwrap_or_default())
            .replace("@port@", &SIMULATOR_PORT.to_string());
        for (name, content) in [
            ("settings.json", settings.to_string()),
            ("install.sh", script),
        ] {
            let path = format!("{FOLDER}/{name}");
            let request = json!({ "do": "write", "path": path, "mode": "600" });
            guest.ask(&request, content.as_bytes())?;
        }
        follow(&guest, work)?;

        let door = door(computer.clone(), machine);
        let shown = behind::fingerprint(&door);
        let shown = shown.map_err(|error| Error::new(Code::NoAnswer, error))?;
        let address = Address {
            way: Way::Inside(door, shown),
            user: USER.to_string(),
        };
        let server = Server::enter(address, key.clone())?;
        // Without the images of the devices, it would be of no use.
        let images = server.get("image_definitions")?;
        let count = images.as_array().map_or(0, Vec::len);
        work.log(&format!("{count} images of devices"));
        if count == 0 {
            return Err(Error::new(Code::FailedSimulator, "it has no images"));
        }
        guest.ask(
            &json!({ "do": "run", "command": format!("rm -rf {FOLDER}"), "timeout": 60 }),
            &[],
        )?;
        let settings = json!({ "lab": lab.id, "user": USER, "fingerprint": shown.to_string() });
        self.connections.save(NAME, settings, &key)
    }

    /// Turns on the one of this computer, if that is where the machines of an environment are, and waits
    /// until it can be used.
    pub(in crate::labs) fn wake_simulator(
        &self,
        provider: &dyn Provider,
        work: &Work,
    ) -> Result<()> {
        // Two labs can need it at once.
        static TURN: Mutex<()> = Mutex::new(());
        if provider.name() != NAME {
            return Ok(());
        }
        let Some(lab) = self.simulator()? else {
            return Ok(());
        };
        let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
        let settings = self.connections.settings(NAME).unwrap_or_default();
        let computers: Vec<_> = self.environments.shared().cloned().collect();
        let address = address(&self.paths.labs, &computers, &settings)?;
        let enter = || Server::enter(address.clone(), self.connections.key(NAME)?);
        let computer = self.environments.get(&lab.environment)?;
        let found = computer.list(&lab.prefix())?.machines;
        let is_on = found.iter().any(|found| found.power == Power::On);
        if is_on && enter().is_ok() {
            return Ok(());
        }
        work.stage("simulator");
        self.start_machines(&lab, work)?;
        let start = Instant::now();
        loop {
            work.check()?;
            match enter() {
                Ok(_) => return Ok(()),
                Err(error) if start.elapsed() > START_LIMIT => return Err(error),
                Err(_) => thread::sleep(PAUSE),
            }
        }
    }

    /// Turns it off when it has not been used for a while. `idle` is since when.
    pub(in crate::labs) fn rest_simulator(self: &Arc<Self>, idle: &mut Option<Instant>) {
        match self.is_simulator_idle() {
            Ok(Some(lab)) => {
                let since = *idle.get_or_insert_with(Instant::now);
                if since.elapsed() > IDLE {
                    *idle = None;
                    let _ = self.change_power(&lab.id, "off");
                }
            }
            _ => *idle = None,
        }
    }

    /// The lab in which it is, if it is on and nothing uses it.
    fn is_simulator_idle(&self) -> Result<Option<Lab>> {
        let Some(lab) = self.simulator()? else {
            return Ok(None);
        };
        if self.is_busy() {
            return Ok(None);
        }
        let is_on = |environment: &str, prefix: &str| -> Result<bool> {
            let found = self.environments.get(environment)?.list(prefix)?;
            Ok(found.machines.iter().any(|one| one.power != Power::Off))
        };
        let is_idle = is_on(&lab.environment, &lab.prefix())? && !is_on(NAME, &lab::mark())?;
        Ok(is_idle.then_some(lab))
    }

    /// Keeps what the devices have before the machine in which they are is turned off.
    pub(in crate::labs) fn save_devices(&self, lab: &Lab) -> Result<()> {
        if !lab.is_simulator() || !lab.complete {
            return Ok(());
        }
        let labs = lab::every(&self.paths)?.into_iter();
        let labs = labs.filter(|other| other.environment == NAME && other.complete);
        // One that fails does not leave the others without being kept.
        let saved: Vec<_> = labs.map(|other| self.save_machines(&other)).collect();
        saved.into_iter().collect()
    }
}

/// What the program of Cisco reads when it is configured without anyone in front of it.
fn settings(key: &Secret, system: &str, cluster: &str, host: &str) -> Value {
    json!({
        "admins": {
            "controller": { "username": USER, "password": key.reveal() },
            "system": { "username": "sysadmin", "password": system },
        },
        "cluster_interface": "",
        "compute_secret": cluster,
        "controller_name": host,
        "copy_iso_to_disk": false,
        "hostname": host,
        "interactive": false,
        "is_cluster": false,
        "is_compute": true,
        "is_configured": false,
        "is_controller": true,
        "primary_interface": "",
        "skip_primary_bridge": true,
        "ssh_server": false,
        "use_ipv4_dhcp": true,
    })
}

/// Takes a file into the machine.
fn send(guest: &Guest, read: &mut dyn Read, size: u64, path: &str, work: &Work) -> Result<()> {
    let mut done = 0;
    let mut part = Vec::with_capacity(PART);
    loop {
        work.check()?;
        part.clear();
        Read::take(&mut *read, PART as u64).read_to_end(&mut part)?;
        if part.is_empty() && done > 0 {
            return Ok(());
        }
        let request = json!({ "do": "write", "path": path, "append": done > 0 });
        guest.ask(&request, &part)?;
        if part.is_empty() {
            return Ok(());
        }
        done += part.len() as u64;
        work.progress(done, size);
    }
}

/// Starts the installation and waits until it ends, showing what it says.
fn follow(guest: &Guest, work: &Work) -> Result<()> {
    let run = |command: &str| {
        guest.ask(
            &json!({ "do": "run", "command": command, "timeout": 60 }),
            &[],
        )
    };
    // It does not depend on the program that answers here, which could start again.
    run(&format!(
        "systemd-run --collect sh -c 'bash {FOLDER}/install.sh > {FOLDER}/log 2>&1; echo $? > {FOLDER}/result'"
    ))?;
    let (start, mut heard) = (Instant::now(), Instant::now());
    let (mut read, mut last) = (0, Vec::new());
    loop {
        work.check()?;
        thread::sleep(PAUSE);
        // The result is asked for first, so that nothing is written after what is read here.
        let said = run(&format!(
            "cat {FOLDER}/result 2> /dev/null || echo -; tail -n +{} {FOLDER}/log",
            read + 1
        ));
        let said = match said {
            Ok(said) => said["output"].as_str().unwrap_or_default().to_string(),
            Err(error) if heard.elapsed() > SILENCE => return Err(error),
            Err(_) => continue,
        };
        heard = Instant::now();
        let (result, log) = said.split_once('\n').unwrap_or_default();
        // The last line can be halfway.
        let whole = if result == "-" {
            log.rfind('\n').map_or(0, |end| end + 1)
        } else {
            log.len()
        };
        for line in log[..whole].lines() {
            read += 1;
            work.log(line);
            last.push(line.to_string());
        }
        last.drain(..last.len().saturating_sub(LAST_LINES));
        match result {
            "-" if start.elapsed() < INSTALL_LIMIT => {}
            "0" => return Ok(()),
            _ => return Err(Error::new(Code::FailedSimulator, last.join("\n"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn the_files_of_cisco_are_found_as_they_are_downloaded() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        fs::create_dir(&folder).unwrap();
        let lacks = |name: &str| {
            let error = Files::find(&folder).err().unwrap();
            assert_eq!(error.code, Code::NoCmlFiles);
            assert!(error.detail.starts_with(name), "{}", error.detail);
        };
        lacks("cml2_");
        // The other one of the program is for another kind of installation.
        fs::write(folder.join("cml2_f_2.11.0-4_amd64-4-iso.zip"), "").unwrap();
        lacks("cml2_");
        let program = folder.join("cml2_f_2.11.0-4_amd64-4-pkg.zip");
        let mut archive = zip::ZipWriter::new(File::create(&program).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in [("README", "no"), ("cml2_f.pkg", "yes"), ("sign.pem", "no")] {
            archive.start_file(name, options).unwrap();
            archive.write_all(content.as_bytes()).unwrap();
        }
        archive.finish().unwrap();
        lacks("refplat");
        fs::write(folder.join("refplat-20261113-free.iso"), "images").unwrap();
        let files = Files::find(&folder).unwrap();
        assert_eq!(files.program, program);
        for (path, ending, wanted) in [
            (&files.program, ".pkg", "yes"),
            (&files.images, ".iso", "images"),
        ] {
            open(path, ending, |read, size| {
                let mut content = String::new();
                read.read_to_string(&mut content)?;
                assert_eq!((content.as_str(), size), (wanted, wanted.len() as u64));
                Ok(())
            })
            .unwrap();
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn its_lab_is_as_the_application_expects() {
        let content = plan().unwrap();
        let declared = &content.resolved["labs"][SCENARIO];
        let image = declared["machines"][0]["image"].as_str().unwrap();
        assert!(crate::labs::images::can_prepare(
            &content.resolved["images"][image]
        ));
        assert_eq!(
            content.resolved["exercises"][SCENARIO]["scenario"],
            SCENARIO
        );
    }
}
