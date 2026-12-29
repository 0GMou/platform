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
use crate::attempts;
use crate::error::Result;
use crate::exam::{self, Clock};
use crate::labs::lab::{self, Lab};

/// The longest extra time, which doubles it.
const MOST_EXTRA: i64 = 100;

impl App {
    fn exam_labs(&self, id: i64) -> Result<Vec<Lab>> {
        let mut own = Vec::new();
        for lab in lab::all(&self.paths)? {
            if self.sat_in(&lab)? == Some(id) {
                own.push(lab);
            }
        }
        Ok(own)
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
