//! What this version still cannot run, so that the learner knows before starting.

use serde_json::Value;
use standard::certification::list;

use super::device::Shell;
use super::environments::Environments;
use super::provider::{Channel, Kind, Provider};
use super::{images, lab};
use crate::engine::{checks, procedure};

/// Every reason, with the name it has in the texts of the interface.
pub const REASONS: [&str; 11] = [
    "environment",
    "cloud",
    "image",
    "own-image",
    "processor",
    "size",
    "checks",
    "container",
    "console",
    "link",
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
        .map(|provider| problems_in(resolved, exercise, provider));
    // Of the environment in which less is missing.
    let least = problems.min_by_key(Vec::len);
    least.unwrap_or_else(|| vec!["environment"])
}

/// The same in one of the environments.
pub fn problems_in(
    resolved: &Value,
    exercise: &Value,
    provider: &dyn Provider,
) -> Vec<&'static str> {
    let scenario = &resolved["scenarios"][exercise["scenario"].as_str().unwrap_or_default()];
    let lab = &resolved["labs"][scenario["lab"].as_str().unwrap_or_default()];
    let machines = list(&lab["machines"]);
    let image =
        |machine: &Value| &resolved["images"][machine["image"].as_str().unwrap_or_default()];
    let is_container = provider.kind() == Kind::Container;
    let mut problems = Vec::new();
    let mut add = |reason: &'static str, happens: bool| {
        if happens {
            problems.push(reason);
        }
    };
    // A lab in the account of the learner has no machines, or they would not be in the same place.
    let is_in_account = |cloud: &Value| {
        provider.account().is_some()
            && cloud["service"].as_str() == provider.name().strip_prefix("cloud:")
            && !list(&cloud["resources"]).is_empty()
            && machines.is_empty()
    };
    add(
        "cloud",
        lab.get("cloud").is_some_and(|cloud| !is_in_account(cloud)),
    );
    let prepares = |image: &Value| match Shell::is_in(image) {
        true => provider.has_console(),
        false => images::can_prepare(image) || (is_container && image["os"] == "linux"),
    };
    let lacks_own = |image: &Value| {
        images::source_for(image, provider).is_none()
            && images::is_for_learner(image, provider.name())
    };
    add(
        "image",
        machines.iter().map(image).any(|image| {
            !prepares(image) || (images::source_for(image, provider).is_none() && !lacks_own(image))
        }),
    );
    add("own-image", machines.iter().map(image).any(lacks_own));
    let can_run = |image: &Value| {
        let source = images::source_for(image, provider).unwrap_or(&Value::Null);
        images::architecture(image, source) == provider.architecture()
            // The one of another computer is known when it is asked.
            && (provider.is_remote() || has_level(image["cpu-level"].as_str()))
    };
    add("processor", !machines.iter().map(image).all(can_run));
    let needs = lab::needs(lab, &resolved["images"], provider);
    add("size", !provider.admits(&needs));
    let mut objectives = list(&exercise["objectives"]).iter();
    // Nothing in a device records what the learner does.
    let is_recorded = |check: &Value| {
        let mut devices = machines
            .iter()
            .filter(|machine| Shell::is_in(image(machine)));
        check["kind"] != "procedure" || devices.all(|machine| machine["id"] != check["machine"])
    };
    let can_check = |objective: &Value| {
        checks::is_supported(objective) && list(&objective["checks"]).iter().all(is_recorded)
    };
    add("checks", !objectives.any(can_check));
    add("container", is_container && needs_computer(lab, exercise));
    add(
        "console",
        !list(&exercise["console"]).is_empty() && !provider.has_console(),
    );
    // Those environments decide the address of every card.
    let gives_addresses = is_container || provider.channel() == Channel::Entrance;
    let mut networks = list(&lab["networks"]).iter();
    add(
        "link",
        gives_addresses && networks.any(|network| network["kind"] == "link"),
    );
    problems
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
