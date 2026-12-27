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
        [option, level] if *option == leaving::OPTION => {
            Some(code(before_uninstalling(*level != leaving::NOBODY)))
        }
        _ => None,
    }
}

/// Ends the run that is open and asks the learner. It cannot be uninstalled if it says that it is not.
#[cfg(windows)]
fn before_uninstalling(can_ask: bool) -> bool {
    use super::folder::close;
    use crate::system::leaving::can_go;
    crate::paths::default_root().is_none_or(|root| close(&root).is_ok() && can_go(&root, can_ask))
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
