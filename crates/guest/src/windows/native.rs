//! What only Windows itself knows how to do.

use std::collections::BTreeMap;
use std::ffi::{OsStr, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};
use std::slice;
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE, LocalFree, WAIT_OBJECT_0};
use windows_sys::Win32::Globalization::MultiByteToWideChar;
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};
use windows_sys::Win32::Security::{
    LOGON32_LOGON_NETWORK_CLEARTEXT, LOGON32_PROVIDER_DEFAULT, LogonUserW, PSID,
    SECURITY_ATTRIBUTES,
};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, REG_DWORD, REG_OPTION_NON_VOLATILE,
    REG_OPTION_VOLATILE, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW,
    CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES,
    STARTUPINFOW, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{LoadUserProfileW, PROFILEINFOW, UnloadUserProfile};

use crate::Result;

/// As Windows wants a text: wide, and with its end.
pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// # Safety
/// It has to be a wide text with its end, or nothing.
pub unsafe fn read(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: it has an end, as whoever calls says.
    let text = unsafe {
        let size = (0..).take_while(|place| *text.add(*place) != 0).count();
        slice::from_raw_parts(text, size)
    };
    String::from_utf16_lossy(text)
}

/// A text whose letters are those of a code page.
pub fn paged(content: &[u8], page: u32) -> io::Result<String> {
    // None of them takes less than a byte.
    let mut text = vec![0; content.len()];
    let size = content.len() as i32;
    // SAFETY: both places have the size that is given with them.
    let size =
        unsafe { MultiByteToWideChar(page, 0, content.as_ptr(), size, text.as_mut_ptr(), size) };
    checked(size)?;
    Ok(String::from_utf16_lossy(&text[..size as usize]))
}

/// For whoever says with a number that is not zero whether it has worked.
pub fn checked(worked: i32) -> io::Result<()> {
    match worked {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// For whoever answers with what is wrong.
pub fn right(code: u32) -> io::Result<()> {
    match code {
        ERROR_SUCCESS => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

pub fn random() -> io::Result<String> {
    let mut bytes = [0; 16];
    // SAFETY: the place and its size are those of the bytes.
    let status = unsafe {
        let size = bytes.len() as u32;
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            size,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    match status {
        0 => Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect()),
        _ => Err(io::Error::other(format!(
            "without random numbers: {status:#x}"
        ))),
    }
}

/// # Safety
/// It has to be an identifier of an account.
pub unsafe fn account(id: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: Windows makes the text, which is released after it is read.
    unsafe {
        checked(ConvertSidToStringSidW(id, &raw mut text))?;
        let account = read(text);
        LocalFree(text.cast());
        Ok(account)
    }
}

/// Makes a folder with its own rights, written as Windows writes them.
pub fn create_folder(path: impl AsRef<OsStr>, rights: &str) -> io::Result<()> {
    let mut security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 0,
    };
    // SAFETY: the texts live until the calls end, and what Windows makes is released afterwards.
    unsafe {
        checked(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(rights).as_ptr(),
            SDDL_REVISION_1,
            &raw mut security.lpSecurityDescriptor,
            null_mut(),
        ))?;
        let made = checked(CreateDirectoryW(wide(path).as_ptr(), &raw const security));
        LocalFree(security.lpSecurityDescriptor);
        made
    }
}

/// The registry. What is written goes to that of the machine.
pub mod registry {
    use super::*;

    pub const MACHINE: HKEY = HKEY_LOCAL_MACHINE;

    pub fn text(root: HKEY, path: &str, name: &str) -> Option<String> {
        let mut value = [0_u16; 512];
        get(
            root,
            path,
            name,
            RRF_RT_REG_SZ,
            value.as_mut_ptr().cast(),
            size_of_val(&value),
        )?;
        let size = value.iter().position(|letter| *letter == 0)?;
        Some(String::from_utf16_lossy(&value[..size]))
    }

    pub fn number(root: HKEY, path: &str, name: &str) -> Option<u32> {
        let mut value = 0_u32;
        get(
            root,
            path,
            name,
            RRF_RT_REG_DWORD,
            (&raw mut value).cast(),
            size_of_val(&value),
        )?;
        Some(value)
    }

    fn get(
        root: HKEY,
        path: &str,
        name: &str,
        kind: u32,
        value: *mut c_void,
        size: usize,
    ) -> Option<()> {
        let mut size = size as u32;
        // SAFETY: the texts live until the call ends, and the size is the one of the place of the value.
        let code = unsafe {
            RegGetValueW(
                root,
                wide(path).as_ptr(),
                wide(name).as_ptr(),
                kind,
                null_mut(),
                value,
                &raw mut size,
            )
        };
        (code == ERROR_SUCCESS).then_some(())
    }

    pub fn set_text(path: &str, name: &str, value: &str) -> io::Result<()> {
        let value = wide(value);
        set(
            path,
            name,
            REG_SZ,
            value.as_ptr().cast(),
            size_of_val(&value[..]),
        )
    }

    pub fn set_number(path: &str, name: &str, value: u32) -> io::Result<()> {
        set(
            path,
            name,
            REG_DWORD,
            (&raw const value).cast(),
            size_of_val(&value),
        )
    }

    fn set(path: &str, name: &str, kind: u32, value: *const c_void, size: usize) -> io::Result<()> {
        // SAFETY: the texts live until the call ends, and the size is the one of the value.
        right(unsafe {
            RegSetKeyValueW(
                MACHINE,
                wide(path).as_ptr(),
                wide(name).as_ptr(),
                kind,
                value,
                size as u32,
            )
        })
    }

    /// `is_passing` is for what does not outlive the memory of the machine.
    pub fn create(path: &str, is_passing: bool) -> io::Result<()> {
        let kind = match is_passing {
            true => REG_OPTION_VOLATILE,
            false => REG_OPTION_NON_VOLATILE,
        };
        let mut key: HKEY = null_mut();
        // SAFETY: the text lives until the call ends, and the key is closed once.
        unsafe {
            right(RegCreateKeyExW(
                MACHINE,
                wide(path).as_ptr(),
                0,
                null(),
                kind,
                KEY_ALL_ACCESS,
                null(),
                &raw mut key,
                null_mut(),
            ))?;
            right(RegCloseKey(key))
        }
    }
}

/// The values of a process. Windows does not distinguish the capital letters of their names.
#[derive(Default)]
pub struct Environment(BTreeMap<String, (String, String)>);

impl Environment {
    /// Those of this program.
    pub fn own() -> Self {
        let mut own = Environment::default();
        for (name, value) in std::env::vars_os() {
            own.set(&name.to_string_lossy(), &value.to_string_lossy());
        }
        own
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.0
            .insert(name.to_uppercase(), (name.into(), value.into()));
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(|(_, value)| value.as_str())
    }

    fn block(&self) -> Vec<u16> {
        let lines = self
            .0
            .values()
            .map(|(name, value)| wide(format!("{name}={value}")));
        lines.flatten().chain([0, 0]).collect()
    }
}

/// Someone who has entered, with everything that is theirs.
pub struct Session {
    token: OwnedHandle,
    profile: HANDLE,
}

impl Session {
    /// With its password, so that it can also go to other machines. It has no window.
    pub fn open(name: &str, password: &str) -> io::Result<Self> {
        let enter = |domain: *const u16| {
            let mut token = null_mut();
            // SAFETY: the texts live until the call ends, and the token belongs to nobody else.
            unsafe {
                checked(LogonUserW(
                    wide(name).as_ptr(),
                    domain,
                    wide(password).as_ptr(),
                    LOGON32_LOGON_NETWORK_CLEARTEXT,
                    LOGON32_PROVIDER_DEFAULT,
                    &raw mut token,
                ))?;
                io::Result::Ok(OwnedHandle::from_raw_handle(token))
            }
        };
        // The users of this machine first, and then those of its domain.
        let token = enter(wide(".").as_ptr()).or_else(|_| enter(null()))?;
        let mut user = wide(name);
        // SAFETY: a structure of numbers and places can be empty, and the name lives until the call ends.
        let profile = unsafe {
            let mut profile: PROFILEINFOW = std::mem::zeroed();
            profile.dwSize = size_of_val(&profile) as u32;
            // Without messages for someone who is not there.
            profile.dwFlags = 1;
            profile.lpUserName = user.as_mut_ptr();
            checked(LoadUserProfileW(token.as_raw_handle(), &raw mut profile))?;
            profile.hProfile
        };
        Ok(Session { token, profile })
    }

    /// Its part of the registry.
    pub fn registry(&self) -> HKEY {
        self.profile
    }

    pub fn environment(&self) -> io::Result<Environment> {
        let mut environment = Environment::default();
        let mut block = null_mut();
        // SAFETY: Windows makes the block, a list of texts with an empty one at its end.
        unsafe {
            checked(CreateEnvironmentBlock(
                &raw mut block,
                self.token.as_raw_handle(),
                0,
            ))?;
            let mut place = block.cast::<u16>().cast_const();
            while *place != 0 {
                let line = read(place);
                place = place.add(line.encode_utf16().count() + 1);
                // Those of the current folder of each disk begin with an equal sign.
                let middle = line
                    .char_indices()
                    .skip(1)
                    .find(|(_, letter)| *letter == '=');
                if let Some((middle, _)) = middle {
                    environment.set(&line[..middle], &line[middle + 1..]);
                }
            }
            DestroyEnvironmentBlock(block);
        }
        Ok(environment)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: it was loaded with this same token.
        unsafe { UnloadUserProfile(self.token.as_raw_handle(), self.profile) };
    }
}

/// A program and everything that it starts, which can be ended with it.
pub struct Child {
    process: OwnedHandle,
    job: OwnedHandle,
}

// The places where it reads and writes: its input, its output and its errors.
pub type Files = [RawHandle; 3];

impl Child {
    pub fn start(
        session: Option<&Session>,
        command: &str,
        folder: &str,
        environment: &Environment,
        files: Option<Files>,
    ) -> io::Result<Self> {
        let (mut command, folder) = (wide(command), wide(folder));
        let environment = environment.block();
        let mut desktop = [0_u16];
        // SAFETY: the texts live until the calls end, and what Windows makes belongs to nobody else.
        unsafe {
            let mut startup: STARTUPINFOW = std::mem::zeroed();
            startup.cb = size_of_val(&startup) as u32;
            if let Some([input, output, errors]) = files {
                startup.dwFlags = STARTF_USESTDHANDLES;
                startup.hStdInput = input;
                startup.hStdOutput = output;
                startup.hStdError = errors;
            }
            let inherits = files.is_some().into();
            let flags = CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT;
            let environment = environment.as_ptr().cast();
            let mut started: PROCESS_INFORMATION = std::mem::zeroed();
            checked(match session {
                None => CreateProcessW(
                    null(),
                    command.as_mut_ptr(),
                    null(),
                    null(),
                    inherits,
                    flags,
                    environment,
                    folder.as_ptr(),
                    &raw const startup,
                    &raw mut started,
                ),
                Some(session) => {
                    // An empty desktop is a new one for that user, who cannot use the one of the services.
                    startup.lpDesktop = desktop.as_mut_ptr();
                    CreateProcessAsUserW(
                        session.token.as_raw_handle(),
                        null(),
                        command.as_mut_ptr(),
                        null(),
                        null(),
                        inherits,
                        flags,
                        environment,
                        folder.as_ptr(),
                        &raw const startup,
                        &raw mut started,
                    )
                }
            })?;
            let process = OwnedHandle::from_raw_handle(started.hProcess);
            let first = OwnedHandle::from_raw_handle(started.hThread);
            let job = CreateJobObjectW(null(), null());
            checked((!job.is_null()).into())?;
            let job = OwnedHandle::from_raw_handle(job);
            AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle());
            ResumeThread(first.as_raw_handle());
            Ok(Child { process, job })
        }
    }

    fn waits(&self, limit: Duration) -> bool {
        let limit = limit.as_millis().min(u32::MAX as u128 - 1) as u32;
        // SAFETY: the process is still open.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), limit) == WAIT_OBJECT_0 }
    }

    pub fn has_ended(&self) -> bool {
        self.waits(Duration::ZERO)
    }

    /// Its exit code, or nothing if it does not end in time. Then it is ended.
    pub fn wait(&self, limit: Duration) -> Result<Option<i32>> {
        if !self.waits(limit) {
            self.end();
            return Ok(None);
        }
        let mut code = 0;
        // SAFETY: the process is still open, and the code lives until the call ends.
        checked(unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &raw mut code) })?;
        Ok(Some(code as i32))
    }

    pub fn end(&self) {
        // SAFETY: the job is still open.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
    }
}
