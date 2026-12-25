//! What a new machine reads in its first start: its user, the way in for the learner and the program
//! that answers the application.

use serde_json::{Value, json};

use super::lab::{Lab, Machine};
use super::{ACCESS_PORT, AGENT_PORT, iso};
use crate::embedded::BRAND;

pub const AGENT: &str = include_str!("../../guest/agent.py");
/// It is sent when it is needed, so that the machines of any version can run it.
pub const LINKS: &str = include_str!("../../guest/links.py");

fn name() -> &'static str {
    BRAND["identifier"].as_str().unwrap_or_default()
}

fn folder() -> String {
    format!("/usr/local/lib/{}", name())
}

pub fn agent_path() -> String {
    format!("{}/agent.py", folder())
}

pub fn agent_unit() -> String {
    format!("{}-agent.service", name())
}

/// Command that ends the sessions of the learner, and does not let new ones begin even if the machine
/// starts again.
pub fn close_access() -> String {
    let name = name();
    format!(
        "systemctl disable --now {name}-access.socket && systemctl stop '{name}-access@*.service'"
    )
}

/// Command that does not let the learner enter for a moment, nor stay if they already have. If nobody
/// opens it again, it does it by itself, unless it has been closed for good.
pub fn hold_access() -> String {
    let name = name();
    let socket = format!("{name}-access.socket");
    format!(
        "systemctl stop {socket} '{name}-access@*.service'; \
         (sleep 60; systemctl --quiet is-enabled {socket} && systemctl start {socket}) > /dev/null 2>&1 &"
    )
}

pub fn give_access() -> String {
    format!("systemctl start {}-access.socket", name())
}

/// Keys of a lab, in the format of SSH.
pub struct Keys {
    /// The one with which the learner enters.
    pub learner: String,
    /// Private and public keys with which the machines prove which one they are.
    pub machine: String,
}

/// The disc for `cloud-init`. `module` is what the system needs for the internal channel.
pub fn disc(lab: &Lab, machine: &Machine, keys: &Keys, module: Option<&str>) -> Vec<u8> {
    let declared = declared(lab, machine);
    let user_data = format!(
        "#cloud-config\n{}",
        user_data(declared, machine, keys, module)
    );
    let meta_data = json!({ "instance-id": machine.name, "local-hostname": machine.id });
    iso::build(
        "cidata",
        &[
            ("user-data", user_data.as_bytes()),
            ("meta-data", meta_data.to_string().as_bytes()),
            ("network-config", networks(machine).to_string().as_bytes()),
        ],
    )
}

/// The machine as the certification describes it.
pub fn declared<'a>(lab: &'a Lab, machine: &Machine) -> &'a Value {
    let machines = standard::certification::list(&lab.content["lab"]["machines"]);
    let found = machines.iter().find(|known| known["id"] == machine.id);
    found.unwrap_or(&Value::Null)
}

fn user_data(declared: &Value, machine: &Machine, keys: &Keys, module: Option<&str>) -> Value {
    let (name, folder) = (name(), folder());
    let has_access = declared["learner-access"] != false;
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
    let mut files = vec![
        file(agent_path(), "0644", AGENT.into()),
        file(
            format!("/etc/systemd/system/{}", agent_unit()),
            "0644",
            format!(
                "[Service]\n\
                 ExecStart=/usr/bin/python3 {folder}/agent.py {AGENT_PORT}\n\
                 Restart=always\n\
                 RestartSec=1\n\
                 [Install]\n\
                 WantedBy=multi-user.target\n"
            ),
        ),
    ];
    if let Some(secret) = &machine.secret {
        files.push(file(format!("{folder}/secret"), "0600", secret.clone()));
    }
    let mut commands = Vec::new();
    if let Some(module) = module {
        let path = format!("/etc/modules-load.d/{name}.conf");
        files.push(file(path, "0644", format!("{module}\n")));
        commands.push(vec!["modprobe", module]);
    }
    let mut units = vec![agent_unit()];
    if has_access {
        // Apart from the service of the machine, which can be part of an exercise.
        let learner = &machine.learner;
        files.extend([
            file(format!("{folder}/host_key"), "0600", keys.machine.clone()),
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
                     ListenStream=vsock::{ACCESS_PORT}\n\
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
        units.push(format!("{name}-access.socket"));
    }
    let enable: Vec<&str> = ["systemctl", "enable", "--now"]
        .into_iter()
        .chain(units.iter().map(String::as_str))
        .collect();
    commands.push(vec!["systemctl", "daemon-reload"]);
    commands.push(enable);
    json!({
        "users": [user],
        "ssh_pwauth": false,
        "manage_etc_hosts": "localhost",
        "package_update": false,
        "write_files": files,
        "runcmd": commands,
    })
}

fn networks(machine: &Machine) -> Value {
    let card = |hardware: &str, addresses: &[&str]| {
        let pairs = hardware.as_bytes().chunks(2).map(String::from_utf8_lossy);
        let hardware = pairs.collect::<Vec<_>>().join(":").to_lowercase();
        json!({
            "match": { "macaddress": hardware },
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
    let private = machine.cards.iter().enumerate().map(|(index, own)| {
        let settings = card(&own.hardware, &[&own.address]);
        (format!("card{index}"), settings)
    });
    let internet = machine.internet.iter();
    let internet = internet.map(|hardware| ("internet".to_string(), card(hardware, &[])));
    let cards: serde_json::Map<_, _> = private.chain(internet).collect();
    match cards.is_empty() {
        true => json!({ "config": "disabled" }),
        false => json!({ "version": 2, "ethernets": cards }),
    }
}

/// Settings with which the terminal of the learner enters each machine.
pub fn access(lab: &Lab, folder: &std::path::Path, proxy: impl Fn(&Machine) -> String) -> String {
    let path = |name: &str| folder.join(name).display().to_string().replace('\\', "/");
    let accessible = lab.machines.iter().filter(|machine| {
        declared(lab, machine)["learner-access"] != false && machine.key.is_some()
    });
    let hosts = accessible.map(|machine| {
        format!(
            "Host {id}\n\
             \x20 User {user}\n\
             \x20 HostKeyAlias lab\n\
             \x20 IdentityFile \"{key}\"\n\
             \x20 IdentitiesOnly yes\n\
             \x20 UserKnownHostsFile \"{known}\"\n\
             \x20 StrictHostKeyChecking yes\n\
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
