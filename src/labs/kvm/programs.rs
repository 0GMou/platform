//! What is asked of the programs of QEMU and of the system.

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;

use super::{EMULATOR, VIEWER, once_free};
use crate::error::{Code, Error, Result};

pub(super) fn failed(what: &str, detail: impl std::fmt::Display) -> Error {
    Error::new(Code::Hypervisor, format!("{what}: {detail}"))
}

pub(super) fn run(program: &str, arguments: &[&str]) -> Result<String> {
    once_free(|| run_now(program, arguments))
}

/// Runs a program and returns what it says.
fn run_now(program: &str, arguments: &[&str]) -> Result<String> {
    let mut command = Command::new(program);
    let command = command.args(arguments).stdin(Stdio::null());
    let output = command.output().map_err(|error| failed(program, error))?;
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        false => Err(failed(
            program,
            String::from_utf8_lossy(&output.stderr).trim(),
        )),
    }
}

/// Version of QEMU, from what it says of itself.
pub(super) fn version(said: &str) -> Option<(u32, u32)> {
    let version = said.split("version ").nth(1)?;
    let mut parts = version.split(|c: char| !c.is_ascii_digit());
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// The newest model of a modern computer, by its exact name.
pub(super) fn model(said: &str) -> Option<&str> {
    let name = said.split("(alias of ").skip(1);
    let mut names = name.filter_map(|rest| rest.split(')').next());
    names.find(|name| name.starts_with("pc-q35-"))
}

pub(super) fn newest_model() -> Result<String> {
    let models = run(EMULATOR, &["-machine", "help"])?;
    let model = model(&models).ok_or_else(|| failed(EMULATOR, "no pc-q35"))?;
    Ok(model.to_string())
}

pub(super) fn viewer() -> Option<PathBuf> {
    let folders = std::env::var_os("PATH")?;
    let mut programs = std::env::split_paths(&folders).map(|folder| folder.join(VIEWER));
    programs.find(|program| program.is_file())
}

/// Someone has to know that a process ends, or it would stay as one that does nothing.
pub(super) fn reap(mut process: Child) {
    thread::spawn(move || process.wait());
}

/// Whether a process has ended and is still giving back its memory, which takes longer the more it had. It has
/// no order any more, and the last of its threads has not gone.
pub(super) fn is_leaving(process: i32) -> bool {
    let read = |what: &str| fs::read_to_string(format!("/proc/{process}/{what}"));
    let facts = read("status").unwrap_or_default();
    let fact = |name: &str| {
        let mut lines = facts.lines();
        lines.find_map(|line| Some(line.strip_prefix(name)?.trim()))
    };
    // The number could now belong to any other program.
    let is_ours = fact("Name:").is_some_and(|name| !name.is_empty() && EMULATOR.starts_with(name));
    let has_order = read("cmdline").is_ok_and(|order| order.bytes().any(|byte| byte != 0));
    let is_gone =
        fact("State:").is_some_and(|state| state.starts_with('Z')) && fact("Threads:") == Some("1");
    is_ours && !has_order && !is_gone
}

pub(super) fn kill(process: i32) {
    // SAFETY: it only sends a signal.
    unsafe { libc::kill(process, libc::SIGKILL) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_qemu_says_of_itself_is_understood() {
        let said = "QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)\nCopyright";
        assert_eq!(version(said), Some((8, 2)));
        assert_eq!(version("QEMU emulator version 10.2.1"), Some((10, 2)));
        assert_eq!(version(""), None);
        let said = "pc                   Standard PC (i440FX + PIIX, 1996) (alias of pc-i440fx-8.2)\n\
                    q35                  Standard PC (Q35 + ICH9, 2009) (alias of pc-q35-8.2)\n\
                    pc-q35-8.2           Standard PC (Q35 + ICH9, 2009)\n";
        assert_eq!(model(said), Some("pc-q35-8.2"));
        assert_eq!(model("none"), None);
    }
}
