//! Turns Hyper-V on and lets the learner use it. Only an administrator can, so another process of the
//! application does it, after Windows asks. That process can do nothing else.

use std::io;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use super::{WITHOUT_WINDOW, system_program};
use crate::error::{Code, Error, Result};
use crate::system::administrator;
use crate::system::permission::Prepared;

/// Option with which the application starts that process. It is not for people.
pub const OPTION: &str = "--prepare-hyper-v";
/// The one that takes back what the other one gave.
pub const LEAVE_OPTION: &str = "--leave-hyper-v";
const SCRIPT: &str = include_str!("prepare.ps1");

pub fn ask() -> Result<Prepared> {
    let (next, is_new) = match run(OPTION)? {
        0 => ("ready", false),
        3 => ("sign-out", true),
        4 => ("restart", false),
        5 => ("restart", true),
        code => return Err(refuse(io::Error::from_raw_os_error(code))),
    };
    Ok(Prepared { next, is_new })
}

/// Takes the learner out of those who can use Hyper-V.
pub fn leave() -> Result<()> {
    match run(LEAVE_OPTION)? {
        0 => Ok(()),
        code => Err(refuse(io::Error::from_raw_os_error(code))),
    }
}

fn refuse(error: io::Error) -> Error {
    Error::new(Code::HyperVNotPrepared, error)
}

fn run(option: &str) -> Result<i32> {
    let code = administrator::start(option).and_then(administrator::Process::wait);
    code.map_err(refuse)
}

/// What the other process does. Returns the code with which it has to end.
pub fn serve(leaves: bool) -> i32 {
    let script = format!("$leaves = ${leaves}\n{SCRIPT}");
    let done = Command::new(system_program(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(WITHOUT_WINDOW)
        .status();
    done.ok().and_then(|status| status.code()).unwrap_or(1)
}
