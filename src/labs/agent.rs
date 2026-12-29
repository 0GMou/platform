//! The program that answers the application from inside the machines: what is put in each one, and how it
//! goes on there.

use std::time::Duration;

pub use guest::{ANSWER_LIMIT, PATIENCE, VERSION};

use super::provider::Channel;
use super::seed::{folder, name};
use super::{ACCESS_PORT, AGENT_PORT};

const X86_64: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/guest-linux-x86-64"));
const ARM64: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/guest-linux-arm64"));
pub const WINDOWS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/guest-windows-x86-64"));

/// That of Linux, for a processor as the standard calls it.
pub fn linux(architecture: &str) -> &'static [u8] {
    match architecture {
        "arm64" => ARM64,
        _ => X86_64,
    }
}

/// Where it is in a machine. In the other folder of the application, some distributions would not let it
/// do everything.
pub fn path() -> String {
    format!("/opt/{}/bin/agent", name())
}

pub fn unit() -> String {
    format!("{}-agent.service", name())
}

/// Where the programs of the application listen when it is another one that carries what they say.
pub fn sockets() -> String {
    format!("/run/{}", name())
}

/// Where it listens, and where the way in for the learner does.
pub fn places(channel: Channel) -> (String, String) {
    let sockets = sockets();
    match channel {
        Channel::Direct(_) => (AGENT_PORT.to_string(), format!("vsock::{ACCESS_PORT}")),
        Channel::Line => (
            format!("{sockets}/{AGENT_PORT}"),
            format!("{sockets}/{ACCESS_PORT}"),
        ),
        Channel::Entrance => (format!("{sockets}/{AGENT_PORT}"), ACCESS_PORT.to_string()),
    }
}

/// What starts it with the machine, doing one of the things that it does, and again if it ends, however
/// many times. A machine of a cloud receives it when it has already started.
///
/// What the steps leave working hangs from it, and goes on although it is changed for another one or the
/// system ends one of those programs because there is no memory left. The limit of starts has the name and
/// the place that the oldest systems know, which the newest ones still read.
pub fn service(what: &str) -> String {
    let path = path();
    format!(
        "[Unit]\nConditionPathExists={path}\n\
         [Service]\nExecStart={path} {what}\nRestart=always\nRestartSec=1\nStartLimitInterval=0\n\
         KillMode=process\nOOMPolicy=continue\n\
         [Install]\nWantedBy=multi-user.target\n"
    )
}

/// The service that answers the application.
pub fn own_service(channel: Channel, lease: Option<Duration>) -> String {
    let lease = lease.map(|lease| format!(" {}", lease.as_secs()));
    let (place, lease) = (places(channel).0, lease.unwrap_or_default());
    service(&format!("agent {} {place}{lease}", folder()))
}

/// Command that puts another one in its place, from the file in which it has been left.
pub fn replace(new: &str) -> String {
    let path = path();
    format!(
        "mv {new} {path}; ! command -v restorecon || restorecon -R {path}; \
         systemctl daemon-reload; systemctl restart {}",
        unit()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_steps_leave_working_does_not_end_with_the_agent() {
        let service = service("agent");
        let (_, own) = service.split_once("[Service]\n").unwrap();
        let own: Vec<_> = own
            .lines()
            .take_while(|line| !line.starts_with('['))
            .collect();
        for line in [
            "KillMode=process",
            "OOMPolicy=continue",
            "StartLimitInterval=0",
        ] {
            assert!(own.contains(&line), "{line}");
        }
    }
}
