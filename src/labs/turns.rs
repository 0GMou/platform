//! Turns to prepare something that several labs use. Those that need the same thing wait for whoever is
//! already preparing it, and the others do not.

use std::collections::BTreeSet;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::error::Result;

/// How often whoever waits looks whether it has to go on.
const PAUSE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct Turns {
    taken: Mutex<BTreeSet<String>>,
    freed: Condvar,
}

/// Nobody else has it while this exists.
pub struct Turn<'a> {
    turns: &'a Turns,
    name: String,
}

impl Turns {
    /// Waits until nobody has it. `goes_on` is only called while it waits, and can give up.
    pub fn take(&self, name: &str, goes_on: impl Fn() -> Result<()>) -> Result<Turn<'_>> {
        let mut taken = self.taken();
        while taken.contains(name) {
            goes_on()?;
            let waited = self.freed.wait_timeout(taken, PAUSE);
            taken = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        taken.insert(name.to_string());
        Ok(Turn {
            turns: self,
            name: name.to_string(),
        })
    }

    /// Waits as long as it takes.
    pub fn wait(&self, name: &str) -> Result<Turn<'_>> {
        self.take(name, || Ok(()))
    }

    fn taken(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.turns.taken().remove(&self.name);
        self.turns.freed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;

    #[test]
    fn only_those_of_the_same_thing_wait_and_they_can_give_up() {
        let turns = Turns::default();
        let first = turns.wait("one").unwrap();
        let _other = turns.take("two", || panic!("nobody has it")).unwrap();
        let tired = turns.take("one", || Err(Code::Cancelled.into()));
        assert!(tired.is_err_and(|error| error.code == Code::Cancelled));
        std::thread::scope(|scope| {
            let second = scope.spawn(|| turns.wait("one").map(drop));
            drop(first);
            second.join().unwrap().unwrap();
        });
    }
}
