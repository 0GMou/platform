//! The keys of the learner's servers and accounts, in the place that the system has for them. They are
//! never written in a file, in the record of the activity nor in a copy of the data.

use std::fmt;

use crate::embedded::BRAND;
use crate::error::Result;

/// Something that must not be seen by mistake.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(content: impl Into<String>) -> Self {
        Secret(content.into())
    }

    /// Only for whoever sends it to the server for which it is.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("…")
    }
}

pub trait KeyStore: Send + Sync {
    /// Fails with what the learner needs before keeping a key.
    fn check(&self) -> Result<()>;
    fn read(&self, name: &str) -> Result<Option<Secret>>;
    fn write(&self, name: &str, secret: &Secret) -> Result<()>;
    fn remove(&self, name: &str) -> Result<()>;
}

/// The one of the system.
pub struct Own;

fn application() -> &'static str {
    BRAND["identifier"].as_str().unwrap_or_default()
}

/// By the service of secrets of the desktop, which is of the session of the learner.
#[cfg(target_os = "linux")]
mod system {
    use std::io::Write;
    use std::process::{Command, Output, Stdio};

    use super::{KeyStore, Own, Secret, application};
    use crate::error::{Code, Error, Result};

    const PROGRAM: &str = "secret-tool";

    fn missing(detail: impl std::fmt::Display) -> Error {
        Error::new(Code::NoKeyStore, format!("{PROGRAM}: {detail}"))
    }

    fn run(arguments: &[&str], name: &str, input: Option<&Secret>) -> Result<Output> {
        let mut process = Command::new(PROGRAM)
            .args(arguments)
            .args(["application", application(), "name", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(missing)?;
        // It ends when its input is closed.
        if let (Some(mut entry), Some(secret)) = (process.stdin.take(), input) {
            entry.write_all(secret.reveal().as_bytes())?;
        }
        Ok(process.wait_with_output()?)
    }

    /// Without anything to say, it means that there is no such key.
    fn expect(output: Output) -> Result<Option<Secret>> {
        let errors = String::from_utf8_lossy(&output.stderr).trim().to_string();
        match (output.status.success(), errors.is_empty()) {
            (true, _) => {
                let content = String::from_utf8_lossy(&output.stdout);
                Ok(Some(Secret::new(content.trim_end_matches('\n'))))
            }
            (false, true) => Ok(None),
            (false, false) => Err(missing(errors)),
        }
    }

    impl KeyStore for Own {
        fn check(&self) -> Result<()> {
            self.read("").map(drop)
        }

        fn read(&self, name: &str) -> Result<Option<Secret>> {
            expect(run(&["lookup"], name, None)?)
        }

        fn write(&self, name: &str, secret: &Secret) -> Result<()> {
            let label = format!("--label={}: {name}", application());
            expect(run(&["store", &label], name, Some(secret))?)?;
            // Some services say yes and keep nothing.
            match self.read(name)? {
                Some(kept) if kept == *secret => Ok(()),
                _ => Err(missing("it does not keep the keys")),
            }
        }

        fn remove(&self, name: &str) -> Result<()> {
            expect(run(&["clear"], name, None)?).map(drop)
        }
    }
}

/// In the credential manager of Windows.
#[cfg(windows)]
mod system {
    use std::io;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };

    use super::{KeyStore, Own, Secret, application};
    use crate::error::{Code, Error, Result};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn target(name: &str) -> Vec<u16> {
        wide(&format!("{}/{name}", application()))
    }

    /// What the last call has failed with, or nothing if there is no such key.
    fn failure() -> Result<()> {
        let error = io::Error::last_os_error();
        match error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            true => Ok(()),
            false => Err(Error::new(Code::NoKeyStore, error)),
        }
    }

    impl KeyStore for Own {
        fn check(&self) -> Result<()> {
            self.read("").map(drop)
        }

        fn read(&self, name: &str) -> Result<Option<Secret>> {
            let mut found: *mut CREDENTIALW = null_mut();
            // SAFETY: the text lives until the call ends, and what it returns is read before it is
            // released.
            unsafe {
                if CredReadW(target(name).as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
                    return failure().map(|()| None);
                }
                let size = (*found).CredentialBlobSize as usize;
                let content = match size {
                    0 => Vec::new(),
                    _ => std::slice::from_raw_parts((*found).CredentialBlob, size).to_vec(),
                };
                CredFree(found.cast());
                Ok(Some(Secret::new(String::from_utf8_lossy(&content))))
            }
        }

        fn write(&self, name: &str, secret: &Secret) -> Result<()> {
            let (mut target, mut user) = (target(name), wide(application()));
            let mut content = secret.reveal().as_bytes().to_vec();
            // SAFETY: the structure has no pointer that is not valid until the call ends.
            let written = unsafe {
                let mut credential: CREDENTIALW = std::mem::zeroed();
                credential.Type = CRED_TYPE_GENERIC;
                credential.TargetName = target.as_mut_ptr();
                credential.UserName = user.as_mut_ptr();
                credential.CredentialBlobSize = content.len() as u32;
                credential.CredentialBlob = content.as_mut_ptr();
                // It stays in this computer, and only for this user.
                credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
                CredWriteW(&credential, 0)
            };
            match written {
                0 => Err(Error::new(Code::NoKeyStore, io::Error::last_os_error())),
                _ => Ok(()),
            }
        }

        fn remove(&self, name: &str) -> Result<()> {
            // SAFETY: the text lives until the call ends.
            match unsafe { CredDeleteW(target(name).as_ptr(), CRED_TYPE_GENERIC, 0) } {
                0 => failure(),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
impl KeyStore for Own {
    fn check(&self) -> Result<()> {
        Err(crate::error::Code::NoKeyStore.into())
    }

    fn read(&self, _: &str) -> Result<Option<Secret>> {
        Ok(None)
    }

    fn write(&self, _: &str, _: &Secret) -> Result<()> {
        self.check()
    }

    fn remove(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_not_shown_by_mistake() {
        let secret = Secret::new("a b");
        assert_eq!(format!("{secret:?} {:?}", Some(&secret)), "… Some(…)");
        assert_eq!(secret.reveal(), "a b");
    }

    /// It changes the keys of whoever runs it, although only one of the tests.
    #[test]
    #[ignore = "needs the key store of a session"]
    fn the_system_keeps_a_key() {
        let name = "test of the key store";
        Own.check().unwrap();
        Own.remove(name).unwrap();
        assert_eq!(Own.read(name).unwrap(), None);
        for content in ["one", "two: ñ, \"quotes\" and = signs/+"] {
            Own.write(name, &Secret::new(content)).unwrap();
            assert_eq!(Own.read(name).unwrap(), Some(Secret::new(content)));
        }
        Own.remove(name).unwrap();
        assert_eq!(Own.read(name).unwrap(), None);
        Own.remove(name).unwrap();
    }
}
