//! Nothing that is paid is made without the learner having seen it. What was accepted is kept with the
//! lab, so making it again only asks if it is no longer the same.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use standard::certification::{list, strings};
use standard::text::Placeholder;

use super::lab::{Lab, needs};
use super::provider::{Cost, Provider};
use crate::app::App;
use crate::engine::variables::fill_with;
use crate::error::{Code, Error, Result};
use crate::library::Content;

/// The most things that a certification can make by itself in an account. The learner reads all of them.
const MOST: usize = 50;

/// What making a lab brings with it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Offer {
    /// Where its machines are paid, and how much, if it could be known.
    environment: Option<String>,
    pub cost: Option<Cost>,
    /// The account in which it happens, and the kinds of things that the learner makes there.
    account: Option<String>,
    resources: Vec<String>,
    /// What the application makes there because the certification says so.
    made: Vec<Value>,
}

impl Offer {
    /// Whether who accepted this has already accepted the other one.
    fn covers(&self, other: &Offer) -> bool {
        let is_cheaper = match (&self.cost, &other.cost) {
            (Some(old), Some(new)) => new.is_within(old),
            // Without its price, it can be anything.
            (Some(_), None) => false,
            (None, _) => other.cost.is_none(),
        };
        let is_known = |one: &Value| self.made.contains(one);
        is_cheaper
            && self.environment == other.environment
            && self.account == other.account
            && other
                .resources
                .iter()
                .all(|kind| self.resources.contains(kind))
            && other.made.len() <= self.made.len()
            && other.made.iter().all(is_known)
    }
}

/// The steps that make something in the account, in any of the exercises of the lab.
fn made(lab: &Lab) -> Result<Vec<Value>> {
    let mut found = Vec::new();
    let mut take = |steps: &Value, exercise: Option<&str>| {
        let values = lab.values_for(exercise);
        for step in list(steps)
            .iter()
            .filter(|step| step["resource"].is_string())
        {
            let mut step = json!({
                "resource": step["resource"],
                "name": step["name"],
                "properties": step["properties"],
            });
            let lookup = lab.lookup(&values);
            fill_with(&mut step, &|placeholder| match placeholder {
                // What will identify it is not known until it is made, so it is said by its name.
                Placeholder::Resource(id) => lab.resource(id).map(|(_, name)| name),
                other => lookup(other),
            });
            found.push(step);
        }
    };
    for part in ["lab", "scenario"] {
        take(&lab.content[part]["prepare"], None);
    }
    let exercises = lab.content["exercises"].as_object().into_iter().flatten();
    for (id, exercise) in exercises {
        for part in ["prepare", "solve"] {
            take(&exercise[part], Some(id));
        }
    }
    match found.len() {
        0..=MOST => Ok(found),
        many => Err(Error::new(
            Code::InvalidCertification,
            format!("{many} resources, and the most is {MOST}"),
        )),
    }
}

/// Finds out what a lab is going to cost. If its price cannot be known, it also says why.
fn offer(lab: &Lab, provider: &dyn Provider) -> Result<(Offer, Option<Error>)> {
    // What the learner is going to make in the account is not known.
    let is_paid = provider.is_paid() && !lab.machines.is_empty();
    let needs = || needs(&lab.content["lab"], &lab.content["images"], provider);
    let (cost, problem) = match is_paid.then(|| provider.cost(&needs())) {
        None => (None, None),
        Some(Ok(cost)) => (cost, None),
        Some(Err(error)) if error.code == Code::NotSupported => return Err(error),
        Some(Err(error)) => (None, Some(error)),
    };
    let resources = strings(&lab.content["lab"]["cloud"]["resources"]);
    let offer = Offer {
        environment: is_paid.then(|| provider.name().to_string()),
        cost,
        account: lab.cloud(),
        resources: resources.map(str::to_string).collect(),
        made: made(lab)?,
    };
    Ok((offer, problem))
}

/// Accepts what a lab brings with it if the learner has just done it, or if they accepted the same or
/// more in `before`.
pub(super) fn accept(
    lab: &mut Lab,
    provider: &dyn Provider,
    before: Option<&Offer>,
    is_accepted: bool,
) -> Result<()> {
    let (offer, problem) = offer(lab, provider)?;
    if !is_accepted && !before.is_some_and(|before| before.covers(&offer)) {
        let mut facts = json!(offer);
        // It is not free: the learner decides without knowing it, and knows that.
        facts["problem"] = json!(problem.map(|error| error.view()));
        facts["changed"] = json!(before.is_some());
        return Err(Error::new(Code::CostNotAccepted, provider.name()).with(facts));
    }
    lab.cost = offer.cost;
    lab.offer = Some(offer);
    Ok(())
}

impl App {
    /// Fails if making a paid lab again brings something that the learner has not seen, before anything
    /// of the old one is deleted. Returns the values that the new one will have.
    pub(super) fn accept_again(
        &self,
        old: &Lab,
        content: &Content,
        exercise: &str,
        values: Option<super::making::Groups>,
    ) -> Result<super::making::Groups> {
        let declared = &content.resolved["exercises"][exercise];
        let preferred = &self.settings()?["environment"];
        let provider = self
            .environments
            .choose(&content.resolved, declared, preferred)?;
        let mut new = self.describe_lab(content, exercise, values, provider)?;
        if self.is_paid(&new) {
            accept(
                &mut new,
                provider,
                Some(old.offer.as_ref().unwrap_or(&Offer::default())),
                false,
            )?;
        }
        Ok(new.values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(on_hour: f64, kinds: &[&str], names: &[&str]) -> Offer {
        let cost = Cost {
            on_hour,
            ..Cost::default()
        };
        let made = names
            .iter()
            .map(|name| json!({ "resource": "a", "name": name }));
        Offer {
            environment: Some("cloud".into()),
            cost: Some(cost),
            account: None,
            resources: kinds.iter().map(|kind| kind.to_string()).collect(),
            made: made.collect(),
        }
    }

    #[test]
    fn only_what_was_accepted_is_not_asked_again() {
        let old = offer(1.0, &["a", "b"], &["one", "two"]);
        for same in [
            old.clone(),
            offer(0.5, &["a"], &["one"]),
            offer(1.0, &[], &[]),
        ] {
            assert!(old.covers(&same), "{same:?}");
        }
        for more in [
            offer(1.1, &["a"], &["one"]),
            offer(1.0, &["c"], &["one"]),
            offer(1.0, &["a"], &["three"]),
            // The same one more times.
            offer(1.0, &["a"], &["one", "one", "one"]),
            Offer {
                cost: None,
                ..old.clone()
            },
            Offer {
                account: Some("other".into()),
                ..old.clone()
            },
        ] {
            assert!(!old.covers(&more), "{more:?}");
        }
        assert!(!Offer::default().covers(&old));
    }

    #[test]
    fn everything_that_a_certification_makes_is_seen() {
        let step = |name: &str| json!({ "resource": "AWS::EC2::VPC", "name": name, "properties": { "a": "{{var.x}}" } });
        let mut lab = Lab {
            content: json!({
                "scenario": { "prepare": [step("one"), { "run": "true" }] },
                "exercises": { "first": {
                    "prepare": [json!({ "id": "own", "resource": "AWS::EC2::VPC", "name": "two", "properties": { "with": "{{resource.own}}" } })],
                    "solve": [step("three")],
                    "objectives": [{ "checks": [step("not a step")] }],
                } },
            }),
            ..Lab::default()
        };
        let found = made(&lab).unwrap();
        let names: Vec<_> = found
            .iter()
            .map(|one| one["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["one", "two", "three"]);
        // Before it is made, it is only known by its name.
        assert_eq!(found[1]["properties"]["with"], "two");
        lab.content["lab"]["prepare"] = json!(vec![step("many"); MOST]);
        assert_eq!(made(&lab).unwrap_err().code, Code::InvalidCertification);
    }
}
