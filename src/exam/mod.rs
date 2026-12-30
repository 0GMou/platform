//! Attempts of the mock exams: what was asked, the time that is left, the answers and the result.

pub mod choice;
pub mod score;
mod state;
mod view;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use standard::certification::list;

use crate::attempts::{self, New};
use crate::engine::random::Random;
use crate::engine::{checks, procedure, questions};
use crate::error::{Code, Error, Result};
use crate::exercise;
use crate::library::Content;
use crate::paths::{now, random_bytes};
use crate::store::Store;
use score::Points;
pub use state::{Anchor, Graded, Phase, State, is_sound};
pub use view::{rules, view};

const KIND: &str = "exam";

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

/// Reads something of the attempt that has not ended, if there is one.
pub fn read_open<T>(store: &Store, read: impl Fn(&Open) -> Result<T>) -> Result<Option<T>> {
    loop {
        let Some(open) = open(store)? else {
            return Ok(None);
        };
        match read(&open) {
            // It has been forgotten meanwhile, and there can already be another one.
            Err(error) if error.code == Code::NotFound => {}
            read => return read.map(Some),
        }
    }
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

/// Fails while there is an exam that can still be answered.
pub fn refuse_unanswered(store: &Store) -> Result<()> {
    match open(store)? {
        Some(open) if clock(store, open.id)?.is_some_and(|clock| clock.phase != Phase::Grading) => {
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
    let state = match state::read(&state)? {
        (state, None) => state,
        // What the clock did meanwhile depends on what the exam says.
        _ => read_from(&connection, id)?.state,
    };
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
    let new = New {
        kind: KIND,
        certification: &content.key,
        source: id,
        version: &content.installed.current.version,
        language: &content.language,
        seed,
        content: own,
        result: Some(serde_json::to_string(&state)?),
    };
    attempts::start(store, new)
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
    let (state, left) = state::read(&state)?;
    attempt.state = state;
    if let Some(at) = left {
        attempt.leave_at(at);
    }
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

    fn sections(&self) -> &Value {
        &self.content["sections"]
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

    /// The first item of the section that begins when the time of this one ends, if any is left for it.
    pub fn coming_section(&self) -> Option<usize> {
        self.next_section().filter(|_| self.state.beyond > 0)
    }

    /// Leaves a section for the next one, whose first item is `next` and which begins now or after its
    /// rest. It can be because its time ended, maybe with the application closed.
    pub fn cross(&mut self, next: usize) -> Result<()> {
        let invalid = || Error::new(Code::InvalidRequest, "section");
        // Someone else can have asked for the same just before.
        if self.next_section() != Some(next) {
            return Err(invalid());
        }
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

    /// Whether the time that is running has ended, if there is one.
    fn is_over(&self) -> Option<bool> {
        let is_running = self.state.phase == Phase::Running;
        let deadline = self.state.deadline.filter(|_| is_running);
        deadline.map(|deadline| deadline <= now())
    }

    /// Fails if there is no time to do anything.
    pub fn check_running(&self) -> Result<()> {
        match self.is_over() {
            Some(false) => Ok(()),
            _ => Err(Error::new(Code::InvalidRequest, "time")),
        }
    }

    /// Fails unless the time has ended. That of the next section can have begun since it was looked at.
    pub fn check_over(&self) -> Result<()> {
        match self.is_over() {
            Some(true) => Ok(()),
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
        if self.state.phase != Phase::Resting && self.state.held.is_none() {
            self.check_running()?;
        }
        self.stop(now());
        Ok(())
    }

    /// Stops the clock in a moment, whatever it was counting.
    fn stop(&mut self, at: i64) {
        let state = &mut self.state;
        let left = |end: i64| (end - at).max(0);
        if state.phase == Phase::Resting {
            // That of the exam has already stopped.
            state.rest = state.rested.take().map(left);
        } else if state.held.take().is_none() {
            state.left = state.deadline.take().map(left);
        }
        state.phase = Phase::Paused;
    }

    /// The application was open until a moment. If the exam lets the clock stop, it stopped then, also if
    /// nobody closed anything, as when the computer goes off.
    fn leave_at(&mut self, at: i64) {
        let state = &self.state;
        let is_over = state.deadline.is_some_and(|deadline| deadline <= at);
        let can_go_on = match state.phase {
            // One that had ended is handed in.
            Phase::Running => !is_over || self.coming_section().is_some(),
            phase => phase == Phase::Resting,
        };
        if can_go_on && self.content["pausable"] == true {
            self.stop(at);
        }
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
        if let Some(rest) = self.state.rest.take() {
            self.state.rested = Some(now() + rest);
            self.state.phase = Phase::Resting;
            return Ok(());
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
            return self.cross(position);
        }
        self.state.place = position;
        self.state.visited.insert(position);
        Ok(())
    }

    /// Keeps an answer, which can be changed until the end. A blank one takes away the previous one.
    pub fn answer(&mut self, position: usize, answer: &Value) -> Result<()> {
        self.check_running()?;
        let item = self.items().get(position);
        let item = item.ok_or_else(|| Error::new(Code::NotFound, position))?;
        let is_closed = self.is_forward_only() && position != self.state.place;
        if is_closed || self.crosses(position) {
            return Err(Error::new(Code::InvalidRequest, position));
        }
        if questions::is_blank(answer) {
            self.state.answers.remove(&position);
            return Ok(());
        }
        // Whether it is right is not said to anyone yet.
        match item["kind"] == "question" {
            true => _ = questions::grade(&item["question"], answer)?,
            false if checks::can_have(&item["exercise"], answer) => {}
            false => return Err(Error::new(Code::InvalidRequest, position)),
        }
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
        self.state.rest = None;
        self.state.held = None;
        self.state.rested = None;
        self.state.phase = Phase::Grading;
        true
    }

    /// Nothing was done in an exercise.
    pub fn leave_blank(&mut self, position: usize) {
        self.miss(position, true);
    }

    fn miss(&mut self, position: usize, is_known: bool) {
        let missing = missing(&self.content["items"][position]["exercise"], is_known);
        self.state.results.insert(position, missing);
    }

    /// Calculates the result. Nobody knows how the exercises without a grading were, and then there is no
    /// score. Those that were never opened are blank, unless something was done in their machines from
    /// another one.
    pub fn finish(&mut self) {
        let is_shared = self.content["shared-machines"] == true;
        let scenario = |position: usize| &self.items()[position]["exercise"]["scenario"];
        let is_opened = |position: usize| {
            let mut visited = self.state.visited.iter();
            visited
                .any(|one| *one == position || (is_shared && scenario(*one) == scenario(position)))
        };
        let left = exercises(&self.content).map(|(position, _)| position);
        let left = left.filter(|position| !self.state.results.contains_key(position));
        let left: Vec<_> = left
            .map(|position| (position, !is_opened(position)))
            .collect();
        for (position, is_known) in left {
            self.miss(position, is_known);
        }
        let points: Vec<Points> = (0..self.items().len()).map(|at| self.points(at)).collect();
        let failed = procedure::fails(&self.breaches()) == Some(true);
        self.state.score = match self.is_partial() {
            true => Value::Null,
            false => score::score(&self.content, &points, failed).view(),
        };
        self.state.phase = Phase::Done;
        self.finished = Some(now());
    }

    /// Whether there is no score, because some exercise could not be graded or nobody knows if a limit
    /// that takes all the points away was broken.
    fn is_partial(&self) -> bool {
        let mut results = self.state.results.values();
        results.any(|graded| graded.result["ungraded"] == true)
            || procedure::fails(&self.breaches()).is_none()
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

/// What takes the place of the grading of an exercise that the learner has not even opened, or that
/// could not be graded.
fn missing(exercise: &Value, is_known: bool) -> Graded {
    let objectives = list(&exercise["objectives"]).iter();
    let results: Vec<_> = objectives
        .map(|objective| (is_known && checks::is_supported(objective)).then_some(false))
        .collect();
    let (points, maximum) = checks::score(exercise, &results);
    let objectives = results
        .iter()
        .map(|result| result.map(|achieved| json!({ "achieved": achieved, "reasons": [] })));
    Graded {
        result: json!({
            "objectives": objectives.collect::<Vec<_>>(),
            "blank": is_known,
            "ungraded": !is_known,
        }),
        points,
        maximum,
    }
}

/// Keeps what the learner has checked of the written works: for each one, the numbers of its points.
pub fn review(store: &Store, id: i64, checked: &Value) -> Result<()> {
    if !exercise::can_be_checked(checked) {
        return Err(Error::new(Code::InvalidRequest, "checked"));
    }
    change(store, id, |attempt| {
        attempt.state.review = checked.clone();
        Ok(())
    })
}

/// Attempts that have ended, from newest to oldest. The score is only there if the exam shows it.
pub fn history(store: &Store, certification: &str) -> Result<Vec<Value>> {
    let more = "kind, source AS exam, json_extract(content, '$.pass.maximum') AS maximum,
                json_extract(content, '$.pass.score') AS mark,
                CASE WHEN json_extract(content, '$.feedback') <> 'none'
                     THEN json_extract(result, '$.score.score') END AS points,
                CASE WHEN json_extract(content, '$.feedback') <> 'none'
                     THEN json_extract(result, '$.score.passed') END AS passed";
    let which = "finished_at IS NOT NULL";
    let mut all = attempts::history(store, KIND, certification, more, which)?;
    for attempt in &mut all {
        // The data has no other way to say yes or no.
        attempt["passed"] = json!(attempt["passed"].as_i64().map(|passed| passed != 0));
    }
    Ok(all)
}

/// Whether an attempt is of a mock exam.
pub fn is_one(store: &Store, id: i64) -> Result<bool> {
    attempts::is_of(store, KIND, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attempt(content: Value, state: State) -> Attempt {
        Attempt {
            id: 1,
            certification: String::new(),
            exam: String::new(),
            version: String::new(),
            content,
            started: 0,
            finished: None,
            state,
        }
    }

    #[test]
    fn nothing_is_answered_without_time() {
        let can_go_on = |phase, deadline: Option<i64>| {
            let state = State {
                phase,
                deadline,
                ..State::default()
            };
            attempt(Value::Null, state).check_running().is_ok()
        };
        assert!(can_go_on(Phase::Running, Some(now() + 60)));
        assert!(!can_go_on(Phase::Running, Some(now() - 1)));
        assert!(!can_go_on(Phase::Running, None));
        assert!(!can_go_on(Phase::Ready, Some(now() + 60)));
    }

    #[test]
    fn what_can_be_paused_is_left_as_it_was_when_it_was_last_open() {
        let content = |pausable: bool| {
            json!({
                "pausable": pausable,
                "navigation": "by-section",
                "sections": [{}, {}],
                "items": [{ "section": 0 }, { "section": 1 }],
            })
        };
        let seen = now() - 36_000;
        let left_in = |pausable, state: State| {
            let mut attempt = attempt(content(pausable), state);
            attempt.leave_at(seen);
            let state = attempt.state;
            assert!(
                state.phase != Phase::Paused || state.held.is_none() && state.deadline.is_none()
            );
            (state.phase, state.left, state.rest)
        };
        let running = |deadline, place| State {
            phase: Phase::Running,
            deadline: Some(deadline),
            place,
            ..State::default()
        };
        let going = running(seen + 60, 1);
        assert_eq!(
            left_in(true, going.clone()),
            (Phase::Paused, Some(60), None)
        );
        assert_eq!(left_in(false, going), (Phase::Running, None, None));
        // It was already stopped to get the machines ready.
        let held = State {
            phase: Phase::Running,
            left: Some(60),
            held: Some(seen - 5),
            ..State::default()
        };
        assert_eq!(left_in(true, held), (Phase::Paused, Some(60), None));
        let resting = State {
            phase: Phase::Resting,
            left: Some(600),
            rested: Some(seen + 60),
            ..State::default()
        };
        assert_eq!(left_in(true, resting), (Phase::Paused, Some(600), Some(60)));
        // What had ended before is handed in, unless another section was going to begin.
        assert_eq!(
            left_in(true, running(seen, 1)),
            (Phase::Running, None, None)
        );
        let mut ended = running(seen - 1, 0);
        ended.beyond = 600;
        assert_eq!(left_in(true, ended), (Phase::Paused, Some(0), None));
        // Nor does it change what is not in time.
        let ready = State {
            phase: Phase::Ready,
            ..State::default()
        };
        assert_eq!(left_in(true, ready), (Phase::Ready, None, None));
    }

    #[test]
    fn the_time_of_a_section_does_not_end_the_next_one() {
        let content = json!({
            "navigation": "by-section",
            "sections": [{ "duration-minutes": 1 }, { "duration-minutes": 1 }, {}],
            "items": [{ "section": 0 }, { "section": 1 }, { "section": 2 }],
        });
        let mut attempt = attempt(content, State::default());
        attempt.enter(0, now() - 60, 600);
        assert!(attempt.check_over().is_ok() && attempt.check_running().is_err());
        let next = attempt.coming_section().unwrap();
        attempt.cross(next).unwrap();
        // Whoever had seen it end just before does not end this one too.
        assert!(attempt.check_over().is_err() && attempt.cross(next).is_err());
        assert_eq!(attempt.state.place, next);
    }
}
