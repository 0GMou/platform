//! What is asked of the cloud: finding something by its name, making it, waiting for it and deleting it.

use std::time::Duration;

use serde_json::{Value, json};
use standard::certification::list;

use super::{
    CARD_LINK, COUNT_LIMIT, Cloud, DISK, ENDED, ENDING, FIRST_DISK, Kind, MACHINE, SHAPE, SYSTEMS,
    id, name_of, state, text, with,
};
use crate::error::{Code, Error, Result};
use crate::labs::cloud::{insist, insist_for, until};
use crate::oci::{CORE, IDENTITIES, is_missing, is_occupied, nothing};

impl Cloud {
    /// Everything of a kind whose name begins like this, except what does not exist anymore.
    pub(super) fn all(&self, kind: Kind, prefix: &str) -> Result<Vec<Value>> {
        let place = [("compartmentId", self.place.as_str())];
        let mut found = self.oci.all(CORE, kind, &place)?;
        found.retain(|one| !ENDED.contains(&state(one)) && name_of(one).starts_with(prefix));
        Ok(found)
    }

    /// The only one of a kind that has a name.
    pub(super) fn known(&self, kind: Kind, name: &str) -> Result<Option<Value>> {
        let mut found = self.all(kind, name)?.into_iter();
        Ok(found.find(|one| name_of(one) == name && !ENDING.contains(&state(one))))
    }

    pub(super) fn find(&self, name: &str) -> Result<Value> {
        let found = self.known(MACHINE, name)?;
        found.ok_or_else(|| Error::new(Code::MissingMachine, name))
    }

    /// How something is now, or nothing if it does not exist anymore.
    pub(super) fn look(&self, kind: Kind, id: &str) -> Result<Option<Value>> {
        match self.oci.get(CORE, &format!("{kind}/{id}"), &[]) {
            Err(error) if is_missing(&error) => Ok(None),
            Ok(found) if ENDED.contains(&state(&found)) => Ok(None),
            found => found.map(Some),
        }
    }

    /// Waits until something is in one of these states. It takes a while to know what it has just made.
    pub(super) fn wait(&self, kind: Kind, id: &str, wanted: &[&str]) -> Result<()> {
        until(|| {
            Ok(match self.look(kind, id)? {
                Some(found) if wanted.contains(&state(&found)) => Ok(()),
                Some(found) if state(&found) == "FAULTY" => {
                    return Err(Error::new(Code::Cloud, format!("{id}: FAULTY")));
                }
                Some(found) => Err(format!("{id}: {}", state(&found))),
                None => Err(format!("{id}: not found")),
            })
        })
    }

    pub(super) fn wait_gone(&self, kind: Kind, id: &str) -> Result<()> {
        until(|| {
            Ok(match self.look(kind, id)? {
                Some(found) => Err(format!("{id}: {}", state(&found))),
                None => Ok(()),
            })
        })
    }

    pub(super) fn post(&self, path: &str, body: &Value) -> Result<Value> {
        insist(|| self.oci.post(path, &[], body), is_occupied)
    }

    /// How long it is given to stop counting what has been deleted.
    pub(super) fn patience(&self) -> Duration {
        match self.oci.is_simulated() {
            true => Duration::from_secs(10),
            false => COUNT_LIMIT,
        }
    }

    /// Asks for a disk or a copy that is known to fit. Its quotas can still count what has been deleted.
    pub(super) fn post_counted(&self, kind: Kind, body: &Value) -> Result<Value> {
        let is_late = |error: &Error| error.code == Code::CloudLimit;
        insist_for(self.patience(), || self.post(kind, body), is_late)
    }

    /// Makes something and waits until it can be used.
    pub(super) fn make(&self, kind: Kind, body: &Value) -> Result<Value> {
        let made = match kind {
            FIRST_DISK | DISK => self.post_counted(kind, body)?,
            _ => self.post(kind, body)?,
        };
        self.wait(kind, &id(&made)?, &["AVAILABLE", "ATTACHED"])?;
        Ok(made)
    }

    pub(super) fn order(&self, machine: &str, action: &str) -> Result<()> {
        let path = format!("{MACHINE}/{machine}");
        let order = || self.oci.post(&path, &[("action", action)], &nothing());
        insist(order, is_occupied).map(drop)
    }

    /// The parts of the region: the places with their own computers.
    pub(super) fn domains(&self) -> Result<&[String]> {
        if let Some(known) = self.domains.get() {
            return Ok(known);
        }
        let account = [("compartmentId", self.account.as_str())];
        let found = self.oci.get(IDENTITIES, "/availabilityDomains", &account)?;
        let names: Vec<_> = list(&found)
            .iter()
            .map(|one| text(one, "name").to_string())
            .collect();
        match names.is_empty() {
            true => Err(Error::new(Code::Cloud, "availabilityDomains")),
            false => Ok(self.domains.get_or_init(|| names)),
        }
    }

    /// Those of a machine, of a kind of link: a card, its first disk or another disk.
    pub(super) fn links(&self, kind: Kind, machine: &Value) -> Result<Vec<Value>> {
        let fields = [
            ("compartmentId", self.place.as_str()),
            ("instanceId", text(machine, "id")),
            ("availabilityDomain", text(machine, "availabilityDomain")),
        ];
        let mut found = self.oci.all(CORE, kind, &fields)?;
        found.retain(|link| !ENDED.contains(&state(link)));
        Ok(found)
    }

    /// An image by its name without its date: the last one that this kind of machine can use.
    pub(super) fn image(&self, reference: &str) -> Result<Value> {
        let fields = [("compartmentId", self.place.as_str()), ("shape", SHAPE)];
        let found = self.oci.all(CORE, "/images", &fields)?.into_iter();
        let is_wanted = |image: &Value| {
            let rest = text(image, "displayName").strip_prefix(reference);
            let is_date = |rest: &str| rest.chars().all(|c| c.is_ascii_digit() || ".-".contains(c));
            // Those that someone has made can cost money, and these belong to nobody.
            image["compartmentId"].is_null()
                && SYSTEMS.contains(&text(image, "operatingSystem"))
                && state(image) == "AVAILABLE"
                && rest.is_some_and(is_date)
        };
        let last = found
            .filter(is_wanted)
            .max_by(|one, other| text(one, "timeCreated").cmp(text(other, "timeCreated")));
        last.ok_or_else(|| Error::new(Code::InvalidImage, reference))
    }

    /// Asks for a machine in each part of the region until one has room for it, and waits for it to be
    /// on.
    pub(super) fn launch(&self, body: &Value) -> Result<Value> {
        let mut busy = Error::new(Code::CloudBusy, SHAPE);
        for domain in self.domains()? {
            let body = with(body.clone(), json!({ "availabilityDomain": domain }));
            let made = match self.post(MACHINE, &body) {
                Err(error) if error.code == Code::CloudBusy => {
                    busy = error;
                    continue;
                }
                made => made?,
            };
            let own = id(&made)?;
            let is_on = until(|| {
                Ok(match self.look(MACHINE, &own)? {
                    Some(found) if state(&found) == "RUNNING" => Ok(()),
                    // It was admitted, and then there was no room.
                    None => return Err(Error::new(Code::CloudBusy, &own)),
                    Some(found) => Err(format!("{own}: {}", state(&found))),
                })
            });
            match is_on {
                Err(error) if error.code == Code::CloudBusy => busy = error,
                result => return result.map(|()| made),
            }
        }
        Err(busy)
    }

    pub(super) fn cards(&self, machine: &Value) -> Result<Vec<Value>> {
        let links = self.links(CARD_LINK, machine)?;
        let cards = links.iter().map(|link| {
            let path = format!("/vnics/{}", text(link, "vnicId"));
            self.oci.get(CORE, &path, &[])
        });
        cards.collect()
    }

    /// The address by which the learner reaches a machine.
    pub(super) fn address(&self, machine: &Value) -> Result<String> {
        let cards = self.cards(machine)?;
        let entrance = cards.iter().find(|card| card["isPrimary"] == true);
        let address = entrance.and_then(|card| card["publicIp"].as_str());
        let address = address.ok_or_else(|| Error::new(Code::NoAnswer, name_of(machine)))?;
        Ok(address.to_string())
    }

    /// Waits until some machines are in one of these states.
    pub(super) fn wait_all(&self, names: &[&str], wanted: &[&str]) -> Result<()> {
        for name in names {
            self.wait(MACHINE, &id(&self.find(name)?)?, wanted)?;
        }
        Ok(())
    }

    /// Deletes something and waits until it is gone.
    pub(super) fn remove(&self, kind: Kind, id: &str) -> Result<()> {
        let path = format!("{kind}/{id}");
        match insist(|| self.oci.delete(&path, &[]), is_occupied) {
            Err(error) if !is_missing(&error) => Err(error),
            _ => self.wait_gone(kind, id),
        }
    }
}
