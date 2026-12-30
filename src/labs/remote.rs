//! What only the labs in other computers need: the way to them, and that nothing stays on in them
//! when nobody uses it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::guest::Guest;
use super::lab::{self, Lab};
use super::provider::{Power, Provider};
use super::{aws, cml, oci, proxmox};
use crate::app::App;
use crate::error::{Code, Error, Result};

/// How often the machines hear from the application. They wait for much longer.
const RENEWAL: Duration = Duration::from_secs(60);
/// Time until something is deleted again, each time longer if it cannot be.
const FIRST_RETRY: Duration = Duration::from_secs(15);
const LAST_RETRY: Duration = Duration::from_secs(10 * 60);
const PAUSE: Duration = Duration::from_secs(3);

impl App {
    /// The servers and accounts that the learner can use, without their keys.
    pub fn connections(&self) -> Result<Value> {
        let labs = lab::all(&self.paths)?;
        let view = |name: &str, texts: Value| {
            let own = labs.iter().find(|lab| lab.is_simulator());
            let home = (name == cml::NAME).then(|| self.simulator_view(own));
            json!({
                "home": home,
                "name": name,
                "settings": self.connections.settings(name),
                "labs": labs.iter().filter(|lab| lab.is_in(name)).count(),
                "texts": texts,
                "budget": if name == aws::NAME { json!(self.budget().ok()) } else { Value::Null },
            })
        };
        let scripts = json!({
            "prepare": proxmox::script("prepare", &self.paths),
            "remove": proxmox::script("remove", &self.paths),
        });
        // Until it is known, whoever copies it writes it.
        let amazon = self.connections.settings(aws::NAME).unwrap_or_default();
        let region = amazon["region"].as_str().unwrap_or("{region}");
        let policy = aws::policy(&self.managed_services()?, region);
        let policy = serde_json::to_string_pretty(&policy)?;
        Ok(json!([
            view(proxmox::NAME, scripts),
            view(cml::NAME, json!({})),
            view(oci::NAME, oci::texts()?),
            view(
                aws::NAME,
                json!({ "policy": policy, "place": aws::policy_name() })
            ),
        ]))
    }

    /// What is left to use for free in one of them.
    pub fn balance(&self, name: &str) -> Result<Value> {
        Ok(json!(self.environments.get(name)?.balance()?))
    }

    /// Whether what is needed to use one of them is still in its place.
    pub fn check_connection(&self, name: &str) -> Result<()> {
        self.environments.get(name)?.check()
    }

    /// Tries what the learner has written, and keeps it if it works.
    pub fn connect(self: &Arc<Self>, name: &str, written: &Value) -> Result<()> {
        self.refuse_unknown(name)?;
        let _turn = self.reserve(&place(name))?;
        let (settings, key) = match name {
            aws::NAME => aws::try_settings(written)?,
            oci::NAME => oci::try_settings(written)?,
            cml::NAME => cml::try_settings(written)?,
            _ => proxmox::try_settings(written)?,
        };
        self.refuse_home(name)?;
        let old = self.connections.known(name)?;
        // Nobody would delete what is in the other one.
        if !old.is_none_or(|old| is_same_place(name, &old, &settings)) {
            self.refuse_labs(name)?;
        }
        self.connections.save(name, settings, &key)?;
        self.events.changed("labs");
        Ok(())
    }

    /// Forgets one of them and its key. What the labs have in it has to be deleted before.
    pub fn disconnect(self: &Arc<Self>, name: &str) -> Result<()> {
        self.refuse_unknown(name)?;
        let _turn = self.reserve(&place(name))?;
        self.refuse_labs(name)?;
        self.refuse_home(name)?;
        self.connections.remove(name)?;
        self.events.changed("labs");
        Ok(())
    }

    /// What there is in a server or an account of labs of which this computer knows nothing: it lost
    /// its files, or they are of another computer.
    pub fn lost_labs(&self, name: &str) -> Result<Value> {
        let lost = self.find_lost(name)?.into_iter();
        Ok(lost
            .map(|(id, names)| json!({ "id": id, "names": names }))
            .collect())
    }

    /// Deletes one of them as any other lab, although it takes several tries.
    pub fn delete_lost(self: &Arc<Self>, name: &str, id: &str) -> Result<()> {
        let names = self.find_lost(name)?.remove(id);
        let names = names.ok_or_else(|| Error::new(Code::NotFound, id))?;
        let mut lab = Lab::lost(id, name, &names);
        lab.adopt(self.environments.get(name)?);
        self.adopt_space(&mut lab)?;
        lab.save(&self.paths)?;
        self.delete_lab(id)
    }

    fn find_lost(&self, name: &str) -> Result<BTreeMap<String, Vec<String>>> {
        self.refuse_unknown(name)?;
        let mut lost = lab::by_lab(self.environments.get(name)?.names(&lab::mark())?);
        // Read later, so that one that is being made is not here.
        for lab in lab::every(&self.paths)? {
            lost.remove(&lab.id);
        }
        for foreign in lab::foreign(&self.paths)? {
            lost.remove(&foreign.id);
        }
        Ok(lost)
    }

    fn refuse_unknown(&self, name: &str) -> Result<()> {
        match name {
            proxmox::NAME | cml::NAME | aws::NAME | oci::NAME => Ok(()),
            _ => Err(Error::new(Code::NotFound, name)),
        }
    }

    /// The one of this computer is only left by deleting its machine.
    fn refuse_home(&self, name: &str) -> Result<()> {
        match name == cml::NAME && lab::every(&self.paths)?.iter().any(Lab::is_simulator) {
            true => Err(Error::new(Code::LabsExist, name)),
            false => Ok(()),
        }
    }

    pub(super) fn refuse_labs(&self, name: &str) -> Result<()> {
        let labs = lab::every(&self.paths)?;
        let foreign = lab::foreign(&self.paths)?;
        let mut places = foreign.iter().flat_map(lab::Foreign::places);
        // One without a record does not say where it is.
        let provider = self.environments.get(name);
        let is_in = |id: &String| {
            let names = provider.as_ref().map(|one| one.names(&lab::prefix_of(id)));
            matches!(names, Ok(Ok(names)) if !names.is_empty())
        };
        let is_used = labs.iter().any(|lab| lab.is_in(name))
            || places.any(|place| place == name)
            || lab::damaged(&self.paths)?.iter().any(is_in);
        match is_used {
            true => Err(Error::new(Code::LabsExist, name)),
            false => Ok(()),
        }
    }

    /// Whether its machines are in another computer.
    pub(super) fn is_remote(&self, lab: &Lab) -> bool {
        self.provider_of(lab).is_ok_and(Provider::is_remote)
    }

    /// Whether anything of it is in another computer: its machines, or what is made in an account.
    pub(super) fn is_elsewhere(&self, lab: &Lab) -> bool {
        lab.cloud().is_some() || self.is_remote(lab)
    }

    /// While the application is open, tells the machines of other computers that there is still
    /// someone, and goes on deleting what could not be deleted.
    pub fn watch_remote(self: &Arc<Self>) {
        let app = self.clone();
        thread::spawn(move || {
            let mut renewed = Instant::now();
            let mut idle = None;
            let mut retries: BTreeMap<String, (Instant, Duration)> = BTreeMap::new();
            while !app.closing.load(Ordering::Relaxed) {
                thread::sleep(PAUSE);
                let labs = lab::all(&app.paths).unwrap_or_default();
                let labs: Vec<_> = labs.iter().filter(|lab| app.is_elsewhere(lab)).collect();
                if renewed.elapsed() > RENEWAL {
                    for lab in &labs {
                        if app.is_remote(lab) {
                            app.call_machines(lab, "hello");
                            app.rest(lab);
                        }
                        app.watch_space(lab);
                    }
                    // It is counted again in a while, since the last time that it could be.
                    let _ = app.count_spending();
                    app.rest_simulator(&mut idle);
                    renewed = Instant::now();
                }
                app.retry_deletions(&labs, &mut retries);
            }
        });
    }

    fn retry_deletions(
        self: &Arc<Self>,
        labs: &[&Lab],
        retries: &mut BTreeMap<String, (Instant, Duration)>,
    ) {
        let is_left = |lab: &&&Lab| !lab.complete && !self.is_reserved(&lab.place());
        let left: Vec<_> = labs.iter().filter(is_left).collect();
        retries.retain(|id, _| labs.iter().any(|lab| lab.id == *id));
        for lab in left {
            let first = || (Instant::now(), FIRST_RETRY);
            let (last, wait) = retries.entry(lab.id.clone()).or_insert_with(first);
            if last.elapsed() < *wait {
                continue;
            }
            // While it is being deleted it is not here, so the time counts from the end.
            (*last, *wait) = (Instant::now(), (*wait * 2).min(LAST_RETRY));
            let _ = self.delete_lab(&lab.id);
        }
    }

    /// A machine can turn itself off, and what it had goes on being paid.
    fn rest(&self, lab: &Lab) {
        if lab.complete
            && !self.is_reserved(&lab.place())
            && let Ok(provider) = self.provider_of(lab)
        {
            // It is done again in a while.
            let _ = provider.rest(&lab.prefix());
        }
    }

    /// Says something to each machine of a lab that is on. One that does not answer can be doing
    /// something else.
    fn call_machines(&self, lab: &Lab, what: &str) {
        let Ok(provider) = self.provider_of(lab) else {
            return;
        };
        let found = provider.list(&lab.prefix()).unwrap_or_default().machines;
        let folder = lab.folder(&self.paths);
        for machine in lab.systems() {
            let is_on = found
                .iter()
                .any(|found| found.name == machine.name && found.power == Power::On);
            if is_on {
                let guest = Guest::new(provider, lab, machine, &folder);
                let _ = guest.ask(&json!({ "do": what }), &[]);
            }
        }
    }

    /// Leaves on the machines of a lab, as the learner wants, although nobody is with them.
    pub(super) fn hold(&self, lab: &Lab) {
        if self.is_remote(lab) {
            self.call_machines(lab, "hold");
        }
    }
}

/// Name of its reservation.
fn place(name: &str) -> String {
    format!("connection/{name}")
}

/// Whether two connections with one of them see the same labs.
fn is_same_place(name: &str, one: &Value, other: &Value) -> bool {
    // It only shows to each user their own labs.
    let user = (name == cml::NAME).then_some("user");
    let parts = ["address", "account", "region", "place"].into_iter();
    parts.chain(user).all(|part| one[part] == other[part])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_user_only_sees_other_labs_in_a_simulator() {
        let of = |address: &str, user: &str| json!({ "address": address, "user": user });
        let one = of("https://one", "one");
        for (name, other, wanted) in [
            (cml::NAME, of("https://one", "one"), true),
            (cml::NAME, of("https://one", "other"), false),
            (cml::NAME, of("https://other", "one"), false),
            (oci::NAME, of("https://one", "other"), true),
        ] {
            assert_eq!(is_same_place(name, &one, &other), wanted, "{name} {other}");
        }
    }
}
