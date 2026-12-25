//! What this version still cannot run, so that the learner knows before starting.

use serde_json::Value;
use standard::certification::list;

use super::environments::Environments;
use super::images;
use super::provider::{Kind, Provider};
use crate::engine::{checks, procedure};

/// Every reason, with the name it has in the texts of the interface.
pub const REASONS: [&str; 7] = [
    "environment",
    "cloud",
    "image",
    "processor",
    "checks",
    "container",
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
    add(
        "image",
        machines.iter().map(image).any(|image| {
            image["os"] != "linux"
                || (image["initialization"] != "cloud-init" && !is_container)
                || images::source_for(image, provider.name()).is_none()
        }),
    );
    // The processor of another computer is known when it is asked.
    let can_run = |image: &Value| match provider.is_remote() {
        true => image["architecture"] == "x86-64",
        false => runs_here(image),
    };
    add("processor", !machines.iter().map(image).all(can_run));
    let mut objectives = list(&exercise["objectives"]).iter();
    add("checks", !objectives.any(checks::is_supported));
    add("container", is_container && needs_computer(lab, exercise));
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

fn runs_here(image: &Value) -> bool {
    let architecture = match std::env::consts::ARCH {
        "x86_64" => "x86-64",
        "aarch64" => "arm64",
        other => other,
    };
    image["architecture"] == architecture && has_level(image["cpu-level"].as_str())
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
