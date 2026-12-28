//! What this version still cannot run, so that the learner knows before starting.

use serde_json::Value;
use standard::certification::{list, strings};

use super::device::{self, Shell};
use super::environments::Environments;
use super::provider::{Channel, Kind, Provider};
use super::{given, images, lab, plain, windows};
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
    "ipv6",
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
    // Of the environment in which less is missing.
    let least = problems.min_by_key(Vec::len);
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
    // Some other computer has it, and the learner has not connected it yet.
    let is_to_connect = |image: &Value| {
        let mut others = environments
            .shared()
            .filter(|one| one.is_remote() && !one.is_set_up());
        images::can_prepare(image) && others.any(|one| images::source_for(image, &**one).is_some())
    };
    let image_of = |id: &Value| {
        let machine = machines.iter().find(|machine| machine["id"] == *id);
        let image = machine.and_then(|machine| machine["image"].as_str());
        image.map_or(&Value::Null, |image| &resolved["images"][image])
    };
    // Its image does not say how to talk with it, so only the learner does.
    let is_mute = |id: &Value| device::is_device(image_of(id)) && !Shell::is_in(image_of(id));
    let steps = [lab, scenario, exercise].map(|part| list(&part["prepare"]));
    let mut steps = steps.into_iter().flatten();
    let mut lacking = own.iter().filter(|image| lacks(image)).peekable();
    let is_known = lacking.peek().is_some() && lacking.clone().all(|image| is_to_connect(image));
    add("connection", is_known);
    add(
        "image",
        (!is_known && lacking.next().is_some()) || steps.any(|step| is_mute(&step["machine"])),
    );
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
    let can_ask = |check: &Value| {
        // Nothing in a device records what the learner does.
        let is_recorded = !device::is_device(image_of(&check["machine"]));
        (check["kind"] != "procedure" || is_recorded) && !is_mute(checks::asked(check))
    };
    let can_check = |objective: &Value| {
        checks::is_supported(objective) && list(&objective["checks"]).iter().all(can_ask)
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
    let mut networks = list(&lab["networks"]).iter();
    add(
        "link",
        gives_addresses && networks.any(|network| network["kind"] == "link"),
    );
    let mut networks = list(&lab["networks"]).iter();
    let has_ipv6 = networks.any(|network| is_ipv6(&resolved["variables"], lab, network));
    add("ipv6", has_ipv6 && !provider.has_ipv6());
    problems
}

/// Whether the addresses of a network are of IPv6, also when its range comes from a variable.
fn is_ipv6(variables: &Value, lab: &Value, network: &Value) -> bool {
    let range = network["cidr"].as_str().unwrap_or_default();
    let groups = strings(&lab["variables"]).filter_map(|group| variables[group].as_object());
    let mut used = groups
        .flatten()
        .filter(|(name, _)| range.contains(&format!("{{{{var.{name}}}}}")));
    let is_written = |text: &str| text.contains(':');
    is_written(range)
        || used.any(|(_, variable)| {
            let mut ranges = strings(&variable["values"]).chain(variable["pool"].as_str());
            ranges.any(is_written)
        })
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
    fn a_network_of_ipv6_is_known_by_its_range_or_by_its_variable() {
        let variables = json!({
            "own": {
                "new": { "kind": "network", "pool": "fd00::/16", "prefix": 64 },
                "old": { "kind": "network", "pool": "10.0.0.0/8", "prefix": 24 },
                "any": { "kind": "choice", "values": ["fd00:1::/64", "fd00:2::/64"] },
            },
            "other": { "old": { "kind": "network", "pool": "fd00::/16", "prefix": 64 } },
        });
        let lab = json!({ "variables": ["own"] });
        for (range, expected) in [
            ("fd00:44::/64", true),
            ("10.0.0.0/24", false),
            ("{{var.new}}", true),
            ("{{var.old}}", false),
            ("{{var.any}}", true),
        ] {
            let network = json!({ "cidr": range });
            assert_eq!(is_ipv6(&variables, &lab, &network), expected, "{range}");
        }
        assert!(!is_ipv6(&variables, &lab, &json!({ "kind": "link" })));
    }
}
