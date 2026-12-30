//! What this program does when it is another one that starts it: the system, a machine or a terminal. None
//! of these options is for people.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::path::Path;
use std::process::ExitCode;

use crate::labs::{self, console};

/// Does it if it has been started for that.
pub fn run() -> Option<ExitCode> {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let arguments: Vec<_> = arguments.iter().map(OsString::as_os_str).collect();
    for_the_system(&arguments).or_else(|| for_a_terminal(&arguments))
}

fn code(is_right: bool) -> ExitCode {
    match is_right {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

fn ended<E: Display>(result: std::result::Result<(), E>) -> ExitCode {
    code(result.inspect_err(|error| eprintln!("{error}")).is_ok())
}

/// The first two run as administrator, so they do nothing else that anyone could ask for.
#[cfg(windows)]
fn for_the_system(arguments: &[&OsStr]) -> Option<ExitCode> {
    use crate::labs::hyperv::prepare;
    use crate::system::{cut, leaving};
    match arguments {
        [option, port, secret] if *option == cut::OPTION => {
            let (port, secret) = (port.to_str()?.parse().ok(), secret.to_str()?);
            Some(code(
                port.is_some_and(|port| cut::serve(port, secret).is_ok()),
            ))
        }
        // The codes of the errors of Windows do not fit in what an ExitCode can say.
        [option] if *option == prepare::OPTION => std::process::exit(prepare::serve(false)),
        [option] if *option == prepare::LEAVE_OPTION => std::process::exit(prepare::serve(true)),
        [option, moment] if *option == leaving::CHANGE => {
            Some(code(for_the_installer(moment, |_| None)))
        }
        [option, moment, level] if *option == leaving::UNINSTALL => {
            let can_ask = *level != leaving::NOBODY;
            let refusal = |root: &Path| leaving::refusal(root, can_ask);
            Some(code(for_the_installer(moment, refusal)))
        }
        _ => None,
    }
}

/// Ends the run that is open, and tells the installer if it has to stop. That is while this one goes on with
/// what it was doing in a lab. Any other failure is one more thing that installing it again can fix.
#[cfg(windows)]
fn for_the_installer(moment: &OsStr, refusal: impl Fn(&Path) -> Option<&'static str>) -> bool {
    use super::folder::close;
    use crate::error::Code;
    use crate::system::leaving::{forget, refuse};
    let moment = moment.to_string_lossy();
    forget(&moment);
    let refused = crate::paths::default_root().and_then(|root| match close(&root) {
        Err(error) if error.code == Code::Busy => Some("installer.busy"),
        _ => refusal(&root),
    });
    refused.is_none_or(|why| refuse(&moment, why))
}

/// The network of the machines, and the way in to each one.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn for_the_system(arguments: &[&OsStr]) -> Option<ExitCode> {
    use crate::labs::kvm;
    match arguments {
        [option, folder] if *option == kvm::network::OPTION => {
            Some(ended(kvm::network::serve(Path::new(folder))))
        }
        [option, machine, port] if *option == kvm::ENTER_OPTION => {
            let number = |text: &OsStr| text.to_str()?.parse().ok();
            Some(ended(kvm::enter(number(machine)?, number(port)?)))
        }
        _ => None,
    }
}

#[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
fn for_the_system(_: &[&OsStr]) -> Option<ExitCode> {
    None
}

/// Takes the terminal of the learner to a machine of another computer, or to the console of one.
fn for_a_terminal(arguments: &[&OsStr]) -> Option<ExitCode> {
    match arguments {
        [option, root, environment, machine, port] if *option == labs::ENTER_OPTION => {
            let port = port.to_str()?.parse().ok()?;
            let (environment, machine) = (environment.to_string_lossy(), machine.to_string_lossy());
            Some(ended(labs::enter(
                Path::new(root),
                &environment,
                &machine,
                port,
            )))
        }
        [option, root, environment, machine] if *option == console::OPTION => {
            let (environment, machine) = (environment.to_string_lossy(), machine.to_string_lossy());
            let entered = console::enter(Path::new(root), &environment, &machine);
            Some(ended(entered.map_err(|error| console::said(&error))))
        }
        _ => None,
    }
}
