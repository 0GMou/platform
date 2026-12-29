//! What a new machine reads in its first start: its user, the way in for the learner and the program
//! that answers the application.

use std::io::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use codes::hexadecimal;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};

use super::guest::is_by_console;
use super::lab::{Lab, Machine, written_hardware};
use super::provider::{Channel, Provider};
use super::{ACCESS_PORT, AGENT_PORT, agent, keys, plain, windows};
use crate::embedded::BRAND;
use crate::paths::random_bytes;

/// How the application enters a machine of a cloud.
const ENTER: &str = include_str!("../../guest/enter.sh");
const WAY: &str = include_str!("../../guest/way.sh");
pub const CONSOLE: &str = include_str!("../../guest/console.sh");

/// Address of the card by which a machine is reached, when it does not go to the internet.
pub const ENTRANCE: &str = "02FFFFFFFFFF";

pub fn name() -> &'static str {
    BRAND["identifier"].as_str().unwrap_or_default()
}

/// Where a machine has what the program of the application needs.
pub fn folder() -> String {
    format!("/usr/local/lib/{}", name())
}

/// Socket by which the learner enters, and file that says who will open it again.
fn door() -> (String, String) {
    let name = name();
    (format!("{name}-access.socket"), format!("/run/{name}-held"))
}

/// Command that ends the sessions of the learner, and does not let new ones begin even if the machine
/// starts again.
pub fn close_access() -> String {
    let ((socket, held), name) = (door(), name());
    format!(
        "rm -f {held}; systemctl disable --now {socket} && systemctl stop '{name}-access@*.service'"
    )
}

/// Command that does not let the learner enter for a moment, nor stay if they already have. If nobody
/// opens it again, it does it by itself, unless it has been closed for good or held again: a machine
/// that is saved meanwhile goes on waiting when it continues. The mark goes first, because whoever still
/// waits from the time before could open it while this ends the sessions.
pub fn hold_access() -> String {
    let ((socket, held), name) = (door(), name());
    format!(
        "mark=$(cat /proc/sys/kernel/random/uuid); echo $mark > {held}; \
         systemctl stop {socket}; systemctl stop '{name}-access@*.service'; \
         (sleep 60; grep -qx $mark {held} && systemctl start {socket}) > /dev/null 2>&1 &"
    )
}

/// Command that undoes it, also when it was closed for good.
pub fn open_access() -> String {
    let (socket, held) = door();
    format!("systemctl enable --now {socket} && rm -f {held}")
}

pub fn give_access() -> String {
    let (socket, held) = door();
    format!("systemctl start {socket} && rm -f {held}")
}

/// Command that opens the way in for the first time. Some systems do not know how to listen to the computer
/// that runs the machine, as those before systemd 234, or do not let theirs do it, as RHEL 8. There, the
/// program of the application takes to the socket whoever comes.
fn open_or_carry(socket: &str) -> String {
    let (carrier, place) = (carrier(), format!("{}/{ACCESS_PORT}", agent::sockets()));
    format!(
        "systemctl enable --now {socket} || {{ \
         sed -i 's|^ListenStream=.*|ListenStream={place}|' /etc/systemd/system/{socket}; \
         systemctl daemon-reload; systemctl reset-failed {socket}; \
         systemctl enable --now {socket} {carrier}; }}"
    )
}

/// The service that takes to the way in whoever comes from the computer that runs the machine.
fn carrier() -> String {
    format!("{}-carrier.service", name())
}

/// What the program of a machine asks for before obeying.
pub fn secret() -> String {
    hexadecimal(&random_bytes::<16>())
}

/// Keys of a lab, in the format of SSH.
pub struct Keys {
    /// The one with which the learner enters.
    pub learner: String,
    /// Private and public keys with which the machines prove which one they are.
    pub machine: String,
}

/// What the system reads in its first start: each file with its content.
pub type Files = Vec<(&'static str, String)>;

/// The disc that has them, for a machine. `more` is what is not text.
pub fn disc(
    lab: &Lab,
    machine: &Machine,
    files: &[(&str, String)],
    more: &[(&str, &[u8])],
) -> Vec<u8> {
    let files = files.iter();
    let files = files.map(|(name, content)| (*name, content.as_bytes()));
    let files: Vec<_> = files.chain(more.iter().copied()).collect();
    let label = match plain::is(lab, machine) {
        true => plain::LABEL,
        false => "cidata",
    };
    iso::build(label, &files)
}

pub fn files(lab: &Lab, machine: &Machine, keys: &Keys, provider: &dyn Provider) -> Files {
    if windows::is(lab, machine) {
        return windows::files(lab, machine, keys, provider);
    }
    let user_data = user_data(lab, machine, keys, provider);
    let networks = networks(machine, provider);
    if plain::is(lab, machine) {
        let script = plain::script(&machine.id, &user_data, &networks);
        return vec![(plain::SCRIPT, script)];
    }
    let meta_data = json!({ "instance-id": machine.name, "local-hostname": machine.id });
    vec![
        ("user-data", format!("#cloud-config\n{user_data}")),
        ("meta-data", meta_data.to_string()),
        ("network-config", networks.to_string()),
    ]
}

/// The machine as the certification describes it.
pub fn declared<'a>(lab: &'a Lab, machine: &Machine) -> &'a Value {
    let machines = standard::certification::list(&lab.content["lab"]["machines"]);
    let found = machines.iter().find(|known| known["id"] == machine.id);
    found.unwrap_or(&Value::Null)
}

fn user_data(lab: &Lab, machine: &Machine, keys: &Keys, provider: &dyn Provider) -> Value {
    let declared = declared(lab, machine);
    let channel = provider.channel();
    let (name, folder) = (name(), folder());
    let (own_place, access) = agent::places(channel);
    let has_access = declared["learner-access"] != false && !plain::is(lab, machine);
    let mut user = json!({
        "name": machine.learner,
        "gecos": machine.learner,
        "shell": "/bin/bash",
        "lock_passwd": true,
    });
    if has_access {
        user["ssh_authorized_keys"] = json!([keys.learner]);
    }
    if declared["learner-admin"] != false {
        user["sudo"] = json!("ALL=(ALL) NOPASSWD:ALL");
    }
    let file = |path: String, permissions: &str, content: String| json!({ "path": path, "permissions": permissions, "content": content });
    let mut files = vec![file(
        format!("/etc/systemd/system/{}", agent::unit()),
        "0644",
        agent::own_service(channel, provider.lease()),
    )];
    // It does not fit in what a cloud admits, so there the application puts it later.
    if channel != Channel::Entrance {
        let program = packed(agent::linux(provider.architecture()));
        let mut program = file(agent::path(), "0755", program);
        program["encoding"] = json!("gz+b64");
        files.push(program);
    }
    if let Some(secret) = &machine.secret {
        files.push(file(format!("{folder}/secret"), "0600", secret.clone()));
    }
    let mut commands = Vec::new();
    let mut units = vec![agent::unit()];
    let mut way_in = None;
    if channel == Channel::Line {
        let unit = format!("{name}-line.service");
        files.push(file(
            format!("/etc/systemd/system/{unit}"),
            "0644",
            agent::service(&format!("line {}", agent::sockets())),
        ));
        // There is only one line, and the one of QEMU would want it if the image had it.
        commands.push(vec![
            "systemctl",
            "mask",
            "--now",
            "qemu-guest-agent.service",
        ]);
        units.push(unit);
    }
    if channel == Channel::Entrance {
        let service = |name: String, command: String| {
            let content = format!(
                "[Service]\nExecStart={command}\nRestart=always\nRestartSec=1\n\
                 RuntimeDirectory=sshd\nRuntimeDirectoryPreserve=yes\n\
                 [Install]\nWantedBy=multi-user.target\n"
            );
            file(format!("/etc/systemd/system/{name}"), "0644", content)
        };
        let (way, application) = (
            format!("{name}-way.service"),
            format!("{name}-application.service"),
        );
        files.extend([
            file(format!("{folder}/enter.sh"), "0644", ENTER.into()),
            file(format!("{folder}/way.sh"), "0644", WAY.into()),
            service(way.clone(), format!("/bin/sh {folder}/way.sh")),
            // The application enters as the administrator, and can only talk with its own program.
            file(
                format!("{folder}/application_config"),
                "0644",
                format!(
                    "Port {AGENT_PORT}\n\
                     HostKey {folder}/host_key\n\
                     AuthorizedKeysFile {folder}/application_keys\n\
                     AllowUsers root\n\
                     PermitRootLogin forced-commands-only\n\
                     PasswordAuthentication no\n\
                     KbdInteractiveAuthentication no\n\
                     UsePAM no\n\
                     PidFile none\n"
                ),
            ),
            file(
                format!("{folder}/application_keys"),
                "0644",
                format!(
                    "restrict,command=\"/bin/sh {folder}/enter.sh {} {} {own_place}\" {}\n",
                    agent::path(),
                    agent::unit(),
                    keys.learner
                ),
            ),
            service(
                application.clone(),
                format!("/usr/sbin/sshd -D -f {folder}/application_config"),
            ),
        ]);
        units.extend([way, application]);
    }
    if has_access && matches!(channel, Channel::Direct(_)) {
        // It is only started where it is needed.
        let place = format!("{}/{ACCESS_PORT}", agent::sockets());
        files.push(file(
            format!("/etc/systemd/system/{}", carrier()),
            "0644",
            agent::service(&format!("carry {ACCESS_PORT} {place}")),
        ));
    }
    if let Channel::Direct(Some(module)) = channel {
        let path = format!("/etc/modules-load.d/{name}.conf");
        files.push(file(path, "0644", format!("{module}\n")));
        commands.push(vec!["modprobe", module]);
    }
    if has_access || channel == Channel::Entrance {
        files.push(file(
            format!("{folder}/host_key"),
            "0600",
            keys.machine.clone(),
        ));
    }
    if has_access {
        // Apart from the service of the machine, which can be part of an exercise.
        let learner = &machine.learner;
        files.extend([
            file(
                format!("{folder}/authorized_keys"),
                "0644",
                format!("{}\n", keys.learner),
            ),
            file(
                format!("{folder}/sshd_config"),
                "0644",
                format!(
                    "HostKey {folder}/host_key\n\
                     AuthorizedKeysFile {folder}/authorized_keys\n\
                     AllowUsers {learner}\n\
                     PasswordAuthentication no\n\
                     KbdInteractiveAuthentication no\n\
                     UsePAM yes\n\
                     PrintMotd no\n\
                     AcceptEnv LANG LC_*\n\
                     Subsystem sftp internal-sftp\n"
                ),
            ),
            file(
                format!("/etc/systemd/system/{name}-access.socket"),
                "0644",
                format!(
                    "[Socket]\n\
                     ListenStream={access}\n\
                     SocketMode=0600\n\
                     Accept=yes\n\
                     [Install]\n\
                     WantedBy=sockets.target\n"
                ),
            ),
            file(
                format!("/etc/systemd/system/{name}-access@.service"),
                "0644",
                format!(
                    "[Service]\n\
                     ExecStart=-/usr/sbin/sshd -i -f {folder}/sshd_config\n\
                     StandardInput=socket\n\
                     RuntimeDirectory=sshd\n\
                     RuntimeDirectoryPreserve=yes\n\
                     KillMode=process\n"
                ),
            ),
        ]);
        way_in = Some(format!("{name}-access.socket"));
    }
    let enable: Vec<&str> = ["systemctl", "enable", "--now"]
        .into_iter()
        .chain(units.iter().map(String::as_str))
        .collect();
    commands.push(vec!["systemctl", "daemon-reload"]);
    commands.push(enable);
    let open = way_in.map(|socket| match channel {
        Channel::Direct(_) => open_or_carry(&socket),
        _ => format!("systemctl enable --now {socket}"),
    });
    if let Some(open) = &open {
        commands.push(vec!["sh", "-c", open]);
    }
    json!({
        "users": [user],
        "ssh_pwauth": false,
        "manage_etc_hosts": "localhost",
        "package_update": false,
        "write_files": files,
        "runcmd": commands,
    })
}

/// As the first start of a machine admits what is not text.
fn packed(content: &[u8]) -> String {
    let mut packed = GzEncoder::new(Vec::new(), Compression::best());
    // Nothing can fail in the memory.
    let _ = packed.write_all(content);
    STANDARD.encode(packed.finish().unwrap_or_default())
}

fn networks(machine: &Machine, provider: &dyn Provider) -> Value {
    let card = |hardware: &str, addresses: &[&str]| {
        json!({
            "match": { "macaddress": written_hardware(hardware) },
            "addresses": addresses,
            // Losing the connection for a moment does not take away its address, nor the routes that
            // the learner has added.
            "ignore-carrier": !addresses.is_empty(),
            // Only the card that goes to the internet receives its address from outside.
            "dhcp4": addresses.is_empty(),
            "dhcp6": false,
            // The machine does not wait for it when it starts.
            "optional": true,
        })
    };
    // Those of a link are left as they are, because giving them an address is up to the exercise.
    let private = machine.cards.iter().enumerate();
    let private = private.filter(|(_, own)| own.host().is_some());
    let private = private.map(|(index, own)| {
        let settings = card(&own.hardware, &[&own.address]);
        (format!("card{index}"), settings)
    });
    // The one by which a machine of the cloud is reached also takes it to the internet.
    let entrance = provider.channel() == Channel::Entrance;
    let outside = match &machine.internet {
        None if entrance => Some(ENTRANCE),
        internet => internet.as_deref(),
    };
    let internet = outside.map(|hardware| {
        let settings = match provider.outside(hardware) {
            None => card(hardware, &[]),
            Some(outside) => {
                let written = |address: [u8; 4]| std::net::Ipv4Addr::from(address).to_string();
                let address = format!("{}/{}", written(outside.address), outside.size);
                let mut settings = card(hardware, &[&address]);
                if machine.internet.is_some() {
                    settings["gateway4"] = json!(written(outside.router));
                    settings["nameservers"] = json!({ "addresses": outside.names.map(written) });
                }
                settings
            }
        };
        ("internet".to_string(), settings)
    });
    let mut cards: serde_json::Map<_, _> = private.chain(internet).collect();
    if cards.is_empty() {
        // Without settings, some systems wait two minutes for a network that does not exist. This card
        // does not exist either, but nobody waits for it.
        let mut nobody = card("020000000000", &[]);
        nobody["dhcp4"] = json!(false);
        cards.insert("none".into(), nobody);
    }
    json!({ "version": 2, "ethernets": cards })
}

/// Whether the terminal of the learner enters a machine by SSH, if its environment has it.
pub fn is_entered(lab: &Lab, machine: &Machine) -> bool {
    declared(lab, machine)["learner-access"] != false
        && !machine.is_empty
        && machine.key.is_some()
        && !is_by_console(lab, machine)
}

/// Settings with which the terminal of the learner enters each machine.
pub fn access(lab: &Lab, folder: &std::path::Path, proxy: impl Fn(&Machine) -> String) -> String {
    let path = |name: &str| keys::written(&folder.join(name));
    let accessible = lab.machines.iter();
    let hosts = accessible
        .filter(|one| is_entered(lab, one))
        .map(|machine| {
            format!(
                "Host {id}\n\
             \x20 User {user}\n\
             \x20 HostKeyAlias lab\n\
             \x20 IdentityFile \"{key}\"\n\
             \x20 IdentitiesOnly yes\n\
             \x20 UserKnownHostsFile \"{known}\"\n\
             \x20 StrictHostKeyChecking yes\n\
             \x20 ConnectTimeout 60\n\
             \x20 ServerAliveInterval 15\n\
             \x20 LogLevel ERROR\n\
             \x20 ProxyCommand {proxy}\n",
                id = machine.id,
                user = machine.learner,
                key = path("learner"),
                known = path("known_hosts"),
                proxy = proxy(machine),
            )
        });
    hosts.collect()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::fs;
    use std::process::Command;

    use super::*;

    #[test]
    fn someone_is_taken_to_the_way_in_only_if_it_cannot_be_heard_from_outside() {
        let folder = std::env::temp_dir().join(format!("carried-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let [said, unit] = ["said", "one.socket"].map(|name| folder.join(name));
        let place = format!("ListenStream={}/{ACCESS_PORT}\n", agent::sockets());
        let outside = format!("ListenStream=vsock::{ACCESS_PORT}\n");
        // The system starts it only when it listens where it can.
        let system = |can: &str| {
            format!("systemctl() {{ echo \"$*\" >> \"$SAID\"; [ \"$1\" != enable ] || {can}; }}")
        };
        let open = |can: &str| {
            fs::write(&said, "").unwrap();
            fs::write(&unit, format!("[Socket]\n{outside}Accept=yes\n")).unwrap();
            let order = open_or_carry("one.socket");
            let order = order.replace("/etc/systemd/system", &folder.display().to_string());
            let mut shell = Command::new("/bin/sh");
            let script = format!("{}\n{order}", system(can));
            let ended = shell
                .args(["-c", &script])
                .env("SAID", &said)
                .env("UNIT", &unit)
                .status();
            let files = [&said, &unit].map(|path| fs::read_to_string(path).unwrap());
            (ended.unwrap().success(), files)
        };
        let (is_open, [said_then, unit_then]) = open("true");
        assert!(is_open && !said_then.contains("carrier") && unit_then.contains(&outside));
        let (is_open, [said_then, unit_then]) = open("grep -q =/ \"$UNIT\"");
        assert!(is_open && said_then.contains(&format!("one.socket {}", carrier())));
        assert_eq!(unit_then, format!("[Socket]\n{place}Accept=yes\n"));
        // Making the machine has to fail if nothing works.
        assert!(!open("false").0);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_machine_is_only_opened_for_the_last_time_that_it_was_held() {
        let folder = std::env::temp_dir().join(format!("held-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let said = folder.join("said");
        // Ending the sessions takes here longer than what is left of the wait of the time before.
        let system = "sleep() { command sleep 1; }\n\
             systemctl() { [ \"$1\" != stop ] || command sleep 0.7; echo \"$1\" >> \"$SAID\"; }";
        let opened = |orders: [String; 2]| {
            fs::write(&said, "").unwrap();
            let orders = orders.join("\n");
            let orders = orders.replace("/run/", &format!("{}/", folder.display()));
            let script = format!("{system}\n{orders}\ncommand sleep 2");
            let mut shell = Command::new("/bin/sh");
            let ended = shell.args(["-c", &script]).env("SAID", &said).status();
            assert!(ended.unwrap().success());
            let said = fs::read_to_string(&said).unwrap();
            said.lines().filter(|order| *order == "start").count()
        };
        assert_eq!(opened([hold_access(), hold_access()]), 1);
        assert_eq!(opened([hold_access(), give_access()]), 1);
        assert_eq!(opened([hold_access(), close_access()]), 0);
        fs::remove_dir_all(folder).unwrap();
    }
}
