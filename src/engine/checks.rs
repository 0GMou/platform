//! Decides whether a machine is as an exercise asks. The machine only gives facts: what is asked to
//! it is in `question`, and what they mean is in `judge`.

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use standard::certification::{list, strings};
use standard::text::Placeholder;

use super::texts;
use super::variables::fill_with;
use super::{procedure, questions};

/// Something that is not as it should.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reason {
    /// Property of the check, with the name it has in the standard.
    pub property: String,
    pub expected: String,
    pub found: String,
}

/// Properties that are regular expressions.
const EXPRESSIONS: [&str; 3] = ["matches", "output-matches", "arguments"];
/// Tables in which the author chooses the names, which can be those of an expression.
const NAMED_BY_AUTHOR: [&str; 2] = ["parameters", "properties"];

/// Puts the values in an exercise. In its texts and in its regular expressions they are only themselves.
pub fn fill(content: &mut Value, value: &impl Fn(Placeholder) -> Option<String>) {
    texts::fill(content, &texts::OF_EXERCISE, value);
    fill_rest(content, value);
}

fn fill_rest(content: &mut Value, value: &impl Fn(Placeholder) -> Option<String>) {
    let escaped = |placeholder: Placeholder| Some(regex::escape(&value(placeholder)?));
    match content {
        Value::Array(items) => items.iter_mut().for_each(|item| fill_rest(item, value)),
        Value::Object(entries) => {
            for (name, item) in entries {
                match name.as_str() {
                    name if EXPRESSIONS.contains(&name) => fill_with(item, &escaped),
                    name if NAMED_BY_AUTHOR.contains(&name) => fill_with(item, value),
                    _ => fill_rest(item, value),
                }
            }
        }
        other => fill_with(other, value),
    }
}

/// What the machine is asked, or nothing if this version cannot check it.
pub fn question(check: &Value) -> Option<Value> {
    Some(match check["kind"].as_str()? {
        "command" => json!({ "do": "run", "command": check["run"] }),
        "script" => json!({ "do": "script" }),
        "file" => {
            let reads = check.get("contains").is_some() || check.get("matches").is_some();
            json!({ "do": "file", "path": check["path"], "content": reads })
        }
        "user" => json!({ "do": "user", "name": check["name"], "password": check["password"] }),
        kind @ ("group" | "service") => json!({ "do": kind, "name": check["name"] }),
        // Without a connection, no answer does not say whether it is open.
        "port" if !check["from"].is_null() && check["protocol"] == "udp" => return None,
        "port" => {
            let port = number(&check["port"]);
            match check["from"].is_null() {
                true => json!({ "do": "port", "port": port, "protocol": check["protocol"] }),
                // The address depends on the lab.
                false => json!({ "do": "reach", "port": port }),
            }
        }
        "procedure" => json!({ "do": "procedure", "programs": procedure::programs(check) }),
        // It is asked to the cloud.
        "cloud-resource" => json!({ "do": "cloud" }),
        _ => return None,
    })
}

/// What is wrong in the answer of the machine. Nothing means that the check passes.
pub fn judge(check: &Value, facts: &Value) -> Vec<Reason> {
    let kind = check["kind"].as_str().unwrap_or_default();
    let written = |names: &[&str]| -> String {
        let written = names.iter().map(|name| facts[*name].as_str());
        written.map(Option::unwrap_or_default).collect()
    };
    if ["command", "script"].contains(&kind) && facts["code"].is_null() {
        // It was stopped halfway, so what it wrote does not say whether the rest is right.
        let said = match kind {
            "script" => written(&["output", "errors"]),
            _ => written(&["output"]),
        };
        let limit = "timeout-seconds";
        return vec![Reason {
            property: limit.to_string(),
            expected: plain(&check[limit]),
            found: shorten(said.trim()),
        }];
    }
    let mut reasons = Vec::new();
    let mut expect = |property: &str, is_right: bool, found: &Value| {
        if !is_right {
            let expected = plain(&check[property]);
            reasons.push(Reason {
                property: property.to_string(),
                expected: match EXPRESSIONS.contains(&property) {
                    true => literal(&expected).unwrap_or_default(),
                    false => expected,
                },
                found: plain(found),
            });
        }
    };
    let declared = |name: &str| check.get(name).filter(|value| !value.is_null());
    match kind {
        "command" => {
            let output = written(&["output"]);
            // Windows gives with a sign what many write without it.
            let code = |code: &Value| code.as_i64().map(|code| code as u32);
            let is_right = code(&facts["code"]) == code(&check["exit-code"]);
            expect("exit-code", is_right, &facts["code"]);
            for name in ["output-equals", "output-contains", "output-matches"] {
                if let Some(expected) = declared(name) {
                    let expected = plain(expected);
                    let is_right = match name {
                        "output-equals" => output.trim() == expected.trim(),
                        "output-contains" => output.contains(&expected),
                        _ => matches(&expected, &output),
                    };
                    expect(name, is_right, &json!(shorten(output.trim())));
                }
            }
        }
        "script" => {
            if facts["code"] != 0 {
                reasons.push(match written(&["output", "errors"]).trim() {
                    "" => Reason {
                        property: "silent".to_string(),
                        expected: "0".to_string(),
                        found: plain(&facts["code"]),
                    },
                    said => Reason {
                        property: "script".to_string(),
                        expected: String::new(),
                        found: shorten(said),
                    },
                });
            }
        }
        "service" => {
            let running = ["active", "reloading"].contains(&plain(&facts["running"]).as_str());
            let starts = ["enabled", "alias", "generated"];
            let enabled = starts.contains(&plain(&facts["enabled"]).as_str());
            for (name, value) in [("running", running), ("enabled", enabled)] {
                if let Some(expected) = declared(name) {
                    expect(name, *expected == value, &facts[name]);
                }
            }
        }
        "procedure" => {
            // Without knowing what has been used, it is not known that something has not.
            match Vec::deserialize(&facts["used"]) {
                Ok(record) => reasons = procedure::judge(check, &record),
                Err(_) => expect("answer", false, &Value::Null),
            }
        }
        "cloud-resource" => {
            let exists = facts["exists"] == true;
            if check["exists"] == false || !exists {
                let should = check["exists"] != false;
                expect("exists", exists == should, &facts["exists"]);
                return reasons;
            }
            for (name, expected) in check["properties"].as_object().into_iter().flatten() {
                // What is inside of another thing is named with points.
                let found = name
                    .split('.')
                    .fold(&facts["properties"], |all, part| &all[part]);
                if plain(expected) != plain(found) {
                    reasons.push(Reason {
                        property: name.clone(),
                        expected: plain(expected),
                        found: plain(found),
                    });
                }
            }
        }
        "port" => expect("open", facts["open"] == check["open"], &facts["open"]),
        "file" | "user" | "group" => {
            let exists = facts["exists"] == true;
            if check["exists"] == false || !exists {
                expect(
                    "exists",
                    facts["exists"] == check["exists"],
                    &facts["exists"],
                );
                return reasons;
            }
            // With these names, the fact is called as the property.
            for name in ["type", "owner", "group", "target", "home", "shell"] {
                if let Some(expected) = declared(name) {
                    expect(name, plain(expected) == plain(&facts[name]), &facts[name]);
                }
            }
            for name in ["uid", "gid"] {
                if let Some(expected) = declared(name) {
                    let is_same =
                        number(expected).is_some_and(|id| number(&facts[name]) == Some(id));
                    expect(name, is_same, &facts[name]);
                }
            }
            if let Some(expected) = declared("mode") {
                let mode = |mode: &Value| plain(mode).trim_start_matches('0').to_string();
                // Both are told with the same digits.
                let (found, digits) = (plain(&facts["mode"]), plain(expected).len());
                let found = json!(format!("{found:0>digits$}"));
                expect("mode", mode(expected) == mode(&facts["mode"]), &found);
            }
            if declared("password").is_some() {
                // The machine can have nothing with which to know it.
                let property = match facts["password"].is_null() {
                    true => "password-unknown",
                    false => "password",
                };
                expect(property, facts["password"] == true, &Value::Null);
            }
            if let Some(expected) = declared("groups") {
                let has = |group: &str| strings(&facts["groups"]).any(|found| found == group);
                let all = strings(expected).all(has);
                expect("groups", all, &facts["groups"]);
            }
            let content = facts["content"].as_str().unwrap_or_default();
            for name in ["contains", "matches"] {
                if let Some(expected) = declared(name) {
                    let expected = plain(expected);
                    let is_right = match name {
                        "contains" => content.contains(&expected),
                        _ => matches(&expected, content),
                    };
                    expect(name, is_right, &json!(shorten(content.trim())));
                }
            }
        }
        _ => expect("kind", false, &Value::Null),
    }
    reasons
}

/// The line break with which almost every text ends does not count, so that `$` finds the end.
fn matches(expression: &str, text: &str) -> bool {
    let text = text.strip_suffix('\n').unwrap_or(text);
    Regex::new(expression).is_ok_and(|expression| expression.is_match(text))
}

/// What a regular expression looks for, if it is only a text. Any other one says nothing to a learner.
pub(super) fn literal(expression: &str) -> Option<String> {
    let body = expression.strip_prefix("(?m)").unwrap_or(expression);
    let mut chars = body.strip_prefix('^').unwrap_or(body).chars();
    let mut text = String::new();
    while let Some(next) = chars.next() {
        match next {
            // The values of the exercise are written like this.
            '\\' => text.push(chars.next().filter(|one| !one.is_alphanumeric())?),
            '$' if chars.as_str().is_empty() => {}
            '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' => {
                return None;
            }
            other => text.push(other),
        }
    }
    Some(text)
}

/// Enough to understand what has happened.
fn shorten(text: &str) -> String {
    const LIMIT: usize = 300;
    let mut short: String = text.chars().take(LIMIT).collect();
    if text.chars().nth(LIMIT).is_some() {
        short.push('…');
    }
    short
}

/// One that can come from a variable, and be written with zeros in front.
fn number(value: &Value) -> Option<u64> {
    plain(value).parse().ok()
}

fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(_) => strings(value).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// The machine that is asked in a check, which can be another one that has to reach it.
pub fn asked(check: &Value) -> &Value {
    match &check["from"] {
        Value::Null => &check["machine"],
        from => from,
    }
}

/// Whether this version can check any part of an objective, and all of it.
pub fn is_supported(objective: &Value) -> bool {
    let checks = list(&objective["checks"]);
    checks.iter().all(|check| question(check).is_some())
}

/// Whether the learner has to write in an objective what they have found out.
pub fn asks(objective: &Value) -> bool {
    !list(&objective["accepted"]).is_empty()
}

/// Whether an exercise can have these answers: what is written in each objective that asks for it, by
/// its id.
pub fn can_have(exercise: &Value, answers: &Value) -> bool {
    let asks = |id: &str| {
        let mut objectives = list(&exercise["objectives"]).iter();
        objectives.any(|objective| objective["id"] == id && asks(objective))
    };
    let answers = answers.as_object();
    answers.is_some_and(|answers| {
        answers
            .iter()
            .all(|(id, text)| asks(id) && text.is_string())
    })
}

/// What is written in an objective, if it asks for something and that is not right.
pub fn wrong_answer<'a>(objective: &Value, answers: &'a Value) -> Option<&'a str> {
    let id = objective["id"].as_str().unwrap_or_default();
    let given = answers[id].as_str().unwrap_or_default();
    let is_wrong =
        asks(objective) && !questions::is_accepted(objective, &objective["accepted"], given);
    is_wrong.then_some(given)
}

/// Right answers for all the objectives of an exercise that ask for something.
pub fn right_answers(exercise: &Value) -> Value {
    let objectives = list(&exercise["objectives"]).iter();
    let answers = objectives.filter_map(|objective| {
        let id = objective["id"].as_str()?;
        Some((
            id.to_string(),
            list(&objective["accepted"]).first()?.clone(),
        ))
    });
    Value::Object(answers.collect())
}

/// Points of an exercise and the most it could give. An objective without result does not count.
pub fn score(exercise: &Value, results: &[Option<bool>]) -> (f64, f64) {
    let objectives = list(&exercise["objectives"]).iter().zip(results);
    let (mut points, mut maximum) = (0.0, 0.0);
    for (objective, result) in objectives {
        let Some(achieved) = result else { continue };
        let worth = objective["points"].as_f64().unwrap_or(1.0);
        maximum += worth;
        points += if *achieved { worth } else { 0.0 };
    }
    if exercise["grading"] == "all-or-nothing" && points < maximum {
        points = 0.0;
    }
    (points, maximum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrong(check: Value, facts: Value) -> Vec<String> {
        let reasons = judge(&check, &facts);
        reasons.into_iter().map(|reason| reason.property).collect()
    }

    #[test]
    fn a_script_that_says_nothing_gives_its_exit_code() {
        let check = json!({ "kind": "script", "script": "scripts/look.sh" });
        let facts = |said: &str| json!({ "code": 3, "output": said, "errors": "\n" });
        let silent = judge(&check, &facts(""));
        assert_eq!(
            (
                &*silent[0].property,
                &*silent[0].expected,
                &*silent[0].found
            ),
            ("silent", "0", "3")
        );
        assert_eq!(judge(&check, &facts("no notice"))[0].found, "no notice");
        assert!(judge(&check, &json!({ "code": 0 })).is_empty());
    }

    #[test]
    fn what_does_not_end_in_time_says_only_that() {
        let facts = json!({ "code": null, "output": "half\n", "errors": "" });
        let expected = [Reason {
            property: "timeout-seconds".into(),
            expected: "5".into(),
            found: "half".into(),
        }];
        let command = json!({
            "kind": "command", "exit-code": 0, "output-equals": "whole", "timeout-seconds": 5,
        });
        let script = json!({ "kind": "script", "timeout-seconds": 5 });
        for check in [command, script] {
            assert_eq!(judge(&check, &facts), expected);
        }
    }

    #[test]
    fn an_exit_code_is_the_same_with_and_without_sign() {
        let check = |code: i64| json!({ "kind": "command", "exit-code": code });
        let ends = |code: i64| json!({ "code": code, "output": "" });
        assert!(wrong(check(4_294_967_295), ends(-1)).is_empty());
        assert!(wrong(check(-1), ends(-1)).is_empty());
        assert_eq!(wrong(check(4_294_967_295), ends(1)), ["exit-code"]);
    }

    #[test]
    fn an_expression_is_only_shown_if_it_can_be_read() {
        let look = |wanted: &str| {
            let check = json!({ "kind": "command", "exit-code": 0, "output-matches": wanted });
            let reason = judge(&check, &json!({ "code": 0, "output": "other" })).remove(0);
            (reason.expected, reason.found)
        };
        let shown = |text: &str| (text.to_string(), "other".to_string());
        assert_eq!(look(r"(?m)^name: r\-1$"), shown("name: r-1"));
        assert_eq!(look(r"10\.0\.0\.1"), shown("10.0.0.1"));
        assert_eq!(look(r"(?m)^78 +VENTAS +active"), shown(""));
        assert_eq!(look(r"\d"), shown(""));
    }

    #[test]
    fn a_file_is_compared_property_by_property() {
        let facts = json!({
            "exists": true, "type": "file", "mode": "640", "owner": "root", "group": "adm",
            "content": "one\ntwo 2\n",
        });
        let check = |properties: Value| {
            let mut check = json!({ "kind": "file", "path": "/x", "exists": true });
            for (name, value) in properties.as_object().unwrap() {
                check[name] = value.clone();
            }
            wrong(check, facts.clone())
        };
        let right = json!({ "type": "file", "mode": "0640", "owner": "root", "contains": "two", "matches": "(?m)^two \\d$" });
        assert!(check(right).is_empty());
        let all = json!({ "type": "directory", "mode": "600", "owner": "me", "contains": "six", "matches": "^two" });
        assert_eq!(check(all), ["type", "owner", "mode", "contains", "matches"]);
        assert_eq!(check(json!({ "exists": false })), ["exists"]);
        let missing = json!({ "exists": false });
        assert_eq!(
            wrong(
                json!({ "kind": "file", "exists": true, "mode": "600" }),
                missing
            ),
            ["exists"]
        );
    }

    #[test]
    fn commands_users_services_and_ports() {
        let command = json!({ "kind": "command", "exit-code": 0, "output-equals": "ext4" });
        assert!(wrong(command.clone(), json!({ "code": 0, "output": "ext4\n" })).is_empty());
        let failed = wrong(command, json!({ "code": 1, "output": "" }));
        assert_eq!(failed, ["exit-code", "output-equals"]);

        let user = json!({ "exists": true, "uid": 2001, "groups": ["nora", "harbour"] });
        let check = json!({ "kind": "user", "exists": true, "uid": "2001", "groups": ["harbour"] });
        assert!(wrong(check, user.clone()).is_empty());
        let check = json!({ "kind": "user", "exists": true, "uid": 1, "groups": ["other"] });
        assert_eq!(wrong(check, user), ["uid", "groups"]);

        let check = json!({ "kind": "user", "exists": true, "password": "a b" });
        let facts = |right: bool| json!({ "exists": true, "password": right });
        assert!(wrong(check.clone(), facts(true)).is_empty());
        assert_eq!(wrong(check.clone(), facts(false)), ["password"]);
        let unknown = json!({ "exists": true, "password": null });
        assert_eq!(wrong(check, unknown), ["password-unknown"]);

        let service = json!({ "running": "active", "enabled": "disabled" });
        let check = json!({ "kind": "service", "running": true, "enabled": true });
        assert_eq!(wrong(check.clone(), service.clone()), ["enabled"]);
        for (said, starts) in [
            ("alias", true),
            ("generated", true),
            ("enabled-runtime", false),
        ] {
            let service = json!({ "running": "active", "enabled": said });
            assert_eq!(wrong(check.clone(), service).is_empty(), starts, "{said}");
        }
        assert!(wrong(json!({ "kind": "service", "enabled": false }), service).is_empty());

        let port = json!({ "kind": "port", "port": "80", "protocol": "tcp", "open": false });
        assert_eq!(question(&port).unwrap()["port"], 80);
        assert_eq!(wrong(port, json!({ "open": true })), ["open"]);
        let used = json!({ "kind": "procedure", "used": [{ "program": "useradd" }] });
        assert_eq!(question(&used).unwrap()["programs"], json!(["useradd"]));
        let facts = json!({ "used": [{ "program": "useradd", "arguments": "-m" }] });
        assert!(wrong(used.clone(), facts).is_empty());
        assert_eq!(wrong(used, json!({ "used": [] })), ["used"]);
        let not_used = json!({ "kind": "procedure", "not-used": [{ "program": "useradd" }] });
        assert!(wrong(not_used.clone(), json!({ "used": [] })).is_empty());
        for unknown in [json!({}), json!({ "used": [{}] })] {
            assert_eq!(wrong(not_used.clone(), unknown), ["answer"]);
        }
        assert!(question(&json!({ "kind": "another" })).is_none());
    }

    #[test]
    fn a_value_in_an_expression_only_matches_itself() {
        let mut exercise = json!({
            "statement": "{{var.a}}",
            "objectives": [{ "checks": [{ "kind": "file", "matches": "^{{var.a}}$", "path": "/{{var.a}}" }] }],
        });
        let value = |placeholder: Placeholder| match placeholder {
            Placeholder::Variable("a") => Some("1.5 {{var.a}}".to_string()),
            _ => None,
        };
        fill(&mut exercise, &value);
        let check = &exercise["objectives"][0]["checks"][0];
        let statement = exercise["statement"].as_str().unwrap();
        assert_eq!(markdown::revealed(statement), "1.5 {{var.a}}");
        assert_eq!(check["path"], "/1.5 {{var.a}}");
        let expression = check["matches"].as_str().unwrap();
        assert!(matches(expression, "1.5 {{var.a}}") && !matches(expression, "1x5 {{var.a}}"));
        assert!(matches(expression, "1.5 {{var.a}}\n"));
        assert_eq!(check.as_object().unwrap().len(), 3);
    }

    #[test]
    fn what_the_author_names_is_not_an_expression_whatever_its_name() {
        let mut exercise = json!({ "objectives": [{ "checks": [
            { "kind": "script", "parameters": { "arguments": "{{var.a}}", "matches": 1 } },
            { "kind": "cloud-resource", "properties": { "arguments": "{{var.a}}" } },
            { "kind": "procedure", "used": [{ "program": "ls", "arguments": "{{var.a}}" }] },
        ] }] });
        fill(&mut exercise, &|_| Some("/srv/my-team".to_string()));
        let checks = &exercise["objectives"][0]["checks"];
        assert_eq!(checks[0]["parameters"]["arguments"], "/srv/my-team");
        assert_eq!(checks[1]["properties"]["arguments"], "/srv/my-team");
        assert_eq!(checks[2]["used"][0]["arguments"], r"/srv/my\-team");
    }

    #[test]
    fn a_number_is_the_same_with_zeros_in_front() {
        let facts = json!({ "exists": true, "uid": 123, "gid": "50" });
        let check = |uid: &str, gid: &str| {
            let check = json!({ "kind": "user", "exists": true, "uid": uid, "gid": gid });
            wrong(check, facts.clone())
        };
        assert!(check("0123", "00050").is_empty());
        assert_eq!(check("1230", "5"), ["uid", "gid"]);
        let unknown = json!({ "exists": true });
        let root = json!({ "kind": "user", "exists": true, "uid": "0" });
        assert_eq!(wrong(root, unknown), ["uid"]);
    }

    #[test]
    fn what_cannot_be_checked_does_not_count() {
        let mut exercise =
            json!({ "objectives": [{ "points": 2 }, { "points": 1 }, { "points": 5 }] });
        let results = [Some(true), Some(false), None];
        assert_eq!(score(&exercise, &results), (2.0, 3.0));
        exercise["grading"] = json!("all-or-nothing");
        assert_eq!(score(&exercise, &results), (0.0, 3.0));
        assert_eq!(score(&exercise, &[Some(true); 3]), (8.0, 8.0));
    }
}
