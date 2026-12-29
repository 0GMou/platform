//! What the application also uses of the program that goes inside the machines.

use std::time::Duration;

/// The one of the application and the one of a machine have to be the same.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The longest answer, with the end of its line. What is after it is not read.
pub const ANSWER_LIMIT: u64 = 16 * 1024 * 1024;

/// Time to answer, apart from what each order takes. The application waits for a little longer.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// How long an order can take, once it is known how long it has taken to begin: whoever enters for the first
/// time waits for their folder to be made. Without anything, nobody waits anymore for what it would do.
pub fn left(begun: Duration, timeout: Duration) -> Option<Duration> {
    let left = PATIENCE.saturating_add(timeout).checked_sub(begun)?;
    (!left.is_zero()).then(|| left.min(timeout))
}

/// Why the record of the programs that people use may not have them all. The page has words for each one.
pub mod gap {
    /// The system did not tell which programs were used for some time.
    pub const AUDIT: &str = "audit";
    /// Something that was written cannot be read.
    pub const DISK: &str = "disk";
    /// Windows no longer has everything that it had written.
    pub const LOG: &str = "log";
    /// There were too many. Even so, the first use of each program is always there.
    pub const ROOM: &str = "room";

    pub const ALL: [&str; 4] = [AUDIT, DISK, LOG, ROOM];
}

/// What says if a password is the one of an account. It is part of how almost every Linux checks them, with
/// all the ways in which they are kept.
pub const PASSWORD_CHECKERS: [&str; 2] = ["/usr/sbin/unix_chkpwd", "/sbin/unix_chkpwd"];

/// The program that reads a script, with its argument, as its first line says.
pub fn interpreter(script: &[u8]) -> Vec<String> {
    let first = script.split(|byte| *byte == b'\n').next();
    let first = String::from_utf8_lossy(first.unwrap_or_default());
    let Some(line) = first.strip_prefix("#!") else {
        return vec!["/bin/sh".into()];
    };
    // Everything after the program is only one argument, as the system does.
    let mut words = line.trim().splitn(2, char::is_whitespace);
    let words = [words.next(), words.next()].into_iter().flatten();
    words.map(|word| word.trim().to_string()).collect()
}

/// Whether someone waits in a port, from the lists of sockets of the kernel for a protocol.
pub fn is_open(sockets: &str, protocol: &str, port: u64) -> bool {
    // The state 0A is a socket that listens. In UDP there is no such thing, only sockets without a peer.
    let wanted = if protocol == "udp" { "07" } else { "0A" };
    sockets.lines().any(|line| {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let [_, local, _, state, ..] = parts[..] else {
            return false;
        };
        let own = local.rsplit(':').next();
        let own = own.and_then(|own| u64::from_str_radix(own, 16).ok());
        state == wanted && own == Some(port)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_that_begins_late_has_what_is_left() {
        let left = |begun, timeout| {
            let [begun, timeout] = [begun, timeout].map(Duration::from_secs);
            super::left(begun, timeout).map(|left| left.as_secs())
        };
        assert_eq!(left(0, 60), Some(60));
        assert_eq!(left(30, 60), Some(60));
        assert_eq!(left(40, 60), Some(50));
        assert_eq!([left(90, 60), left(100, 60)], [None, None]);
        // It is asked for without waiting for it.
        assert_eq!(left(1, 0), Some(0));
    }

    #[test]
    fn a_script_says_who_reads_it() {
        assert_eq!(interpreter(b"echo one"), ["/bin/sh"]);
        assert_eq!(interpreter(b"#!/bin/bash\necho"), ["/bin/bash"]);
        let several = interpreter(b"#! /usr/bin/env  python3 -u\n");
        assert_eq!(several, ["/usr/bin/env", "python3 -u"]);
    }

    #[test]
    fn a_port_is_open_when_something_listens() {
        let lines = "  sl  local_address rem_address   st\n   0: 00000000:1F90 00000000:0000 0A 0\n\
                     \x20  1: 0100007F:0050 0100007F:9999 01 0\n";
        assert!(is_open(lines, "tcp", 8080));
        assert!(!is_open(lines, "tcp", 80));
        assert!(!is_open(lines, "udp", 8080));
    }
}
