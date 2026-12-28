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

impl App {
    /// Does some work with the machines of an exercise as they have to be checked, and gives them back to
    /// the learner. The work receives what could not be applied. `silent` are the machines that do not
    /// answer, before and after.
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
        let left = self.add_lab_point(lab, None, work)?;
        lab.unsettled = Some(left.clone());
        lab.save(&self.paths)?;
        let mut found = silent.clone();
        let result = self
            .make_clean(lab, id, &start, &mut found, work)
            .and_then(|failure| check(lab, &mut found, failure));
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
        let clean: BTreeSet<_> = strings(&exercise["clean"]).collect();
        let is_clean = |machine: &&Machine| clean.contains(machine.id.as_str());
        let machines: Vec<_> = lab.machines.iter().filter(is_clean).collect();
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
                let said = work.task.cover(&error.detail);
                Ok(Some(reason("apply", &ending(&said))))
            }
            result => result.map(|()| None),
        }
    }
}

/// The last lines of what a step has said, which is where what is wrong usually is. The command is of the
/// author, so it is not said.
fn ending(detail: &str) -> String {
    const LINES: usize = 3;
    let is_result = |line: &str| line.contains(": exit code ") || line.ends_with(": out of time");
    let Some(place) = detail.lines().position(is_result) else {
        return detail.to_string();
    };
    let said: Vec<_> = detail.lines().skip(place + 1).collect();
    let said: Vec<_> = said
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect();
    match said.is_empty() {
        true => detail.lines().nth(place).map_or_else(String::new, |line| {
            line.rsplit(": ").next().unwrap_or_default().to_string()
        }),
        false => said[said.len().saturating_sub(LINES)..].join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_be_applied_says_its_end_and_not_the_command_of_the_author() {
        let trace = "Traceback (most recent call last):\n  File \"tool\", line 9\n    run()\n\nNameError: name 'x'";
        let detail = format!("beacon: cd /srv\ntool --secret: exit code 1\n{trace}");
        let said = ending(&detail);
        assert_eq!(
            said,
            "  File \"tool\", line 9\n    run()\nNameError: name 'x'"
        );
        assert_eq!(ending("beacon: tool: exit code 6"), "exit code 6");
        assert_eq!(ending("beacon: tool: out of time\nhalf"), "half");
        assert_eq!(ending("beacon: it is mute"), "beacon: it is mute");
    }
}
