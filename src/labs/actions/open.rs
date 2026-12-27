//! Opening an exercise: preparing its machines and what the learner uses to enter them.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::json;
use standard::certification::strings;

use crate::app::App;
use crate::engine::{order, procedure};
use crate::error::{Code, Error, Result};
use crate::labs::guest::Guest;
use crate::labs::lab::{self, Current, Lab, place};
use crate::labs::making::Groups;
use crate::labs::{Work, console, seed, support};
use crate::library::{Content, sorted};
use crate::{exam, exercise};

impl App {
    /// Prepares an exercise, with everything it needs before. `attempt` asks for the values of
    /// another attempt. An exam of the same certification has to end first. Without `accepts_cost`, what
    /// is paid is not made, and the problem that stays says what it would cost.
    pub fn open_exercise(
        self: &Arc<Self>,
        key: &str,
        id: &str,
        language: &str,
        attempt: Option<i64>,
        accepts_cost: bool,
    ) -> Result<()> {
        exam::refuse_open(&self.store, Some(key))?;
        let content = self.content(key, language)?;
        let scenario = content.resolved["exercises"][id]["scenario"].as_str();
        let scenario = scenario.map(str::to_string);
        let existing = lab::all(&self.paths)?
            .into_iter()
            .filter(|lab| lab.exam.is_none())
            .find(|lab| lab.certification == key && !lab.exercise(id).is_null());
        // The lab can be of a version in which the exercise was in another scenario.
        let scenario = existing.map(|lab| lab.scenario).or(scenario);
        let scenario = scenario.ok_or_else(|| Error::new(Code::NotFound, id))?;
        let values = match attempt {
            None => None,
            Some(attempt) => {
                let (exercise, version, values) = exercise::values(&self.store, attempt)?;
                if exercise != id || version != content.installed.current.version {
                    return Err(Error::new(Code::OtherVersion, version));
                }
                Some(serde_json::from_value::<Groups>(values)?)
            }
        };
        let title = &content.resolved["exercises"][id]["title"];
        let subject = title.as_str().unwrap_or(id).to_string();
        let (id, place) = (id.to_string(), place(key, &scenario));
        self.operate("exercise", place, subject, move |app, work| {
            let prepared =
                app.prepare_exercise(&content, &scenario, &id, values, accepts_cost, work);
            prepared.map_err(|mut error| {
                // To ask for the same once the learner accepts.
                if error.code == Code::CostNotAccepted {
                    error.facts["attempt"] = json!(attempt);
                }
                error
            })
        })
    }

    pub(in crate::labs) fn prepare_exercise(
        &self,
        content: &Content,
        scenario: &str,
        id: &str,
        values: Option<Groups>,
        accepts_cost: bool,
        work: &Work,
    ) -> Result<()> {
        let mut lab = self.lab_of(&content.key, scenario)?;
        let mut values = values;
        let mut accepts_cost = accepts_cost;
        let mut returned = None;
        if let Some(found) = &mut lab {
            let is_paid = self.is_paid(found);
            let same = values.as_ref().is_none_or(|values| *values == found.values);
            let mut is_current = true;
            if found.complete && same {
                self.wake_simulator(self.provider_of(found)?, work)?;
                if found.unsettled.is_some() {
                    work.stage("restore");
                }
                self.settle_lab(found)?;
                returned = self.leave_exercise(found, id, work)?;
                values = Some(found.values.clone());
                is_current = self.renew(found, content, accepts_cost)?;
            }
            let again =
                || order::plan(&found.content["exercises"], &found.done, id).map(|plan| plan.again);
            // Not all the environments can do the same exercises.
            let declared = &content.resolved["exercises"][id];
            let fits = support::problems_in(
                &content.resolved,
                declared,
                self.provider_of(found)?,
                &self.environments,
            );
            let fits = declared.is_null() || fits.is_empty();
            if !found.complete || !same || !is_current || !fits || again()? {
                if is_paid && !accepts_cost {
                    values = Some(self.accept_again(found, content, id, values)?);
                    accepts_cost = true;
                }
                match self.close_lab(found, work) {
                    Err(error) if error.code == Code::NotReleased => work.log(&error.to_string()),
                    result => result?,
                }
                lab = None;
                returned = None;
            }
        }
        let mut lab = match lab {
            Some(lab) => lab,
            None => self.create_lab(content, id, values, None, accepts_cost, work)?,
        };
        self.turn_on(&mut lab, work)?;
        let plan = order::plan(&lab.content["exercises"], &lab.done, id)?;
        if self.provider_of(&lab)?.has_few_points() {
            // The one of the exercise that has just ended leaves its place to the new ones.
            lab.current = None;
            lab.unsettled = returned.clone();
            self.tidy_points(&mut lab)?;
        }
        let safe = match returned {
            // Nothing has changed since then, so another one would be the same.
            Some(point) => point,
            None => self.add_exercise_point(&mut lab, work)?,
        };
        lab.unsettled = Some(safe.clone());
        lab.save(&self.paths)?;
        let prepared = self.apply(&mut lab, &plan.apply, id, safe.clone(), work);
        let start = match prepared {
            Ok(start) => start,
            Err(error) => {
                work.stage("restore");
                // What cannot go back now, goes back before the next operation.
                if let Err(left) = self.settle_lab(&mut lab) {
                    work.log(&left.to_string());
                }
                return Err(error);
            }
        };
        lab.current = Some(Current {
            exercise: id.to_string(),
            attempt: exercise::start(&self.store, &lab, id)?,
            start,
        });
        lab.unsettled = None;
        lab.save(&self.paths)?;
        if !lab.consoles().is_empty() {
            self.start_machines(&lab, work)?;
        }
        self.tidy_points(&mut lab)
    }

    /// Solves what the exercise needs and prepares it. Returns the point in which it starts.
    pub(super) fn apply(
        &self,
        lab: &mut Lab,
        before: &[String],
        id: &str,
        safe: String,
        work: &Work,
    ) -> Result<String> {
        work.stage("prepare");
        if lab.bare {
            self.prepare_ground(lab, work)?;
            lab.bare = false;
            lab.save(&self.paths)?;
        }
        for other in before {
            work.log(other);
            let exercise = lab.exercise(other).clone();
            for part in ["prepare", "solve"] {
                self.run_steps(lab, &exercise[part], Some(other), work)?;
            }
            lab.done.push(other.clone());
        }
        let start = match before {
            [] => safe,
            _ => {
                let is_only = self.provider_of(lab)?.has_few_points() && lab.ground.is_none();
                if is_only {
                    // What it needs is in place, so the one before that leaves its place to this one.
                    lab.unsettled = None;
                    self.tidy_points(lab)?;
                }
                let start = self.add_exercise_point(lab, work)?;
                if is_only {
                    lab.unsettled = Some(start.clone());
                    lab.save(&self.paths)?;
                }
                start
            }
        };
        work.stage("prepare");
        let steps = lab.exercise(id)["prepare"].clone();
        self.run_steps(lab, &steps, Some(id), work)?;
        self.record_procedure(lab, procedure::is_needed(lab.exercise(id)))?;
        let consoles = strings(&lab.exercise(id)["console"]).collect();
        self.leave_consoles(lab, &consoles, work)?;
        Ok(start)
    }

    /// Leaves some machines off and only with their console, as an exercise about their start needs.
    pub(in crate::labs) fn leave_consoles(
        &self,
        lab: &Lab,
        consoles: &BTreeSet<&str>,
        work: &Work,
    ) -> Result<()> {
        let folder = lab.folder(&self.paths);
        let provider = self.provider_of(lab)?;
        for machine in &lab.machines {
            if !consoles.contains(machine.id.as_str()) {
                continue;
            }
            work.log(&machine.name);
            let guest = Guest::new(provider, lab, machine, &folder);
            if seed::declared(lab, machine)["learner-access"] != false {
                guest.close_access()?;
            }
            // Its system could no longer stop well.
            guest.sync()?;
            provider.cut_power(&machine.name)?;
        }
        Ok(())
    }

    /// Lets the learner enter again in the machines of which they only had the console.
    pub(super) fn open_consoles(&self, lab: &Lab, consoles: &BTreeSet<String>) -> Result<()> {
        let folder = lab.folder(&self.paths);
        for machine in &lab.machines {
            let is_closed = seed::declared(lab, machine)["learner-access"] == false;
            if consoles.contains(&machine.id) && !is_closed {
                Guest::new(self.provider_of(lab)?, lab, machine, &folder).open_access()?;
            }
        }
        Ok(())
    }

    /// Keeps the learner out of the consoles until what it returns is dropped.
    pub(in crate::labs) fn hold_consoles(&self, lab: &Lab) -> Result<Vec<console::Held>> {
        let folder = lab.folder(&self.paths);
        let consoles = lab.consoles();
        let machines = lab.machines.iter();
        let machines = machines.filter(|machine| consoles.contains(&machine.id));
        machines
            .map(|machine| console::hold(&folder, &machine.name))
            .collect()
    }

    /// Takes back what is left of an exercise that was not finished, or of the same one. Returns the
    /// point to which it has gone back.
    pub(in crate::labs) fn leave_exercise(
        &self,
        lab: &mut Lab,
        next: &str,
        work: &Work,
    ) -> Result<Option<String>> {
        let Some(current) = lab.current.clone() else {
            return Ok(None);
        };
        let finished = lab.done.contains(&current.exercise);
        if !finished || current.exercise == next {
            exercise::leave(&self.store, current.attempt)?;
            work.stage("restore");
            self.go_back(lab, &current.start)?;
            return Ok(Some(current.start));
        }
        Ok(None)
    }
}

/// The exercise that goes after another one in its scenario, if the lab can go on with it.
pub(super) fn next_exercise<'a>(lab: &'a Lab, id: &str) -> Option<&'a str> {
    let all = sorted(&lab.content, "exercises", |_| true).into_iter();
    let mut after = all
        .map(|(id, _)| id)
        .skip_while(|other| *other != id)
        .skip(1);
    after.find(|other| {
        let plan = order::plan(&lab.content["exercises"], &lab.done, other);
        plan.is_ok_and(|plan| !plan.again)
    })
}
