//! Prepares a set of questions, hides its answers and grades them, for any kind of question.

use std::collections::{BTreeMap, BTreeSet};

use markdown::revealed;
use serde_json::{Value, json};
use standard::certification::{list, strings};
use standard::text;

use super::random::Random;
use super::texts;
use super::variables::{self, Values};
use crate::error::{Code, Error, Result};

/// Fixes how the questions of a set are going to be seen: values, and order of the options. The
/// result has the answers, and is what an attempt keeps.
pub fn prepare(set: &Value, values: &Values, random: &mut Random) -> Value {
    let mut set = set.clone();
    let known = variables::lookup(values);
    texts::fill(&mut set, &texts::OF_SET, &known);
    variables::fill_with(&mut set, &known);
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
                let rights = pairs.filter_map(|pair| pair["right"].as_str());
                question["choices"] = choices(rights.chain(strings(&question["decoys"])), random);
            }
            "gaps" => {
                let gaps = question["gaps"].as_array_mut().into_iter().flatten();
                for gap in gaps.filter(|gap| gap["decoys"].is_array()) {
                    let all = strings(&gap["accepted"]).chain(strings(&gap["decoys"]));
                    gap["choices"] = choices(all, random);
                }
            }
            "number" => {
                // It can be a variable, which is a text.
                let written = question["value"].as_str().and_then(number);
                if let Some(value) = written {
                    question["value"] = json!(value);
                }
            }
            _ => {}
        }
    }
    set
}

/// All the different ones, in any order.
fn choices<'a>(all: impl Iterator<Item = &'a str>, random: &mut Random) -> Value {
    let different: BTreeMap<String, &str> = all.map(|text| (revealed(text), text)).collect();
    let mut choices: Vec<_> = different.into_values().collect();
    random.shuffle(&mut choices);
    json!(choices)
}

/// A number as the learner writes it, with a point or a comma for its decimals.
fn number(text: &str) -> Option<f64> {
    let number = text.trim().replace(',', ".").parse::<f64>().ok();
    number.filter(|number| number.is_finite())
}

/// What the learner can see of a question before answering.
pub fn visible(question: &Value) -> Value {
    let mut visible = json!({ "kind": question["kind"], "text": question["text"] });
    if question["options"].is_array() {
        let options = list(&question["options"]).iter();
        visible["options"] = options
            .map(|option| json!({ "id": option["id"], "text": option["text"] }))
            .collect();
    }
    if question["gaps"].is_array() {
        let gaps = list(&question["gaps"]).iter();
        visible["gaps"] = gaps
            .map(|gap| json!({ "id": gap["id"], "choices": gap["choices"] }))
            .collect();
    }
    if question["areas"].is_array() {
        visible["areas"] = question["areas"].clone();
        visible["image"] = question["image"].clone();
        visible["several"] = json!(list(&question["answers"]).len() > 1);
    }
    if question["penalty"]
        .as_f64()
        .is_some_and(|penalty| penalty > 0.0)
    {
        visible["penalty"] = question["penalty"].clone();
    }
    if question["unit"].is_string() {
        visible["unit"] = question["unit"].clone();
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

/// The right answer, written as the learner would give it. For `text` and each gap, every accepted one.
pub fn right_answer(question: &Value) -> Value {
    match question["kind"].as_str().unwrap_or_default() {
        "single" => question["answer"].clone(),
        "match" => {
            // One can have a value where the other has the same written.
            let read = |choice: &Value| choice.as_str().map(revealed);
            let position = |right: &Value| {
                let mut choices = list(&question["choices"]).iter();
                choices.position(|choice| read(choice) == read(right))
            };
            let pairs = list(&question["pairs"]).iter().map(|pair| {
                let id = pair["id"].as_str().unwrap_or_default();
                (id.to_string(), json!(position(&pair["right"])))
            });
            Value::Object(pairs.collect())
        }
        "text" => question["accepted"].clone(),
        "number" => question["value"].clone(),
        "gaps" => {
            let gaps = list(&question["gaps"]).iter();
            let gaps = gaps.filter_map(|gap| Some((gap["id"].as_str()?, &gap["accepted"])));
            json!(gaps.collect::<BTreeMap<_, _>>())
        }
        _ => question["answers"].clone(),
    }
}

/// Grades an answer from 0 to 1, as the standard says.
///
/// - `single`: the id of an option.
/// - `multiple`, `order` and `hotspot`: a list of ids.
/// - `match`: for each pair, the position of its choice.
/// - `text` and `number`: what is written.
/// - `gaps`: for each gap, what is written or chosen.
pub fn grade(question: &Value, answer: &Value) -> Result<f64> {
    let invalid = || Error::new(Code::InvalidRequest, "answer");
    let right = right_answer(question);
    let known = match question["kind"] == "hotspot" {
        true => ids(&question["areas"]),
        false => ids(&question["options"]),
    };
    let partial = question["grading"] == "partial";
    let whole = |is_right: bool| if is_right { 1.0 } else { 0.0 };
    match question["kind"].as_str().unwrap_or_default() {
        "single" => {
            let options = list(&question["options"]).iter();
            let mut chosen = options.filter(|option| option["id"] == *answer);
            let chosen = chosen.next().ok_or_else(invalid)?;
            let credit = chosen["credit"].as_f64().unwrap_or(0.0);
            Ok(if *answer == right { 1.0 } else { credit })
        }
        "multiple" | "hotspot" => {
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
            let given = answer.as_str().ok_or_else(invalid)?;
            Ok(whole(is_accepted(question, &right, given)))
        }
        "gaps" => {
            let given = answer.as_object().ok_or_else(invalid)?;
            let right = right.as_object().ok_or_else(invalid)?;
            let is_known =
                |(id, text): (&String, &Value)| right.contains_key(id) && text.is_string();
            if !given.iter().all(is_known) {
                return Err(invalid());
            }
            let hits = right_gaps(question, Some(answer));
            let hits = hits.values().filter(|is_right| **is_right);
            Ok(fraction(hits.count(), right.len(), partial))
        }
        "number" => {
            let given = number(answer.as_str().ok_or_else(invalid)?);
            let right = right.as_f64().ok_or_else(invalid)?;
            let tolerance = question["tolerance"].as_f64().unwrap_or(0.0);
            let is_right = given.is_some_and(|given| {
                // The decimals of a computer are not exact, and less so those of a greater number.
                let greatest = [right, tolerance, given].map(f64::abs).into_iter();
                let margin = tolerance + 1e-15 * greatest.fold(1.0, f64::max);
                (given - right).abs() <= margin
            });
            Ok(whole(is_right))
        }
        _ => Err(invalid()),
    }
}

/// Whether each gap is right.
pub fn right_gaps(question: &Value, answer: Option<&Value>) -> BTreeMap<String, bool> {
    let given = |id: &str| answer.and_then(|answer| answer[id].as_str());
    let gaps = list(&question["gaps"]).iter().filter_map(|gap| {
        let id = gap["id"].as_str()?;
        let is_right =
            given(id).is_some_and(|given| is_accepted(question, &gap["accepted"], given));
        Some((id.to_string(), is_right))
    });
    gaps.collect()
}

/// Whether something written is one of the accepted answers of a question, or of an objective.
pub fn is_accepted(question: &Value, accepted: &Value, given: &str) -> bool {
    let normal = |text: &str| text::normal(text, question["case-sensitive"] == true);
    strings(accepted).any(|accepted| normal(accepted) == normal(given))
}

/// Whether the learner has left the question blank.
pub fn is_blank(answer: &Value) -> bool {
    match answer {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(entries) => entries.values().all(is_blank),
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
        Some(0.0) => -question["penalty"].as_f64().unwrap_or(0.0) * maximum,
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
            "number" => {
                question["value"] = json!("2.5");
                question["tolerance"] = json!(0.1);
                return prepared(question);
            }
            "gaps" => {
                question["gaps"] = json!([
                    { "id": "a", "accepted": ["add", "allow"] },
                    { "id": "b", "accepted": ["tcp"], "decoys": ["arp", "icmp"] },
                ]);
                return prepared(question);
            }
            "hotspot" => {
                question["answers"] = json!(["a", "b"]);
                question["areas"] = json!([{ "id": "a" }, { "id": "b" }, { "id": "c" }]);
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
    fn a_value_is_the_same_as_what_is_written_with_its_signs() {
        let set = json!({ "questions": [{
            "kind": "match", "text": "`{{var.a}}`", "decoys": ["2 *b*", "{{var.a}} c"],
            "pairs": [
                { "id": "one", "left": "A", "right": "{{var.a}} b" },
                { "id": "two", "left": "B", "right": "2 b" },
            ],
        }] });
        let values = Values::from([("a".to_string(), "2".to_string())]);
        let question = &prepare(&set, &values, &mut Random::new(3))["questions"][0];
        assert_eq!(list(&question["choices"]).len(), 3);
        let right = right_answer(question);
        assert!(right["one"].is_u64() && right["one"] == right["two"]);
        assert_eq!(graded(question, right), 1.0);
    }

    #[test]
    fn the_right_answer_gets_everything() {
        for kind in ["single", "multiple", "order", "match", "hotspot"] {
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

    /// Any other application that says that it reads the standard has to give the same.
    #[test]
    fn every_answer_gives_what_the_standard_says() {
        let cases = standard::conformance::scoring();
        for case in list(&cases["questions"]) {
            let question = prepared(case["question"].clone());
            for answer in list(&case["answers"]) {
                let mut given = answer["answer"].clone();
                if question["kind"] == "match" {
                    // Here a pair says the position of its choice.
                    for chosen in given.as_object_mut().unwrap().values_mut() {
                        let choices = list(&question["choices"]);
                        *chosen =
                            json!(choices.iter().position(|choice| choice == chosen).unwrap());
                    }
                }
                let of = format!("{} {}", question["id"], answer["answer"]);
                assert_eq!(is_blank(&given), answer["blank"] == true, "{of}");
                if let Some(fraction) = answer["fraction"].as_f64() {
                    assert_eq!(graded(&question, given), fraction, "{of}");
                }
            }
        }
    }

    #[test]
    fn a_number_admits_its_margin() {
        let question = question("number", false);
        for right in ["2.5", " 2,5 ", "2.4", "2.6", "+2.50"] {
            assert_eq!(graded(&question, json!(right)), 1.0, "{right}");
        }
        for wrong in ["2.39", "2.61", "-2.5", "two", "inf"] {
            assert_eq!(graded(&question, json!(wrong)), 0.0, "{wrong}");
        }
    }

    #[test]
    fn a_number_just_at_its_limit_is_right() {
        let graded = |value: f64, tolerance: f64, answer: String| {
            let question = json!({ "kind": "number", "value": value, "tolerance": tolerance });
            graded(&question, json!(answer))
        };
        // In tenths, which are exact until they are divided.
        let written = |tenths: i32| (f64::from(tenths) / 10.0).to_string();
        for value in (1..100).step_by(3) {
            for tolerance in 1..2000 {
                let [own, admitted] = [value, tolerance].map(|tenths| f64::from(tenths) / 10.0);
                for side in [-1, 1] {
                    let limit = value + side * tolerance;
                    let of = format!("{own} {admitted} {limit}");
                    assert_eq!(graded(own, admitted, written(limit)), 1.0, "{of}");
                    assert_eq!(graded(own, admitted, written(limit + side)), 0.0, "{of}");
                }
            }
        }
        assert_eq!(graded(4_294_967_296.0, 0.0, "4294967294".into()), 0.0);
    }

    #[test]
    fn each_gap_counts() {
        let whole = question("gaps", false);
        let partial = question("gaps", true);
        assert_eq!(whole["gaps"][1]["choices"].as_array().unwrap().len(), 3);
        assert!(whole["gaps"][0]["choices"].is_null());
        let right = json!({ "a": " Allow", "b": "tcp" });
        assert_eq!(graded(&whole, right), 1.0);
        let half = json!({ "a": "add", "b": "arp" });
        assert_eq!(graded(&whole, half.clone()), 0.0);
        assert_eq!(graded(&partial, half), 0.5);
        assert_eq!(graded(&partial, json!({ "a": "add" })), 0.5);
        assert!(is_blank(&json!({ "a": " ", "b": "" })));
    }

    #[test]
    fn an_option_that_is_not_the_best_can_give_something() {
        let mut question = question("single", false);
        for option in question["options"].as_array_mut().unwrap() {
            if option["id"] == "c" {
                option["credit"] = json!(0.25);
            }
        }
        let graded = |id: &str| graded(&question, json!(id));
        assert_eq!([graded("a"), graded("b"), graded("c")], [0.0, 1.0, 0.25]);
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
            ("number", json!(1)),
            ("gaps", json!({ "z": "add" })),
            ("hotspot", json!(["z"])),
        ] {
            assert!(grade(&question(kind, true), &answer).is_err(), "{kind}");
        }
    }

    #[test]
    fn what_is_visible_does_not_reveal_the_answer() {
        let kinds = [
            "single", "multiple", "order", "match", "text", "number", "gaps", "hotspot",
        ];
        for kind in kinds {
            let mut question = question(kind, true);
            for option in question["options"].as_array_mut().into_iter().flatten() {
                option["explanation"] = json!("because");
                option["credit"] = json!(0.5);
            }
            question["explanation"] = json!("because");
            let visible = visible(&question);
            let keys: Vec<_> = visible.as_object().unwrap().keys().cloned().collect();
            let known = [
                "areas", "choices", "gaps", "image", "kind", "options", "pairs", "several", "text",
            ];
            let text = visible.to_string();
            for hidden in ["because", "credit", "accepted", "decoys"] {
                assert!(!text.contains(hidden), "{text}");
            }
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
            (1.0, 4.0)
        );
        assert_eq!(total(&[(&normal, None), (&hidden, Some(1.0))]), (0.0, 2.0));
        assert_eq!(total(&[(&normal, Some(0.0))]), (0.0, 2.0));
    }
}
