//! Handing in an exam and grading it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use serde_json::Value;

use super::clock::TICK;
use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::exam::{self, Attempt, Graded, Phase};
use crate::exercise;
use crate::labs::guest::{Guest, is_forgetful};
use crate::labs::lab::Lab;
use crate::labs::{Silent, Work, seed};

impl App {
    /// Ends the time and grades. It can be asked again if the grading failed.
    pub fn hand_in(self: &Arc<Self>, id: i64) -> Result<()> {
        self.end_time(id, |_| Ok(()))
    }

    /// The same, if the attempt passes a check.
    pub(super) fn end_time(
        self: &Arc<Self>,
        id: i64,
        check: impl FnOnce(&Attempt) -> Result<()>,
    ) -> Result<()> {
        exam::change(&self.store, id, |attempt| {
            check(attempt)?;
            match attempt.hand_in() {
                true => Ok(()),
                false if attempt.state.phase == Phase::Grading => Ok(()),
                false => Err(Error::new(Code::InvalidRequest, id)),
            }
        })?;
        self.restore_internet();
        self.events.changed("exam");
        let attempt = exam::read(&self.store, id)?;
        if self.exam_labs(id)?.is_empty() {
            return self.finish_exam(id, &BTreeSet::new());
        }
        // Something could be happening in the lab, such as going to another exercise.
        let app = self.clone();
        thread::spawn(move || {
            while !app.closing.load(Ordering::Relaxed) {
                // It could have been asked twice.
                let clock = exam::clock(&app.store, id);
                if !clock
                    .is_ok_and(|clock| clock.is_some_and(|clock| clock.phase == Phase::Grading))
                {
                    return;
                }
                let asked = app.operate_exam("exam-grade", &attempt, move |app, work| {
                    app.grade_exam(id, work)
                });
                if !asked.is_err_and(|error| error.code == Code::Busy) {
                    return;
                }
                thread::sleep(TICK);
            }
        });
        Ok(())
    }

    /// Ends an exam whose machines cannot be graded, because they are broken or gone. What was graded
    /// before stays, with the answers to the questions.
    pub fn give_up_grading(self: &Arc<Self>, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        if attempt.state.phase != Phase::Grading {
            return Err(Error::new(Code::InvalidRequest, id));
        }
        self.operate_exam("exam-give-up", &attempt, move |app, work| {
            let attempt = exam::read(&app.store, id)?;
            // One that was never opened is blank, unless something was done in its machines from another.
            let is_shared = attempt.content["shared-machines"] == true;
            let ungraded = exam::exercises(&attempt.content)
                .map(|(position, _)| position)
                .filter(|position| is_shared || attempt.state.visited.contains(position));
            app.finish_exam(id, &ungraded.collect())?;
            app.destroy_exam_labs(id, work)
        })
    }

    fn finish_exam(&self, id: i64, ungraded: &BTreeSet<usize>) -> Result<()> {
        exam::change(&self.store, id, |attempt| {
            // It could have been asked twice.
            if attempt.state.phase == Phase::Grading {
                attempt.finish(ungraded);
            }
            Ok(())
        })?;
        self.save_copy();
        for what in ["exam", "library"] {
            self.events.changed(what);
        }
        Ok(())
    }

    /// Freezes the labs, takes the learner out of them and grades each exercise as it was left. What
    /// is already graded stays, so it can go on where it stopped.
    fn grade_exam(&self, id: i64, work: &Work) -> Result<()> {
        // If it goes on after stopping halfway, whoever was in the machines was the grading.
        if !exam::read(&self.store, id)?.state.frozen {
            self.leave_task(id, None, true, work)?;
            exam::change(&self.store, id, |attempt| {
                attempt.state.frozen = true;
                Ok(())
            })?;
        }
        let attempt = exam::read(&self.store, id)?;
        let reboot = attempt.content["reboot"] == true;
        let limits = &attempt.content["tool-limits"];
        let positions: BTreeMap<&str, usize> = exam::exercises(&attempt.content)
            .map(|(position, id)| (id, position))
            .collect();
        for mut lab in self.exam_labs(id)? {
            let is_shared = lab.sitting()?.shared;
            let restarts = |lab: &Lab, id: &str| reboot || exercise::restarts(lab.exercise(id));
            let mut tasks = lab.sitting()?.tasks.clone();
            if is_shared {
                // Graded in the same machines, which are restarted once, when it is needed.
                tasks.sort_by_key(|task| restarts(&lab, &task.exercise));
            }
            // The machines that do not answer, and whether they have been restarted.
            let mut held = Vec::new();
            let mut woken: Option<(Silent, bool)> = None;
            for task in tasks {
                let position = positions[task.exercise.as_str()];
                // One without an end was never opened.
                let Some(end) = &task.end else { continue };
                if attempt.state.results.contains_key(&position) {
                    continue;
                }
                let has_to_restart = restarts(&lab, &task.exercise);
                let (mut silent, is_restarted) = match woken.take().filter(|_| is_shared) {
                    // Those that keep no memory only restart by going back to what was saved in them.
                    Some((_, false)) if has_to_restart && self.is_forgetful(&lab)? => {
                        self.stop_machines(&lab)?;
                        self.give_saved(&lab, end)?;
                        (self.wake(&lab, work)?, true)
                    }
                    Some(woken) => woken,
                    None => {
                        self.go_to_task(&mut lab, &task, end, work)?;
                        let is_new = has_to_restart && self.is_forgetful(&lab)?;
                        if is_new {
                            self.give_saved(&lab, end)?;
                        }
                        // Those of the task before, which can be the same.
                        held.clear();
                        held = self.hold_consoles(&lab)?;
                        work.stage("start");
                        // Those of a console can be in any moment of their start.
                        let has_consoles = !lab.consoles().is_empty();
                        let silent = match has_consoles && !is_new {
                            true => {
                                self.start_machines(&lab, work)?;
                                self.restart_machines(&lab, work)?
                            }
                            false => self.wake(&lab, work)?,
                        };
                        self.close_access(&lab, work);
                        let point = lab.points.iter().find(|point| point.id == *end);
                        let locked = point.into_iter().flat_map(|point| &point.locked);
                        let locked = locked.map(|id| (id.clone(), Error::new(Code::Locked, id)));
                        let silent = silent.into_iter().chain(locked).collect();
                        (silent, is_new || has_consoles)
                    }
                };
                let usage = self.usage(&lab, limits, |id| silent.contains_key(id))?;
                let restarts = has_to_restart && !is_restarted;
                let answers = attempt.state.answers.get(&position).unwrap_or(&Value::Null);
                let (result, points, maximum) = self.examine(
                    &mut lab,
                    &task.exercise,
                    answers,
                    restarts,
                    &mut silent,
                    work,
                )?;
                woken = Some((silent, is_restarted || restarts));
                let graded = Graded {
                    result,
                    points,
                    maximum,
                };
                exam::change(&self.store, id, |attempt| {
                    attempt.state.results.insert(position, graded);
                    for (program, machines) in usage {
                        // The same machine in another scenario is another machine.
                        let machines = machines
                            .into_iter()
                            .map(|machine| format!("{}/{machine}", lab.scenario));
                        let used = attempt.state.usage.entry(program).or_default();
                        used.extend(machines);
                    }
                    Ok(())
                })?;
            }
            drop(held);
            self.destroy_exam_lab(&lab, work);
        }
        self.finish_exam(id, &BTreeSet::new())
    }

    /// Whether the machines of a lab always start again as new, with what their consoles said.
    fn is_forgetful(&self, lab: &Lab) -> Result<bool> {
        let provider = self.provider_of(lab)?;
        let mut machines = lab.machines.iter();
        Ok(machines.all(|machine| is_forgetful(provider, lab, machine)))
    }

    /// Leaves machines that are off as if their power had been cut when that point was made.
    fn give_saved(&self, lab: &Lab, point: &str) -> Result<()> {
        let provider = self.provider_of(lab)?;
        let mut machines = lab.machines.iter();
        machines.try_for_each(|machine| provider.give_saved(&machine.name, point))
    }

    /// The learner has nothing more to do in the machines.
    pub(in crate::labs) fn close_access(&self, lab: &Lab, work: &Work) {
        let folder = lab.folder(&self.paths);
        let Ok(provider) = self.provider_of(lab) else {
            return;
        };
        for machine in lab.systems() {
            if seed::declared(lab, machine)["learner-access"] == false {
                continue;
            }
            let guest = Guest::new(provider, lab, machine, &folder);
            // If the learner has broken this, the sessions have ended anyway when going back.
            if let Err(error) = guest.close_access() {
                work.log(&error.to_string());
            }
        }
    }
}
