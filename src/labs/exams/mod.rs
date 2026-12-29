//! A mock exam from its preparation until its result. Each exercise has its own starting point, made
//! before the clock begins, and what the learner leaves in it is kept apart. So going from one to
//! another only takes a moment, and a mistake in one does not spoil the others.

mod before;
mod clock;
mod during;
mod end;
mod recover;
mod view;

use std::collections::BTreeSet;

use crate::app::App;
use crate::attempts;
use crate::error::Result;
use crate::exam::{self, Clock};
use crate::labs::lab::{self, Lab};

/// The longest extra time, which doubles it.
const MOST_EXTRA: i64 = 100;

impl App {
    /// The labs of an exam. It fails if a task has none and could be in one whose record cannot be read now:
    /// nobody has to take it for lost.
    fn exam_labs(&self, id: i64) -> Result<Vec<Lab>> {
        let (labs, unread) = lab::look(&self.paths)?;
        let own = self.labs_of(id, labs)?;
        match unread {
            Some(unread) if self.lacks_any(id, &own)? => Err(unread),
            _ => Ok(own),
        }
    }

    /// Those that can be read, for what goes on without the others.
    fn known_exam_labs(&self, id: i64) -> Result<Vec<Lab>> {
        self.labs_of(id, lab::all(&self.paths)?)
    }

    fn labs_of(&self, id: i64, labs: Vec<Lab>) -> Result<Vec<Lab>> {
        let mut own = Vec::new();
        for lab in labs {
            if self.sat_in(&lab)? == Some(id) {
                own.push(lab);
            }
        }
        Ok(own)
    }

    /// Whether some task that is not graded yet is in none of these labs.
    fn lacks_any(&self, id: i64, labs: &[Lab]) -> Result<bool> {
        let attempt = exam::read(&self.store, id)?;
        let sittings = labs.iter().filter_map(|lab| lab.exam.as_ref());
        let tasks = sittings.flat_map(|sitting| &sitting.tasks);
        let tasks: BTreeSet<&str> = tasks.map(|task| task.exercise.as_str()).collect();
        let mut exercises = exam::exercises(&attempt.content);
        Ok(exercises.any(|(position, id)| {
            !tasks.contains(id) && !attempt.state.results.contains_key(&position)
        }))
    }

    /// The attempt for which a lab was made, if it is of an exam that is still in the data.
    fn sat_in(&self, lab: &Lab) -> Result<Option<i64>> {
        match &lab.exam {
            Some(sitting) if !sitting.is_over => attempts::find(&self.store, &sitting.attempt),
            _ => Ok(None),
        }
    }

    /// Takes a lab away from its exam. The learner or the next start delete it.
    fn leave_behind(&self, id: &str) -> Result<()> {
        // Deleting it can have changed its record before it failed.
        let mut lab = self.lab(id)?;
        lab.sitting()?.is_over = true;
        lab.complete = false;
        lab.save(&self.paths)
    }

    /// The same if the exam has not ended, with its clock.
    pub(in crate::labs) fn exam_of(&self, lab: &Lab) -> Result<Option<(i64, Clock)>> {
        let Some(id) = self.sat_in(lab)? else {
            return Ok(None);
        };
        Ok(exam::clock(&self.store, id)?.map(|clock| (id, clock)))
    }
}
