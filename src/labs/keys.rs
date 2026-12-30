//! Keys of a lab. They are made with the tools of SSH of the system, which also protect them as its
//! own client demands.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::seed::Keys;
use crate::error::{Code, Error, Result};
use crate::paths::{patiently, write_synced};

/// Makes the keys of a lab in its folder: the learner's one, and that of its machines, which only
/// leaves here its public part.
pub fn create(folder: &Path) -> Result<Keys> {
    let learner = make(&folder.join("learner"))?;
    let host = folder.join("host");
    let public = make(&host)?;
    let machine = fs::read_to_string(&host)?;
    for file in [&host, &host.with_extension("pub")] {
        patiently(|| fs::remove_file(file))?;
    }
    write_synced(
        &folder.join("known_hosts"),
        format!("lab {public}\n").as_bytes(),
    )?;
    Ok(Keys { learner, machine })
}

fn make(file: &Path) -> Result<String> {
    let mut command = Command::new(program("ssh-keygen"));
    command
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "lab", "-f"])
        .arg(file)
        .stdin(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        super::hyperv::WITHOUT_WINDOW,
    );
    let missing = |error: &dyn std::fmt::Display| Error::new(Code::NoAccessTool, error);
    let output = command.output().map_err(|error| missing(&error))?;
    if !output.status.success() {
        return Err(missing(&String::from_utf8_lossy(&output.stderr)));
    }
    // Without it nobody enters the machines, not even after a power cut.
    fs::File::options().write(true).open(file)?.sync_all()?;
    let public = fs::read_to_string(file.with_extension("pub"))?;
    Ok(public.trim().to_string())
}

/// A path as the settings of SSH have it, which change what goes after each "%". The terminal of Git takes
/// each "\" out.
pub fn written(path: &Path) -> String {
    let path = path.display().to_string().replace('%', "%%");
    match cfg!(windows) {
        true => path.replace('\\', "/"),
        false => path,
    }
}

/// The client with which a machine is entered.
pub fn client() -> PathBuf {
    program("ssh")
}

fn program(name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let own = super::hyperv::system_program(&format!(r"OpenSSH\{name}.exe"));
        if own.is_file() {
            return own;
        }
    }
    name.into()
}
