// The interface is in the browser: on Windows there is no need for a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use platform::app::App;
use platform::error::{Code, Error, Result};
use platform::http::routes::{HEARTBEAT, Server};
use platform::{http, paths};

const HELP: &str = "\
Usage: platform [options]

  --folder <path>   Where to keep everything. By default, the folder of the system.
  --port <number>   Port of this computer to use. By default, any free one.
  --no-browser      Print the address instead of opening it, and keep running without pages.
  --help            Show this help.
  --version         Show the version.
";

/// Time without any open page after which the application closes.
const PATIENCE: Duration = Duration::from_secs(120);

#[derive(Default)]
struct Options {
    folder: Option<PathBuf>,
    port: u16,
    no_browser: bool,
}

fn main() -> ExitCode {
    let options = match read_options(env::args().skip(1)) {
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
    match run(&root, &options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            if !options.no_browser {
                show_failure(&root, &error);
            }
            ExitCode::FAILURE
        }
    }
}

fn read_options(
    mut arguments: impl Iterator<Item = String>,
) -> std::result::Result<Option<Options>, String> {
    let mut options = Options::default();
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or(format!("{argument} needs a value."));
        match argument.as_str() {
            "--folder" => options.folder = Some(value()?.into()),
            "--port" => {
                options.port = value()?.parse().map_err(|_| "The port is not a number.")?;
            }
            "--no-browser" => options.no_browser = true,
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

fn run(root: &Path, options: &Options) -> Result<()> {
    fs::create_dir_all(root)?;
    let show = |address: &str| match options.no_browser {
        true => println!("{address}"),
        false => open(address),
    };
    // The system releases it even if the application is killed.
    let lock = File::create(root.join("lock"))?;
    let address_file = root.join("address");
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            show(&read_address(&address_file)?);
            return Ok(());
        }
        Err(TryLockError::Error(error)) => return Err(error.into()),
    }
    let _ = fs::remove_file(&address_file);

    let app = App::open(root)?;
    let listener = http::bind(options.port)?;
    let server = Server {
        app: app.clone(),
        port: listener.local_addr()?.port(),
        session: paths::hexadecimal(&paths::random_bytes::<32>()),
        heartbeat: HEARTBEAT,
    };
    let address = server.entry();
    write_private(&address_file, &address)?;
    thread::spawn(move || http::serve(listener, move |request| server.respond(request)));
    show(&address);
    // Without internet it only leaves a line in the record.
    let _ = app.refresh();
    wait(&app, options.no_browser);
    let _ = fs::remove_file(&address_file);
    Ok(())
}

/// Waits until the learner closes the application or all its pages.
fn wait(app: &Arc<App>, without_pages: bool) {
    let mut last_seen = Instant::now();
    while !app.closing.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(200));
        if without_pages || app.is_busy() || app.events.are_listened() {
            last_seen = Instant::now();
        }
        if last_seen.elapsed() > PATIENCE {
            return;
        }
    }
    // Time for the last answers to arrive.
    thread::sleep(Duration::from_millis(300));
}

/// Another run may be starting and has not written its address yet.
fn read_address(file: &Path) -> Result<String> {
    for _ in 0..50 {
        match fs::read_to_string(file) {
            Ok(address) if !address.is_empty() => return Ok(address),
            _ => thread::sleep(Duration::from_millis(100)),
        }
    }
    Err(Error::new(Code::Busy, file.display()))
}

/// The address gives access to the application, so only its user can read it.
fn write_private(file: &Path, address: &str) -> Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(file)?;
    std::io::Write::write_all(&mut file, address.as_bytes())?;
    Ok(())
}

/// Opens an address or a file with the program that the system has for it.
fn open(target: &str) {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    let command = command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if command.spawn().is_err() {
        println!("{target}");
    }
}

/// Without a page or a console, a file is the only way to say what has happened.
fn show_failure(root: &Path, error: &Error) {
    let file = root.join("failure.txt");
    if fs::write(&file, format!("{error}\r\n")).is_ok() {
        open(&file.to_string_lossy());
    }
}
