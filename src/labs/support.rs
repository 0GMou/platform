//! What this version still cannot run, so that the learner knows before starting.

use serde_json::Value;
use standard::certification::list;

use super::images;
use crate::engine::checks;

/// Every reason, with the name it has in the texts of the interface.
pub const REASONS: [&str; 7] = [
    "environment",
    "cloud",
    "machines",
    "internet",
    "image",
    "processor",
    "checks",
];

/// Why an exercise cannot be done here. Nothing means that it can.
pub fn problems(resolved: &Value, exercise: &Value, provider: Option<&str>) -> Vec<&'static str> {
    let scenario = &resolved["scenarios"][exercise["scenario"].as_str().unwrap_or_default()];
    let lab = &resolved["labs"][scenario["lab"].as_str().unwrap_or_default()];
    let machines = list(&lab["machines"]);
    let image =
        |machine: &Value| &resolved["images"][machine["image"].as_str().unwrap_or_default()];
    let mut problems = Vec::new();
    let mut add = |reason: &'static str, happens: bool| {
        if happens {
            problems.push(reason);
        }
    };
    let Some(provider) = provider else {
        return vec!["environment"];
    };
    add("cloud", lab.get("cloud").is_some());
    add("machines", machines.len() != 1);
    add(
        "internet",
        list(&lab["networks"])
            .iter()
            .any(|network| network["internet"] == true),
    );
    add(
        "image",
        machines.iter().map(image).any(|image| {
            image["os"] != "linux"
                || image["initialization"] != "cloud-init"
                || images::source_for(image, provider).is_none()
        }),
    );
    add("processor", !machines.iter().map(image).all(runs_here));
    let mut objectives = list(&exercise["objectives"]).iter();
    add("checks", !objectives.any(checks::is_supported));
    problems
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
