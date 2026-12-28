//! Checking what the learner has made in machines that are as the exercise gave them.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::actions::grade::reason;
use super::guest::Guest;
use super::lab::{Lab, Machine};
use super::{Silent, Work};
use crate::app::App;
use crate::error::{Code, Error, Result};

/// Whether an exercise is checked in another way than as the learner leaves it.
pub fn is_needed(exercise: &Value) -> bool {
    ["clean", "apply"]
        .iter()
        .any(|key| !list(&exercise[*key]).is_empty())
}

/// The machines that an exercise asks to be as it gave them.
fn clean_machines<'a>(lab: &'a Lab, id: &str) -> impl Iterator<Item = &'a Machine> {
    let clean = &lab.exercise(id)["clean"];
    let is_clean = |machine: &&Machine| strings(clean).any(|id| id == machine.id);
    lab.machines.iter().filter(is_clean)
}

impl App {
    /// Does some work with the machines of an exercise as they have to be checked, and gives them back to
    /// the learner. The work receives what could not be applied. `silent` are the machines that do not
    /// answer, before and after.
    ///
    /// Where going back stops what is running, only the clean machines do it, because it has already
    /// stopped in them. What is applied in the others stays.
    pub(super) fn in_clean<T>(
        &self,
        lab: &mut Lab,
        id: &str,
        silent: &mut Silent,
        work: &Work,
        check: impl FnOnce(&Lab, &mut Silent, Option<Value>) -> Result<T>,
    ) -> Result<T> {
        let start = lab.current.as_ref().map(|current| current.start.clone());
        let start = start.ok_or_else(|| Error::new(Code::NotFound, id))?;
        let clean = clean_machines(lab, id).map(|machine| machine.name.clone());
        let clean: Vec<_> = clean.collect();
        let left = match self.provider_of(lab)?.keeps_work() {
            true => Some(self.add_lab_point(lab, None, work)?),
            false if clean.is_empty() => None,
            false => Some(self.add_point_of(lab, &clean, None, false, work)?),
        };
        if left.is_some() {
            lab.unsettled = left.clone();
            lab.save(&self.paths)?;
        }
        let mut found = silent.clone();
        let result = self
            .make_clean(lab, id, &start, &mut found, work)
            .and_then(|failure| check(lab, &mut found, failure));
        let Some(left) = left else {
            *silent = found;
            return result;
        };
        work.stage("restore");
        let work = &work.undoing();
        // In an exam, each exercise goes back to its own point.
        let goes_on = lab.exam.as_ref().is_none_or(|sitting| sitting.shared);
        let restored = self.go_back(lab, &left).and_then(|()| {
            if goes_on {
                *silent = self.wake(lab, work)?;
            }
            self.tidy_points(lab)
        });
        // What did not end well before says more than what came after.
        let result = result?;
        restored.map(|()| result)
    }

    /// Takes the clean machines to the beginning, and applies what the learner has made. Returns why it
    /// could not be applied, if it could not.
    fn make_clean(
        &self,
        lab: &Lab,
        id: &str,
        start: &str,
        silent: &mut Silent,
        work: &Work,
    ) -> Result<Option<Value>> {
        let exercise = lab.exercise(id).clone();
        let machines: Vec<_> = clean_machines(lab, id).collect();
        let provider = self.provider_of(lab)?;
        if !machines.is_empty() {
            work.stage("restore");
            let names: Vec<_> = machines.iter().map(|one| one.name.as_str()).collect();
            provider.restore_point(&names, start)?;
            *silent = self.wake(lab, work)?;
            let folder = lab.folder(&self.paths);
            for machine in machines {
                if !provider.keeps_clock() && !silent.contains_key(&machine.id) {
                    let _ = Guest::new(provider, lab, machine, &folder).set_clock();
                }
            }
            if lab.exam.is_none() {
                // The point is from before what the exercise prepares. That of an exam is from after.
                let clean: BTreeSet<_> = strings(&exercise["clean"]).collect();
                let steps = list(&exercise["prepare"]).iter();
                let steps: Vec<_> = steps
                    .filter(|step| step["machine"].as_str().is_none_or(|id| clean.contains(id)))
                    .collect();
                self.run_steps(lab, &json!(steps), Some(id), work)?;
            } else {
                self.close_access(lab, work);
            }
        }
        work.stage("apply");
        match self.run_steps(lab, &exercise["apply"], Some(id), work) {
            // It is something of the learner, so it is a result.
            Err(error) if error.code == Code::Locked => Ok(Some(reason("locked", ""))),
            Err(error) if [Code::StepFailed, Code::NoAnswer].contains(&error.code) => {
                // In an exam, the learner cannot know yet that it has not gone well.
                if lab.exam.is_none() {
                    work.log(&error.to_string());
                }
                Ok(Some(refusal(&error, |said| work.task.cover(said))))
            }
            result => result.map(|()| None),
        }
    }
}

/// Why something could not be applied. The command is of the author, so it is not said.
fn refusal(error: &Error, cover: impl Fn(&str) -> String) -> Value {
    let Some(place) = error.facts["said-from"].as_u64() else {
        // It has not even run.
        return reason("apply-answer", &cover(&error.detail));
    };
    let said = error.detail.get(place as usize..).unwrap_or_default();
    let said = ending(&cover(said));
    let code = &error.facts["code"];
    let (property, expected, found) = match code.is_null() {
        true => ("apply-late", &error.facts["timeout-seconds"], said),
        false if said.is_empty() => ("apply-silent", &json!(0), code.to_string()),
        false => return reason("apply", &said),
    };
    let mut refusal = reason(property, &found);
    refusal["expected"] = json!(expected.to_string());
    refusal
}

/// The last lines of what a step has said, which is where what is wrong usually is.
fn ending(said: &str) -> String {
    const LINES: usize = 3;
    // PowerShell ends its errors with where they were, after what they are.
    let is_place = |line: &str| line.trim_start().starts_with("+ ");
    let lines = said.lines().filter(|line| !line.trim().is_empty());
    let lines: Vec<_> = lines.filter(|line| !is_place(line)).collect();
    let end = lines[lines.len().saturating_sub(LINES)..].join("\n");
    end.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How a step ends, with what it has said, and what the page tells of it.
    fn told(code: Option<i64>, said: &str) -> (String, String, String) {
        let command = "beacon: cd /srv\ntool --secret: exit code 1";
        let facts = json!({ "code": code, "said-from": command.len(), "timeout-seconds": 30 });
        let error = Error::new(Code::StepFailed, format!("{command}\n{said}")).with(facts);
        let refusal = refusal(&error, |said| said.replace("key", "•••"));
        let text = |name: &str| refusal[name].as_str().unwrap().to_string();
        (text("property"), text("expected"), text("found"))
    }

    fn all(property: &str, expected: &str, found: &str) -> (String, String, String) {
        (property.into(), expected.into(), found.into())
    }

    #[test]
    fn what_cannot_be_applied_says_its_end_and_not_the_command_of_the_author() {
        let trace = "Traceback (most recent call last):\n  File \"tool\", line 9\n    run()\n\nNameError: name 'key'";
        let end = "File \"tool\", line 9\n    run()\nNameError: name '•••'";
        assert_eq!(told(Some(1), trace), all("apply", "", end));
        // Without anything to read, the page says in its language how it ended.
        assert_eq!(told(Some(6), "\n"), all("apply-silent", "0", "6"));
        assert_eq!(told(None, ""), all("apply-late", "30", ""));
        assert_eq!(told(None, "half\n"), all("apply-late", "30", "half"));
    }

    #[test]
    fn what_powershell_adds_to_an_error_does_not_hide_it() {
        let error = "tool : The term 'tool' is not recognized.\n\
                     At C:\\Windows\\Temp\\1\\script.ps1:1 char:1\n\
                     + tool -Name x\n\
                     + ~~~~\n    \
                         + CategoryInfo          : ObjectNotFound: (tool:String) [], Exception\n    \
                         + FullyQualifiedErrorId : CommandNotFoundException\n";
        let (_, _, found) = told(Some(1), error);
        assert!(found.starts_with("tool : The term"), "{found}");
        assert!(!found.contains("CategoryInfo"), "{found}");
    }

    #[test]
    fn a_machine_that_cannot_apply_it_says_it_apart() {
        let error = Error::new(Code::NoAnswer, "beacon: it is mute");
        let refusal = refusal(&error, str::to_string);
        assert_eq!(refusal["property"], "apply-answer");
        assert_eq!(refusal["found"], "beacon: it is mute");
    }
}
