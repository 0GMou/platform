//! The uses of programs in the disk of the machine, so that they go back with it and are deleted with it.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use guest::{VERSION, gap};
use serde_json::{Value, json};

use crate::uses::Uses;

/// What goes at the end if this program has been asked to end while the machine goes on.
const LEFT: &str = "{\"left\":true}\n";
/// What each shell starts by itself when it begins, with its arguments.
type Starts = BTreeMap<String, Vec<(String, String)>>;

pub struct Journal {
    path: PathBuf,
    /// The first line: the programs that are asked for, who writes it since which start of the machine, and
    /// what nobody has to ask for.
    about: String,
    pub starts: Starts,
    uses: Uses,
    /// Bytes that are already in the disk. What does not fit in it waits here for the next time.
    written: usize,
}

impl Journal {
    /// A new one, in the place of any other.
    pub fn new(path: &Path, programs: &Value, boot: &str, starts: Starts) -> Self {
        // If it cannot be taken away, it is written over it.
        let _ = fs::remove_file(path);
        Journal::of(path, programs, boot, starts)
    }

    fn of(path: &Path, programs: &Value, boot: &str, starts: Starts) -> Self {
        let about =
            json!({ "programs": programs, "boot": boot, "version": VERSION, "starts": starts });
        Journal {
            path: path.into(),
            about: format!("{about}\n"),
            starts,
            uses: Uses::of(programs),
            written: 0,
        }
    }

    /// The one that there was when this program began, if there was one.
    pub fn open(path: &Path, boot: &str) -> io::Result<Option<Self>> {
        let content = match fs::read(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            content => content?,
        };
        let content = String::from_utf8_lossy(&content);
        let (first, lines) = content.split_once('\n').unwrap_or_default();
        let about: Value = serde_json::from_str(first).unwrap_or_default();
        let starts = serde_json::from_value(about["starts"].clone()).unwrap_or_default();
        let mut journal = Journal::of(path, &about["programs"], boot, starts);
        let was_left = lines.contains(LEFT);
        journal.uses = Uses::read(&about["programs"], &lines.replace(LEFT, ""));
        if about.is_null() {
            journal.uses.lose(gap::DISK);
        }
        if (about["boot"] == boot || was_left) && about["version"] == VERSION {
            // The machine went on while nobody was writing. With another version, it has only been the
            // moment in which the application has put this one.
            journal.uses.lose(gap::AUDIT);
        }
        Ok(Some(journal))
    }

    pub fn add(&mut self, program: &str, arguments: &str) -> io::Result<()> {
        self.uses.add(program, arguments);
        self.save()
    }

    pub fn lose(&mut self, cause: &str) -> io::Result<()> {
        self.uses.lose(cause);
        self.save()
    }

    /// Whether its first line could be read, which says what to write.
    #[cfg(target_os = "linux")]
    pub fn knows_programs(&self) -> bool {
        self.uses.has_programs()
    }

    pub fn answer(&self, programs: &Value) -> Value {
        self.uses.answer(programs)
    }

    /// The last thing that is done with it. If the machine goes on, nobody will write what is used.
    pub fn close(&mut self, goes_on: bool) -> io::Result<()> {
        self.save()?;
        if goes_on {
            let mut file = OpenOptions::new().append(true).open(&self.path)?;
            file.write_all(LEFT.as_bytes())?;
        }
        Ok(())
    }

    /// Waits until the disk has it, whatever happens to the machine after.
    #[cfg(target_os = "linux")]
    pub fn sync(&mut self) -> io::Result<()> {
        File::open(&self.path)?.sync_data()
    }

    pub fn save(&mut self) -> io::Result<()> {
        let lines = self.uses.lines();
        let size = self.about.len() + lines.len();
        if self.written == size {
            return Ok(());
        }
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(target_os = "linux")]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&self.path)?;
        let mut is_there = self.written;
        if is_there == 0 {
            // Over what it already says, so if this does not end nothing is lost.
            reserve(&file);
            file.write_all(self.about.as_bytes())?;
            is_there = self.about.len();
        }
        file.seek(SeekFrom::Start(is_there as u64))?;
        file.write_all(&lines.as_bytes()[is_there - self.about.len()..])?;
        if file.metadata()?.len() > size as u64 {
            file.set_len(size as u64)?;
        }
        self.written = size;
        Ok(())
    }
}

/// Keeps room for everything that can come, so that a disk that the learner fills does not leave it out.
/// Not every disk knows how to, and then it is only not kept.
#[cfg(target_os = "linux")]
fn reserve(file: &File) {
    use std::os::fd::AsRawFd;
    let room = crate::uses::ROOM as libc::off_t;
    // SAFETY: the file is open.
    unsafe { libc::fallocate(file.as_raw_fd(), libc::FALLOC_FL_KEEP_SIZE, 0, room) };
}

#[cfg(not(target_os = "linux"))]
fn reserve(_: &File) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let name = format!(
            "journal-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        );
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn answer(journal: &Journal) -> (usize, Value) {
        let mut answer = journal.answer(&json!(["ls"]));
        (
            answer["used"].as_array().unwrap().len(),
            answer["gap"].take(),
        )
    }

    #[test]
    fn it_goes_on_after_the_machine_starts_again() {
        let folder = folder();
        let path = folder.join("procedure");
        let open = |boot: &str| Journal::open(&path, boot).unwrap().unwrap();
        assert!(Journal::open(&path, "a").unwrap().is_none());
        let starts = Starts::from([("login".into(), vec![("ls".into(), "-d /".into())])]);
        let mut journal = Journal::new(&path, &json!(["ls"]), "a", starts.clone());
        journal.save().unwrap();
        journal.add("ls", "-l").unwrap();
        journal.add("df", "").unwrap();
        let mut journal = open("b");
        assert_eq!(answer(&journal), (1, Value::Null));
        assert_eq!(journal.starts, starts);
        journal.save().unwrap();
        journal.add("ls", "-a").unwrap();
        assert_eq!(answer(&open("c")), (2, Value::Null));
        // In the same start, there could be others that nobody has written.
        assert_eq!(answer(&open("b")), (2, json!(gap::AUDIT)));
        let written = fs::read_to_string(&path).unwrap();
        fs::write(&path, written.replacen(VERSION, "another", 1)).unwrap();
        assert_eq!(answer(&open("b")), (2, Value::Null));
        fs::write(&path, written).unwrap();
        // It ended with the machine.
        journal.close(false).unwrap();
        assert_eq!(answer(&open("c")), (2, Value::Null));
        // The machine went on without it, although it has started again since then.
        journal.close(true).unwrap();
        assert_eq!(answer(&open("c")), (2, json!(gap::AUDIT)));
        journal.lose(gap::DISK).unwrap();
        assert_eq!(answer(&open("c")), (2, json!(gap::DISK)));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_does_not_fit_in_the_disk_waits_for_the_next_time() {
        let folder = folder();
        let path = folder.join("procedure");
        let mut journal = Journal::new(&path, &json!(["ls"]), "a", Starts::new());
        journal.add("ls", "-l").unwrap();
        // Half a line, as a disk without room leaves it.
        let whole = fs::read(&path).unwrap();
        let mut half = whole.clone();
        half.extend(b"{\"program\":\"ls\",\"argum");
        fs::write(&path, half).unwrap();
        assert_eq!(
            answer(&Journal::open(&path, "b").unwrap().unwrap()),
            (1, json!(gap::DISK))
        );
        journal.add("ls", "-a").unwrap();
        journal.add("ls", "--all --human-readable").unwrap();
        assert_eq!(
            answer(&Journal::open(&path, "b").unwrap().unwrap()),
            (3, Value::Null)
        );
        // Nor does one that nobody can write in end anything.
        let mut lost = Journal::new(
            &folder.join("nowhere").join("procedure"),
            &json!(["ls"]),
            "a",
            Starts::new(),
        );
        assert!(lost.add("ls", "").is_err());
        assert_eq!(answer(&lost), (1, Value::Null));
        fs::remove_dir_all(folder).unwrap();
    }
}
