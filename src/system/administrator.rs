//! Starts this program again as administrator, for the few things that only one can do. Windows asks the
//! learner each time.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::{env, io, mem, ptr, thread};

use windows_sys::Win32::Foundation::WAIT_FAILED;
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_HIDE};

pub struct Process(OwnedHandle);

impl Process {
    /// Waits until it ends, and returns its code.
    pub fn wait(self) -> io::Result<i32> {
        let mut code = 0;
        // SAFETY: the handle is open while this value lives.
        unsafe {
            let handle = self.0.as_raw_handle();
            if WaitForSingleObject(handle, INFINITE) == WAIT_FAILED
                || GetExitCodeProcess(handle, &mut code) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(code as i32)
    }
}

/// Fails if the learner does not accept.
pub fn start(parameters: &str) -> io::Result<Process> {
    let parameters = parameters.to_string();
    // The question needs a thread of its own, as Windows can use it for other things.
    let asked = thread::spawn(move || ask(&parameters)).join();
    asked.unwrap_or_else(|_| Err(io::Error::other("the question has failed")))
}

fn ask(parameters: &str) -> io::Result<Process> {
    let wide = |text: &OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let program = wide(env::current_exe()?.as_os_str());
    let parameters = wide(parameters.as_ref());
    let verb = wide("runas".as_ref());
    // SAFETY: the texts live until the call ends, and the rest of the structure can be zero. The handle
    // that it leaves is only of this program.
    unsafe {
        CoInitializeEx(
            ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let mut order: SHELLEXECUTEINFOW = mem::zeroed();
        order.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        order.fMask = SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS;
        // Otherwise the question can be hidden behind the browser.
        order.hwnd = GetForegroundWindow();
        order.lpVerb = verb.as_ptr();
        order.lpFile = program.as_ptr();
        order.lpParameters = parameters.as_ptr();
        order.nShow = SW_HIDE;
        match ShellExecuteExW(&mut order) {
            0 => Err(io::Error::last_os_error()),
            _ if order.hProcess.is_null() => Err(io::Error::other("there is no process")),
            _ => Ok(Process(OwnedHandle::from_raw_handle(order.hProcess))),
        }
    }
}
