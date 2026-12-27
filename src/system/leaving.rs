//! What Windows asks this program before it is uninstalled. The installer has no pages of its own, so it
//! is the program that says what would be left.

use std::path::Path;
use std::{fs, ptr};

use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONWARNING, MB_OKCANCEL, MB_SETFOREGROUND,
    MB_TOPMOST, MessageBoxW,
};

use crate::embedded::{BRAND, text};
use crate::paths::Paths;
use crate::system::permission;

/// Option with which the installer asks it, before how much it can show. It is not for people.
pub const OPTION: &str = "--before-uninstalling";
/// Nobody is looking at the installer: https://learn.microsoft.com/windows/win32/msi/uilevel
pub const NOBODY: &str = "2";

/// Whether it can be uninstalled. When there is nobody to ask, not while there are labs.
pub fn can_go(root: &Path, is_anybody_there: bool) -> bool {
    if !root.is_dir() {
        return true;
    }
    let labs = fs::read_dir(root.join("labs"));
    let has_labs = labs.is_ok_and(|mut labs| labs.next().is_some());
    if !is_anybody_there {
        return !has_labs;
    }
    let language = language();
    let name = BRAND["name"].as_str().unwrap_or_default();
    let say = |what: &str| {
        let said = text(&language, what).replace("{name}", name);
        said.replace("{folder}", &root.to_string_lossy())
    };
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
    let goes = ask(name, &parts.join("\n\n"), look);
    if goes {
        // The learner can say no, and it is uninstalled anyway.
        let _ = permission::take_back(&paths);
    }
    goes
}

fn ask(title: &str, text: &str, look: u32) -> bool {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (title, text) = (wide(title), wide(text));
    let look = MB_OKCANCEL | MB_SETFOREGROUND | MB_TOPMOST | look;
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
