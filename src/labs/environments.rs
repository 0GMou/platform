//! The environments that this computer can use, from the one that is preferred to the last one. Each
//! lab stays in the one in which it was made.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value;

use super::provider::{Inventory, Kind, Provider};
use super::{lab, support};
use crate::connections::Connections;
use crate::error::{Code, Error, Result};
use crate::paths::Paths;

#[derive(Clone, Default)]
pub struct Environments(Vec<Arc<dyn Provider>>);

impl Environments {
    pub fn new(environments: Vec<Arc<dyn Provider>>) -> Self {
        Environments(environments)
    }

    /// Those that the system of this computer can have, and after them those of other computers. Whether
    /// they are ready is known when one of them is needed.
    pub fn of_the_learner(paths: &Paths, connections: &Arc<Connections>) -> Self {
        let computers: Vec<Arc<dyn Provider>> = vec![
            #[cfg(windows)]
            Arc::new(super::hyperv::HyperV::default()),
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Arc::new(super::kvm::Kvm::new(paths)),
        ];
        let others: [Arc<dyn Provider>; 5] = [
            Arc::new(super::container::Containers::new(paths)),
            Arc::new(super::proxmox::Proxmox::new(paths, connections.clone())),
            Arc::new(super::cml::Cml::new(
                paths,
                connections.clone(),
                computers.clone(),
            )),
            Arc::new(super::oci::Oracle::new(paths, connections.clone())),
            Arc::new(super::aws::Amazon::new(paths, connections.clone())),
        ];
        Environments(computers.into_iter().chain(others).collect())
    }

    /// All of them, to use one for longer than this.
    pub fn shared(&self) -> impl Iterator<Item = &Arc<dyn Provider>> {
        self.0.iter()
    }

    /// Those that the learner uses.
    pub fn iter(&self) -> impl Iterator<Item = &dyn Provider> {
        let all = self.0.iter().map(|provider| &**provider);
        all.filter(|provider| provider.is_set_up())
    }

    /// Whether two of them take the memory and the disk from the same computer.
    pub fn share_computer(&self, one: &str, other: &str) -> bool {
        let is_remote = |name| self.get(name).is_ok_and(Provider::is_remote);
        one == other || !(is_remote(one) || is_remote(other))
    }

    /// Only those whose machines are whole computers, and go on as they were.
    pub fn computers(&self) -> Self {
        let all = self.0.iter();
        let computers = all.filter(|one| one.kind() == Kind::Computer && one.keeps_work());
        Environments(computers.cloned().collect())
    }

    pub fn get(&self, name: &str) -> Result<&dyn Provider> {
        let mut all = self.0.iter().map(|provider| &**provider);
        let found = all.find(|provider| provider.name() == name);
        found.ok_or_else(|| Error::new(Code::NoEnvironment, name))
    }

    /// The one that manages the account that a lab declares, if the learner uses it.
    pub fn account_of(&self, lab: &Value) -> Option<&dyn Provider> {
        let name = lab::cloud(lab)?;
        self.iter()
            .find(|provider| provider.name() == name && provider.account().is_some())
    }

    /// Those that can do an exercise.
    pub fn suitable<'a>(
        &'a self,
        resolved: &Value,
        exercise: &Value,
    ) -> impl Iterator<Item = &'a dyn Provider> {
        self.iter()
            .filter(|provider| support::problems_in(resolved, exercise, *provider, self).is_empty())
    }

    /// The same, from the one that is tried first. The one that the learner prefers goes before, and one
    /// that is paid is not there without that if another one could do it.
    pub fn in_order(
        &self,
        resolved: &Value,
        exercise: &Value,
        preferred: &Value,
    ) -> Vec<&dyn Provider> {
        let mut suitable: Vec<_> = self.suitable(resolved, exercise).collect();
        suitable.sort_by_key(|provider| *preferred != provider.name());
        let is_first = |provider: &&dyn Provider| *preferred == provider.name();
        if suitable.iter().any(|provider| !provider.is_paid()) {
            suitable.retain(|provider| !provider.is_paid() || is_first(provider));
        }
        suitable
    }

    /// The first one that can do an exercise and is ready. If none is, it says what the preferred one
    /// needs.
    pub fn choose(
        &self,
        resolved: &Value,
        exercise: &Value,
        preferred: &Value,
    ) -> Result<&dyn Provider> {
        let mut first = None;
        for provider in self.in_order(resolved, exercise, preferred) {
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
        let providers = self.0.iter();
        for provider in providers.filter(|one| names.contains(one.name())) {
            match provider.list(prefix) {
                Ok(found) => {
                    answered = true;
                    all.machines.extend(found.machines);
                    all.networks.extend(found.networks);
                }
                // It is normal that another computer cannot be reached.
                Err(_) if provider.is_remote() => {
                    answered = true;
                    all.silent.push(provider.name());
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
