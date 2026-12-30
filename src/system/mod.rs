//! What a mock exam needs from the computer and a page cannot do: a clock above every window, and
//! cutting the internet.

#[cfg(windows)]
pub mod administrator;
#[cfg(windows)]
pub mod awake;
#[cfg(windows)]
pub mod cut;
pub mod keys;
#[cfg(windows)]
pub mod leaving;
#[cfg(target_os = "linux")]
pub mod nft;
pub mod package;
pub mod permission;
#[cfg(windows)]
pub mod private;
pub mod run;
pub mod terminal;
#[cfg(any(windows, target_os = "linux"))]
mod timer;

use std::io;
use std::process::{Command, Stdio};

use crate::error::Result;
use permission::Prepared;

/// Tells the seconds that are left, or that there is no clock anymore.
pub type Clock = Box<dyn Fn() -> Option<i64> + Send>;

/// Internet is cut while it exists.
pub trait Cut: Send + Sync {
    /// Whether it is still cut. The helper that does it could have been closed.
    fn is_on(&self) -> bool;
}

pub trait Desktop: Send + Sync {
    fn has_timer(&self) -> bool;
    /// Shows a clock above every window until it has nothing to tell. The title is only read aloud.
    fn show_timer(&self, title: String, clock: Clock);

    fn can_cut(&self) -> bool;
    /// Leaves the whole computer without internet. The learner has to allow it.
    fn cut_internet(&self) -> Result<Box<dyn Cut>>;

    /// Turns Hyper-V on for the learner, who has to allow it.
    fn prepare_hyper_v(&self) -> Result<Prepared>;
}

/// Opens an address or a file with the program that the system has for it.
pub fn open(target: &str) -> io::Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    let command = command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn().map(drop)
}

/// The keyboard of the learner, as the answers of a Windows installer write it: language and layout.
#[cfg(windows)]
pub fn keyboard() -> Option<String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, GetKeyboardLayoutNameW,
    };
    let mut layout = [0; 9];
    // SAFETY: the buffer has the length that the function asks for.
    let (is_known, language) = unsafe {
        let is_known = GetKeyboardLayoutNameW(layout.as_mut_ptr()) != 0;
        (is_known, GetKeyboardLayout(0) as usize & 0xffff)
    };
    let layout = String::from_utf16_lossy(&layout[..layout.len() - 1]);
    is_known.then(|| format!("{language:04x}:{layout}"))
}

#[cfg(not(windows))]
pub fn keyboard() -> Option<String> {
    None
}

/// The computer in which the application runs.
pub struct Own;

#[cfg(windows)]
impl Desktop for Own {
    fn has_timer(&self) -> bool {
        true
    }

    fn show_timer(&self, title: String, clock: Clock) {
        std::thread::spawn(move || timer::show(&title, clock));
    }

    fn can_cut(&self) -> bool {
        // The Store does not admit programs that ask for the permission of an administrator.
        package::family().is_none()
    }

    fn cut_internet(&self) -> Result<Box<dyn Cut>> {
        cut::ask()
    }

    fn prepare_hyper_v(&self) -> Result<Prepared> {
        crate::labs::hyperv::prepare::ask()
    }
}

#[cfg(not(windows))]
impl Desktop for Own {
    #[cfg(target_os = "linux")]
    fn has_timer(&self) -> bool {
        timer::is_possible()
    }

    #[cfg(target_os = "linux")]
    fn show_timer(&self, title: String, clock: Clock) {
        std::thread::spawn(move || timer::show(&title, clock));
    }

    #[cfg(not(target_os = "linux"))]
    fn has_timer(&self) -> bool {
        false
    }

    #[cfg(not(target_os = "linux"))]
    fn show_timer(&self, _: String, _: Clock) {}

    #[cfg(target_os = "linux")]
    fn can_cut(&self) -> bool {
        nft::is_possible()
    }

    #[cfg(target_os = "linux")]
    fn cut_internet(&self) -> Result<Box<dyn Cut>> {
        nft::ask()
    }

    #[cfg(not(target_os = "linux"))]
    fn can_cut(&self) -> bool {
        false
    }

    #[cfg(not(target_os = "linux"))]
    fn cut_internet(&self) -> Result<Box<dyn Cut>> {
        Err(crate::error::Code::NoCut.into())
    }

    fn prepare_hyper_v(&self) -> Result<Prepared> {
        Err(crate::error::Code::HyperVNotPrepared.into())
    }
}
