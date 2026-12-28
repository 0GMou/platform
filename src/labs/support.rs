//! What this version still cannot run, so that the learner knows before starting.

use serde_json::Value;
use standard::certification::{list, strings};

use super::device::{self, Shell};
use super::environments::Environments;
use super::provider::{Channel, Kind, Provider};
use super::ranges::Asked;
use super::{given, images, lab, plain, windows};
use crate::engine::{checks, procedure, variables};

/// Every reason, with the name it has in the texts of the interface.
pub const REASONS: [&str; 23] = [
    "environment",
    "permissions",
    "cloud",
    "connection",
    "image",
    "own-image",
    "learner-data",
    "processor",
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
    let is_mute = |id: &Value| device::is_device(image_of(id)) && !Shell::is_in(image_of(id));
    let steps = [lab, scenario, exercise].map(|part| list(&part["prepare"]));
    let mut steps = steps.into_iter().flatten();
    let is_lacking = own.iter().any(|image| lacks(image));
    add(
        "image",
        is_lacking || steps.any(|step| is_mute(&step["machine"])),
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
    let size = match provider.is_paid() {
        true => "machine-size",
        false => "size",
    };
    add(size, !provider.admits(&needs));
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
    let has = |what: &str| machines.iter().any(|machine| machine[what] == true);
    let nests = has("nested-virtualization");
    add("nested", nests && !provider.can_nest());
    let has_empty = has("empty");
    add("network-start", has_empty && !provider.has_network_start());
    // Those environments decide the address of every card.
    let gives_addresses = is_container || provider.channel() == Channel::Entrance;
    let mut networks = list(&lab["networks"]).iter();
    add(
        "link",
        gives_addresses && networks.any(|network| network["kind"] == "link"),
    );
    let networks = networks_of(resolved, lab);
    let mut ranges = networks.iter().flat_map(|network| &network.ranges);
    let has_ipv6 = ranges.any(|range| range.contains(':'));
    add("ipv6", has_ipv6 && !provider.has_ipv6());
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
