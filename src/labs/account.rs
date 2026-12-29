//! The labs in the account of the learner. The application does not make what is in them, so it writes
//! down what there was before, and each thing that appears while the lab is open. It only deletes those,
//! and only when they cannot be of anyone else.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use standard::certification::strings;
use standard::text::{self, Placeholder};

use super::lab::Lab;
use super::provider::{Account, Entry, Resource};
use crate::app::App;
use crate::engine::variables::{Values, fill_with};
use crate::error::{Code, Error, Result};
use crate::library;
use crate::paths::{now, write_whole};

const RECORD: &str = "space.json";
/// Seconds without looking after which what appears could be of someone else.
const UNSEEN: i64 = 5 * 60;
/// Seconds that the clock of the computer can go back without someone having changed it.
const SETBACK: i64 = 60;
const LIST_LIMIT: Duration = Duration::from_secs(60);

/// Kind and identifier.
pub type Name = (String, String);

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Space {
    kinds: Vec<String>,
    /// What does not belong to the lab.
    others: BTreeSet<Name>,
    own: BTreeSet<Name>,
    /// What has just been deleted, while the list goes on having it. Something else can have its name
    /// later.
    #[serde(default)]
    deleted: BTreeSet<Name>,
    /// What appeared while nobody was looking. The learner says of whom it is.
    unclear: BTreeSet<Name>,
    /// Whether the key of the lab cannot make anything now.
    is_sealed: bool,
    seen: i64,
    /// Name of the cloud in which it is.
    account: String,
}

impl Space {
    /// Writes down whatever is new.
    fn take_in(&mut self, found: &[Resource], now: i64) {
        let found: BTreeSet<Name> = found.iter().map(name).collect();
        self.own.retain(|name| found.contains(name));
        self.unclear.retain(|name| found.contains(name));
        self.deleted.retain(|name| found.contains(name));
        let is_watched = (-SETBACK..=UNSEEN).contains(&(now - self.seen));
        for name in found {
            let is_known = [&self.others, &self.own, &self.unclear, &self.deleted]
                .iter()
                .any(|known| known.contains(&name));
            let place = match () {
                () if is_known => continue,
                // The learner has made it in another way.
                () if self.is_sealed => &mut self.others,
                () if is_watched => &mut self.own,
                () => &mut self.unclear,
            };
            place.insert(name);
        }
        self.seen = now;
    }

    /// What the application has made for the lab. If it was there before, it is not of the lab, and the
    /// answer is no.
    fn keep(&mut self, made: &Name) -> bool {
        if self.others.contains(made) {
            return false;
        }
        self.unclear.remove(made);
        self.deleted.remove(made);
        self.own.insert(made.clone());
        true
    }

    /// What was there before the lab never becomes its own.
    fn claim(&mut self, resources: &[Name], are_own: bool) {
        for name in resources {
            if self.unclear.remove(name) | self.own.remove(name) {
                let place = if are_own {
                    &mut self.own
                } else {
                    &mut self.others
                };
                place.insert(name.clone());
            }
        }
    }
}

fn name(resource: &Resource) -> Name {
    (resource.kind.clone(), resource.id.clone())
}

/// Only one looks at a time, so that nobody writes over what another one has seen.
static TURN: Mutex<()> = Mutex::new(());

/// What a lab declares about the account, if it happens in it.
fn declared(lab: &Lab) -> Option<&Value> {
    lab.content["lab"]
        .get("cloud")
        .filter(|cloud| !cloud.is_null())
}

/// Those that can be made in it.
fn kinds(cloud: &Value) -> Vec<String> {
    let kinds = strings(&cloud["resources"]);
    kinds.map(str::to_string).collect()
}

impl App {
    fn space_file(&self, lab: &Lab) -> PathBuf {
        lab.folder(&self.paths).join(RECORD)
    }

    fn space(&self, lab: &Lab) -> Result<Option<Space>> {
        match fs::read(self.space_file(lab)) {
            Ok(written) => serde_json::from_slice(&written)
                .map(Some)
                .map_err(|error| Error::new(Code::DamagedSpace, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn account(&self, lab: &Lab) -> Result<&dyn Account> {
        let name = lab.cloud().unwrap_or_default();
        let account = self.environments.get(&name)?.account();
        account.ok_or_else(|| Error::new(Code::NotSupported, name))
    }

    /// Looks at what there is, writes it down and changes the record.
    fn look_at_space(&self, lab: &Lab, change: impl FnOnce(&mut Space)) -> Result<Vec<Resource>> {
        let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
        let Some(mut space) = self.space(lab)? else {
            return Ok(Vec::new());
        };
        let mut found = self.account(lab)?.list(&space.kinds)?;
        space.take_in(&found, now());
        change(&mut space);
        write_whole(&self.space_file(lab), &serde_json::to_vec_pretty(&space)?)?;
        found.retain(|resource| space.own.contains(&name(resource)));
        Ok(found)
    }

    /// Fails if what a lab declares about the account cannot be, before there is anything of it.
    pub(super) fn check_space(&self, lab: &Lab) -> Result<()> {
        match declared(lab) {
            Some(cloud) => self.account(lab)?.check_kinds(&kinds(cloud)),
            None => Ok(()),
        }
    }

    /// Prepares the account for a lab, if it happens in it.
    pub(super) fn make_space(&self, lab: &Lab) -> Result<()> {
        let Some(cloud) = declared(lab) else {
            return Ok(());
        };
        let account = self.account(lab)?;
        let kinds = kinds(cloud);
        // Before anything can be made, what there was.
        let space = Space {
            others: account.list(&kinds)?.iter().map(name).collect(),
            kinds,
            is_sealed: true,
            seen: now(),
            account: lab.cloud().unwrap_or_default(),
            ..Space::default()
        };
        write_whole(&self.space_file(lab), &serde_json::to_vec_pretty(&space)?)?;
        self.open_space(lab)
    }

    /// Lets the learner make things.
    pub(super) fn open_space(&self, lab: &Lab) -> Result<()> {
        let Some(space) = self.space(lab)? else {
            return Ok(());
        };
        let was_sealed = space.is_sealed;
        if was_sealed {
            // What the learner has made meanwhile is not of the lab.
            self.look_at_space(lab, |space| space.is_sealed = false)?;
        }
        let space = self.space(lab)?.unwrap_or_default();
        let others: Vec<_> = space.others.iter().chain(&space.unclear).collect();
        let opened = self
            .account(lab)?
            .open(&lab.prefix(), &space.kinds, &others);
        if let Err(error) = &opened
            && (was_sealed || error.code == Code::RolesInAccount)
        {
            // What the learner makes from here on is not of the lab.
            let _ = self.seal_space(lab);
        }
        opened
    }

    /// Nothing else can be made with the key of the lab, and everything that it made is written down.
    pub(super) fn seal_space(&self, lab: &Lab) -> Result<()> {
        match self.space(lab) {
            Ok(Some(space)) if !space.is_sealed => {
                self.account(lab)?.seal(&lab.prefix())?;
                self.look_at_space(lab, |space| space.is_sealed = true)
                    .map(drop)
            }
            Ok(_) => Ok(()),
            // Nor when nobody knows what it had made.
            Err(error) => self.account(lab)?.seal(&lab.prefix()).and(Err(error)),
        }
    }

    /// Makes something in the account, as a step of the certification asks.
    pub(super) fn make_resource(&self, lab: &Lab, step: &Value, values: &Values) -> Result<()> {
        if self.space(lab)?.is_some_and(|space| space.is_sealed) {
            self.open_space(lab)?;
        }
        let step = self.filled_step(lab, step, values)?;
        let text = |name: &str| step[name].as_str().unwrap_or_default();
        let kind = text("resource").to_string();
        let made =
            self.account(lab)?
                .make(&lab.prefix(), &kind, text("name"), &step["properties"])?;
        let made = (kind, made);
        let start = Instant::now();
        loop {
            let mut is_new = false;
            let own = self.look_at_space(lab, |space| is_new = space.keep(&made))?;
            if !is_new {
                let detail = format!("{} {}: it already existed", made.0, made.1);
                return Err(Error::new(Code::Cloud, detail));
            }
            // The list can take a while to have it, and until then nobody would know of whom it is.
            if own.iter().any(|resource| name(resource) == made) {
                return Ok(());
            }
            if start.elapsed() > LIST_LIMIT {
                return Err(Error::new(Code::Cloud, format!("{} {}", made.0, made.1)));
            }
            thread::sleep(Duration::from_secs(1));
        }
    }

    /// Puts in a step the values that it uses, and what identifies each resource that it names.
    pub(super) fn filled_step(&self, lab: &Lab, step: &Value, values: &Values) -> Result<Value> {
        let known = self.known_resources(lab, step)?;
        let lookup = lab.lookup(values);
        let mut step = step.clone();
        fill_with(&mut step, &|placeholder| match placeholder {
            Placeholder::Resource(id) => known.get(id).cloned(),
            other => lookup(other),
        });
        Ok(step)
    }

    /// What identifies in the account each resource that a step names.
    fn known_resources(&self, lab: &Lab, step: &Value) -> Result<Values> {
        let written = step.to_string();
        let ids: BTreeSet<_> = text::placeholders(&written)
            .filter_map(|(placeholder, _)| match placeholder {
                Placeholder::Resource(id) => Some(id),
                _ => None,
            })
            .collect();
        let mut known = Values::new();
        if ids.is_empty() {
            return Ok(known);
        }
        let own = self.look_at_space(lab, |_| {})?;
        for id in ids {
            let missing = || Error::new(Code::MissingResource, id);
            let (kind, name) = lab.resource(id).ok_or_else(missing)?;
            let found = self.account(lab)?.find(&own, &kind, &name)?;
            known.insert(id.to_string(), found.ok_or_else(missing)?.id);
        }
        Ok(known)
    }

    /// Deletes what the learner has made in a lab.
    pub(super) fn empty_space(&self, lab: &Lab) -> Result<()> {
        loop {
            let own = self.look_at_space(lab, |_| {})?;
            if own.is_empty() {
                return Ok(());
            }
            self.account(lab)?.remove(&own)?;
            // The list can go on having for a while what is no longer there.
            let own: BTreeSet<_> = own.iter().map(name).collect();
            self.look_at_space(lab, |space| {
                space.own.retain(|name| !own.contains(name));
                space.deleted.extend(own);
            })?;
        }
    }

    /// Takes charge of what a lost lab has in an account. What it wrote down is still of use, and without it
    /// only its key can be closed.
    pub(super) fn adopt_space(&self, lab: &mut Lab) -> Result<()> {
        match (self.space(lab), &lab.account) {
            (Ok(Some(space)), _) => lab.account = Some(space.account),
            (Ok(None), Some(account)) => {
                let space = Space {
                    is_sealed: true,
                    account: account.clone(),
                    ..Space::default()
                };
                fs::create_dir_all(lab.folder(&self.paths))?;
                let written = serde_json::to_vec_pretty(&space)?;
                write_whole(&self.space_file(lab), &written)?;
            }
            (Ok(None), None) => {}
            // The learner is told when it cannot be deleted.
            (Err(_), _) => {
                let mut all = self.environments.iter();
                let own = all.find(|provider| provider.account().is_some());
                lab.account = lab.account.take().or(own.map(|one| one.name().to_string()));
            }
        }
        Ok(())
    }

    pub(super) fn remove_space(&self, lab: &Lab) -> Result<()> {
        if self.space(lab)?.is_none() {
            return Ok(());
        }
        self.seal_space(lab)?;
        self.empty_space(lab)?;
        self.account(lab)?.close(&lab.prefix())?;
        let unclear = self.space(lab)?.unwrap_or_default().unclear;
        match unclear.is_empty() {
            true => Ok(()),
            // Neither left on without saying it, nor deleted without asking.
            false => Err(Error::new(Code::UnclearResources, unclear.len())
                .with(json!(unclear.iter().map(view).collect::<Vec<_>>()))),
        }
    }

    /// Writes down what is new in the labs that are open.
    pub(super) fn watch_space(&self, lab: &Lab) {
        let is_open = self
            .space(lab)
            .is_ok_and(|space| space.is_some_and(|space| !space.is_sealed));
        if is_open && lab.complete && !self.is_reserved(&lab.place()) {
            // Without a connection it is looked at later.
            let _ = self.look_at_space(lab, |_| {});
        }
    }

    /// The learner says of whom are some things: those that appeared while nobody was looking, or that
    /// someone else made meanwhile.
    pub fn claim_resources(
        self: &Arc<Self>,
        id: &str,
        resources: &[Name],
        are_own: bool,
    ) -> Result<()> {
        let lab = self.lab(id)?;
        let _turn = self.reserve(&lab.place())?;
        self.look_at_space(&lab, |space| space.claim(resources, are_own))?;
        self.events.changed("labs");
        Ok(())
    }

    /// A key for the learner, which lasts for an hour.
    pub fn enter_space(self: &Arc<Self>, id: &str) -> Result<Entry> {
        let lab = self.lab(id)?;
        let _turn = self.reserve(&lab.place())?;
        if !lab.complete || self.space(&lab)?.is_none() {
            return Err(Error::new(Code::NotFound, id));
        }
        self.open_space(&lab)?;
        self.account(&lab)?.enter(&lab.prefix())
    }

    /// What the learner has made, as it was the last time that it was looked at.
    pub(super) fn space_view(&self, lab: &Lab) -> Value {
        let views = |names: &BTreeSet<Name>| names.iter().map(view).collect::<Vec<_>>();
        match self.space(lab) {
            Ok(Some(space)) => json!({
                "own": views(&space.own), "unclear": views(&space.unclear), "seen": space.seen,
            }),
            _ => Value::Null,
        }
    }

    /// What a check asks about: whether it exists, and how it is.
    pub(super) fn ask_space(&self, lab: &Lab, check: &Value) -> Result<Value> {
        let own = self.look_at_space(lab, |_| {})?;
        let text = |name: &str| check[name].as_str().unwrap_or_default();
        let found = self
            .account(lab)?
            .find(&own, text("resource"), text("name"))?;
        Ok(match found {
            Some(found) => json!({ "exists": true, "properties": found.properties }),
            None => json!({ "exists": false }),
        })
    }

    /// The services that the labs of the certifications of the learner manage.
    pub(super) fn managed_services(&self) -> Result<BTreeSet<String>> {
        let mut services = BTreeSet::new();
        for record in library::records(&self.store)? {
            // One that cannot be read is said in its own page.
            let Ok(content) = self.content(&record.key, "en") else {
                continue;
            };
            let labs = content.resolved["labs"].as_object().into_iter().flatten();
            let kinds = labs.flat_map(|(_, lab)| strings(&lab["cloud"]["resources"]));
            let services_of = kinds.filter(|kind| !manages_keys(kind)).filter_map(service);
            services.extend(services_of);
        }
        Ok(services)
    }
}

/// The one of a kind of things, as the permissions call it.
fn service(kind: &str) -> Option<String> {
    kind.split("::").nth(1).map(str::to_lowercase)
}

/// With one of these, a lab could give itself permission for anything else.
pub(super) fn manages_keys(kind: &str) -> bool {
    gives_keys(&service(kind).unwrap_or_default())
}

/// The same, of a service as the permissions call it.
pub(super) fn gives_keys(service: &str) -> bool {
    let services = [
        "iam",
        "sts",
        "organizations",
        "sso",
        "sso-directory",
        "identitystore",
        "rolesanywhere",
        // What a stack changes is done with the permissions of the stack.
        "cloudformation",
    ];
    services.contains(&service)
}

fn view((kind, id): &Name) -> Value {
    json!({ "kind": kind, "id": id })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resources(ids: &[&str]) -> Vec<Resource> {
        let one = |id: &&str| Resource {
            kind: "network".into(),
            id: id.to_string(),
            properties: Value::Null,
        };
        ids.iter().map(one).collect()
    }

    #[test]
    fn the_learner_only_moves_what_appeared_in_the_lab() {
        let mut space = Space {
            others: resources(&["before"]).iter().map(name).collect(),
            seen: 1000,
            ..Space::default()
        };
        space.take_in(&resources(&["before", "one", "two"]), 1060);
        let names: Vec<_> = resources(&["before", "one"]).iter().map(name).collect();
        space.claim(&names, false);
        space.claim(&names, true);
        assert_eq!(ids(&space.own), ["two"]);
        assert_eq!(ids(&space.others), ["before", "one"]);
    }

    fn ids(names: &BTreeSet<Name>) -> Vec<&str> {
        names.iter().map(|(_, id)| id.as_str()).collect()
    }

    #[test]
    fn what_was_there_before_is_never_made_by_the_lab() {
        let mut space = Space {
            others: resources(&["before"]).iter().map(name).collect(),
            seen: 1000,
            ..Space::default()
        };
        let one = |id: &str| ("network".to_string(), id.to_string());
        assert!(!space.keep(&one("before")) && space.own.is_empty());
        assert!(space.keep(&one("made")));
        // Deleted, the list goes on having it for a while, and after that another one has its name.
        space.own.clear();
        space.deleted.insert(one("made"));
        space.take_in(&resources(&["before", "made"]), 1010);
        assert!(space.own.is_empty());
        space.take_in(&resources(&["before"]), 1020);
        space.take_in(&resources(&["before", "made"]), 1030);
        assert_eq!(ids(&space.own), ["made"]);
    }

    #[test]
    fn with_another_clock_nobody_was_looking() {
        let look = |now| {
            let mut space = Space {
                seen: 100_000,
                ..Space::default()
            };
            space.take_in(&resources(&["one"]), now);
            (space.own.len(), space.unclear.len())
        };
        // It could have been hours, and the clock put back meanwhile.
        assert_eq!(look(10_000), (0, 1));
        // The computer has only corrected it.
        assert_eq!(look(99_999), (1, 0));
    }

    #[test]
    fn a_lab_does_not_manage_keys() {
        for kind in [
            "AWS::IAM::Role",
            "AWS::SSO::Assignment",
            "AWS::IdentityStore::GroupMembership",
            "AWS::CloudFormation::Stack",
        ] {
            assert!(manages_keys(kind), "{kind}");
        }
        assert!(!manages_keys("AWS::S3::Bucket"));
    }

    #[test]
    fn only_what_appears_in_an_open_lab_is_its_own() {
        let mut space = Space {
            others: resources(&["before"]).iter().map(name).collect(),
            seen: 1000,
            ..Space::default()
        };
        space.take_in(&resources(&["before", "one"]), 1060);
        assert_eq!(ids(&space.own), ["one"]);
        // Closed, the learner makes something by other means.
        space.is_sealed = true;
        space.take_in(&resources(&["before", "one", "mine"]), 9000);
        assert_eq!(
            (ids(&space.own), ids(&space.others)),
            (vec!["one"], vec!["before", "mine"])
        );
        // It lost its power while it was open.
        space.is_sealed = false;
        space.take_in(&resources(&["before", "mine", "one", "two"]), 20000);
        assert_eq!(
            (ids(&space.own), ids(&space.unclear)),
            (vec!["one"], vec!["two"])
        );
        // What is no longer there is forgotten.
        space.take_in(&resources(&["before", "mine"]), 20010);
        assert!(space.own.is_empty() && space.unclear.is_empty());
    }
}
