//! Opening an exercise: preparing its machines and what the learner uses to enter them.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{Value, json};
use standard::certification::strings;

use crate::app::App;
use crate::engine::random::Random;
use crate::engine::{draw, order, procedure};
use crate::error::{Code, Error, Result};
use crate::labs::guest::Guest;
use crate::labs::lab::{self, Current, Lab, place};
use crate::labs::making::Groups;
use crate::labs::{Work, console, seed, support};
use crate::library::{Content, sorted};
use crate::paths::random_bytes;
use crate::{exam, exercise};

/// How an exercise is going to be opened.
#[derive(Default)]
pub(in crate::labs) struct Start {
    /// Those of another attempt.
    pub values: Option<Groups>,
    /// The practice of which it is part. Without it, the lab goes on with its own.
    pub drawn: Option<Vec<String>>,
    /// It asks for another lab, with other values, even if there is one that would be of use.
    pub is_new: bool,
    /// Without it, what is paid is not made, and the problem that stays says what it would cost.
    pub accepts_cost: bool,
}

impl App {
    /// Prepares an exercise, with everything it needs before. `attempt` asks for the values of
    /// another attempt, and for the same practice if it was part of one. An exam of the same certification
    /// has to end first.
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
        let mut start = Start {
            accepts_cost,
            ..Start::default()
        };
        if let Some(attempt) = attempt {
            let old = exercise::conditions(&self.store, attempt)?;
            let is_part = old.exercise == id || old.drawn.iter().any(|one| one == id);
            if !is_part || old.version != content.installed.current.version {
                return Err(Error::new(Code::OtherVersion, old.version));
            }
            start.values = Some(serde_json::from_value::<Groups>(old.values)?);
            start.drawn = Some(old.drawn);
        }
        // The practice that could not begin is asked for again.
        let problems = self.lab_problems.lock().unwrap();
        let facts = problems
            .get(&place(key, &scenario))
            .map(|problem| &problem["facts"]);
        if let Some(facts) = facts.filter(|facts| strings(&facts["drawn"]).any(|one| one == id)) {
            let drawn = strings(&facts["drawn"]).map(str::to_string);
            start.drawn = Some(drawn.collect());
            start.is_new = facts["new"] == true;
        }
        drop(problems);
        self.open_from(content, scenario, id, start, attempt)
    }

    /// Draws a practice of a scenario and prepares its first exercise, which is what it returns.
    pub fn open_practice(
        self: &Arc<Self>,
        key: &str,
        scenario: &str,
        language: &str,
    ) -> Result<String> {
        exam::refuse_open(&self.store, Some(key))?;
        let content = self.content(key, language)?;
        let resolved = &content.resolved;
        let draw = &resolved["scenarios"][scenario]["draw"];
        if !draw.is_object() {
            return Err(Error::new(Code::NotFound, scenario));
        }
        let own = sorted(resolved, "exercises", |one| one["scenario"] == scenario);
        let possible = own.iter().filter(|(_, exercise)| {
            support::problems(resolved, exercise, &self.environments).is_empty()
        });
        let possible: Vec<&str> = possible.map(|(id, _)| *id).collect();
        let last = match self.lab_of(key, scenario)? {
            Some(lab) if !lab.drawn.is_empty() => lab.drawn,
            _ => exercise::last_drawn(&self.store, key, scenario)?,
        };
        let drawn = draw::practice(
            &resolved["exercises"],
            &possible,
            draw,
            &exercise::times(&self.store, key)?,
            &last,
            &mut Random::new(i64::from_le_bytes(random_bytes())),
        );
        let drawn = drawn.filter(|drawn| !drawn.is_empty());
        let drawn = drawn.ok_or_else(|| Error::new(Code::NotSupported, scenario))?;
        let first = drawn[0].clone();
        let start = Start {
            drawn: Some(drawn),
            is_new: true,
            ..Start::default()
        };
        self.open_from(content, scenario.to_string(), &first, start, None)?;
        Ok(first)
    }

    fn open_from(
        self: &Arc<Self>,
        content: Content,
        scenario: String,
        id: &str,
        start: Start,
        attempt: Option<i64>,
    ) -> Result<()> {
        let title = &content.resolved["exercises"][id]["title"];
        let subject = title.as_str().unwrap_or(id).to_string();
        let (id, place) = (id.to_string(), place(&content.key, &scenario));
        let (drawn, is_new) = (start.drawn.clone(), start.is_new);
        self.operate("exercise", place, subject, move |app, work| {
            let prepared = app.prepare_exercise(&content, &scenario, &id, start, work);
            prepared.map_err(|mut error| {
                // To ask for the same again.
                if let Some(drawn) = drawn.filter(|drawn| !drawn.is_empty()) {
                    error.facts["drawn"] = json!(drawn);
                }
                if error.code == Code::CostNotAccepted {
                    error.facts["attempt"] = json!(attempt);
                    error.facts["new"] = json!(is_new);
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
        start: Start,
        work: &Work,
    ) -> Result<()> {
        let mut lab = self.lab_of(&content.key, scenario)?;
        let Start {
            mut values,
            drawn,
            is_new,
            mut accepts_cost,
        } = start;
        if let Some(lab) = &lab {
            // Before anything of it is deleted to make it again.
            self.check_budget(lab)?;
        }
        let own = lab.as_ref().map(|lab| &lab.drawn);
        let is_other = is_new || drawn.as_ref().is_some_and(|drawn| Some(drawn) != own);
        // Any other exercise ends the practice.
        let own = own.filter(|own| own.iter().any(|one| one == id)).cloned();
        let drawn = drawn.or(own).unwrap_or_default();
        let mut returned = None;
        if let Some(found) = &mut lab {
            let is_paid = self.is_paid(found);
            let same = !is_other && values.as_ref().is_none_or(|values| *values == found.values);
            // Not all the environments can do the same exercises.
            let declared = &content.resolved["exercises"][id];
            let provider = self.provider_of(found)?;
            let fits = declared.is_null()
                || support::problems_in(&content.resolved, declared, provider, &self.environments)
                    .is_empty();
            if found.complete && same {
                values = Some(found.values.clone());
            }
            let mut goes_on = found.complete && same && fits;
            if goes_on {
                self.wake_simulator(provider, work)?;
                self.settle_kept(found, work)?;
                returned = self.leave_exercise(found, id, work)?;
                goes_on = self.renew(found, content, accepts_cost)?
                    && !order::plan(&found.content["exercises"], &found.done, &drawn, id)?.again;
            }
            if !goes_on {
                // Nothing of it is touched if there is nowhere to make the other one.
                let preferred = &self.settings()?["environment"];
                let next = self
                    .environments
                    .choose(&content.resolved, declared, preferred)?;
                if (is_paid || next.is_paid()) && !accepts_cost {
                    let before = is_paid.then(|| found.offer.clone().unwrap_or_default());
                    values = Some(self.accept_again(before, content, id, values, next)?);
                    accepts_cost = true;
                }
                self.close_lab(found, work)?;
                lab = None;
                returned = None;
            }
        }
        let mut lab = match lab {
            Some(lab) => lab,
            None => self.create_lab(content, id, values, None, accepts_cost, work)?,
        };
        match returned {
            Some(_) => self.turn_on_anyway(&mut lab, work)?,
            None => self.turn_on(&mut lab, work)?,
        }
        self.wake_space(&lab, work)?;
        let plan = order::plan(&lab.content["exercises"], &lab.done, &drawn, id)?;
        lab.drawn = drawn;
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
            attempt: exercise::start(&self.store, &lab, id, &Value::Null)?,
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
        self.record_procedure(lab, &procedure::programs(&lab.filled(id)))?;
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
            let can_enter = seed::declared(lab, machine)["learner-access"] != false;
            if can_enter && !guest.is_by_console() {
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
            work.stage("restore");
            self.go_back(lab, &current.start)?;
            return Ok(Some(current.start));
        }
        Ok(None)
    }
}

/// The exercise that goes after another one in its practice, or in its scenario, if the lab can go on with
/// it.
pub(super) fn next_exercise<'a>(
    lab: &'a Lab,
    id: &str,
    fits: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    let all: Vec<&str> = match lab.content["scenario"]["draw"].is_object() {
        true => lab.drawn.iter().map(String::as_str).collect(),
        false => {
            let all = sorted(&lab.content, "exercises", |_| true).into_iter();
            all.map(|(id, _)| id).collect()
        }
    };
    let mut after = all.into_iter().skip_while(|other| *other != id).skip(1);
    after.find(|other| {
        let plan = order::plan(&lab.content["exercises"], &lab.done, &lab.drawn, other);
        plan.is_ok_and(|plan| !plan.again) && fits(other)
    })
}
