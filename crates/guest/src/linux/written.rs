//! What the kernel tells, from the file in which the system writes it.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::audit;
use super::netlink::{LOST, Message};

const SETTINGS: &str = "/etc/audit/auditd.conf";
const USUAL: &str = "/var/log/audit/audit.log";
const PAUSE: Duration = Duration::from_millis(100);

pub struct Written {
    path: PathBuf,
    file: File,
    /// What has been read and not told yet.
    rest: Vec<u8>,
}

impl Written {
    /// It tells only what is written from now on.
    pub fn open() -> io::Result<Self> {
        let settings = fs::read_to_string(SETTINGS).unwrap_or_default();
        Written::of(place(&settings))
    }

    fn of(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::End(0))?;
        Ok(Written {
            path: path.into(),
            file,
            rest: Vec::new(),
        })
    }

    /// Waits for the next one.
    pub fn receive(&mut self) -> io::Result<Message> {
        loop {
            while let Some(end) = self.rest.iter().position(|byte| *byte == b'\n') {
                let line: Vec<_> = self.rest.drain(..=end).collect();
                if let Some(message) = message(&line) {
                    return Ok(message);
                }
            }
            if self.read()? {
                continue;
            }
            match self.renewed()? {
                // What was written in the old one meanwhile goes before.
                Some(new) if !self.read()? => {
                    self.file = new;
                    self.rest.clear();
                }
                Some(_) => {}
                None if self.file.stream_position()? > self.file.metadata()?.len() => {
                    self.file.rewind()?;
                    self.rest.clear();
                    return Ok(Message {
                        kind: LOST,
                        content: Vec::new(),
                    });
                }
                None => thread::sleep(PAUSE),
            }
        }
    }

    /// Whether there was something else.
    fn read(&mut self) -> io::Result<bool> {
        let mut more = [0; 16 * 1024];
        let size = self.file.read(&mut more)?;
        self.rest.extend(&more[..size]);
        Ok(size > 0)
    }

    /// The one that has taken its place, because the system begins another one when it is too long.
    fn renewed(&self) -> io::Result<Option<File>> {
        // It is not there yet.
        let Ok(new) = File::open(&self.path) else {
            return Ok(None);
        };
        let [own, other] = [self.file.metadata()?, new.metadata()?];
        let is_same = (own.dev(), own.ino()) == (other.dev(), other.ino());
        Ok((!is_same).then_some(new))
    }
}

/// Where it is, from the settings of the program that writes it.
fn place(settings: &str) -> &Path {
    let mut settings = settings.lines().filter_map(|line| line.split_once('='));
    let place = settings.find(|(name, _)| name.trim() == "log_file");
    Path::new(place.map_or(USUAL, |(_, place)| place.trim()))
}

/// The same that the kernel would tell, if it is of a kind that matters.
fn message(line: &[u8]) -> Option<Message> {
    let line = String::from_utf8_lossy(line);
    // It can begin with the name of the machine, and end with what each number means.
    let (_, line) = line.split_once("type=")?;
    let line = line.split('\x1d').next()?;
    let (kind, content) = line.split_once(" msg=")?;
    let kind = match kind {
        "LOGIN" => audit::SESSION,
        "USER_START" => audit::OPENING,
        "SYSCALL" => audit::CALL,
        "PATH" => audit::FILE,
        "CONFIG_CHANGE" => audit::CHANGE,
        "EXECVE" => audit::ARGUMENTS,
        _ => return None,
    };
    Some(Message {
        kind,
        content: content.trim_end().into(),
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn the_file_is_the_one_of_the_settings() {
        assert_eq!(place(""), Path::new(USUAL));
        let settings = "# log_file is one\nwrite_logs = yes\nlog_file = /srv/told.log\n";
        assert_eq!(place(settings), Path::new("/srv/told.log"));
    }

    #[test]
    fn a_line_says_the_same_as_the_kernel() {
        let told = |line: &str| {
            let message = message(line.as_bytes())?;
            Some((message.kind, String::from_utf8(message.content).unwrap()))
        };
        let content = "audit(1700000000.123:7): argc=2 a0=\"ls\" a1=\"type=x\"";
        let line = format!("type=EXECVE msg={content}\n");
        assert_eq!(told(&line), Some((audit::ARGUMENTS, content.into())));
        let line = format!("node=one type=EXECVE msg={content}\x1dUID=\"root\"\n");
        assert_eq!(told(&line), Some((audit::ARGUMENTS, content.into())));
        assert_eq!(
            told("type=CWD msg=audit(1700000000.123:7):  cwd=\"/\"\n"),
            None
        );
        assert_eq!(told("nothing\n"), None);
    }

    #[test]
    fn it_goes_on_when_the_system_begins_another_file() {
        let path = std::env::temp_dir().join(format!("told-{}", std::process::id()));
        let old = path.with_extension("1");
        let line = |number: u32| format!("type=PATH msg=audit(1.0:{number}): item=0\n");
        fs::write(&path, line(1)).unwrap();
        let mut written = Written::of(&path).unwrap();
        let mut next = || {
            let message = written.receive().unwrap();
            (message.kind, String::from_utf8(message.content).unwrap())
        };
        let told = |number: u32| (audit::FILE, format!("audit(1.0:{number}): item=0"));
        let mut file = File::options().append(true).open(&path).unwrap();
        // One that is halfway is waited for.
        file.write_all(line(2).as_bytes()).unwrap();
        let halfway = line(3);
        let (start, end) = halfway.split_at(20);
        file.write_all(start.as_bytes()).unwrap();
        assert_eq!(next(), told(2));
        file.write_all(end.as_bytes()).unwrap();
        fs::rename(&path, &old).unwrap();
        fs::write(&path, line(4)).unwrap();
        file.write_all(line(5).as_bytes()).unwrap();
        assert_eq!([next(), next(), next()], [told(3), told(5), told(4)]);
        // Someone has emptied it.
        fs::write(&path, "").unwrap();
        assert_eq!(next().0, LOST);
        fs::write(&path, line(6)).unwrap();
        assert_eq!(next(), told(6));
        fs::remove_file(path).unwrap();
        fs::remove_file(old).unwrap();
    }
}
