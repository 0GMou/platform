//! The folder of the data, which only one run can have at once.

use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use super::{guard, open};
use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::paths;
use crate::system::permission;

/// Longest time that a previous run may need to end, which includes saving its machines. Those of other
/// computers take longer.
pub const HANDOVER: Duration = Duration::from_secs(10 * 60);
/// File with which another run asks the open one to close.
pub const CLOSE_REQUEST: &str = "close";
/// With the address of the run that is open.
pub const ADDRESS: &str = "address";
/// Where the exercises are tried, apart from what the learner has.
pub const TRIALS: &str = "trials";
const LOCK: &str = "lock";
/// Everything that is outside the folders of the application.
const FILES: [&str; 5] = [ADDRESS, CLOSE_REQUEST, guard::RECORD, open::FAILURE, LOCK];

/// Fails with a folder in which someone else has something that the application would delete.
fn admit(root: &Path) -> Result<()> {
    if paths::admit(root)? {
        return Ok(());
    }
    // A run that was killed when it was starting only leaves empty ones.
    let mut files = FILES.iter().map(|name| root.join(name));
    match files.find(|file| fs::metadata(file).is_ok_and(|data| data.len() > 0)) {
        Some(taken) => Err(Error::new(Code::FolderTaken, taken.display())),
        None => Ok(()),
    }
}

/// Keeps the folder for this run, unless another one has it. The system releases it even if the
/// application is killed. It fails with a folder that is of someone else.
pub fn lock(root: &Path) -> Result<Option<File>> {
    admit(root)?;
    let path = root.join(LOCK);
    let file = match File::create(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    match file.try_lock() {
        // The run that had it could have deleted the file, and then another one can have the new one.
        Ok(()) if !is_same(&file, &path) => Ok(None),
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Whether an open file is still the one of a path. Windows does not delete it while it is open.
#[cfg(unix)]
fn is_same(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let facts = |data: fs::Metadata| (data.dev(), data.ino());
    let own = file.metadata().map(facts).ok();
    own.is_some() && own == fs::metadata(path).map(facts).ok()
}

#[cfg(not(unix))]
fn is_same(_: &File, _: &Path) -> bool {
    true
}

/// Ends the run that is open, if there is one, and keeps the folder.
pub fn close(root: &Path) -> Result<Option<File>> {
    let request = root.join(CLOSE_REQUEST);
    let start = Instant::now();
    loop {
        // Creating the folder would leave something in a computer where it was never opened, or where
        // another run has just deleted it.
        if !root.is_dir() {
            return Ok(None);
        }
        if let Some(lock) = lock(root)? {
            let _ = fs::remove_file(request);
            return Ok(Some(lock));
        }
        if start.elapsed() > HANDOVER {
            return Err(Error::new(Code::Busy, root.display()));
        }
        // A run that is starting deletes it.
        match fs::write(&request, "") {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
            _ => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Deletes all that the application has made, and nothing else that the folder has.
pub fn erase(root: &Path) -> Result<()> {
    let trials = root.join(TRIALS);
    if trials.is_dir() {
        match paths::admit(&trials) {
            Ok(true) => erase(&trials)?,
            // The learner can have another one with that name.
            Err(error) if error.code != Code::FolderTaken => return Err(error),
            _ => {}
        }
    }
    let Some(lock) = close(root)? else {
        return Ok(());
    };
    let app = App::open(root)?;
    app.erase()?;
    let folders = app.paths.clone();
    // The learner can say no, and has been told what happens then.
    let _ = permission::take_back(&folders);
    // The files of the data are open until then.
    drop(app);
    for folder in folders.all() {
        paths::remove_folder(folder)?;
    }
    drop(lock);
    for file in FILES {
        let _ = fs::remove_file(root.join(file));
    }
    folders.leave()?;
    // It stays if there is something of the learner in it.
    let _ = fs::remove_dir(root);
    Ok(())
}
