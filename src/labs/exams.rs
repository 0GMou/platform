//! A mock exam from its preparation until its result. Each exercise has its own starting point, made
//! before the clock begins, and what the learner leaves in it is kept apart. So going from one to
//! another only takes a moment, and a mistake in one does not spoil the others.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::guest::Guest;
use super::lab::{self, Current, Lab, Sitting, Task, exam_place, minimum};
use super::making::Groups;
use super::provider::{Inventory, Power};
use super::{Work, seed, support};
use crate::app::App;
use crate::engine::{checks, order, procedure};
use crate::error::{Code, Error, Result};
use crate::exam::{self, Attempt, Graded, Phase, choice};
use crate::exercise;
use crate::library::Content;
use crate::paths::now;

/// The longest extra time, which doubles it.
const MOST_EXTRA: i64 = 100;
/// How often it is looked at whether the time has ended.
const TICK: Duration = Duration::from_millis(250);
/// How often it is written until when the clock has gone on.
const KEEPING: Duration = Duration::from_secs(30);
/// Time after which a machine that is held opens by itself.
const HELD_LIMIT: Duration = Duration::from_secs(60);

impl App {
    // Before.

    /// What an exam asks for, and whether it can be done here.
    pub fn exam(&self, key: &str, id: &str, language: &str) -> Result<Value> {
        let content = self.content(key, language)?;
        let resolved = &content.resolved;
        let declared = resolved["exams"].get(id);
        let declared = declared.ok_or_else(|| Error::new(Code::NotFound, id))?;
        let exercises = choice::possible_exercises(resolved, declared);
        let sections = list(&declared["sections"]).iter().map(|section| {
            let sets = strings(&section["questions"]);
            let questions: usize = sets
                .map(|set| {
                    let all = list(&resolved["questions"][set]["questions"]).len();
                    let quota = section["quotas"][set].as_u64();
                    quota.map_or(all, |quota| quota as usize)
                })
                .sum();
            let tasks = list(&section["exercises"]).len();
            let items = section["count"]
                .as_u64()
                .unwrap_or((questions + tasks) as u64);
            json!({
                "title": section["title"],
                "items": items,
                "minutes": section["duration-minutes"],
                "minimum": section["minimum"],
                "break-minutes": section["break-minutes"],
            })
        });
        let open = exam::open(&self.store)?;
        let is_own = |open: &exam::Open| open.certification == key && open.exam == id;
        let mut attempts = exam::history(&self.store, key)?;
        attempts.retain(|attempt| attempt["exam"] == id);
        let records = !list(&declared["tool-limits"]).is_empty()
            || exercises
                .iter()
                .any(|(_, exercise)| procedure::is_needed(exercise));
        let mut view = self.operation(&exam_place(key, id), &self.all_machines()?);
        for (name, value) in [
            ("id", json!(id)),
            ("certification", resolved["certification"]["title"].clone()),
            ("rules", exam::rules(declared, key)),
            ("sections", sections.collect()),
            ("records", json!(records)),
            (
                "can-cut",
                json!(self.can_cut(open.as_ref().map(|open| open.id))?),
            ),
            (
                "floats",
                json!(declared["timer"] == "floating" && self.desktop.has_timer()),
            ),
            ("problems", json!(self.exam_problems(&content, declared))),
            ("needs", self.exam_needs(&content, declared)),
            ("open", json!(open.as_ref().map(|open| open.id))),
            ("own", json!(open.as_ref().is_some_and(is_own))),
            ("attempts", json!(attempts)),
        ] {
            view[name] = value;
        }
        Ok(view)
    }

    fn all_machines(&self) -> Result<Inventory> {
        match self.lab_problems.lock().unwrap().is_empty() {
            true => Ok(Inventory::default()),
            false => self.inventory(&lab::all(&self.paths)?),
        }
    }

    fn exam_problems(&self, content: &Content, declared: &Value) -> Vec<&'static str> {
        let resolved = &content.resolved;
        let computers = self.environments.computers();
        let mut problems = Vec::new();
        for (_, exercise) in choice::possible_exercises(resolved, declared) {
            let mut found = support::problems(resolved, exercise, &computers);
            if !found.is_empty()
                && support::problems(resolved, exercise, &self.environments).is_empty()
            {
                found = vec!["exam"];
            }
            for problem in found {
                if !problems.contains(&problem) {
                    problems.push(problem);
                }
            }
        }
        problems
    }

    /// The most that it could need. Only one of its labs is on at the same time, but all of them
    /// exist, with two points for each starting point.
    fn exam_needs(&self, content: &Content, declared: &Value) -> Value {
        let resolved = &content.resolved;
        let mut scenarios = BTreeMap::new();
        for (_, exercise) in choice::possible_exercises(resolved, declared) {
            let scenario = exercise["scenario"].as_str().unwrap_or_default();
            let starts = scenarios.entry(scenario).or_insert(0);
            // Those that share the machines have the same points.
            if *starts == 0 || declared["shared-machines"] != true {
                *starts += 1;
            }
        }
        if scenarios.is_empty() {
            return Value::Null;
        }
        let labs = scenarios.iter().map(|(scenario, exercises)| {
            let id = &resolved["scenarios"][*scenario]["lab"];
            (
                &resolved["labs"][id.as_str().unwrap_or_default()],
                *exercises,
            )
        });
        let labs: Vec<(&Value, u64)> = labs.collect();
        let needs = labs.iter().map(|(lab, _)| minimum(lab));
        let (memory, processors) = needs.fold((0, 0), |most, needs| {
            (most.0.max(needs.memory_mib), most.1.max(needs.processors))
        });
        let disk = labs.iter().map(|(lab, exercises)| {
            let needs = minimum(lab);
            needs.disk_mib + 2 * exercises * needs.memory_mib
        });
        json!({
            "memory-mib": memory,
            "processors": processors,
            "disk-mib": disk.sum::<u64>(),
            "download-mib": self.missing_download(resolved, labs.iter().map(|(lab, _)| *lab)),
        })
    }

    /// Chooses what the exam is going to ask and prepares its labs. `repeated` is another attempt,
    /// to do it again with the same questions and values.
    pub fn open_exam(
        self: &Arc<Self>,
        key: &str,
        id: &str,
        language: &str,
        repeated: Option<i64>,
    ) -> Result<i64> {
        let content = self.content(key, language)?;
        let declared = content.resolved["exams"].get(id);
        let declared = declared.ok_or_else(|| Error::new(Code::NotFound, id))?;
        let problems = self.exam_problems(&content, declared);
        if !problems.is_empty() {
            return Err(Error::new(Code::NotSupported, problems.join(", ")));
        }
        let repeated = repeated.map(|id| exam::read(&self.store, id)).transpose()?;
        if let Some(attempt) = &repeated
            && (attempt.certification != key
                || attempt.exam != id
                || attempt.version != content.installed.current.version)
        {
            return Err(Error::new(Code::OtherVersion, &attempt.version));
        }
        let attempt = {
            // Two pages cannot open two at the same time.
            let _turn = self
                .exams
                .lock()
                .unwrap_or_else(|broken| broken.into_inner());
            exam::refuse_open(&self.store, None)?;
            exam::start(&self.store, &content, id, repeated.as_ref())?
        };
        self.events.changed("exam");
        let started = exam::read(&self.store, attempt)?;
        if started.state.phase == Phase::Ready {
            return Ok(attempt);
        }
        let title = started.content["title"].as_str().unwrap_or(id).to_string();
        let place = exam_place(key, id);
        let asked = self.operate("exam-prepare", place, title, move |app, work| {
            let prepared = app.prepare_exam(&content, &started, work);
            if prepared.is_err() {
                app.discard(attempt, work)?;
            }
            prepared
        });
        if asked.is_err() {
            exam::forget(&self.store, attempt)?;
        }
        asked.map(|()| attempt)
    }

    /// Makes the labs, and in each one the starting point of its exercises.
    fn prepare_exam(&self, content: &Content, attempt: &Attempt, work: &Work) -> Result<()> {
        let mut scenarios: Vec<(&str, Vec<&str>)> = Vec::new();
        for (position, id) in exam::exercises(&attempt.content) {
            let exercise = &attempt.content["items"][position]["exercise"];
            let scenario = exercise["scenario"].as_str().unwrap_or_default();
            match scenarios.iter_mut().find(|(known, _)| *known == scenario) {
                Some((_, exercises)) => exercises.push(id),
                None => scenarios.push((scenario, vec![id])),
            }
        }
        let is_shared = attempt.content["shared-machines"] == true;
        let is_limited = !list(&attempt.content["tool-limits"]).is_empty();
        let mut filled = BTreeMap::new();
        let mut values = json!({});
        for (scenario, exercises) in scenarios {
            let known = &attempt.content["values"][scenario];
            let known = match known.is_null() {
                true => None,
                false => Some(serde_json::from_value::<Groups>(known.clone())?),
            };
            let sitting = Sitting {
                attempt: attempt.id,
                exam: attempt.exam.clone(),
                tasks: Vec::new(),
                shared: is_shared,
            };
            let mut lab =
                self.create_lab(content, exercises[0], known, Some(sitting), false, work)?;
            let clean = self.add_lab_point(&mut lab, None, work)?;
            lab.unsettled = Some(clean.clone());
            // Those of a group begin in the same point.
            let groups = exercises.chunks(if is_shared { exercises.len() } else { 1 });
            for (index, group) in groups.enumerate() {
                if index > 0 {
                    work.stage("restore");
                    self.go_back(&mut lab, &clean)?;
                    lab.unsettled = Some(clean.clone());
                    self.turn_on(&mut lab, work)?;
                }
                self.prepare_tasks(&mut lab, group, attempt, is_limited, work)?;
            }
            for id in exercises {
                let mut exercise = lab.exercise(id).clone();
                exercise["introduction"] = lab.content["scenario"]["introduction"].clone();
                checks::fill(&mut exercise, &lab.lookup(&lab.values_for(Some(id))));
                filled.insert(id.to_string(), exercise);
            }
            work.stage("stop");
            lab.unsettled = None;
            lab.current = None;
            lab.offline = attempt.content["internet"] != "allowed";
            // The next one, or whatever the learner does until the clock begins, has all the room.
            self.save_machines(&lab)?;
            self.tidy_points(&mut lab)?;
            values[scenario] = json!(lab.values);
        }
        exam::change(&self.store, attempt.id, |attempt| {
            for item in attempt.content["items"]
                .as_array_mut()
                .into_iter()
                .flatten()
            {
                if let Some(exercise) = item["id"].as_str().and_then(|id| filled.remove(id)) {
                    item["exercise"] = exercise;
                }
            }
            attempt.content["values"] = values;
            attempt.state.phase = Phase::Ready;
            Ok(())
        })?;
        self.events.changed("exam");
        Ok(())
    }

    /// Leaves ready some exercises that begin in the same point.
    fn prepare_tasks(
        &self,
        lab: &mut Lab,
        group: &[&str],
        attempt: &Attempt,
        is_limited: bool,
        work: &Work,
    ) -> Result<()> {
        work.stage("prepare");
        work.log(&group.join(", "));
        for other in order::before(&lab.content["exercises"], group)? {
            let exercise = lab.exercise(&other).clone();
            for part in ["prepare", "solve"] {
                self.run_steps(lab, &exercise[part], Some(&other), work)?;
            }
        }
        for id in order::sort(&lab.content["exercises"], group.to_vec())? {
            self.run_steps(lab, &lab.exercise(&id)["prepare"], Some(&id), work)?;
        }
        let group = group.iter();
        let is_needed = |id: &&str| procedure::is_needed(lab.exercise(id));
        let records = is_limited || group.clone().any(is_needed);
        self.record_procedure(lab, records)?;
        if attempt.content["internet"] != "allowed" {
            let connected = lab
                .machines
                .iter()
                .filter(|machine| machine.internet.is_some());
            let connected: Vec<_> = connected.map(|machine| machine.name.as_str()).collect();
            if !connected.is_empty() {
                self.provider_of(lab)?.cut_internet(&connected)?;
            }
        }
        let consoles = group.clone();
        let consoles = consoles.flat_map(|id| strings(&lab.exercise(id)["console"]));
        // They start when the learner is in front of them.
        self.leave_consoles(lab, &consoles.collect(), work)?;
        lab.current = Some(Current {
            exercise: group
                .clone()
                .next()
                .map_or_else(String::new, |id| id.to_string()),
            attempt: attempt.id,
            start: String::new(),
        });
        let start = self.add_lab_point(lab, None, work)?;
        let tasks = group.map(|id| Task {
            exercise: id.to_string(),
            start: start.clone(),
            end: None,
        });
        lab.sitting()?.tasks.extend(tasks);
        lab.save(&self.paths)
    }

    /// Deletes an attempt that has not begun, with its labs.
    pub fn discard_exam(self: &Arc<Self>, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        if attempt.state.phase != Phase::Ready {
            return Err(Error::new(Code::InvalidRequest, id));
        }
        self.operate_exam("exam-discard", &attempt, move |app, work| {
            app.discard(id, work)
        })
    }

    fn discard(&self, id: i64, work: &Work) -> Result<()> {
        for lab in self.exam_labs(id)? {
            // If something is left, the next start deletes it.
            if let Err(left) = self.destroy_lab(&lab, work) {
                work.log(&left.to_string());
            }
        }
        exam::forget(&self.store, id)?;
        self.events.changed("exam");
        Ok(())
    }

    fn operate_exam(
        self: &Arc<Self>,
        kind: &'static str,
        attempt: &Attempt,
        work: impl FnOnce(&App, &Work) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let place = exam_place(&attempt.certification, &attempt.exam);
        let title = attempt.content["title"].as_str();
        let title = title.unwrap_or(&attempt.exam).to_string();
        self.operate(kind, place, title, work)
    }

    fn exam_labs(&self, id: i64) -> Result<Vec<Lab>> {
        let mut labs = lab::all(&self.paths)?;
        let is_own = |lab: &Lab| {
            lab.exam
                .as_ref()
                .is_some_and(|sitting| sitting.attempt == id)
        };
        labs.retain(is_own);
        Ok(labs)
    }

    // During.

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
        let cuts = whole_computer && asks && self.can_cut(Some(id))?;
        if cuts {
            self.cut_internet()?;
        }
        exam::change(&self.store, id, |attempt| {
            attempt.state.whole_computer = cuts;
            attempt.state.extra = extra;
            Ok(())
        })?;
        let first = attempt.content["items"][0]["id"]
            .as_str()
            .map(str::to_string);
        let app = self.clone();
        let run = move || {
            exam::change(&app.store, id, Attempt::run)?;
            app.watch_exam(id);
            Ok(())
        };
        let Some(first) = first else {
            return run();
        };
        let app = self.clone();
        let asked = self.operate_exam("exam-task", &attempt, move |own, work| {
            let opened = own.open_task(id, &first, work);
            if opened.is_err() {
                app.restore_internet();
            }
            opened.and_then(|()| run())
        });
        if asked.is_err() {
            self.restore_internet();
        }
        asked
    }

    /// Whether the computer can be left without internet. The machines of other computers would be out
    /// of reach.
    fn can_cut(&self, attempt: Option<i64>) -> Result<bool> {
        let labs = match attempt {
            Some(id) => self.exam_labs(id)?,
            None => Vec::new(),
        };
        Ok(self.desktop.can_cut() && !labs.iter().any(|lab| self.is_remote(lab)))
    }

    /// Leaves the whole computer without internet, if it is not already.
    fn cut_internet(&self) -> Result<()> {
        if !self.is_cut() {
            self.restore_internet();
            // The learner can take a while to answer, and meanwhile the page asks how it is.
            let cut = self.desktop.cut_internet()?;
            *self.cut.lock().unwrap() = Some(cut);
        }
        Ok(())
    }

    fn is_cut(&self) -> bool {
        let cut = self.cut.lock().unwrap();
        cut.as_ref().is_some_and(|cut| cut.is_on())
    }

    fn restore_internet(&self) {
        *self.cut.lock().unwrap() = None;
    }

    /// Cuts it again, after opening the application in the middle of an exam.
    pub fn cut_again(&self, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        attempt.check_running()?;
        if attempt.state.whole_computer {
            self.cut_internet()?;
            self.events.changed("exam");
        }
        Ok(())
    }

    /// Goes to another item. If it is an exercise, its lab takes the place of the previous one.
    pub fn visit_exam(self: &Arc<Self>, id: i64, position: usize) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        attempt.check_running()?;
        if attempt.crosses(position) {
            return match attempt.next_section() {
                Some(next) if next == position => self.leave_section(id),
                _ => Err(Error::new(Code::InvalidRequest, position)),
            };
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
        let visit = |app: &App| {
            exam::change(&app.store, id, |attempt| attempt.visit(position))?;
            app.events.changed("exam");
            Ok(())
        };
        if is_there || stays {
            return visit(self);
        }
        let app = self.clone();
        // It is only written down once nothing else is using the labs.
        let place = exam_place(&attempt.certification, &attempt.exam);
        if self.is_reserved(&place) {
            return Err(Error::new(Code::Busy, place));
        }
        visit(&app)?;
        self.operate_exam("exam-task", &attempt, move |app, work| match &task {
            Some(task) => app.without_clock(id, || app.open_task(id, task, work)),
            // The learner goes on with a question meanwhile.
            None => app.leave_task(id, None, work),
        })
    }

    /// Goes to the next section or, before it, to the rest. The learner does not work meanwhile, so
    /// their lab is left.
    fn leave_section(self: &Arc<Self>, id: i64) -> Result<()> {
        self.open_section(id, Attempt::cross)
    }

    /// Ends the rest and begins the next section.
    pub fn end_rest(self: &Arc<Self>, id: i64) -> Result<()> {
        self.open_section(id, Attempt::go_on)
    }

    fn open_section(
        self: &Arc<Self>,
        id: i64,
        change: impl FnOnce(&mut Attempt) -> Result<()>,
    ) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        let place = exam_place(&attempt.certification, &attempt.exam);
        if self.is_reserved(&place) {
            return Err(Error::new(Code::Busy, place));
        }
        let task = exam::change(&self.store, id, |attempt| {
            change(attempt)?;
            let is_running = attempt.state.phase == Phase::Running;
            let task = attempt.content["items"][attempt.state.place]["id"].as_str();
            Ok(task.filter(|_| is_running).map(str::to_string))
        })?;
        self.events.changed("exam");
        let is_free = self.exam_labs(id)?.iter().all(|lab| lab.current.is_none());
        if task.is_none() && is_free {
            return Ok(());
        }
        self.operate_exam("exam-task", &attempt, move |app, work| match &task {
            Some(task) => app.without_clock(id, || app.open_task(id, task, work)),
            None => app.leave_task(id, None, work),
        })
    }

    pub fn mark_exam(&self, id: i64, position: usize, is_marked: bool) -> Result<()> {
        exam::change(&self.store, id, |attempt| attempt.mark(position, is_marked))
    }

    pub fn answer_exam(&self, id: i64, position: usize, answer: &Value) -> Result<()> {
        exam::change(&self.store, id, |attempt| attempt.answer(position, answer))
    }

    /// Keeps how the learner leaves the current exercise. Its lab is only turned off if the next one
    /// is in another lab.
    fn leave_task(&self, id: i64, next: Option<&str>, work: &Work) -> Result<()> {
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
            let end = self.add_lab_point(&mut lab, None, work)?;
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
    fn open_task(&self, id: i64, exercise: &str, work: &Work) -> Result<()> {
        self.leave_task(id, Some(exercise), work)?;
        let (mut lab, task) = self.task(id, exercise)?;
        if let Some(current) = &mut lab.current {
            current.exercise = task.exercise;
            return lab.save(&self.paths);
        }
        self.enter_task(
            &mut lab,
            &task,
            task.end.as_ref().unwrap_or(&task.start),
            work,
        )
    }

    fn task(&self, id: i64, exercise: &str) -> Result<(Lab, Task)> {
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
        self.turn_on(lab, work)
    }

    fn go_to_task(&self, lab: &mut Lab, task: &Task, point: &str, work: &Work) -> Result<()> {
        self.wake_simulator(self.provider_of(lab)?, work)?;
        work.stage("restore");
        self.go_back(lab, point)?;
        lab.current = Some(Current {
            exercise: task.exercise.clone(),
            attempt: lab.sitting()?.attempt,
            start: task.start.clone(),
        });
        lab.save(&self.paths)
    }

    /// Takes the current exercise back to its start, as many times as the exam allows.
    pub fn restart_task(self: &Arc<Self>, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        attempt.check_running()?;
        let labs = self.exam_labs(id)?;
        let current = labs.iter().find_map(|lab| lab.current.as_ref());
        let exercise = current.ok_or(Code::NotFound)?.exercise.clone();
        self.operate_exam("exam-restore", &attempt, move |app, work| {
            exam::change(&app.store, id, |attempt| {
                attempt.check_running()?;
                let most = attempt.content["max-restores"].as_u64();
                if most.is_some_and(|most| attempt.state.restores >= most) {
                    return Err(Error::new(Code::InvalidRequest, "max-restores"));
                }
                attempt.state.restores += 1;
                Ok(())
            })?;
            app.without_clock(id, || {
                let (mut lab, task) = app.task(id, &exercise)?;
                app.enter_task(&mut lab, &task, &task.start, work)
            })
        })
    }

    /// Does something that the learner has to wait for, with the clock stopped.
    fn without_clock(&self, id: i64, work: impl FnOnce() -> Result<()>) -> Result<()> {
        let change = |work: fn(&mut Attempt) -> Result<()>| {
            let changed = exam::change(&self.store, id, work);
            self.events.changed("exam");
            changed
        };
        change(Attempt::hold)?;
        let result = work();
        change(|attempt| {
            attempt.keep_holding();
            attempt.let_go();
            Ok(())
        })?;
        result
    }

    /// Keeps the clock stopped while something is still using the labs of the exam.
    fn hold_clock(&self, id: i64, place: &str) -> Result<()> {
        let is_working = self.is_reserved(place);
        exam::change(&self.store, id, |attempt| {
            match is_working {
                true => attempt.keep_holding(),
                false => attempt.let_go(),
            }
            Ok(())
        })
    }

    /// Stops the clock, and the machines with it.
    pub fn pause_exam(self: &Arc<Self>, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        let labs = self.exam_labs(id)?;
        let is_idle = labs.iter().all(|lab| lab.current.is_none());
        let pause = move |app: &App| {
            exam::change(&app.store, id, Attempt::pause)?;
            app.events.changed("exam");
            Ok(())
        };
        if is_idle {
            return pause(self);
        }
        self.operate_exam("exam-pause", &attempt, move |app, work| {
            pause(app)?;
            work.stage("stop");
            app.save_exam(id)
        })
    }

    pub fn resume_exam(self: &Arc<Self>, id: i64) -> Result<()> {
        let attempt = exam::read(&self.store, id)?;
        if attempt.state.phase != Phase::Paused {
            return Err(Error::new(Code::InvalidRequest, id));
        }
        let labs = self.exam_labs(id)?;
        let current = labs.into_iter().find(|lab| lab.current.is_some());
        let app = self.clone();
        let resume = move || {
            exam::change(&app.store, id, Attempt::resume)?;
            app.watch_exam(id);
            Ok(())
        };
        match current {
            None => resume(),
            Some(mut lab) => self.operate_exam("exam-resume", &attempt, move |app, work| {
                app.turn_on(&mut lab, work)?;
                resume()
            }),
        }
    }

    fn save_exam(&self, id: i64) -> Result<()> {
        for lab in self.exam_labs(id)? {
            self.hold_access(&lab, &self.machines_on(&lab)?)?;
            self.save_machines(&lab)?;
        }
        Ok(())
    }

    /// Hands the exam in when the time ends, and shows the clock meanwhile.
    fn watch_exam(self: &Arc<Self>, id: i64) {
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
                        // The time of the section, or that of the whole exam.
                        let has_more = exam::read(&app.store, id).is_ok_and(|attempt| {
                            attempt.state.beyond > 0 && attempt.next_section().is_some()
                        });
                        if !has_more {
                            // If it cannot be written now, as with the disk full, it is tried again.
                            let _ = app.hand_in(id);
                            thread::sleep(TICK);
                            continue;
                        }
                        // If its lab is busy, it is tried again.
                        let _ = app.leave_section(id);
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

    // The end.

    /// Ends the time and grades. It can be asked again if the grading failed.
    pub fn hand_in(self: &Arc<Self>, id: i64) -> Result<()> {
        exam::change(&self.store, id, |attempt| match attempt.hand_in() {
            true => Ok(()),
            false if attempt.state.phase == Phase::Grading => Ok(()),
            false => Err(Error::new(Code::InvalidRequest, id)),
        })?;
        self.restore_internet();
        self.events.changed("exam");
        let attempt = exam::read(&self.store, id)?;
        if self.exam_labs(id)?.is_empty() {
            return self.finish_exam(id);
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

    fn finish_exam(&self, id: i64) -> Result<()> {
        exam::change(&self.store, id, |attempt| {
            // It could have been asked twice.
            if attempt.state.phase == Phase::Grading {
                attempt.finish();
            }
            Ok(())
        })?;
        for what in ["exam", "library"] {
            self.events.changed(what);
        }
        Ok(())
    }

    /// Freezes the labs, takes the learner out of them and grades each exercise as it was left. What
    /// is already graded stays, so it can go on where it stopped.
    fn grade_exam(&self, id: i64, work: &Work) -> Result<()> {
        self.leave_task(id, None, work)?;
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
            let mut woken: Option<(BTreeMap<String, String>, bool)> = None;
            for task in tasks {
                let position = positions[task.exercise.as_str()];
                // One without an end was never opened.
                let Some(end) = &task.end else { continue };
                if attempt.state.results.contains_key(&position) {
                    continue;
                }
                let (mut silent, is_restarted) = match woken.take().filter(|_| is_shared) {
                    Some(woken) => woken,
                    None => {
                        self.go_to_task(&mut lab, &task, end, work)?;
                        // Those of the task before, which can be the same.
                        held.clear();
                        held = self.hold_consoles(&lab)?;
                        work.stage("start");
                        // Those of a console can be in any moment of their start.
                        let is_restarted = !lab.consoles().is_empty();
                        let silent = match is_restarted {
                            true => {
                                self.start_machines(&lab, work)?;
                                self.restart_machines(&lab, work)?
                            }
                            false => self.wake(&lab, work)?,
                        };
                        self.close_access(&lab, work);
                        (silent, is_restarted)
                    }
                };
                let usage = self.usage(&lab, limits, |id| silent.contains_key(id))?;
                let restarts = restarts(&lab, &task.exercise) && !is_restarted;
                let (result, points, maximum) =
                    self.examine(&mut lab, &task.exercise, restarts, &mut silent, work)?;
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
            self.destroy_lab(&lab, work)?;
        }
        self.finish_exam(id)
    }

    /// The learner has nothing more to do in the machines.
    pub(super) fn close_access(&self, lab: &Lab, work: &Work) {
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

    // Opening and closing the application.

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
                // It was killed while it got the machines ready.
                exam::change(&self.store, open.id, |attempt| {
                    attempt.let_go();
                    Ok(())
                })?;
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
        match exam::read(&self.store, open.id)?.state.phase {
            Phase::Running | Phase::Resting => {
                self.watch_exam(open.id);
                let app = self.clone();
                thread::spawn(move || app.let_in(open.id));
                Ok(())
            }
            Phase::Grading => self.hand_in(open.id),
            _ => Ok(()),
        }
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

    // Views.

    /// An attempt with the lab of its current exercise.
    pub fn exam_attempt(&self, id: i64) -> Result<Value> {
        let mut view = exam::view(&self.store, id)?;
        if view["phase"] == json!(Phase::Done) {
            return Ok(view);
        }
        let attempt = exam::read(&self.store, id)?;
        let place = exam_place(&attempt.certification, &attempt.exam);
        let labs = self.exam_labs(id)?;
        let is_held = view["held"] == true;
        // While its machines are made ready, the lab is already that of the task.
        let item = view["item"]["id"].as_str().filter(|_| is_held);
        let next = item.and_then(|item| self.task(id, item).ok());
        let next = next.map(|(mut lab, task)| {
            lab.current = Some(Current {
                exercise: task.exercise,
                attempt: id,
                start: task.start,
            });
            lab
        });
        let current = next
            .as_ref()
            .or_else(|| labs.iter().find(|lab| lab.current.is_some()));
        let has_problem = self.lab_problems.lock().unwrap().contains_key(&place);
        let is_shown = view["phase"] == json!(Phase::Running) && current.is_some();
        // Asking how they are would wait for what the environment is doing.
        let found = match !is_held && (is_shown || has_problem) {
            true => self.inventory(&labs)?,
            false => Inventory::default(),
        };
        let operation = self.operation(&place, &found);
        for (name, value) in operation.as_object().into_iter().flatten() {
            view[name] = value.clone();
        }
        let current = current.filter(|_| is_shown);
        let exercise = current.and_then(|lab| Some(lab.current.as_ref()?.exercise.clone()));
        view["task"] = json!(exercise);
        view["lab"] = json!(current.map(|lab| {
            let mut lab = self.lab_view(lab, &found);
            let machines = lab["machines"].as_array_mut().into_iter().flatten();
            for machine in machines.filter(|_| is_held) {
                machine["power"] = json!(Power::Moving.name());
            }
            lab
        }));
        view["cut"] = json!({
            "possible": self.can_cut(Some(id))?,
            "accepted": attempt.state.whole_computer,
            "on": self.is_cut(),
        });
        Ok(view)
    }

    /// The exam that is open, for any page.
    pub fn open_exam_summary(&self) -> Result<Value> {
        let Some(open) = exam::open(&self.store)? else {
            return Ok(Value::Null);
        };
        let attempt = exam::read(&self.store, open.id)?;
        Ok(json!({
            "id": open.id,
            "title": attempt.content["title"],
            "phase": attempt.state.phase,
            "pausable": attempt.content["pausable"],
            "deadline": attempt.state.deadline,
            "left": attempt.state.left,
        }))
    }
}
