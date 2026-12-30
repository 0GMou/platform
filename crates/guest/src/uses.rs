//! What is kept of the programs that people use: only those that are asked for, and always whether they
//! are all. It is a text with one thing in each line, so that it can go on in a file.

use std::collections::BTreeSet;

use guest::gap;
use serde_json::{Value, json};

/// Bytes that all of them take, more or less.
pub const ROOM: usize = 4 * 1024 * 1024;
/// As long as Windows lets an order be. What comes after is almost always a list of files.
const ARGUMENTS: usize = 32 * 1024;
/// Equal uses that are kept one after another. Those of a loop would fill everything.
const REPEATED: usize = 100;

pub struct Uses {
    programs: BTreeSet<String>,
    seen: BTreeSet<String>,
    /// Why there may be more.
    gaps: BTreeSet<String>,
    lines: String,
    last: String,
    /// How many equal to the last one have come together.
    repeated: usize,
}

impl Uses {
    /// Only of the programs of this list.
    pub fn of(programs: &Value) -> Self {
        Uses {
            programs: names(programs).map(str::to_string).collect(),
            seen: BTreeSet::new(),
            gaps: BTreeSet::new(),
            lines: String::new(),
            last: String::new(),
            repeated: 0,
        }
    }

    pub fn add(&mut self, program: &str, arguments: &str) {
        if !self.programs.contains(program) {
            return;
        }
        let arguments: String = arguments.chars().take(ARGUMENTS).collect();
        let used = json!({ "program": program, "arguments": arguments }).to_string();
        self.repeated = match used == self.last {
            true => self.repeated + 1,
            false => 1,
        };
        if self.repeated > REPEATED {
            return;
        }
        let is_first = self.seen.insert(program.into());
        if self.lines.len() + used.len() < ROOM {
            self.put(&used);
        } else {
            self.lose(gap::ROOM);
            if is_first {
                self.put(&json!({ "program": program, "arguments": "" }).to_string());
            }
        }
        self.last = used;
    }

    /// Something that is not here may have been used.
    pub fn lose(&mut self, cause: &str) {
        if self.gaps.insert(cause.into()) {
            self.put(&json!({ "gap": cause }).to_string());
        }
    }

    fn put(&mut self, line: &str) {
        self.lines.push_str(line);
        self.lines.push('\n');
    }

    /// The uses of some programs, and why there may be more, if there may be.
    pub fn answer(&self, programs: &Value) -> Value {
        let asked: BTreeSet<&str> = names(programs).collect();
        let lines = self.lines.lines().map(serde_json::from_str::<Value>);
        let is_asked = |used: &Value| {
            used["program"]
                .as_str()
                .is_some_and(|one| asked.contains(one))
        };
        let used: Vec<_> = lines.map_while(Result::ok).filter(is_asked).collect();
        // Without room, it is still known which programs have been used, so any other cause says more.
        let worst = self.gaps.iter().find(|cause| *cause != gap::ROOM);
        json!({ "used": used, "gap": worst.or(self.gaps.first()) })
    }
}

#[cfg(any(target_os = "linux", test))]
impl Uses {
    /// Those that were left in a text. What cannot be read of it is lost.
    pub fn read(programs: &Value, lines: &str) -> Self {
        let mut uses = Uses::of(programs);
        let mut is_whole = lines.is_empty() || lines.ends_with('\n');
        for line in lines.lines() {
            let line: Value = serde_json::from_str(line).unwrap_or_default();
            let text = |name: &str| line[name].as_str();
            match (text("program"), text("arguments"), text("gap")) {
                (Some(program), Some(arguments), _) => uses.add(program, arguments),
                (_, _, Some(cause)) => uses.lose(cause),
                _ => is_whole = false,
            }
        }
        if !is_whole {
            uses.lose(gap::DISK);
        }
        uses
    }

    pub fn lines(&self) -> &str {
        &self.lines
    }

    #[cfg(target_os = "linux")]
    pub fn has_programs(&self) -> bool {
        !self.programs.is_empty()
    }
}

pub fn names(programs: &Value) -> impl Iterator<Item = &str> {
    let programs = programs.as_array().into_iter().flatten();
    programs.filter_map(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(uses: &Uses, program: &str) -> (Vec<String>, Value) {
        let mut answer = uses.answer(&json!([program]));
        let used = answer["used"].as_array().unwrap().iter();
        let used = used.map(|one| one["arguments"].as_str().unwrap().to_string());
        (used.collect(), answer["gap"].take())
    }

    #[test]
    fn only_what_is_asked_for_is_kept() {
        let mut uses = Uses::of(&json!(["ls", "df"]));
        for (program, arguments) in [("ls", "-l"), ("passwd", "secret"), ("df", ""), ("ls", "")] {
            uses.add(program, arguments);
        }
        assert!(!uses.lines().contains("secret"));
        assert_eq!(
            used(&uses, "ls"),
            (vec!["-l".into(), String::new()], Value::Null)
        );
        assert_eq!(used(&uses, "passwd"), (vec![], Value::Null));
    }

    #[test]
    fn a_loop_does_not_leave_the_others_without_room() {
        let mut uses = Uses::of(&json!(["curl", "ls"]));
        for _ in 0..ROOM / 10 {
            uses.add("curl", "-s localhost");
        }
        uses.add("ls", "");
        assert_eq!(used(&uses, "curl").0.len(), REPEATED);
        assert_eq!(used(&uses, "ls"), (vec![String::new()], Value::Null));
    }

    #[test]
    fn without_room_it_is_still_known_which_programs_are_used() {
        let mut uses = Uses::of(&json!(["grep", "ls"]));
        for file in 0..ROOM / 1000 {
            uses.add("grep", &format!("{file} {}", "a".repeat(1000)));
        }
        for file in ["b", "c"] {
            uses.add("ls", &file.repeat(2000));
        }
        assert_eq!(used(&uses, "ls"), (vec![String::new()], json!(gap::ROOM)));
        assert!(uses.lines().len() < ROOM + 1000);
        // The others say more.
        uses.lose(gap::AUDIT);
        assert_eq!(used(&uses, "ls").1, gap::AUDIT);
    }

    #[test]
    fn what_was_left_halfway_is_known_not_to_be_whole() {
        let programs = json!(["ls"]);
        let mut uses = Uses::of(&programs);
        uses.add("ls", "-l");
        uses.add("ls", "-a");
        let lines = uses.lines();
        assert_eq!(Uses::read(&programs, lines).lines(), lines);
        for cut in [1, 5] {
            let read = Uses::read(&programs, &lines[..lines.len() - cut]);
            assert_eq!(used(&read, "ls").1, gap::DISK);
        }
        let joined = lines.replacen("\n", "", 1);
        assert_eq!(
            used(&Uses::read(&programs, &joined), "ls"),
            (vec![], json!(gap::DISK))
        );
    }
}
