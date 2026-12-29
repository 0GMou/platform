//! Runs a program that could never end.

use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const PAUSE: Duration = Duration::from_millis(10);
/// The most that is read of what a program says. What runs in a container could never stop.
const OUTPUT_LIMIT: u64 = 64 * 1024 * 1024;

/// What a program has said and its exit code, if it ended in time.
pub struct Said {
    pub code: Option<i32>,
    pub output: Vec<u8>,
    pub errors: String,
}

/// Runs a program with something to read, and does not wait more than the limit.
pub fn run(mut command: Command, input: &[u8], limit: Duration) -> io::Result<Said> {
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut process = command.spawn()?;
    let mut stdin = process.stdin.take().expect("it is piped");
    let input = input.to_vec();
    // It can end without having read it.
    thread::spawn(move || stdin.write_all(&input));
    fn collect(source: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
        thread::spawn(move || {
            let mut content = Vec::new();
            let _ = source.take(OUTPUT_LIMIT).read_to_end(&mut content);
            content
        })
    }
    let output = collect(process.stdout.take().expect("it is piped"));
    let errors = collect(process.stderr.take().expect("it is piped"));
    let start = Instant::now();
    let mut pause = Duration::from_millis(1);
    let code = loop {
        if let Some(status) = process.try_wait()? {
            break Some(status.code().unwrap_or(-1));
        }
        if start.elapsed() > limit {
            let _ = process.kill();
            let _ = process.wait();
            break None;
        }
        thread::sleep(pause);
        pause = (pause * 2).min(PAUSE);
    };
    let errors = errors.join().unwrap_or_default();
    Ok(Said {
        code,
        output: output.join().unwrap_or_default(),
        errors: String::from_utf8_lossy(&errors).trim().to_string(),
    })
}
