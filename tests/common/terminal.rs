//! How this computer enters machines that are in another one.

use std::process::{Child, Command};

pub const SSH: &str = "ssh";

pub fn in_every_terminal(command: &str) -> Vec<(&'static str, Command)> {
    let terminals = ["sh", "bash"].map(|terminal| {
        let mut program = Command::new(terminal);
        program.args(["-c", command]);
        (terminal, program)
    });
    terminals.into()
}

/// The machines are not even in this computer.
pub fn kill_all(program: &Child) {
    let mut found = vec![program.id().to_string()];
    let mut next = 0;
    while let Some(number) = found.get(next) {
        let own = Command::new("ps")
            .args(["-o", "pid=", "--ppid", number])
            .output();
        let own = String::from_utf8(own.unwrap().stdout).unwrap();
        found.extend(own.split_whitespace().map(str::to_string));
        next += 1;
    }
    Command::new("kill").arg("-9").args(found).output().unwrap();
}
