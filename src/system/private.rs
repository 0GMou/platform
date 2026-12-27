//! Files that only their user can read, on Windows. What is made in a folder takes its rights, and those
//! of one outside the profile can let in everyone who uses the computer.

use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::{io, ptr};

use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION,
    SetKernelObjectSecurity, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Leaves a file to its user, to the administrators and to the system, as in the profile. It has to be
/// open with the right to change its rights.
pub fn keep(file: &File) -> io::Result<()> {
    let rights = format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{})", user()?);
    let rights: Vec<u16> = rights.encode_utf16().chain([0]).collect();
    let which = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    let mut made = ptr::null_mut();
    // SAFETY: the text lives until the call ends, and what Windows makes is released afterwards.
    unsafe {
        checked(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rights.as_ptr(),
            SDDL_REVISION_1,
            &raw mut made,
            ptr::null_mut(),
        ))?;
        let kept = checked(SetKernelObjectSecurity(file.as_raw_handle(), which, made));
        LocalFree(made);
        kept
    }
}

/// The identifier of the user of this program.
fn user() -> io::Result<String> {
    // Larger than any user can be, and with the alignment that Windows needs.
    let mut said = [0_u64; 32];
    let mut token = ptr::null_mut();
    let mut text = ptr::null_mut();
    // SAFETY: the room is as large as it is said, and the identifier leads to it. What Windows gives is
    // released after it is read.
    unsafe {
        checked(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &raw mut token,
        ))?;
        let is_said = checked(GetTokenInformation(
            token,
            TokenUser,
            said.as_mut_ptr().cast(),
            size_of_val(&said) as u32,
            &mut 0,
        ));
        CloseHandle(token);
        is_said?;
        let user = (*said.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        checked(ConvertSidToStringSidW(user, &raw mut text))?;
        let length = (0..).take_while(|at| *text.add(*at) != 0).count();
        let user = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(user)
    }
}

fn checked(result: i32) -> io::Result<()> {
    match result {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}
