//! What the learner can do with the labs. Everything long happens in the background, one thing at a
//! time in each lab.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use standard::certification::list;

use super::guest::Guest;
use super::lab::{self, Current, Lab, Point, mark, place};
use super::making::{Groups, check_room};
use super::provider::{Found, Inventory, Power};
use super::{Work, images, support};
use crate::app::App;
use crate::engine::{checks, order};
use crate::error::{Code, Error, Result};
use crate::exercise;
use crate::library::Content;
use crate::paths::{now, unique};

const STOP_LIMIT: Duration = Duration::from_secs(90);
const PAUSE: Duration = Duration::from_millis(500);

impl App {
    // Operations.

    /// Runs something with the lab of a scenario in the background. What fails stays in the record
    /// and with the lab, until the next operation.
    fn operate(
        self: &Arc<Self>,
        kind: &'static str,
        place: String,
        subject: String,
        work: impl FnOnce(&App, &Work) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let reservation = self.reserve(&place)?;
        self.lab_problems.lock().unwrap().remove(&place);
        let app = self.clone();
        self.events.changed("labs");
        thread::spawn(move || {
            let result = app.record(kind, &subject, |task| {
                work(
                    &app,
                    &Work {
                        app: &app,
                        task,
                        place: &place,
                    },
                )
            });
            if let Err(error) = result
                && error.code != Code::Cancelled
            {
                let problem = json!({ "error": error.code.name(), "detail": error.detail });
                app.lab_problems.lock().unwrap().insert(place, problem);
            }
            drop(reservation);
            app.events.changed("labs");
        });
        Ok(())
    }

    /// The same with a lab that already exists.
    fn operate_lab(
        self: &Arc<Self>,
        kind: &'static str,
        id: &str,
        work: impl FnOnce(&App, &mut Lab, &Work) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let lab = self.lab(id)?;
        let id = id.to_string();
        self.operate(kind, lab.place(), lab_title(&lab), move |app, tools| {
            // It could have changed while waiting.
            work(app, &mut app.lab(&id)?, tools)
        })
    }

    pub fn lab(&self, id: &str) -> Result<Lab> {
        let labs = lab::all(&self.paths)?;
        let found = labs.into_iter().find(|lab| lab.id == id);
        found.ok_or_else(|| Error::new(Code::NotFound, id))
    }

    fn lab_of(&self, certification: &str, scenario: &str) -> Result<Option<Lab>> {
        let labs = lab::all(&self.paths)?;
        let place = place(certification, scenario);
        Ok(labs.into_iter().find(|lab| lab.place() == place))
    }

    pub fn has_labs(&self) -> bool {
        std::fs::read_dir(&self.paths.labs).is_ok_and(|mut labs| labs.next().is_some())
    }

    // Exercises.

    /// Prepares an exercise, with everything it needs before. `attempt` asks for the values of
    /// another attempt.
    pub fn open_exercise(
        self: &Arc<Self>,
        key: &str,
        id: &str,
        language: &str,
        attempt: Option<i64>,
    ) -> Result<()> {
        let content = self.content(key, language)?;
        let scenario = content.resolved["exercises"][id]["scenario"].as_str();
        let scenario = scenario.map(str::to_string);
        let existing = lab::all(&self.paths)?
            .into_iter()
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
            app.prepare_exercise(&content, &scenario, &id, values, work)
        })
    }

    fn prepare_exercise(
        &self,
        content: &Content,
        scenario: &str,
        id: &str,
        values: Option<Groups>,
        work: &Work,
    ) -> Result<()> {
        let mut lab = self.lab_of(&content.key, scenario)?;
        let mut values = values;
        if let Some(found) = &mut lab {
            let same = values.as_ref().is_none_or(|values| *values == found.values);
            if found.complete && same {
                self.settle_lab(found)?;
                self.leave_exercise(found, id)?;
                values = Some(found.values.clone());
            }
            let again =
                || order::plan(&found.content["exercises"], &found.done, id).map(|plan| plan.again);
            if !found.complete || !same || again()? {
                work.stage("delete");
                self.close_lab(found)?;
                lab = None;
            }
        }
        let mut lab = match lab {
            Some(lab) => lab,
            None => self.create_lab(content, id, values, work)?,
        };
        self.turn_on(&lab, work)?;
        let plan = order::plan(&lab.content["exercises"], &lab.done, id)?;
        let safe = self.add_lab_point(&mut lab, None, work)?;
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
        self.tidy_points(&mut lab)
    }

    /// Solves what the exercise needs and prepares it. Returns the point in which it starts.
    fn apply(
        &self,
        lab: &mut Lab,
        before: &[String],
        id: &str,
        safe: String,
        work: &Work,
    ) -> Result<String> {
        work.stage("prepare");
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
            _ => self.add_lab_point(lab, None, work)?,
        };
        work.stage("prepare");
        let steps = lab.exercise(id)["prepare"].clone();
        self.run_steps(lab, &steps, Some(id), work)?;
        Ok(start)
    }

    /// Takes back what is left of an exercise that was not finished, or of the same one.
    fn leave_exercise(&self, lab: &mut Lab, next: &str) -> Result<()> {
        let Some(current) = lab.current.clone() else {
            return Ok(());
        };
        let finished = lab.done.contains(&current.exercise);
        if !finished || current.exercise == next {
            exercise::leave(&self.store, current.attempt)?;
            self.go_back(lab, &current.start)?;
        }
        Ok(())
    }

    /// Grades the current exercise by how the machines are now.
    pub fn grade(self: &Arc<Self>, id: &str) -> Result<()> {
        self.operate_lab("grade", id, |app, lab, work| {
            app.settle_lab(lab)?;
            let current = lab.current.clone().ok_or(Code::NotFound)?;
            app.turn_on(lab, work)?;
            let mut exercise = lab.exercise(&current.exercise).clone();
            let values = lab.values_for(Some(&current.exercise));
            checks::fill(&mut exercise, &lab.lookup(&values));
            let folder = lab.folder(&app.paths);
            let mut silent = None;
            if exercise["reboot"] == true {
                work.stage("restart");
                for machine in &lab.machines {
                    let guest = Guest::new(app.provider()?, lab, machine, &folder);
                    match guest.restart(work) {
                        // A machine that does not start again is a result, and not a failure.
                        Err(error) if error.code == Code::NoAnswer => silent = Some(error.detail),
                        result => result?,
                    }
                }
            }
            work.stage("check");
            let mut results = Vec::new();
            for objective in list(&exercise["objectives"]) {
                let result = match &silent {
                    _ if !checks::is_supported(objective) => None,
                    Some(detail) => Some(vec![reason("reboot", detail)]),
                    None => Some(app.check_objective(lab, objective, &folder, work)?),
                };
                results.push(result);
            }
            let achieved = |reasons: &Option<Vec<Value>>| reasons.as_ref().map(Vec::is_empty);
            let achieved: Vec<_> = results.iter().map(achieved).collect();
            let (points, maximum) = checks::score(&exercise, &achieved);
            let objectives = achieved.iter().zip(&results).map(|(achieved, reasons)| {
                achieved.map(|achieved| json!({ "achieved": achieved, "reasons": reasons }))
            });
            let result = json!({ "graded": now(), "objectives": objectives.collect::<Vec<_>>() });
            work.log(&format!("{points} / {maximum}"));

            let mut attempt = current.attempt;
            if !exercise::is_open(&app.store, attempt, lab) {
                attempt = exercise::start(&app.store, lab, &current.exercise)?;
            }
            exercise::save_result(&app.store, attempt, &result, points, maximum)?;
            if points >= maximum && !lab.done.contains(&current.exercise) {
                lab.done.push(current.exercise.clone());
            }
            lab.current = Some(Current { attempt, ..current });
            lab.save(&app.paths)
        })
    }

    /// What is wrong in an objective, with the checks that say it.
    fn check_objective(
        &self,
        lab: &Lab,
        objective: &Value,
        folder: &Path,
        work: &Work,
    ) -> Result<Vec<Value>> {
        let current = lab
            .current
            .as_ref()
            .map(|current| current.exercise.as_str());
        let values = lab.values_for(current);
        let mut wrong = Vec::new();
        for check in list(&objective["checks"]) {
            let machine = lab
                .machines
                .iter()
                .find(|machine| check["machine"] == machine.id);
            let machine = machine.ok_or(Code::InvalidCertification)?;
            let guest = Guest::new(self.provider()?, lab, machine, folder);
            let limit = Duration::from_secs(check["retry-seconds"].as_u64().unwrap_or(0));
            let start = Instant::now();
            let reasons = loop {
                work.check()?;
                let facts = match check["kind"].as_str() {
                    Some("command" | "script") => guest.run(check, &values),
                    _ => guest.ask(&checks::question(check).unwrap_or_default(), &[]),
                };
                let reasons = match facts {
                    Ok(facts) => checks::judge(check, &facts),
                    // The machine answers that it cannot, such as with a user that does not exist.
                    Err(error) if error.code == Code::StepFailed => vec![checks::Reason {
                        property: "answer".into(),
                        expected: String::new(),
                        found: error.detail,
                    }],
                    Err(error) => return Err(error),
                };
                if reasons.is_empty() || start.elapsed() >= limit {
                    break reasons;
                }
                thread::sleep(PAUSE);
            };
            let subject = ["path", "name", "port", "run", "script"];
            let subject = subject
                .iter()
                .map(|name| &check[*name])
                .find(|value| !value.is_null());
            wrong.extend(reasons.into_iter().map(|reason| {
                let mut reason = json!(reason);
                reason["kind"] = check["kind"].clone();
                reason["subject"] = json!(subject);
                reason
            }));
        }
        Ok(wrong)
    }

    // The machines.

    pub fn change_power(self: &Arc<Self>, id: &str, wanted: &str) -> Result<()> {
        match wanted {
            "on" => self.operate_lab("lab-start", id, |app, lab, work| {
                app.settle_lab(lab)?;
                app.turn_on(lab, work)
            }),
            "saved" => self.operate_lab("lab-save", id, |app, lab, work| {
                work.stage("stop");
                app.save_machines(lab)
            }),
            "off" => self.operate_lab("lab-stop", id, |app, lab, work| {
                app.settle_lab(lab)?;
                app.turn_off(lab, work)
            }),
            "restart" => self.operate_lab("lab-restart", id, |app, lab, work| {
                app.settle_lab(lab)?;
                app.turn_on(lab, work)?;
                work.stage("restart");
                let folder = lab.folder(&app.paths);
                for machine in &lab.machines {
                    Guest::new(app.provider()?, lab, machine, &folder).restart(work)?;
                }
                Ok(())
            }),
            other => Err(Error::new(Code::InvalidRequest, other)),
        }
    }

    fn found(&self, lab: &Lab) -> Result<Vec<Found>> {
        let prefix = format!("{}{}-", mark(), lab.id);
        Ok(self.provider()?.list(&prefix)?.machines)
    }

    /// Turns on what is not, if the computer has room for it, and waits until it answers.
    fn turn_on(&self, lab: &Lab, work: &Work) -> Result<()> {
        let provider = self.provider()?;
        let found = self.found(lab)?;
        let is_on = |name: &str| {
            let found = found.iter().find(|machine| machine.name == name);
            found.is_some_and(|machine| machine.power == Power::On)
        };
        let off = lab.machines.iter().filter(|machine| !is_on(&machine.name));
        let off: Vec<_> = off.collect();
        if !off.is_empty() {
            work.stage("start");
            let memory = off.iter().map(|machine| machine.memory_mib).sum();
            check_room(&provider.capacity(&self.paths.labs)?, memory, 0, 0)?;
        }
        for machine in &off {
            if !found.iter().any(|found| found.name == machine.name) {
                return Err(Error::new(Code::MissingMachine, &machine.name));
            }
            provider.start(&machine.name)?;
        }
        let folder = lab.folder(&self.paths);
        for machine in &lab.machines {
            Guest::new(provider, lab, machine, &folder).wait(work, None)?;
        }
        Ok(())
    }

    /// Asks the system of each machine to stop, and cuts the power of the one that does not.
    fn turn_off(&self, lab: &Lab, work: &Work) -> Result<()> {
        let found = self.found(lab)?;
        // Without what is in its memory, a saved machine would lose what it had not written yet.
        if found.iter().any(|machine| machine.power == Power::Saved) {
            self.turn_on(lab, work)?;
        }
        work.stage("stop");
        let provider = self.provider()?;
        let folder = lab.folder(&self.paths);
        for machine in &lab.machines {
            let _ = Guest::new(provider, lab, machine, &folder).launch("systemctl poweroff");
        }
        let start = Instant::now();
        loop {
            let found = self.found(lab)?;
            let left: Vec<_> = found
                .iter()
                .filter(|machine| machine.power != Power::Off)
                .collect();
            if left.is_empty() {
                return Ok(());
            }
            for machine in left {
                if start.elapsed() > STOP_LIMIT {
                    provider.cut_power(&machine.name)?;
                }
            }
            thread::sleep(PAUSE);
        }
    }

    fn save_machines(&self, lab: &Lab) -> Result<()> {
        for machine in self.found(lab)? {
            if machine.power == Power::On {
                self.provider()?.save(&machine.name)?;
            }
        }
        Ok(())
    }

    // Points to go back to.

    pub fn save_point(self: &Arc<Self>, id: &str, title: &str) -> Result<()> {
        let title = title.trim().to_string();
        if title.is_empty() || title.chars().count() > 80 {
            return Err(Error::new(Code::InvalidRequest, "title"));
        }
        self.operate_lab("point-add", id, move |app, lab, work| {
            app.settle_lab(lab)?;
            app.add_lab_point(lab, Some(title), work).map(drop)
        })
    }

    fn add_lab_point(&self, lab: &mut Lab, title: Option<String>, work: &Work) -> Result<String> {
        work.stage("point");
        let folder = lab.folder(&self.paths);
        let found = self.found(lab)?;
        for machine in &lab.machines {
            let is_on = |found: &Found| found.name == machine.name && found.power == Power::On;
            if !found.iter().any(is_on) {
                continue;
            }
            // One that does not answer can also be saved as it is.
            if let Err(error) = Guest::new(self.provider()?, lab, machine, &folder).sync() {
                work.log(&error.to_string());
            }
        }
        let id = unique();
        lab.points.push(Point {
            id: id.clone(),
            title,
            created: now(),
            done: lab.done.clone(),
            current: lab.current.clone(),
        });
        lab.save(&self.paths)?;
        for machine in &lab.machines {
            let added = self.provider()?.add_point(&machine.name, &id);
            if let Err(error) = added {
                lab.points.pop();
                lab.save(&self.paths)?;
                return Err(error);
            }
        }
        Ok(id)
    }

    pub fn restore_point(self: &Arc<Self>, id: &str, point: &str) -> Result<()> {
        let point = point.to_string();
        self.operate_lab("point-restore", id, move |app, lab, work| {
            work.stage("restore");
            let left = lab.current.clone();
            app.go_back(lab, &point)?;
            lab.unsettled = None;
            if let Some(left) = left
                && lab.current.as_ref().map(|current| current.attempt) != Some(left.attempt)
            {
                exercise::leave(&app.store, left.attempt)?;
            }
            // The attempt of then could have ended. It continues in another one.
            if let Some(current) = lab.current.clone()
                && !lab.done.contains(&current.exercise)
                && !exercise::is_open(&app.store, current.attempt, lab)
            {
                let attempt = exercise::start(&app.store, lab, &current.exercise)?;
                lab.current = Some(Current { attempt, ..current });
            }
            lab.save(&app.paths)?;
            app.tidy_points(lab)?;
            app.turn_on(lab, work)
        })
    }

    pub fn remove_point(self: &Arc<Self>, id: &str, point: &str) -> Result<()> {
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
    fn go_back(&self, lab: &mut Lab, id: &str) -> Result<()> {
        let point = lab.points.iter().find(|point| point.id == id).cloned();
        let point = point.ok_or_else(|| Error::new(Code::NotFound, id))?;
        lab.unsettled = Some(point.id);
        lab.save(&self.paths)?;
        for machine in &lab.machines {
            self.provider()?.restore_point(&machine.name, id)?;
        }
        lab.done = point.done;
        lab.current = point.current;
        lab.unsettled = None;
        lab.save(&self.paths)
    }

    /// Ends going back when something stopped halfway.
    fn settle_lab(&self, lab: &mut Lab) -> Result<()> {
        match lab.unsettled.clone() {
            Some(point) => self.go_back(lab, &point),
            None => Ok(()),
        }
    }

    fn tidy_points(&self, lab: &mut Lab) -> Result<()> {
        let mut tidy = lab.clone();
        for point in tidy.drop_points() {
            for machine in &lab.machines {
                self.provider()?.remove_point(&machine.name, &point)?;
            }
        }
        *lab = tidy;
        lab.save(&self.paths)
    }

    // The end.

    pub fn delete_lab(self: &Arc<Self>, id: &str) -> Result<()> {
        self.operate_lab("lab-delete", id, |app, lab, work| {
            work.stage("delete");
            app.close_lab(lab)
        })
    }

    fn close_lab(&self, lab: &Lab) -> Result<()> {
        self.destroy_lab(lab)?;
        match &lab.current {
            Some(current) => exercise::leave(&self.store, current.attempt),
            None => Ok(()),
        }
    }

    /// Deletes what a previous run left halfway.
    pub(crate) fn recover_labs(self: &Arc<Self>) -> Result<()> {
        lab::sweep(&self.paths)?;
        for lab in lab::all(&self.paths)? {
            if !lab.complete {
                self.delete_lab(&lab.id)?;
            }
        }
        Ok(())
    }

    /// Cancels what is halfway and, if the learner wants, saves what is on. It returns when there is
    /// nothing left to do.
    pub fn stop_labs(&self) -> Result<()> {
        self.closing.store(true, Ordering::Relaxed);
        self.cancel_all();
        while self.is_busy() {
            thread::sleep(Duration::from_millis(100));
        }
        if self.settings()?["labs-on-close"] != "save" {
            return Ok(());
        }
        // One that fails does not leave the others on.
        let labs = lab::all(&self.paths)?;
        let saved: Vec<_> = labs.iter().map(|lab| self.save_machines(lab)).collect();
        saved.into_iter().collect()
    }

    pub fn remove_image(&self, id: &str) -> Result<()> {
        // Nothing can start using it meanwhile.
        let _turn = self
            .importing
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if self.images_in_use()?.iter().any(|used| used == id) {
            return Err(Error::new(Code::LabsExist, id));
        }
        images::remove(&self.paths, id)?;
        self.events.changed("labs");
        Ok(())
    }

    fn images_in_use(&self) -> Result<Vec<String>> {
        let Some(provider) = &self.provider else {
            return Ok(Vec::new());
        };
        let labs = lab::all(&self.paths)?;
        let images = labs
            .iter()
            .flat_map(|lab| lab.content["images"].as_object().into_iter().flatten());
        let sources = images.filter_map(|(_, image)| images::source_for(image, provider.name()));
        Ok(sources.map(images::id).collect())
    }

    // Views.

    /// Everything about the labs of this computer.
    pub fn labs(&self) -> Result<Value> {
        let labs = lab::all(&self.paths)?;
        // Asking costs, so it is only done when there is something to ask about.
        let found = match labs.is_empty() {
            true => Inventory::default(),
            false => self.provider()?.list(&mark())?,
        };
        let used = self.images_in_use()?;
        let mut images = images::list_ready(&self.paths)?;
        for image in &mut images {
            image["used"] = json!(used.iter().any(|used| image["id"] == **used));
        }
        let views = labs.iter().map(|lab| self.lab_view(lab, &found));
        Ok(json!({ "labs": views.collect::<Vec<_>>(), "images": images }))
    }

    fn lab_view(&self, lab: &Lab, found: &Inventory) -> Value {
        let find = |name: &str| found.machines.iter().find(|machine| machine.name == name);
        let place = lab.place();
        let folder = lab.folder(&self.paths);
        let machines = lab.machines.iter().map(|machine| {
            let found = find(&machine.name);
            let hidden = super::seed::declared(lab, machine)["learner-access"] == false;
            let command = format!("ssh -F \"{}\" {}", folder.join("ssh").display(), machine.id);
            json!({
                "id": machine.id,
                "power": found.map_or("missing", |found| found.power.name()),
                "memory-mib": machine.memory_mib,
                "processors": machine.processors,
                "user": machine.learner,
                "address": lab.address(&machine.id),
                "access": if hidden { Value::Null } else { json!(command) },
            })
        });
        let title = |id: &str| lab.exercise(id)["title"].clone();
        let points = lab
            .points
            .iter()
            .rev()
            .filter(|point| point.title.is_some());
        let mut view = self.operation(&place);
        for (name, value) in [
            ("id", json!(lab.id)),
            ("certification", json!(lab.certification)),
            ("certification-title", json!(lab.title)),
            ("title", lab.content["scenario"]["title"].clone()),
            ("version", json!(lab.version)),
            ("created", json!(lab.created)),
            ("complete", json!(lab.complete)),
            ("machines", machines.collect()),
            ("size", json!(folder_size(&folder))),
            ("done", lab.done.iter().map(|id| title(id)).collect()),
            (
                "current",
                json!(lab.current.as_ref().map(|current| json!({
                    "exercise": current.exercise,
                    "title": title(&current.exercise),
                    "attempt": current.attempt,
                    "done": lab.done.contains(&current.exercise),
                }))),
            ),
            (
                "points",
                points
                    .map(|point| json!({ "id": point.id, "title": point.title, "created": point.created }))
                    .collect(),
            ),
        ] {
            view[name] = value;
        }
        view
    }

    /// An exercise, with its lab and what would happen when starting it.
    pub fn exercise(&self, key: &str, id: &str, language: &str) -> Result<Value> {
        let content = self.content(key, language)?;
        let resolved = &content.resolved;
        let declared = &resolved["exercises"][id];
        if declared.is_null() {
            return Err(Error::new(Code::NotFound, id));
        }
        let scenario = declared["scenario"].as_str().unwrap_or_default();
        let lab = self.lab_of(key, scenario)?;
        let provider = self.provider.as_deref();
        let problems =
            support::problems(resolved, declared, provider.map(|provider| provider.name()));
        let siblings = lab
            .as_ref()
            .map_or(&resolved["exercises"], |lab| &lab.content["exercises"]);
        let title = |id: &str| siblings[id]["title"].clone();
        let mut plan = Value::Null;
        if let Some(lab) = lab.as_ref().filter(|lab| lab.complete) {
            let current = lab.current.as_ref();
            let unfinished = current.filter(|current| !lab.done.contains(&current.exercise));
            // The current one starts again from its own point.
            let mut done = lab.done.clone();
            if current.is_some_and(|current| current.exercise == id) {
                done.retain(|done| done != id);
            }
            if let Ok(steps) = order::plan(siblings, &done, id) {
                let abandoned = unfinished.filter(|current| current.exercise != id);
                plan = json!({
                    "again": steps.again,
                    "apply": steps.apply.iter().map(|id| title(id)).collect::<Vec<_>>(),
                    "abandons": abandoned.map(|current| title(&current.exercise)),
                });
            }
        } else if let Ok(steps) = order::plan(siblings, &[], id) {
            plan = json!({ "again": false, "apply": steps.apply.iter().map(|id| title(id)).collect::<Vec<_>>() });
        }
        let scenarios = &resolved["scenarios"][scenario];
        let declared_lab = &resolved["labs"][scenarios["lab"].as_str().unwrap_or_default()];
        let needs = lab::minimum(declared_lab);
        let machines = list(&declared_lab["machines"]).iter();
        let images = machines
            .map(|machine| &resolved["images"][machine["image"].as_str().unwrap_or_default()]);
        let missing = images.filter_map(|image| images::source_for(image, provider?.name()));
        let download: u64 = missing
            .filter(|source| images::ready(&self.paths, source).is_none())
            .filter_map(|source| source["size-mib"].as_u64())
            .sum();
        let own_attempt = lab.as_ref().and_then(|lab| lab.current.as_ref());
        let own_attempt = own_attempt.filter(|current| current.exercise == id);
        let attempt =
            own_attempt.and_then(|current| exercise::view(&self.store, current.attempt).ok());
        let inventory = match (&lab, provider) {
            (Some(lab), Some(provider)) => provider.list(&format!("{}{}-", mark(), lab.id))?,
            _ => Inventory::default(),
        };
        let mut view = self.operation(&place(key, scenario));
        for (name, value) in [
            ("id", json!(id)),
            ("title", declared["title"].clone()),
            ("minutes", declared["minutes"].clone()),
            ("certification", resolved["certification"]["title"].clone()),
            ("scenario", scenarios["title"].clone()),
            ("problems", json!(problems)),
            (
                "needs",
                json!({
                    "memory-mib": needs.memory_mib,
                    "processors": needs.processors,
                    "disk-mib": needs.disk_mib,
                    "download-mib": download,
                }),
            ),
            (
                "lab",
                json!(lab.as_ref().map(|lab| self.lab_view(lab, &inventory))),
            ),
            ("plan", plan),
            ("attempt", json!(attempt)),
        ] {
            view[name] = value;
        }
        Ok(view)
    }

    /// What is happening in a place, and what failed the last time.
    fn operation(&self, place: &str) -> Value {
        json!({
            "place": place,
            "busy": self.is_reserved(place),
            "stage": self.stage(place),
            "problem": self.lab_problems.lock().unwrap().get(place),
        })
    }
}

fn reason(property: &str, found: &str) -> Value {
    json!({ "property": property, "expected": "", "found": found, "kind": property, "subject": null })
}

fn lab_title(lab: &Lab) -> String {
    let title = lab.content["scenario"]["title"].as_str();
    title.unwrap_or(&lab.scenario).to_string()
}

fn folder_size(folder: &Path) -> u64 {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.metadata() {
            Ok(data) if data.is_dir() => folder_size(&entry.path()),
            Ok(data) => data.len(),
            Err(_) => 0,
        })
        .sum()
}
