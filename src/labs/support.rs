//! What this version still cannot run, so that the learner knows before starting.

use std::collections::HashSet;

use serde_json::Value;
use standard::certification::{list, strings};

use super::device;
use super::environments::Environments;
use super::provider::{Channel, Kind, Provider};
use super::ranges::Asked;
use super::{given, images, lab, plain, windows};
use crate::engine::{checks, procedure, variables};

/// Every reason, with the name it has in the texts of the interface.
pub const REASONS: &[&str] = &[
    "environment",
    "permissions",
    "cloud",
    "connection",
    "image",
    "own-image",
    "learner-data",
    "processor",
    "server-processor",
    "size",
    "machine-size",
    "checks",
    "container",
    "console",
    "network-start",
    "nested",
    "link",
    "cloud-ipv6",
    "network-count",
    "network-size",
    "ranges",
    "kept-address",
    "ipv6",
    "cable",
    "full-network",
    "same-network",
    "exam",
    "exam-account",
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

/// What the learner can still give to an environment.
const FROM_LEARNER: [&str; 3] = ["cloud", "own-image", "learner-data"];

/// The same in one of the environments.
pub fn problems_in(
    resolved: &Value,
    exercise: &Value,
    provider: &dyn Provider,
    environments: &Environments,
) -> Vec<&'static str> {
    let problems_in = |provider| problems_as_is(resolved, exercise, provider, environments);
    let mut problems = problems_in(provider);
    if let Some(image) = problems.iter_mut().find(|reason| **reason == "image") {
        let can_do_it = |provider| {
            let problems = problems_in(provider);
            problems.iter().all(|reason| FROM_LEARNER.contains(reason))
        };
        let mut others = environments.shared().map(|other| &**other);
        if others.any(|other| other.is_remote() && !other.is_set_up() && can_do_it(other)) {
            *image = "connection";
        }
    }
    problems
}

/// The same, without looking at what the learner could connect.
fn problems_as_is(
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
    // Connecting the account would change nothing.
    let is_refused = |cloud: &Value| {
        let provider = lab::cloud(lab).and_then(|name| environments.get(&name).ok());
        let account = provider.and_then(Provider::account);
        account
            .is_some_and(|account| strings(&cloud["resources"]).any(|kind| account.refuses(kind)))
    };
    if let Some(cloud) = lab.get("cloud") {
        let is_refused = is_refused(cloud);
        add("permissions", is_refused);
        add("cloud", !is_refused && !is_in_account(cloud));
    }
    let prepares = |image: &Value| match image["os"].as_str() {
        _ if windows::is_system(image) => windows::can_prepare(image) && provider.runs_windows(),
        Some("linux") if is_container => true,
        // They are entered by it.
        _ if device::is_device(image) || plain::is_system(image) => provider.has_console(),
        _ => images::can_prepare(image),
    };
    let lacks_own = |image: &Value| {
        images::source_for(image, provider).is_none()
            && images::is_for_learner(image, provider.name())
    };
    let lacks = |image: &Value| {
        !prepares(image) || (images::source_for(image, provider).is_none() && !lacks_own(image))
    };
    let image_of = |id: &Value| {
        let machine = machines.iter().find(|machine| machine["id"] == *id);
        let image = machine.and_then(|machine| machine["image"].as_str());
        image.map_or(&Value::Null, |image| &resolved["images"][image])
    };
    // Its image does not say how to talk with it, so only the learner does.
    let is_mute = |id: &Value| images::is_mute(image_of(id));
    let steps = [lab, scenario, exercise].map(|part| &part["prepare"]);
    let steps = steps.into_iter().chain([&lab["release"]]);
    let is_told = steps.flat_map(list).any(|step| is_mute(&step["machine"]));
    let is_lacking = own.iter().any(|image| lacks(image));
    add("image", is_told || is_lacking);
    add("own-image", own.iter().any(|image| lacks_own(image)));
    let mut asked = given::asked(resolved, lab);
    add("learner-data", asked.any(|datum| datum["given"] != true));
    let can_run = |image: &Value| {
        let source = images::source_for(image, provider).unwrap_or(&Value::Null);
        images::architecture(image, source) == provider.architecture()
            // The one of another computer is known when it is asked.
            && (provider.is_remote() || has_level(image["cpu-level"].as_str()))
    };
    let processor = match provider.is_remote() {
        true => "server-processor",
        false => "processor",
    };
    add(processor, !own.iter().all(|image| can_run(image)));
    let needs = lab::needs(lab, &resolved["images"], provider);
    let size = match provider.is_paid() {
        true => "machine-size",
        false => "size",
    };
    add(size, !provider.admits(&needs));
    let mut objectives = list(&exercise["objectives"]).iter();
    let without = record(exercise, lab, &resolved["images"], false).without;
    let can_check = |objective: &Value| {
        let mut checks = list(&objective["checks"]).iter();
        checks::is_supported(objective)
            && !procedure::looks_in(objective, |id| without.contains(&id))
            && !checks.any(|check| is_mute(checks::asked(check)))
    };
    add("checks", !objectives.any(can_check));
    add("container", is_container && needs_computer(lab, exercise));
    add(
        "console",
        !list(&exercise["console"]).is_empty() && !provider.has_console(),
    );
    let has = |what: &str| machines.iter().any(|machine| machine[what] == true);
    let nests = has("nested-virtualization");
    add("nested", nests && !provider.can_nest());
    let has_empty = has("empty");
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
    // An engine connects a container to each network only once.
    let repeats = |machine: &Value| {
        let mut known = HashSet::new();
        let cards = list(&machine["interfaces"]).iter();
        { cards }.any(|card| !known.insert(card["network"].as_str()))
    };
    add("same-network", is_container && machines.iter().any(repeats));
    let networks = networks_of(resolved, lab);
    let mut ranges = networks.iter().flat_map(|network| &network.ranges);
    let has_ipv6 = ranges.any(|range| range.contains(':'));
    add("ipv6", has_ipv6 && !provider.has_ipv6());
    let is_full = networks.iter().any(Asked::is_full);
    add("full-network", is_full && !provider.has_full_networks());
    if let Some(rules) = provider.network_rules() {
        problems.extend(rules.problems(&networks));
    }
    problems
}

/// What a lab asks of each of its networks with addresses, whatever the values of its variables are.
fn networks_of(resolved: &Value, lab: &Value) -> Vec<Asked> {
    let groups = strings(&lab["variables"]).map(|id| &resolved["variables"][id]);
    let groups: Vec<_> = groups.collect();
    let machines = list(&lab["machines"]).iter();
    let cards: Vec<_> = machines
        .flat_map(|machine| list(&machine["interfaces"]))
        .collect();
    let samples = |text: &Value| variables::samples(&groups, text.as_str().unwrap_or_default());
    let networks = list(&lab["networks"]).iter();
    let networks = networks.filter(|network| network["kind"] != "link");
    let networks = networks.map(|network| {
        let own = cards.iter().filter(|card| card["network"] == network["id"]);
        Asked {
            ranges: samples(&network["cidr"]),
            cards: own.clone().count() as u32,
            addresses: own.flat_map(|card| samples(&card["address"])).collect(),
        }
    });
    networks.collect()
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
    let image = |machine: &Value| &images[machine["image"].as_str().unwrap_or_default()];
    let is_device = |machine: &&Value| device::is_device(image(machine));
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
    fn what_a_device_does_not_write_down_is_known_before() {
        let images = json!({ "debian": { "os": "linux" }, "wrt": { "os": "other", "shell": {} } });
        let machine = |id: &str, image: &str| json!({ "id": id, "image": image });
        let both = json!({ "machines": [machine("desk", "debian"), machine("gate", "wrt")] });
        let alone = json!({ "machines": [machine("gate", "wrt")] });
        let asks = |machine: &str| {
            let check =
                json!({ "kind": "procedure", "machine": machine, "used": [{ "program": "vi" }] });
            json!({ "objectives": [{ "checks": [check] }] })
        };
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
