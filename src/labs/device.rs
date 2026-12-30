//! Talks with a machine through its console, as with a cable. It is the only way in to those in which no
//! program of the application can run, such as network devices. How each one speaks is in its image.

use std::collections::BTreeSet;
use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant};

use regex::Regex;
use screen::Screen;
use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::provider::Stream;
use crate::error::{Code, Error, Result};

/// Longest silence of each reading. After it, whatever was being written has ended.
pub const SILENCE: Duration = Duration::from_millis(300);
/// Silence after which the device is asked to say again what it waits for. It also accepts what it
/// proposes, if it was asking for a confirmation.
const NUDGE: Duration = Duration::from_secs(2);
/// The same after answering what it asks. A slow one would take what is written meanwhile as the answer of
/// its next question.
const ANSWER_NUDGE: Duration = Duration::from_secs(20);
/// Times that it is asked for nothing before stopping what it does.
const PATIENCE: u32 = 3;
/// Sessions that the learner can have open, each one inside the last one. A console that goes on the same
/// after closing so many never closes.
const SESSIONS: usize = 8;
/// Times that something is asked for until it says the same twice.
const READINGS: usize = 6;
/// Longest text that is kept of an answer.
const LIMIT: usize = 4 * 1024 * 1024;

const ENTER: &[u8] = b"\r";
/// What stops a program or leaves a menu, in almost any console.
const INTERRUPT: &[u8] = b"\x03";
/// What deletes a line that has not been sent yet. What the learner has left half written would be
/// obeyed. Unlike the other, it does not disturb a start.
const ERASE: &[u8] = b"\x15";
/// What ends it when the line is empty, in those that say nothing if they do not know it.
const LOG_OUT: &[u8] = b"\x04\r";
/// What ends a session in almost any device. Each one is for those that do not know the last one.
const WAYS_OUT: [&[u8]; 3] = [b"exit\r", b"quit\r", LOG_OUT];

/// How to talk with the machines of an image.
pub struct Shell {
    prompt: Regex,
    error: Option<Regex>,
    /// What looks like an error and is not.
    notice: Option<Regex>,
    begin: Vec<String>,
    /// Commands that keep its configuration when it is turned off.
    pub save: Vec<String>,
    /// Command that writes all of it.
    pub configuration: String,
    /// Command that writes the one with which it would start now, if it has one.
    pub saved: String,
    /// What it can ask before it admits commands, with what is answered.
    answers: Vec<(Regex, String)>,
    /// Users and passwords, in the order in which they are tried.
    credentials: Vec<[String; 2]>,
    pub start: Duration,
    /// It writes what it does while it starts, so silence is not enough to ask what it waits for. What is
    /// written before that would answer its first questions.
    pub tells: bool,
}

fn expression(written: &Value) -> Result<Regex> {
    let written = written.as_str().unwrap_or_default();
    Regex::new(written).map_err(|error| Error::new(Code::InvalidCertification, error))
}

/// Whether nothing of the application can run in the machines of an image, which only have their console.
pub fn is_device(image: &Value) -> bool {
    image["os"] == "other"
}

impl Shell {
    /// Whether an image says how to talk with its machines. Without it, only the learner does.
    pub fn is_in(image: &Value) -> bool {
        is_device(image) && image["shell"].is_object()
    }

    /// `more` are the users and passwords that it could have besides those of its image.
    pub fn of(image: &Value, more: &[Value]) -> Result<Self> {
        let shell = &image["shell"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let pair = |own: &Value| [text(&own["user"]), text(&own["password"])];
        let optional = |name: &str| match &shell[name] {
            Value::Null => Ok(None),
            written => expression(written).map(Some),
        };
        let own = Some(&image["credentials"]).filter(|own| own.is_object());
        let answers = list(&shell["answers"]).iter();
        let answers = answers.map(|one| Ok((expression(&one["when"])?, text(&one["write"]))));
        Ok(Shell {
            prompt: expression(&shell["prompt"])?,
            error: optional("error")?,
            notice: optional("notice")?,
            begin: strings(&shell["begin"]).map(str::to_string).collect(),
            configuration: text(&shell["configuration"]),
            saved: text(&shell["saved-configuration"]),
            save: strings(&shell["save"]).map(str::to_string).collect(),
            answers: answers.collect::<Result<_>>()?,
            credentials: own.into_iter().chain(more).map(pair).collect(),
            start: Duration::from_secs(shell["start-seconds"].as_u64().unwrap_or(600)),
            tells: false,
        })
    }
}

/// What the device waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    Command,
    User,
    Password,
    /// One of the answers of its image.
    Answer(usize),
}

pub struct Console<'a> {
    stream: Box<dyn Stream + 'a>,
    shell: &'a Shell,
    screen: Screen,
    /// Those that have already been seen. A new one is only believed after a silence, because it could
    /// be the middle of something longer.
    prompts: BTreeSet<String>,
    /// It has been asked for nothing, so more than one prompt can be on its way.
    is_nudged: bool,
    /// User or password that is tried next.
    turn: usize,
    /// It could be asking for the password of another user until then.
    has_said_user: bool,
    /// Passwords that it has asked for in this command.
    asked: usize,
    /// The command that has been written, if the device repeats what it reads.
    written: Option<String>,
    is_echoing: bool,
    /// How much there was to see after answering it. While there is no more, it is still thinking.
    seen: Option<usize>,
    /// Lines that there were then. What it asked in them must not be found again.
    answered: usize,
    /// What the learner has left in it can be interrupted.
    interrupts: bool,
    /// It can be writing by itself, so a notice can hide something new that it waits for. In any other one,
    /// what goes on is what it was asked for.
    is_noisy: bool,
    user_expression: Regex,
    password_expression: Regex,
    waiting_expression: Regex,
}

impl<'a> Console<'a> {
    /// The stream must give up each reading after `SILENCE`.
    pub fn new(stream: Box<dyn Stream + 'a>, shell: &'a Shell) -> Self {
        let expression = |written: &str| Regex::new(written).expect("it is written here");
        Console {
            stream,
            shell,
            screen: Screen::default(),
            prompts: BTreeSet::new(),
            is_nudged: false,
            turn: 0,
            asked: 0,
            has_said_user: false,
            written: None,
            is_echoing: false,
            seen: None,
            answered: 0,
            interrupts: false,
            is_noisy: false,
            user_expression: expression(r"(?i)(login|user ?name|user)\s*:\s*$"),
            password_expression: expression(r"(?i)password[^:]*:\s*$"),
            waiting_expression: expression(r"(?i)login:|\b(press|hit)\b.*\b(key|enter|return)\b"),
        }
    }

    /// Goes on until it admits commands, wherever the learner has left it.
    pub fn enter(&mut self, limit: Duration) -> Result<()> {
        let end = Instant::now() + limit;
        (self.interrupts, self.is_noisy) = (true, true);
        self.write(ERASE)?;
        self.write(ENTER)?;
        self.reach_prompt(end)?;
        self.interrupts = false;
        // The learner could be in the middle of a menu, or of a line.
        self.clear();
        self.write(INTERRUPT)?;
        self.write(ENTER)?;
        self.is_nudged = true;
        self.reach_prompt(end)?;
        self.leave_sessions(end)?;
        (self.turn, self.has_said_user) = (0, false);
        self.tell(ENTER)?;
        self.reach_prompt(end)?;
        // What it asks from here is for a command.
        self.has_said_user = true;
        for command in &self.shell.begin {
            let mut turn = 0;
            loop {
                self.turn = turn;
                self.asked = 0;
                let answer = self.order(command, end)?;
                // Some leave the order after a few wrong passwords, so it goes on with the next ones.
                if self.asked == 0 || !self.is_wrong(&answer) {
                    break;
                }
                turn += self.asked;
                self.clear();
            }
        }
        self.turn = 0;
        // What is not quiet now will not be while it is asked for things.
        self.is_noisy = self.listen()?;
        Ok(())
    }

    /// The same with one that is starting, which nothing should interrupt.
    pub fn greet(&mut self, limit: Duration) -> Result<()> {
        self.is_noisy = !self.shell.tells;
        self.write(ERASE)?;
        self.write(ENTER)?;
        self.reach_prompt(Instant::now() + limit)?;
        self.is_nudged = true;
        Ok(())
    }

    /// Ends what the learner has open until the console is at its beginning. A session with another device
    /// looks from here as one of its own.
    fn leave_sessions(&mut self, end: Instant) -> Result<()> {
        let complains = self.shell.error.is_some();
        'ways: for way in WAYS_OUT {
            for _ in 0..SESSIONS {
                if self.end_session(way, end)? {
                    return Ok(());
                }
                if self.is_wrong(&self.screen.text()) {
                    continue 'ways;
                }
            }
            if complains && way != LOG_OUT {
                return Ok(());
            }
        }
        // Of one that does not say it, nobody can know whether it has understood any of them.
        if !complains {
            return Ok(());
        }
        let detail = "it has a session open that cannot be closed";
        Err(Error::new(Code::Locked, detail))
    }

    /// Whether the console is at its beginning after ending a session.
    fn end_session(&mut self, way: &[u8], end: Instant) -> Result<bool> {
        self.tell(way)?;
        self.listen()?;
        loop {
            if self.waiting_expression.is_match(&self.screen.text()) {
                return Ok(true);
            }
            match self.wait(end)? {
                Wait::Command => return Ok(self.waiting_expression.is_match(&self.screen.text())),
                Wait::User | Wait::Password => return Ok(true),
                Wait::Answer(index) => self.answer_with(index)?,
            }
        }
    }

    fn is_wrong(&self, output: &str) -> bool {
        let is = |known: &Option<Regex>, line| known.as_ref().is_some_and(|one| one.is_match(line));
        let mut lines = output.lines();
        lines.any(|line| is(&self.shell.error, line) && !is(&self.shell.notice, line))
    }

    /// Runs some commands, one in each line, and returns the same facts as the program that other
    /// machines have.
    pub fn run(&mut self, commands: &str, limit: Duration) -> Result<Value> {
        let end = Instant::now() + limit;
        let mut output = String::new();
        let commands = commands.lines().map(str::trim_end);
        for command in commands.filter(|command| !command.is_empty()) {
            match self.order(command, end) {
                Ok(answer) => output.push_str(&answer),
                Err(error) if error.code == Code::NoAnswer => {
                    output.push_str(&self.screen.text());
                    // The next one finds it free.
                    let _ = self.write(INTERRUPT);
                    return Ok(json!({ "code": null, "output": output, "errors": error.detail }));
                }
                Err(error) => return Err(error),
            }
        }
        let code = i64::from(self.is_wrong(&output));
        Ok(json!({ "code": code, "output": output, "errors": "" }))
    }

    /// Runs something whose answer has to be exact. A notice can fall in the middle of it, so it is asked for
    /// until it says the same twice.
    pub fn run_twice(&mut self, commands: &str, limit: Duration) -> Result<Value> {
        // The time of the last change, or a counter, are others each time.
        let fixed = |facts: &Value| {
            let output = facts["output"].as_str().unwrap_or_default();
            (
                facts["code"].clone(),
                output.replace(|c: char| c.is_ascii_digit(), ""),
            )
        };
        let mut last = self.run(commands, limit)?;
        for _ in 1..READINGS {
            let facts = self.run(commands, limit)?;
            if fixed(&facts) == fixed(&last) {
                return Ok(facts);
            }
            last = facts;
        }
        let detail = "it writes by itself in the middle of what it is asked for";
        Err(Error::new(Code::NoAnswer, detail))
    }

    /// Ends the session, so that whoever comes next begins their own.
    pub fn end(&mut self) -> Result<()> {
        self.write(b"exit")?;
        self.write(ENTER)
    }

    /// Leaves it as someone who ends a job would.
    pub fn leave(&mut self) {
        let _ = self.write(INTERRUPT);
    }

    /// Reads until it has nothing else to say, or until it is clear that it writes by itself. The answer is
    /// whether it does.
    fn listen(&mut self) -> Result<bool> {
        let start = Instant::now();
        while self.read()? {
            if start.elapsed() >= NUDGE {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Writes something, so that what comes next is its answer.
    fn tell(&mut self, content: &[u8]) -> Result<()> {
        if self.is_nudged {
            self.listen()?;
            self.is_nudged = false;
        }
        self.clear();
        self.write(content)
    }

    /// Writes a command and returns what the device says until it waits for the next one.
    fn order(&mut self, command: &str, end: Instant) -> Result<String> {
        self.tell(command.as_bytes())?;
        self.write(ENTER)?;
        self.written = self.is_echoing.then(|| command.trim().to_string());
        let reached = self.reach_prompt(end);
        self.written = None;
        reached?;
        let said = self.screen.text();
        let (said, _) = said.rsplit_once('\n').unwrap_or_default();
        // A notice can come after the prompt, and also before the command itself is repeated.
        let mut lines: Vec<_> = said.lines().collect();
        if let Some(place) = lines.iter().position(|line| is_echo(line, command)) {
            self.is_echoing = true;
            lines.drain(..=place);
            // Its answer ends where it waits for a command again.
            let end = lines.iter().position(|line| self.is_known(line));
            lines.truncate(end.unwrap_or(lines.len()));
        }
        lines.retain(|line| !self.is_known(line));
        Ok(lines.iter().flat_map(|line| [line, "\n"]).collect())
    }

    /// Answers whatever it asks until it waits for a command.
    fn reach_prompt(&mut self, end: Instant) -> Result<()> {
        let reached = self.answer_all(end);
        if reached
            .as_ref()
            .is_err_and(|error| error.code == Code::Locked)
        {
            // It stays asking for a password, and the learner did not leave it so.
            for _ in 0..PATIENCE {
                self.write(ENTER)?;
            }
            self.leave();
        }
        reached
    }

    fn answer_all(&mut self, end: Instant) -> Result<()> {
        loop {
            match self.wait(end)? {
                Wait::Command => return Ok(()),
                Wait::User => {
                    while self.credential()?[0].is_empty() {
                        self.turn += 1;
                    }
                    let user = self.credential()?[0].clone();
                    self.has_said_user = true;
                    self.answer(&user)?;
                }
                // It is for a user that someone else has written, so it has to ask for it again.
                Wait::Password if !self.has_said_user && !self.credential()?[0].is_empty() => {
                    self.has_said_user = true;
                    self.answer("")?;
                }
                Wait::Password => {
                    let password = self.credential()?[1].clone();
                    self.turn += 1;
                    self.asked += 1;
                    self.answer(&password)?;
                }
                Wait::Answer(index) => self.answer_with(index)?,
            }
        }
    }

    fn credential(&self) -> Result<&[String; 2]> {
        let found = self.shell.credentials.get(self.turn);
        found.ok_or_else(|| Error::new(Code::Locked, "it does not admit the known passwords"))
    }

    /// Writes one of the answers of its image.
    fn answer_with(&mut self, index: usize) -> Result<()> {
        let answer = self.shell.answers[index].1.clone();
        self.answer(&answer)
    }

    fn answer(&mut self, text: &str) -> Result<()> {
        self.screen.end_line();
        self.answered = self.screen.text().lines().count();
        // The answer itself is repeated.
        self.seen = Some(self.visible() + text.len());
        self.write(text.as_bytes())?;
        self.write(ENTER)
    }

    fn wait(&mut self, end: Instant) -> Result<Wait> {
        let (mut heard, mut silence) = (Instant::now(), Instant::now());
        let mut nudges = 0;
        loop {
            let has_ended = !self.read()?;
            let line = self.screen.line();
            if has_ended && line.is_empty() && self.has_prompt() {
                return Ok(Wait::Command);
            }
            if let Some(found) = self.recognize(&line)
                && (has_ended || (self.is_known(&line) && self.has_begun()))
            {
                if found == Wait::Command {
                    self.prompts.insert(line.trim_end().to_string());
                }
                return Ok(found);
            }
            match has_ended {
                true => silence = Instant::now(),
                false => heard = Instant::now(),
            }
            // What it waits for could only be seen between notices.
            let goes_on = silence.elapsed() >= NUDGE;
            if goes_on && let Some(found) = self.find_hidden() {
                return Ok(found);
            }
            if Instant::now() >= end {
                let detail = format!("it does not wait for a command: {line}");
                return Err(Error::new(Code::NoAnswer, detail.trim_end()));
            }
            // A notice that comes after the prompt hides it, and some devices wait for a key.
            let is_silent = heard.elapsed() >= NUDGE;
            let is_waiting = || {
                let has_more = self.seen.is_none_or(|seen| self.visible() > seen);
                has_more && (!self.shell.tells || self.seems_to_wait(&line))
            };
            if (is_silent && (is_waiting() || heard.elapsed() >= ANSWER_NUDGE))
                || (goes_on && self.interrupts)
            {
                self.seen = None;
                nudges += 1;
                if self.interrupts && nudges % PATIENCE == 0 {
                    self.write(INTERRUPT)?;
                }
                self.write(ENTER)?;
                self.is_nudged = true;
                heard = Instant::now();
            }
            if goes_on {
                silence = Instant::now();
            }
        }
    }

    /// The last thing that it waits for, although other lines have come after it.
    fn find_hidden(&mut self) -> Option<Wait> {
        let text = self.screen.text();
        let mut lines: Vec<_> = text.lines().skip(self.answered).collect();
        if let Some(written) = &self.written {
            // A notice can also have broken it.
            let echo = lines.iter().position(|line| is_echo(line, written));
            lines.drain(..echo.map_or(0, |echo| echo + 1));
        }
        // The space with which many end is not kept.
        let recognize = |line: &str| {
            self.recognize(line)
                .or_else(|| self.recognize(&format!("{line} ")))
        };
        let mut lines = lines.iter().rev();
        let (line, found) = lines.find_map(|line| {
            let is_believed = self.is_noisy || self.is_known(line);
            let found = recognize(line).filter(|_| is_believed)?;
            Some((line.to_string(), found))
        })?;
        if found == Wait::Command {
            self.prompts.insert(line);
        }
        Some(found)
    }

    /// Whether something that has been written looks as if it waited for the learner, although a notice
    /// hides it.
    fn seems_to_wait(&self, line: &str) -> bool {
        !line.trim().is_empty() || self.waiting_expression.is_match(&self.screen.text())
    }

    fn clear(&mut self) {
        self.screen.clear();
        self.seen = None;
        self.answered = 0;
    }

    /// How much there is to see.
    fn visible(&self) -> usize {
        let text = self.screen.text();
        text.chars().filter(|c| !c.is_whitespace()).count()
    }

    fn recognize(&self, line: &str) -> Option<Wait> {
        let answers = &self.shell.answers;
        let answer = answers.iter().position(|(when, _)| when.is_match(line));
        if let Some(index) = answer {
            return Some(Wait::Answer(index));
        }
        if self.password_expression.is_match(line) {
            return Some(Wait::Password);
        }
        if self.user_expression.is_match(line) {
            return Some(Wait::User);
        }
        let prompt = &self.shell.prompt;
        let is_prompt = prompt.is_match(line) || prompt.is_match(line.trim_end());
        is_prompt.then_some(Wait::Command)
    }

    /// Whether what is on the screen is already the answer of the last command.
    fn has_begun(&self) -> bool {
        let written = self.written.as_ref();
        let text = self.screen.text();
        written.is_none_or(|written| text.lines().any(|line| is_echo(line, written)))
    }

    fn is_known(&self, line: &str) -> bool {
        self.prompts.contains(line.trim_end())
    }

    /// Whether it already waited for a command before some notices.
    fn has_prompt(&self) -> bool {
        self.screen.text().lines().any(|line| self.is_known(line))
    }

    /// Reads what there is. It returns whether there was something before the silence.
    fn read(&mut self) -> Result<bool> {
        let mut chunk = [0; 4096];
        let silent = |detail: &dyn std::fmt::Display| Err(Error::new(Code::NoAnswer, detail));
        match self.stream.read(&mut chunk) {
            Ok(0) => silent(&"the console has been closed"),
            Ok(size) => {
                self.screen.add(&chunk[..size]);
                match self.screen.size() > LIMIT {
                    true => Err(Error::new(Code::TooLarge, format!("more than {LIMIT} B"))),
                    false => Ok(true),
                }
            }
            Err(error) if [ErrorKind::TimedOut, ErrorKind::WouldBlock].contains(&error.kind()) => {
                Ok(false)
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => Ok(true),
            Err(error) => silent(&error),
        }
    }

    fn write(&mut self, content: &[u8]) -> Result<()> {
        let sent = self.stream.write_all(content);
        let sent = sent.and_then(|()| self.stream.flush());
        sent.map_err(|error| Error::new(Code::NoAnswer, error))
    }
}

/// Whether a line is a command that the device repeats. A long one is moved to the side, and only its end
/// is seen.
fn is_echo(line: &str, command: &str) -> bool {
    let (line, command) = (line.trim_end(), command.trim());
    let end = line.rsplit_once('$').map_or(line, |(_, end)| end);
    line.ends_with(command) || (end.len() > 8 && command.ends_with(end))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::thread;

    use super::*;

    /// The cable of a device that a function plays.
    struct Cable {
        typed: Sender<Vec<u8>>,
        said: Receiver<Vec<u8>>,
        left: Vec<u8>,
    }

    impl Read for Cable {
        fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
            if self.left.is_empty() {
                let heard = self.said.recv_timeout(SILENCE);
                self.left = heard.map_err(|_| io::Error::from(ErrorKind::TimedOut))?;
            }
            let size = target.len().min(self.left.len());
            target[..size].copy_from_slice(&self.left[..size]);
            self.left.drain(..size);
            Ok(size)
        }
    }

    impl Write for Cable {
        fn write(&mut self, content: &[u8]) -> io::Result<usize> {
            let sent = self.typed.send(content.to_vec());
            sent.map_err(|_| io::Error::from(ErrorKind::BrokenPipe))?;
            Ok(content.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A device that repeats what it reads and has levels, as those of Cisco.
    struct Switch {
        said: Sender<Vec<u8>>,
        line: String,
        /// `None` while it asks for the user.
        mode: Option<&'static str>,
        asks: Option<&'static str>,
        user: String,
        login: Option<[&'static str; 2]>,
        secret: Option<&'static str>,
        failures: u32,
        /// It has already shown its prompt.
        is_quiet: bool,
        /// Sessions that are open with others, each one inside the last one.
        others: Vec<&'static str>,
        /// What ends a session, and what is done when there is nothing else open.
        way_out: (&'static str, End),
        is_closed: bool,
        /// Notices that fall in the middle of its configuration, one each time that it is written.
        notices: Vec<&'static str>,
        /// It writes by itself all the time.
        is_noisy: Arc<AtomicBool>,
        /// What the learner left running, which does not end by itself.
        is_running: bool,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum End {
        /// It waits for a key.
        Close,
        GoOn,
    }

    impl Switch {
        fn say(&self, text: &str) {
            // In pieces, as they come by a cable.
            for piece in text.as_bytes().chunks(7) {
                let _ = self.said.send(piece.to_vec());
            }
        }

        fn show_prompt(&mut self) {
            if std::mem::take(&mut self.is_quiet) || self.is_closed {
                return;
            }
            let name = self.others.last().unwrap_or(&"S1");
            self.say(&match (self.asks, self.mode) {
                (Some(question), _) => question.to_string(),
                (None, Some(mode)) => format!("{name}{mode}"),
                (None, None) => "Username: ".to_string(),
            });
        }

        fn read(&mut self, byte: u8) {
            match byte {
                0x15 => self.line.clear(),
                0x03 => {
                    if std::mem::take(&mut self.is_running) {
                        self.is_noisy.store(false, Ordering::Relaxed);
                    }
                    self.line.clear();
                    if self.mode == Some("(config)#") {
                        self.mode = Some("#");
                    }
                    self.asks = None;
                    self.say("^C\r\n");
                    self.show_prompt();
                }
                0x04 => {
                    if self.way_out.0 == "^D" {
                        self.end_session();
                        self.show_prompt();
                    }
                }
                _ if self.is_running => {}
                b'\r' => {
                    let line = std::mem::take(&mut self.line);
                    self.say("\r\n");
                    match std::mem::take(&mut self.is_closed) {
                        true => self.mode = self.login.is_none().then_some(">"),
                        false => self.obey(&line),
                    }
                    self.show_prompt();
                }
                _ => {
                    self.line.push(byte.into());
                    if self.asks.is_none() {
                        self.say(&char::from(byte).to_string());
                    }
                }
            }
        }

        fn end_session(&mut self) {
            if self.others.pop().is_some() {
                self.say("\r\n[Connection to 10.0.0.2 closed by foreign host]\r\n");
            } else if self.way_out.1 == End::GoOn {
                self.say("\r\nLogoff\r\n\r\n");
                self.mode = Some(">");
            } else {
                self.is_closed = true;
                self.say("\r\nS1 con0 is now available\r\n\r\nPress RETURN to get started.\r\n");
            }
        }

        fn obey(&mut self, line: &str) {
            if self.asks.take().is_some() {
                if self.mode.is_none() {
                    match self.login == Some([self.user.as_str(), line]) {
                        true => self.mode = Some(">"),
                        false => self.say("% Login invalid\r\n\r\n"),
                    }
                } else if self.secret == Some(line) {
                    self.mode = Some("#");
                } else {
                    self.failures += 1;
                    match self.failures % 3 {
                        0 => self.say("% Bad secrets\r\n\r\n"),
                        _ => self.asks = Some("Password: "),
                    }
                }
                return;
            }
            match (self.mode, line) {
                (_, "") => {}
                (None, user) => {
                    self.user = user.to_string();
                    self.asks = Some("Password: ");
                }
                (Some(">" | "#"), "disable") => self.mode = Some(">"),
                (Some(">" | "#"), way) if way == self.way_out.0 => self.end_session(),
                (Some(_), "show name") => {
                    let name = self.others.last().unwrap_or(&"S1");
                    self.say(&format!("{name}\r\n"));
                }
                (Some(">"), "enable") if self.secret.is_some() => self.asks = Some("Password: "),
                (Some(">"), "enable") => self.mode = Some("#"),
                (Some("#"), "enable" | "terminal length 0") => {}
                (Some("#"), "configure terminal") => self.mode = Some("(config)#"),
                (Some("(config)#"), "vlan 10") => {
                    self.say("% Use 'show vlan' to see it\r\n");
                }
                (Some("(config)#"), "end") => {
                    self.mode = Some("#");
                    // The notice comes after the prompt.
                    self.show_prompt();
                    self.say("\r\n*Mar  1 00:00:01: %SYS-5-CONFIG_I: Configured from console\r\n");
                    self.is_quiet = true;
                }
                (Some("#"), "show vlan") => {
                    self.say("VLAN Name\r\n10   \x1b[1msales\x1b[0m   \r\n");
                }
                (Some("#"), "show run") => {
                    let notice = self.notices.pop().unwrap_or_default();
                    self.say("! Last change at 10:00:01\r\nhostname S1\r\n");
                    self.say(&format!("{notice}ip address 10.0.0.1\r\nend\r\n"));
                }
                // It takes longer than what a noisy one is given to be quiet.
                (Some("#"), "show log") => {
                    for line in LOG {
                        self.say(&format!("{line}\r\n"));
                        thread::sleep(SILENCE / 2);
                    }
                }
                (Some("#"), "sleep") => {
                    self.say("wait");
                    thread::sleep(Duration::from_secs(4));
                    self.say(" done\r\n");
                }
                _ => self.say("   ^\r\n% Invalid input detected at '^' marker.\r\n\r\n"),
            }
        }
    }

    fn shell(credentials: &[[&str; 2]]) -> Shell {
        let image = json!({ "os": "other", "shell": {
            "prompt": r"^[\w.-]+(\([\w-]+\))?[>#]$",
            "begin": ["disable", "enable", "terminal length 0"],
            "error": "^% ",
            "notice": "^% Use ",
            "answers": [{ "when": r"\[yes/no\]: $", "write": "no" }],
        }});
        assert!(Shell::is_in(&image));
        let credentials = credentials.iter();
        let credentials = credentials.map(|[user, word]| json!({ "user": user, "password": word }));
        Shell::of(&image, &credentials.collect::<Vec<_>>()).unwrap()
    }

    fn switch(change: impl FnOnce(&mut Switch)) -> Box<dyn Stream> {
        let (typed, keys) = channel::<Vec<u8>>();
        let (said, heard) = channel();
        let mut switch = Switch {
            said,
            line: String::new(),
            mode: Some(">"),
            asks: None,
            user: String::new(),
            login: None,
            secret: None,
            failures: 0,
            is_quiet: false,
            others: Vec::new(),
            way_out: ("exit", End::Close),
            is_closed: false,
            notices: Vec::new(),
            is_noisy: Arc::default(),
            is_running: false,
        };
        change(&mut switch);
        let (is_noisy, notices) = (switch.is_noisy.clone(), switch.said.clone());
        thread::spawn(move || {
            while is_noisy.load(Ordering::Relaxed)
                && notices
                    .send(b"\r\n*Mar  1 00:00:01.123: IP: s=10.0.0.1\r\n".to_vec())
                    .is_ok()
            {
                thread::sleep(SILENCE / 3);
            }
        });
        thread::spawn(move || {
            for content in keys {
                content.iter().for_each(|byte| switch.read(*byte));
            }
        });
        Box::new(Cable {
            typed,
            said: heard,
            left: Vec::new(),
        })
    }

    /// Lines of something long, in which some look like what a device writes when it waits.
    const LOG: [&str; 20] = {
        let mut lines = ["it goes on"; 20];
        (lines[8], lines[9], lines[10]) = ("S9#", "User:", "Password:");
        lines
    };

    const LIMIT: Duration = Duration::from_secs(20);

    #[test]
    fn a_long_answer_is_not_cut_by_what_it_says() {
        let shell = shell(&[["admin", "right"]]);
        let mut console = Console::new(switch(|_| ()), &shell);
        console.enter(LIMIT).unwrap();
        let facts = console.run("show log\nshow name", LIMIT).unwrap();
        let output = LOG.map(|line| format!("{line}\n")).concat() + "S1\n";
        assert_eq!(facts["output"], output);
    }

    #[test]
    fn one_that_tells_how_it_starts_has_not_started_until_it_ends() {
        let mut shell = shell(&[]);
        shell.tells = true;
        let (typed, keys) = channel();
        let (said, heard) = channel();
        let left = Vec::new();
        let starting = thread::spawn(move || {
            for line in LOG.into_iter().chain(["S1>"]) {
                said.send(format!("\r\n{line}").into_bytes()).unwrap();
                thread::sleep(SILENCE / 2);
            }
            // Its console is there until nobody writes in it.
            while keys.recv().is_ok() {}
        });
        let cable = Cable {
            typed,
            said: heard,
            left,
        };
        let mut console = Console::new(Box::new(cable), &shell);
        console.greet(LIMIT).unwrap();
        assert_eq!(console.screen.line(), "S1>");
        drop(console);
        starting.join().unwrap();
    }

    #[test]
    fn each_line_is_a_command_and_its_answer_is_what_it_says() {
        let shell = shell(&[]);
        let mut console = Console::new(switch(|_| ()), &shell);
        console.enter(LIMIT).unwrap();
        let facts = console.run("show vlan\n", LIMIT).unwrap();
        let output = "VLAN Name\n10   sales\n";
        assert_eq!(facts, json!({ "code": 0, "output": output, "errors": "" }));
        let start = Instant::now();
        let facts = console.run("configure terminal\nvlan 10\nend", LIMIT);
        assert_eq!(facts.unwrap()["code"], 0);
        assert!(
            start.elapsed() < NUDGE,
            "the notice does not hide the prompt"
        );
        let facts = console.run("show vlan", LIMIT).unwrap();
        assert_eq!(facts["output"], output);
        let facts = console.run("show nothing\nshow vlan", LIMIT).unwrap();
        assert_eq!(facts["code"], 1);
        assert!(facts["output"].as_str().unwrap().ends_with(output));
    }

    #[test]
    fn it_enters_wherever_the_learner_has_left_it() {
        let shell = shell(&[
            ["", "first"],
            ["admin", "wrong"],
            ["admin", "right"],
            ["", "last"],
        ]);
        let changes: [fn(&mut Switch); 5] = [
            |switch| switch.mode = Some("(config)#"),
            |switch| switch.line = "show ru".into(),
            |switch| switch.secret = Some("last"),
            |switch| {
                (switch.mode, switch.asks) = (None, Some("Password: "));
                switch.login = Some(["admin", "right"]);
            },
            |switch| {
                switch.mode = None;
                switch.login = Some(["admin", "right"]);
                switch.secret = Some("right");
            },
        ];
        for change in changes {
            let mut console = Console::new(switch(change), &shell);
            console.enter(LIMIT).unwrap();
            let facts = console.run("show vlan", LIMIT).unwrap();
            assert_eq!(facts["code"], 0, "{facts}");
        }
        let unknown = switch(|switch| switch.secret = Some("another"));
        let mut console = Console::new(unknown, &shell);
        assert_eq!(console.enter(LIMIT).unwrap_err().code, Code::Locked);
        // The learner finds it as if nobody had tried.
        while console.read().unwrap() {}
        assert_eq!(console.screen.line().trim_end(), "S1>");
        // The same when they have left it with all the permissions, which it does not ask for again.
        let unknown = switch(|switch| (switch.mode, switch.secret) = (Some("#"), Some("another")));
        let mut console = Console::new(unknown, &shell);
        assert_eq!(console.enter(LIMIT).unwrap_err().code, Code::Locked);
        // Also one that asks who enters before anything else.
        let unknown = switch(|switch| {
            switch.mode = None;
            switch.login = Some(["admin", "another"]);
        });
        let mut console = Console::new(unknown, &shell);
        assert_eq!(console.enter(LIMIT).unwrap_err().code, Code::Locked);
    }

    #[test]
    fn a_session_left_open_with_another_device_is_not_its_own() {
        let shell = shell(&[]);
        let ways = [
            ("exit", End::Close),
            ("exit", End::GoOn),
            ("quit", End::Close),
            ("^D", End::Close),
        ];
        for way in ways {
            for others in [vec!["S2"], vec!["S2", "S1", "S2"]] {
                let cable = switch(|switch| {
                    (switch.others, switch.way_out, switch.mode) = (others, way, Some("#"));
                });
                let mut console = Console::new(cable, &shell);
                console.enter(LIMIT).unwrap();
                let facts = console.run("show name", LIMIT).unwrap();
                assert_eq!(facts["output"], "S1\n", "{}", way.0);
            }
        }
        // Nobody can know whose it is.
        let strange = switch(|switch| switch.way_out = ("bye", End::Close));
        let mut console = Console::new(strange, &shell);
        assert_eq!(console.enter(LIMIT).unwrap_err().code, Code::Locked);
    }

    #[test]
    fn a_session_is_also_closed_although_the_image_does_not_say_what_an_error_is() {
        let mut shell = shell(&[]);
        shell.error = None;
        for (way, others) in [
            (("quit", End::Close), vec!["S2"]),
            (("exit", End::GoOn), vec![]),
        ] {
            let left = |switch: &mut Switch| (switch.others, switch.way_out) = (others, way);
            let mut console = Console::new(switch(left), &shell);
            console.enter(LIMIT * 2).unwrap();
            let facts = console.run("show name", LIMIT).unwrap();
            assert_eq!(facts["output"], "S1\n", "{}", way.0);
        }
    }

    #[test]
    fn one_that_writes_by_itself_is_also_entered() {
        let shell = shell(&[["", "secret"]]);
        let noisy = |switch: &mut Switch| {
            switch.is_noisy.store(true, Ordering::Relaxed);
            switch.secret = Some("secret");
        };
        let mut console = Console::new(switch(noisy), &shell);
        console.enter(LIMIT * 3).unwrap();
        let facts = console.run("show vlan", LIMIT).unwrap();
        assert!(
            facts["output"].as_str().unwrap().contains("10   sales"),
            "{facts}"
        );
        // It only stops when it is told to.
        let running = |switch: &mut Switch| {
            switch.is_noisy.store(true, Ordering::Relaxed);
            (switch.is_running, switch.mode) = (true, Some("#"));
        };
        let mut console = Console::new(switch(running), &shell);
        console.enter(LIMIT).unwrap();
        let facts = console.run("show vlan", LIMIT).unwrap();
        assert_eq!(facts["output"], "VLAN Name\n10   sales\n");
    }

    #[test]
    fn a_notice_does_not_get_into_what_has_to_be_exact() {
        let shell = shell(&[]);
        let read = |notices: Vec<&'static str>| {
            let mut console = Console::new(switch(|switch| switch.notices = notices), &shell);
            console.enter(LIMIT).unwrap();
            console.run_twice("show run", LIMIT)
        };
        let notices = vec!["ip addr\r\n*Mar  1: CDP\r\n", "*Mar  1: CDP\r\n"];
        let facts = read(notices).unwrap();
        let right = "! Last change at 10:00:01\nhostname S1\nip address 10.0.0.1\nend\n";
        assert_eq!(facts["output"], right);
        let notices: Vec<_> = ["a\r\n", "b\r\n"].into_iter().cycle().take(100).collect();
        assert_eq!(read(notices).unwrap_err().code, Code::NoAnswer);
    }

    #[test]
    fn it_waits_for_the_slow_and_not_forever() {
        let shell = shell(&[]);
        let mut console = Console::new(switch(|_| ()), &shell);
        console.enter(LIMIT).unwrap();
        let facts = console.run("sleep\nshow vlan", LIMIT).unwrap();
        assert_eq!(facts["output"], "wait done\nVLAN Name\n10   sales\n");
        let facts = console.run("sleep", Duration::from_secs(1)).unwrap();
        assert_eq!(facts["code"], Value::Null);
    }

    #[test]
    fn a_line_left_half_written_is_not_obeyed_either_when_it_is_only_greeted() {
        let shell = shell(&[]);
        let left = |switch: &mut Switch| {
            switch.mode = Some("#");
            switch.line = "sleep".to_string();
        };
        let mut console = Console::new(switch(left), &shell);
        console.greet(LIMIT).unwrap();
        let said = console.screen.text();
        assert!(!said.contains("wait"), "{said}");
    }

    #[test]
    fn the_questions_of_the_first_start_are_answered() {
        let (typed, keys) = channel::<Vec<u8>>();
        let (said, heard) = channel();
        thread::spawn(move || {
            let mut line = Vec::new();
            let say = |text: &str| said.send(text.as_bytes().to_vec());
            let _ = say(
                "Booting\r\n\r\nWould you like to enter the initial configuration dialog? [yes/no]: ",
            );
            let mut is_asking = true;
            let keys = keys.into_iter().flatten();
            for byte in keys.filter(|byte| !ERASE.contains(byte)) {
                if byte != b'\r' {
                    line.push(byte);
                    continue;
                }
                let _ = match &std::mem::take(&mut line)[..] {
                    b"no" if is_asking => {
                        is_asking = false;
                        say("no\r\n\r\nPress RETURN to get started!\r\n")
                    }
                    b"" if !is_asking => say("\r\nRouter>"),
                    _ => say("% Please answer 'yes' or 'no'.\r\n[yes/no]: "),
                };
            }
        });
        let shell = shell(&[]);
        let cable = Cable {
            typed,
            said: heard,
            left: Vec::new(),
        };
        let mut console = Console::new(Box::new(cable), &shell);
        console.greet(LIMIT).unwrap();
    }

    #[test]
    fn one_that_takes_a_while_after_a_password_is_not_hurried() {
        let (typed, keys) = channel::<Vec<u8>>();
        let (said, heard) = channel();
        thread::spawn(move || {
            let mut line = Vec::new();
            let say = |text: &str| drop(said.send(text.as_bytes().to_vec()));
            let mut asked = "login";
            say("Login: ");
            let keys = keys.into_iter().flatten();
            for byte in keys.filter(|byte| !ERASE.contains(byte)) {
                if byte != b'\r' {
                    line.push(byte);
                    continue;
                }
                match (asked, &std::mem::take(&mut line)[..]) {
                    ("login", b"") => say("\r\nLogin: "),
                    ("login", _) => {
                        asked = "password";
                        say("admin\r\nPassword: ");
                    }
                    ("password", _) => {
                        asked = "license";
                        say("\r\n");
                        // What is written meanwhile is read later.
                        thread::sleep(NUDGE * 2);
                        say("Do you want to see the license? [Y/n]: ");
                    }
                    ("license", b"n") => {
                        asked = "command";
                        say("n\r\n[admin@router] > ");
                    }
                    // Without a clear answer it is shown, and it does not end.
                    ("license", _) => {
                        asked = "reading";
                        say("LICENSE\r\n-- more --");
                    }
                    ("command", _) => say("\r\n[admin@router] > "),
                    _ => say("\r\n-- more --"),
                }
            }
        });
        let image = json!({ "os": "other", "shell": {
            "prompt": r"^\[[^\]]+\] > ?$",
            "answers": [{ "when": r"\[Y/n\]: ?$", "write": "n" }],
        }});
        let own = [json!({ "user": "admin", "password": "" })];
        let shell = Shell::of(&image, &own).unwrap();
        let cable = Cable {
            typed,
            said: heard,
            left: Vec::new(),
        };
        let mut console = Console::new(Box::new(cable), &shell);
        console.greet(LIMIT).unwrap();
    }
}
