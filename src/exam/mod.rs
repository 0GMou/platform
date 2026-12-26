//! Attempts of the mock exams: what was asked, the time that is left, the answers and the result.

pub mod choice;
pub mod score;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use standard::certification::list;

use crate::engine::random::Random;
use crate::engine::{checks, procedure, questions};
use crate::error::{Code, Error, Result};
use crate::exercise::objectives_view;
use crate::library::Content;
use crate::markdown::render;
use crate::paths::{clock_offset, now, random_bytes, unique};
use crate::practice::{Closed, question_view};
use crate::store::Store;
use score::Points;

const KIND: &str = "exam";
/// This run of the application.
static RUN: LazyLock<String> = LazyLock::new(unique);
/// No moment nor length of an attempt is beyond this.
const FAR: i64 = 1 << 40;
/// What is said of a task whose machines are not ready yet.
const HEADING: [&str; 4] = ["kind", "id", "title", "section"];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// Its labs are being made.
    #[default]
    Preparing,
    /// The clock begins when the learner says so.
    Ready,
    Running,
    Paused,
    /// Between two sections. The learner goes on when they want, or when it ends.
    Resting,
    /// Handed in, and waiting for its result.
    Grading,
    Done,
}

/// What changes during an attempt. `positions` are those of its items.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct State {
    pub phase: Phase,
    /// Moment in which the time ends: that of the section if it has its own, or that of the exam. With
    /// the clock stopped there is none.
    pub deadline: Option<i64>,
    /// Seconds of the exam that are left after that moment, for the next sections.
    pub beyond: i64,
    /// Moment in which the rest ends.
    pub rested: Option<i64>,
    /// How much longer than for the others all the times are, as a percentage.
    pub extra: i64,
    /// Seconds that were left when the clock stopped.
    pub left: Option<i64>,
    /// The clock is stopped because the application is getting the machines ready. This is the last
    /// moment in which it was known to be doing it.
    pub held: Option<i64>,
    /// Moment in which it was handed in.
    pub handed: Option<i64>,
    /// Item being shown.
    pub place: usize,
    pub visited: BTreeSet<usize>,
    /// Those that the learner wants to look at again.
    pub marked: BTreeSet<usize>,
    pub answers: BTreeMap<usize, Value>,
    /// Times that the learner has taken a lab back to its start.
    pub restores: u64,
    /// The learner accepts that the whole computer is left without internet.
    pub whole_computer: bool,
    /// Grading of each exercise.
    pub results: BTreeMap<usize, Graded>,
    /// Machines in which each program with a limit in the exam has been used.
    pub usage: procedure::Usage,
    pub score: Value,
    /// What the learner has checked of each written work.
    pub review: Value,
    pub anchor: Option<Anchor>,
}

/// How the clock of the system was the last time that the attempt changed.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Anchor {
    pub run: String,
    /// How much it goes ahead of the one that nobody changes, in milliseconds.
    pub offset: i64,
    pub seen: i64,
}

impl State {
    /// If the clock of the system has been put at another time, the moments of the attempt move with it,
    /// so nobody gains nor loses time.
    fn follow_clock(&mut self) {
        let mut anchor = Anchor {
            run: RUN.clone(),
            offset: clock_offset(),
            seen: now(),
        };
        let moved = match &self.anchor {
            Some(old) if old.run == anchor.run => {
                let moved = (anchor.offset - old.offset) / 1000;
                // What is less than a second is not lost.
                anchor.offset = old.offset + moved * 1000;
                moved
            }
            // While it was closed nobody was looking, but the time does not go back.
            Some(old) => (anchor.seen - old.seen).min(0),
            None => 0,
        };
        let moments = [&mut self.deadline, &mut self.held, &mut self.rested];
        for moment in moments.into_iter().flatten() {
            *moment += moved;
        }
        self.anchor = Some(anchor);
    }

    fn is_sound(&self) -> bool {
        let anchor = self.anchor.as_ref();
        let moments = [
            self.deadline,
            self.held,
            self.rested,
            self.left,
            self.handed,
        ];
        let moments = moments.into_iter().flatten();
        let all = moments.chain([self.beyond, self.extra]);
        let mut all = all.chain(anchor.map(|anchor| anchor.seen));
        all.all(|one| (-FAR..FAR).contains(&one))
            && anchor
                .is_none_or(|anchor| anchor.offset.checked_abs().is_some_and(|o| o < FAR * 1000))
    }
}

fn read_state(text: &str) -> Result<State> {
    let mut state: State = serde_json::from_str(text)?;
    state.follow_clock();
    Ok(state)
}

/// Whether an attempt that comes from outside can be read, with its content and its state as texts.
pub fn is_sound(content: &Value, state: &str) -> bool {
    let items = list(&content["items"]).len();
    let state: Option<State> = serde_json::from_str(state).ok();
    state.is_some_and(|state| state.place < items && state.is_sound())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Graded {
    pub result: Value,
    pub points: f64,
    pub maximum: f64,
}

/// The time of an attempt that has not ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub phase: Phase,
    pub deadline: Option<i64>,
    pub left: Option<i64>,
    pub held: Option<i64>,
    pub rested: Option<i64>,
}

impl Clock {
    pub fn is_running(&self) -> bool {
        self.phase == Phase::Running && self.seconds() > 0
    }

    /// Seconds that are left.
    pub fn seconds(&self) -> i64 {
        let end = self.rested.or(self.deadline);
        let left = end.map(|end| end - now());
        left.or(self.left).unwrap_or(0).max(0)
    }
}

pub struct Attempt {
    pub id: i64,
    pub certification: String,
    pub exam: String,
    pub version: String,
    pub content: Value,
    pub started: i64,
    pub finished: Option<i64>,
    pub state: State,
}

/// An attempt that has not ended. There is only one at a time.
pub struct Open {
    pub id: i64,
    pub certification: String,
    pub exam: String,
}

pub fn open(store: &Store) -> Result<Option<Open>> {
    let connection = store.lock();
    let sql = "SELECT id, certification, source FROM attempts
               WHERE kind = ? AND finished_at IS NULL ORDER BY id";
    let found = connection.query_row(sql, [KIND], |row| {
        Ok(Open {
            id: row.get(0)?,
            certification: row.get(1)?,
            exam: row.get(2)?,
        })
    });
    Ok(found.optional()?)
}

/// Fails while there is an exam open, of any certification or of one.
pub fn refuse_open(store: &Store, certification: Option<&str>) -> Result<()> {
    match open(store)? {
        Some(open) if certification.is_none_or(|key| key == open.certification) => {
            Err(Error::new(Code::ExamOpen, open.exam))
        }
        _ => Ok(()),
    }
}

/// Fails for an attempt of practice while there is an exam of its certification: it could give away
/// the answers.
pub fn refuse_practice(store: &Store, attempt: i64) -> Result<()> {
    let sql = "SELECT certification FROM attempts WHERE id = ?";
    let connection = store.lock();
    let found = connection.query_row(sql, [attempt], |row| row.get::<_, String>(0));
    drop(connection);
    match found.optional()? {
        Some(certification) => refuse_open(store, Some(&certification)),
        None => Err(Error::new(Code::NotFound, attempt)),
    }
}

pub fn clock(store: &Store, id: i64) -> Result<Option<Clock>> {
    let connection = store.lock();
    let sql = "SELECT result FROM attempts WHERE id = ? AND kind = ? AND finished_at IS NULL";
    let state = connection.query_row(sql, (id, KIND), |row| row.get::<_, String>(0));
    let Some(state) = state.optional()? else {
        return Ok(None);
    };
    let state = read_state(&state)?;
    Ok(Some(Clock {
        phase: state.phase,
        deadline: state.deadline,
        left: state.left,
        held: state.held,
        rested: state.rested,
    }))
}

/// Decides what a new attempt asks, or takes it from another one of the same version.
pub fn start(
    store: &Store,
    content: &Content,
    id: &str,
    repeated: Option<&Attempt>,
) -> Result<i64> {
    let resolved = &content.resolved;
    let exam = resolved["exams"].get(id);
    let exam = exam.ok_or_else(|| Error::new(Code::NotFound, id))?;
    let seed = i64::from_le_bytes(random_bytes());
    let own = match repeated {
        Some(attempt) => attempt.content.clone(),
        None => {
            let mut own = exam.clone();
            own["items"] = json!(choice::items(resolved, exam, &mut Random::new(seed))?);
            own["blocks"] = resolved["certification"]["blocks"].clone();
            own["syllabus"] = resolved["certification"]["syllabus"].clone();
            // The certification can change before the attempt ends.
            for material in own["allowed-material"].as_array_mut().into_iter().flatten() {
                if let Some(document) = material["document"].as_str() {
                    material["text"] = resolved["reference"][document].clone();
                }
            }
            own
        }
    };
    let phase = match exercises(&own).next() {
        Some(_) => Phase::Preparing,
        None => Phase::Ready,
    };
    let state = State {
        phase,
        ..State::default()
    };
    let connection = store.lock();
    connection.execute(
        "INSERT INTO attempts
             (certification, kind, source, version, language, seed, content, started_at, result)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        (
            &content.key,
            KIND,
            id,
            &content.installed.current.version,
            &content.language,
            seed,
            own.to_string(),
            now(),
            serde_json::to_string(&state)?,
        ),
    )?;
    Ok(connection.last_insert_rowid())
}

/// The exercises of an attempt: their position and their id.
pub fn exercises(content: &Value) -> impl Iterator<Item = (usize, &str)> {
    let items = list(&content["items"]).iter().enumerate();
    items.filter_map(|(position, item)| Some((position, item["id"].as_str()?)))
}

pub fn read(store: &Store, id: i64) -> Result<Attempt> {
    read_from(&store.lock(), id)
}

fn read_from(connection: &Connection, id: i64) -> Result<Attempt> {
    let sql = "SELECT certification, source, version, content, started_at, finished_at, result
               FROM attempts WHERE id = ? AND kind = ?";
    let found = connection.query_row(sql, (id, KIND), |row| {
        let attempt = Attempt {
            id,
            certification: row.get(0)?,
            exam: row.get(1)?,
            version: row.get(2)?,
            content: Value::Null,
            started: row.get(4)?,
            finished: row.get(5)?,
            state: State::default(),
        };
        Ok((attempt, row.get::<_, String>(3)?, row.get::<_, String>(6)?))
    });
    let found = found.optional()?;
    let (mut attempt, content, state) = found.ok_or_else(|| Error::new(Code::NotFound, id))?;
    attempt.content = serde_json::from_str(&content)?;
    attempt.state = read_state(&state)?;
    Ok(attempt)
}

/// Changes an attempt. If the work fails, nothing changes.
pub fn change<T>(
    store: &Store,
    id: i64,
    work: impl FnOnce(&mut Attempt) -> Result<T>,
) -> Result<T> {
    // Nobody else can change it meanwhile.
    let connection = store.lock();
    let mut attempt = read_from(&connection, id)?;
    let result = work(&mut attempt)?;
    connection.execute(
        "UPDATE attempts SET content = ?, started_at = ?, finished_at = ?, result = ? WHERE id = ?",
        (
            attempt.content.to_string(),
            attempt.started,
            attempt.finished,
            serde_json::to_string(&attempt.state)?,
            id,
        ),
    )?;
    Ok(result)
}

/// Forgets an attempt that has not begun.
pub fn forget(store: &Store, id: i64) -> Result<()> {
    let sql = "DELETE FROM attempts WHERE id = ? AND kind = ? AND finished_at IS NULL";
    store.lock().execute(sql, (id, KIND))?;
    Ok(())
}

impl Attempt {
    fn items(&self) -> &[Value] {
        list(&self.content["items"])
    }

    pub fn is_forward_only(&self) -> bool {
        self.content["navigation"] == "forward-only"
    }

    fn section_of(&self, position: usize) -> &Value {
        let item = self.items().get(position);
        item.map_or(&Value::Null, |item| &item["section"])
    }

    /// Whether going to an item leaves behind a section to which there is no way back.
    pub fn crosses(&self, position: usize) -> bool {
        self.content["navigation"] != "free"
            && self.section_of(position) != self.section_of(self.state.place)
    }

    /// The first item of the next section.
    pub fn next_section(&self) -> Option<usize> {
        let place = self.state.place;
        (place..self.items().len()).find(|position| self.crosses(*position))
    }

    fn can_visit(&self, position: usize) -> bool {
        let place = self.state.place;
        match self.content["navigation"].as_str() {
            _ if position >= self.items().len() => false,
            Some("forward-only") => [place, place + 1].contains(&position),
            Some("by-section") => !self.crosses(position) || self.next_section() == Some(position),
            _ => true,
        }
    }

    /// Seconds of a time that the certification gives in minutes.
    fn seconds(&self, minutes: &Value) -> Option<i64> {
        let minutes = minutes.as_i64()?;
        Some(minutes * 60 * (100 + self.state.extra) / 100)
    }

    /// Begins the section of an item in a moment, with what is left of the exam.
    fn enter(&mut self, position: usize, at: i64, total: i64) {
        let section = self.section_of(position).as_u64().unwrap_or(0) as usize;
        let own = self.seconds(&self.sections()[section]["duration-minutes"]);
        let time = own.map_or(total, |own| own.min(total));
        self.state.deadline = Some(at + time);
        self.state.beyond = total - time;
        self.state.rested = None;
        self.state.phase = Phase::Running;
        self.state.place = position;
        self.state.visited.insert(position);
    }

    /// Leaves a section for the next one, which begins now or after its rest. It can be because its
    /// time ended, maybe with the application closed.
    pub fn cross(&mut self) -> Result<()> {
        let invalid = || Error::new(Code::InvalidRequest, "section");
        let next = self.next_section().ok_or_else(invalid)?;
        let deadline = self
            .state
            .deadline
            .filter(|_| self.state.phase == Phase::Running);
        let deadline = deadline.ok_or_else(invalid)?;
        let at = now().min(deadline);
        let total = deadline - at + self.state.beyond;
        let section = self.section_of(self.state.place).as_u64().unwrap_or(0) as usize;
        match self.seconds(&self.sections()[section]["break-minutes"]) {
            Some(rest) => {
                self.state.phase = Phase::Resting;
                self.state.place = next;
                self.state.deadline = None;
                self.state.left = Some(total);
                self.state.rested = Some(at + rest);
            }
            None => self.enter(next, at, total),
        }
        Ok(())
    }

    /// Ends the rest, before its time or because of it.
    pub fn go_on(&mut self) -> Result<()> {
        let rested = self
            .state
            .rested
            .ok_or_else(|| Error::new(Code::InvalidRequest, "rest"))?;
        let total = self.state.left.take().unwrap_or(0);
        self.enter(self.state.place, now().min(rested), total);
        Ok(())
    }

    /// Keeps whether the learner wants to look at an item again.
    pub fn mark(&mut self, position: usize, is_marked: bool) -> Result<()> {
        self.check_running()?;
        if position >= self.items().len() {
            return Err(Error::new(Code::NotFound, position));
        }
        match is_marked {
            true => self.state.marked.insert(position),
            false => self.state.marked.remove(&position),
        };
        Ok(())
    }

    /// Fails if there is no time to do anything.
    pub fn check_running(&self) -> Result<()> {
        let is_late = self.state.deadline.is_none_or(|deadline| deadline <= now());
        match self.state.phase {
            Phase::Running if !is_late => Ok(()),
            _ => Err(Error::new(Code::InvalidRequest, "time")),
        }
    }

    pub fn run(&mut self) -> Result<()> {
        if self.state.phase != Phase::Ready {
            return Err(Error::new(Code::InvalidRequest, "ready"));
        }
        let total = self.seconds(&self.content["duration-minutes"]).unwrap_or(0);
        self.started = now();
        self.enter(self.state.place, self.started, total);
        Ok(())
    }

    pub fn pause(&mut self) -> Result<()> {
        if self.content["pausable"] != true {
            return Err(Error::new(Code::InvalidRequest, "pausable"));
        }
        if self.state.held.is_none() {
            self.hold()?;
        }
        self.state.held = None;
        self.state.phase = Phase::Paused;
        Ok(())
    }

    /// Stops the clock while the application gets the machines ready. Meanwhile, the learner can do
    /// nothing but hand it in.
    pub fn hold(&mut self) -> Result<()> {
        self.check_running()?;
        self.state.left = self.state.deadline.take().map(|deadline| deadline - now());
        self.state.held = Some(now());
        Ok(())
    }

    /// The application is still getting them ready.
    pub fn keep_holding(&mut self) {
        self.state.held = self.state.held.map(|_| now());
    }

    /// The clock goes on from the last moment in which the application was known to be working. If it
    /// was killed, everything after that counts.
    pub fn let_go(&mut self) {
        if let Some(held) = self.state.held.take() {
            self.state.deadline = self.state.left.take().map(|left| held + left);
        }
    }

    pub fn resume(&mut self) -> Result<()> {
        if self.state.phase != Phase::Paused {
            return Err(Error::new(Code::InvalidRequest, "paused"));
        }
        self.state.deadline = self.state.left.take().map(|left| now() + left);
        self.state.phase = Phase::Running;
        Ok(())
    }

    /// Goes to an item, if the exam lets go there. In another section, its time begins.
    pub fn visit(&mut self, position: usize) -> Result<()> {
        self.check_running()?;
        if !self.can_visit(position) {
            return Err(Error::new(Code::InvalidRequest, position));
        }
        if self.crosses(position) {
            return self.cross();
        }
        self.state.place = position;
        self.state.visited.insert(position);
        Ok(())
    }

    /// Keeps an answer, which can be changed until the end. A blank one takes away the previous one.
    pub fn answer(&mut self, position: usize, answer: &Value) -> Result<()> {
        self.check_running()?;
        let question = self.items().get(position).map(|item| &item["question"]);
        let question = question.filter(|question| !question.is_null());
        let question = question.ok_or_else(|| Error::new(Code::NotFound, position))?;
        let is_closed = self.is_forward_only() && position != self.state.place;
        if is_closed || self.crosses(position) {
            return Err(Error::new(Code::InvalidRequest, position));
        }
        if questions::is_blank(answer) {
            self.state.answers.remove(&position);
            return Ok(());
        }
        // Whether it is right is not said to anyone yet.
        questions::grade(question, answer)?;
        self.state.answers.insert(position, answer.clone());
        Ok(())
    }

    /// Ends the time of the learner. Returns whether it had not ended before.
    pub fn hand_in(&mut self) -> bool {
        let phases = [Phase::Running, Phase::Paused, Phase::Resting];
        if !phases.contains(&self.state.phase) {
            return false;
        }
        // The application could have been closed when the time ended.
        let end = self.state.deadline.take().unwrap_or(i64::MAX);
        self.state.handed = Some(now().min(end));
        self.state.left = None;
        self.state.held = None;
        self.state.rested = None;
        self.state.phase = Phase::Grading;
        true
    }

    /// Calculates the result, once every exercise is graded.
    pub fn finish(&mut self) {
        for (position, _) in exercises(&self.content.clone()) {
            let blank = || blank(&self.content["items"][position]["exercise"]);
            self.state.results.entry(position).or_insert_with(blank);
        }
        let points: Vec<Points> = (0..self.items().len()).map(|at| self.points(at)).collect();
        let failed = procedure::fails(&json!(self.breaches()));
        self.state.score = score::score(&self.content, &points, failed).view();
        self.state.phase = Phase::Done;
        self.finished = Some(now());
    }

    fn breaches(&self) -> Vec<Value> {
        procedure::breaches(&self.content["tool-limits"], &self.state.usage)
    }

    fn fraction(&self, position: usize) -> Option<f64> {
        let answer = self.state.answers.get(&position)?;
        questions::grade(&self.items()[position]["question"], answer).ok()
    }

    fn points(&self, position: usize) -> Points {
        let item = &self.items()[position];
        if item["kind"] == "question" {
            return questions::points(&item["question"], self.fraction(position));
        }
        match self.state.results.get(&position) {
            Some(graded) if item["exercise"]["scored"] != false => (graded.points, graded.maximum),
            _ => (0.0, 0.0),
        }
    }
}

/// The grading of an exercise that the learner has not even opened.
fn blank(exercise: &Value) -> Graded {
    let objectives = list(&exercise["objectives"]).iter();
    let results: Vec<_> = objectives
        .map(|objective| checks::is_supported(objective).then_some(false))
        .collect();
    let (points, maximum) = checks::score(exercise, &results);
    let objectives = results
        .iter()
        .map(|result| result.map(|achieved| json!({ "achieved": achieved, "reasons": [] })));
    Graded {
        result: json!({ "objectives": objectives.collect::<Vec<_>>(), "blank": true }),
        points,
        maximum,
    }
}

/// What the learner knows of an exam before and during it.
pub fn rules(exam: &Value, certification: &str) -> Value {
    let html = |text: &Value| json!(text.as_str().map(|text| render(text, certification)));
    let mut rules = json!({ "instructions": html(&exam["instructions"]) });
    for name in [
        "title",
        "duration-minutes",
        "pass",
        "feedback",
        "pausable",
        "navigation",
        "timer",
        "internet",
        "reboot",
        "max-restores",
        "shared-machines",
        "tool-limits",
    ] {
        rules[name] = exam[name].clone();
    }
    let material = list(&exam["allowed-material"]).iter().map(|material| {
        json!({
            "id": material["id"],
            "kind": material["kind"],
            "title": material["title"],
            "url": material["url"],
            "html": html(&material["text"]),
        })
    });
    rules["allowed-material"] = material.collect();
    rules
}

/// What the page shows. During the exam it has nothing that gives an answer away, or that says that
/// something does not count.
pub fn view(store: &Store, id: i64) -> Result<Value> {
    let attempt = read(store, id)?;
    let state = &attempt.state;
    let mut view = json!({
        "id": id,
        "kind": KIND,
        "certification": attempt.certification,
        "exam": attempt.exam,
        "version": attempt.version,
        "title": attempt.content["title"],
        "started": attempt.started,
        "finished": attempt.finished,
        "phase": state.phase,
        "rules": rules(&attempt.content, &attempt.certification),
        "total": attempt.items().len(),
        "deadline": state.deadline,
        "left": state.left,
        "handed": state.handed,
        "restores": state.restores,
        "extra": state.extra,
        "exercises": exercises(&attempt.content).count(),
    });
    match state.phase {
        Phase::Running => {
            view["position"] = json!(state.place);
            view["section"] = attempt.section();
            attempt.close_material(&mut view["rules"]);
            view["items"] = attempt.overview();
            view["held"] = json!(state.held.is_some());
            view["item"] = attempt.item(state.place);
            if state.held.is_some() {
                // Reading it with the clock stopped would be time that the exam does not give.
                let item = view["item"].as_object_mut().into_iter();
                item.for_each(|item| item.retain(|name, _| HEADING.contains(&name.as_str())));
            }
        }
        Phase::Resting => {
            view["rested"] = json!(state.rested);
            view["next"] = attempt.section()["title"].clone();
            // Nothing can be consulted meanwhile.
            view["rules"]["allowed-material"] = json!([]);
        }
        Phase::Done => view["result"] = attempt.result(),
        _ => {}
    }
    Ok(view)
}

impl Attempt {
    fn sections(&self) -> &Value {
        &self.content["sections"]
    }

    /// The section of the current item, if the learner has to know when it ends.
    fn section(&self) -> Value {
        let section = self.section_of(self.state.place).as_u64().unwrap_or(0) as usize;
        let declared = &self.sections()[section];
        let next = self.next_section();
        json!({
            "title": declared["title"],
            "timed": declared["duration-minutes"].is_number() && self.state.beyond > 0,
            "next": next,
            "break-minutes": next.and(declared["break-minutes"].as_i64()),
        })
    }

    /// Leaves out what cannot be consulted in the current section.
    fn close_material(&self, rules: &mut Value) {
        let section = self.section_of(self.state.place).as_u64().unwrap_or(0) as usize;
        let Some(open) = self.sections()[section]["allowed-material"].as_array() else {
            return;
        };
        if let Some(material) = rules["allowed-material"].as_array_mut() {
            material.retain(|material| open.contains(&material["id"]));
        }
    }

    fn overview(&self) -> Value {
        let items = self.items().iter().enumerate().map(|(position, item)| {
            // Without a way back or forward, what comes next is a surprise, as in the real one.
            let is_known = self.state.visited.contains(&position)
                || !(self.is_forward_only() || self.crosses(position));
            json!({
                "kind": is_known.then_some(&item["kind"]),
                "title": is_known.then_some(&item["exercise"]["title"]),
                "visited": self.state.visited.contains(&position),
                "answered": self.state.answers.contains_key(&position),
                "marked": self.state.marked.contains(&position),
                "open": self.can_visit(position),
                "apart": self.crosses(position),
            })
        });
        items.collect()
    }

    fn item(&self, position: usize) -> Value {
        let item = &self.items()[position];
        let html =
            |text: &Value| json!(text.as_str().map(|text| render(text, &self.certification)));
        let mut view = match item["kind"] == "question" {
            true => {
                let mut view = question_view(&item["question"], &self.certification, None);
                view["given"] = json!(self.state.answers.get(&position));
                view["introduction"] = html(&item["introduction"]);
                view
            }
            false => {
                let exercise = &item["exercise"];
                json!({
                    "kind": "exercise",
                    "id": item["id"],
                    "title": exercise["title"],
                    "introduction": html(&exercise["introduction"]),
                    "statement": html(&exercise["statement"]),
                    "reboot": crate::exercise::restarts(exercise) || self.content["reboot"] == true,
                    "clean": exercise["clean"],
                    "applies": crate::labs::clean::is_needed(exercise),
                    "grading": exercise["grading"],
                    "tool-limits": exercise["tool-limits"],
                    "objectives": objectives_view(exercise, &Value::Null, &self.certification),
                })
            }
        };
        let section = item["section"].as_u64().unwrap_or(0) as usize;
        view["section"] = self.sections()[section]["title"].clone();
        view
    }

    /// The result, with as much detail as the exam wants.
    fn result(&self) -> Value {
        let feedback = self.content["feedback"].as_str().unwrap_or_default();
        let score = &self.state.score;
        let mut view = json!({
            "breaches": self.breaches(),
            "works": self.works(),
        });
        if feedback == "none" {
            return view;
        }
        view["score"] = score["score"].clone();
        view["passed"] = score["passed"].clone();
        if ["blocks", "full"].contains(&feedback) {
            let blocks = list(&self.content["blocks"]);
            let named = list(&score["blocks"]).iter().map(|own| {
                let block = blocks.iter().find(|block| block["id"] == own["id"]);
                json!({ "title": block.map(|block| &block["title"]), "share": own["share"] })
            });
            view["blocks"] = named.collect();
            let points = list(&self.content["syllabus"]);
            let named = list(&score["syllabus"]).iter().map(|own| {
                let point = points.iter().find(|point| point["id"] == own["id"]);
                let of = |name: &str| point.map(|point| &point[name]);
                json!({ "number": of("number"), "title": of("title"), "share": own["share"] })
            });
            view["syllabus"] = named.collect();
            let sections = list(&score["sections"]).iter().map(|own| {
                let position = own["section"].as_u64().unwrap_or(0) as usize;
                let title = &self.sections()[position]["title"];
                json!({ "title": title, "share": own["share"], "minimum": own["minimum"] })
            });
            view["sections"] = sections.collect();
        }
        if feedback == "full" {
            let items = (0..self.items().len()).map(|position| self.corrected(position));
            view["items"] = items.collect();
        }
        view
    }

    fn corrected(&self, position: usize) -> Value {
        let item = &self.items()[position];
        let mut view = self.item(position);
        if item["kind"] == "question" {
            let closed = Closed {
                answer: self.state.answers.get(&position),
                fraction: self.fraction(position),
            };
            let question = question_view(&item["question"], &self.certification, Some(closed));
            view["result"] = question["result"].clone();
            return view;
        }
        let exercise = &item["exercise"];
        if let Some(graded) = self.state.results.get(&position) {
            view["objectives"] = objectives_view(exercise, &graded.result, &self.certification);
            view["breaches"] = graded.result["breaches"].clone();
            view["blank"] = json!(graded.result["blank"] == true);
        }
        let (points, maximum) = self.points(position);
        view["points"] = json!(points);
        view["maximum"] = json!(maximum);
        let solution = exercise["solution"].as_str();
        view["solution"] = json!(solution.map(|text| render(text, &self.certification)));
        view
    }

    /// Written works that the learner reviews once the time has ended.
    fn works(&self) -> Value {
        let exercises = self
            .items()
            .iter()
            .map(|item| &item["exercise"]["deliverable"]);
        let works = std::iter::once(&self.content["deliverable"]).chain(exercises);
        let works = works.filter(|work| !work.is_null()).enumerate();
        let works = works.map(|(position, work)| {
            let mut work = work.clone();
            let text = work["instructions"].as_str().unwrap_or_default();
            work["instructions"] = json!(render(text, &self.certification));
            let minutes = work["minutes"].as_i64();
            let end = self.state.handed.zip(minutes);
            work["until"] = json!(end.map(|(handed, minutes)| handed + minutes * 60));
            work["checked"] = self.state.review[position].clone();
            work
        });
        works.collect()
    }
}

/// Keeps what the learner has checked of the written works: for each one, the numbers of its points.
pub fn review(store: &Store, id: i64, checked: &Value) -> Result<()> {
    let is_valid = list(checked)
        .iter()
        .all(|work| list(work).iter().all(Value::is_u64));
    if !checked.is_array() || !is_valid {
        return Err(Error::new(Code::InvalidRequest, "checked"));
    }
    change(store, id, |attempt| {
        attempt.state.review = checked.clone();
        Ok(())
    })
}

/// Attempts that have ended, from newest to oldest. The score is only there if the exam shows it.
pub fn history(store: &Store, certification: &str) -> Result<Vec<Value>> {
    let connection = store.lock();
    let mut query = connection.prepare_cached(
        "SELECT id, source, version, started_at, finished_at, json_extract(content, '$.title'),
                json_extract(content, '$.pass.maximum'),
                CASE WHEN json_extract(content, '$.feedback') <> 'none'
                     THEN json_extract(result, '$.score.score') END,
                CASE WHEN json_extract(content, '$.feedback') <> 'none'
                     THEN json_extract(result, '$.score.passed') END
         FROM attempts WHERE certification = ? AND kind = ? AND finished_at IS NOT NULL
         ORDER BY id DESC",
    )?;
    let attempts = query.query_map((certification, KIND), |row| {
        Ok(json!({
            "id": row.get::<_, i64>(0)?,
            "kind": KIND,
            "exam": row.get::<_, String>(1)?,
            "version": row.get::<_, String>(2)?,
            "started": row.get::<_, i64>(3)?,
            "finished": row.get::<_, i64>(4)?,
            "title": row.get::<_, Option<String>>(5)?,
            "maximum": row.get::<_, Option<f64>>(6)?,
            "points": row.get::<_, Option<f64>>(7)?,
            "passed": row.get::<_, Option<bool>>(8)?,
        }))
    })?;
    Ok(attempts.collect::<rusqlite::Result<_>>()?)
}

/// Whether an attempt is of a mock exam.
pub fn is_one(store: &Store, id: i64) -> Result<bool> {
    let connection = store.lock();
    let sql = "SELECT kind = ? FROM attempts WHERE id = ?";
    let found = connection.query_row(sql, (KIND, id), |row| row.get(0));
    Ok(found.optional()?.unwrap_or(false))
}
