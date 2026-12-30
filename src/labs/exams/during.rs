//! While an exam is open: its internet, its sections, its questions and its tasks.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::MOST_EXTRA;
use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::exam::{self, Attempt, Phase};
use crate::labs::Work;
use crate::labs::lab::{Lab, Task, exam_place};

/// An exam that is about to begin. Unless it does, the computer has its internet again.
struct Beginning {
    app: Arc<App>,
    id: i64,
    has_begun: bool,
}

impl Beginning {
    fn run(mut self) -> Result<()> {
        exam::change(&self.app.store, self.id, Attempt::run)?;
        self.has_begun = true;
        self.app.watch_exam(self.id);
        Ok(())
    }
}

impl Drop for Beginning {
    fn drop(&mut self) {
        if !self.has_begun {
            self.app.restore_internet();
        }
    }
}

impl App {
    /// Starts the clock, with the first task ready. `whole_computer` is what the learner accepts if
    /// the exam asks for it.
    /// `extra` is how much longer they need all the times to be, as a percentage.
    pub fn begin_exam(self: &Arc<Self>, id: i64, whole_computer: bool, extra: i64) -> Result<()> {
        // Two pages cannot begin it at the same time, each one in its way.
        let _turn = self
            .exams
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let attempt = exam::read(&self.store, id)?;
        let place = exam_place(&attempt.certification, &attempt.exam);
        if self.is_reserved(&place) {
            return Err(Error::new(Code::Busy, place));
        }
        if !(0..=MOST_EXTRA).contains(&extra) {
            return Err(Error::new(Code::InvalidRequest, extra));
        }
        if attempt.state.phase != Phase::Ready {
            return Err(Error::new(Code::InvalidRequest, id));
        }
        let asks = attempt.content["internet"] == "computer-offline";
        let cuts = whole_computer && asks && self.can_cut(&self.exam_labs(id)?);
        if cuts {
            self.cut_internet(id)?;
        }
        let beginning = Beginning {
            app: self.clone(),
            id,
            has_begun: false,
        };
        // It can be being discarded from another page.
        let turn = self.reserve(&place)?;
        exam::change(&self.store, id, |attempt| {
            attempt.state.whole_computer = cuts;
            attempt.state.extra = extra;
            Ok(())
        })?;
        let first = attempt.content["items"][0]["id"]
            .as_str()
            .map(str::to_string);
        let Some(first) = first else {
            return beginning.run();
        };
        drop(turn);
        self.operate_exam("exam-task", &attempt, move |app, work| {
            let opened = app.open_task(id, &first, true, work);
            app.save_after(id, opened.and_then(|()| beginning.run()), work)
        })
    }

    /// Whether the computer can be left without internet with these labs. The machines of other computers
    /// would be out of reach.
    pub(super) fn can_cut(&self, labs: &[Lab]) -> bool {
        self.desktop.can_cut() && !labs.iter().any(|lab| self.is_remote(lab))
    }

    /// Leaves the whole computer without internet for an exam, if it is not already.
    fn cut_internet(&self, id: i64) -> Result<()> {
        // Two pages can ask for it at once, and the learner has to be asked only once.
        let _turn = self
            .cutting
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if !self.is_cut() {
            self.restore_internet();
            // The learner can take a while to answer, and meanwhile the page asks how it is.
            let cut = self.desktop.cut_internet()?;
            *self.cut.lock().unwrap() = Some(cut);
            // It can have ended meanwhile, and whoever ended it had nothing to give back yet.
            let goes_on = |clock: exam::Clock| clock.phase != Phase::Grading;
            if !exam::clock(&self.store, id).is_ok_and(|clock| clock.is_some_and(goes_on)) {
                self.restore_internet();
                return Err(Error::new(Code::NotFound, id));
            }
        }
        Ok(())
    }

    pub(super) fn is_cut(&self) -> bool {
        let cut = self.cut.lock().unwrap();
        cut.as_ref().is_some_and(|cut| cut.is_on())
    }

    pub(super) fn restore_internet(&self) {
        *self.cut.lock().unwrap() = None;
    }

    /// Cuts it again, after opening the application in the middle of an exam.
    pub fn cut_again(&self, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        attempt.check_running()?;
        if attempt.state.whole_computer {
            self.cut_internet(id)?;
            self.events.changed("exam");
        }
        Ok(())
    }

    /// Goes to another item. If it is an exercise, its lab takes the place of the previous one.
    /// `insists` leaves a machine that has an unknown password, although it cannot be graded.
    pub fn visit_exam(self: &Arc<Self>, id: i64, position: usize, insists: bool) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        attempt.check_running()?;
        if attempt.crosses(position) {
            return self.open_section(id, |attempt| attempt.cross(position));
        }
        let task = attempt.content["items"][position]["id"].as_str();
        let task = task.map(str::to_string);
        let current = self.exam_labs(id)?.into_iter().find_map(|lab| lab.current);
        let is_there = current.is_some() && task == current.map(|current| current.exercise);
        // In the last one the learner can go on working while looking at a question. If there is no
        // way back, it ends when leaving it.
        let stays = task.is_none()
            && (!attempt.is_forward_only()
                || self.exam_labs(id)?.iter().all(|lab| lab.current.is_none()));
        if is_there || stays {
            exam::change(&self.store, id, |attempt| attempt.visit(position))?;
            self.events.changed("exam");
            return Ok(());
        }
        let turn = exam::change(&self.store, id, |attempt| {
            attempt.visit(position)?;
            // An exercise is not seen before its machines are ready, not even for a moment. What the learner
            // wrote in it would not be kept with the clock stopped.
            if task.is_some() {
                attempt.hold()?;
            }
            self.reserve_exam(attempt)
        })?;
        self.events.changed("exam");
        let (place, visited) = (attempt.state.place, attempt.state.visited.clone());
        self.operate_exam_in(turn, "exam-task", &attempt, move |app, work| {
            let go = || {
                let gone = match &task {
                    Some(task) => app.open_task(id, task, insists, work),
                    None => app.leave_task(id, None, insists, work),
                };
                let Err(error) = gone else {
                    return Ok(());
                };
                if error.code != Code::Locked {
                    return Err(error);
                }
                // The learner can still take the password away.
                exam::change(&app.store, id, |attempt| {
                    attempt.state.place = place;
                    attempt.state.visited = visited;
                    Ok(())
                })?;
                let machines = error.facts["machines"].clone();
                Err(error.with(json!({ "machines": machines, "position": position })))
            };
            // The learner goes on with a question meanwhile.
            match task.is_some() {
                true => app.and_clock(id, go),
                false => go(),
            }
        });
        Ok(())
    }

    /// Goes on when the time ends: to the next section, or to the end of the exam.
    pub(super) fn run_out(self: &Arc<Self>, id: i64) -> Result<()> {
        // The learner can have gone on by themselves since it was looked at.
        match exam::read(&self.store, id)?.coming_section() {
            Some(next) => self.open_section(id, |attempt| {
                attempt.check_over()?;
                attempt.cross(next)
            }),
            None => self.end_time(id, Attempt::check_over),
        }
    }

    /// Ends the rest and begins the next section.
    pub fn end_rest(self: &Arc<Self>, id: i64) -> Result<()> {
        self.open_section(id, Attempt::go_on)
    }

    /// Goes to a section or, before it, to its rest. The learner does not work meanwhile, so their lab
    /// is left.
    fn open_section(
        self: &Arc<Self>,
        id: i64,
        change: impl FnOnce(&mut Attempt) -> Result<()>,
    ) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        let (turn, task) = exam::change(&self.store, id, |attempt| {
            change(attempt)?;
            // Its time can have ended too, as when the computer has slept. Then it is left as soon as it is seen.
            let is_running = attempt.check_running().is_ok();
            let task = attempt.content["items"][attempt.state.place]["id"].as_str();
            let task = task.filter(|_| is_running).map(str::to_string);
            if task.is_some() {
                attempt.hold()?;
            }
            Ok((self.reserve_exam(attempt)?, task))
        })?;
        // Its time goes on even if its labs cannot be read now, and then what has to be done in them says it.
        let is_free = self
            .exam_labs(id)
            .is_ok_and(|labs| labs.iter().all(|lab| lab.current.is_none()));
        if task.is_none() && is_free {
            // Any other page that asks then has to find it free.
            drop(turn);
            self.events.changed("exam");
            return Ok(());
        }
        self.events.changed("exam");
        self.operate_exam_in(turn, "exam-task", &attempt, move |app, work| match &task {
            Some(task) => app.and_clock(id, || app.open_task(id, task, true, work)),
            // The break may have begun.
            None => app.save_after(id, app.leave_task(id, None, true, work), work),
        });
        Ok(())
    }

    pub fn mark_exam(&self, id: i64, position: usize, is_marked: bool) -> Result<()> {
        exam::change(&self.store, id, |attempt| attempt.mark(position, is_marked))
    }

    pub fn answer_exam(&self, id: i64, position: usize, answer: &Value) -> Result<()> {
        exam::change(&self.store, id, |attempt| attempt.answer(position, answer))
    }

    /// Keeps how the learner leaves the current exercise. Its lab is only turned off if the next one
    /// is in another lab.
    pub(super) fn leave_task(
        &self,
        id: i64,
        next: Option<&str>,
        insists: bool,
        work: &Work,
    ) -> Result<()> {
        for mut lab in self.exam_labs(id)? {
            self.settle_lab(&mut lab)?;
            let Some(current) = lab.current.clone() else {
                continue;
            };
            let sitting = lab.sitting()?;
            let is_shared = sitting.shared;
            let mut tasks = sitting.tasks.iter();
            let has_next = tasks.any(|task| Some(task.exercise.as_str()) == next);
            // The next one goes on in the machines as they are.
            if has_next && is_shared {
                continue;
            }
            let (left, on) = (lab.clone(), self.machines_on(&lab)?);
            let add_point = || self.add_point(&mut lab, None, insists, work);
            let end = match self.while_held(&left, &on, add_point) {
                // The learner goes on in it.
                Err(error) if self.goes_on_without(&left, &error) => {
                    self.give_access(&left, &on)?;
                    return Err(error);
                }
                end => end?,
            };
            for task in &mut lab.sitting()?.tasks {
                if is_shared || task.exercise == current.exercise {
                    task.end = Some(end.clone());
                }
            }
            lab.current = None;
            lab.save(&self.paths)?;
            if !has_next {
                work.stage("stop");
                self.save_machines(&lab)?;
            }
            self.tidy_points(&mut lab)?;
        }
        Ok(())
    }

    /// Leaves an exercise as the learner left it, or ready to begin.
    fn open_task(&self, id: i64, exercise: &str, insists: bool, work: &Work) -> Result<()> {
        self.leave_task(id, Some(exercise), insists, work)?;
        let (mut lab, task) = self.task(id, exercise)?;
        if let Some(current) = &mut lab.current {
            current.exercise = task.exercise;
            lab.save(&self.paths)?;
            // A failure before the clock began, or during a break, leaves them saved.
            return match self.machines_on(&lab)?.is_empty() {
                true => self.turn_on_anyway(&mut lab, work),
                false => Ok(()),
            };
        }
        self.enter_task(
            &mut lab,
            &task,
            task.end.as_ref().unwrap_or(&task.start),
            work,
        )
    }

    pub(super) fn task(&self, id: i64, exercise: &str) -> Result<(Lab, Task)> {
        for lab in self.exam_labs(id)? {
            let tasks = lab.exam.iter().flat_map(|sitting| &sitting.tasks);
            if let Some(task) = tasks.into_iter().find(|task| task.exercise == exercise) {
                let task = task.clone();
                return Ok((lab, task));
            }
        }
        Err(Error::new(Code::NotFound, exercise))
    }

    fn enter_task(&self, lab: &mut Lab, task: &Task, point: &str, work: &Work) -> Result<()> {
        self.go_to_task(lab, task, point, work)?;
        self.turn_on_anyway(lab, work)
    }

    pub(super) fn go_to_task(
        &self,
        lab: &mut Lab,
        task: &Task,
        point: &str,
        work: &Work,
    ) -> Result<()> {
        self.wake_simulator(self.provider_of(lab)?, work)?;
        work.stage("restore");
        self.go_back(lab, point)?;
        lab.current = Some(lab.sitting()?.current(task));
        lab.save(&self.paths)
    }

    /// Takes the current exercise back to its start, as many times as the exam allows.
    pub fn restart_task(self: &Arc<Self>, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        attempt.check_running()?;
        let labs = self.exam_labs(id)?;
        let current = labs.iter().find_map(|lab| lab.current.as_ref());
        let exercise = current.ok_or(Code::NotFound)?.exercise.clone();
        let turn = exam::change(&self.store, id, |attempt| {
            let most = attempt.content["max-restores"].as_u64();
            if most.is_some_and(|most| attempt.state.restores >= most) {
                return Err(Error::new(Code::InvalidRequest, "max-restores"));
            }
            attempt.state.restores += 1;
            attempt.hold()?;
            self.reserve_exam(attempt)
        })?;
        self.events.changed("exam");
        self.operate_exam_in(turn, "exam-restore", &attempt, move |app, work| {
            app.and_clock(id, || {
                let (mut lab, task) = app.task(id, &exercise)?;
                app.enter_task(&mut lab, &task, &task.start, work)
            })
        });
        Ok(())
    }

    /// Does what the learner has to wait for, and then the clock, which was stopped for it, goes on.
    pub(super) fn and_clock(&self, id: i64, work: impl FnOnce() -> Result<()>) -> Result<()> {
        self.held_exam.store(id, Ordering::Relaxed);
        let done = work();
        let changed = exam::change(&self.store, id, |attempt| {
            attempt.keep_holding();
            attempt.let_go();
            Ok(())
        });
        self.events.changed("exam");
        // With the disk full both fail, and the first one says what to do.
        done.and(changed)
    }
}
