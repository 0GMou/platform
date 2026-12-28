//! Values of the variables that a certification declares.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};
use standard::certification::strings;
use standard::network::Network;
use standard::text::{self, Placeholder};

use super::random::Random;
use crate::error::{Code, Error, Result};

pub type Values = BTreeMap<String, String>;

/// Tries for one value, and for the whole group, before saying that it is impossible.
const TRIES: usize = 200;

/// Generates the values of several groups. `groups` are the tables of `variables/`.
pub fn generate(groups: &[&Value], random: &mut Random) -> Result<Values> {
    let mut values = Values::new();
    for group in groups {
        let Some(group) = group.as_object() else {
            continue;
        };
        let generated = (0..TRIES).find_map(|_| generate_group(group, random));
        values.extend(generated.ok_or_else(|| {
            let names: Vec<_> = group.keys().map(String::as_str).collect();
            Error::new(Code::ImpossibleValues, names.join(", "))
        })?);
    }
    Ok(values)
}

fn generate_group(group: &Map<String, Value>, random: &mut Random) -> Option<Values> {
    let mut values = Values::new();
    let mut networks = BTreeMap::new();
    let different = different(group);
    // Addresses need the networks, lookups the choices, and texts everything else.
    for turn in [
        &["network", "choice", "integer", "string"][..],
        &["address", "lookup"],
        &["text"],
    ] {
        for (name, variable) in group {
            if !turn.contains(&kind(variable)) {
                continue;
            }
            let value = (0..TRIES).find_map(|_| {
                let value = match kind(variable) {
                    "text" => compose(group, name, &values),
                    "lookup" => {
                        let source = values.get(variable["from"].as_str()?)?;
                        plain(variable["values"].get(source)?)
                    }
                    _ => draw(variable, name, &mut networks, random)?,
                };
                let others = different.get(name.as_str()).into_iter().flatten();
                let mut others = others.filter_map(|other| values.get(*other));
                (!others.any(|other| *other == value)).then_some(value)
            })?;
            values.insert(name.clone(), value);
        }
    }
    Some(values)
}

fn kind(variable: &Value) -> &str {
    variable["kind"].as_str().unwrap_or_default()
}

fn draw(
    variable: &Value,
    name: &str,
    networks: &mut BTreeMap<String, Network>,
    random: &mut Random,
) -> Option<String> {
    let between = |random: &mut Random| {
        let minimum = i128::from(variable["minimum"].as_i64()?);
        let maximum = i128::from(variable["maximum"].as_i64()?);
        let size = u128::try_from(maximum - minimum + 1).ok()?;
        Some(minimum + random.below(size) as i128)
    };
    Some(match kind(variable) {
        "choice" => plain(random.pick(variable["values"].as_array()?)),
        "integer" => between(random)?.to_string(),
        "string" => {
            let characters: Vec<char> = match variable["characters"].as_str()? {
                "alphanumeric" => ('a'..='z').chain('A'..='Z').chain('0'..='9').collect(),
                "hexadecimal" => ('0'..='9').chain('a'..='f').collect(),
                "digits" => ('0'..='9').collect(),
                _ => ('a'..='z').collect(),
            };
            let length = variable["length"].as_u64()?;
            (0..length).map(|_| *random.pick(&characters)).collect()
        }
        "network" => {
            let pool = Network::parse(variable["pool"].as_str()?)?;
            let prefix = variable["prefix"].as_u64()? as u32;
            let network = pool.subnet(prefix, random.below(pool.subnets(prefix)));
            networks.insert(name.to_string(), network);
            network.to_string()
        }
        "address" => {
            let network = networks.get(variable["network"].as_str()?)?;
            network.address(between(random)? as u128).to_string()
        }
        _ => return None,
    })
}

/// Text composed from other variables, which can be texts too.
fn compose(group: &Map<String, Value>, name: &str, values: &Values) -> String {
    let template = group[name]["value"].as_str().unwrap_or_default();
    text::replace(template, |placeholder| match placeholder {
        Placeholder::Variable(other) => Some(match values.get(other) {
            Some(value) => value.clone(),
            None => compose(group, other, values),
        }),
        _ => None,
    })
}

/// The variables that must not have the value of each one. `distinct-from` works in both directions,
/// whichever of the two is generated first.
fn different(group: &Map<String, Value>) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut different: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (name, variable) in group {
        for other in strings(&variable["distinct-from"]) {
            different.entry(name).or_default().insert(other);
            different.entry(other).or_default().insert(name);
        }
    }
    different
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Puts the values in every text, only once: a value is never read as a template.
pub fn fill(content: &mut Value, values: &Values) {
    fill_with(content, &lookup(values));
}

pub fn lookup(values: &Values) -> impl Fn(Placeholder) -> Option<String> {
    |placeholder| match placeholder {
        Placeholder::Variable(name) => values.get(name).cloned(),
        _ => None,
    }
}

/// The same with any source of values.
pub fn fill_with(content: &mut Value, value: &impl Fn(Placeholder) -> Option<String>) {
    match content {
        Value::String(content) => *content = text::replace(content, value),
        Value::Array(items) => items.iter_mut().for_each(|item| fill_with(item, value)),
        Value::Object(entries) => entries.values_mut().for_each(|item| fill_with(item, value)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn group() -> Value {
        json!({
            "address": { "kind": "address", "network": "front", "minimum": 10, "maximum": 12, "distinct-from": ["other"] },
            "other": { "kind": "address", "network": "front", "minimum": 10, "maximum": 12, "distinct-from": [] },
            "back": { "kind": "network", "pool": "10.0.0.0/23", "prefix": 24, "distinct-from": ["front"] },
            "front": { "kind": "network", "pool": "10.0.0.0/23", "prefix": 24, "distinct-from": [] },
            "colour": { "kind": "choice", "values": ["red", 7], "distinct-from": [] },
            "code": { "kind": "string", "length": 5, "characters": "digits", "distinct-from": [] },
            "port": { "kind": "integer", "minimum": -2, "maximum": 2, "distinct-from": [] },
            "pair": { "kind": "lookup", "from": "colour", "values": { "red": "warm", "7": 14 } },
            "a-text": { "kind": "text", "value": "{{var.link}}!" },
            "link": { "kind": "text", "value": "http://{{var.address}}:{{var.port}} {{param.x}}" },
        })
    }

    #[test]
    fn values_meet_their_limits() {
        let group = group();
        for seed in 0..200 {
            let values = generate(&[&group], &mut Random::new(seed)).unwrap();
            assert_ne!(values["address"], values["other"]);
            assert_ne!(values["front"], values["back"]);
            let start = values["front"].strip_suffix("0/24").unwrap();
            let position: u8 = values["address"]
                .strip_prefix(start)
                .unwrap()
                .parse()
                .unwrap();
            assert!((10..=12).contains(&position));
            let pair = [&values["colour"], &values["pair"]].map(String::as_str);
            assert!([["red", "warm"], ["7", "14"]].contains(&pair));
            assert!(values["code"].len() == 5 && values["code"].parse::<u32>().is_ok());
            assert!((-2..=2).contains(&values["port"].parse::<i32>().unwrap()));
            let link = format!(
                "http://{}:{} {{{{param.x}}}}!",
                values["address"], values["port"]
            );
            assert_eq!(values["a-text"], link);
        }
    }

    #[test]
    fn a_seed_repeats_the_values() {
        let group = group();
        let generate = |seed| generate(&[&group], &mut Random::new(seed)).unwrap();
        assert_eq!(generate(5), generate(5));
        assert_ne!(generate(5), generate(6));
    }

    #[test]
    fn impossible_groups_are_reported() {
        let one = json!({ "kind": "choice", "values": ["x"], "distinct-from": ["b"] });
        let two = json!({ "kind": "choice", "values": ["x"], "distinct-from": [] });
        let group = json!({ "a": one, "b": two });
        let error = generate(&[&group], &mut Random::new(1)).unwrap_err();
        assert_eq!(error.code, Code::ImpossibleValues);
    }

    #[test]
    fn a_value_is_not_read_as_a_template() {
        let values = Values::from([
            ("a".to_string(), "{{var.b}}".to_string()),
            ("b".to_string(), "no".to_string()),
        ]);
        let mut content = json!({ "list": ["{{var.a}} {{var.unknown}}"] });
        fill(&mut content, &values);
        assert_eq!(content, json!({ "list": ["{{var.b}} {{var.unknown}}"] }));
    }
}
