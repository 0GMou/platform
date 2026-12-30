//! A process that waits until the application ends, to do what it could not do if it was killed.

use std::io::Read;
use std::path::Path;
use std::process::ChildStdin;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use super::folder::{ADDRESS, HANDOVER, lock};
use super::start_again;
use crate::app::App;
use crate::error::{Code, Result};
use crate::paths::read;

/// Option with which the application starts its own guard. It is not for people.
pub const OPTION: &str = "--guard";
/// Where the last guard says what it is doing, or how it ended.
pub const RECORD: &str = "guard";
/// What the guard hears when everything has ended well.
pub const GOODBYE: &[u8] = b"bye";
/// How long the guard goes on trying to stop what another computer has on, and the time between tries,
/// each time longer.
const LIMIT: Duration = Duration::from_secs(12 * 60 * 60);
const PAUSES: (Duration, Duration) = (Duration::from_secs(15), Duration::from_secs(10 * 60));

/// Nobody is looking, so it writes down how it ended. What it could not do is done in the next start.
pub fn run(root: &Path) {
    let end = watch(root, io::stdin(), App::open).unwrap_or_else(|error| error.to_string());
    let _ = fs::write(root.join(RECORD), end);
}

/// Starts a process that only waits. If this one is killed, it deletes what was halfway and saves the
/// machines that are on.
pub fn start(root: &Path) -> Option<ChildStdin> {
    start_again(root, OPTION).ok()?.stdin.take()
}

/// Waits until `application` says nothing more, and does what it left. Returns how it ended.
pub fn watch(
    root: &Path,
    mut application: impl Read,
    open: impl Fn(&Path) -> Result<Arc<App>>,
) -> Result<String> {
    let say = |what: &str| fs::write(root.join(RECORD), what);
    let address_file = root.join(ADDRESS);
    let address = || match read(&address_file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => None,
        address => Some(address.unwrap_or_default()),
    };
    let watched = address();
    let _ = say("waiting for the application to end");
    let mut heard = Vec::new();
    // It ends when the application ends, however that happens.
    let _ = application.read_to_end(&mut heard);
    if heard == GOODBYE {
        return Ok("the application ended well".into());
    }
    let begin = Instant::now();
    // If it is not known, it is not said: a new run has the lock, and nothing can be done here without it.
    let is_reopened = || match (&watched, address()) {
        (Some(watched), Some(address)) => !address.is_empty() && address != *watched,
        _ => false,
    };
    let mut pause = PAUSES.0;
    loop {
        let _ = say("waiting for the lock");
        let start = Instant::now();
        // The system can take a while to release the lock of a process that was killed.
        let kept = loop {
            let problem = match lock(root) {
                Ok(Some(lock)) => break lock,
                Ok(None) => Code::Busy.into(),
                Err(error) => error,
            };
            if is_reopened() {
                return Ok("the application was opened again, and the new run does it".into());
            }
            if start.elapsed() > HANDOVER {
                return Err(problem);
            }
            thread::sleep(Duration::from_millis(100));
        };
        let waited = start.elapsed().as_millis();
        let _ = say(&format!("stopping the labs, {waited} ms after the end"));
        let _ = fs::remove_file(&address_file);
        let stopped = open(root).and_then(|app| {
            app.stop_labs()?;
            Ok(app.is_anything_left())
        });
        let problem = match stopped {
            Ok(false) => return Ok(format!("done, with the lock {waited} ms after the end")),
            Ok(true) => "something is halfway".into(),
            Err(error) => error.to_string(),
        };
        // Another computer that cannot be reached now can be reached later, and so can the data that another
        // program has open. Meanwhile, the learner can open the application.
        drop(kept);
        if begin.elapsed() > LIMIT {
            return Ok(problem);
        }
        let _ = say(&format!("trying again in {} s: {problem}", pause.as_secs()));
        let rest = Instant::now();
        while rest.elapsed() < pause {
            if is_reopened() {
                return Ok("the application was opened again, and the new run does it".into());
            }
            thread::sleep(Duration::from_secs(1));
        }
        pause = (pause * 2).min(PAUSES.1);
    }
}
