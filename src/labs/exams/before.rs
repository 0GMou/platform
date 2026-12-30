//! Before an exam: what it needs, and preparing its machines.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::clock::TICK;
use crate::app::{App, Reservation};
use crate::attempts;
use crate::engine::{checks, order, procedure};
use crate::error::{Code, Error, Result};
use crate::exam::{self, Attempt, Phase, choice};
use crate::labs::lab::{self, Current, Lab, Sitting, Task, exam_place, minimum};
use crate::labs::making::Groups;
use crate::labs::provider::{Inventory, Kind, Provider};
use crate::labs::{Work, support};
use crate::library::Content;

impl App {
    /// What an exam asks for, and whether it can be done here.
    pub fn exam(&self, key: &str, id: &str, language: &str) -> Result<Value> {
        let content = self.content(key, language)?;
        let resolved = &content.resolved;
        let declared = resolved["exams"].get(id);
        let declared = declared.ok_or_else(|| Error::new(Code::NotFound, id))?;
        let exercises = choice::possible_exercises(resolved, declared);
        let declared_sections = list(&declared["sections"]);
        let sections = declared_sections.iter().enumerate();
        let sections = sections.map(|(position, section)| {
            // There is no rest after the last one.
            let is_last = position + 1 == declared_sections.len();
            let (fewest, most) = choice::amounts(resolved, section);
            json!({
                "title": section["title"],
                "items": fewest,
                "most": most,
                "minutes": section["duration-minutes"],
                "minimum": section["minimum"],
                "break-minutes": if is_last { &Value::Null } else { &section["break-minutes"] },
            })
        });
        let open = exam::read_open(&self.store, |open| {
            let is_own = open.certification == key && open.exam == id;
            let own = is_own.then(|| exam::read(&self.store, open.id));
            let reference = attempts::refer(&self.store, open.id)?;
            Ok((open.id, reference, own.transpose()?))
        })?;
        let labs = match &open {
            Some((open, ..)) => self.known_exam_labs(*open)?,
            None => Vec::new(),
        };
        let (reference, own) = open.map(|(_, reference, own)| (reference, own)).unzip();
        let own = own.flatten();
        // Once it is prepared, it is known whether a task has come out.
        let has_machines = match &own {
            Some(own) => exam::exercises(&own.content).next().is_some(),
            None => !exercises.is_empty(),
        };
        let has_begun = own.as_ref().is_some_and(|own| own.state.phase.has_begun());
        let mut attempts = exam::history(&self.store, key)?;
        attempts.retain(|attempt| attempt["exam"] == id);
        let is_limited = !list(&declared["tool-limits"]).is_empty();
        let records: Vec<_> = exercises
            .iter()
            .map(|(_, exercise)| {
                let scenario = exercise["scenario"].as_str().unwrap_or_default();
                let lab = &resolved["scenarios"][scenario]["lab"];
                let lab = &resolved["labs"][lab.as_str().unwrap_or_default()];
                support::record(exercise, lab, &resolved["images"], is_limited)
            })
            .collect();
        let unrecorded: BTreeSet<_> = records.iter().flat_map(|one| &one.without).collect();
        let mut view = self.operation(&exam_place(key, id), &self.all_machines()?);
        for (name, value) in [
            ("id", json!(id)),
            ("language", json!(content.language)),
            ("certification", resolved["certification"]["title"].clone()),
            ("rules", exam::rules(declared, key, has_machines)),
            ("sections", sections.collect()),
            ("records", json!(records.iter().any(|one| one.is_on))),
            ("unrecorded", json!(unrecorded)),
            ("can-cut", json!(self.can_cut(&labs))),
            (
                "floats",
                json!(declared["timer"] == "floating" && self.desktop.has_timer()),
            ),
            ("problems", json!(self.exam_problems(&content, declared))),
            ("needs", self.exam_needs(&content, declared)?),
            ("open", json!(reference)),
            ("own", json!(own.is_some())),
            ("begun", json!(has_begun)),
            ("attempts", json!(attempts)),
        ] {
            view[name] = value;
        }
        Ok(view)
    }

    fn all_machines(&self) -> Result<Inventory> {
        // Nobody else waits for what the environments take to answer.
        let has_problems = !self.lab_problems.lock().unwrap().is_empty();
        Ok(match has_problems {
            true => self.inventory(&lab::all(&self.paths)?),
            false => Inventory::default(),
        })
    }

    fn exam_problems(&self, content: &Content, declared: &Value) -> Vec<&'static str> {
        let resolved = &content.resolved;
        let computers = self.environments.computers();
        let mut problems = Vec::new();
        for (_, exercise) in choice::possible_exercises(resolved, declared) {
            let mut found = support::problems(resolved, exercise, &computers);
            if !found.is_empty() {
                let unsuited = self.unsuited(resolved, exercise, &found);
                if !unsuited.is_empty() {
                    found = unsuited;
                }
            }
            for problem in found {
                if !problems.contains(&problem) {
                    problems.push(problem);
                }
            }
        }
        problems
    }

    /// Why an exercise that can be practised cannot be in an exam, if it is because of where it happens.
    fn unsuited(
        &self,
        resolved: &Value,
        exercise: &Value,
        found: &[&'static str],
    ) -> Vec<&'static str> {
        // Connecting the account would not be enough.
        if found.contains(&"cloud") {
            return vec!["exam-account"];
        }
        let mut reasons = Vec::new();
        for provider in self.environments.iter() {
            let reason = match provider.kind() {
                Kind::Container => "exam",
                Kind::Computer => "exam-account",
            };
            let missing = support::problems_in(resolved, exercise, provider, &self.environments);
            if missing.is_empty() && !reasons.contains(&reason) {
                reasons.push(reason);
            }
        }
        reasons
    }

    /// The most that it could need. Only one of its labs is on at the same time, but all of them
    /// exist, with two points for each starting point.
    fn exam_needs(&self, content: &Content, declared: &Value) -> Result<Value> {
        let resolved = &content.resolved;
        let most = list(&declared["sections"]).iter().map(choice::most_tasks);
        let most: usize = most.sum();
        let mut scenarios = BTreeMap::new();
        for (_, exercise) in choice::possible_exercises(resolved, declared) {
            let scenario = exercise["scenario"].as_str().unwrap_or_default();
            let starts = scenarios.entry(scenario).or_insert(0);
            // Those that share the machines have the same points.
            let is_shared = declared["shared-machines"] == true;
            if *starts == 0 || (!is_shared && *starts < most as u64) {
                *starts += 1;
            }
        }
        if scenarios.is_empty() {
            return Ok(Value::Null);
        }
        // It is made as `create_lab` does.
        let computers = self.environments.computers();
        let preferred = &self.settings()?["environment"];
        let mut places = BTreeMap::new();
        for (_, exercise) in choice::possible_exercises(resolved, declared) {
            let scenario = exercise["scenario"].as_str().unwrap_or_default();
            let place = computers.in_order(resolved, exercise, preferred);
            places.entry(scenario).or_insert(place.first().copied());
        }
        let remote = places.values().flatten();
        let remote: BTreeSet<_> = remote
            .map(|place| place.is_remote().then(|| place.name()))
            .collect();
        let labs = scenarios.iter().map(|(scenario, exercises)| {
            let id = &resolved["scenarios"][*scenario]["lab"];
            (
                &resolved["labs"][id.as_str().unwrap_or_default()],
                *exercises,
                places.get(scenario).copied().flatten(),
            )
        });
        let labs: Vec<(&Value, u64, Option<&dyn Provider>)> = labs.collect();
        let keeps = |place: &Option<&dyn Provider>| place.is_none_or(Provider::keeps_memory);
        let needs = labs
            .iter()
            .map(|(lab, _, place)| minimum(&self.paths, lab, &resolved["images"], *place));
        let needs: Vec<_> = needs.collect();
        let (memory, processors) = needs.iter().fold((0, 0), |most, needs| {
            (most.0.max(needs.memory_mib), most.1.max(needs.processors))
        });
        let disk = labs
            .iter()
            .zip(&needs)
            .map(|((_, exercises, place), needs)| {
                let of_points = if keeps(place) {
                    2 * exercises * needs.memory_mib
                } else {
                    0
                };
                needs.disk_mib + of_points
            });
        let disk: u64 = disk.sum();
        let images = labs.iter().map(|(lab, _, place)| (*lab, *place));
        let missing = self.missing_images(resolved, images);
        Ok(json!({
            // Nothing if it is this computer.
            "environments": remote,
            "memory-mib": memory,
            "processors": processors,
            "disk-mib": disk,
            "first-disk-mib": disk + missing.disk_mib,
            "download-mib": missing.download_mib,
        }))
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
        let mut filled = BTreeMap::new();
        let mut values = json!({});
        for (scenario, exercises) in scenarios {
            let known = &attempt.content["values"][scenario];
            let known = match known.is_null() {
                true => None,
                false => Some(serde_json::from_value::<Groups>(known.clone())?),
            };
            let sitting = Sitting {
                attempt: attempts::refer(&self.store, attempt.id)?,
                exam: attempt.exam.clone(),
                tasks: Vec::new(),
                shared: is_shared,
                is_over: false,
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
                self.prepare_tasks(&mut lab, group, attempt, work)?;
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
        for id in order::sorted(&lab.content["exercises"], group) {
            self.run_steps(lab, &lab.exercise(&id)["prepare"], Some(&id), work)?;
        }
        let group = group.iter();
        let own = group.clone().map(|id| procedure::programs(&lab.filled(id)));
        let limited = procedure::limited(&attempt.content["tool-limits"]);
        self.record_procedure(lab, &own.flatten().chain(limited).collect())?;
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
            attempt: lab.sitting()?.attempt.clone(),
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

    /// Deletes an attempt that has not begun, with its labs. The preparation of one that could not be
    /// forgotten has ended, and otherwise nothing else can be done with it.
    pub fn discard_exam(self: &Arc<Self>, id: i64) -> Result<()> {
        let unbegun = move |app: &App| {
            let attempt = exam::read(&app.store, id)?;
            match attempt.state.phase {
                Phase::Preparing | Phase::Ready => Ok(attempt),
                _ => Err(Error::new(Code::InvalidRequest, id)),
            }
        };
        let attempt = unbegun(self)?;
        self.operate_exam("exam-discard", &attempt, move |app, work| {
            // Another page can have begun it just before.
            unbegun(app)?;
            app.discard(id, work)
        })
    }

    fn discard(&self, id: i64, work: &Work) -> Result<()> {
        self.destroy_exam_labs(id, work)?;
        exam::forget(&self.store, id)?;
        self.events.changed("exam");
        Ok(())
    }

    pub(super) fn destroy_exam_labs(&self, id: i64, work: &Work) -> Result<()> {
        for lab in self.known_exam_labs(id)? {
            self.destroy_exam_lab(&lab, work);
        }
        Ok(())
    }

    /// Deletes a lab that its exam no longer needs. One that cannot be deleted does not stop the exam, and
    /// stays apart from it.
    pub(super) fn destroy_exam_lab(&self, lab: &Lab, work: &Work) {
        if let Err(left) = self.destroy_lab(lab, work) {
            work.log(&left.to_string());
            // If not even this can be written, the next start does it.
            let _ = self.leave_behind(&lab.id);
        }
    }

    pub(super) fn operate_exam(
        self: &Arc<Self>,
        kind: &'static str,
        attempt: &Attempt,
        work: impl FnOnce(&App, &Work) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let turn = self.reserve_exam(attempt)?;
        self.operate_exam_in(turn, kind, attempt, work);
        Ok(())
    }

    /// Reserves its labs. A change of the exam that needs them does it last, so it is only written down if
    /// nothing else is using them, and the other pages see both things at once.
    pub(super) fn reserve_exam(self: &Arc<Self>, attempt: &Attempt) -> Result<Reservation> {
        self.reserve(&exam_place(&attempt.certification, &attempt.exam))
    }

    /// The same with its labs already reserved for it.
    pub(super) fn operate_exam_in(
        self: &Arc<Self>,
        turn: Reservation,
        kind: &'static str,
        attempt: &Attempt,
        work: impl FnOnce(&App, &Work) -> Result<()> + Send + 'static,
    ) {
        let title = attempt.content["title"].as_str();
        let title = title.unwrap_or(&attempt.exam).to_string();
        self.operate_in(turn, kind, title, work);
    }

    /// The same as soon as nothing else is using its labs, unless the exam has gone on to another phase.
    pub(super) fn operate_when_free(
        self: &Arc<Self>,
        kind: &'static str,
        attempt: Attempt,
        work: impl Fn(&App, &Work) -> Result<()> + Copy + Send + 'static,
    ) {
        let app = self.clone();
        let (id, phase) = (attempt.id, attempt.state.phase);
        let is_wanted = move |app: &App| {
            let clock = exam::clock(&app.store, id);
            clock.is_ok_and(|clock| clock.is_some_and(|clock| clock.phase == phase))
        };
        // What was using them can have changed the phase just before it left them.
        let work = move |app: &App, tools: &Work| match is_wanted(app) {
            true => work(app, tools),
            false => Ok(()),
        };
        // Says whether it has to be asked again.
        let is_busy = move || {
            is_wanted(&app)
                && !app.closing.load(Ordering::Relaxed)
                && app
                    .operate_exam(kind, &attempt, work)
                    .is_err_and(|error| error.code == Code::Busy)
        };
        if is_busy() {
            thread::spawn(move || {
                while is_busy() {
                    thread::sleep(TICK);
                }
            });
        }
    }
}
