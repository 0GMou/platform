//! Turns Hyper-V on and lets the learner use it. Only an administrator can, so another process of the
//! application does it, after Windows asks. That process can do nothing else.

use std::io;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use super::{WITHOUT_WINDOW, system_program};
use crate::error::{Code, Error, Result};
use crate::system::administrator;

/// Option with which the application starts that process. It is not for people.
pub const OPTION: &str = "--prepare-hyper-v";
const SCRIPT: &str = include_str!("prepare.ps1");

/// Returns what is left for the learner to do.
pub fn ask() -> Result<&'static str> {
    let refuse = |error: io::Error| Error::new(Code::HyperVNotPrepared, error);
    let code = administrator::start(OPTION).and_then(administrator::Process::wait);
    match code.map_err(refuse)? {
        0 => Ok("ready"),
        3 => Ok("sign-out"),
        4 => Ok("restart"),
        code => Err(refuse(io::Error::from_raw_os_error(code))),
    }
}

/// What the other process does. Returns the code with which it has to end.
pub fn serve() -> i32 {
    let done = Command::new(system_program(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            SCRIPT,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(WITHOUT_WINDOW)
        .status();
    done.ok().and_then(|status| status.code()).unwrap_or(1)
}
