//! A mock exam from its preparation until its result. Each exercise has its own starting point, made
//! before the clock begins, and what the learner leaves in it is kept apart. So going from one to
//! another only takes a moment, and a mistake in one does not spoil the others.

mod before;
mod clock;
mod during;
mod end;
mod recover;
mod view;

use crate::app::App;
use crate::error::Result;
use crate::labs::lab::{self, Lab};

/// The longest extra time, which doubles it.
const MOST_EXTRA: i64 = 100;

impl App {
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
}
