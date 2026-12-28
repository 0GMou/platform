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
use crate::labs::lab::{self, exam_place};

impl App {
    /// Forgets the exams that were being prepared, or that have lost their labs.
    pub(crate) fn recover_exams(&self) -> Result<()> {
        while let Some(open) = exam::open(&self.store)? {
            let Ok(attempt) = exam::read(&self.store, open.id) else {
                // It is damaged, and nothing could be done with it.
                exam::forget(&self.store, open.id)?;
                continue;
            };
            let mut labs = self.exam_labs(open.id)?;
            labs.retain(|lab| lab.complete);
            let has_exercises = exam::exercises(&attempt.content).next().is_some();
            let is_usable = match attempt.state.phase {
                Phase::Preparing | Phase::Done => false,
                Phase::Grading => true,
                _ => !has_exercises || !labs.is_empty(),
            };
            if is_usable {
                // It was killed while it got the machines ready. Otherwise nothing is written: with the
                // disk full, the learner has to be able to open the application to make room.
                if attempt.state.held.is_some() {
                    exam::change(&self.store, open.id, |attempt| {
                        attempt.let_go();
                        Ok(())
                    })?;
                }
                break;
            }
            exam::forget(&self.store, open.id)?;
        }
        // Those labs are deleted with everything that was left halfway.
        for mut lab in lab::all(&self.paths)? {
            if let Some(sitting) = &lab.exam
                && lab.complete
                && exam::clock(&self.store, sitting.attempt)?.is_none()
            {
                lab.complete = false;
                lab.save(&self.paths)?;
            }
        }
        Ok(())
    }

    /// Goes on with the exam that was open. Its clock has not stopped meanwhile.
    pub fn go_on_with_exam(self: &Arc<Self>) -> Result<()> {
        let Some(open) = exam::open(&self.store)? else {
            return Ok(());
        };
        let attempt = exam::read(&self.store, open.id)?;
        let mut labs = self.exam_labs(open.id)?.into_iter();
        let is_halfway = labs.any(|lab| lab.unsettled.is_some());
        match attempt.state.phase {
            // Nobody enters in a machine that still has to go back.
            Phase::Running if is_halfway => {
                self.watch_exam(open.id);
                self.end_going_back(&attempt)
            }
            Phase::Running | Phase::Resting => {
                self.watch_exam(open.id);
                let app = self.clone();
                thread::spawn(move || {
                    let labs = app.exam_labs(open.id).unwrap_or_default();
                    let mut current = labs.iter().filter(|lab| lab.current.is_some());
                    // It was not on yet, or it was put away when the application was killed. The clock
                    // goes on, so the learner does not have to turn it on.
                    if attempt.state.phase == Phase::Running
                        && current.any(|lab| app.is_frozen(lab) || app.is_stopped(lab))
                    {
                        let _ = app.end_going_back(&attempt);
                    }
                    app.let_in(open.id);
                });
                Ok(())
            }
            Phase::Grading => self.hand_in(open.id),
            _ => Ok(()),
        }
    }

    fn end_going_back(self: &Arc<Self>, attempt: &Attempt) -> Result<()> {
        let id = attempt.id;
        self.operate_exam("exam-task", attempt, move |app, work| {
            app.without_clock(id, || app.settle_exam(id, work))
        })
    }

    /// Ends going back in the labs in which the application was killed meanwhile.
    fn settle_exam(&self, id: i64, work: &Work) -> Result<()> {
        work.stage("restore");
        for mut lab in self.exam_labs(id)? {
            self.settle_lab(&mut lab)?;
            if lab.current.is_some() {
                self.turn_on(&mut lab, work)?;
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
