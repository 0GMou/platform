//! The questions of the application and their answers: a line with what it asks, what goes with it, and
//! another line with what is answered.

use std::fmt::Display;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use guest::{ANSWER_LIMIT, PATIENCE};
use serde_json::{Value, json};

use crate::Result;
use crate::lease::Lease;
use crate::system::System;

/// The longest question, without what goes with it.
const QUESTION_LIMIT: u64 = 16 * 1024 * 1024;

pub struct Agent {
    /// What only the application knows. Any user of the computer could reach the internal channel.
    pub secret: String,
    pub lease: Arc<Lease>,
    pub system: Arc<System>,
}

/// Something that the application says about what it asks.
pub fn text<'a>(request: &'a Value, name: &str) -> Result<&'a str> {
    let found = request[name].as_str();
    found.ok_or_else(|| format!("without {name}").into())
}

pub fn number(request: &Value, name: &str) -> Result<u64> {
    let found = request[name].as_u64();
    found.ok_or_else(|| format!("without {name}").into())
}

/// It takes the same time wherever the first difference is.
fn is_same(one: &str, other: &str) -> bool {
    let differences = one.bytes().zip(other.bytes());
    let differences = differences.fold(0, |all, (one, other)| all | (one ^ other));
    one.len() == other.len() && differences == 0
}

impl Agent {
    /// Answers one question.
    pub fn attend(&self, stream: impl Read + Write) -> io::Result<()> {
        let mut stream = BufReader::new(stream);
        let mut line = Vec::new();
        (&mut stream)
            .take(QUESTION_LIMIT)
            .read_until(b'\n', &mut line)?;
        let request: Value = serde_json::from_slice(&line)?;
        let said = request["secret"].as_str().unwrap_or_default();
        // Without it, nobody can be told from the application.
        if self.secret.is_empty() || !is_same(&self.secret, said) {
            return Ok(());
        }
        let size = request["size"].as_u64().unwrap_or(0);
        let mut content = Vec::new();
        (&mut stream).take(size).read_to_end(&mut content)?;
        if content.len() as u64 != size {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut answer = format!("{}\n", self.answer(request, content));
        // Half of it would be as if the machine had not answered.
        if answer.len() as u64 > ANSWER_LIMIT {
            answer = format!("{}\n", wrong(&"the answer is too large"));
        }
        let stream = stream.get_mut();
        stream.write_all(answer.as_bytes())?;
        stream.flush()
    }

    /// Answers what is asked in its input, one question in each line, without any channel. It is for the
    /// tests. What goes with a question is in it.
    pub fn ask(&self) -> Result<()> {
        for line in io::stdin().lines() {
            let request: Value = serde_json::from_str(&line?)?;
            let content = request["content"].as_str().unwrap_or_default().into();
            println!("{}", self.answer(request, content));
        }
        Ok(())
    }

    pub fn answer(&self, request: Value, content: Vec<u8>) -> Value {
        let using = self.lease.enter();
        let answer = match text(&request, "do") {
            // It lasts until something else is asked.
            Ok("hold") => {
                drop(using);
                self.lease.hold();
                return json!({});
            }
            Ok(action) => {
                let (action, system) = (action.to_string(), self.system.clone());
                let limit = Duration::from_secs(request["timeout"].as_u64().unwrap_or(0));
                within(limit.saturating_add(PATIENCE), move || {
                    system.answer(&action, &request, &content)
                })
            }
            Err(error) => Err(error),
        };
        answer.unwrap_or_else(|error| wrong(&error))
    }
}

/// Does something without waiting for it beyond a limit. What is looked at can be in a network folder whose
/// server does not answer, and nothing can cut that: it stays behind, and nobody uses the machine for it.
fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let (sender, done) = mpsc::channel();
    thread::Builder::new().spawn(move || sender.send(work()))?;
    done.recv_timeout(limit).map_err(|_| "it takes too long")?
}

fn wrong(error: &dyn Display) -> Value {
    json!({ "error": error.to_string() })
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream};

    use super::*;

    #[test]
    fn only_the_whole_secret_is_good() {
        assert!(is_same("", "") && is_same("abc", "abc"));
        for other in ["", "ab", "abd", "abcd"] {
            assert!(!is_same("abc", other) && !is_same(other, "abc"), "{other}");
        }
    }

    #[cfg(target_os = "linux")]
    fn system() -> System {
        System::new(std::path::Path::new("/nowhere"))
    }

    #[cfg(windows)]
    fn system() -> System {
        System {
            boot: String::new(),
            record: crate::windows::record::Record::new("nowhere".into()),
            access: None,
        }
    }

    /// What an agent with this secret says when it is asked something.
    fn asked(secret: &str, request: &Value) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let agent = Agent {
            secret: secret.into(),
            lease: Lease::new(None, || {}),
            system: Arc::new(system()),
        };
        near.write_all(format!("{request}\n").as_bytes()).unwrap();
        thread::scope(|scope| {
            scope.spawn(|| agent.attend(listener.accept().unwrap().0).unwrap());
            io::read_to_string(near).unwrap()
        })
    }

    #[test]
    fn without_the_secret_nobody_is_answered() {
        let answers = |secret: &str, request: Value| !asked(secret, &request).is_empty();
        let ask = |secret: &str| json!({ "do": "hold", "secret": secret });
        let without = || json!({ "do": "hold" });
        assert!(answers("abc", ask("abc")));
        assert!(!answers("abc", ask("abd")) && !answers("abc", without()));
        // Its own could be lost.
        assert!(!answers("", ask("")) && !answers("", without()));
    }

    #[test]
    fn what_does_not_end_is_not_waited_for() {
        let wait = |time: Duration| {
            move || {
                thread::sleep(time);
                Ok(())
            }
        };
        let (short, long) = (Duration::from_millis(1), Duration::from_secs(5));
        assert!(within(long, wait(short)).is_ok() && within(short, wait(long)).is_err());
        assert!(within(long, || Err::<(), _>("wrong".into())).is_err());
    }

    #[test]
    fn what_does_not_fit_in_an_answer_is_said() {
        let path = std::env::temp_dir().join(format!("answer-{}", std::process::id()));
        let look = |size: usize| -> Value {
            // Each of these bytes takes six in the answer.
            std::fs::write(&path, vec![1; size]).unwrap();
            let request = json!({ "do": "file", "path": path, "content": true, "secret": "abc" });
            let answer = asked("abc", &request);
            assert!(answer.len() as u64 <= ANSWER_LIMIT);
            serde_json::from_str(&answer).unwrap()
        };
        let [small, large] = [10, 3 * 1024 * 1024].map(look);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(small["content"].as_str().unwrap().len(), 10);
        assert_eq!(large, json!({ "error": "the answer is too large" }));
    }
}
