//! What is different in the machines with Windows: how their system is installed, what each one reads in
//! its first start, and the orders that in the others are of Linux.

use std::fs;
use std::io::Read;
use std::path::PathBuf;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use standard::certification::{list, strings};

use super::lab::{Lab, Machine};
use super::provider::{Channel, Provider, Way};
use super::seed::{Files, Keys, declared, name};
use super::{ACCESS_PORT, AGENT_PORT, Work};
use crate::catalog::source;
use crate::engine::random::Random;
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, hexadecimal, patiently, unique};

const INSTALL: &str = include_str!("../../guest/windows/install.xml");
const INSTALL_COMMAND: &str = include_str!("../../guest/windows/install.cmd");
const DISK: &str = include_str!("../../guest/windows/disk.txt");
const FINISH: &str = include_str!("../../guest/windows/finish.ps1");
const GENERALIZE: &str = include_str!("../../guest/windows/generalize.xml");
const START: &str = include_str!("../../guest/windows/start.xml");
const START_SCRIPT: &str = include_str!("../../guest/windows/start.ps1");
const AGENT: &str = include_str!("../../guest/windows/agent.cs");
/// It is sent when the machine already answers.
pub const SETTLE: &str = include_str!("../../guest/windows/settle.ps1");
pub const LICENSE: &str = include_str!("../../guest/windows/license.ps1");

/// Name that Windows looks for in the root of every disc.
const ANSWERS: &str = "Autounattend.xml";
/// The same, once the system is installed.
const LATER_ANSWERS: &str = "Unattend.xml";
/// The language of a disk that does not say it.
const LANGUAGE: &str = "en-US";

/// The SSH server that Microsoft publishes. Windows does not bring one in every edition, and that of the
/// machine can be part of an exercise.
const SERVER: &str = "https://github.com/PowerShell/Win32-OpenSSH/releases/download/10.0.0.0p2-Preview/OpenSSH-Win64.zip";
const SERVER_CHECKSUM: &str = "23f50f3458c4c5d0b12217c6a5ddfde0137210a30fa870e98b29827f7b43aba5";
const SERVER_LIMIT: u64 = 16 * 1024 * 1024;

/// The port of the agent of QEMU in a machine of a server. The first one is that of its console.
const LINE: &str = "COM2";

/// Whether the application knows how to prepare the machines of an image.
pub fn can_prepare(image: &Value) -> bool {
    is_system(image) && image["initialization"] == "windows-unattend"
}

pub fn is_system(image: &Value) -> bool {
    image["os"] == "windows"
}

/// The image of a machine.
fn image<'a>(lab: &'a Lab, machine: &Machine) -> &'a Value {
    let id = declared(lab, machine)["image"].as_str().unwrap_or_default();
    &lab.content["images"][id]
}

pub fn is(lab: &Lab, machine: &Machine) -> bool {
    is_system(image(lab, machine))
}

/// The files with which the installer works alone, and with which it leaves the system ready.
pub fn installer(installation: &Value) -> Result<Vec<(&'static str, String)>> {
    let editions: Vec<_> = strings(&installation["editions"]).collect();
    let language = language_of(installation);
    // They go in a command.
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || " ().,-".contains(letter);
    let is_right = |text: &str| !text.is_empty() && text.chars().all(is_plain);
    if editions.is_empty()
        || !editions
            .iter()
            .chain([&language])
            .all(|text| is_right(text))
    {
        return Err(Error::new(Code::InvalidCertification, editions.join(", ")));
    }
    let names = editions.into_iter().flat_map(names_of);
    let names: Vec<_> = names.map(|name| format!("\"{name}\"")).collect();
    let answers = INSTALL.replace("@language@", language);
    let command = INSTALL_COMMAND
        .replace("@editions@", &names.join(" "))
        .replace("@language@", language);
    Ok(vec![
        (ANSWERS, answers.clone()),
        (LATER_ANSWERS, answers),
        ("install.cmd", command.replace('\n', "\r\n")),
        ("disk.txt", DISK.replace('\n', "\r\n")),
        ("finish.ps1", FINISH.into()),
        ("generalize.xml", GENERALIZE.into()),
    ])
}

/// How the complete edition and the one to evaluate it are called. For the exercises they are the same.
fn names_of(edition: &str) -> [String; 2] {
    const MARK: &str = " Evaluation";
    let complete = edition.replace(MARK, "");
    let place = complete.find(" (").unwrap_or(complete.len());
    let (start, end) = complete.split_at(place);
    [format!("{start}{MARK}{end}"), complete.clone()]
}

fn language_of(installation: &Value) -> &str {
    installation["language"].as_str().unwrap_or(LANGUAGE)
}

/// The language in which the system of an image is.
fn language(image: &Value) -> &str {
    let mut sources = list(&image["sources"]).iter();
    let installation = sources.find_map(|source| source.get("installation"));
    installation.map_or(LANGUAGE, language_of)
}

/// The group of the administrators, which has another name in each language.
fn administrators(language: &str) -> &'static str {
    match language.split('-').next().unwrap_or_default() {
        "es" | "pt" => "Administradores",
        "fr" => "Administrateurs",
        "de" => "Administratoren",
        "ru" => "Администраторы",
        _ => "Administrators",
    }
}

/// What a new machine reads in its first start.
pub fn files(lab: &Lab, machine: &Machine, keys: &Keys, provider: &dyn Provider) -> Files {
    let language = language(image(lab, machine));
    let keyboard = crate::system::keyboard();
    let way = provider.way();
    let answers = [
        ("@name@", name()),
        ("@host@", &machine.id),
        ("@learner@", &machine.learner),
        ("@language@", language),
        ("@keyboard@", keyboard.as_deref().unwrap_or(language)),
        ("@administrators@", administrators(language)),
        (
            "@password@",
            machine.password.as_deref().unwrap_or_default(),
        ),
        ("@way@", &way.as_ref().map(card).unwrap_or_default()),
    ];
    let answers = answers
        .iter()
        .fold(START.to_string(), |text, (mark, value)| {
            text.replace(mark, &escape(value))
        });
    let agent = json!({
        "name": name(),
        "secret": machine.secret,
        "agent-port": AGENT_PORT,
        "access-port": ACCESS_PORT,
        "way": way.map(|way| json!({ "from": way.from, "shift": way.shift })),
        "line": (provider.channel() == Channel::Line).then_some(LINE),
        "lease": provider.lease().map(|lease| lease.as_secs()),
    });
    let mut files = vec![
        // Which one it looks for depends on the version.
        (ANSWERS, answers.clone()),
        (LATER_ANSWERS, answers),
        ("start.ps1", START_SCRIPT.replace("@name@", name())),
        ("agent.cs", AGENT.into()),
        ("agent.json", agent.to_string()),
    ];
    if has_access(lab, machine) {
        files.extend([
            ("host_key", keys.machine.clone()),
            ("authorized_keys", format!("{}\n", keys.learner)),
            ("sshd_config", server_settings(&machine.learner)),
        ]);
    }
    files
}

/// Whether its desktop is shown. That of the others only has text, and they are entered from a terminal.
pub fn has_screen(lab: &Lab, machine: &Machine, provider: &dyn Provider) -> bool {
    is(lab, machine) && has_access(lab, machine) && provider.has_screens()
}

pub fn has_access(lab: &Lab, machine: &Machine) -> bool {
    declared(lab, machine)["learner-access"] != false
}

/// Only the internal channel leads to it. Anyone can enter with a password, because in a domain what one
/// does with a key does not reach the other machines.
fn server_settings(learner: &str) -> String {
    let folder = format!("__PROGRAMDATA__/{}", name());
    format!(
        "Port {ACCESS_PORT}\n\
         ListenAddress 127.0.0.1\n\
         HostKey {folder}/host_key\n\
         AuthorizedKeysFile none\n\
         PasswordAuthentication yes\n\
         KbdInteractiveAuthentication no\n\
         PidFile none\n\
         Subsystem sftp sftp-server.exe\n\
         Match User {learner},*\\{learner}\n\
         \x20 AuthorizedKeysFile {folder}/authorized_keys\n"
    )
}

/// The address of the card of the application, as Windows writes it.
fn card(way: &Way) -> String {
    let pairs = way.hardware.as_bytes().chunks(2);
    let pairs: Vec<_> = pairs.map(String::from_utf8_lossy).collect();
    pairs.join("-")
}

/// What the machine is told when it already answers.
pub fn settings(lab: &Lab, machine: &Machine, provider: &dyn Provider) -> Value {
    let cards = machine.cards.iter().map(
        |card| json!({ "name": card.network, "hardware": card.hardware, "address": card.address }),
    );
    let internet = machine.internet.as_deref().map(|hardware| {
        let mut card = json!({ "name": "internet", "hardware": hardware, "address": "" });
        if let Some(outside) = provider.outside(hardware) {
            let written = |address: [u8; 4]| address.map(|part| part.to_string()).join(".");
            card["address"] = json!(format!("{}/{}", written(outside.address), outside.size));
            card["router"] = json!(written(outside.router));
            card["names"] = json!(outside.names.map(written));
        }
        card
    });
    // It receives its address.
    let way = provider.way();
    let way =
        way.map(|way| json!({ "name": "application", "hardware": way.hardware, "address": "" }));
    json!({
        "learner": machine.learner,
        "admin": declared(lab, machine)["learner-admin"] != false,
        "cards": cards.chain(internet).chain(way).collect::<Vec<_>>(),
    })
}

/// A password that Windows admits. Without signs, because they change their place with the keyboard, nor
/// letters that look like others.
pub fn password(random: &mut Random) -> String {
    let mut some = |letters: &[u8], count: usize| -> String {
        (0..count)
            .map(|_| char::from(*random.pick(letters)))
            .collect()
    };
    [
        some(b"ABCDEFGHJKLMNPQRSTUVWXYZ", 1),
        some(b"abcdefghijkmnpqrstuvwxyz", 6),
        some(b"23456789", 5),
    ]
    .concat()
}

/// Where the program with which the learner enters is kept. Only what has been checked gets there.
pub fn kept_server(paths: &Paths) -> PathBuf {
    let version = &SERVER_CHECKSUM[..12];
    paths.cache.join(format!("windows-access-{version}.zip"))
}

/// It is downloaded once.
pub fn server(paths: &Paths, work: &Work) -> Result<Vec<u8>> {
    let kept = kept_server(paths);
    if let Ok(content) = fs::read(&kept) {
        return Ok(content);
    }
    work.stage("download");
    work.log(SERVER);
    let mut content = Vec::new();
    source::stream(SERVER)?
        .take(SERVER_LIMIT)
        .read_to_end(&mut content)
        .map_err(|error| Error::new(Code::Offline, error))?;
    if hexadecimal(&Sha256::digest(&content)) != SERVER_CHECKSUM {
        return Err(Error::new(Code::ChangedContent, SERVER));
    }
    let new = paths.staging.join(unique());
    fs::write(&new, &content)?;
    patiently(|| fs::rename(&new, &kept))?;
    Ok(content)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installer_answers_with_what_the_certification_asks_for() {
        let editions = [
            "Windows Server 2025 Standard (Desktop Experience)",
            "Windows 11 Pro",
        ];
        let files = installer(&json!({ "editions": editions, "language": "es-ES" })).unwrap();
        for (name, content) in &files {
            assert!(
                !content.contains("@editions@") && !content.contains("@language@"),
                "{name}"
            );
        }
        assert!(files[0].1.contains("<UILanguage>es-ES</UILanguage>"));
        let command = files.iter().find(|(name, _)| *name == "install.cmd");
        let command = &command.unwrap().1;
        // Either the complete one or the one to evaluate it.
        assert!(command.contains(
            "in (\"Windows Server 2025 Standard Evaluation (Desktop Experience)\" \
             \"Windows Server 2025 Standard (Desktop Experience)\" \
             \"Windows 11 Pro Evaluation\" \"Windows 11 Pro\") do"
        ));
        // What it is told is part of a command.
        for wrong in ["", "x\" & del", "%PATH%", "a\nb"] {
            assert!(
                installer(&json!({ "editions": [wrong] })).is_err(),
                "{wrong}"
            );
        }
    }

    #[test]
    fn the_commands_fit_in_the_answers() {
        for text in [INSTALL, START] {
            for part in text.split("<Path>").skip(1) {
                let command = part.split("</Path>").next().unwrap();
                assert!(command.replace("&amp;", "&").len() < 260, "{command}");
            }
        }
    }

    #[test]
    fn a_password_has_what_windows_asks_for() {
        let mut random = Random::new(7);
        let one = password(&mut random);
        assert_eq!(one.len(), 12);
        for kind in [char::is_uppercase, char::is_lowercase, char::is_numeric] {
            assert!(one.chars().any(kind), "{one}");
        }
        assert_ne!(one, password(&mut random));
    }
}
