//! The points to which a lab can go back.

use std::sync::Arc;
use std::thread;

use serde_json::{Value, json};

use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::exercise;
use crate::labs::Work;
use crate::labs::guest::{Guest, is_forgetful};
use crate::labs::lab::{self, Current, Lab, Point};
use crate::labs::provider::{Found, Kind, Power, Provider};
use crate::paths::{now, unique};

impl App {
    pub fn save_point(self: &Arc<Self>, id: &str, title: &str) -> Result<()> {
        let title = title.trim().to_string();
        if title.is_empty() || title.chars().count() > 80 {
            return Err(Error::new(Code::InvalidRequest, "title"));
        }
        self.refuse_exams(id)?;
        // There is no way to keep how an account is.
        if self.lab(id)?.cloud().is_some() {
            return Err(Error::new(Code::NotSupported, id));
        }
        self.operate_lab("point-add", id, move |app, lab, work| {
            app.refuse_halfway(lab, work)?;
            app.add_lab_point(lab, Some(title), work).map(drop)
        })
    }

    pub(in crate::labs) fn add_lab_point(
        &self,
        lab: &mut Lab,
        title: Option<String>,
        work: &Work,
    ) -> Result<String> {
        // What a learner has closed does not stop their exam.
        let tolerates = lab.exam.is_some() && lab.current.is_some();
        self.add_point(lab, title, tolerates, work)
    }

    /// `tolerates` lets a machine be in which nobody else can enter, and writes down which one it is.
    pub(in crate::labs) fn add_point(
        &self,
        lab: &mut Lab,
        title: Option<String>,
        tolerates: bool,
        work: &Work,
    ) -> Result<String> {
        self.add_point_of(lab, &[], title, tolerates, work)
    }

    /// A point that only has some machines, by their names. The others do not go back to it.
    pub(in crate::labs) fn add_point_of(
        &self,
        lab: &mut Lab,
        only: &[String],
        title: Option<String>,
        tolerates: bool,
        work: &Work,
    ) -> Result<String> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        let mut on = self.machines_on(lab)?;
        on.retain(|machine| only.is_empty() || only.contains(&machine.name));
        // What a device has can only be asked to it, so it cannot be off.
        let has_forgetful = lab
            .machines
            .iter()
            .any(|one| is_forgetful(provider, lab, one));
        let was_off = has_forgetful && on.len() < lab.machines.len();
        if was_off {
            self.turn_on(lab, work)?;
            on = self.machines_on(lab)?;
        }
        work.stage("point");
        if lab.exam.is_some() {
            self.hold_access(lab, &on)?;
        }
        let mut locked = Vec::new();
        for machine in &on {
            // One that does not answer can also be saved as it is.
            match Guest::new(provider, lab, machine, &folder).sync() {
                Err(error) if error.code == Code::Locked => {
                    work.log(&error.to_string());
                    locked.push(machine.id.clone());
                }
                Err(error) if is_forgetful(provider, lab, machine) => return Err(error),
                Err(error) => work.log(&error.to_string()),
                Ok(()) => {}
            }
        }
        if !locked.is_empty() && !tolerates {
            let machines = json!({ "machines": locked });
            return Err(Error::new(Code::Locked, locked.join(", ")).with(machines));
        }
        let id = unique();
        // In an exam it is in its attempt, which does not go back.
        let given = match lab.current.as_ref().filter(|_| lab.exam.is_none()) {
            Some(current) => exercise::answers(&self.store, &current.attempt)?,
            None => Value::Null,
        };
        lab.points.push(Point {
            id: id.clone(),
            title,
            pending: true,
            created: now(),
            done: lab.done.clone(),
            current: lab.current.clone(),
            given,
            locked,
            machines: only.to_vec(),
        });
        lab.save(&self.paths)?;
        let has_stopped = self.stop_nested(lab)?;
        // The point is also worth it with all the memory that they have.
        let tight = self.tighten(lab).unwrap_or_default();
        let added = provider.add_point(&lab.names_of(only), &id);
        if !was_off && let Err(error) = self.loosen(lab, &tight) {
            work.log(&error.to_string());
        }
        let is_back = match has_stopped {
            true => self.turn_on(lab, work),
            false => Ok(()),
        };
        if let Err(error) = added {
            self.tidy_points(lab)?;
            return Err(error);
        }
        if was_off {
            self.save_machines(lab)?;
        }
        if !provider.keeps_clock() {
            for machine in &on {
                // It could have been frozen for a while.
                let _ = Guest::new(provider, lab, machine, &folder).set_clock();
            }
        }
        if let Some(point) = lab.points.last_mut() {
            point.pending = false;
        }
        lab.save(&self.paths)?;
        is_back.map(|()| id)
    }

    /// The point to which an exercise goes back.
    pub(super) fn add_exercise_point(&self, lab: &mut Lab, work: &Work) -> Result<String> {
        match &lab.ground {
            Some(ground) => Ok(ground.clone()),
            None => self.add_lab_point(lab, None, work),
        }
    }

    pub fn restore_point(self: &Arc<Self>, id: &str, point: &str) -> Result<()> {
        self.refuse_exams(id)?;
        let point = point.to_string();
        self.operate_lab("point-restore", id, move |app, lab, work| {
            work.stage("restore");
            app.go_back(lab, &point)?;
            app.tidy_points(lab)?;
            app.turn_on_anyway(lab, work)
        })
    }

    pub fn remove_point(self: &Arc<Self>, id: &str, point: &str) -> Result<()> {
        self.refuse_exams(id)?;
        let point = point.to_string();
        self.operate_lab("point-remove", id, move |app, lab, _| {
            // Without title, it stays only if something else needs it.
            for known in &mut lab.points {
                if known.id == point {
                    known.title = None;
                }
            }
            app.tidy_points(lab)
        })
    }

    /// Leaves the machines as they were in a point, and what the record says of them.
    pub(in crate::labs) fn go_back(&self, lab: &mut Lab, id: &str) -> Result<()> {
        let point = lab.points.iter().find(|point| point.id == id).cloned();
        let point = point.ok_or_else(|| Error::new(Code::NotFound, id))?;
        // The next operation ends what stops halfway, and this has not begun yet.
        self.provider_of(lab)?
            .check_point(&lab.names_of(&point.machines), id)?;
        lab.unsettled = Some(point.id);
        lab.returning = true;
        lab.save(&self.paths)?;
        let names = lab.names_of(&point.machines);
        self.provider_of(lab)?.restore_point(&names, id)?;
        self.empty_space(lab)?;
        lab.done = point.done;
        let left = std::mem::replace(&mut lab.current, point.current);
        if lab.cloud().is_some() {
            // Nothing is left in the account of what was already done.
            lab.done.clear();
            lab.current = None;
            lab.bare = true;
        }
        if lab.exam.is_none() {
            self.change_attempt(lab, left, &point.given)?;
        }
        lab.unsettled = None;
        lab.returning = false;
        lab.save(&self.paths)
    }

    /// Leaves the attempt that was open, and goes on with that of the exercise to which a lab has gone back.
    fn change_attempt(&self, lab: &mut Lab, left: Option<Current>, given: &Value) -> Result<()> {
        let current = lab.current.clone();
        if let Some(left) = left
            && current.as_ref().map(|current| &current.attempt) != Some(&left.attempt)
        {
            exercise::leave(&self.store, &left.attempt)?;
        }
        if let Some(current) = current
            && !lab.done.contains(&current.exercise)
        {
            // It could have ended since then. It continues in another one.
            let attempt = exercise::go_on(&self.store, lab, &current, given)?;
            lab.current = Some(Current { attempt, ..current });
        }
        Ok(())
    }

    /// Ends what stopped halfway: going back, or making a point.
    pub(in crate::labs) fn settle_lab(&self, lab: &mut Lab) -> Result<()> {
        if lab.points.iter().any(|point| point.pending) {
            self.tidy_points(lab)?;
        }
        match lab.unsettled.clone() {
            Some(point) => self.go_back(lab, &point),
            None => Ok(()),
        }
    }

    /// The same, once the learner can have entered since it stopped. What there is now is kept in a point
    /// without a name, because going back may have ended by itself and the learner have worked after that.
    pub(in crate::labs) fn settle_kept(&self, lab: &mut Lab, work: &Work) -> Result<()> {
        let is_kept = lab.returning
            && lab.unsettled.is_some()
            // In an exam nobody enters until it has ended going back.
            && lab.exam.is_none()
            && lab.cloud().is_none();
        if is_kept && self.is_used(lab)? {
            self.tidy_points(lab)?;
            self.add_lab_point(lab, Some(String::new()), work)?;
        }
        if lab.unsettled.is_some() {
            work.stage("restore");
        }
        self.settle_lab(lab)
    }

    /// Whether there can be something of the learner in a lab that was going back. While a machine is
    /// missing it had not ended, so what the others have is what was being left.
    fn is_used(&self, lab: &Lab) -> Result<bool> {
        let found = self.found(lab)?;
        let is_there = |name: &&str| found.iter().any(|found| found.name == **name);
        let is_used = |found: &Found| matches!(found.power, Power::On | Power::Saved);
        Ok(lab.names().iter().all(is_there) && found.iter().any(is_used))
    }

    /// Before what only makes sense with what the learner has just done. If the lab had to go back first,
    /// that is no longer in its machines, so the learner has to know it.
    pub(super) fn refuse_halfway(&self, lab: &mut Lab, work: &Work) -> Result<()> {
        let was_halfway = lab.unsettled.is_some();
        self.settle_kept(lab, work)?;
        match was_halfway {
            true => Err(Error::new(Code::WentBack, &lab.id)),
            false => Ok(()),
        }
    }

    /// Ends going back in the labs in which the application was killed meanwhile, before the learner goes
    /// on with them. Those of an exam have their own way.
    pub fn finish_labs(self: &Arc<Self>) -> Result<()> {
        let is_on = |found: &Found| matches!(found.power, Power::On | Power::Moving);
        for lab in lab::all(&self.paths)? {
            if !lab.complete || lab.unsettled.is_none() || lab.exam.is_some() {
                continue;
            }
            // What cannot be done now stays with the lab, and is done before the next operation.
            let _ = self.operate_lab("point-restore", &lab.id, move |app, lab, work| {
                let was_on = app.found(lab)?.iter().any(is_on);
                let is_rented = app.provider_of(lab)?.is_rented();
                app.settle_kept(lab, work)?;
                // What stopped was going to end with them on, and going back can leave them frozen. One
                // that is rented is off, and only the learner decides when it costs.
                match was_on || !is_rented {
                    true => app.turn_on_anyway(lab, work),
                    false => Ok(()),
                }
            });
        }
        // Another computer can take a while to say how its machines are.
        let app = self.clone();
        thread::spawn(move || app.wake_labs());
        Ok(())
    }

    /// Turns on the labs with a machine that was frozen for an operation when the application was killed.
    /// Nobody else would, because it is neither on nor off.
    fn wake_labs(self: &Arc<Self>) {
        for lab in lab::all(&self.paths).unwrap_or_default() {
            let is_other = !lab.complete || lab.unsettled.is_some() || lab.exam.is_some();
            if is_other || !self.is_frozen(&lab) {
                continue;
            }
            let _ = self.operate_lab("lab-start", &lab.id, |app, lab, work| {
                // It could have been changing because of the learner.
                match app.is_frozen(lab) {
                    true => app.turn_on(lab, work),
                    false => Ok(()),
                }
            });
        }
    }

    pub(in crate::labs) fn is_frozen(&self, lab: &Lab) -> bool {
        // The others are never frozen: they are starting or stopping.
        let can_be = |one: &dyn Provider| one.keeps_memory() || one.kind() == Kind::Container;
        let found = self.found(lab).unwrap_or_default();
        self.provider_of(lab).is_ok_and(can_be)
            && found.iter().any(|found| found.power == Power::Moving)
    }

    /// Whether something of a lab is off or saved. Only the learner turns on what costs money.
    pub(in crate::labs) fn is_stopped(&self, lab: &Lab) -> bool {
        let is_rented = self
            .provider_of(lab)
            .is_ok_and(|provider| provider.is_rented());
        let is_still = |found: &Found| matches!(found.power, Power::Off | Power::Saved);
        let found = self.found(lab).unwrap_or_default();
        !is_rented
            && lab.systems().any(|machine| {
                let mut found = found.iter();
                found.any(|found| found.name == machine.name && is_still(found))
            })
    }

    pub(in crate::labs) fn tidy_points(&self, lab: &mut Lab) -> Result<()> {
        let mut tidy = lab.clone();
        for point in tidy.drop_points() {
            for machine in &lab.machines {
                self.provider_of(lab)?.remove_point(&machine.name, &point)?;
            }
        }
        *lab = tidy;
        lab.save(&self.paths)
    }
}
