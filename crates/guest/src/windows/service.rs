//! What a service of Windows has to say to the system.

use std::ffi::c_void;
use std::io;
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR};
use windows_sys::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
    SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE,
    SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus,
    StartServiceCtrlDispatcherW,
};
use windows_sys::core::PWSTR;

use super::complain;
use super::native::{checked, wide};
use crate::Result;

pub type Stop = Box<dyn Fn() + Send + Sync>;
/// It leaves everything on, and gives how to end it.
pub type Start = fn() -> Result<Stop>;

static START: OnceLock<Start> = OnceLock::new();
static STOP: OnceLock<Stop> = OnceLock::new();
/// The number that Windows gives to the service.
static NUMBER: OnceLock<usize> = OnceLock::new();

/// Lasts until the service is stopped.
pub fn run(start: Start) -> io::Result<()> {
    let _ = START.set(start);
    // Windows does not look at the name when there is only one in the program.
    let mut name = wide("");
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(serve),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table has its end, and lives until the service is stopped.
    checked(unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) })
}

unsafe extern "system" fn serve(_count: u32, _arguments: *mut PWSTR) {
    let name = wide("");
    // SAFETY: the function lives as much as the program.
    let number = unsafe { RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(obey), null_mut()) };
    let _ = NUMBER.set(number as usize);
    let start = START.get().map(|start| start());
    match start {
        Some(Ok(stop)) => {
            let _ = STOP.set(stop);
            say(SERVICE_RUNNING);
        }
        Some(Err(error)) => {
            complain(&error);
            // Without saying that it has stopped, so that Windows starts it again.
            std::process::exit(1);
        }
        None => {}
    }
}

fn say(state: SERVICE_STATUS_CURRENT_STATE) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: SERVICE_ACCEPT_STOP,
        ..SERVICE_STATUS::default()
    };
    if let Some(number) = NUMBER.get() {
        // SAFETY: the status lives until the call ends.
        unsafe { SetServiceStatus(*number as _, &raw const status) };
    }
}

unsafe extern "system" fn obey(
    order: u32,
    _kind: u32,
    _about: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    match order {
        SERVICE_CONTROL_STOP => {
            if let Some(stop) = STOP.get() {
                stop();
            }
            say(SERVICE_STOPPED);
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}
