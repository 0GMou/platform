//! What changes during an attempt of a mock exam, and how its time follows the clock of the system.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use standard::certification::list;

use crate::engine::procedure;
use crate::error::Result;
use crate::paths::{clock_offset, now, unique};

/// This run of the application.
static RUN: LazyLock<String> = LazyLock::new(unique);
/// No moment nor length of an attempt is beyond this.
const FAR: i64 = 1 << 40;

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

impl Phase {
    /// Whether its clock has begun, so it can no longer be begun or discarded.
    pub fn has_begun(self) -> bool {
        !matches!(self, Phase::Preparing | Phase::Ready)
    }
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
    /// Seconds of the rest that were left when it was paused in it.
    pub rest: Option<i64>,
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
    /// Nobody is in the machines any more, and each one has a point with what was handed in.
    pub frozen: bool,
    /// Grading of each exercise.
    pub results: BTreeMap<usize, Graded>,
    /// What is known of the programs with a limit in the exam.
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
    /// so nobody gains nor loses time. If it was another run that changed it, this says the last moment in
    /// which that one was open.
    fn follow_clock(&mut self) -> Option<i64> {
        let mut anchor = Anchor {
            run: RUN.clone(),
            offset: clock_offset(),
            seen: now(),
        };
        let old = self.anchor.as_ref().filter(|old| old.run != anchor.run);
        let left = old.map(|old| old.seen.min(anchor.seen));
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
        left
    }

    fn is_sound(&self) -> bool {
        let anchor = self.anchor.as_ref();
        let moments = [
            self.deadline,
            self.held,
            self.rested,
            self.left,
            self.rest,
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

/// A state as it is now, and when it was left if this run has not changed it yet.
pub fn read(text: &str) -> Result<(State, Option<i64>)> {
    let mut state: State = serde_json::from_str(text)?;
    let left = state.follow_clock();
    Ok((state, left))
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
