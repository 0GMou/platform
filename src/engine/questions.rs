//! Prepares a set of questions, hides its answers and grades them, for any kind of question.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::random::Random;
use super::variables::{self, Values};
use crate::error::{Code, Error, Result};

/// Fixes how the questions of a set are going to be seen: values, and order of the options. The
/// result has the answers, and is what an attempt keeps.
pub fn prepare(set: &Value, values: &Values, random: &mut Random) -> Value {
    let mut set = set.clone();
    variables::fill(&mut set, values);
    let questions = set["questions"].as_array_mut();
    for question in questions.into_iter().flatten() {
        match question["kind"].as_str().unwrap_or_default() {
            "single" | "multiple" if question["shuffle"] == true => {
                if let Some(options) = question["options"].as_array_mut() {
                    random.shuffle(options);
                }
            }
            "order" => {
                let right = ids(&question["options"]);
                if let Some(options) = question["options"].as_array_mut() {
                    // Showing them already sorted would give the answer away.
                    while ids(&json!(options)) == right {
                        random.shuffle(options);
                    }
                }
                question["answers"] = json!(right);
            }
            "match" => {
                let pairs = list(&question["pairs"]).iter();
                let choices: BTreeSet<&str> = pairs
                    .filter_map(|pair| pair["right"].as_str())
                    .chain(strings(&question["decoys"]))
                    .collect();
                let mut choices: Vec<_> = choices.into_iter().collect();
                random.shuffle(&mut choices);
                question["choices"] = json!(choices);
            }
            _ => {}
        }
    }
    set
}

/// What the learner can see of a question before answering.
pub fn visible(question: &Value) -> Value {
    let mut visible = json!({ "kind": question["kind"], "text": question["text"] });
    if let Some(options) = question.get("options") {
        visible["options"] = options.clone();
    }
    if let Some(choices) = question.get("choices") {
        let lefts = list(&question["pairs"]).iter();
        visible["pairs"] = lefts
            .map(|pair| json!({ "id": pair["id"], "text": pair["left"] }))
            .collect();
        visible["choices"] = choices.clone();
    }
    visible
}

/// The right answer, written as the learner would give it. For `text`, every accepted one.
pub fn right_answer(question: &Value) -> Value {
    match question["kind"].as_str().unwrap_or_default() {
        "single" => question["answer"].clone(),
        "match" => {
            let position =
                |right: &Value| list(&question["choices"]).iter().position(|c| c == right);
            let pairs = list(&question["pairs"]).iter().map(|pair| {
                let id = pair["id"].as_str().unwrap_or_default();
                (id.to_string(), json!(position(&pair["right"])))
            });
            Value::Object(pairs.collect())
        }
        "text" => question["accepted"].clone(),
        _ => question["answers"].clone(),
    }
}

/// Grades an answer from 0 to 1, as the standard says.
///
/// - `single`: the id of an option.
/// - `multiple` and `order`: a list of ids.
/// - `match`: for each pair, the position of its choice.
/// - `text`: the text.
pub fn grade(question: &Value, answer: &Value) -> Result<f64> {
    let invalid = || Error::new(Code::InvalidRequest, "answer");
    let right = right_answer(question);
    let known = ids(&question["options"]);
    let partial = question["grading"] == "partial";
    let whole = |is_right: bool| if is_right { 1.0 } else { 0.0 };
    match question["kind"].as_str().unwrap_or_default() {
        "single" => {
            let chosen = answer
                .as_str()
                .filter(|id| known.iter().any(|known| known == id));
            Ok(whole(chosen.ok_or_else(invalid)? == right))
        }
        "multiple" => {
            let chosen = known_ids(answer, &known).ok_or_else(invalid)?;
            let chosen: BTreeSet<&str> = chosen.into_iter().collect();
            let right: BTreeSet<&str> = strings(&right).collect();
            if !partial {
                return Ok(whole(chosen == right));
            }
            let hits = chosen.intersection(&right).count() as f64;
            let misses = chosen.difference(&right).count() as f64;
            Ok(((hits - misses) / right.len() as f64).max(0.0))
        }
        "order" => {
            let given = known_ids(answer, &known).filter(|given| given.len() == known.len());
            let given = given.ok_or_else(invalid)?;
            let right: Vec<&str> = strings(&right).collect();
            let hits = given.iter().zip(&right).filter(|(a, b)| a == b).count();
            Ok(fraction(hits, right.len(), partial))
        }
        "match" => {
            let given = answer.as_object().ok_or_else(invalid)?;
            let right = right.as_object().ok_or_else(invalid)?;
            if given.keys().any(|id| !right.contains_key(id)) {
                return Err(invalid());
            }
            let hits = right
                .iter()
                .filter(|(id, right)| given.get(*id) == Some(right));
            Ok(fraction(hits.count(), right.len(), partial))
        }
        "text" => {
            let exact = question["case-sensitive"] == true;
            let normal = |text: &str| match exact {
                true => text.trim().to_string(),
                false => text.trim().to_lowercase(),
            };
            let given = normal(answer.as_str().ok_or_else(invalid)?);
            Ok(whole(
                strings(&right).any(|accepted| normal(accepted) == given),
            ))
        }
        _ => Err(invalid()),
    }
}

/// Whether the learner has left the question blank.
pub fn is_blank(answer: &Value) -> bool {
    match answer {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(entries) => entries.is_empty(),
        _ => false,
    }
}

/// Points of an answer and the most it could give. `None` is a blank answer.
pub fn points(question: &Value, fraction: Option<f64>) -> (f64, f64) {
    if question["scored"] == false {
        return (0.0, 0.0);
    }
    let maximum = question["points"].as_f64().unwrap_or(1.0);
    let points = match fraction {
        None => 0.0,
        Some(0.0) => -question["penalty"].as_f64().unwrap_or(0.0),
        Some(fraction) => fraction * maximum,
    };
    (points, maximum)
}

/// The same for a set of questions, which never gives less than 0.
pub fn score<'a>(graded: impl Iterator<Item = (&'a Value, Option<f64>)>) -> (f64, f64) {
    let (points, maximum) = graded
        .map(|(question, fraction)| points(question, fraction))
        .fold((0.0, 0.0), |total, one| (total.0 + one.0, total.1 + one.1));
    (points.max(0.0), maximum)
}

fn fraction(hits: usize, total: usize, partial: bool) -> f64 {
    match partial {
        true => hits as f64 / total as f64,
        false if hits == total => 1.0,
        false => 0.0,
    }
}

fn ids(options: &Value) -> Vec<String> {
    let ids = list(options)
        .iter()
        .filter_map(|option| option["id"].as_str());
    ids.map(str::to_string).collect()
}

/// The ids of an answer, when all exist and none is repeated.
fn known_ids<'a>(answer: &'a Value, known: &[String]) -> Option<Vec<&'a str>> {
    let given: Vec<&str> = answer
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()?;
    let different: BTreeSet<_> = given.iter().collect();
    let valid = different.len() == given.len()
        && given.iter().all(|id| known.iter().any(|known| known == id));
    valid.then_some(given)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(kind: &str, partial: bool) -> Value {
        let options = json!([{ "id": "a", "text": "A" }, { "id": "b", "text": "B" }, { "id": "c", "text": "C" }]);
        let mut question = json!({
            "kind": kind, "text": "?", "shuffle": true,
            "grading": if partial { "partial" } else { "all-or-nothing" },
        });
        match kind {
            "single" => question["answer"] = json!("b"),
            "multiple" => question["answers"] = json!(["a", "b"]),
            "match" => {
                question["decoys"] = json!(["z"]);
                question["pairs"] = json!([
                    { "id": "a", "left": "A", "right": "x" },
                    { "id": "b", "left": "B", "right": "x" },
                    { "id": "c", "left": "C", "right": "y" },
                ]);
                return prepared(question);
            }
            "text" => {
                question["accepted"] = json!(["One", "1"]);
                return prepared(question);
            }
            _ => {}
        }
        question["options"] = options;
        prepared(question)
    }

    fn prepared(question: Value) -> Value {
        let set = json!({ "questions": [question] });
        prepare(&set, &Values::new(), &mut Random::new(3))["questions"][0].clone()
    }

    fn graded(question: &Value, answer: Value) -> f64 {
        grade(question, &answer).unwrap()
    }

    #[test]
    fn the_right_answer_gets_everything() {
        for kind in ["single", "multiple", "order", "match"] {
            for partial in [false, true] {
                let question = question(kind, partial);
                assert_eq!(graded(&question, right_answer(&question)), 1.0, "{kind}");
            }
        }
        assert_eq!(graded(&question("text", false), json!(" oNE ")), 1.0);
    }

    #[test]
    fn partial_answers_follow_the_formula_of_the_standard() {
        let multiple = question("multiple", true);
        assert_eq!(graded(&multiple, json!(["a"])), 0.5);
        assert_eq!(graded(&multiple, json!(["a", "b", "c"])), 0.5);
        assert_eq!(graded(&multiple, json!(["c"])), 0.0);
        assert_eq!(graded(&question("multiple", false), json!(["a"])), 0.0);

        assert_eq!(
            graded(&question("order", true), json!(["a", "c", "b"])),
            1.0 / 3.0
        );
        assert_eq!(
            graded(&question("order", false), json!(["a", "c", "b"])),
            0.0
        );

        let mut answer = right_answer(&question("match", true));
        // Two pairs share a choice, and the choices are not repeated.
        assert_eq!(answer["a"], answer["b"]);
        answer["c"] = answer["a"].clone();
        assert_eq!(graded(&question("match", true), answer.clone()), 2.0 / 3.0);
        assert_eq!(graded(&question("match", false), answer), 0.0);
    }

    #[test]
    fn upper_case_matters_only_when_declared() {
        let mut question = question("text", false);
        question["case-sensitive"] = json!(true);
        assert_eq!(graded(&question, json!("one")), 0.0);
        assert_eq!(graded(&question, json!("One ")), 1.0);
    }

    #[test]
    fn impossible_answers_are_rejected() {
        for (kind, answer) in [
            ("single", json!("z")),
            ("multiple", json!(["a", "a"])),
            ("multiple", json!("a")),
            ("order", json!(["a", "b"])),
            ("match", json!({ "z": 0 })),
            ("text", json!(1)),
        ] {
            assert!(grade(&question(kind, true), &answer).is_err(), "{kind}");
        }
    }

    #[test]
    fn what_is_visible_does_not_reveal_the_answer() {
        for kind in ["single", "multiple", "order", "match", "text"] {
            let mut question = question(kind, true);
            question["explanation"] = json!("because");
            let visible = visible(&question);
            let keys: Vec<_> = visible.as_object().unwrap().keys().cloned().collect();
            let known = ["choices", "kind", "options", "pairs", "text"];
            assert!(
                keys.iter().all(|key| known.contains(&key.as_str())),
                "{keys:?}"
            );
        }
        // Every order is possible except the right one.
        for seed in 0..50 {
            let set = json!({ "questions": [{ "kind": "order", "options": [{ "id": "a" }, { "id": "b" }] }] });
            let set = prepare(&set, &Values::new(), &mut Random::new(seed));
            assert_eq!(ids(&set["questions"][0]["options"]), ["b", "a"]);
        }
    }

    #[test]
    fn the_score_takes_penalties_and_leaves_out_what_does_not_count() {
        let normal = json!({ "points": 2, "penalty": 0.5, "scored": true });
        let hidden = json!({ "points": 5, "penalty": 0, "scored": false });
        let total = |answers: &[(&Value, Option<f64>)]| score(answers.iter().copied());
        assert_eq!(
            total(&[(&normal, Some(1.0)), (&normal, Some(0.0))]),
            (1.5, 4.0)
        );
        assert_eq!(total(&[(&normal, None), (&hidden, Some(1.0))]), (0.0, 2.0));
        assert_eq!(total(&[(&normal, Some(0.0))]), (0.0, 2.0));
    }
}
