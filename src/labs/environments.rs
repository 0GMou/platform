//! The environments that this computer can use, from the one that is preferred to the last one. Each
//! lab stays in the one in which it was made.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value;

use super::provider::{Inventory, Kind, Provider};
use super::support;
use crate::error::{Code, Error, Result};
use crate::paths::Paths;

#[derive(Clone, Default)]
pub struct Environments(Vec<Arc<dyn Provider>>);

impl Environments {
    pub fn new(environments: Vec<Arc<dyn Provider>>) -> Self {
        Environments(environments)
    }

    /// Those that the system of this computer can have. Whether they are ready is known when one of
    /// them is needed.
    pub fn of_this_computer(paths: &Paths) -> Self {
        Environments(vec![
            #[cfg(windows)]
            Arc::new(super::hyperv::HyperV::default()),
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Arc::new(super::kvm::Kvm::new(paths)),
            Arc::new(super::container::Containers::new(paths)),
        ])
    }

    pub fn iter(&self) -> impl Iterator<Item = &dyn Provider> {
        self.0.iter().map(|provider| &**provider)
    }

    /// Only those whose machines are whole computers.
    pub fn computers(&self) -> Self {
        let all = self.0.iter();
        let computers = all.filter(|provider| provider.kind() == Kind::Computer);
        Environments(computers.cloned().collect())
    }

    pub fn get(&self, name: &str) -> Result<&dyn Provider> {
        let found = self.iter().find(|provider| provider.name() == name);
        found.ok_or_else(|| Error::new(Code::NoEnvironment, name))
    }

    /// Those that can do an exercise.
    pub fn suitable<'a>(
        &'a self,
        resolved: &Value,
        exercise: &Value,
    ) -> impl Iterator<Item = &'a dyn Provider> {
        self.iter()
            .filter(|provider| support::problems_in(resolved, exercise, *provider).is_empty())
    }

    /// The first one that can do an exercise and is ready. If none is, it says what the preferred one
    /// needs.
    pub fn choose(&self, resolved: &Value, exercise: &Value) -> Result<&dyn Provider> {
        let mut first = None;
        for provider in self.suitable(resolved, exercise) {
            match provider.check() {
                Ok(()) => return Ok(provider),
                Err(error) => first = first.or(Some(error)),
            }
        }
        Err(first.unwrap_or_else(|| {
            let problems = support::problems(resolved, exercise, self);
            Error::new(Code::NotSupported, problems.join(", "))
        }))
    }

    /// Everything whose name starts like this in some of the environments. One that does not answer
    /// does not hide what the others have.
    pub fn list(&self, names: &BTreeSet<&str>, prefix: &str) -> Result<Inventory> {
        let mut all = Inventory::default();
        let mut problem = None;
        let mut answered = false;
        for provider in self.iter().filter(|one| names.contains(one.name())) {
            match provider.list(prefix) {
                Ok(found) => {
                    answered = true;
                    all.machines.extend(found.machines);
                    all.networks.extend(found.networks);
                }
                Err(error) => {
                    all.silent.push(provider.name());
                    problem = problem.or(Some(error));
                }
            }
        }
        match problem {
            Some(error) if !answered => Err(error),
            _ => Ok(all),
        }
    }
}
