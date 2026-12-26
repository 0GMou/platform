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
    for reason in REASONS {
        assert!(
            names.contains(format!("unsupported.{reason}").as_str()),
            "{reason}"
        );
    }
    let scripts = FILES.iter().filter(|(name, _)| name.ends_with(".js"));
    for (file, content) in scripts {
        let content = std::str::from_utf8(content).unwrap();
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
