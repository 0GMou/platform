//! The servers and the accounts of the learner in which there can be labs. Their keys are apart, in
//! the key store of the system: here there is only what is needed to reach them.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::client::{Fingerprint, Trust};
use crate::error::{Code, Error, Result};
use crate::paths::{Paths, now, patiently, write_whole};
use crate::system::keys::{KeyStore, Secret};

const RECORD: &str = "connections.json";

pub struct Connections {
    file: PathBuf,
    /// Two folders of the same learner have different keys, even if they are called the same.
    owner: String,
    store: Box<dyn KeyStore>,
    /// Asking the system for a key takes a while, and each question to a server needs it.
    keys: Mutex<BTreeMap<String, Secret>>,
}

/// A server or an account in which the application has already entered, and with which settings and key.
pub struct Entered<T>(Mutex<Option<(Value, Secret, Arc<T>)>>);

impl<T> Default for Entered<T> {
    fn default() -> Self {
        Entered(Mutex::default())
    }
}

/// How a server proves which one it is, from the certificate that it shows and the one that the learner
/// has compared. `shown` is only there if the system does not trust it.
pub fn trust(shown: Option<Fingerprint>, compared: &str) -> Result<Trust> {
    match shown {
        None => Ok(Trust::System),
        Some(shown) if Fingerprint::parse(compared) == Some(shown) => Ok(Trust::Exact(shown)),
        Some(shown) => {
            let error = Error::new(Code::UnknownCertificate, shown);
            Err(error.with(json!({ "fingerprint": shown.to_string() })))
        }
    }
}

/// What is kept of it.
pub fn written_trust(trust: &Trust) -> Option<String> {
    match trust {
        Trust::System => None,
        Trust::Exact(shown) => Some(shown.to_string()),
    }
}

/// The one that was kept with the settings of a server.
pub fn kept_trust(settings: &Value) -> Result<Trust> {
    let Some(written) = settings["fingerprint"].as_str() else {
        return Ok(Trust::System);
    };
    let shown = Fingerprint::parse(written);
    let shown = shown.ok_or_else(|| Error::new(Code::UnknownCertificate, written))?;
    Ok(Trust::Exact(shown))
}

impl Connections {
    pub fn new(paths: &Paths, store: Box<dyn KeyStore>) -> Self {
        Connections {
            file: paths.data.join(RECORD),
            owner: paths.id.clone(),
            store,
            keys: Mutex::default(),
        }
    }

    /// It fails if they cannot be read, which is not the same as having none: the next one that is kept
    /// would delete the others.
    fn all(&self) -> Result<BTreeMap<String, Value>> {
        let content = match patiently(|| fs::read(&self.file)) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
            content => content?,
        };
        let all = serde_json::from_slice(&content);
        all.map_err(|error| Error::new(Code::Storage, format!("{RECORD}: {error}")))
    }

    /// Sets the record aside if it is damaged, so that there can be another one. It says where it is.
    pub fn repair(&self) -> Result<Option<PathBuf>> {
        match self.all() {
            Err(error) if error.code == Code::Storage => {
                let aside = self
                    .file
                    .with_file_name(format!("damaged-{}-{RECORD}", now()));
                patiently(|| fs::rename(&self.file, &aside))?;
                Ok(Some(aside))
            }
            all => all.map(|_| None),
        }
    }

    /// What is known of a connection, without its key.
    pub fn settings(&self, name: &str) -> Option<Value> {
        self.known(name).ok()?
    }

    /// The same, but it fails if it cannot be read now, which is not the same as having none.
    pub fn known(&self, name: &str) -> Result<Option<Value>> {
        Ok(self.all()?.remove(name))
    }

    pub fn names(&self) -> Result<Vec<String>> {
        Ok(self.all()?.into_keys().collect())
    }

    /// How the store of the system calls the key of a connection.
    fn place(&self, name: &str) -> String {
        format!("{}/{name}", self.owner)
    }

    pub fn key(&self, name: &str) -> Result<Secret> {
        let mut keys = self
            .keys
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if let Some(key) = keys.get(name) {
            return Ok(key.clone());
        }
        let key = self.store.read(&self.place(name))?;
        let key = key.ok_or_else(|| Error::new(Code::NoKey, name))?;
        keys.insert(name.to_string(), key.clone());
        Ok(key)
    }

    /// Enters in one of them with `enter`, which is only done again if its settings or its key change.
    pub fn enter<T>(
        &self,
        name: &str,
        entered: &Entered<T>,
        enter: impl FnOnce(&Value, Secret) -> Result<T>,
    ) -> Result<Arc<T>> {
        let settings = self.all()?.remove(name);
        let settings = settings.ok_or_else(|| Error::new(Code::NoConnection, name))?;
        let key = self.key(name)?;
        let mut known = entered
            .0
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if let Some((used, with, one)) = &*known
            && (used, with) == (&settings, &key)
        {
            return Ok(one.clone());
        }
        let one = Arc::new(enter(&settings, key.clone())?);
        *known = Some((settings, key, one.clone()));
        Ok(one)
    }

    /// Fails if a key could not be kept.
    pub fn check(&self) -> Result<()> {
        self.store.check()
    }

    /// Keeps a connection that has already been tried.
    pub fn save(&self, name: &str, settings: Value, key: &Secret) -> Result<()> {
        // Without this, there would be a key of which nothing is known.
        self.all()?;
        self.store.check()?;
        self.store.write(&self.place(name), key)?;
        let mut keys = self
            .keys
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        keys.insert(name.to_string(), key.clone());
        self.change(|all| drop(all.insert(name.to_string(), settings)))
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        self.all()?;
        self.store.remove(&self.place(name))?;
        let mut keys = self
            .keys
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        keys.remove(name);
        self.change(|all| drop(all.remove(name)))
    }

    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, Value>)) -> Result<()> {
        let mut all = self.all()?;
        change(&mut all);
        Ok(write_whole(&self.file, &serde_json::to_vec_pretty(&all)?)?)
    }
}
