//! What an exam does when the application is closed and opened again.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::clock::HELD_LIMIT;
use crate::app::App;
use crate::error::Result;
use crate::exam::{self, Attempt, Phase};
use crate::labs::Work;
use crate::labs::lab::{self, Lab, exam_place};
use crate::labs::provider::Power;

impl App {
    /// Forgets the exams that were being prepared, or that have lost their labs. With the disk full nothing
    /// can be written, and the learner has to open the application to make room.
    pub(crate) fn recover_exams(&self) -> Result<()> {
        while let Some(open) = exam::open(&self.store)? {
            // Nothing could be done with one that is damaged.
            let attempt = exam::read(&self.store, open.id).ok();
            if let Some(attempt) = attempt
                && self.is_usable(&attempt)
            {
                if attempt.state.held.is_some() {
                    // It was killed while it got the machines ready. If it cannot be written now, the clock
                    // tries it again.
                    let _ = exam::change(&self.store, open.id, |attempt| {
                        attempt.let_go();
                        Ok(())
                    });
                }
                break;
            }
            // If this cannot be written either, the learner can still discard it.
            if exam::forget(&self.store, open.id).is_err() {
                break;
            }
        }
        // Those labs are deleted with everything that was left halfway.
        for lab in lab::all(&self.paths)? {
            // What is not known of one is not that it has ended.
            if lab.exam.is_some() && self.exam_of(&lab).is_ok_and(|exam| exam.is_none()) {
                let _ = self.leave_behind(&lab.id);
            }
        }
        Ok(())
    }

    fn is_usable(&self, attempt: &Attempt) -> bool {
        let has_exercises = exam::exercises(&attempt.content).next().is_some();
        // Those that cannot be read now are not lost.
        let has_labs = || {
            let labs = self.exam_labs(attempt.id);
            labs.map_or(true, |labs| labs.iter().any(|lab| lab.complete))
        };
        match attempt.state.phase {
            Phase::Preparing | Phase::Done => false,
            Phase::Grading => true,
            _ => !has_exercises || has_labs(),
        }
    }

    /// Goes on with the exam that was open. Its clock has not stopped meanwhile.
    pub fn go_on_with_exam(self: &Arc<Self>) -> Result<()> {
        let Some(open) = exam::open(&self.store)? else {
            return Ok(());
        };
        let attempt = exam::read(&self.store, open.id)?;
        let mut labs = self.known_exam_labs(open.id)?.into_iter();
        let is_halfway = labs.any(|lab| lab.unsettled.is_some());
        match attempt.state.phase {
            // Nobody enters in a machine that still has to go back.
            Phase::Running if is_halfway => {
                self.watch_exam(open.id);
                self.end_going_back(attempt);
                Ok(())
            }
            Phase::Running | Phase::Resting => {
                self.watch_exam(open.id);
                let app = self.clone();
                thread::spawn(move || {
                    let labs = app.known_exam_labs(open.id).unwrap_or_default();
                    let mut current = labs.iter().filter(|lab| lab.current.is_some());
                    // It was not on yet, or it was put away when the application was killed. The clock
                    // goes on, so the learner does not have to turn it on.
                    if attempt.state.phase == Phase::Running
                        && current.any(|lab| app.is_frozen(lab) || app.is_stopped(lab))
                    {
                        app.end_going_back(attempt);
                    }
                    app.let_in(open.id);
                });
                Ok(())
            }
            Phase::Grading => {
                self.grade_when_free(attempt);
                Ok(())
            }
            Phase::Paused => {
                let app = self.clone();
                thread::spawn(move || app.save_paused(attempt));
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Stops the machines of a paused exam that are still on, as when nobody closed the application before
    /// signing out.
    fn save_paused(self: &Arc<Self>, attempt: Attempt) {
        let id = attempt.id;
        let is_on = |lab: &Lab| {
            let found = self.inventory_of(lab);
            let mut machines = found.machines.iter();
            // One that was frozen for an operation also takes its memory.
            machines.any(|made| matches!(made.power, Power::On | Power::Moving))
        };
        let labs = self.known_exam_labs(id).unwrap_or_default();
        if labs.iter().any(is_on) {
            self.operate_when_free("exam-pause", attempt, move |app, work| {
                work.stage("stop");
                app.save_exam(id)
            });
        }
    }

    fn end_going_back(self: &Arc<Self>, attempt: Attempt) {
        let id = attempt.id;
        self.operate_when_free("exam-task", attempt, move |app, work| {
            exam::change(&app.store, id, Attempt::hold)?;
            app.events.changed("exam");
            app.and_clock(id, || app.settle_exam(id, work))
        });
    }

    /// Ends going back in the labs in which the application was killed meanwhile.
    fn settle_exam(&self, id: i64, work: &Work) -> Result<()> {
        work.stage("restore");
        for mut lab in self.exam_labs(id)? {
            self.settle_lab(&mut lab)?;
            if lab.current.is_some() {
                self.turn_on_anyway(&mut lab, work)?;
            }
        }
        Ok(())
    }

    /// Opens the machines of the current task, which stay held if the application was killed while it
    /// got them ready. One that was starting takes a while to answer.
    fn let_in(&self, id: i64) {
        let start = Instant::now();
        while !self.closing.load(Ordering::Relaxed) && start.elapsed() < HELD_LIMIT {
            let Ok(attempt) = exam::read(&self.store, id) else {
                return;
            };
            // Whatever the learner has asked for meanwhile opens them when it ends.
            let place = exam_place(&attempt.certification, &attempt.exam);
            if attempt.state.phase != Phase::Running || self.is_reserved(&place) {
                return;
            }
            let give = || {
                let labs = self.exam_labs(id)?;
                let Some(lab) = labs.iter().find(|lab| lab.current.is_some()) else {
                    return Ok(true);
                };
                self.give_access(lab, &self.machines_on(lab)?)
            };
            if give().is_ok_and(|is_done| is_done) {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
    }

    /// If the exam lets the clock stop, it does not go on with the application closed.
    pub(crate) fn pause_on_close(&self) -> Result<()> {
        self.restore_internet();
        if let Some(open) = exam::open(&self.store)? {
            // One that cannot stop refuses it, and it is only written that the time has got here.
            if exam::change(&self.store, open.id, Attempt::pause).is_err() {
                let _ = exam::change(&self.store, open.id, |_| Ok(()));
            }
        }
        Ok(())
    }
}
