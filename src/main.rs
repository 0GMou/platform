// The interface is in the browser: on Windows there is no need for a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::{File, TryLockError};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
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
  --test <folder>   Try the exercises of the catalog of a folder, with machines of its own, and print how
                    each one goes. It ends with an error if any of them fails.
  --only <name>     The certification to try, or one of its exercises: certification/exercise.
  --close           Close the application that is open, as its button does, and wait until it ends.
  --erase           Delete everything that it has made: labs, images, keys, progress and backups.
  --help            Show this help.
  --version         Show the version.
";

/// Time without any open page after which the application closes.
const PATIENCE: Duration = Duration::from_secs(120);
/// Longest time that a previous run may need to end, which includes saving its machines. Those of other
/// computers take longer.
const HANDOVER: Duration = Duration::from_secs(10 * 60);
/// How long the guard goes on trying to stop what another computer has on, and the time between tries,
/// each time longer.
const GUARD_LIMIT: Duration = Duration::from_secs(12 * 60 * 60);
const GUARD_PAUSES: (Duration, Duration) = (Duration::from_secs(15), Duration::from_secs(10 * 60));
/// Option with which the application starts its own guard. It is not for people.
const GUARD: &str = "--guard";
/// Where the last guard says what it is doing, or how it ended.
const GUARD_RECORD: &str = "guard";
/// File with which another run asks the open one to close.
const CLOSE_REQUEST: &str = "close";
/// Where a failure is said when there is no page.
const FAILURE: &str = "failure.txt";
/// Where the exercises are tried, apart from what the learner has.
const TRIALS: &str = "trials";
/// What the guard hears when everything has ended well.
const GOODBYE: &[u8] = b"bye";

#[derive(Default)]
struct Options {
    folder: Option<PathBuf>,
    port: u16,
    no_browser: bool,
    only: Option<String>,
    task: Task,
}

/// What this run is for.
#[derive(Default)]
enum Task {
    #[default]
    Open,
    Guard,
    Close,
    Erase,
    Test(PathBuf),
}

fn main() -> ExitCode {
    // This one runs as administrator, so it does nothing else that anyone could ask for.
    #[cfg(windows)]
    if let [option, port, secret] = &env::args().skip(1).collect::<Vec<_>>()[..]
        && option == platform::system::cut::OPTION
    {
        let served = port.parse().is_ok_and(|port| {
            let served = platform::system::cut::serve(port, secret);
            served.is_ok()
        });
        return if served {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    #[cfg(windows)]
    if let [option] = &env::args().skip(1).collect::<Vec<_>>()[..]
        && option == platform::labs::hyperv::prepare::OPTION
    {
        // The codes of the errors of Windows do not fit in what an ExitCode can say.
        std::process::exit(platform::labs::hyperv::prepare::serve());
    }
    #[cfg(windows)]
    if let [option, level] = &env::args().skip(1).collect::<Vec<_>>()[..]
        && option == platform::system::leaving::OPTION
    {
        return before_uninstalling(level);
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(code) = serve_machines() {
        return code;
    }
    if let Some(code) = enter_remote().or_else(enter_console) {
        return code;
    }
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
    let done = match &options.task {
        Task::Open => run(&root, &options).inspect_err(|error| {
            if !options.no_browser {
                show_failure(&root, error);
            }
        }),
        Task::Guard => {
            // Nobody is looking, so it writes down how it ended. What it could not do is done in the
            // next start.
            let end = guard(&root).unwrap_or_else(|error| error.to_string());
            let _ = fs::write(root.join(GUARD_RECORD), end);
            Ok(())
        }
        Task::Close => close(&root).map(drop),
        Task::Erase => erase(&root),
        Task::Test(catalog) => match test(&root.join(TRIALS), catalog, options.only.as_deref()) {
            Ok(false) => return ExitCode::FAILURE,
            done => done.map(drop),
        },
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Ends the run that is open and asks the learner. It ends with an error if it cannot be uninstalled.
#[cfg(windows)]
fn before_uninstalling(level: &str) -> ExitCode {
    use platform::system::leaving::{NOBODY, can_go};
    let goes = paths::default_root()
        .is_none_or(|root| close(&root).is_ok() && can_go(&root, level != NOBODY));
    match goes {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

/// What this program does for the machines when it is another one that starts it.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn serve_machines() -> Option<ExitCode> {
    use platform::labs::kvm;
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let served = match &arguments[..] {
        [option, folder] if option == kvm::network::OPTION => {
            kvm::network::serve(Path::new(folder))
        }
        [option, machine, port] if option == kvm::ENTER_OPTION => {
            let number = |text: &std::ffi::OsString| text.to_str()?.parse().ok();
            kvm::enter(number(machine)?, number(port)?)
        }
        _ => return None,
    };
    Some(match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    })
}

/// Takes the terminal of the learner to a machine of another computer.
fn enter_remote() -> Option<ExitCode> {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let [option, root, environment, machine, port] = &arguments[..] else {
        return None;
    };
    if option != platform::labs::ENTER_OPTION {
        return None;
    }
    let text = |argument: &std::ffi::OsString| argument.to_string_lossy().into_owned();
    let port = text(port).parse().ok()?;
    let entered = platform::labs::enter(Path::new(root), &text(environment), &text(machine), port);
    Some(match entered {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    })
}

/// Gives the terminal of the learner to the console of a machine.
fn enter_console() -> Option<ExitCode> {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let [option, root, environment, machine] = &arguments[..] else {
        return None;
    };
    if option != platform::labs::console::OPTION {
        return None;
    }
    let text = |argument: &std::ffi::OsString| argument.to_string_lossy().into_owned();
    let entered =
        platform::labs::console::enter(Path::new(root), &text(environment), &text(machine));
    Some(match entered {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", platform::labs::console::said(&error));
            ExitCode::FAILURE
        }
    })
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
            "--close" => options.task = Task::Close,
            "--erase" => options.task = Task::Erase,
            "--test" => options.task = Task::Test(value()?.into()),
            "--only" => options.only = Some(value()?),
            GUARD => options.task = Task::Guard,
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
    let show = |address: &str| match options.no_browser {
        true => println!("{address}"),
        false => open(address),
    };
    let address_file = root.join("address");
    let start = Instant::now();
    let _lock = loop {
        // Another run can be deleting it.
        fs::create_dir_all(root)?;
        if let Some(lock) = lock(root)? {
            break lock;
        }
        // Without an address, the other run is starting or ending.
        match fs::read_to_string(&address_file) {
            // One that was killed leaves its address, and the system can take a while to release its
            // lock.
            Ok(address) if answers(&address) => {
                show(&address);
                return Ok(());
            }
            _ if start.elapsed() > HANDOVER => {
                return Err(Error::new(Code::Busy, address_file.display()));
            }
            _ => thread::sleep(Duration::from_millis(100)),
        }
    };
    let _ = fs::remove_file(&address_file);
    let _ = fs::remove_file(root.join(CLOSE_REQUEST));

    let app = App::open(root)?;
    let listener = http::bind(options.port)?;
    let server = Server {
        app: app.clone(),
        port: listener.local_addr()?.port(),
        session: paths::hexadecimal(&paths::random_bytes::<32>()),
        heartbeat: HEARTBEAT,
    };
    let address = server.entry();
    // The address gives access to the application.
    paths::write_private(&address_file, address.as_bytes())?;
    thread::spawn(move || http::serve(listener, move |request| server.respond(request)));
    show(&address);
    app.watch_remote();
    app.watch_folders();
    app.go_on_with_exam()?;
    // Without internet it only leaves a line in the record.
    let _ = app.refresh();
    let guard = wait(&app, options.no_browser, root);
    let _ = fs::remove_file(&address_file);
    let result = app.stop_labs();
    // Without a goodbye, the guard goes on with what could not be done.
    if let Some(mut guard) = guard
        && result.is_ok()
        && !app.is_anything_left()
    {
        let _ = guard.write_all(GOODBYE);
    }
    if app.is_erased.load(Ordering::Relaxed) {
        // This run has the files open until it ends.
        start_again(root, "--erase")?;
    }
    result
}

/// Ends the run that is open, if there is one, and keeps the folder.
fn close(root: &Path) -> Result<Option<File>> {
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

/// Tries the exercises of a catalog. Only the images stay, for the next time.
fn test(root: &Path, catalog: &Path, only: Option<&str>) -> Result<bool> {
    fs::create_dir_all(root)?;
    let lock = lock(root)?.ok_or_else(|| Error::new(Code::Busy, root.display()))?;
    let app = App::open(root)?;
    let result = app.try_all(catalog, only, |line| println!("{line}"));
    let closed = app.stop_labs();
    drop(lock);
    result.and_then(|is_right| closed.map(|()| is_right))
}

/// Deletes all that the application has made, and nothing else that the folder has.
fn erase(root: &Path) -> Result<()> {
    if root.join(TRIALS).is_dir() {
        erase(&root.join(TRIALS))?;
    }
    let Some(lock) = close(root)? else {
        return Ok(());
    };
    let app = App::open(root)?;
    app.erase()?;
    let folders = app.paths.clone();
    // The files of the data are open until then.
    drop(app);
    for folder in folders.all() {
        paths::remove_folder(folder)?;
    }
    drop(lock);
    for file in ["address", GUARD_RECORD, FAILURE, "lock"] {
        let _ = fs::remove_file(root.join(file));
    }
    // It stays if there is something of the learner in it.
    let _ = fs::remove_dir(root);
    Ok(())
}

/// Keeps the folder for this run, unless another one has it. The system releases it even if the
/// application is killed.
fn lock(root: &Path) -> Result<Option<File>> {
    let path = root.join("lock");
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

/// Whether there is someone at the address of a run.
fn answers(address: &str) -> bool {
    let place = address.strip_prefix("http://").unwrap_or_default();
    let place = place.split('/').next().unwrap_or_default();
    place
        .parse()
        .is_ok_and(|place| TcpStream::connect_timeout(&place, Duration::from_secs(1)).is_ok())
}

/// Starts a process that only waits. If this one is killed, it deletes what was halfway and saves the
/// machines that are on.
fn start_guard(root: &Path) -> Option<ChildStdin> {
    start_again(root, GUARD).ok()?.stdin.take()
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

/// Returns how it ended.
fn guard(root: &Path) -> Result<String> {
    let say = |what: &str| fs::write(root.join(GUARD_RECORD), what);
    let address_file = root.join("address");
    let watched = fs::read_to_string(&address_file).unwrap_or_default();
    let _ = say("waiting for the application to end");
    let mut heard = Vec::new();
    // It ends when the application ends, however that happens.
    let _ = std::io::stdin().read_to_end(&mut heard);
    if heard == GOODBYE {
        return Ok("the application ended well".into());
    }
    let begin = Instant::now();
    let is_reopened = || {
        let address = fs::read_to_string(&address_file).unwrap_or_default();
        !address.is_empty() && address != watched
    };
    let mut pause = GUARD_PAUSES.0;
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
        let app = App::open(root)?;
        let stopped = app.stop_labs();
        if stopped.is_ok() && !app.is_anything_left() {
            return Ok(format!("done, with the lock {waited} ms after the end"));
        }
        // Another computer that cannot be reached now can be reached later. Meanwhile, the learner can
        // open the application.
        drop((app, kept));
        let problem = stopped.err().map(|error| error.to_string());
        let problem = problem.unwrap_or_else(|| "something is halfway".into());
        if begin.elapsed() > GUARD_LIMIT {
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
        pause = (pause * 2).min(GUARD_PAUSES.1);
    }
}

/// Waits until the learner closes the application or all its pages. Returns the guard, which only
/// exists when there have been labs.
fn wait(app: &Arc<App>, without_pages: bool, root: &Path) -> Option<ChildStdin> {
    let mut guard = None;
    let mut last_seen = Instant::now();
    let request = root.join(CLOSE_REQUEST);
    while !app.closing.load(Ordering::Relaxed) && !request.exists() {
        thread::sleep(Duration::from_millis(200));
        if without_pages || app.is_busy() || app.events.are_listened() || app.has_exam_running() {
            last_seen = Instant::now();
        }
        if guard.is_none() && app.has_labs() {
            guard = start_guard(root);
        }
        if last_seen.elapsed() > PATIENCE {
            return guard;
        }
    }
    // Time for the last answers to arrive.
    thread::sleep(Duration::from_millis(300));
    guard
}

/// Without a program that opens it, it is at least said.
fn open(target: &str) {
    if platform::system::open(target).is_err() {
        println!("{target}");
    }
}

/// Without a page or a console, a file is the only way to say what has happened.
fn show_failure(root: &Path, error: &Error) {
    let file = root.join(FAILURE);
    if fs::write(&file, format!("{error}\r\n")).is_ok() {
        open(&file.to_string_lossy());
    }
}
