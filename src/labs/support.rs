//! What this version still cannot run, so that the learner knows before starting.

use serde_json::Value;
use standard::certification::list;

use super::environments::Environments;
use super::provider::{Channel, Kind, Provider};
use super::{given, images, lab, windows};
use crate::engine::{checks, procedure};

/// Every reason, with the name it has in the texts of the interface.
pub const REASONS: [&str; 15] = [
    "environment",
    "cloud",
    "connection",
    "image",
    "own-image",
    "learner-data",
    "processor",
    "size",
    "checks",
    "container",
    "console",
    "network-start",
    "link",
    "cable",
    "exam",
];

/// Why an exercise cannot be done here. Nothing means that it can.
pub fn problems(
    resolved: &Value,
    exercise: &Value,
    environments: &Environments,
) -> Vec<&'static str> {
    let problems = environments
        .iter()
        .map(|provider| problems_in(resolved, exercise, provider, environments));
    // Of the environment in which less is missing. One that has the images says more of the exercise.
    let least = problems.min_by_key(|problems| (problems.len(), problems.contains(&"image")));
    least.unwrap_or_else(|| vec!["environment"])
}

/// The same in one of the environments.
pub fn problems_in(
    resolved: &Value,
    exercise: &Value,
    provider: &dyn Provider,
    environments: &Environments,
) -> Vec<&'static str> {
    let scenario = &resolved["scenarios"][exercise["scenario"].as_str().unwrap_or_default()];
    let lab = &resolved["labs"][scenario["lab"].as_str().unwrap_or_default()];
    let machines = list(&lab["machines"]);
    let ids = machines
        .iter()
        .filter_map(|machine| machine["image"].as_str());
    let own: Vec<_> = ids.map(|id| &resolved["images"][id]).collect();
    let is_container = provider.kind() == Kind::Container;
    let mut problems = Vec::new();
    let mut add = |reason: &'static str, happens: bool| {
        if happens {
            problems.push(reason);
        }
    };
    let is_in_account = |cloud: &Value| {
        // Without machines, everything happens in the account.
        let is_there =
            |account: &dyn Provider| !machines.is_empty() || account.name() == provider.name();
        environments.account_of(lab).is_some_and(is_there) && !list(&cloud["resources"]).is_empty()
    };
    add(
        "cloud",
        lab.get("cloud").is_some_and(|cloud| !is_in_account(cloud)),
    );
    let prepares = |image: &Value| match windows::is_system(image) {
        true => windows::can_prepare(image) && provider.runs_windows(),
        false if image["os"] == "other" => provider.has_console(),
        false => images::can_prepare(image) || (is_container && image["os"] == "linux"),
    };
    let lacks_own = |image: &Value| {
        images::source_for(image, provider).is_none()
            && images::is_for_learner(image, provider.name())
    };
    let lacks = |image: &Value| {
        !prepares(image) || (images::source_for(image, provider).is_none() && !lacks_own(image))
    };
    // Some other computer has it, and the learner has not connected it yet.
    let is_to_connect = |image: &Value| {
        let mut others = environments
            .shared()
            .filter(|one| one.is_remote() && !one.is_set_up());
        images::can_prepare(image) && others.any(|one| images::source_for(image, &**one).is_some())
    };
    let mut lacking = own.iter().filter(|image| lacks(image)).peekable();
    let is_known = lacking.peek().is_some() && lacking.clone().all(|image| is_to_connect(image));
    add("connection", is_known);
    let is_told = tells_unattended(lab, scenario, exercise, &resolved["images"]);
    add("image", is_told || (!is_known && lacking.next().is_some()));
    add("own-image", own.iter().any(|image| lacks_own(image)));
    let mut asked = given::asked(resolved, lab);
    add("learner-data", asked.any(|datum| datum["given"] != true));
    let can_run = |image: &Value| {
        let source = images::source_for(image, provider).unwrap_or(&Value::Null);
        images::architecture(image, source) == provider.architecture()
            // The one of another computer is known when it is asked.
            && (provider.is_remote() || has_level(image["cpu-level"].as_str()))
    };
    add("processor", !own.iter().all(|image| can_run(image)));
    let needs = lab::needs(lab, &resolved["images"], provider);
    add("size", !provider.admits(&needs));
    let mut objectives = list(&exercise["objectives"]).iter();
    let without = record(exercise, lab, &resolved["images"], false).without;
    let can_check = |objective: &Value| {
        checks::is_supported(objective)
            && !procedure::looks_in(objective, |id| without.contains(&id))
    };
    add("checks", !objectives.any(can_check));
    add("container", is_container && needs_computer(lab, exercise));
    add(
        "console",
        !list(&exercise["console"]).is_empty() && !provider.has_console(),
    );
    let has_empty = machines.iter().any(|machine| machine["empty"] == true);
    add("network-start", has_empty && !provider.has_network_start());
    // Those environments decide the address of every card.
    let gives_addresses = is_container || provider.channel() == Channel::Entrance;
    let networks = list(&lab["networks"]).iter();
    let mut links = networks.filter(|network| network["kind"] == "link");
    add("link", gives_addresses && links.clone().next().is_some());
    let ends = |link: &Value| {
        let cards = machines
            .iter()
            .flat_map(|machine| list(&machine["interfaces"]));
        cards.filter(|card| card["network"] == link["id"]).count()
    };
    add(
        "cable",
        provider.has_cables() && links.any(|link| ends(link) > 2),
    );
    problems
}

/// What can be known of the programs that the learner uses in an exercise.
pub struct Record<'a> {
    /// Whether some machine writes them down for it.
    pub is_on: bool,
    /// The devices in which it would need to know them. Nothing in them writes them down.
    pub without: Vec<&'a str>,
}

/// `is_limited` says whether the programs of its exam have limits, besides those of the exercise.
pub fn record<'a>(
    exercise: &Value,
    lab: &'a Value,
    images: &Value,
    is_limited: bool,
) -> Record<'a> {
    let is_limited = is_limited || !list(&exercise["tool-limits"]).is_empty();
    let is_device =
        |machine: &&Value| images[machine["image"].as_str().unwrap_or_default()]["os"] == "other";
    let machines = list(&lab["machines"]).iter();
    let machines = machines.filter(|machine| machine["empty"] != true);
    let (devices, systems): (Vec<_>, Vec<_>) = machines.partition(is_device);
    let is_asked = |id: &str| {
        let mut objectives = list(&exercise["objectives"]).iter();
        is_limited || objectives.any(|objective| procedure::looks_in(objective, |one| one == id))
    };
    let devices = devices.into_iter().filter_map(|one| one["id"].as_str());
    Record {
        is_on: !systems.is_empty() && (is_limited || procedure::is_needed(exercise)),
        without: devices.filter(|id| is_asked(id)).collect(),
    }
}

/// Whether an exercise prepares or checks a machine with which only the learner can talk.
fn tells_unattended(lab: &Value, scenario: &Value, exercise: &Value, images: &Value) -> bool {
    let machines = list(&lab["machines"]).iter();
    let mut unattended = machines.filter(|machine| {
        images::is_unattended(&images[machine["image"].as_str().unwrap_or_default()])
    });
    let is_told = |id: &Value| {
        let mut places = [lab, scenario, exercise].into_iter();
        let mut objectives = list(&exercise["objectives"]).iter();
        let is_in = |actions: &Value| list(actions).iter().any(|action| action["machine"] == *id);
        places.any(|place| is_in(&place["prepare"]))
            || is_in(&lab["release"])
            || objectives.any(|objective| is_in(&objective["checks"]))
    };
    unattended.any(|machine| is_told(&machine["id"]))
}

/// Whether something of an exercise only exists in a whole computer: its services, its disks, or the
/// record of its programs.
fn needs_computer(lab: &Value, exercise: &Value) -> bool {
    let mut machines = list(&lab["machines"]).iter();
    let mut objectives = list(&exercise["objectives"]).iter();
    procedure::is_needed(exercise)
        || machines.any(|machine| {
            !list(&machine["extra-disks"]).is_empty() || machine["nested-virtualization"] == true
        })
        || objectives.any(|objective| {
            let mut checks = list(&objective["checks"]).iter();
            checks.any(|check| check["kind"] == "service")
        })
}

/// Levels of the x86-64 processors, by one of the instructions that each one adds.
#[cfg(target_arch = "x86_64")]
fn has_level(level: Option<&str>) -> bool {
    match level {
        Some("x86-64-v2") => is_x86_feature_detected!("sse4.2"),
        Some("x86-64-v3") => is_x86_feature_detected!("avx2"),
        Some("x86-64-v4") => is_x86_feature_detected!("avx512vl"),
        _ => true,
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn has_level(level: Option<&str>) -> bool {
    level.is_none()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn nobody_speaks_with_what_is_only_for_the_learner() {
        let images = json!({ "debian": { "os": "linux" }, "mute": { "os": "other" } });
        let machine = |id: &str, image: &str| json!({ "id": id, "image": image });
        let machines = json!([machine("desk", "debian"), machine("wall", "mute")]);
        let of = |id: &str| json!([{ "machine": id }]);
        let tells = |lab: Value, scenario: Value, exercise: Value| {
            let mut lab = lab;
            lab["machines"] = machines.clone();
            tells_unattended(&lab, &scenario, &exercise, &images)
        };
        for (id, expected) in [("desk", false), ("wall", true)] {
            let (none, steps) = (json!({}), json!({ "prepare": of(id) }));
            let checks = json!({ "objectives": [{ "checks": of(id) }] });
            assert_eq!(tells(steps.clone(), none.clone(), none.clone()), expected);
            assert_eq!(tells(none.clone(), steps.clone(), none.clone()), expected);
            assert_eq!(tells(none.clone(), none.clone(), steps), expected);
            assert_eq!(tells(none.clone(), none.clone(), checks), expected);
            assert_eq!(
                tells(json!({ "release": of(id) }), none.clone(), none),
                expected
            );
        }
    }

    #[test]
    fn what_a_device_does_not_write_down_is_known_before() {
        let images = json!({ "debian": { "os": "linux" }, "wrt": { "os": "other", "shell": {} } });
        let machine = |id: &str, image: &str| json!({ "id": id, "image": image });
        let both = json!({ "machines": [machine("desk", "debian"), machine("gate", "wrt")] });
        let alone = json!({ "machines": [machine("gate", "wrt")] });
        let asks = |machine: &str| json!({ "objectives": [{ "checks": [{ "kind": "procedure", "machine": machine }] }] });
        let limited = json!({ "tool-limits": [{ "program": "vi" }] });
        let nothing =
            json!({ "objectives": [{ "checks": [{ "kind": "command", "machine": "gate" }] }] });
        for (exercise, lab, is_limited, is_on, without) in [
            (&limited, &both, false, true, &["gate"][..]),
            (&limited, &alone, false, false, &["gate"]),
            (&asks("gate"), &both, false, true, &["gate"]),
            (&asks("desk"), &both, false, true, &[]),
            (&nothing, &both, false, false, &[]),
            (&nothing, &both, true, true, &["gate"]),
        ] {
            let record = record(exercise, lab, &images, is_limited);
            assert_eq!(
                (record.is_on, &*record.without),
                (is_on, without),
                "{exercise}"
            );
        }
    }
}
