//! How the agent becomes someone of the machine or of its domain.

use std::collections::BTreeSet;
use std::ffi::CStr;
use std::io;
use std::mem;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::Foundation::{ERROR_LOGON_FAILURE, LUID, NTSTATUS, STATUS_SUCCESS};
use windows_sys::Win32::NetworkManagement::NetManagement::{
    NERR_Success, NetApiBufferFree, NetUserGetInfo, NetUserModalsGet, USER_INFO_2,
    USER_MODALS_INFO_3,
};
use windows_sys::Win32::Security::Authentication::Identity::{
    KERB_PURGE_TKT_CACHE_REQUEST, KERB_S4U_LOGON, KerbPurgeTicketCacheMessage, KerbS4ULogon,
    LSA_STRING, LSA_UNICODE_STRING, LsaCallAuthenticationPackage, LsaDeregisterLogonProcess,
    LsaFreeReturnBuffer, LsaLogonUser, LsaLookupAuthenticationPackage, LsaNtStatusToWinError,
    LsaRegisterLogonProcess, MICROSOFT_KERBEROS_NAME_A, MSV1_0_PACKAGE_NAME, SECURITY_LOGON_TYPE,
};
use windows_sys::Win32::Security::{
    DuplicateTokenEx, LOGON32_LOGON_NETWORK_CLEARTEXT, LOGON32_PROVIDER_DEFAULT, LogonUserW,
    LookupAccountNameW, QUOTA_LIMITS, SECURITY_MAX_SID_SIZE, SecurityImpersonation,
    TOKEN_ALL_ACCESS, TOKEN_SOURCE, TokenPrimary,
};
use windows_sys::Win32::System::WindowsProgramming::GetComputerNameW;
use windows_sys::core::PCSTR;

use super::complain;
use super::native::{checked, wide};

/// Letters that a name and its domain take together, at most.
const NAMES: usize = 512;
/// How this program calls itself before the system.
const WHO: PCSTR = windows_sys::s!("agent");
/// Whose password is no longer the one of the application. It is not tried again, because each time counts
/// for an account that is locked after a few.
static CHANGED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// With their password and as from the network, so that they can also go to other machines. If it is no
/// longer theirs, or if finding it out could lock the account, without it, which only the system can do.
pub fn enter(name: &str, password: &str) -> io::Result<OwnedHandle> {
    let domain = domain(name)?;
    let mut changed = CHANGED.lock().unwrap_or_else(PoisonError::into_inner);
    if !changed.contains(name) && !is_last_try(name) {
        match with_password(name, &domain, password) {
            Ok(token) => return Ok(token),
            Err(error) if error.raw_os_error() == Some(ERROR_LOGON_FAILURE as i32) => {
                changed.insert(name.into());
            }
            Err(_) => {}
        }
    }
    drop(changed);
    // What is wrong with the account itself, as being locked, is only said here.
    without_password(name, &domain)
        .map_err(|error| io::Error::new(error.kind(), format!("{name} cannot enter: {error}")))
}

/// Whether an account would be locked with one more password that is not right.
fn is_last_try(name: &str) -> bool {
    let name = wide(name);
    let (mut policy, mut account) = (null_mut(), null_mut());
    // SAFETY: the name lives until the calls end, and what Windows makes is of its level, and is released
    // after it is read.
    unsafe {
        let is_known = NetUserModalsGet(null(), 3, &raw mut policy) == NERR_Success
            && NetUserGetInfo(null(), name.as_ptr(), 2, &raw mut account) == NERR_Success;
        let is_last = is_known && {
            let limit = (*policy.cast::<USER_MODALS_INFO_3>()).usrmod3_lockout_threshold;
            let failed = (*account.cast::<USER_INFO_2>()).usri2_bad_pw_count;
            limit > 0 && failed.saturating_add(1) >= limit
        };
        for place in [policy, account] {
            NetApiBufferFree(place.cast());
        }
        is_last
    }
}

/// Where someone is from: this machine, or its domain.
fn domain(name: &str) -> io::Result<String> {
    let mut id = [0_u8; SECURITY_MAX_SID_SIZE as usize];
    let mut id_size = id.len() as u32;
    let mut domain = [0_u16; NAMES];
    let mut size = domain.len() as u32;
    let mut kind = 0;
    // SAFETY: the name lives until the call ends, and the sizes are those of their places.
    checked(unsafe {
        LookupAccountNameW(
            null(),
            wide(name).as_ptr(),
            id.as_mut_ptr().cast(),
            &raw mut id_size,
            domain.as_mut_ptr(),
            &raw mut size,
            &raw mut kind,
        )
    })?;
    Ok(String::from_utf16_lossy(&domain[..size as usize]))
}

fn computer() -> io::Result<String> {
    let mut name = [0_u16; NAMES];
    let mut size = name.len() as u32;
    // SAFETY: the size is the one of the place.
    checked(unsafe { GetComputerNameW(name.as_mut_ptr(), &raw mut size) })?;
    Ok(String::from_utf16_lossy(&name[..size as usize]))
}

fn with_password(name: &str, domain: &str, password: &str) -> io::Result<OwnedHandle> {
    let mut token = null_mut();
    // SAFETY: the texts live until the call ends, and the token belongs to nobody else.
    unsafe {
        checked(LogonUserW(
            wide(name).as_ptr(),
            wide(domain).as_ptr(),
            wide(password).as_ptr(),
            LOGON32_LOGON_NETWORK_CLEARTEXT,
            LOGON32_PROVIDER_DEFAULT,
            &raw mut token,
        ))?;
        Ok(OwnedHandle::from_raw_handle(token))
    }
}

/// What is asked for a session without a password. The names have to go in the same place.
#[repr(C)]
struct Question {
    about: KERB_S4U_LOGON,
    names: [u16; NAMES],
}

impl Question {
    fn new(name: &str, domain: &str) -> io::Result<Box<Self>> {
        // SAFETY: it is only numbers and places, and all of them can be 0.
        let mut question: Box<Self> = Box::new(unsafe { mem::zeroed() });
        // Both packages have the same question, with the same number.
        question.about.MessageType = KerbS4ULogon;
        let mut free = &mut question.names[..];
        let mut keep = |text: &str| {
            let text: Vec<u16> = text.encode_utf16().collect();
            let place = free.split_off_mut(..text.len());
            let place = place.ok_or(io::ErrorKind::InvalidInput)?;
            place.copy_from_slice(&text);
            let size = size_of_val(place) as u16;
            io::Result::Ok(LSA_UNICODE_STRING {
                Length: size,
                MaximumLength: size,
                Buffer: place.as_mut_ptr(),
            })
        };
        let names = [keep(name)?, keep(domain)?];
        [question.about.ClientUpn, question.about.ClientRealm] = names;
        Ok(question)
    }
}

/// For whoever answers with a number that is negative if something is wrong.
fn right(status: NTSTATUS) -> io::Result<()> {
    if status >= STATUS_SUCCESS {
        return Ok(());
    }
    // SAFETY: it only translates a number.
    let code = unsafe { LsaNtStatusToWinError(status) };
    Err(io::Error::from_raw_os_error(code as i32))
}

/// # Safety
/// It has to be a text with its end, and nobody can release it before what is given.
unsafe fn narrow(text: PCSTR) -> LSA_STRING {
    // SAFETY: it has an end, as whoever calls says.
    let size = unsafe { CStr::from_ptr(text.cast()) }.count_bytes() as u16;
    LSA_STRING {
        Length: size,
        MaximumLength: size,
        Buffer: text.cast_mut(),
    }
}

/// The part of the system that opens the sessions.
struct Authority(RawHandle);

impl Authority {
    fn open() -> io::Result<Self> {
        let (mut authority, mut mode) = (null_mut(), 0);
        // SAFETY: the text lives for ever, and the places until the call ends.
        right(unsafe {
            let who = narrow(WHO);
            LsaRegisterLogonProcess(&raw const who, &raw mut authority, &raw mut mode)
        })?;
        Ok(Authority(authority))
    }

    fn package(&self, name: PCSTR) -> io::Result<u32> {
        let mut package = 0;
        // SAFETY: the name lives for ever, and the place until the call ends.
        right(unsafe {
            let name = narrow(name);
            LsaLookupAuthenticationPackage(self.0, &raw const name, &raw mut package)
        })?;
        Ok(package)
    }

    fn forget(&self) -> io::Result<()> {
        let question = KERB_PURGE_TKT_CACHE_REQUEST {
            MessageType: KerbPurgeTicketCacheMessage,
            ..Default::default()
        };
        let package = self.package(MICROSOFT_KERBEROS_NAME_A)?;
        let (mut answer, mut size, mut detail) = (null_mut(), 0, STATUS_SUCCESS);
        // SAFETY: what is asked lives until the call ends, and it answers with nothing to release.
        right(unsafe {
            LsaCallAuthenticationPackage(
                self.0,
                package,
                (&raw const question).cast(),
                size_of_val(&question) as u32,
                &raw mut answer,
                &raw mut size,
                &raw mut detail,
            )
        })?;
        right(detail)
    }

    fn enter(&self, package: PCSTR, question: &Question) -> io::Result<OwnedHandle> {
        let package = self.package(package)?;
        // SAFETY: what is asked lives until the calls end, and what is given is released or has an owner.
        unsafe {
            let who = narrow(WHO);
            let source = TOKEN_SOURCE::default();
            let (mut profile, mut size) = (null_mut(), 0);
            let (mut id, mut limits) = (LUID::default(), QUOTA_LIMITS::default());
            let (mut token, mut detail) = (null_mut(), STATUS_SUCCESS);
            let status = LsaLogonUser(
                self.0,
                &raw const who,
                SECURITY_LOGON_TYPE::Network,
                package,
                (&raw const *question).cast(),
                size_of_val(question) as u32,
                null(),
                &raw const source,
                &raw mut profile,
                &raw mut size,
                &raw mut id,
                &raw mut token,
                &raw mut limits,
                &raw mut detail,
            );
            // The detail is what is wrong with an account that has something wrong.
            right(if detail < 0 { detail } else { status })?;
            if !profile.is_null() {
                LsaFreeReturnBuffer(profile);
            }
            let token = OwnedHandle::from_raw_handle(token);
            // That one is to act as someone. To start a program, it has to be of the other kind.
            let mut own = null_mut();
            checked(DuplicateTokenEx(
                token.as_raw_handle(),
                TOKEN_ALL_ACCESS,
                null(),
                SecurityImpersonation,
                TokenPrimary,
                &raw mut own,
            ))?;
            Ok(OwnedHandle::from_raw_handle(own))
        }
    }
}

impl Drop for Authority {
    fn drop(&mut self) {
        // SAFETY: it is still open.
        unsafe { LsaDeregisterLogonProcess(self.0) };
    }
}

/// Makes the next sessions without a password ask the domain again. The system keeps for some minutes what
/// it said, and with that someone who can no longer enter does, and without the groups they now have.
pub fn forget() {
    if let Err(error) = Authority::open().and_then(|authority| authority.forget()) {
        complain(&format!("what the domain said is not forgotten: {error}"));
    }
}

fn without_password(name: &str, domain: &str) -> io::Result<OwnedHandle> {
    let package = match domain.eq_ignore_ascii_case(&computer()?) {
        true => MSV1_0_PACKAGE_NAME,
        false => {
            forget();
            MICROSOFT_KERBEROS_NAME_A
        }
    };
    let question = Question::new(name, domain)?;
    Authority::open()?.enter(package, &question)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_has_its_names_in_the_same_place() {
        let question = Question::new("año", "DOMAIN").unwrap();
        let about = &question.about;
        let read = |text: &LSA_UNICODE_STRING| {
            let first = question.names.as_ptr();
            // SAFETY: both are of the same place.
            let start = unsafe { text.Buffer.cast_const().offset_from(first) } as usize;
            String::from_utf16_lossy(&question.names[start..start + usize::from(text.Length) / 2])
        };
        assert_eq!(
            [read(&about.ClientUpn), read(&about.ClientRealm)],
            ["año", "DOMAIN"]
        );
        assert!(Question::new(&"a".repeat(NAMES), "b").is_err());
    }

    #[test]
    fn someone_is_from_somewhere_or_does_not_exist() {
        // What there is in every machine, whatever they call it.
        let computer = computer().unwrap();
        assert_eq!(domain(&computer).unwrap(), computer);
        assert!(enter("nobody-with-this-name", "").is_err());
    }
}
