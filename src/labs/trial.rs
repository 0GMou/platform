//! Tries the exercises for whoever writes them: nobody should find one already done, and what solves it
//! has to achieve everything.

use std::path::Path;
use std::sync::Arc;
use std::{fs, io};

use serde_json::{Value, json};
use standard::certification::list;

use super::actions::open::Start;
use super::lab::{Lab, place};
use super::making::{complete_values, content_of, copy_folder};
use super::{Work, consent};
use crate::app::App;
use crate::author::is_own;
use crate::engine::checks;
use crate::error::{Code, Error, Result};
use crate::library::Content;
use crate::paths::{now, read};
use crate::{exam, exercise, install};

impl App {
    /// Prepares an exercise, solves it as it says and grades it before and after. The machines end as
    /// they were before it. `after` is one of those that can go before it, when they are several.
    pub fn try_exercise(
        self: &Arc<Self>,
        key: &str,
        id: &str,
        language: &str,
        after: Option<&str>,
    ) -> Result<()> {
        exam::refuse_open(&self.store, Some(key))?;
        let content = self.content(key, language)?;
        if !is_own(&content.installed) {
            return Err(Error::new(Code::InvalidRequest, key));
        }
        let declared = &content.resolved["exercises"][id];
        let scenario = declared["scenario"].as_str();
        let scenario = scenario.ok_or_else(|| Error::new(Code::NotFound, id))?;
        let (id, scenario) = (id.to_string(), scenario.to_string());
        let subject = declared["title"].as_str().unwrap_or(&id).to_string();
        let after = after.map(str::to_string);
        let start = Start {
            // Nothing of what goes before it can be there already in another way.
            is_new: after.is_some(),
            drawn: after.clone().map(|after| vec![after, id.clone()]),
            ..Start::default()
        };
        self.operate("exercise-test", place(key, &scenario), subject, {
            move |app, work| {
                app.prepare_exercise(&content, &scenario, &id, start, work)?;
                let lab = app.lab_of(&content.key, &scenario)?;
                let mut lab = lab.ok_or_else(|| Error::new(Code::NotFound, &id))?;
                let result = app.solve(&mut lab, &id, work);
                app.leave_exercise(&mut lab, &id, work)?;
                let mut result = result?;
                result["version"] = json!(content.installed.current);
                let mut trials = app.trials.lock().unwrap();
                trials.insert(trial_name(&content, &id, after.as_deref()), result);
                Ok(())
            }
        })
    }

    /// What the last trial of an exercise gave, if it is still the same one.
    pub fn trial(&self, content: &Content, id: &str, after: Option<&str>) -> Value {
        let trials = self.trials.lock().unwrap();
        let result = trials.get(&trial_name(content, id, after));
        let current = json!(content.installed.current);
        let result = result.filter(|result| result["version"] == current);
        result.cloned().unwrap_or_default()
    }

    /// Grades the current exercise before and after what solves it.
    fn solve(&self, lab: &mut Lab, id: &str, work: &Work) -> Result<Value> {
        let current = lab.current.clone().ok_or(Code::NotFound)?;
        let _held = self.hold_consoles(lab)?;
        let (before, ..) = self.look(lab, id, &Value::Null, work)?;
        let exercise = lab.exercise(id).clone();
        let filled = lab.filled(id);
        let mut objectives = list(&exercise["objectives"]).iter();
        // What only has to be found out needs no step to be solved.
        let is_written = objectives.all(|objective| list(&objective["checks"]).is_empty());
        let has_solution = is_written || !list(&exercise["solve"]).is_empty();
        let mut after = Value::Null;
        if has_solution {
            if !list(&exercise["console"]).is_empty() {
                // It cannot be solved from inside once it does not start.
                self.go_back(lab, &current.start)?;
                self.turn_on_anyway(lab, work)?;
                self.run_steps(lab, &exercise["prepare"], Some(id), work)?;
                lab.current = Some(current);
                lab.save(&self.paths)?;
            }
            work.stage("solve");
            self.run_steps(lab, &exercise["solve"], Some(id), work)?;
            let answers = checks::right_answers(&filled);
            after = self.look(lab, id, &answers, work)?.0;
        }
        Ok(judge(&filled, &before, &after, &lab.certification))
    }

    /// Gives a lab what its author has changed since it was made. Returns false if it is no longer of use,
    /// because something that its machines already have is another.
    pub(super) fn renew(
        &self,
        lab: &mut Lab,
        content: &Content,
        accepts_cost: bool,
    ) -> Result<bool> {
        if !is_own(&content.installed) {
            return Ok(true);
        }
        let known = content_of(&content.resolved, &lab.scenario);
        let folder = lab.folder(&self.paths);
        let version = install::folder(&self.paths, &content.key, &content.installed.current);
        let is_same = |path: String| known.pointer(&path) == lab.content.pointer(&path);
        let machines = ["/scenario", "/lab", "/images"].map(str::to_string);
        let done = lab.done.iter().map(|id| format!("/exercises/{id}"));
        if !machines.into_iter().chain(done).all(is_same) {
            return Ok(false);
        }
        for name in ["scripts", "files"] {
            if !holds(&folder.join(name), &version.join(name))? {
                return Ok(false);
            }
        }
        let mut new = lab.clone();
        let variables = &content.resolved["variables"];
        new.values = complete_values(variables, &known, lab.values.clone())?;
        new.content = known;
        if self.is_paid(&new) {
            let before = lab.offer.clone().unwrap_or_default();
            let provider = self.provider_of(lab)?;
            consent::accept(&mut new, provider, Some(&before), accepts_cost)?;
        }
        for name in ["scripts", "files"] {
            copy_folder(&version.join(name), &folder.join(name))?;
        }
        *lab = new;
        lab.language = content.language.clone();
        lab.version = content.installed.current.version.clone();
        lab.save(&self.paths)?;
        Ok(true)
    }
}

fn trial_name(content: &Content, id: &str, after: Option<&str>) -> String {
    format!("{}/{id}/{}", content.key, after.unwrap_or_default())
}

/// Whether all the files of a folder are the same in another one, which can have more. It fails if it cannot be
/// known now: the lab of its author would be deleted.
fn holds(old: &Path, new: &Path) -> io::Result<bool> {
    let entries = match fs::read_dir(old) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let (path, other) = (entry.path(), new.join(entry.file_name()));
        let is_same = match path.is_dir() {
            true => holds(&path, &other)?,
            false => match read(&other) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                other => read(&path)? == other?,
            },
        };
        if !is_same {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What the two gradings say of an exercise: `passed`, `failed`, or `unsolved` if it does not say how to
/// solve it.
fn judge(exercise: &Value, before: &Value, after: &Value, certification: &str) -> Value {
    let mut objectives = exercise::objectives_view(exercise, after, certification.into());
    let (mut fails, mut starts_done) = (false, true);
    let declared = list(&exercise["objectives"]);
    for (position, objective) in objectives.as_array_mut().into_iter().flatten().enumerate() {
        // What the learner uses is only known of the learner.
        let checks = list(&declared[position]["checks"]);
        if checks.iter().any(|check| check["kind"] == "procedure") {
            objective["supported"] = json!(false);
            objective["result"] = Value::Null;
            continue;
        }
        let was = &before["objectives"][position]["achieved"];
        objective["before"] = was.clone();
        starts_done &= was != false;
        fails |= objective["result"]["achieved"] == false;
    }
    let state = match after {
        _ if fails || starts_done => "failed",
        Value::Null => "unsolved",
        _ => "passed",
    };
    json!({
        "tested": now(),
        "state": state,
        "starts-done": starts_done,
        "objectives": objectives,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exercise_starts_undone_and_ends_done() {
        let exercise = json!({ "objectives": [
            { "title": "A", "checks": [{ "kind": "group" }] },
            { "title": "B", "checks": [{ "kind": "file" }] },
            { "title": "C", "checks": [{ "kind": "procedure" }] },
        ] });
        let graded = |results: [bool; 3]| {
            let results = results.map(|achieved| json!({ "achieved": achieved, "reasons": [] }));
            json!({ "objectives": results })
        };
        let state = |before, after: Option<[bool; 3]>| {
            let after = after.map_or(Value::Null, graded);
            judge(&exercise, &graded(before), &after, "")["state"].clone()
        };
        // Something that was already right can have to go on so.
        assert_eq!(
            state([true, false, false], Some([true, true, false])),
            "passed"
        );
        assert_eq!(state([false; 3], Some([true, false, true])), "failed");
        assert_eq!(state([true, true, false], Some([true; 3])), "failed");
        assert_eq!(state([false; 3], None), "unsolved");
        assert_eq!(state([true; 3], None), "failed");
    }
}
