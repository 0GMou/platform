//! The application open: its page, and until when it stays.

use std::io::Write;
use std::net::TcpStream;
use std::path::Path;
use std::process::ChildStdin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use codes::hexadecimal;

use super::folder::{ADDRESS, CLOSE_REQUEST, HANDOVER, lock};
use super::options::Options;
use super::{guard, start_again};
use crate::app::App;
use crate::embedded::{languages, text};
use crate::error::{Code, Error, Result};
use crate::routes::{HEARTBEAT, Server};
use crate::{news, paths, system};

/// Time without any open page after which the application closes.
const PATIENCE: Duration = Duration::from_secs(120);
/// How often what has changed is copied. It is the most that a damaged disk could take.
const COPIES: Duration = Duration::from_secs(10 * 60);
/// Where a failure is said when there is no page.
pub const FAILURE: &str = "failure.txt";

/// Opens the application until the learner closes it, or shows the one that is already open.
pub fn run(root: &Path, options: &Options) -> Result<()> {
    serve(root, options).inspect_err(|error| {
        if !options.no_browser {
            show_failure(root, error);
        }
    })
}

fn serve(root: &Path, options: &Options) -> Result<()> {
    let show = |address: &str| match options.no_browser {
        true => println!("{address}"),
        false => show_page(address),
    };
    let address_file = root.join(ADDRESS);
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
    let listener = web_server::bind(options.port)?;
    let server = Server {
        app: app.clone(),
        port: listener.local_addr()?.port(),
        session: hexadecimal(&paths::random_bytes::<32>()),
        heartbeat: HEARTBEAT,
    };
    let address = server.entry();
    // The address gives access to the application. Without room for it there is still a page.
    let _ = paths::write_private(&address_file, address.as_bytes());
    thread::spawn(move || web_server::serve(listener, move |request| server.respond(request)));
    show(&address);
    app.watch_remote();
    app.watch_folders();
    app.finish_labs()?;
    // Whatever happens to an exam, it is in the application where the learner can see it and end it.
    let _ = app.go_on_with_exam();
    // Without internet it only leaves a line in the record.
    let _ = app.refresh();
    if let Some(address) = news::address() {
        app.look_for_news(address);
    }
    let guard = wait(&app, options.no_browser, root, COPIES);
    let _ = fs::remove_file(&address_file);
    // First of all, because saving the machines can take longer than the system waits when it goes off.
    app.save_copy();
    let result = app.stop_labs();
    // Without a goodbye, the guard goes on with what could not be done.
    if let Some(mut guard) = guard
        && result.is_ok()
        && !app.is_anything_left()
    {
        let _ = guard.write_all(guard::GOODBYE);
    }
    if app.is_erased.load(Ordering::Relaxed) {
        // This run has the files open until it ends.
        start_again(root, "--erase")?;
    }
    result
}

/// Whether there is someone at the address of a run.
fn answers(address: &str) -> bool {
    let place = address.strip_prefix("http://").unwrap_or_default();
    let place = place.split('/').next().unwrap_or_default();
    place
        .parse()
        .is_ok_and(|place| TcpStream::connect_timeout(&place, Duration::from_secs(1)).is_ok())
}

/// Waits until the learner closes the application or all its pages, and copies what changes meanwhile, once
/// in each `copies`. Returns the guard, which only exists when there have been labs.
pub fn wait(
    app: &Arc<App>,
    without_pages: bool,
    root: &Path,
    copies: Duration,
) -> Option<ChildStdin> {
    let mut guard = None;
    let mut last_seen = Instant::now();
    let mut copied = Instant::now();
    let request = root.join(CLOSE_REQUEST);
    while !app.closing.load(Ordering::Relaxed) && !request.exists() {
        thread::sleep(Duration::from_millis(200));
        if without_pages || app.is_busy() || app.events.are_listened() || app.has_exam_running() {
            last_seen = Instant::now();
        }
        if guard.is_none() && app.has_labs() {
            guard = guard::start(root);
        }
        if copied.elapsed() > copies {
            app.save_copy();
            copied = Instant::now();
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
fn show_page(target: &str) {
    if system::open(target).is_err() {
        println!("{target}");
    }
}

/// Without a page or a console, a file is the only way to say what has happened. Nobody knows yet which
/// language the learner wants.
fn show_failure(root: &Path, error: &Error) {
    // Nothing is written in a folder of someone else.
    let is_own = paths::admit(root).unwrap_or(false);
    let file = match is_own {
        true => root.join(FAILURE),
        false => env::temp_dir().join(FAILURE),
    };
    let name = format!("error.{}", error.code.name());
    let said = languages().map(|language| text(language, &name) + "\r\n\r\n");
    let said = said.collect::<String>();
    if fs::write(&file, format!("{said}{error}\r\n")).is_ok() {
        show_page(&file.to_string_lossy());
    }
}
