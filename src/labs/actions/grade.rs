//! Grading an exercise: each check, in its machine, and what it says.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use standard::certification::list;

use super::power::PAUSE;
use crate::app::App;
use crate::engine::procedure::{Record, Usage};
use crate::engine::{checks, procedure};
use crate::error::{Code, Result};
use crate::labs::guest::{Guest, RECORD_LIMIT, is_device};
use crate::labs::lab::{Current, Lab, Machine};
use crate::labs::{Silent, Work, clean};
use crate::paths::now;
use crate::{exam, exercise};

/// What each machine knows of the programs that the learner has used.
pub(in crate::labs) type Records = BTreeMap<String, Record>;

/// What is known of the programs in the machines of an exercise.
struct Known {
    records: Records,
    /// Machines that did not record anything when the exercise began.
    unable: BTreeSet<String>,
}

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
            let answers = exercise::answers(&app.store, &current.attempt)?;
            let (result, points, maximum) = app.look(lab, &current.exercise, &answers, work)?;
            // Coming back from clean machines, it can already be going on in another attempt.
            let current = lab.current.clone().unwrap_or(current);
            let attempt = exercise::go_on(&app.store, lab, &current, &answers)?;
            exercise::save_result(&app.store, &attempt, &result, points, maximum)?;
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
        let exercise = lab.filled(id);
        let unable = match procedure::is_needed(&exercise) {
            true => self.without_record(lab, silent)?,
            false => BTreeSet::new(),
        };
        // It is of what the learner has done, so it is read before anything changes the machines.
        let records = self.records(lab, &procedure::programs(&exercise), |id| {
            silent.contains_key(id) || unable.contains(id)
        })?;
        let mut usage = Usage::default();
        for (machine, record) in &records {
            usage.add(machine, record);
        }
        let breaches = procedure::breaches(&exercise["tool-limits"], &usage);
        let known = Known { records, unable };
        let mut results = match clean::is_needed(&exercise) {
            true => self.in_clean(lab, id, silent, work, |lab, silent, failure| {
                self.check_all(lab, id, &exercise, restarts, silent, &known, failure, work)
            })?,
            false => self.check_all(lab, id, &exercise, restarts, silent, &known, None, work)?,
        };
        for (objective, reasons) in list(&exercise["objectives"]).iter().zip(&mut results) {
            // It does not say what was expected, because the learner can go on looking for it.
            if let (Some(reasons), Some(given)) =
                (reasons, checks::wrong_answer(objective, answers))
            {
                let is_blank = given.trim().is_empty();
                reasons.push(reason(
                    if is_blank { "unwritten" } else { "written" },
                    given,
                ));
            }
        }
        let achieved = |reasons: &Option<Vec<Value>>| reasons.as_ref().map(Vec::is_empty);
        let achieved: Vec<_> = results.iter().map(achieved).collect();
        let (mut points, maximum) = checks::score(&exercise, &achieved);
        // Nobody gains anything by leaving it unknown.
        if procedure::fails(&breaches) != Some(false) {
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
        known: &Known,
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
            // What the learner did was not recorded when the exercise began.
            let is_unknown = procedure::looks_in(objective, |id| known.unable.contains(id));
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
                None => Some(self.check_objective(lab, id, objective, &known.records, work)?),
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

    /// What the machines of a lab know of the use of some programs. Those of `skips` are not asked.
    pub(in crate::labs) fn records(
        &self,
        lab: &Lab,
        programs: &BTreeSet<String>,
        skips: impl Fn(&str) -> bool,
    ) -> Result<Records> {
        let folder = lab.folder(&self.paths);
        let question = json!({ "do": "procedure", "programs": programs, "timeout": RECORD_LIMIT });
        let is_asked = |machine: &&Machine| {
            !programs.is_empty() && !skips(&machine.id) && !is_device(lab, machine)
        };
        let ask = |machine: &Machine| {
            let guest = Guest::new(self.provider_of(lab)?, lab, machine, &folder);
            let record = match guest.insist(|| guest.ask(&question, &[])) {
                Ok(facts) => Record::deserialize(&facts)
                    .unwrap_or_else(|error| Record::unknown(error.to_string())),
                // Everything else can still be graded.
                Err(error) if guest.goes_on_after(&error) => Record::unknown(error.detail),
                Err(error) => return Err(error),
            };
            Ok((machine.id.clone(), record))
        };
        lab.systems().filter(is_asked).map(ask).collect()
    }

    /// Begins the record of some programs in every machine, or deletes it if there are none.
    pub(in crate::labs) fn record_procedure(
        &self,
        lab: &Lab,
        programs: &BTreeSet<String>,
    ) -> Result<()> {
        let folder = lab.folder(&self.paths);
        for machine in lab.systems() {
            Guest::new(self.provider_of(lab)?, lab, machine, &folder).record(programs)?;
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
        records: &Records,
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
            let unanswered = |found: String| {
                vec![checks::Reason {
                    property: "answer".into(),
                    expected: String::new(),
                    found,
                }]
            };
            let name_machines = |reason: &mut Value| {
                // With only one it is known.
                if lab.machines.len() > 1 {
                    reason["machine"] = check["machine"].clone();
                    reason["from"] = check["from"].clone();
                }
            };
            let reasons = loop {
                work.check()?;
                if check["kind"] == "procedure" {
                    // It has already been read, and it does not change.
                    let record = records.get(&machine.id);
                    break record.map_or_else(
                        || unanswered(String::new()),
                        |record| procedure::judge(check, record),
                    );
                }
                let facts = guest.insist(|| match check["kind"].as_str() {
                    Some("command" | "script") => guest.run(check, &values, &[]),
                    _ => guest.ask(&question, &[]),
                });
                let reasons = match facts {
                    Ok(facts) => checks::judge(check, &facts),
                    // Nothing else can be looked at in it, and it is something of the learner.
                    Err(error) if error.code == Code::Locked => {
                        let mut reason = reason("locked", "");
                        name_machines(&mut reason);
                        wrong.push(reason);
                        return Ok(wrong);
                    }
                    // It cannot say it, such as with a user that does not exist or a file that never ends.
                    Err(error) if guest.goes_on_after(&error) => unanswered(error.detail),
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
    let mut subject = subject.iter().map(|name| &check[*name]);
    let subject = subject.find(|value| !value.is_null());
    // The same port can be open with one protocol and closed with the other.
    let is_udp = check["protocol"] == "udp";
    let mut reason = json!(reason);
    reason["kind"] = check["kind"].clone();
    reason["subject"] = match subject {
        Some(port) if is_udp => json!(format!("{}/udp", checks::plain(port))),
        subject => json!(subject),
    };
    reason
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_tells_a_port_of_udp_from_the_same_one_of_tcp() {
        let subject = |check: Value| {
            let mut check = check;
            check["kind"] = json!("port");
            check["open"] = json!(true);
            let reason = checks::judge(&check, &json!({ "open": false })).pop();
            explain(reason.unwrap(), &check)["subject"].clone()
        };
        assert_eq!(subject(json!({ "port": 53, "protocol": "tcp" })), 53);
        assert_eq!(
            subject(json!({ "port": "53", "protocol": "udp" })),
            "53/udp"
        );
    }
}
