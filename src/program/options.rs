//! The options of the program.

use std::path::PathBuf;

use super::guard;

pub const HELP: &str = "\
Usage: platform [options]

  --folder <path>   Where to keep everything. By default, the folder of the system.
  --port <number>   Port of this computer to use. By default, any free one.
  --no-browser      Print the address instead of opening it, and keep running without pages.
  --test <folder>   Try the exercises of the catalog of a folder, with machines of its own, and print how
                    each one goes. It ends with an error if any of them fails.
  --only <name>     The certification to try, or one of its exercises: certification/exercise.
  --close           Close the application that is open, as its button does, and wait until it ends.
  --erase           Delete everything that it has made: labs, images, keys, progress and backups.
  --help            Show this help.
  --version         Show the version.
";

#[derive(Default)]
pub struct Options {
    pub folder: Option<PathBuf>,
    pub port: u16,
    pub no_browser: bool,
    pub only: Option<String>,
    pub task: Task,
}

/// What this run is for.
#[derive(Default)]
pub enum Task {
    #[default]
    Open,
    Guard,
    Close,
    Erase,
    Test(PathBuf),
}

/// Reads what the program is started with. There is nothing else to do if it only asks for a text.
pub fn read(mut arguments: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or(format!("{argument} needs a value."));
        match argument.as_str() {
            "--folder" => options.folder = Some(value()?.into()),
            "--port" => {
                options.port = value()?.parse().map_err(|_| "The port is not a number.")?;
            }
            "--no-browser" => options.no_browser = true,
            "--close" => options.task = Task::Close,
            "--erase" => options.task = Task::Erase,
            "--test" => options.task = Task::Test(value()?.into()),
            "--only" => options.only = Some(value()?),
            guard::OPTION => options.task = Task::Guard,
            "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            "--version" => {
                println!("{}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            other => return Err(format!("Unknown option: {other}")),
        }
    }
    Ok(Some(options))
}
