//! What the record of the programs used in a lab means for its checks and its limits.

use std::collections::{BTreeMap, BTreeSet};

use guest::gap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use standard::certification::list;

use super::checks::{Reason, literal};

/// A program that the learner has used, with its arguments joined by spaces.
#[derive(Clone, Debug, Deserialize)]
pub struct Use {
    pub program: String,
    pub arguments: String,
}

/// What a machine knows of the programs that the learner has used in it.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Record {
    pub used: Vec<Use>,
    /// Why there may be other uses, if there may be. It is one of the causes of the machine, or what went
    /// wrong when it was asked.
    pub gap: Option<String>,
}

impl Record {
    pub fn unknown(cause: String) -> Self {
        Record {
            used: Vec::new(),
            gap: Some(cause),
        }
    }

    /// Whether a program may have been used in a way that is not here.
    fn may_miss(&self, program: &Value) -> bool {
        match self.gap.as_deref() {
            None => false,
            // The first use of each one is always there.
            Some(gap::ROOM) => self.used.iter().any(|used| *program == used.program),
            Some(_) => true,
        }
    }
}

/// Whether an exercise needs to know which programs are used.
pub fn is_needed(exercise: &Value) -> bool {
    !programs(exercise).is_empty()
}

/// Whether an objective needs to know which programs are used in one of these machines.
pub fn looks_in(objective: &Value, is_one: impl Fn(&str) -> bool) -> bool {
    let mut checks = list(&objective["checks"]).iter();
    checks
        .any(|check| check["kind"] == "procedure" && check["machine"].as_str().is_some_and(&is_one))
}

/// The programs of which an exercise needs to know something, which are the only ones that are recorded.
pub fn programs(exercise: &Value) -> BTreeSet<String> {
    let checks = list(&exercise["objectives"])
        .iter()
        .flat_map(|objective| list(&objective["checks"]))
        .filter(|check| check["kind"] == "procedure");
    let uses = checks.flat_map(|check| ["used", "not-used"].map(|name| list(&check[name])));
    let mut programs = limited(&exercise["tool-limits"]);
    programs.extend(uses.flatten().filter_map(name));
    programs
}

/// The programs that have a limit.
pub fn limited(limits: &Value) -> BTreeSet<String> {
    list(limits).iter().filter_map(name).collect()
}

fn name(wanted: &Value) -> Option<String> {
    wanted["program"].as_str().map(str::to_string)
}

/// What is wrong in the record, according to a check. What it cannot know is not right either, so that
/// nobody gains anything by breaking it.
pub fn judge(check: &Value, record: &Record) -> Vec<Reason> {
    let mut reasons = Vec::new();
    let mut is_unknown = false;
    // `may_be` says whether it can be right in what the record does not know.
    let mut wrong = |property: &str, may_be: bool, expected: String, found: &str| match may_be {
        true => is_unknown = true,
        false => reasons.push(Reason {
            property: property.to_string(),
            expected,
            found: found.to_string(),
        }),
    };
    let may_be = |wanted: &Value| record.may_miss(&wanted["program"]);
    let wanted = list(&check["used"]);
    let missing: Vec<_> = wanted
        .iter()
        .filter(|wanted| !record.used.iter().any(|used| matches(wanted, used)))
        .collect();
    for wanted in &missing {
        wrong("used", may_be(wanted), describe(wanted), "");
    }
    if check["in-order"] == true && missing.is_empty() {
        let mut left = record.used.iter();
        // Each one is looked for after the previous one.
        let in_order = wanted
            .iter()
            .all(|wanted| left.any(|used| matches(wanted, used)));
        if !in_order {
            let names: Vec<_> = wanted.iter().map(describe).collect();
            wrong("in-order", wanted.iter().any(may_be), names.join(", "), "");
        }
    }
    for forbidden in list(&check["not-used"]) {
        let used = record.used.iter().find(|used| matches(forbidden, used));
        if let Some(used) = used {
            let found = format!("{} {}", used.program, used.arguments);
            wrong("not-used", false, describe(forbidden), found.trim());
        } else if may_be(forbidden) {
            wrong("not-used", true, String::new(), "");
        }
    }
    if is_unknown {
        reasons.push(Reason {
            property: "unrecorded".to_string(),
            expected: String::new(),
            found: record.gap.clone().unwrap_or_default(),
        });
    }
    reasons
}

fn matches(wanted: &Value, used: &Use) -> bool {
    let has_arguments = match wanted["arguments"].as_str() {
        Some(expression) => {
            Regex::new(expression).is_ok_and(|expression| expression.is_match(&used.arguments))
        }
        None => true,
    };
    wanted["program"] == used.program && has_arguments
}

fn describe(wanted: &Value) -> String {
    let text = |name: &str| wanted[name].as_str().unwrap_or_default();
    let arguments = literal(text("arguments")).unwrap_or_default();
    format!("{} {arguments}", text("program"))
        .trim()
        .to_string()
}

/// What is known of the use of some programs in several machines.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Usage {
    /// Machines in which each program has been used.
    used: BTreeMap<String, BTreeSet<String>>,
    /// Machines in which any other program may have been used, and why it is not known.
    gaps: BTreeMap<String, String>,
}

impl Usage {
    /// Adds what a machine knows.
    pub fn add(&mut self, machine: &str, record: &Record) {
        for used in &record.used {
            let machines = self.used.entry(used.program.clone()).or_default();
            machines.insert(machine.to_string());
        }
        // Here only which programs have been used matters, and not how many times.
        if let Some(cause) = record.gap.clone().filter(|cause| cause != gap::ROOM) {
            self.gaps.entry(machine.to_string()).or_insert(cause);
        }
    }
}

/// Limits that have been broken, with the machines in which that happened. One that may have been, or
/// may not, also has the causes why it is not known.
pub fn breaches(limits: &Value, usage: &Usage) -> Vec<Value> {
    let none = BTreeSet::new();
    let broken = list(limits).iter().filter_map(|limit| {
        let machines = usage.used.get(limit["program"].as_str()?).unwrap_or(&none);
        let most = limit["max-machines"].as_u64().unwrap_or(0) as usize;
        let mut breach = limit.clone();
        if machines.len() > most {
            breach["machines"] = json!(machines);
            return Some(breach);
        }
        let unknown = usage.gaps.iter().filter(|(id, _)| !machines.contains(*id));
        let (unknown, causes): (BTreeSet<_>, BTreeSet<_>) = unknown.unzip();
        (machines.len() + unknown.len() > most).then(|| {
            breach["machines"] = json!(unknown);
            breach["causes"] = json!(causes);
            breach
        })
    });
    broken.collect()
}

/// Whether any of the limits broken takes all the points away, or nothing if it is not known.
pub fn fails(breaches: &[Value]) -> Option<bool> {
    let serious = breaches
        .iter()
        .filter(|breach| breach["on-breach"] == "fail");
    let mut is_known = serious.map(|breach| breach["causes"].is_null());
    match is_known.clone().any(|is_known| is_known) {
        true => Some(true),
        false => is_known.next().is_none().then_some(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(gap: Option<&str>) -> Record {
        let used = [
            ("groupadd", "crew"),
            ("useradd", "-m -G crew nora"),
            ("groupadd", "late"),
        ];
        let used = used.map(|(program, arguments)| Use {
            program: program.into(),
            arguments: arguments.into(),
        });
        Record {
            used: used.into(),
            gap: gap.map(str::to_string),
        }
    }

    fn found(check: &Value, gap: Option<&str>) -> Vec<String> {
        let reasons = judge(check, &record(gap)).into_iter();
        reasons.map(|reason| reason.property).collect()
    }

    fn wrong(check: Value) -> Vec<String> {
        found(&check, None)
    }

    #[test]
    fn the_programs_and_their_arguments_are_looked_for() {
        let useradd = json!({ "program": "useradd", "arguments": "-G \\w+" });
        let group = json!({ "program": "groupadd" });
        let late = json!({ "program": "groupadd", "arguments": "^late$" });
        assert!(wrong(json!({ "used": [useradd, group] })).is_empty());
        assert!(wrong(json!({ "used": [group, useradd, late], "in-order": true })).is_empty());
        assert_eq!(
            wrong(json!({ "used": [late, useradd], "in-order": true })),
            ["in-order"]
        );
        assert_eq!(
            wrong(json!({ "used": [{ "program": "adduser" }], "in-order": true })),
            ["used"]
        );
        assert_eq!(wrong(json!({ "not-used": [late] })), ["not-used"]);
        assert!(wrong(json!({ "not-used": [{ "program": "vipw" }] })).is_empty());
    }

    #[test]
    fn what_a_record_does_not_know_is_not_right_nor_wrong() {
        let vipw = json!({ "program": "vipw" });
        let useradd = json!({ "program": "useradd" });
        let late = json!({ "program": "groupadd", "arguments": "^late$" });
        let other = json!({ "program": "groupadd", "arguments": "other" });
        let known = [
            (json!({ "used": [useradd, late], "in-order": true }), vec![]),
            (json!({ "not-used": [useradd] }), vec!["not-used"]),
        ];
        let unknown = [
            json!({ "used": [vipw, other] }),
            json!({ "used": [late, useradd], "in-order": true }),
            json!({ "not-used": [vipw] }),
        ];
        for (check, expected) in known {
            assert_eq!(found(&check, Some(gap::AUDIT)), expected, "{check}");
        }
        for check in &unknown {
            assert_eq!(found(check, Some(gap::AUDIT)), ["unrecorded"], "{check}");
        }
        let reason = &judge(&unknown[0], &record(Some(gap::AUDIT)))[0];
        assert_eq!(reason.found, gap::AUDIT);
        // Then it is known which programs have been used, but not all the times.
        let full = |check: Value| found(&check, Some(gap::ROOM));
        assert_eq!(full(json!({ "used": [vipw] })), ["used"]);
        assert_eq!(full(json!({ "not-used": [vipw] })), Vec::<String>::new());
        assert_eq!(full(json!({ "used": [other] })), ["unrecorded"]);
    }

    #[test]
    fn only_the_programs_of_an_exercise_are_asked_for() {
        let exercise = json!({
            "tool-limits": [{ "program": "vi" }],
            "objectives": [{ "checks": [
                { "kind": "procedure", "used": [{ "program": "useradd" }], "not-used": [{ "program": "vipw" }] },
                { "kind": "command", "run": "id" },
            ] }],
        });
        let programs = programs(&exercise);
        assert_eq!(
            programs.iter().collect::<Vec<_>>(),
            ["useradd", "vi", "vipw"]
        );
        assert!(super::programs(&json!({ "objectives": [] })).is_empty());
    }

    #[test]
    fn a_limit_counts_machines() {
        let mut usage = Usage::default();
        let tmux = Use {
            program: "tmux".into(),
            arguments: String::new(),
        };
        for machine in ["a", "b"] {
            let used = vec![tmux.clone()];
            usage.add(machine, &Record { used, gap: None });
        }
        let limit = |most: u64, program: &str, usage: &Usage| {
            let limit = json!({ "program": program, "max-machines": most, "on-breach": "fail" });
            breaches(&json!([limit]), usage)
        };
        let broken = limit(1, "tmux", &usage);
        assert_eq!(broken[0]["machines"], json!(["a", "b"]));
        assert_eq!(fails(&broken), Some(true));
        assert!(limit(2, "tmux", &usage).is_empty() && limit(0, "screen", &usage).is_empty());
        assert_eq!(fails(&[]), Some(false));
        assert_eq!(
            fails(&[json!({ "on-breach": "warn", "machines": ["a"] })]),
            Some(false)
        );

        // Too many uses do not hide which programs they are of.
        usage.add("a", &Record::unknown(gap::ROOM.into()));
        assert!(limit(0, "screen", &usage).is_empty());
        usage.add("c", &Record::unknown(gap::AUDIT.into()));
        let unknown = limit(2, "tmux", &usage);
        assert_eq!(unknown[0]["machines"], json!(["c"]));
        assert_eq!(unknown[0]["causes"], json!([gap::AUDIT]));
        assert_eq!(fails(&unknown), None);
        assert!(limit(3, "tmux", &usage).is_empty());
        // What is known goes first.
        assert_eq!(
            fails(&[unknown, limit(1, "tmux", &usage)].concat()),
            Some(true)
        );
    }
}
