//! Values of the variables that a certification declares.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};
use standard::certification::{list, strings};
use standard::network::Network;
use standard::text::{self, Placeholder};

use super::random::Random;
use crate::error::{Code, Error, Result};

pub type Values = BTreeMap<String, String>;

/// Values that are tried for one variable. They are twice as many as the variables that a group can have, so
/// one that has more values than those always finds one that is free.
const TRIES: usize = 2_000;
/// Values that are tried in a group, in all its variables, before it begins again.
const STEPS: usize = 20_000;
/// Times that a group begins before saying that it is impossible.
const ROUNDS: usize = 20;

/// Generates the values of several groups. `groups` are the tables of `variables/`.
pub fn generate(groups: &[&Value], random: &mut Random) -> Result<Values> {
    let mut values = Values::new();
    for group in groups {
        let Some(group) = group.as_object() else {
            continue;
        };
        let order = order(group);
        let generated = (0..ROUNDS).find_map(|_| generate_group(group, &order, random));
        values.extend(generated.ok_or_else(|| {
            let names: Vec<_> = group.keys().map(String::as_str).collect();
            Error::new(Code::ImpossibleValues, names.join(", "))
        })?);
    }
    Ok(values)
}

/// The variables of a group in the order in which they get their value, with how many each one can have. The
/// first ones are those with few, which the others would take. One that comes from others goes just after
/// them, so that what cannot be is known before going on.
fn order(group: &Map<String, Value>) -> Vec<(u128, &str)> {
    let mut pending: Vec<_> = group
        .iter()
        .map(|(name, variable)| (amount(variable), name.as_str(), sources(group, variable)))
        .collect();
    pending.sort_unstable();
    let mut order = Vec::new();
    let mut known = BTreeSet::new();
    while let Some(next) = pending.iter().position(|(.., own)| own.is_subset(&known)) {
        let (amount, name, _) = pending.remove(next);
        known.insert(name);
        order.push((amount, name));
    }
    order
}

/// The variables of the group from which one takes its value.
fn sources<'a>(group: &'a Map<String, Value>, variable: &'a Value) -> BTreeSet<&'a str> {
    let text = |name: &str| variable[name].as_str();
    let names: Vec<_> = match kind(variable) {
        "address" => text("network").into_iter().collect(),
        "lookup" => text("from").into_iter().collect(),
        "text" => named(text("value").unwrap_or_default()).collect(),
        _ => Vec::new(),
    };
    let own = names.into_iter().filter(|name| group.contains_key(*name));
    own.collect()
}

fn generate_group(
    group: &Map<String, Value>,
    order: &[(u128, &str)],
    random: &mut Random,
) -> Option<Values> {
    let mut draft = Draft {
        group,
        different: different(group),
        values: Values::new(),
        steps: STEPS,
    };
    let is_whole = draft.complete(order, random);
    is_whole.then_some(draft.values)
}

/// A group while its values are being generated.
struct Draft<'a> {
    group: &'a Map<String, Value>,
    different: BTreeMap<&'a str, BTreeSet<&'a str>>,
    values: Values,
    /// Those that are left.
    steps: usize,
}

impl Draft<'_> {
    /// Gives a value to each one of some variables, which go with how many they can have. When there is
    /// none left for one, the one before takes another.
    fn complete(&mut self, pending: &[(u128, &str)], random: &mut Random) -> bool {
        let Some(((amount, name), rest)) = pending.split_first() else {
            return true;
        };
        let tries = usize::try_from(*amount).map_or(TRIES, |amount| amount.min(TRIES));
        // If they are few, each one is tried once.
        let few = Some(*amount).filter(|amount| *amount <= TRIES as u128);
        let mut places: Vec<_> = (0..few.unwrap_or(0)).collect();
        random.shuffle(&mut places);
        for turn in 0..tries {
            if self.steps == 0 {
                return false;
            }
            self.steps -= 1;
            let mut place = places.get(turn).copied();
            let value = self.draw(name, &mut |limit| match &mut place {
                Some(place) => {
                    let number = *place % limit;
                    *place /= limit;
                    number
                }
                None => random.below(limit),
            });
            let Some(value) = value.filter(|value| self.is_free(name, value)) else {
                continue;
            };
            self.values.insert(name.to_string(), value);
            if self.complete(rest, random) {
                return true;
            }
            self.values.remove(*name);
        }
        false
    }

    /// Whether none of the variables that have to be different has a value.
    fn is_free(&self, name: &str, value: &str) -> bool {
        let others = self.different.get(name).into_iter().flatten();
        let mut others = others.filter_map(|other| self.values.get(*other));
        !others.any(|other| other == value)
    }

    /// A value of a variable, made with numbers from 0 to below the limits that `pick` receives.
    fn draw(&self, name: &str, pick: &mut dyn FnMut(u128) -> u128) -> Option<String> {
        let variable = &self.group[name];
        let known = |name: &str| self.values.get(variable[name].as_str()?);
        Some(match kind(variable) {
            "choice" => {
                let values = list(&variable["values"]);
                plain(&values[pick(values.len() as u128) as usize])
            }
            "integer" => {
                let (minimum, amount) = between(variable)?;
                (minimum + pick(amount) as i128).to_string()
            }
            "string" => {
                let characters = characters(variable);
                let length = variable["length"].as_u64()?;
                let character = |_| characters[pick(characters.len() as u128) as usize];
                (0..length).map(character).collect()
            }
            "network" => {
                let (pool, prefix) = pool(variable)?;
                pool.subnet(prefix, pick(pool.subnets(prefix))).to_string()
            }
            "address" => {
                let network = Network::parse(known("network")?)?;
                let (minimum, amount) = between(variable)?;
                let position = minimum + pick(amount) as i128;
                network.address(position as u128).to_string()
            }
            "lookup" => plain(variable["values"].get(known("from")?)?),
            _ => text::replace(variable["value"].as_str()?, lookup(&self.values)),
        })
    }
}

fn kind(variable: &Value) -> &str {
    variable["kind"].as_str().unwrap_or_default()
}

/// How many values a variable can have. One that comes from others only has one for each of theirs.
fn amount(variable: &Value) -> u128 {
    let amount = match kind(variable) {
        "choice" => Some(list(&variable["values"]).len() as u128),
        "integer" | "address" => between(variable).map(|(_, amount)| amount),
        "string" => {
            let length = variable["length"].as_u64().unwrap_or(0) as u32;
            Some((characters(variable).len() as u128).saturating_pow(length))
        }
        "network" => pool(variable).map(|(pool, prefix)| pool.subnets(prefix)),
        _ => Some(1),
    };
    amount.unwrap_or(0)
}

/// The lowest number of a variable, and how many there are up to the highest.
fn between(variable: &Value) -> Option<(i128, u128)> {
    let limit = |name: &str| variable[name].as_i64().map(i128::from);
    let (minimum, maximum) = (limit("minimum")?, limit("maximum")?);
    Some((minimum, u128::try_from(maximum - minimum + 1).ok()?))
}

fn characters(variable: &Value) -> Vec<char> {
    match variable["characters"].as_str().unwrap_or_default() {
        "alphanumeric" => ('a'..='z').chain('A'..='Z').chain('0'..='9').collect(),
        "hexadecimal" => ('0'..='9').chain('a'..='f').collect(),
        "digits" => ('0'..='9').collect(),
        _ => ('a'..='z').collect(),
    }
}

/// The network from which a variable takes its own, and the prefix of these.
fn pool(variable: &Value) -> Option<(Network, u32)> {
    let prefix = variable["prefix"].as_u64()? as u32;
    let pool = Network::parse(variable["pool"].as_str()?)?;
    pool.contains_prefix(prefix).then_some((pool, prefix))
}

/// The variables that a text has.
fn named(text: &str) -> impl Iterator<Item = &str> {
    text::placeholders(text).filter_map(|(placeholder, _)| match placeholder {
        Placeholder::Variable(name) => Some(name),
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

/// Some of the values that a text can have, among them those with the ends of each variable. `groups` are
/// the tables that it can use.
pub fn samples(groups: &[&Value], text: &str) -> Vec<String> {
    let known: BTreeMap<_, _> = named(text).map(|name| (name, ends(groups, name))).collect();
    let turns = known.values().map(Vec::len).max().unwrap_or(0).max(1);
    let turn = |turn: usize| {
        text::replace(text, |placeholder| match placeholder {
            Placeholder::Variable(name) => known[name].iter().cycle().nth(turn).cloned(),
            _ => None,
        })
    };
    (0..turns).map(turn).collect()
}

fn ends(groups: &[&Value], name: &str) -> Vec<String> {
    let find = |name: &str| {
        let mut found = groups.iter().map(|group| &group[name]);
        found.find(|variable| variable.is_object())
    };
    let Some(variable) = find(name) else {
        return Vec::new();
    };
    match kind(variable) {
        "choice" => variable["values"]
            .as_array()
            .into_iter()
            .flatten()
            .map(plain)
            .collect(),
        "lookup" => {
            let values = variable["values"].as_object().into_iter().flatten();
            values.map(|(_, value)| plain(value)).collect()
        }
        "integer" => [&variable["minimum"], &variable["maximum"]]
            .map(plain)
            .into(),
        "network" => subnets(variable).iter().map(Network::to_string).collect(),
        "address" => {
            let network = variable["network"].as_str().and_then(find);
            let networks = network.map(subnets).unwrap_or_default();
            let ends = ["minimum", "maximum"].map(|end| variable[end].as_u64().unwrap_or(0));
            let addresses = networks.iter().flat_map(|network| {
                ends.map(|position| network.address(position.into()).to_string())
            });
            addresses.collect()
        }
        "text" => samples(groups, variable["value"].as_str().unwrap_or_default()),
        _ => Vec::new(),
    }
}

/// The first and the last network that a variable can give.
fn subnets(variable: &Value) -> Vec<Network> {
    let ends = pool(variable)
        .map(|(pool, prefix)| [0, pool.subnets(prefix) - 1].map(|at| pool.subnet(prefix, at)));
    ends.into_iter().flatten().collect()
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
    fn a_group_that_is_possible_is_always_generated() {
        // `a` can have any of the values, `b` all but one of them, and so on, so there is only one way.
        let names = ["a", "b", "c", "d", "e", "f", "g"];
        let group = |variable: &dyn Fn(usize) -> Value| -> Value {
            let variables = names.iter().enumerate().map(|(index, name)| {
                let mut variable = variable(names.len() - index);
                variable["distinct-from"] = json!(names[index + 1..]);
                (name.to_string(), variable)
            });
            Value::Object(variables.collect())
        };
        let choices =
            group(&|last| json!({ "kind": "choice", "values": (1..=last).collect::<Vec<_>>() }));
        let integers = group(&|last| json!({ "kind": "integer", "minimum": 1, "maximum": last }));
        let mut addresses = group(
            &|last| json!({ "kind": "address", "network": "net", "minimum": 1, "maximum": last }),
        );
        addresses["net"] = json!({ "kind": "network", "pool": "10.0.0.0/8", "prefix": 24 });
        for group in [choices, integers, addresses] {
            for seed in 0..100 {
                let values = generate(&[&group], &mut Random::new(seed)).unwrap();
                let different: BTreeSet<_> = names.iter().map(|name| &values[*name]).collect();
                assert_eq!(different.len(), names.len());
            }
        }
        // As many as the values that they share.
        let names: Vec<_> = (1..=300).map(|number| format!("v-{number}")).collect();
        let all = names.iter().enumerate().map(|(index, name)| {
            let others = &names[..index];
            let mut variable = json!({ "kind": "integer", "minimum": 1, "maximum": names.len() });
            variable["distinct-from"] = json!(others);
            (name.clone(), variable)
        });
        let all: Value = all.collect::<Map<_, _>>().into();
        let values = generate(&[&all], &mut Random::new(7)).unwrap();
        assert_eq!(values.values().collect::<BTreeSet<_>>().len(), names.len());
        // With as many values for each one, only going back finds the two ways that there are.
        let ring = names[..24].iter().enumerate().map(|(index, name)| {
            let (values, others) = ([index, (index + 1) % 24], &names[..index]);
            let variable = json!({ "kind": "choice", "values": values, "distinct-from": others });
            (name.clone(), variable)
        });
        let ring: Value = ring.collect::<Map<_, _>>().into();
        for seed in 0..20 {
            generate(&[&ring], &mut Random::new(seed)).unwrap();
        }
    }

    #[test]
    fn what_comes_from_others_can_be_different_too() {
        // It has nothing to do with them, and has more values than what can be tried.
        let mut group = json!({ "other": { "kind": "integer", "minimum": 1, "maximum": 10_000 } });
        for index in 0..5 {
            let own = |name: &str, index: usize| format!("{name}-{index}");
            let others: Vec<_> = (0..index).map(|other| own("desk", other)).collect();
            group[own("person", index)] =
                json!({ "kind": "choice", "values": ["a", "b", "c", "d", "e"] });
            group[own("desk", index)] = json!({
                "kind": "lookup", "from": own("person", index), "distinct-from": others,
                "values": { "a": 1, "b": 2, "c": 3, "d": 4, "e": 5 },
            });
        }
        for seed in 0..100 {
            generate(&[&group], &mut Random::new(seed)).unwrap();
        }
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
    fn the_ends_of_every_variable_are_among_its_samples() {
        let group = group();
        let samples = |text: &str| samples(&[&json!({}), &group], text);
        assert_eq!(samples("10.1.2.0/24"), ["10.1.2.0/24"]);
        assert_eq!(samples("{{var.back}}"), ["10.0.0.0/24", "10.0.1.0/24"]);
        assert_eq!(
            samples("{{var.address}}"),
            ["10.0.0.10", "10.0.0.12", "10.0.1.10", "10.0.1.12"]
        );
        assert_eq!(samples("{{var.colour}}-{{var.port}}"), ["red--2", "7-2"]);
        assert_eq!(samples("{{var.pair}}"), ["14", "warm"]);
        assert_eq!(samples("{{var.other-one}}"), ["{{var.other-one}}"]);
        assert_eq!(samples("{{var.a-text}}").len(), 4);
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
