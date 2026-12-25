//! The servers and the accounts of the learner in which there can be labs. Their keys are apart, in
//! the key store of the system: here there is only what is needed to reach them.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::Value;

use crate::error::{Code, Error, Result};
use crate::paths::{Paths, write_whole};
use crate::system::keys::{KeyStore, Secret};

const RECORD: &str = "connections.json";

pub struct Connections {
    file: PathBuf,
    store: Box<dyn KeyStore>,
    /// Asking the system for a key takes a while, and each question to a server needs it.
    keys: Mutex<BTreeMap<String, Secret>>,
}

impl Connections {
    pub fn new(paths: &Paths, store: Box<dyn KeyStore>) -> Self {
        Connections {
            file: paths.data.join(RECORD),
            store,
            keys: Mutex::default(),
        }
    }

    fn all(&self) -> BTreeMap<String, Value> {
        let content = fs::read(&self.file).unwrap_or_default();
        serde_json::from_slice(&content).unwrap_or_default()
    }

    /// What is known of a connection, without its key.
    pub fn settings(&self, name: &str) -> Option<Value> {
        self.all().remove(name)
    }

    pub fn names(&self) -> Vec<String> {
        self.all().into_keys().collect()
    }

    pub fn key(&self, name: &str) -> Result<Secret> {
        let mut keys = self
            .keys
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if let Some(key) = keys.get(name) {
            return Ok(key.clone());
        }
        let key = self.store.read(name)?;
        let key = key.ok_or_else(|| Error::new(Code::NoKey, name))?;
        keys.insert(name.to_string(), key.clone());
        Ok(key)
    }

    /// Fails if a key could not be kept.
    pub fn check(&self) -> Result<()> {
        self.store.check()
    }

    /// Keeps a connection that has already been tried.
    pub fn save(&self, name: &str, settings: Value, key: &Secret) -> Result<()> {
        self.store.check()?;
        self.store.write(name, key)?;
        let mut keys = self
            .keys
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        keys.insert(name.to_string(), key.clone());
        self.change(|all| drop(all.insert(name.to_string(), settings)))
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        self.store.remove(name)?;
        let mut keys = self
            .keys
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        keys.remove(name);
        self.change(|all| drop(all.remove(name)))
    }

    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, Value>)) -> Result<()> {
        let mut all = self.all();
        change(&mut all);
        Ok(write_whole(&self.file, &serde_json::to_vec_pretty(&all)?)?)
    }
}
