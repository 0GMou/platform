//! The labs in the account of the learner. The application does not make what is in them, so it writes
//! down what there was before, and each thing that appears while the lab is open. It only deletes those,
//! and only when they cannot be of anyone else.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use standard::certification::strings;
use standard::text::{self, Placeholder};

use super::Work;
use super::lab::{self, Lab};
use super::provider::{Account, Entry, Resource};
use super::turns::Turn;
use crate::app::App;
use crate::engine::variables::{Values, fill_with};
use crate::error::{Code, Error, Result};
use crate::library;
use crate::paths::{now, read, write_whole};

const RECORD: &str = "space.json";
/// Seconds without looking after which what appears could be of someone else.
const UNSEEN: i64 = 5 * 60;
/// Seconds that the clock of the computer can go back without someone having changed it.
const SETBACK: i64 = 60;
/// The list can take this long to have what has just been made.
const LIST_LIMIT: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_secs(3);
/// Seconds that a key of the learner lasts.
const KEY_LIFE: i64 = 60 * 60;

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
    deleted: BTreeSet<Name>,
    /// What appeared while nobody was looking. The learner says of whom it is.
    unclear: BTreeSet<Name>,
    /// If the key of the lab cannot make anything now, the time from which the list has all that it made.
    sealed: Option<i64>,
    /// Until when something can have been made with it that nobody was waiting for.
    lent: Option<i64>,
    /// It was sealed because the learner opened another lab of the account.
    is_displaced: bool,
    seen: i64,
    /// Name of the cloud in which it is.
    account: String,
    /// What the other labs of the account have now.
    #[serde(skip)]
    taken: BTreeSet<Name>,
    /// What there is now that was made in another way.
    #[serde(skip)]
    strangers: BTreeSet<Name>,
}

impl Space {
    /// Writes down whatever is new.
    fn take_in(&mut self, found: &[Resource], now: i64) {
        let found: BTreeSet<Name> = found.iter().map(name).collect();
        self.taken.retain(|name| found.contains(name));
        self.forget(|name| !found.contains(name));
        let is_closed = self.sealed.is_some() && !self.is_settling();
        let is_watched = (-SETBACK..=UNSEEN).contains(&(now - self.seen));
        for name in found {
            if self.knows(&name) {
                continue;
            }
            let place = match self.sealed {
                Some(_) if is_closed => &mut self.strangers,
                None if is_watched => &mut self.own,
                _ => &mut self.unclear,
            };
            place.insert(name);
        }
        self.seen = now;
    }

    /// Something else can have later the name of what is no longer there. The answer is whether it had any.
    fn forget(&mut self, is_gone: impl Fn(&Name) -> bool) -> bool {
        let mut had_any = false;
        for names in [&mut self.own, &mut self.unclear, &mut self.deleted] {
            let count = names.len();
            names.retain(|name| !is_gone(name));
            had_any |= names.len() < count;
        }
        had_any
    }

    fn knows(&self, name: &Name) -> bool {
        let mut known = [&self.others, &self.taken].into_iter().chain(self.whole());
        known.any(|known| known.contains(name))
    }

    /// Everything that is of the lab, or could be.
    fn whole(&self) -> [&BTreeSet<Name>; 3] {
        [&self.own, &self.unclear, &self.deleted]
    }

    /// What it did not make, or nobody knows yet.
    fn not_own(&self) -> BTreeSet<Name> {
        let sets = [&self.others, &self.taken, &self.unclear];
        sets.into_iter().flatten().cloned().collect()
    }

    /// Whether something that was made with its key can still appear, although it is sealed.
    fn is_settling(&self) -> bool {
        self.sealed.is_some_and(|moment| self.seen < moment)
    }

    /// What is there before it is open is not of the lab.
    fn open(&mut self) {
        self.others.append(&mut self.strangers);
        self.sealed = None;
        self.is_displaced = false;
    }

    fn seal(&mut self, now: i64) {
        let last = self
            .lent
            .map(|lent| lent.min(now) + LIST_LIMIT.as_secs() as i64);
        self.sealed = Some(last.unwrap_or_default());
    }

    /// What the application has made for the lab. If it was there before, it is not of the lab, and the
    /// answer is no.
    fn keep(&mut self, made: &Name) -> bool {
        if self.others.contains(made) || self.taken.contains(made) {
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
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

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
        match read(&self.space_file(lab)) {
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

    fn write_space(&self, lab: &Lab, space: &Space) -> Result<()> {
        let written = serde_json::to_vec_pretty(space)?;
        match write_whole(&self.space_file(lab), &written) {
            // The lab has been deleted while it was looked at.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            written => Ok(written?),
        }
    }

    /// The same for whoever goes on without what was written down if it is damaged. It fails if it cannot be read
    /// now, because what another lab has would be taken for something of nobody.
    fn sound_space(&self, lab: &Lab) -> Result<Option<Space>> {
        match self.space(lab) {
            Err(error) if error.code == Code::DamagedSpace => Ok(None),
            space => space,
        }
    }

    /// The other labs of the account that can make some of the same things, with their records. They are known by
    /// what they have in it: if the record of any other lab cannot be read, it does not matter here.
    fn neighbours(&self, lab: &Lab, kinds: &[String]) -> Result<Vec<(Lab, Space)>> {
        let cloud = lab.cloud().unwrap_or_default();
        let mut near = Vec::new();
        for id in lab::folders(&self.paths)? {
            let mut other = Lab {
                id,
                ..Lab::default()
            };
            if other.id == lab.id {
                continue;
            }
            if let Some(space) = self.sound_space(&other)?
                && space.account == cloud
                && space.kinds.iter().any(|kind| kinds.contains(kind))
            {
                other.account = Some(space.account.clone());
                near.push((other, space));
            }
        }
        Ok(near)
    }

    /// Looks at what there is, writes it down and changes the record.
    fn look_at_space(&self, lab: &Lab, change: impl FnOnce(&mut Space)) -> Result<Vec<Resource>> {
        let _turn = turn();
        let Some(mut space) = self.space(lab)? else {
            return Ok(Vec::new());
        };
        let mut found = self.account(lab)?.list(&space.kinds)?;
        let there: BTreeSet<_> = found.iter().map(name).collect();
        for (other, mut known) in self.neighbours(lab, &space.kinds)? {
            if known.forget(|name| space.kinds.contains(&name.0) && !there.contains(name)) {
                self.write_space(&other, &known)?;
            }
            let whole = known.whole().into_iter().flatten();
            space.taken.extend(whole.cloned());
        }
        space.take_in(&found, now());
        change(&mut space);
        self.write_space(lab, &space)?;
        found.retain(|resource| space.own.contains(&name(resource)));
        Ok(found)
    }

    /// Only changes the record.
    fn change_space(&self, lab: &Lab, change: impl FnOnce(&mut Space)) -> Result<()> {
        let _turn = turn();
        let Some(mut space) = self.space(lab)? else {
            return Ok(());
        };
        change(&mut space);
        self.write_space(lab, &space)
    }

    /// Fails if what a lab declares about the account cannot be, before there is anything of it.
    pub(super) fn check_space(&self, lab: &Lab) -> Result<()> {
        let Some(cloud) = declared(lab) else {
            return Ok(());
        };
        let (account, kinds) = (self.account(lab)?, kinds(cloud));
        account.check_kinds(&kinds)?;
        // If the key of the learner cannot look at them, the lab could be neither opened nor deleted.
        account.list(&kinds).map(drop)
    }

    /// Each kind of things of its account, for one lab at a time. Opening one closes those that share some,
    /// and what is being made in them would stop halfway.
    fn turns_in_account(
        &self,
        lab: &Lab,
        goes_on: impl Fn() -> Result<()>,
    ) -> Result<Vec<Turn<'_>>> {
        let cloud = lab.cloud().unwrap_or_default();
        let kinds = self.space(lab)?.unwrap_or_default().kinds;
        // Everyone takes them in the same order, so that no two wait for each other.
        let kinds: BTreeSet<_> = kinds.into_iter().collect();
        let turns = kinds.iter().map(|kind| {
            let name = format!("account/{cloud}/{kind}");
            self.importing.take(&name, &goes_on)
        });
        turns.collect()
    }

    /// Prepares the account for a lab, if it happens in it.
    pub(super) fn make_space(&self, lab: &Lab, work: &Work) -> Result<()> {
        let Some(cloud) = declared(lab) else {
            return Ok(());
        };
        let space = Space {
            kinds: kinds(cloud),
            sealed: Some(0),
            account: lab.cloud().unwrap_or_default(),
            ..Space::default()
        };
        self.write_space(lab, &space)?;
        self.wake_space(lab, work)
    }

    /// Lets the learner make things in a lab that is sealed.
    pub(super) fn wake_space(&self, lab: &Lab, work: &Work) -> Result<()> {
        if lab.cloud().is_none() {
            return Ok(());
        }
        let _turns = self.turns_in_account(lab, || work.check())?;
        self.open_sealed(lab, work)
    }

    fn open_sealed(&self, lab: &Lab, work: &Work) -> Result<()> {
        match self.space(lab)? {
            Some(space) if space.sealed.is_some() => self.open_space(lab, || work.check()),
            _ => Ok(()),
        }
    }

    /// Lets the learner make things. It needs the turns in the account.
    fn open_space(&self, lab: &Lab, goes_on: impl Fn() -> Result<()>) -> Result<()> {
        let Some(space) = self.space(lab)? else {
            return Ok(());
        };
        // With two of them open, nobody would know of which one is what appears.
        for (other, _) in self.neighbours(lab, &space.kinds)? {
            self.close_space(&other, true)?;
            self.settle_space(&other, &goes_on)?;
        }
        let mut others = BTreeSet::new();
        self.look_at_space(lab, |space| {
            space.open();
            others = space.not_own();
        })?;
        let others: Vec<_> = others.iter().collect();
        let opened = self
            .account(lab)?
            .open(&lab.prefix(), &space.kinds, &others);
        if let Err(error) = &opened
            && (space.sealed.is_some() || error.code == Code::RolesInAccount)
        {
            // What the learner makes from here on is not of the lab.
            let _ = self.seal_space(lab);
        }
        opened
    }

    /// Nothing else can be made with the key of the lab, and everything that it made is written down.
    pub(super) fn seal_space(&self, lab: &Lab) -> Result<()> {
        self.close_space(lab, false)
    }

    fn close_space(&self, lab: &Lab, is_displaced: bool) -> Result<()> {
        match self.space(lab) {
            Ok(Some(space)) if space.sealed.is_none() => {
                self.account(lab)?.seal(&lab.prefix())?;
                let close = |space: &mut Space| {
                    space.seal(now());
                    space.is_displaced = is_displaced;
                };
                let looked = self.look_at_space(lab, close);
                if looked.is_err() {
                    // Its key is already of no use, although nobody could look at the last that it made.
                    self.change_space(lab, close)?;
                }
                looked.map(drop)
            }
            Ok(_) => Ok(()),
            // Nor when nobody knows what it had made.
            Err(error) => self.account(lab)?.seal(&lab.prefix()).and(Err(error)),
        }
    }

    /// Goes on looking at a lab that is sealed until the list has all that was made in it.
    fn settle_space(&self, lab: &Lab, goes_on: impl Fn() -> Result<()>) -> Result<()> {
        let is_settling =
            || -> Result<bool> { Ok(self.space(lab)?.is_some_and(|space| space.is_settling())) };
        let (start, mut pause) = (Instant::now(), Duration::ZERO);
        while is_settling()? {
            goes_on()?;
            thread::sleep(pause);
            pause = PAUSE;
            // The clock could have gone back.
            let is_over = start.elapsed() > LIST_LIMIT;
            self.look_at_space(lab, |space| {
                if is_over && space.is_settling() {
                    space.sealed = Some(0);
                }
            })?;
        }
        Ok(())
    }

    /// Makes something in the account, as a step of the certification asks.
    pub(super) fn make_resource(
        &self,
        lab: &Lab,
        step: &Value,
        values: &Values,
        work: &Work,
    ) -> Result<()> {
        let _turns = self.turns_in_account(lab, || work.check())?;
        self.open_sealed(lab, work)?;
        let step = self.filled_step(lab, step, values)?;
        let text = |name: &str| step[name].as_str().unwrap_or_default();
        let kind = text("resource").to_string();
        let account = self.account(lab)?;
        let made = account.make(&lab.prefix(), &kind, text("name"), &step["properties"]);
        let is_there = made.and_then(|id| self.find_made(lab, &(kind, id)));
        if is_there.is_err() {
            // It can appear all the same.
            self.change_space(lab, |space| space.lent = space.lent.max(Some(now())))?;
        }
        is_there
    }

    /// Waits until the list has what the application has just made for a lab.
    fn find_made(&self, lab: &Lab, made: &Name) -> Result<()> {
        let start = Instant::now();
        loop {
            let mut is_new = false;
            let own = self.look_at_space(lab, |space| is_new = space.keep(made))?;
            if !is_new {
                let detail = format!("{} {}: it already existed", made.0, made.1);
                return Err(Error::new(Code::Cloud, detail));
            }
            // The list can take a while to have it, and until then nobody would know of whom it is.
            if own.iter().any(|resource| name(resource) == *made) {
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
                    sealed: Some(0),
                    account: account.clone(),
                    ..Space::default()
                };
                fs::create_dir_all(lab.folder(&self.paths))?;
                self.write_space(lab, &space)?;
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
        // Nobody would look any more at what the learner had just made, and it would go on costing.
        self.settle_space(lab, || Ok(()))?;
        self.account(lab)?.close(&lab.prefix())?;
        let unclear = self.space(lab)?.unwrap_or_default().unclear;
        match unclear.is_empty() {
            true => Ok(()),
            // Neither left on without saying it, nor deleted without asking.
            false => Err(Error::new(Code::UnclearResources, unclear.len())
                .with(json!(unclear.iter().map(view).collect::<Vec<_>>()))),
        }
    }

    /// Writes down what is new in the labs that are open, or that were a moment ago.
    pub(super) fn watch_space(&self, lab: &Lab) {
        let can_change = self
            .space(lab)
            .is_ok_and(|space| space.is_some_and(|one| one.sealed.is_none() || one.is_settling()));
        if can_change && lab.complete && !self.is_reserved(&lab.place()) {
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
        if !are_own {
            self.leave_space(&lab, |name| resources.contains(name))?;
        }
        self.look_at_space(&lab, |space| space.claim(resources, are_own))?;
        self.events.changed("labs");
        Ok(())
    }

    /// What a lab does not have any more would be new for the one that is open. The learner says there whether
    /// it is of that one.
    pub(super) fn leave_space(&self, lab: &Lab, is_left: impl Fn(&Name) -> bool) -> Result<()> {
        let Some(space) = self.sound_space(lab)? else {
            return Ok(());
        };
        let left = space.whole().into_iter().flatten();
        let left: Vec<_> = left.filter(|name| is_left(name)).cloned().collect();
        for (other, _) in self.neighbours(lab, &space.kinds)? {
            self.change_space(&other, |space| {
                if space.sealed.is_none() {
                    space.unclear.extend(left.iter().cloned());
                }
            })?;
        }
        Ok(())
    }

    /// A key for the learner, which lasts for an hour.
    pub fn enter_space(self: &Arc<Self>, id: &str) -> Result<Entry> {
        let lab = self.lab(id)?;
        let turn = self.reserve(&lab.place())?;
        // It can have to wait until another one is closed, and the learner can cancel it.
        self.events.changed("labs");
        let entry = self.lend_key(&lab);
        drop(turn);
        self.events.changed("labs");
        entry
    }

    fn lend_key(&self, lab: &Lab) -> Result<Entry> {
        if !lab.complete || self.space(lab)?.is_none() {
            return Err(Error::new(Code::NotFound, &lab.id));
        }
        let goes_on = || self.check_cancelled(&lab.place());
        let _turns = self.turns_in_account(lab, goes_on)?;
        self.open_space(lab, goes_on)?;
        self.change_space(lab, |space| space.lent = Some(now() + KEY_LIFE))?;
        self.account(lab)?.enter(&lab.prefix())
    }

    /// What the learner has made, as it was the last time that it was looked at.
    pub(super) fn space_view(&self, lab: &Lab) -> Value {
        let views = |names: &BTreeSet<Name>| names.iter().map(view).collect::<Vec<_>>();
        match self.space(lab) {
            Ok(Some(space)) => json!({
                "own": views(&space.own),
                "unclear": views(&space.unclear),
                "seen": space.seen,
                "displaced": space.is_displaced,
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
    fn what_the_list_has_late_is_asked() {
        let space = |lent| {
            let mut space = Space {
                lent,
                seen: 1000,
                ..Space::default()
            };
            space.seal(1010);
            space.take_in(&[], 1011);
            space
        };
        // The next look can be hours later, because the application was closed.
        let mut late = space(Some(4600));
        late.take_in(&resources(&["late"]), 90_000);
        assert_eq!(
            (ids(&late.unclear), late.is_settling()),
            (vec!["late"], false)
        );
        late.take_in(&resources(&["late", "mine"]), 90_060);
        assert_eq!(
            (ids(&late.unclear), ids(&late.strangers)),
            (vec!["late"], vec!["mine"])
        );
        // Its key had ended long before, or nobody had it.
        for lent in [Some(900), None] {
            let mut quiet = space(lent);
            quiet.take_in(&resources(&["mine"]), 90_000);
            assert!(quiet.own.is_empty() && quiet.unclear.is_empty());
        }
    }

    #[test]
    fn what_another_lab_has_is_not_taken() {
        let mut space = Space {
            taken: resources(&["other"]).iter().map(name).collect(),
            seen: 1000,
            ..Space::default()
        };
        space.take_in(&resources(&["other", "one"]), 1010);
        assert_eq!((ids(&space.own), space.others.len()), (vec!["one"], 0));
        assert!(!space.keep(&("network".into(), "other".into())));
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
        space.seal(8000);
        space.take_in(&resources(&["before", "one", "mine"]), 9000);
        assert_eq!(ids(&space.own), ["one"]);
        space.open();
        assert_eq!(ids(&space.others), ["before", "mine"]);
        // It lost its power while it was open.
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
