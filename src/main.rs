// The interface is in the browser: on Windows there is no need for a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::process::ExitCode;

use platform::paths;
use platform::program::options::{self, HELP, Task};
use platform::program::{folder, guard, helper, open, try_exercises};

fn main() -> ExitCode {
    if let Some(code) = helper::run() {
        return code;
    }
    let options = match options::read(env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => return ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    let Some(root) = options.folder.clone().or_else(paths::default_root) else {
        eprintln!("There is no folder for the data. Use --folder.");
        return ExitCode::FAILURE;
    };
    let is_right = match &options.task {
        Task::Open => open::run(&root, &options).map(|()| true),
        Task::Guard => {
            guard::run(&root);
            Ok(true)
        }
        Task::Close => folder::close(&root).map(|_| true),
        Task::Erase => folder::erase(&root).map(|()| true),
        Task::Test(catalog) => try_exercises(&root, catalog, options.only.as_deref()),
    };
    match is_right {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
