//! Keeps the computer awake while there is work, as an installation that the learner leaves alone. It can
//! still be turned off, or its lid closed. In Linux the clock of the application stops while the computer
//! sleeps, so what has a limit goes on where it was.

use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_SYSTEM_REQUIRED, EXECUTION_STATE, SetThreadExecutionState,
};

/// Windows does not sleep by itself while it exists. It is for the thread that makes it.
pub struct Awake {
    before: EXECUTION_STATE,
}

impl Awake {
    pub fn start() -> Self {
        Awake {
            before: ask(ES_CONTINUOUS | ES_SYSTEM_REQUIRED),
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        ask(ES_CONTINUOUS | self.before);
    }
}

/// Returns what was asked for before.
fn ask(state: EXECUTION_STATE) -> EXECUTION_STATE {
    // SAFETY: it only receives a number.
    unsafe { SetThreadExecutionState(state) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_only_lasts_while_there_is_work() {
        let is_awake = || {
            let state = ask(ES_CONTINUOUS);
            ask(ES_CONTINUOUS | state);
            state & ES_SYSTEM_REQUIRED != 0
        };
        let work = Awake::start();
        // Another one inside does not end it.
        drop(Awake::start());
        assert!(is_awake());
        drop(work);
        assert!(!is_awake());
    }
}
