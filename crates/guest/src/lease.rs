//! Turns the machine off when nobody uses it: the computer of the learner could have been turned off
//! without time to do it.

use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

const LOOK: Duration = Duration::from_secs(10);

struct State {
    busy: usize,
    is_held: bool,
    /// This clock does not count the time in which the machine is stopped or saved.
    used: Instant,
}

pub struct Lease(Mutex<State>);

/// The machine is not turned off while it exists.
pub struct Use<'a>(&'a Lease);

impl Lease {
    /// Without a limit, the machine stays on.
    pub fn new(limit: Option<Duration>, turn_off: impl Fn() + Send + 'static) -> Arc<Self> {
        let lease = Arc::new(Lease(Mutex::new(State {
            busy: 0,
            is_held: false,
            used: Instant::now(),
        })));
        if let Some(limit) = limit {
            let watched = lease.clone();
            thread::spawn(move || {
                loop {
                    thread::sleep(LOOK.min(limit));
                    if watched.is_over(limit) {
                        turn_off();
                    }
                }
            });
        }
        lease
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    fn is_over(&self, limit: Duration) -> bool {
        let mut state = self.lock();
        let is_over = state.busy == 0 && !state.is_held && state.used.elapsed() > limit;
        if is_over {
            state.used = Instant::now();
        }
        is_over
    }

    pub fn enter(&self) -> Use<'_> {
        let mut state = self.lock();
        state.busy += 1;
        state.is_held = false;
        Use(self)
    }

    /// The learner wants it on whatever happens. It lasts until the application uses it again.
    pub fn hold(&self) {
        self.lock().is_held = true;
    }
}

impl Drop for Use<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.busy -= 1;
        state.used = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_is_only_turned_off_when_nobody_uses_it() {
        let lease = Lease::new(None, || {});
        let limit = Duration::from_millis(20);
        let is_over = || {
            thread::sleep(limit * 2);
            lease.is_over(limit)
        };
        assert!(is_over());
        let using = lease.enter();
        assert!(!is_over());
        lease.hold();
        drop(using);
        assert!(!is_over());
        drop(lease.enter());
        assert!(is_over());
    }
}
