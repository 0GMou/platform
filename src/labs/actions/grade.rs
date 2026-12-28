//! Grading an exercise: each check, in its machine, and what it says.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use standard::certification::list;

use super::power::PAUSE;
use crate::app::App;
use crate::engine::procedure::Usage;
use crate::engine::{checks, procedure};
use crate::error::{Code, Result};
use crate::labs::guest::{Guest, is_device, is_mute};
use crate::labs::lab::{Current, Lab, Machine};
use crate::labs::{Silent, Work, clean};
use crate::paths::now;
use crate::{exam, exercise};

impl App {
    /// Grades the current exercise by how the machines are now.
    pub fn grade(self: &Arc<Self>, id: &str) -> Result<()> {
        self.refuse_exams(id)?;
        exam::refuse_open(&self.store, Some(&self.lab(id)?.certification))?;
        self.operate_lab("grade", id, |app, lab, work| {
            app.refuse_halfway(lab, work)?;
            let current = lab.current.clone().ok_or(Code::NotFound)?;
            app.turn_on(lab, work)?;
            let _held = app.hold_consoles(lab)?;
            let answers = exercise::answers(&app.store, current.attempt)?;
            let (result, points, maximum) = app.look(lab, &current.exercise, &answers, work)?;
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

    /// Grades an exercise outside an exam, and restarts its machines first if it asks for that. `answers`
    /// are what the learner has written in its objectives.
    pub(in crate::labs) fn look(
        &self,
        lab: &mut Lab,
        id: &str,
        answers: &Value,
        work: &Work,
    ) -> Result<(Value, f64, f64)> {
        let exercise = lab.exercise(id).clone();
        // They are restarted before asking them anything, because they can be in any moment of their
        // start.
        let has_console = !list(&exercise["console"]).is_empty();
        let restarts = exercise["reboot"] == true && !has_console;
        let mut silent = match has_console {
            true => self.restart_machines(lab, work)?,
            false => Silent::new(),
        };
        self.examine(lab, id, answers, restarts, &mut silent, work)
    }

    /// Grades an exercise by how the machines are now: what each objective gives, the points and the
    /// most that they could be. `restarts` says whether they are restarted first. `silent` are the
    /// machines that do not answer, and why.
    pub(in crate::labs) fn examine(
        &self,
        lab: &mut Lab,
        id: &str,
        answers: &Value,
        restarts: bool,
        silent: &mut Silent,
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
        let mut results = match clean::is_needed(&exercise) {
            true => self.in_clean(lab, id, silent, work, |lab, silent, failure| {
                self.check_all(lab, id, &exercise, restarts, silent, &unable, failure, work)
            })?,
            false => self.check_all(lab, id, &exercise, restarts, silent, &unable, None, work)?,
        };
        for (objective, reasons) in list(&exercise["objectives"]).iter().zip(&mut results) {
            // It does not say what was expected, because the learner can go on looking for it.
            if let (Some(reasons), Some(given)) =
                (reasons, checks::wrong_answer(objective, answers))
            {
                reasons.push(reason("written", given));
            }
        }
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
        // An exam may not say how it goes, and the learner can read this.
        if lab.exam.is_none() {
            work.log(&format!("{id}: {points} / {maximum}"));
        }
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
        silent: &mut Silent,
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
                .find_map(|machine| silent.get_key_value(machine.as_str()?));
            // What the learner did was not recorded when the exercise began, or nobody can ask it.
            let is_unknown = list(&objective["checks"]).iter().any(|check| {
                let machine = check["machine"].as_str().unwrap_or_default();
                let asked = lab.machine(checks::asked(check));
                (check["kind"] == "procedure" && unable.contains(machine))
                    || asked.is_ok_and(|asked| is_mute(lab, asked))
            });
            let result = match lost {
                _ if is_unknown || !checks::is_supported(objective) => None,
                _ if failure.is_some() => Some(failure.clone().into_iter().collect()),
                Some((machine, error)) => {
                    // What the environment says of it is for the activity, and not for the learner.
                    work.log(&error.to_string());
                    let mut reason = match error.code {
                        Code::Locked => reason("locked", ""),
                        _ => reason("reboot", ""),
                    };
                    if lab.machines.len() > 1 {
                        reason["machine"] = json!(machine);
                    }
                    Some(vec![reason])
                }
                None => Some(self.check_objective(lab, id, objective, work)?),
            };
            results.push(result);
        }
        Ok(results)
    }

    /// Machines of a lab made by a version that did not record the programs.
    fn without_record(&self, lab: &Lab, silent: &Silent) -> Result<BTreeSet<String>> {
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
    pub(in crate::labs) fn usage(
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
    pub(in crate::labs) fn record_procedure(&self, lab: &Lab, on: bool) -> Result<()> {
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
            let guest = Guest::new(self.provider_of(lab)?, lab, machine, &folder).during(work);
            let limit = Duration::from_secs(check["retry-seconds"].as_u64().unwrap_or(0));
            let start = Instant::now();
            let name_machines = |reason: &mut Value| {
                // With only one it is known.
                if lab.machines.len() > 1 {
                    reason["machine"] = check["machine"].clone();
                    reason["from"] = check["from"].clone();
                }
            };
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
                    // Nothing else can be looked at in it, and it is something of the learner.
                    Err(error) if error.code == Code::Locked => {
                        let mut reason = reason("locked", "");
                        name_machines(&mut reason);
                        wrong.push(reason);
                        return Ok(wrong);
                    }
                    Err(error) => return Err(error),
                };
                if reasons.is_empty() || start.elapsed() >= limit {
                    break reasons;
                }
                thread::sleep(PAUSE);
            };
            wrong.extend(reasons.into_iter().map(|reason| {
                let mut reason = explain(reason, check);
                name_machines(&mut reason);
                reason
            }));
        }
        Ok(wrong)
    }
}

pub(in crate::labs) fn reason(property: &str, found: &str) -> Value {
    json!({ "property": property, "expected": "", "found": found, "kind": property, "subject": null })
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
