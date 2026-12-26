//! What the learner can do with the labs. Everything long happens in the background, one thing at a
//! time in each lab.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::guest::{Guest, is_device, is_forgetful};
use super::lab::{self, Card, Current, Lab, Machine, Point, mark, place, written_hardware};
use super::making::Groups;
use super::provider::{Found, Inventory, Power, Provider};
use super::{Work, clean, cml, console, images, pages, seed, support, windows};
use crate::app::App;
use crate::engine::procedure::Usage;
use crate::engine::variables::fill_with;
use crate::engine::{checks, order, procedure};
use crate::error::{Code, Error, Result};
use crate::library::{Content, sorted};
use crate::paths::{now, unique};
use crate::system::package;
use crate::{exam, exercise};

const STOP_LIMIT: Duration = Duration::from_secs(90);
/// Windows ends what it was installing before it stops, and cutting its power then would break it.
const WINDOWS_STOP_LIMIT: Duration = Duration::from_secs(15 * 60);
/// The same for one in which there may be nothing that listens to its button.
const BUTTON_LIMIT: Duration = Duration::from_secs(20);
/// Time for a machine that the learner had to repair to answer. A system that has lost its labels gives
/// them back to all its files in the first start, and then restarts.
const CONSOLE_LIMIT: Duration = Duration::from_secs(240);
/// How many times one of those is asked to stop. The first one, it could have just gone on.
const CONSOLE_TRIES: usize = 3;
pub(super) const PAUSE: Duration = Duration::from_millis(500);
/// Operations after which there is more memory free.
const FREEING: [&str; 3] = ["lab-save", "lab-stop", "lab-delete"];
/// Operations that have nothing to do if where the lab is is off.
const AT_REST: [&str; 3] = ["lab-save", "lab-stop", "lab-forget"];

impl App {
    // Operations.

    /// Runs something with the lab of a scenario in the background. What fails stays in the record
    /// and with the lab, until the next operation.
    pub(super) fn operate(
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
            if let Err(error) = result {
                if error.code != Code::Cancelled {
                    app.lab_problems.lock().unwrap().insert(place, error.view());
                }
            } else if FREEING.contains(&kind) {
                // What did not fit before may fit now.
                let is_other = |_: &String, problem: &mut Value| {
                    problem["error"] != Code::NotEnoughMemory.name()
                };
                app.lab_problems.lock().unwrap().retain(is_other);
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
            let mut lab = app.lab(&id)?;
            if !AT_REST.contains(&kind) {
                app.wake_simulator(app.provider_of(&lab)?, tools)?;
            }
            work(app, &mut lab, tools)
        })
    }

    pub fn lab(&self, id: &str) -> Result<Lab> {
        let labs = lab::all(&self.paths)?;
        let found = labs.into_iter().find(|lab| lab.id == id);
        found.ok_or_else(|| Error::new(Code::NotFound, id))
    }

    pub(super) fn lab_of(&self, certification: &str, scenario: &str) -> Result<Option<Lab>> {
        let labs = lab::all(&self.paths)?;
        let place = place(certification, scenario);
        Ok(labs.into_iter().find(|lab| lab.place() == place))
    }

    /// What only makes sense when practising.
    fn refuse_exams(&self, id: &str) -> Result<()> {
        match self.lab(id)?.exam {
            Some(_) => Err(Error::new(Code::ExamOpen, id)),
            None => Ok(()),
        }
    }

    pub fn has_labs(&self) -> bool {
        std::fs::read_dir(&self.paths.labs).is_ok_and(|mut labs| labs.next().is_some())
    }

    // Exercises.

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

    pub(super) fn prepare_exercise(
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
            // What the same one costs is already known.
            accepts_cost |= self.is_paid(found);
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
                is_current = self.renew(found, content)?;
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
    fn apply(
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
    pub(super) fn leave_consoles(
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
    fn open_consoles(&self, lab: &Lab, consoles: &BTreeSet<String>) -> Result<()> {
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
    pub(super) fn hold_consoles(&self, lab: &Lab) -> Result<Vec<console::Held>> {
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
    pub(super) fn leave_exercise(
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

    /// Grades the current exercise by how the machines are now.
    pub fn grade(self: &Arc<Self>, id: &str) -> Result<()> {
        self.refuse_exams(id)?;
        exam::refuse_open(&self.store, Some(&self.lab(id)?.certification))?;
        self.operate_lab("grade", id, |app, lab, work| {
            app.settle_lab(lab)?;
            let current = lab.current.clone().ok_or(Code::NotFound)?;
            app.turn_on(lab, work)?;
            let _held = app.hold_consoles(lab)?;
            let (result, points, maximum) = app.look(lab, &current.exercise, work)?;
            let mut attempt = current.attempt;
            if !exercise::is_open(&app.store, attempt, lab) {
                attempt = exercise::start(&app.store, lab, &current.exercise)?;
            }
            exercise::save_result(&app.store, attempt, &result, points, maximum)?;
            if points >= maximum && !lab.done.contains(&current.exercise) {
                app.open_consoles(lab, &lab.consoles())?;
                lab.done.push(current.exercise.clone());
            }
            lab.current = Some(Current { attempt, ..current });
            lab.save(&app.paths)
        })
    }

    /// Grades an exercise outside an exam, and restarts its machines first if it asks for that.
    pub(super) fn look(&self, lab: &mut Lab, id: &str, work: &Work) -> Result<(Value, f64, f64)> {
        let exercise = lab.exercise(id).clone();
        // They are restarted before asking them anything, because they can be in any moment of their
        // start.
        let has_console = !list(&exercise["console"]).is_empty();
        let restarts = exercise["reboot"] == true && !has_console;
        let mut silent = match has_console {
            true => self.restart_machines(lab, work)?,
            false => BTreeMap::new(),
        };
        self.examine(lab, id, restarts, &mut silent, work)
    }

    /// Grades an exercise by how the machines are now: what each objective gives, the points and the
    /// most that they could be. `restarts` says whether they are restarted first. `silent` are the
    /// machines that do not answer, and why.
    pub(super) fn examine(
        &self,
        lab: &mut Lab,
        id: &str,
        restarts: bool,
        silent: &mut BTreeMap<String, String>,
        work: &Work,
    ) -> Result<(Value, f64, f64)> {
        let mut exercise = lab.exercise(id).clone();
        checks::fill(&mut exercise, &lab.lookup(&lab.values_for(Some(id))));
        let unable = match procedure::is_needed(&exercise) {
            true => self.without_record(lab, silent)?,
            false => BTreeSet::new(),
        };
        let usage = self.usage(lab, &exercise["tool-limits"], |id| {
            silent.contains_key(id) || unable.contains(id)
        })?;
        let breaches = json!(procedure::breaches(&exercise["tool-limits"], &usage));
        let results = match clean::is_needed(&exercise) {
            true => self.in_clean(lab, id, silent, work, |lab, silent, failure| {
                self.check_all(lab, id, &exercise, restarts, silent, &unable, failure, work)
            })?,
            false => self.check_all(lab, id, &exercise, restarts, silent, &unable, None, work)?,
        };
        let achieved = |reasons: &Option<Vec<Value>>| reasons.as_ref().map(Vec::is_empty);
        let achieved: Vec<_> = results.iter().map(achieved).collect();
        let (mut points, maximum) = checks::score(&exercise, &achieved);
        if procedure::fails(&breaches) {
            points = 0.0;
        }
        let objectives = achieved.iter().zip(&results).map(|(achieved, reasons)| {
            achieved.map(|achieved| json!({ "achieved": achieved, "reasons": reasons }))
        });
        let objectives: Vec<_> = objectives.collect();
        work.log(&format!("{id}: {points} / {maximum}"));
        let result = json!({ "graded": now(), "objectives": objectives, "breaches": breaches });
        Ok((result, points, maximum))
    }

    /// What is wrong in each objective of an exercise, or nothing if it cannot be known. `failure` is why
    /// none of them can be achieved.
    #[expect(clippy::too_many_arguments)]
    fn check_all(
        &self,
        lab: &Lab,
        id: &str,
        exercise: &Value,
        restarts: bool,
        silent: &mut BTreeMap<String, String>,
        unable: &BTreeSet<String>,
        failure: Option<Value>,
        work: &Work,
    ) -> Result<Vec<Option<Vec<Value>>>> {
        if restarts {
            silent.extend(self.restart_machines(lab, work)?);
        }
        work.stage("check");
        let mut results = Vec::new();
        for objective in list(&exercise["objectives"]) {
            // A machine that does not start again is a result, and not a failure.
            let lost = list(&objective["checks"])
                .iter()
                .flat_map(|check| [&check["machine"], &check["from"]])
                .find_map(|machine| silent.get(machine.as_str()?));
            // It was not recorded when the exercise began, so what the learner did is not known.
            let is_unknown = list(&objective["checks"]).iter().any(|check| {
                let machine = check["machine"].as_str().unwrap_or_default();
                check["kind"] == "procedure" && unable.contains(machine)
            });
            let result = match lost {
                _ if is_unknown || !checks::is_supported(objective) => None,
                _ if failure.is_some() => Some(failure.clone().into_iter().collect()),
                Some(detail) => Some(vec![reason("reboot", detail)]),
                None => Some(self.check_objective(lab, id, objective, work)?),
            };
            results.push(result);
        }
        Ok(results)
    }

    /// Machines of a lab made by a version that did not record the programs.
    fn without_record(
        &self,
        lab: &Lab,
        silent: &BTreeMap<String, String>,
    ) -> Result<BTreeSet<String>> {
        let folder = lab.folder(&self.paths);
        let mut unable = BTreeSet::new();
        for machine in lab.systems() {
            let guest = Guest::new(self.provider_of(lab)?, lab, machine, &folder);
            if !silent.contains_key(&machine.id) && !guest.can_record()? {
                unable.insert(machine.id.clone());
            }
        }
        Ok(unable)
    }

    /// In which machines of a lab the programs of some limits have been used. Those of `skips` are not
    /// asked.
    pub(super) fn usage(
        &self,
        lab: &Lab,
        limits: &Value,
        skips: impl Fn(&str) -> bool,
    ) -> Result<Usage> {
        let mut usage = Usage::new();
        let programs: Vec<_> = list(limits).iter().map(|limit| &limit["program"]).collect();
        if programs.is_empty() {
            return Ok(usage);
        }
        let folder = lab.folder(&self.paths);
        let answers = |machine: &&Machine| !skips(&machine.id) && !is_device(lab, machine);
        for machine in lab.systems().filter(answers) {
            let guest = Guest::new(self.provider_of(lab)?, lab, machine, &folder);
            let facts = guest.ask(&json!({ "do": "procedure", "programs": programs }), &[])?;
            for used in list(&facts["used"]) {
                let program = used["program"].as_str().unwrap_or_default().to_string();
                let machines = usage.entry(program).or_default();
                machines.insert(machine.id.clone());
            }
        }
        Ok(usage)
    }

    /// Begins the record of the programs in every machine, or deletes it if it is not needed.
    pub(super) fn record_procedure(&self, lab: &Lab, on: bool) -> Result<()> {
        let folder = lab.folder(&self.paths);
        for machine in lab.systems() {
            Guest::new(self.provider_of(lab)?, lab, machine, &folder).record(on)?;
        }
        Ok(())
    }

    /// What is wrong in something of the account.
    fn check_resource(&self, lab: &Lab, check: &Value, work: &Work) -> Result<Vec<Value>> {
        let limit = Duration::from_secs(check["retry-seconds"].as_u64().unwrap_or(0));
        let start = Instant::now();
        loop {
            work.check()?;
            let reasons = checks::judge(check, &self.ask_space(lab, check)?);
            if reasons.is_empty() || start.elapsed() >= limit {
                return Ok(reasons
                    .into_iter()
                    .map(|reason| explain(reason, check))
                    .collect());
            }
            thread::sleep(PAUSE);
        }
    }

    /// What is wrong in an objective, with the checks that say it.
    fn check_objective(
        &self,
        lab: &Lab,
        exercise: &str,
        objective: &Value,
        work: &Work,
    ) -> Result<Vec<Value>> {
        let folder = lab.folder(&self.paths);
        let values = lab.values_for(Some(exercise));
        let mut wrong = Vec::new();
        for check in list(&objective["checks"]) {
            if check["kind"] == "cloud-resource" {
                wrong.extend(self.check_resource(lab, check, work)?);
                continue;
            }
            let mut machine = lab.machine(&check["machine"])?;
            let mut question = checks::question(check).unwrap_or_default();
            if !check["from"].is_null() {
                // It is another machine that has to reach this one.
                let from = lab.machine(&check["from"])?;
                question["address"] = json!(machine.address_from(from));
                machine = from;
            }
            let guest = Guest::new(self.provider_of(lab)?, lab, machine, &folder);
            let limit = Duration::from_secs(check["retry-seconds"].as_u64().unwrap_or(0));
            let start = Instant::now();
            let reasons = loop {
                work.check()?;
                let facts = match check["kind"].as_str() {
                    Some("command" | "script") => guest.run(check, &values, &[]),
                    _ => guest.ask(&question, &[]),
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
            wrong.extend(reasons.into_iter().map(|reason| explain(reason, check)));
        }
        Ok(wrong)
    }

    // The machines.

    /// Opens the screen of a machine in the desktop of the learner.
    pub fn show_screen(&self, id: &str, machine: &str) -> Result<()> {
        let lab = self.lab(id)?;
        let machine = lab.machine(&json!(machine))?;
        let provider = self.provider_of(&lab)?;
        let is_over = lab.exam.is_some() && lab.current.is_none();
        if is_over || !windows::has_screen(&lab, machine, provider) {
            return Err(Error::new(Code::NotFound, &machine.id));
        }
        provider.show_screen(&machine.name)
    }

    /// Turns off and on a machine of which the learner only has the console, as its button would. It
    /// does not wait for it, because the learner wants to see how it starts.
    pub fn press_power(self: &Arc<Self>, id: &str, machine: &str) -> Result<()> {
        let lab = self.lab(id)?;
        self.refuse_idle(&lab)?;
        let is_empty = |known: &Machine| known.is_empty && known.id == machine;
        if !lab.consoles().contains(machine) && !lab.machines.iter().any(is_empty) {
            return Err(Error::new(Code::InvalidRequest, machine));
        }
        let machine = json!(machine);
        self.operate_lab("machine-restart", id, move |app, lab, work| {
            work.stage("restart");
            let name = &lab.machine(&machine)?.name;
            app.provider_of(lab)?.cut_power(name)?;
            app.start_machines(lab, work).map(drop)
        })
    }

    /// In an exam, the power is only of the learner in the task that is being done, and while there is
    /// time.
    pub(super) fn refuse_idle(&self, lab: &Lab) -> Result<()> {
        if let Some(sitting) = &lab.exam {
            let clock = exam::clock(&self.store, sitting.attempt)?;
            if lab.current.is_none() || !clock.is_some_and(|clock| clock.is_running()) {
                return Err(Error::new(Code::ExamOpen, &lab.id));
            }
        }
        Ok(())
    }

    pub fn change_power(self: &Arc<Self>, id: &str, wanted: &str) -> Result<()> {
        self.refuse_idle(&self.lab(id)?)?;
        match wanted {
            "on" => self.operate_lab("lab-start", id, |app, lab, work| {
                app.settle_lab(lab)?;
                app.turn_on(lab, work)
            }),
            // What is in it is kept by each of its devices.
            "saved" if self.lab(id)?.is_simulator() => self.change_power(id, "off"),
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
                if !lab.consoles().is_empty() {
                    app.stop_machines(lab)?;
                    return app.turn_on(lab, work);
                }
                app.turn_on(lab, work)?;
                let silent = app.restart_machines(lab, work)?;
                match silent.into_values().next() {
                    Some(detail) => Err(Error::new(Code::NoAnswer, detail)),
                    None => Ok(()),
                }
            }),
            other => Err(Error::new(Code::InvalidRequest, other)),
        }
    }

    fn found(&self, lab: &Lab) -> Result<Vec<Found>> {
        Ok(self.provider_of(lab)?.list(&lab.prefix())?.machines)
    }

    pub(super) fn machines_on(&self, lab: &Lab) -> Result<Vec<Machine>> {
        let found = self.found(lab)?;
        let is_on = |machine: &&Machine| {
            let is_it = |found: &Found| found.name == machine.name && found.power == Power::On;
            found.iter().any(is_it)
        };
        Ok(lab.systems().filter(is_on).cloned().collect())
    }

    /// Before the machines of an exam are frozen. When they go on, the clock is stopped until all of
    /// them are ready, and nobody can enter before. If the learner has broken what this needs, that is
    /// not a failure.
    pub(super) fn hold_access(&self, lab: &Lab, machines: &[Machine]) -> Result<()> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        // In those with only their console there is nothing to hold, and they may not answer.
        let consoles = lab.consoles();
        let can_enter = |machine: &&Machine| !consoles.contains(&machine.id);
        in_each(machines.iter().filter(can_enter), |machine| {
            if seed::declared(lab, machine)["learner-access"] != false {
                let _ = Guest::new(provider, lab, machine, &folder).hold_access();
            }
            Ok(())
        })
    }

    /// Lets the learner enter in the machines that go on in an exam. Those that were already on could
    /// be held, if the application was killed before they were ready. If the learner has broken what
    /// this needs, that is not a failure. Returns whether all of them have done it.
    pub(super) fn give_access(&self, lab: &Lab, machines: &[Machine]) -> Result<bool> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        let consoles = lab.consoles();
        let can_enter = |machine: &&Machine| {
            !consoles.contains(&machine.id)
                && seed::declared(lab, machine)["learner-access"] != false
        };
        let is_silent = AtomicBool::new(false);
        in_each(machines.iter().filter(can_enter), |machine| {
            if Guest::new(provider, lab, machine, &folder)
                .give_access()
                .is_err()
            {
                is_silent.store(true, Ordering::Relaxed);
            }
            Ok(())
        })?;
        Ok(!is_silent.into_inner())
    }

    /// Names of the machines that will start from nothing.
    pub(super) fn off(&self, lab: &Lab) -> Result<Vec<String>> {
        let found = self.found(lab)?.into_iter();
        let off = found.filter(|found| found.power == Power::Off);
        Ok(off.map(|found| found.name).collect())
    }

    /// Turns off the machines that only seem to be on.
    fn cut_lost(&self, lab: &Lab, work: &Work) -> Result<()> {
        let provider = self.provider_of(lab)?;
        for name in lab.names() {
            if provider.is_lost(name)? {
                work.log(&format!("{name}: no answer"));
                provider.cut_power(name)?;
            }
        }
        Ok(())
    }

    /// Turns on what is not, if the computer has room for it, and waits until it answers.
    pub(super) fn turn_on(&self, lab: &mut Lab, work: &Work) -> Result<()> {
        // A previous version could have written it in another way.
        self.write_access(lab)?;
        work.stage("start");
        self.cut_lost(lab, work)?;
        let off = self.off(lab)?;
        let started = match self.start_machines(lab, work) {
            Ok(started) => started,
            Err(error) => {
                // Some of them could have started, and alone they are of no use.
                if let Err(left) = self.save_machines(lab) {
                    work.log(&left.to_string());
                }
                return Err(error);
            }
        };
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        // In an exam nobody works before it is ready, because the clock is stopped. If the learner has
        // broken what it needs, that is not a failure.
        let consoles = lab.consoles();
        let answers = |machine: &&Machine| !consoles.contains(&machine.id);
        let answering = || lab.systems().filter(answers);
        let is_held = |machine: &Machine| {
            lab.exam.is_some()
                && started.contains(&machine.name)
                && seed::declared(lab, machine)["learner-access"] != false
        };
        // All at once: one that waited for its turn would be open meanwhile.
        in_each(answering(), |machine| {
            let guest = Guest::new(provider, lab, machine, &folder);
            guest.wait_on(work, off.contains(&machine.name))?;
            if is_held(machine) {
                let _ = guest.hold_access();
            }
            if !provider.keeps_clock() && started.contains(&machine.name) {
                // What it does with the time also depends on what the learner has done with it.
                let _ = guest.set_clock();
            }
            Ok(())
        })?;
        let ready = |name: &String| answering().any(|machine| machine.name == *name);
        let ready: Vec<_> = started.iter().filter(|name| ready(name)).cloned().collect();
        self.wait_links(lab, &ready, work)?;
        for machine in answering() {
            if machine.internet.is_some() && !lab.offline && started.contains(&machine.name) {
                // The learner may have changed its network. That is not a failure.
                let _ = Guest::new(provider, lab, machine, &folder).wait_internet();
            }
        }
        if lab.exam.is_some() {
            self.give_access(lab, &answering().cloned().collect::<Vec<_>>())?;
        }
        self.renew_expiry(lab, &ready)
    }

    /// An evaluation can have been activated since the last time, or be again as it was in a point.
    fn renew_expiry(&self, lab: &mut Lab, started: &[String]) -> Result<()> {
        let folder = lab.folder(&self.paths);
        let mut has_changed = false;
        for index in 0..lab.machines.len() {
            let machine = &lab.machines[index];
            if machine.expires.is_none() || !started.contains(&machine.name) {
                continue;
            }
            let guest = Guest::new(self.provider_of(lab)?, lab, machine, &folder);
            // The learner may have broken what it needs.
            if let Ok(expires) = guest.expiry() {
                has_changed |= expires != machine.expires;
                lab.machines[index].expires = expires;
            }
        }
        match has_changed {
            true => lab.save(&self.paths),
            false => Ok(()),
        }
    }

    /// Waits until the network of the machines that have been turned on is steady, for the environments
    /// in which it takes a while.
    pub(super) fn wait_links(&self, lab: &Lab, started: &[String], work: &Work) -> Result<()> {
        let provider = self.provider_of(lab)?;
        if !provider.drops_links() {
            return Ok(());
        }
        let folder = lab.folder(&self.paths);
        thread::scope(|scope| {
            let has_cards = |machine: &&Machine| {
                let cards = !machine.cards.is_empty() || machine.internet.is_some();
                cards && started.contains(&machine.name)
            };
            for machine in lab.systems().filter(has_cards) {
                let guest = Guest::new(provider, lab, machine, &folder);
                scope.spawn(move || {
                    // The learner may have broken what it needs. That is not a failure.
                    if let Err(error) = guest.wait_links() {
                        work.log(&error.to_string());
                    }
                });
            }
        });
        Ok(())
    }

    /// Turns on the machines to grade them. The learner can have broken one so that it does not start:
    /// that is a result, and not a failure. Returns those, and why.
    pub(super) fn wake(&self, lab: &Lab, work: &Work) -> Result<BTreeMap<String, String>> {
        let off = self.off(lab)?;
        let started = self.start_machines(lab, work)?;
        let folder = lab.folder(&self.paths);
        let consoles = lab.consoles();
        let mut silent = BTreeMap::new();
        for machine in lab.systems() {
            let provider = self.provider_of(lab)?;
            let guest = Guest::new(provider, lab, machine, &folder);
            let answered = match consoles.contains(&machine.id) {
                // If it does not start, it is because of the exercise.
                true => {
                    let limit = provider
                        .first_start()
                        .map_or(CONSOLE_LIMIT, |limit| limit * 2);
                    guest.wait_for(work, None, limit)
                }
                false => guest.wait_on(work, off.contains(&machine.name)),
            };
            match answered {
                Err(error) if error.code == Code::NoAnswer => {
                    silent.insert(machine.id.clone(), error.detail);
                }
                result => result?,
            }
        }
        let answers = |name: &String| {
            lab.systems()
                .any(|one| one.name == *name && !silent.contains_key(&one.id))
        };
        let started: Vec<_> = started.into_iter().filter(answers).collect();
        self.wait_links(lab, &started, work)?;
        Ok(silent)
    }

    /// Turns on the machines, and all of them have to answer.
    pub(super) fn wake_all(&self, lab: &Lab, work: &Work) -> Result<()> {
        work.stage("start");
        match self.wake(lab, work)?.into_values().next() {
            Some(detail) => Err(Error::new(Code::NoAnswer, detail)),
            None => Ok(()),
        }
    }

    /// Restarts all the machines at once. Returns those that do not answer afterwards, and why.
    pub(super) fn restart_machines(
        &self,
        lab: &Lab,
        work: &Work,
    ) -> Result<BTreeMap<String, String>> {
        work.stage("restart");
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        // Hyper-V sometimes takes minutes to bring back a machine that restarts by itself, or never does
        // it. In a cloud, turning it off is slower and changes its address.
        let has_unknown = !lab.consoles().is_empty() || lab.systems().count() < lab.machines.len();
        if provider.first_start().is_some() || has_unknown {
            self.stop_machines(lab)?;
            return self.wake(lab, work);
        }
        let guests = lab.machines.iter();
        let guests = guests.map(|machine| (machine, Guest::new(provider, lab, machine, &folder)));
        let guests: Vec<_> = guests.collect();
        let mut silent = BTreeMap::new();
        let mut restarting = Vec::new();
        for (machine, guest) in &guests {
            match guest.launch_restart() {
                Ok(boot) => restarting.push((machine, guest, boot)),
                Err(error) if error.code == Code::NoAnswer => {
                    silent.insert(machine.id.clone(), error.detail);
                }
                Err(error) => return Err(error),
            }
        }
        for (machine, guest, boot) in restarting {
            match guest.wait(work, Some(&boot)) {
                Err(error) if error.code == Code::NoAnswer => {
                    silent.insert(machine.id.clone(), error.detail);
                }
                result => result?,
            }
        }
        Ok(silent)
    }

    /// Asks the system of each machine to stop, and cuts the power of the one that does not.
    pub(super) fn turn_off(&self, lab: &mut Lab, work: &Work) -> Result<()> {
        self.save_devices(lab)?;
        let found = self.found(lab)?;
        // Without what is in its memory, a saved machine would lose what it had not written yet.
        if found.iter().any(|machine| machine.power == Power::Saved) {
            self.turn_on(lab, work)?;
        }
        work.stage("stop");
        self.halt(lab)
    }

    /// Asks the systems of the machines to turn off, and waits until they are.
    fn halt(&self, lab: &Lab) -> Result<()> {
        self.stop_machines(lab)?;
        self.provider_of(lab)?.rest(&lab.prefix())
    }

    pub(super) fn stop_machines(&self, lab: &Lab) -> Result<()> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        let consoles = lab.consoles();
        for machine in &lab.machines {
            if machine.is_empty {
                let _ = provider.press_button(&machine.name);
                continue;
            }
            let guest = Guest::new(provider, lab, machine, &folder);
            if !consoles.contains(&machine.id) {
                let _ = guest.launch_stop();
                continue;
            }
            // One that does not answer is in the middle of its start, and nobody else would stop it.
            let mut tries = (0..CONSOLE_TRIES).map(|_| guest.launch_stop());
            if !tries.any(|asked| asked.is_ok()) {
                provider.cut_power(&machine.name)?;
            }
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
            for found in left {
                let own = lab.systems().find(|machine| machine.name == found.name);
                let limit = match own {
                    Some(own) if windows::is(lab, own) => WINDOWS_STOP_LIMIT,
                    Some(_) => STOP_LIMIT,
                    None => BUTTON_LIMIT,
                };
                if start.elapsed() > limit {
                    provider.cut_power(&found.name)?;
                }
            }
            thread::sleep(PAUSE);
        }
    }

    pub(super) fn save_machines(&self, lab: &Lab) -> Result<()> {
        // It can also be saved with all that it has.
        let _ = self.shrink_machines(lab);
        let found = self.found(lab)?;
        let is_on = |found: &&Found| matches!(found.power, Power::On | Power::Moving);
        let on: Vec<_> = found
            .iter()
            .filter(is_on)
            .map(|found| found.name.as_str())
            .collect();
        if on.is_empty() {
            return Ok(());
        }
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        let is_on = |machine: &&Machine| on.contains(&machine.name.as_str());
        let forgetful = lab.machines.iter().filter(is_on);
        let forgetful = forgetful.filter(|machine| is_forgetful(provider, lab, machine));
        let guests = forgetful.map(|machine| Guest::new(provider, lab, machine, &folder));
        let guests: Vec<_> = guests.collect();
        guests.iter().try_for_each(Guest::sync)?;
        provider.save(&on)?;
        guests.iter().try_for_each(Guest::end_saving)
    }

    // Points to go back to.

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
            app.settle_lab(lab)?;
            app.add_lab_point(lab, Some(title), work).map(drop)
        })
    }

    pub(super) fn add_lab_point(
        &self,
        lab: &mut Lab,
        title: Option<String>,
        work: &Work,
    ) -> Result<String> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        let mut on = self.machines_on(lab)?;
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
        for machine in &on {
            // One that does not answer can also be saved as it is.
            match Guest::new(provider, lab, machine, &folder).sync() {
                Err(error) if is_forgetful(provider, lab, machine) => return Err(error),
                Err(error) => work.log(&error.to_string()),
                Ok(()) => {}
            }
        }
        let id = unique();
        lab.points.push(Point {
            id: id.clone(),
            title,
            pending: true,
            created: now(),
            done: lab.done.clone(),
            current: lab.current.clone(),
        });
        lab.save(&self.paths)?;
        if let Err(error) = provider.add_point(&lab.names(), &id) {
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
        Ok(id)
    }

    /// The point to which an exercise goes back.
    fn add_exercise_point(&self, lab: &mut Lab, work: &Work) -> Result<String> {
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
    pub(super) fn go_back(&self, lab: &mut Lab, id: &str) -> Result<()> {
        let point = lab.points.iter().find(|point| point.id == id).cloned();
        let point = point.ok_or_else(|| Error::new(Code::NotFound, id))?;
        lab.unsettled = Some(point.id);
        lab.save(&self.paths)?;
        self.provider_of(lab)?.restore_point(&lab.names(), id)?;
        self.empty_space(lab)?;
        lab.done = point.done;
        lab.current = point.current;
        if lab.cloud().is_some() {
            // Nothing is left in the account of what was already done.
            lab.done.clear();
            lab.current = None;
            lab.bare = true;
        }
        lab.unsettled = None;
        lab.save(&self.paths)
    }

    /// Ends what stopped halfway: going back, or making a point.
    pub(super) fn settle_lab(&self, lab: &mut Lab) -> Result<()> {
        if lab.points.iter().any(|point| point.pending) {
            self.tidy_points(lab)?;
        }
        match lab.unsettled.clone() {
            Some(point) => self.go_back(lab, &point),
            None => Ok(()),
        }
    }

    pub(super) fn tidy_points(&self, lab: &mut Lab) -> Result<()> {
        let mut tidy = lab.clone();
        for point in tidy.drop_points() {
            for machine in &lab.machines {
                self.provider_of(lab)?.remove_point(&machine.name, &point)?;
            }
        }
        *lab = tidy;
        lab.save(&self.paths)
    }

    // The end.

    pub fn delete_lab(self: &Arc<Self>, id: &str) -> Result<()> {
        if let Some(sitting) = &self.lab(id)?.exam
            && exam::clock(&self.store, sitting.attempt)?.is_some()
        {
            return Err(Error::new(Code::ExamOpen, id));
        }
        if self.lab(id)?.is_simulator() {
            self.refuse_labs(cml::NAME)?;
        }
        self.discard_lab(id)
    }

    fn discard_lab(self: &Arc<Self>, id: &str) -> Result<()> {
        self.operate_lab("lab-delete", id, |app, lab, work| app.close_lab(lab, work))
    }

    /// Forgets a lab without deleting what is left of it in a server that is no longer there. The
    /// learner has to have asked for it to be deleted before.
    pub fn forget_lab(self: &Arc<Self>, id: &str) -> Result<()> {
        let lab = self.lab(id)?;
        let is_here = !self.is_remote(&lab) && !self.found(&lab)?.is_empty();
        if lab.complete || lab.exam.is_some() || !self.is_elsewhere(&lab) || is_here {
            return Err(Error::new(Code::InvalidRequest, id));
        }
        self.operate_lab("lab-forget", id, |app, lab, _| {
            lab.remove_files(&app.paths)?;
            match &lab.current {
                Some(current) => exercise::leave(&app.store, current.attempt),
                None => Ok(()),
            }
        })
    }

    pub(super) fn close_lab(&self, lab: &Lab, work: &Work) -> Result<()> {
        let released = self.release(lab, work);
        let mut lab = lab.clone();
        lab.holds = false;
        self.destroy_lab(&lab, work)?;
        if let Some(current) = lab.current.filter(|_| lab.exam.is_none()) {
            exercise::leave(&self.store, current.attempt)?;
        }
        // Everything is deleted, but the learner has to know it.
        released.map_err(|error| Error::new(Code::NotReleased, error))
    }

    /// Deletes what a previous run left halfway.
    pub(crate) fn recover_labs(self: &Arc<Self>) -> Result<()> {
        for id in lab::damaged(&self.paths)? {
            self.find_again(&id)?;
        }
        lab::sweep(&self.paths)?;
        for lab in lab::all(&self.paths)? {
            if !lab.complete {
                // That of an exam that was being graded is deleted too, and the exam ends afterwards. One
                // that has to wait for others is deleted in another start.
                let _ = match lab.is_simulator() {
                    true => self.delete_lab(&lab.id),
                    false => self.discard_lab(&lab.id),
                };
            }
        }
        Ok(())
    }

    /// Writes the record of a lab again from what it has in the environments, to delete it. Nobody can
    /// enter in its machines without what was in the old one.
    fn find_again(&self, id: &str) -> Result<()> {
        let prefix = format!("{}{id}-", mark());
        let mut lost = None;
        let mut is_sure = true;
        for provider in self.environments.iter() {
            let found = provider.names(&prefix).ok();
            let found = found.and_then(|names| Some((names, provider.list(&prefix).ok()?)));
            let Some((names, found)) = found else {
                is_sure = false;
                continue;
            };
            // If it is in none of them, there are only files.
            if lost.is_some() && names.is_empty() {
                continue;
            }
            let mut lab = Lab::lost(id, provider.name(), &names);
            let is_network = |name: &String| found.networks.contains(name);
            lab.machines.retain(|machine| !is_network(&machine.name));
            lab.networks = found
                .networks
                .iter()
                .map(|name| lab::Network {
                    id: name.clone(),
                    name: name.clone(),
                })
                .collect();
            lost = Some(lab);
        }
        match lost {
            Some(lab) if is_sure || !(lab.machines.is_empty() && lab.networks.is_empty()) => {
                lab.save(&self.paths)
            }
            // It could be where nobody has answered, so its files stay until another start.
            _ => Ok(()),
        }
    }

    /// Cancels what is halfway and, if the learner wants, saves what is on. Those of an exam are
    /// always saved. It returns when there is nothing left to do.
    pub fn stop_labs(&self) -> Result<()> {
        self.closing.store(true, Ordering::Relaxed);
        self.pause_on_close()?;
        self.cancel_all();
        while self.is_busy() {
            thread::sleep(Duration::from_millis(100));
        }
        let saves = self.settings()?["labs-on-close"] == "save";
        // One that fails does not leave the others on.
        let mut labs = lab::all(&self.paths)?;
        let mut sealed = Vec::new();
        labs.retain(|lab| {
            // Nobody would be looking at what is made.
            sealed.push(self.seal_space(lab));
            // Nor does what is paid, or what there is little of, stay on without anyone.
            let is_scarce = self.provider_of(lab).is_ok_and(Provider::is_scarce);
            let is_saved = saves || lab.exam.is_some() || is_scarce;
            if !is_saved {
                self.hold(lab);
            }
            is_saved
        });
        // Where the devices are is the last one, because until then they are in it.
        labs.sort_by_key(Lab::is_simulator);
        let save = |lab: &Lab| match lab.is_simulator() {
            true => self.halt(lab),
            false => self.save_machines(lab),
        };
        let saved: Vec<_> = labs.iter().map(save).collect();
        saved.into_iter().chain(sealed).collect()
    }

    /// Whether something that was halfway has not been deleted.
    pub fn is_anything_left(&self) -> bool {
        let labs = lab::all(&self.paths);
        labs.is_ok_and(|labs| labs.iter().any(|lab| !lab.complete))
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
        if !self.paths.images.join(id).is_dir() {
            let (base, environment) = images::origin(&self.paths, id)?;
            if let Ok(provider) = self.environments.get(&environment) {
                provider.forget(&base)?;
            }
        }
        images::remove(&self.paths, id)?;
        self.events.changed("labs");
        Ok(())
    }

    fn images_in_use(&self) -> Result<Vec<String>> {
        let labs = lab::all(&self.paths)?;
        let used = labs.iter().flat_map(|lab| {
            // One that comes from what was kept does not need the images.
            let images = lab.content["images"].as_object();
            let images = images.filter(|_| lab.kept.is_none()).into_iter().flatten();
            let images = images.filter_map(|(_, image)| {
                let source = images::source_for(image, self.provider_of(lab).ok()?)?;
                Some(images::id(source, &lab.environment))
            });
            images.chain(lab.kept.clone())
        });
        Ok(used.collect())
    }

    /// Whether its machines or its account can cost money.
    pub(super) fn is_paid(&self, lab: &Lab) -> bool {
        let names = lab.cloud().into_iter().chain([lab.environment.clone()]);
        let mut providers = names.map(|name| self.environments.get(&name));
        providers.any(|provider| provider.is_ok_and(Provider::is_paid))
    }

    pub(super) fn provider_of(&self, lab: &Lab) -> Result<&dyn Provider> {
        self.environments.get(&lab.environment)
    }

    /// Everything that some labs have in their environments.
    pub(super) fn inventory(&self, labs: &[Lab]) -> Result<Inventory> {
        self.environments.list(&lab::environments(labs), &mark())
    }

    // Views.

    /// Everything about the labs of this computer.
    pub fn labs(&self) -> Result<Value> {
        let labs = lab::all(&self.paths)?;
        let found = match labs.iter().any(|lab| self.shows_machines(lab)) {
            true => self.inventory(&labs)?,
            false => Inventory::default(),
        };
        let used = self.images_in_use()?;
        let mut images = images::list_ready(&self.paths)?;
        for image in &mut images {
            image["used"] = json!(used.iter().any(|used| image["id"] == **used));
        }
        let views = labs.iter().map(|lab| self.lab_view(lab, &found));
        Ok(json!({ "labs": views.collect::<Vec<_>>(), "images": images }))
    }

    /// Whether it matters how its machines are. While it is made or deleted, only that is shown, and
    /// asking would wait for what the environment is doing.
    fn shows_machines(&self, lab: &Lab) -> bool {
        lab.complete || !self.is_reserved(&lab.place())
    }

    pub(super) fn lab_view(&self, lab: &Lab, found: &Inventory) -> Value {
        let find = |name: &str| found.machines.iter().find(|machine| machine.name == name);
        let place = lab.place();
        let folder = lab.folder(&self.paths);
        let provider = self.provider_of(lab).ok();
        let is_silent = found.silent.iter().any(|name| *name == lab.environment);
        let absent = if is_silent { "silent" } else { "missing" };
        let consoles = lab.consoles();
        let machines = lab.machines.iter().map(|machine| {
            let found = find(&machine.name);
            let image = seed::declared(lab, machine)["image"].as_str();
            let is_over = lab.exam.is_some() && lab.current.is_none();
            let has_console = machine.is_empty || consoles.contains(&machine.id);
            let screen = provider.filter(|_| machine.is_empty);
            let screen = screen.and_then(|provider| provider.screen(&machine.name));
            let console = has_console.then(|| {
                if let Some(screen) = screen {
                    return screen;
                }
                let root = self.paths.root();
                console::command(&package::program(), root, &lab.environment, &machine.name)
            });
            let hidden = is_over
                || has_console
                || super::seed::declared(lab, machine)["learner-access"] == false;
            let own = provider.and_then(|provider| provider.access(&machine.name));
            let command = match super::guest::is_device(lab, machine) {
                // Nobody can enter in it by the network until the learner configures it.
                true => {
                    let root = self.paths.root();
                    console::command(&package::program(), root, &lab.environment, &machine.name)
                }
                false => own.unwrap_or_else(|| {
                    format!("ssh -F \"{}\" {}", folder.join("ssh").display(), machine.id)
                }),
            };
            // Some do not say it of what they decide on their own.
            let memory = found.map(|found| found.memory_mib).filter(|size| *size > 0);
            // Nobody has given an address to an empty one yet, and whoever does needs to know its cards.
            let address = |card: &Card| match machine.is_empty {
                true => json!(written_hardware(&card.hardware)),
                false => json!(card.host()),
            };
            let addresses = machine.cards.iter();
            let addresses = addresses.map(|card| (card.network.clone(), address(card)));
            json!({
                "id": machine.id,
                "empty": machine.is_empty,
                "system": lab.content["images"][image.unwrap_or_default()]["os"],
                "power": found.map_or(absent, |found| found.power.name()),
                "memory-mib": memory.unwrap_or(machine.memory_mib),
                "processors": machine.processors,
                "user": machine.learner,
                "addresses": addresses.collect::<serde_json::Map<_, _>>(),
                "internet": machine.internet.is_some(),
                "access": if hidden { Value::Null } else { json!(command) },
                "password": if hidden { &None } else { &machine.password },
                "screen": !hidden && provider.is_some_and(|provider| windows::has_screen(lab, machine, provider)),
                "pages": if hidden { json!([]) } else { pages::of(lab, machine) },
                "console": console,
            })
        });
        let mut networks = lab.content["lab"]["networks"].clone();
        fill_with(&mut networks, &lab.lookup(&lab.values_for(None)));
        let title = |id: &str| lab.exercise(id)["title"].clone();
        let points = lab
            .points
            .iter()
            .rev()
            .filter(|point| point.title.is_some() && !point.pending);
        let mut view = self.operation(&place, found);
        for (name, value) in [
            ("id", json!(lab.id)),
            ("certification", json!(lab.certification)),
            ("certification-title", json!(lab.title)),
            ("title", lab.content["scenario"]["title"].clone()),
            ("exam", json!(lab.exam.as_ref().map(|sitting| sitting.attempt))),
            ("version", json!(lab.version)),
            ("created", json!(lab.created)),
            ("expires", json!(expiry(lab))),
            ("complete", json!(lab.complete)),
            ("machines", machines.collect()),
            ("networks", json!(networks)),
            ("size", json!(lab.size(&self.paths))),
            ("cost", json!(lab.cost)),
            ("space", self.space_view(lab)),
            ("account", json!(lab.cloud())),
            ("environment", json!(lab.environment)),
            ("simulator", json!(lab.is_simulator())),
            ("elsewhere", json!(self.is_elsewhere(lab))),
            (
                "remote",
                json!(provider.is_some_and(|provider| provider.is_remote())),
            ),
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
        let problems = support::problems(resolved, declared, &self.environments);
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
        let download = self.missing_download(resolved, std::iter::once(declared_lab));
        let own_attempt = lab.as_ref().and_then(|lab| lab.current.as_ref());
        let own_attempt = own_attempt.filter(|current| current.exercise == id);
        // It can have the answers of what an exam that is open asks.
        let own_attempt = own_attempt
            .filter(|current| exam::refuse_practice(&self.store, current.attempt).is_ok());
        let attempt =
            own_attempt.and_then(|current| exercise::view(&self.store, current.attempt).ok());
        let place = place(key, scenario);
        let has_problem = self.lab_problems.lock().unwrap().contains_key(&place);
        let shows_machines = lab.as_ref().is_some_and(|lab| self.shows_machines(lab));
        let inventory = match shows_machines || has_problem {
            true => self.inventory(&lab::all(&self.paths)?)?,
            false => Inventory::default(),
        };
        let next = lab.as_ref().and_then(|lab| next_exercise(lab, id));
        let preferred = &self.settings()?["environment"];
        let place_of_lab = self.environments.in_order(resolved, declared, preferred);
        let place_of_lab = place_of_lab.first().filter(|first| first.is_remote());
        let mut view = self.operation(&place, &inventory);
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
            // Only if it is another computer, which is where the learner would not expect it.
            ("environment", json!(place_of_lab.map(|first| first.name()))),
            ("account", json!(lab::cloud(declared_lab))),
            ("plan", plan),
            (
                "next",
                json!(next.map(|id| json!({ "id": id, "title": title(id) }))),
            ),
            ("attempt", json!(attempt)),
            ("trial", self.trial(&content, id)),
        ] {
            view[name] = value;
        }
        Ok(view)
    }

    /// MiB of the images of some labs that are not in this computer yet.
    pub(super) fn missing_download<'a>(
        &self,
        resolved: &Value,
        labs: impl Iterator<Item = &'a Value>,
    ) -> u64 {
        let sources = labs.flat_map(|lab| {
            let machines = list(&lab["machines"]).iter();
            let images: Vec<_> = machines
                .filter_map(|machine| resolved["images"].get(machine["image"].as_str()?))
                .collect();
            // The first environment that can have all of them.
            let mut environments = self.environments.iter().map(|provider| {
                let sources = images.iter().map(|image| {
                    let source = images::source_for(image, provider)?;
                    Some((source, provider.name()))
                });
                sources.collect::<Option<Vec<_>>>()
            });
            environments.find_map(|sources| sources).unwrap_or_default()
        });
        let sources = sources.map(|(source, provider)| {
            let id = images::id(source, provider);
            (id, (source, provider))
        });
        let sources: BTreeMap<_, _> = sources.collect();
        sources
            .into_values()
            // One of the learner is already here.
            .filter(|(source, _)| source["kind"] != "own")
            .filter(|(source, provider)| images::ready(&self.paths, source, provider).is_none())
            .filter_map(|(source, _)| source["size-mib"].as_u64())
            .sum()
    }

    /// What is happening in a place, and what failed the last time.
    pub(super) fn operation(&self, place: &str, found: &Inventory) -> Value {
        let mut problem = json!(self.lab_problems.lock().unwrap().get(place));
        // In a cloud, those that are off go on taking what is free.
        if problem["error"] == Code::NotEnoughMemory.name() {
            problem["labs"] = self.labs_on(place, found);
        }
        json!({
            "place": place,
            "busy": self.is_reserved(place),
            "stage": self.stage(place),
            "problem": problem,
        })
    }

    /// The other labs that are on, with the memory that each one takes. The learner decides whether
    /// any of them can wait.
    fn labs_on(&self, place: &str, found: &Inventory) -> Value {
        let labs = lab::all(&self.paths).unwrap_or_default().into_iter();
        let others = labs.filter(|lab| lab.complete && lab.place() != place);
        let views = others.filter_map(|lab| {
            let names = lab.names();
            let machines = found.machines.iter();
            let on = machines.filter(|machine| {
                machine.power == Power::On && names.contains(&machine.name.as_str())
            });
            let memory: u64 = on.map(|machine| machine.memory_mib).sum();
            let view = json!({ "id": lab.id, "title": lab_title(&lab), "memory-mib": memory });
            (memory > 0).then_some(view)
        });
        views.collect()
    }
}

/// Does the same in some machines at once, and fails if one of them fails.
fn in_each<'a>(
    machines: impl IntoIterator<Item = &'a Machine>,
    work: impl Fn(&Machine) -> Result<()> + Sync,
) -> Result<()> {
    thread::scope(|scope| {
        let work = &work;
        let started = machines
            .into_iter()
            .map(|machine| scope.spawn(move || work(machine)));
        let started: Vec<_> = started.collect();
        let mut ended = started
            .into_iter()
            .map(|one| one.join().expect("it does not panic"));
        ended.try_for_each(|result| result)
    })
}

/// The exercise that goes after another one in its scenario, if the lab can go on with it.
fn next_exercise<'a>(lab: &'a Lab, id: &str) -> Option<&'a str> {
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

pub(super) fn reason(property: &str, found: &str) -> Value {
    json!({ "property": property, "expected": "", "found": found, "kind": property, "subject": null })
}

fn lab_title(lab: &Lab) -> String {
    let title = lab.content["scenario"]["title"].as_str();
    title.unwrap_or(&lab.scenario).to_string()
}

/// A reason, with the check that gives it.
fn explain(reason: checks::Reason, check: &Value) -> Value {
    let subject = ["path", "name", "port", "run", "script"];
    let subject = subject.iter().map(|name| &check[*name]);
    let mut subject = subject.filter(|value| !value.is_null());
    let mut reason = json!(reason);
    reason["kind"] = check["kind"].clone();
    reason["subject"] = json!(subject.next());
    reason
}

/// When the first system that has an end stops working. Those with Windows say it themselves.
fn expiry(lab: &Lab) -> Option<i64> {
    const DAY: i64 = 24 * 60 * 60;
    let images = lab.content["images"].as_object()?.values();
    let declared = images
        .filter(|image| !windows::is_system(image))
        .filter_map(|image| image["license"]["expires-days"].as_i64())
        .map(|days| lab.created + days * DAY);
    let said = lab.machines.iter().filter_map(|machine| machine.expires);
    declared.chain(said).min()
}
