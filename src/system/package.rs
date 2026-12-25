//! What changes when the application comes from the Microsoft Store: Windows keeps it in a folder that
//! nobody can open, and hides from the other programs what it writes among the data of the applications.

use std::env;
use std::path::PathBuf;

/// The name of the package of this process, if it has one.
#[cfg(windows)]
pub fn family() -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::Storage::Packaging::Appx::{
        GetCurrentPackageFamilyName, PACKAGE_FAMILY_NAME_MAX_LENGTH,
    };
    let mut name = [0; PACKAGE_FAMILY_NAME_MAX_LENGTH as usize + 1];
    let mut size = name.len() as u32;
    // SAFETY: Windows writes at most `size` characters, which include the last zero.
    let result = unsafe { GetCurrentPackageFamilyName(&mut size, name.as_mut_ptr()) };
    let name = name.get(..(size as usize).checked_sub(1)?)?;
    (result == ERROR_SUCCESS).then(|| String::from_utf16_lossy(name))
}

#[cfg(not(windows))]
pub fn family() -> Option<String> {
    None
}

/// The program, as others have to call it. One of the Store can only be started from outside by the
/// name that its package declares, and Windows leaves it here.
pub fn program() -> PathBuf {
    let alias = || {
        let folder = PathBuf::from(env::var_os("LOCALAPPDATA")?);
        let name = crate::embedded::BRAND["identifier"].as_str()?;
        let folder = folder.join(r"Microsoft\WindowsApps").join(family()?);
        Some(folder.join(format!("{name}.exe")))
    };
    alias().unwrap_or_else(|| env::current_exe().unwrap_or_default())
}
