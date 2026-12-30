//! What only the learner has and a lab needs, such as the key of a subscription. It is in the key store
//! of the system, and only the steps of the labs that ask for it receive it.

use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::Work;
use super::actions::lab_title;
use super::guest::{Guest, STEP_LIMIT};
use super::lab::{self, Lab};
use crate::app::App;
use crate::connections::Connections;
use crate::error::{Code, Error, Result};
use crate::library;
use crate::paths::unique;
use crate::system::keys::Secret;

/// Of each value, in bytes. The store of Windows does not admit much more.
const LENGTH_LIMIT: usize = 1024;
/// Time that a machine has to answer before it is deleted. The learner can have broken it.
const ANSWER_LIMIT: Duration = Duration::from_secs(120);
/// Time that all that is done before deleting a lab can take. Nobody can cancel it.
const RELEASE_LIMIT: Duration = Duration::from_secs(600);

/// A value for the steps of a lab.
pub struct Given {
    pub id: String,
    pub value: Secret,
}

fn start_of(certification: &str) -> String {
    format!("data/{certification}/")
}

fn name(certification: &str, id: &str) -> String {
    start_of(certification) + id
}

/// Says in a certification what the learner has already given.
pub fn mark(connections: &Connections, certification: &str, resolved: &mut Value) {
    let data = resolved["certification"]["learner-data"].as_array_mut();
    for datum in data.into_iter().flatten() {
        let id = datum["id"].as_str().unwrap_or_default();
        let is_given = connections.settings(&name(certification, id)).is_some();
        datum["given"] = json!(is_given);
    }
}

/// Changes each time that the learner gives something that a lab asks for, and says nothing of it.
pub fn turns(connections: &Connections, certification: &str, lab: &Value) -> String {
    let settings =
        strings(&lab["learner-data"]).map(|id| connections.settings(&name(certification, id)));
    json!(settings.collect::<Vec<_>>()).to_string()
}

/// What a lab asks for, as the certification declares it.
pub fn asked<'a>(resolved: &'a Value, lab: &'a Value) -> impl Iterator<Item = &'a Value> {
    let data = list(&resolved["certification"]["learner-data"]).iter();
    data.filter(|datum| strings(&lab["learner-data"]).any(|id| datum["id"] == id))
}

impl App {
    /// What the installed certifications ask for.
    pub fn learner_data(&self, language: &str) -> Result<Value> {
        let mut views = Vec::new();
        for record in library::records(&self.store)? {
            let content = match record.in_library {
                true => self.content(&record.key, language).ok(),
                false => None,
            };
            // One that cannot be read already says so in the library.
            let Some(content) = content else {
                continue;
            };
            let about = &content.resolved["certification"];
            for datum in list(&about["learner-data"]) {
                let instructions = datum["instructions"].as_str().unwrap_or_default();
                views.push(json!({
                    "certification": record.key,
                    "language": content.language,
                    "certification-title": about["title"],
                    "id": datum["id"],
                    "title": datum["title"],
                    "instructions": markdown::render(instructions, &record.key),
                    "url": datum["url"],
                    "secret": datum["secret"],
                    "given": datum["given"],
                }));
            }
        }
        Ok(json!(views))
    }

    pub fn give_data(&self, key: &str, id: &str, value: &str) -> Result<()> {
        let content = self.declared_content(key, "en")?;
        let data = list(&content.resolved["certification"]["learner-data"]);
        let datum = data.iter().find(|datum| datum["id"] == id);
        let datum = datum.ok_or_else(|| Error::new(Code::NotFound, id))?;
        let value = value.trim();
        let pattern = datum["pattern"].as_str().unwrap_or("(?s).*");
        // One that admits comments can end with one, and would take the end with it.
        let pattern = Regex::new(&format!("^(?:{pattern})$"))
            .or_else(|_| Regex::new(&format!("^(?:{pattern}\n)$")));
        let pattern = pattern.map_err(|error| Error::new(Code::InvalidCertification, error))?;
        let is_right = !value.is_empty()
            && value.len() <= LENGTH_LIMIT
            && !value.contains('\0')
            && pattern.is_match(value);
        if !is_right {
            // What was written is not repeated.
            return Err(Error::new(Code::InvalidData, id));
        }
        let settings = json!({ "turn": unique() });
        self.connections
            .save(&name(key, id), settings, &Secret::new(value))?;
        self.remove_kept_with(key, Some(id))?;
        self.events.changed("labs");
        Ok(())
    }

    /// The labs that exist can still need it.
    pub fn forget_data(&self, key: &str, id: &str) -> Result<()> {
        let labs = lab::every(&self.paths)?;
        let mut labs = labs.iter().filter(|lab| lab.certification == key);
        if labs.any(|lab| {
            list(&lab.content["learner-data"])
                .iter()
                .any(|datum| datum["id"] == id)
        }) {
            return Err(Error::new(Code::LabsExist, id));
        }
        self.remove_kept_with(key, Some(id))?;
        self.connections.remove(&name(key, id))?;
        self.events.changed("labs");
        Ok(())
    }

    /// With a certification, what it asked for goes away.
    pub(crate) fn forget_all_data(&self, key: &str) -> Result<()> {
        self.remove_kept_with(key, None)?;
        let names = self.connections.names()?.into_iter();
        for name in names.filter(|name| name.starts_with(&start_of(key))) {
            self.connections.remove(&name)?;
        }
        Ok(())
    }

    /// What the learner has given to a lab. From here on, the record of the operation does not show it.
    pub(super) fn given(&self, lab: &Lab, work: &Work) -> Result<Vec<Given>> {
        let mut given = Vec::new();
        for datum in list(&lab.content["learner-data"]) {
            let id = datum["id"].as_str().unwrap_or_default().to_string();
            let missing = |error: Error| match error.code {
                Code::NoKey => Error::new(Code::NoData, &datum["title"]),
                _ => error,
            };
            let value = self.connections.key(&name(&lab.certification, &id));
            let value = value.map_err(missing)?;
            if datum["secret"] != false {
                work.task.hide(value.reveal());
            }
            given.push(Given { id, value });
        }
        Ok(given)
    }

    /// Runs what the certification asks for before deleting the machines, if they have been prepared. It
    /// is only tried once, and the lab is deleted in any case.
    pub(super) fn release(&self, lab: &Lab, work: &Work) {
        if lab.holds
            && let Err(error) = self.give_back(lab, work)
        {
            work.log(&error.to_string());
            let mut error = Error::new(Code::NotReleased, error);
            error.facts = json!({ "lab": lab.id, "title": lab_title(lab) });
            *work.unreleased.lock().unwrap() = Some(error);
        }
    }

    /// The internet that an exam took away comes back.
    fn give_back(&self, lab: &Lab, work: &Work) -> Result<()> {
        let mut lab = lab.clone();
        lab.holds = false;
        // Without room for it, it could only be tried once more.
        if let Err(error) = lab.save(&self.paths) {
            work.log(&error.to_string());
        }
        work.stage("release");
        // What a machine was doing when the learner cancelled it goes on in it, and gets in the way.
        let is_halfway = !lab.complete && work.check().is_err();
        let work = &work.undoing();
        let start = Instant::now();
        let left = || {
            let left = RELEASE_LIMIT.saturating_sub(start.elapsed());
            match left.as_secs() {
                0 => Err(Error::new(Code::NoAnswer, "release")),
                _ => Ok(left),
            }
        };
        if lab.offline {
            self.turn_off(&mut lab, work)?;
            lab.offline = false;
        }
        self.start_anyway(&lab, work)?;
        if is_halfway {
            self.restart_machines(&lab, work)?;
        }
        let provider = self.provider_of(&lab)?;
        let folder = lab.folder(&self.paths);
        let steps = &lab.content["lab"]["release"];
        for machine in &lab.machines {
            if list(steps).iter().any(|step| step["machine"] == machine.id) {
                let guest = Guest::new(provider, &lab, machine, &folder);
                guest.wait_for(work, None, ANSWER_LIMIT.min(left()?))?;
                if machine.internet.is_some() {
                    guest.wait_internet()?;
                }
            }
        }
        for step in list(steps) {
            let mut step = step.clone();
            let own = step["timeout-seconds"].as_u64().unwrap_or(STEP_LIMIT);
            step["timeout-seconds"] = json!(own.min(left()?.as_secs()));
            self.run_steps(&lab, &json!([step]), None, work)?;
        }
        Ok(())
    }
}
