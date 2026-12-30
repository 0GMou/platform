//! The clock of an exam, which stops when it is paused.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::exam::{self, Attempt, Phase};
use crate::labs::Work;
use crate::labs::lab::{Lab, exam_place};
use crate::paths::now;

/// How often it is looked at whether the time has ended.
pub(super) const TICK: Duration = Duration::from_millis(250);

/// How often it is written until when the clock has gone on.
const KEEPING: Duration = Duration::from_secs(30);

/// Time after which a machine that is held opens by itself.
pub(super) const HELD_LIMIT: Duration = Duration::from_secs(60);

impl App {
    /// Keeps the clock stopped while something is still using the labs of the exam. If it is this run that
    /// stopped it, it has been stopped until now, although that could not be written, as with the disk full.
    fn hold_clock(&self, id: i64, place: &str) -> Result<()> {
        let is_working = self.is_reserved(place);
        let is_own = self.held_exam.load(Ordering::Relaxed) == id;
        exam::change(&self.store, id, |attempt| {
            if is_working || is_own {
                attempt.keep_holding();
            }
            if !is_working {
                attempt.let_go();
            }
            Ok(())
        })
    }

    /// Stops the clock, and the machines with it.
    pub fn pause_exam(self: &Arc<Self>, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        // While a task is being got ready nobody is in any lab, and its machines are about to be turned on.
        let turn = self.reserve(&exam_place(&attempt.certification, &attempt.exam))?;
        let is_idle = self.exam_labs(id)?.iter().all(|lab| lab.current.is_none());
        if is_idle {
            exam::change(&self.store, id, Attempt::pause)?;
            // Any other page that asks then has to find it free.
            drop(turn);
            self.events.changed("exam");
            return Ok(());
        }
        drop(turn);
        self.operate_exam("exam-pause", &attempt, move |app, work| {
            exam::change(&app.store, id, Attempt::pause)?;
            app.events.changed("exam");
            work.stage("stop");
            app.save_exam(id)
        })
    }

    pub fn resume_exam(self: &Arc<Self>, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        if attempt.state.phase != Phase::Paused {
            return Err(Error::new(Code::InvalidRequest, id));
        }
        let mut labs = self.exam_labs(id)?.into_iter();
        let current = match attempt.state.rest {
            // Nobody works in the machines during a rest.
            Some(_) => None,
            None => labs.find(|lab| lab.current.is_some()),
        };
        let app = self.clone();
        let resume = move || {
            exam::change(&app.store, id, Attempt::resume)?;
            app.watch_exam(id);
            Ok(())
        };
        match current {
            None => resume(),
            Some(mut lab) => self.operate_exam("exam-resume", &attempt, move |app, work| {
                app.settle_lab(&mut lab)?;
                let resumed = match app.turn_on_anyway(&mut lab, work) {
                    Err(error) if !app.goes_on_without(&lab, &error) => Err(error),
                    turned => resume().and(turned),
                };
                app.save_after(id, resumed, work)
            }),
        }
    }

    /// Whether the clock of an exam goes on, or is about to, although the machines of a lab could not be
    /// got ready. The learner can have broken one so that it does not answer, and there may be other tasks
    /// or a way back.
    pub(in crate::labs) fn goes_on_without(&self, lab: &Lab, error: &Error) -> bool {
        let clock = self.exam_of(lab).ok().flatten();
        match clock.map(|(_, clock)| clock.phase) {
            Some(Phase::Running) => true,
            Some(Phase::Paused) => error.code == Code::NoAnswer,
            _ => false,
        }
    }

    /// If what had to be done before the clock goes on has failed, nobody can work in the machines that it
    /// has left on, so they are saved.
    pub(super) fn save_after(&self, id: i64, done: Result<()>, work: &Work) -> Result<()> {
        let is_stopped = |attempt: Attempt| {
            [Phase::Ready, Phase::Paused, Phase::Resting].contains(&attempt.state.phase)
        };
        if done.is_err()
            && exam::read(&self.store, id).is_ok_and(is_stopped)
            && let Err(error) = self.save_exam(id)
        {
            work.log(&error.to_string());
        }
        done
    }

    pub(super) fn save_exam(&self, id: i64) -> Result<()> {
        for lab in self.exam_labs(id)? {
            let on = self.machines_on(&lab)?;
            self.while_held(&lab, &on, || self.save_machines(&lab))?;
        }
        Ok(())
    }

    /// Hands the exam in when the time ends, and shows the clock meanwhile.
    pub(super) fn watch_exam(self: &Arc<Self>, id: i64) {
        self.events.changed("exam");
        let own = exam::read(&self.store, id).ok();
        let place = own
            .as_ref()
            .map(|own| exam_place(&own.certification, &own.exam));
        if let Some(own) = own
            && own.content["timer"] == "floating"
        {
            let title = own.content["title"].as_str().unwrap_or(&own.exam);
            let app = Arc::downgrade(self);
            let clock = move || {
                let app = app.upgrade()?;
                let clock = exam::clock(&app.store, id).ok()??;
                let is_on = [Phase::Running, Phase::Resting].contains(&clock.phase);
                let runs = is_on && !app.closing.load(Ordering::Relaxed);
                runs.then(|| clock.seconds())
            };
            self.desktop.show_timer(title.to_string(), Box::new(clock));
        }
        self.exam_runs.fetch_add(1, Ordering::Relaxed);
        let app = self.clone();
        thread::spawn(move || {
            let mut end = None;
            let mut kept = Instant::now();
            while !app.closing.load(Ordering::Relaxed) {
                let found = exam::clock(&app.store, id);
                if let Ok(Some(clock)) = &found {
                    // The page counts by itself, and the clock of the system could have changed.
                    if end.replace(clock.deadline) != Some(clock.deadline) {
                        app.events.changed("exam");
                    }
                    if kept.elapsed() > KEEPING {
                        // With this it is known that the time has got here, whatever happens to it.
                        let _ = exam::change(&app.store, id, |_| Ok(()));
                        kept = Instant::now();
                    }
                }
                match found {
                    Ok(Some(clock)) if clock.is_running() => {
                        // Written each second, in case the application is killed.
                        if clock.held.is_some_and(|held| held < now()) {
                            let _ = app.hold_clock(id, place.as_deref().unwrap_or_default());
                        }
                    }
                    Ok(Some(clock)) if clock.phase == Phase::Running => {
                        // If its lab is busy, or it cannot be written now, as with the disk full, it is
                        // tried again.
                        let _ = app.run_out(id);
                    }
                    Ok(Some(clock)) if clock.phase == Phase::Resting => {
                        if clock.seconds() == 0 {
                            let _ = app.end_rest(id);
                        }
                    }
                    Ok(_) => break,
                    // Passing. The time does not stop because of it.
                    Err(_) => {}
                }
                thread::sleep(TICK);
            }
            app.exam_runs.fetch_sub(1, Ordering::Relaxed);
        });
    }

    /// Whether the clock of an exam is running. The learner can close the page and go on in a lab.
    pub fn has_exam_running(&self) -> bool {
        self.exam_runs.load(Ordering::Relaxed) > 0
    }
}
