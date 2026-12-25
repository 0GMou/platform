//! The labs with Windows, with the installers that whoever tries it has downloaded, because nobody else can
//! give them: `TEST_WINDOWS` is the folder where they are. The first time, each one takes a while to be
//! installed: `cargo test --test real windows:: -- --ignored --nocapture --test-threads=1`.

use std::path::{Path, PathBuf};
use std::{env, fs};

use serde_json::Value;

use crate::battery::{Bench, assert_nothing_left, empty_folder, mocks, with_others};

/// The installer whose name has a word, as Microsoft calls them.
fn installer(word: &str) -> PathBuf {
    let folder = env::var_os("TEST_WINDOWS").expect("TEST_WINDOWS is the folder of the installers");
    let files = fs::read_dir(folder).unwrap().flatten();
    let mut files = files.map(|file| file.path());
    let found = files.find(|path| {
        let name = path.file_name().unwrap().to_string_lossy().to_uppercase();
        name.contains(word) && name.ends_with(".ISO")
    });
    found.unwrap_or_else(|| panic!("no installer has {word} in its name"))
}

/// All of them in the same folder, to install each system only once.
fn open(folder: &Path, images: &[&str]) -> Bench {
    let bench = Bench::open_with(folder, &mocks(), "windows-office");
    for image in images {
        let word = if *image == "server" {
            "SERVER"
        } else {
            "CLIENT"
        };
        let path = installer(word);
        let chosen = bench
            .app
            .choose_image(&bench.certification, image, path.to_str().unwrap());
        chosen.unwrap();
        bench.wait();
    }
    bench.delete_labs();
    bench
}

fn assert_passed(attempt: &Value) {
    assert_eq!(attempt["points"], attempt["maximum"], "{attempt:#}");
}

/// How long the system will work, for whoever reads it.
fn tell_license(bench: &Bench, view: &Value, machine: usize) {
    bench.learner_in(
        view,
        machine,
        "cscript //nologo C:\\Windows\\System32\\slmgr.vbs /dlv",
    );
}

/// Each machine is in its network with the address that its file gives it.
fn assert_address(bench: &Bench, view: &Value, machine: usize, address: &str) {
    let ask = "(Get-NetIPAddress -InterfaceAlias office -AddressFamily IPv4).IPAddress";
    assert_eq!(bench.learner_in(view, machine, ask), address);
}

#[test]
#[ignore = "needs real machines"]
fn windows_server_from_beginning_to_end() {
    let _turn = with_others();
    let folder = empty_folder("windows");
    let bench = open(&folder, &["server"]);
    let view = bench.open_exercise("create-user");
    assert_eq!(bench.grade("create-user")["points"], 0.0);
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    let user = bench.app.lab(&id).unwrap().values["people"]["user"].clone();
    let whoami = bench.learner(
        &view,
        "hostname; whoami; [Environment]::OSVersion.VersionString",
    );
    assert!(whoami.to_lowercase().starts_with("server"), "{whoami}");
    assert_address(&bench, &view, 0, "192.168.77.10");
    tell_license(&bench, &view, 0);
    bench.learner(
        &view,
        &format!(
            "New-LocalUser {user} -Password (ConvertTo-SecureString Example-2025 -AsPlainText -Force); \
             Add-LocalGroupMember Archivists {user}"
        ),
    );
    assert_passed(&bench.grade("create-user"));

    let view = bench.open_exercise("share-archive");
    bench.app.save_point(&id, "Before").unwrap();
    bench.wait();
    bench.learner(
        &view,
        "New-Item -ItemType Directory C:\\Archive; \
         New-SmbShare -Name Archive -Path C:\\Archive -ReadAccess Everyone",
    );
    // It restarts it before looking.
    assert_passed(&bench.grade("share-archive"));
    let point = bench.labs()[0]["points"][0]["id"].clone();
    bench
        .app
        .restore_point(&id, point.as_str().unwrap())
        .unwrap();
    bench.wait();
    assert_eq!(bench.grade("share-archive")["points"], 0.0);
    for power in ["saved", "on", "restart", "off", "on"] {
        bench.say(power);
        bench.app.change_power(&id, power).unwrap();
        bench.wait();
        let view = bench.exercise("share-archive");
        if power != "saved" && power != "off" {
            assert_eq!(view["lab"]["machines"][0]["power"], "on");
            assert_eq!(bench.learner(&view, "'here'"), "here");
        }
    }
    bench.delete_labs();
    assert_nothing_left(&folder);
}

#[test]
#[ignore = "needs real machines"]
fn windows_client_from_beginning_to_end() {
    let _turn = with_others();
    let folder = empty_folder("windows");
    let bench = open(&folder, &["client"]);
    let view = bench.open_exercise("stop-printing");
    assert_address(&bench, &view, 0, "192.168.78.10");
    // Whoever opens its screen finds where to enter, and not the welcome.
    let welcome = "(Get-Process WWAHost -ErrorAction SilentlyContinue).Count";
    assert_eq!(bench.learner(&view, welcome), "0");
    assert_eq!(bench.grade("stop-printing")["points"], 0.0);
    tell_license(&bench, &view, 0);
    bench.learner(
        &view,
        "Set-Service Spooler -StartupType Disabled; Stop-Service Spooler -Force",
    );
    assert_passed(&bench.grade("stop-printing"));
    bench.delete_labs();
    assert_nothing_left(&folder);
}

#[test]
#[ignore = "needs real machines"]
fn windows_domain_from_beginning_to_end() {
    let _turn = with_others();
    let folder = empty_folder("windows");
    let bench = open(&folder, &["server", "client"]);
    let view = bench.open_exercise("create-account");
    let id = view["lab"]["id"].as_str().unwrap().to_string();
    let user = bench.app.lab(&id).unwrap().values["people"]["user"].clone();
    assert_address(&bench, &view, 0, "192.168.79.10");
    assert_address(&bench, &view, 1, "192.168.79.20");
    let domain = "(Get-CimInstance Win32_ComputerSystem).Domain";
    assert_eq!(bench.learner_in(&view, 1, domain), "vela.example");
    assert_eq!(bench.grade("create-account")["points"], 0.0);
    bench.learner_in(
        &view,
        0,
        &format!(
            "New-ADOrganizationalUnit Archive; \
             New-ADUser {user} -Path 'OU=Archive,DC=vela,DC=example' -Enabled $true \
             -AccountPassword (ConvertTo-SecureString Example-2025 -AsPlainText -Force)"
        ),
    );
    assert_passed(&bench.grade("create-account"));
    bench.app.change_power(&id, "restart").unwrap();
    bench.wait();
    assert_passed(&bench.grade("create-account"));
    bench.delete_labs();
    assert_nothing_left(&folder);
}
