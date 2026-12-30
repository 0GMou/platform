//! What the installer of Windows asks this program before it changes it or takes it out. It has no pages of
//! its own, so it is the program that says what would be left, and why it has to stop.
//!
//! It only stops if it finds an answer. The program may be unable to start, and that is just when the
//! learner has to be able to install it again.

use std::path::Path;
use std::{fs, ptr};

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteKeyValueW, RegSetValueExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONWARNING, MB_OKCANCEL, MB_SERVICE_NOTIFICATION,
    MessageBoxW,
};

use crate::embedded::{BRAND, text};
use crate::paths::Paths;
use crate::system::permission;

/// Options with which the installer asks it, before the moment at which it does it. They are not for people.
pub const CHANGE: &str = "--before-changing";
/// How much the installer can show goes after the moment.
pub const UNINSTALL: &str = "--before-uninstalling";
/// Nobody is looking at the installer: https://learn.microsoft.com/windows/win32/msi/uilevel
pub const NOBODY: &str = "2";

/// The text of why it cannot be uninstalled, if it cannot. When there is nobody to ask, while there are labs.
pub fn refusal(root: &Path, is_anybody_there: bool) -> Option<&'static str> {
    if !root.is_dir() {
        return None;
    }
    let labs = fs::read_dir(root.join("labs"));
    let has_labs = labs.is_ok_and(|mut labs| labs.next().is_some());
    if !is_anybody_there {
        return has_labs.then_some("installer.labs");
    }
    let say = |what: &str| say(what).replace("{folder}", &root.to_string_lossy());
    let paths = Paths::at(root);
    let has_permission = permission::is_given(&paths);
    let parts = [
        has_labs.then_some("uninstall.labs"),
        has_permission.then_some("uninstall.permission"),
        Some("uninstall.data"),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().map(say).collect();
    let look = match has_labs {
        true => MB_ICONWARNING | MB_DEFBUTTON2,
        false => MB_ICONINFORMATION,
    };
    if !ask(name(), &parts.join("\n\n"), look) {
        return Some("installer.cancelled");
    }
    // The learner can say no, and it is uninstalled anyway.
    let _ = permission::take_back(&paths);
    None
}

/// Leaves a refusal where the installer looks for it. It goes by the moment at which it was asked, so that
/// one of another time does not count: https://learn.microsoft.com/windows/win32/msi/reglocator-table
pub fn refuse(moment: &str, why: &str) -> bool {
    write(HKEY_CURRENT_USER, &answers(), moment, &say(why))
}

/// Takes away what was answered at that moment. The clock of the installer only has seconds, and whoever tries
/// again at once would find the refusal of before.
pub fn forget(moment: &str) {
    erase(HKEY_CURRENT_USER, &answers(), moment);
}

/// Where the answers are, which is where `msi.ps1` looks for them.
fn answers() -> String {
    let identifier = BRAND["identifier"].as_str().unwrap_or_default();
    format!("Software\\{identifier}")
}

/// Writes a text that is forgotten when the computer restarts.
fn write(root: HKEY, key: &str, name: &str, text: &str) -> bool {
    let (key, name, text) = (wide(key), wide(name), wide(text));
    let mut open: HKEY = ptr::null_mut();
    // SAFETY: the key ends with a zero and lives until the call ends.
    let made = unsafe {
        let (option, right) = (REG_OPTION_VOLATILE, KEY_SET_VALUE);
        let (key, none, nothing) = (key.as_ptr(), ptr::null(), ptr::null_mut());
        RegCreateKeyExW(
            root,
            key,
            0,
            none,
            option,
            right,
            ptr::null(),
            &mut open,
            nothing,
        )
    };
    if made != ERROR_SUCCESS {
        return false;
    }
    let length = size_of_val(&text[..]) as u32;
    // SAFETY: Windows reads the length that it is told, and what was opened is not used once it is closed.
    unsafe {
        let written = RegSetValueExW(open, name.as_ptr(), 0, REG_SZ, text.as_ptr().cast(), length);
        RegCloseKey(open);
        written == ERROR_SUCCESS
    }
}

fn erase(root: HKEY, key: &str, name: &str) {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: both texts end with a zero and live until the call ends. It fails if there is none.
    unsafe { RegDeleteKeyValueW(root, key.as_ptr(), name.as_ptr()) };
}

fn name() -> &'static str {
    BRAND["name"].as_str().unwrap_or_default()
}

/// A text of the interface, in the language of Windows.
fn say(what: &str) -> String {
    text(&language(), what).replace("{name}", name())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The installer starts this program from a service, and Windows does not let what a service starts go before
/// the window that the learner has in front. That of the installer would cover the question, unless it is
/// Windows who asks it.
fn ask(title: &str, text: &str, look: u32) -> bool {
    let (title, text) = (wide(title), wide(text));
    let look = MB_OKCANCEL | MB_SERVICE_NOTIFICATION | look;
    // SAFETY: both texts end with a zero and live until the call ends.
    let answer = unsafe { MessageBoxW(ptr::null_mut(), text.as_ptr(), title.as_ptr(), look) };
    answer == IDOK
}

/// The one of Windows, as "es".
fn language() -> String {
    let mut name = [0; 85];
    // SAFETY: Windows writes at most the length that it is told.
    let length = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    let name = String::from_utf16_lossy(&name[..(length as usize).saturating_sub(1)]);
    name.split('-').next().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Registry::{
        KEY_ALL_ACCESS, RRF_RT_REG_SZ, RegGetValueW, RegLoadAppKeyW,
    };

    use super::*;

    #[test]
    fn it_is_not_uninstalled_with_labs_if_there_is_nobody_to_ask() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        let root = folder.join("data");
        assert_eq!(refusal(&root, false), None);
        fs::create_dir_all(root.join("labs")).unwrap();
        assert_eq!(refusal(&root, false), None);
        fs::create_dir(root.join("labs").join("one")).unwrap();
        assert_eq!(refusal(&root, false), Some("installer.labs"));
        fs::remove_dir_all(folder).unwrap();
    }

    /// In a registry of its own, and not in that of whoever tries it.
    #[test]
    fn a_refusal_is_only_for_the_moment_at_which_it_was_asked() {
        let folder = std::env::temp_dir().join(crate::paths::unique());
        fs::create_dir(&folder).unwrap();
        let file = wide(&folder.join("registry").to_string_lossy());
        let mut root: HKEY = ptr::null_mut();
        // SAFETY: the path ends with a zero, and what is opened is closed at the end.
        let opened = unsafe { RegLoadAppKeyW(file.as_ptr(), &mut root, KEY_ALL_ACCESS, 0, 0) };
        assert_eq!(opened, ERROR_SUCCESS);
        let read = |name: &str| {
            let (key, name) = (wide("Software\\one"), wide(name));
            let mut text = [0_u16; 64];
            let mut length = size_of_val(&text) as u32;
            // SAFETY: Windows writes at most the length that it is told.
            let found = unsafe {
                let place = text.as_mut_ptr().cast();
                RegGetValueW(
                    root,
                    key.as_ptr(),
                    name.as_ptr(),
                    RRF_RT_REG_SZ,
                    ptr::null_mut(),
                    place,
                    &mut length,
                )
            };
            let letters = length as usize / 2;
            (found == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..letters - 1]))
        };
        assert!(write(root, "Software\\one", "29/12/2026 10:00:00", "¿Sí?"));
        assert_eq!(read("29/12/2026 10:00:00").as_deref(), Some("¿Sí?"));
        assert_eq!(read("29/12/2026 10:00:01"), None);
        // Another one that asks in the same second.
        erase(root, "Software\\one", "29/12/2026 10:00:00");
        assert_eq!(read("29/12/2026 10:00:00"), None);
        // SAFETY: it is not used any more.
        unsafe { RegCloseKey(root) };
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn everything_that_the_installer_says_is_in_the_languages() {
        for what in ["installer.busy", "installer.cancelled", "installer.labs"] {
            assert!(
                say(what).contains(' ') && !say(what).contains('{'),
                "{what}"
            );
        }
    }
}
