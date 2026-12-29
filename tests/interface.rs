//! The interface has every text that the application can need, in all its languages.

use std::collections::{BTreeMap, BTreeSet};

use platform::app::WARNINGS;
use platform::embedded::{FILES, languages};
use platform::error::Code;
use platform::labs::STAGES;
use platform::labs::support::REASONS;

/// Operations of the record, as they are written in the code.
const ACTIVITIES: [&str; 32] = [
    "copy",
    "erase",
    "exam-discard",
    "exam-give-up",
    "exam-grade",
    "exam-pause",
    "exam-prepare",
    "exam-restore",
    "exam-resume",
    "exam-task",
    "exercise",
    "grade",
    "image-choose",
    "install",
    "lab-delete",
    "lab-forget",
    "lab-restart",
    "machine-restart",
    "lab-save",
    "lab-start",
    "lab-stop",
    "link",
    "point-add",
    "point-remove",
    "point-restore",
    "recover",
    "refresh",
    "remove",
    "restore",
    "roll-back",
    "unlink",
    "update",
];

fn texts(language: &str) -> BTreeMap<String, String> {
    let name = format!("web/locales/{language}.json");
    let (_, content) = FILES.iter().find(|(known, _)| *known == name).unwrap();
    serde_json::from_slice(content).unwrap()
}

fn scripts() -> impl Iterator<Item = (&'static str, &'static str)> {
    let scripts = FILES.iter().filter(|(name, _)| name.ends_with(".js"));
    scripts.map(|(name, content)| (*name, std::str::from_utf8(content).unwrap()))
}

/// Names of the texts, without the ending of the plurals.
fn names(texts: &BTreeMap<String, String>) -> BTreeSet<&str> {
    let endings = [".zero", ".one", ".two", ".few", ".many", ".other"];
    let base = |name: &'_ str| {
        endings
            .iter()
            .find_map(|end| name.strip_suffix(end).map(str::len))
    };
    texts
        .keys()
        .map(|name| &name[..base(name).unwrap_or(name.len())])
        .collect()
}

fn placeholders(text: &str) -> BTreeSet<&str> {
    let parts = text.split('{').skip(1);
    parts
        .filter_map(|part| Some(part.split_once('}')?.0))
        .collect()
}

#[test]
fn every_language_has_the_same_texts() {
    let english = texts("en");
    for language in languages() {
        let translated = texts(language);
        assert_eq!(names(&translated), names(&english), "{language}");
        for (name, text) in &translated {
            let base = name.rsplit_once('.').map_or("", |(base, _)| base);
            let original = english.get(name).or(english.get(&format!("{base}.other")));
            let original = original.unwrap_or_else(|| panic!("{name}"));
            assert_eq!(
                placeholders(text),
                placeholders(original),
                "{language}: {name}"
            );
        }
    }
}

#[test]
fn every_text_that_is_used_exists() {
    let english = texts("en");
    let names = names(&english);
    for code in Code::ALL {
        let name = format!("error.{}", code.name());
        assert!(names.contains(name.as_str()), "{name}");
        // The record of what has been done only keeps which error it was.
        let left = placeholders(&english[&name]);
        assert!(left.is_empty(), "{name}: {left:?}");
    }
    for kind in ACTIVITIES {
        assert!(
            names.contains(format!("activity.{kind}").as_str()),
            "{kind}"
        );
    }
    for warning in WARNINGS {
        let name = format!("warning.{warning}");
        assert!(names.contains(name.as_str()), "{name}");
    }
    for stage in STAGES {
        assert!(names.contains(format!("stage.{stage}").as_str()), "{stage}");
    }
    for cause in guest::gap::ALL {
        let name = format!("unrecorded.{cause}");
        assert!(names.contains(name.as_str()), "{name}");
    }
    for reason in REASONS {
        assert!(
            names.contains(format!("unsupported.{reason}").as_str()),
            "{reason}"
        );
    }
    for (file, content) in scripts() {
        for (at, _) in content.match_indices("t(\"") {
            // Other functions also end in `t`.
            if content[..at].ends_with(|c: char| c.is_alphanumeric()) {
                continue;
            }
            let name = content[at + 3..].split('"').next().unwrap();
            assert!(names.contains(name), "{file}: {name}");
        }
    }
}

/// The headings of a text are in the page too, called by their words, and never have a colon. If a piece of
/// the page had the same name, a link to the heading would lead to that piece.
#[test]
fn no_piece_of_the_page_is_called_as_a_heading() {
    // That of an attempt is not the name of an element.
    let is_element = |line: &&str| !line.contains("objectives(");
    for (file, content) in scripts() {
        for line in content.lines().filter(is_element) {
            let marks = ["id: ", "id = "];
            for name in marks.iter().flat_map(|mark| line.split(mark).skip(1)) {
                let written = name.strip_prefix(['"', '`']);
                assert!(
                    written.is_none_or(|name| name.starts_with("ui:")),
                    "{file}: {line}"
                );
            }
        }
    }
}

/// Names that a script gives to the others.
fn given(content: &str) -> impl Iterator<Item = &str> {
    let lines = content.lines().filter_map(|l| l.strip_prefix("export "));
    lines.filter_map(|line| {
        let mut words = line.split(|c: char| !c.is_alphanumeric() && c != '_');
        words.find(|word| !["async", "const", "function", "let"].contains(word))
    })
}

/// Whether a piece of a script has a name on its own, with something of what goes before or after it.
fn has(piece: &str, name: &str, is_so: impl Fn(&str, &str) -> bool) -> bool {
    let is_part = |c: char| c.is_alphanumeric() || "_$.\"'`-".contains(c);
    piece.match_indices(name).any(|(at, _)| {
        let (before, after) = (&piece[..at], &piece[at + name.len()..]);
        !before.ends_with(is_part) && !after.starts_with(is_part) && is_so(before, after)
    })
}

/// The browser only says that a name is missing once it gets to it, perhaps when a button is pressed.
#[test]
fn what_a_script_uses_of_another_one_is_asked_for() {
    let names: BTreeSet<_> = scripts().flat_map(|(_, content)| given(content)).collect();
    for (file, content) in scripts() {
        let (asked, own): (Vec<_>, Vec<_>) = content
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .partition(|line| line.starts_with("import "));
        let (asked, own) = (asked.join("\n"), own.join("\n"));
        let is_made = |piece: &str, name: &str| {
            piece.lines().any(|line| {
                // These can make several names in the same line.
                let makes = ["function ", " =>", "const {", "const ["];
                let is_several = makes.iter().any(|make| line.contains(make));
                has(line, name, |before, after| {
                    (is_several && !after.starts_with('('))
                        || ["const ", "let ", "function "]
                            .iter()
                            .any(|make| before.ends_with(make))
                })
            })
        };
        let whole = |name: &&str| {
            let mut lines = own.lines().filter(|line| !line.starts_with([' ', '}']));
            has(&asked, name, |_, _| true) || lines.any(|line| is_made(line, name))
        };
        let missing: BTreeSet<_> = names.iter().copied().filter(|name| !whole(name)).collect();
        // Each function of the script, with what it makes for itself.
        for piece in own.split("\n}\n") {
            for name in &missing {
                let is_used = has(piece, name, |_, after| after.starts_with('('));
                assert!(!is_used || is_made(piece, name), "{file}: {name}\n{piece}");
            }
        }
    }
}
