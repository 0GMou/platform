//! What the program does each time that it is started. `main` calls each of these parts.

pub mod folder;
pub mod guard;
pub mod helper;
pub mod open;
pub mod options;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::{env, fs};

use crate::app::App;
use crate::error::{Code, Error, Result};

/// Tries the exercises of a catalog, apart from what the learner has. Only the images stay, for the next
/// time. It says whether all of them are right.
pub fn try_exercises(root: &Path, catalog: &Path, only: Option<&str>) -> Result<bool> {
    let root = root.join(folder::TRIALS);
    fs::create_dir_all(&root)?;
    let lock = folder::lock(&root)?.ok_or_else(|| Error::new(Code::Busy, root.display()))?;
    let app = App::open(&root)?;
    let result = app.try_all(catalog, only, |line| println!("{line}"));
    let closed = app.stop_labs();
    drop(lock);
    result.and_then(|is_right| closed.map(|()| is_right))
}

/// Starts another run with the same folder, which goes on when this one ends.
fn start_again(root: &Path, option: &str) -> Result<Child> {
    let mut command = Command::new(env::current_exe()?);
    command
        .args([option, "--folder"])
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command.spawn()?)
}
