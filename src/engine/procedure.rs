//! What the record of the programs used in a lab means for its checks and its limits.

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use standard::certification::list;

use super::checks::{Reason, literal};

/// A program that the learner has used, with its arguments joined by spaces.
#[derive(Clone, Debug, Deserialize)]
pub struct Use {
    pub program: String,
    pub arguments: String,
}

/// Whether an exercise needs to know which programs are used.
pub fn is_needed(exercise: &Value) -> bool {
    let checks = list(&exercise["objectives"])
        .iter()
        .flat_map(|objective| list(&objective["checks"]));
    let mut kinds = checks.map(|check| &check["kind"]);
    kinds.any(|kind| kind == "procedure") || !list(&exercise["tool-limits"]).is_empty()
}

/// Whether an objective needs to know which programs are used in one of these machines.
pub fn looks_in(objective: &Value, is_one: impl Fn(&str) -> bool) -> bool {
    let mut checks = list(&objective["checks"]).iter();
    checks
        .any(|check| check["kind"] == "procedure" && check["machine"].as_str().is_some_and(&is_one))
}

/// Programs that a check asks about.
pub fn programs(check: &Value) -> Vec<&Value> {
    let parts = ["used", "not-used"].map(|name| list(&check[name]));
    let uses = parts.into_iter().flatten();
    uses.map(|wanted| &wanted["program"]).collect()
}

/// What is wrong in the record, according to a check.
pub fn judge(check: &Value, record: &[Use]) -> Vec<Reason> {
    let mut reasons = Vec::new();
    let mut wrong = |property: &str, expected: String, found: &str| {
        reasons.push(Reason {
            property: property.to_string(),
            expected,
            found: found.to_string(),
        });
    };
    let wanted = list(&check["used"]);
    let missing: Vec<_> = wanted
        .iter()
        .filter(|wanted| !record.iter().any(|used| matches(wanted, used)))
        .collect();
    for wanted in &missing {
        wrong("used", describe(wanted), "");
    }
    if check["in-order"] == true && missing.is_empty() {
        let mut left = record.iter();
        // Each one is looked for after the previous one.
        let in_order = wanted
            .iter()
            .all(|wanted| left.any(|used| matches(wanted, used)));
        if !in_order {
            let names: Vec<_> = wanted.iter().map(describe).collect();
            wrong("in-order", names.join(", "), "");
        }
    }
    for forbidden in list(&check["not-used"]) {
        if let Some(used) = record.iter().find(|used| matches(forbidden, used)) {
            let found = format!("{} {}", used.program, used.arguments);
            wrong("not-used", describe(forbidden), found.trim());
        }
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

/// Machines in which each program has been used.
pub type Usage = BTreeMap<String, BTreeSet<String>>;

/// Limits that have been broken, with the machines in which that happened.
pub fn breaches(limits: &Value, usage: &Usage) -> Vec<Value> {
    let broken = list(limits).iter().filter_map(|limit| {
        let machines = usage.get(limit["program"].as_str()?)?;
        let most = limit["max-machines"].as_u64().unwrap_or(0);
        (machines.len() as u64 > most).then(|| {
            let mut breach = limit.clone();
            breach["machines"] = json!(machines);
            breach
        })
    });
    broken.collect()
}

/// Whether any of the limits broken takes all the points away.
pub fn fails(breaches: &Value) -> bool {
    let mut breaches = list(breaches).iter();
    breaches.any(|breach| breach["on-breach"] == "fail")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrong(check: Value) -> Vec<String> {
        let used = |program: &str, arguments: &str| Use {
            program: program.into(),
            arguments: arguments.into(),
        };
        let record = [
            used("groupadd", "crew"),
            used("useradd", "-m -G crew nora"),
            used("groupadd", "late"),
        ];
        let reasons = judge(&check, &record).into_iter();
        reasons.map(|reason| reason.property).collect()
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
    fn a_limit_counts_machines() {
        let machines = ["a".to_string(), "b".to_string()];
        let usage = Usage::from([("tmux".to_string(), BTreeSet::from(machines))]);
        let broken = |most: u64, program: &str| {
            let limit = json!({ "program": program, "max-machines": most, "on-breach": "warn" });
            json!(breaches(&json!([limit]), &usage))
        };
        assert_eq!(broken(1, "tmux")[0]["machines"], json!(["a", "b"]));
        assert_eq!(broken(2, "tmux"), json!([]));
        assert_eq!(broken(0, "screen"), json!([]));
        assert!(!fails(&broken(0, "tmux")));
        assert!(fails(&json!([{ "on-breach": "fail" }])));
    }
}
