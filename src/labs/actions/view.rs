//! What the interface shows of the labs and their exercises.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde_json::{Value, json};
use standard::certification::list;
use standard::text::Placeholder;

use super::lab_title;
use super::open::next_exercise;
use crate::app::App;
use crate::engine::order;
use crate::engine::variables::fill_with;
use crate::error::{Code, Error, Result};
use crate::labs::guest::is_by_console;
use crate::labs::lab::{self, Card, Lab, place, written_hardware};
use crate::labs::provider::{Found, Inventory, Power, Provider};
use crate::labs::{cml, console, images, pages, room, seed, support, windows};
use crate::library::{Content, sorted};
use crate::system::package;
use crate::{attempts, exam, exercise};

/// How old what another computer said of its disks can be, to show it. It takes a while to know it.
const SIZES_AGE: Duration = Duration::from_secs(60);

/// MiB that the images of some labs ask for only the first time.
#[derive(Default)]
pub(in crate::labs) struct Missing {
    pub download_mib: u64,
    /// While they are prepared, besides what the labs take.
    pub disk_mib: u64,
    /// Of the machine that installs the one that asks for the most, because they go one after another.
    pub memory_mib: u64,
}

impl App {
    /// Everything about the labs of this computer.
    pub fn labs(&self) -> Result<Value> {
        let labs = lab::all(&self.paths)?;
        let found = match labs.iter().any(|lab| self.shows_machines(lab)) {
            true => self.inventory(&labs),
            false => Inventory::default(),
        };
        let used = self.images_of(&labs);
        let mut images = images::list_ready(&self.paths)?;
        images.retain(|image| image["is-theirs"] != true);
        for image in &mut images {
            image["used"] = json!(used.iter().any(|used| image["id"] == **used));
            let provider = image["environment"]
                .as_str()
                .map(|name| self.environments.get(name));
            let is_remote = provider.is_some_and(|one| one.is_ok_and(Provider::is_remote));
            image["remote"] = json!(is_remote);
        }
        let views = labs.iter().map(|lab| self.lab_view(lab, &found));
        let foreign = lab::foreign(&self.paths)?.into_iter();
        let foreign = foreign.map(|one| {
            let mut places = one.places();
            let elsewhere = places.find(|name| {
                let provider = self.environments.get(name);
                provider.is_ok_and(|provider| provider.is_remote() || provider.account().is_some())
            });
            json!({ "id": one.id, "title": one.title, "elsewhere": elsewhere })
        });
        // The page of a deleted lab is the only one that its learner has open.
        let unreturned = self.unreturned(&labs);
        Ok(json!({
            "labs": views.collect::<Vec<_>>(),
            "unreturned": unreturned,
            "foreign": foreign.collect::<Vec<_>>(),
            "images": images,
        }))
    }

    /// What some labs that are no longer here had outside, and could not be given back.
    fn unreturned(&self, labs: &[Lab]) -> Vec<Value> {
        let problems = self.lab_problems.lock().unwrap();
        let own = problems.iter().filter(|(place, problem)| {
            let is_here = labs.iter().any(|lab| lab.place() == **place);
            problem["error"] == Code::NotReleased.name() && !is_here
        });
        own.map(|(_, problem)| problem.clone()).collect()
    }

    /// Whether it matters how its machines are. While it is made or deleted, only that is shown, and
    /// asking would wait for what the environment is doing.
    fn shows_machines(&self, lab: &Lab) -> bool {
        lab.complete || !self.is_reserved(&lab.place())
    }

    pub(in crate::labs) fn lab_view(&self, lab: &Lab, found: &Inventory) -> Value {
        let find = |name: &str| found.machines.iter().find(|machine| machine.name == name);
        let place = lab.place();
        let folder = lab.folder(&self.paths);
        let provider = self.provider_of(lab).ok();
        let is_silent = found.silent.contains(&lab.id);
        let absent = if is_silent { "silent" } else { "missing" };
        let consoles = lab.consoles();
        let machines = lab.machines.iter().map(|machine| {
            let found = find(&machine.name);
            let image = seed::declared(lab, machine)["image"].as_str();
            let is_over = lab.exam.is_some() && lab.current.is_none();
            let has_console = machine.is_empty || consoles.contains(&machine.id);
            let screen = provider.filter(|_| machine.is_empty);
            let screen = screen.and_then(|provider| provider.screen(&machine.name));
            let console = has_console.then(|| {
                if let Some(screen) = screen {
                    return screen;
                }
                let root = self.paths.root();
                console::command(&package::program(), root, &lab.environment, &machine.name)
            });
            let hidden = is_over
                || has_console
                || crate::labs::seed::declared(lab, machine)["learner-access"] == false;
            let own = provider.and_then(|provider| provider.access(&machine.name));
            // Nobody can enter in it by the network until the learner configures it.
            let is_by_console = own.is_none() && is_by_console(lab, machine);
            let command = own.unwrap_or_else(|| match is_by_console {
                true => {
                    let root = self.paths.root();
                    console::command(&package::program(), root, &lab.environment, &machine.name)
                }
                false => format!("ssh -F \"{}\" {}", folder.join("ssh").display(), machine.id),
            });
            // Some do not say it of what they decide on their own.
            let memory = found.map(|found| found.memory_mib).filter(|size| *size > 0);
            // Nobody has given an address to an empty one yet, and whoever does needs to know its cards.
            let address = |card: &Card| match machine.is_empty {
                true => json!(written_hardware(&card.hardware)),
                false => json!(card.host()),
            };
            let addresses = machine.cards.iter();
            let addresses = addresses.map(|card| (card.network.clone(), address(card)));
            json!({
                "id": machine.id,
                "empty": machine.is_empty,
                "system": lab.content["images"][image.unwrap_or_default()]["os"],
                "power": found.map_or(absent, |found| found.power.name()),
                "memory-mib": memory.unwrap_or(machine.memory_mib),
                "processors": machine.processors,
                "user": machine.learner,
                "addresses": addresses.collect::<serde_json::Map<_, _>>(),
                "internet": machine.internet.is_some(),
                "access": if hidden { Value::Null } else { json!(command) },
                "password": if hidden { &None } else { &machine.password },
                "screen": !hidden && provider.is_some_and(|provider| windows::has_screen(lab, machine, provider)),
                "pages": if hidden { json!([]) } else { pages::of(lab, machine) },
                "reach": if hidden || !is_by_console { Value::Null } else { pages::reach(lab, machine) },
                "console": console,
            })
        });
        let mut networks = lab.content["lab"]["networks"].clone();
        fill_with(&mut networks, &lab.lookup(&lab.values_for(None)));
        let title = |id: &str| lab.exercise(id)["title"].clone();
        let points = lab
            .points
            .iter()
            .rev()
            .filter(|point| point.title.is_some() && !point.pending);
        // What is left of another one can only be deleted.
        let exam = self.exam_of(lab).ok().flatten().map(|(id, _)| id);
        let mut view = self.operation(&place, found);
        for (name, value) in [
            ("id", json!(lab.id)),
            ("certification", json!(lab.certification)),
            ("language", json!(lab.language)),
            ("certification-title", json!(lab.title)),
            ("title", lab.content["scenario"]["title"].clone()),
            ("exam", json!(exam)),
            ("version", json!(lab.version)),
            ("created", json!(lab.created)),
            ("expires", json!(expiry(lab).map(|(date, _)| date))),
            // One with Windows turns itself off. Another one can go on, although nobody promises it.
            ("turns-off", json!(expiry(lab).is_some_and(|(_, is_windows)| is_windows))),
            ("complete", json!(lab.complete)),
            ("machines", machines.collect()),
            ("networks", json!(networks)),
            ("size", json!(self.size_view(lab, provider, found))),
            ("cost", json!(lab.cost)),
            ("space", self.space_view(lab)),
            ("account", json!(lab.cloud())),
            ("environment", json!(lab.environment)),
            ("simulator", json!(lab.is_simulator())),
            ("elsewhere", json!(self.is_elsewhere(lab))),
            (
                "remote",
                json!(provider.is_some_and(|provider| provider.is_remote())),
            ),
            (
                "keeps-work",
                json!(provider.is_none_or(|provider| provider.keeps_work())),
            ),
            ("done", lab.done.iter().map(|id| title(id)).collect()),
            (
                "current",
                json!(lab.current.as_ref().map(|current| json!({
                    "exercise": current.exercise,
                    "title": title(&current.exercise),
                    "done": lab.done.contains(&current.exercise),
                }))),
            ),
            (
                "points",
                points
                    .map(|point| json!({ "id": point.id, "title": point.title, "created": point.created }))
                    .collect(),
            ),
        ] {
            view[name] = value;
        }
        view
    }

    /// Bytes that it takes, wherever it is, or nothing if that is not known.
    fn size_view(
        &self,
        lab: &Lab,
        provider: Option<&dyn Provider>,
        found: &Inventory,
    ) -> Option<u64> {
        let Some(provider) = provider.filter(|provider| provider.is_remote()) else {
            return Some(lab.size(&self.paths));
        };
        // One that does not answer would make the page wait.
        let names = lab.names();
        let is_own = |found: &Found| names.contains(&found.name.as_str());
        let sizes = found
            .machines
            .iter()
            .any(is_own)
            .then(|| provider.sizes(SIZES_AGE))?;
        Some(lab.size_in(&sizes.ok()??))
    }

    /// An exercise, with its lab and what would happen when starting it.
    pub fn exercise(&self, key: &str, id: &str, language: &str) -> Result<Value> {
        let content = self.content(key, language)?;
        let resolved = &content.resolved;
        let declared = &resolved["exercises"][id];
        if declared.is_null() {
            return Err(Error::new(Code::NotFound, id));
        }
        let scenario = declared["scenario"].as_str().unwrap_or_default();
        let place = place(key, scenario);
        // Before anything else: what ends while this is read would be shown as ended and without its result.
        let is_busy = self.is_reserved(&place);
        // The exercise can be read although the record of some lab cannot, and starting it says so.
        let mut labs = lab::all(&self.paths)?.into_iter();
        let lab = labs.find(|lab| lab.place() == place);
        let problems = support::problems(resolved, declared, &self.environments);
        let siblings = lab
            .as_ref()
            .map_or(&resolved["exercises"], |lab| &lab.content["exercises"]);
        let title = |id: &str| siblings[id]["title"].clone();
        let drawn = lab.as_ref().map(|lab| lab.drawn.as_slice());
        let drawn = drawn.unwrap_or_default();
        let is_drawn = drawn.iter().any(|one| one == id);
        let mut plan = Value::Null;
        if let Some(lab) = lab.as_ref().filter(|lab| lab.complete) {
            let current = lab.current.as_ref();
            let unfinished = current.filter(|current| !lab.done.contains(&current.exercise));
            // The current one starts again from its own point.
            let mut done = lab.done.clone();
            if current.is_some_and(|current| current.exercise == id) {
                done.retain(|done| done != id);
            }
            if let Ok(steps) = order::plan(siblings, &done, drawn, id) {
                let abandoned = unfinished.filter(|current| current.exercise != id);
                plan = json!({
                    "again": steps.again,
                    "apply": steps.apply.iter().map(|id| title(id)).collect::<Vec<_>>(),
                    "abandons": abandoned.map(|current| title(&current.exercise)),
                    "leaves": !drawn.is_empty() && !is_drawn,
                });
            }
        } else if let Ok(steps) = order::plan(siblings, &[], &[], id) {
            plan = json!({ "again": false, "apply": steps.apply.iter().map(|id| title(id)).collect::<Vec<_>>() });
        }
        let scenarios = &resolved["scenarios"][scenario];
        let declared_lab = &resolved["labs"][scenarios["lab"].as_str().unwrap_or_default()];
        let own_attempt = lab.as_ref().and_then(|lab| lab.current.as_ref());
        let own_attempt = own_attempt.filter(|current| current.exercise == id);
        let own_attempt = own_attempt.map(|current| attempts::find(&self.store, &current.attempt));
        // It can have the answers of what an exam that is open asks.
        let own_attempt = own_attempt
            .transpose()?
            .flatten()
            .filter(|attempt| exam::refuse_practice(&self.store, *attempt).is_ok());
        let attempt = own_attempt.and_then(|attempt| exercise::view(&self.store, attempt).ok());
        // As what is practised, it could say what an exam that is open asks.
        let is_seen = attempt.is_none() && exam::refuse_open(&self.store, Some(key)).is_ok();
        let asks = is_seen.then(|| {
            let kept = lab.as_ref().filter(|lab| lab.complete);
            let values = kept.map(|lab| lab.values_for(Some(id))).unwrap_or_default();
            let known = |placeholder: Placeholder| kept?.lookup(&values)(placeholder);
            exercise::asks(declared, &scenarios["introduction"], &known, key)
        });
        let has_problem = self.lab_problems.lock().unwrap().contains_key(&place);
        let inventory = match &lab {
            // The other labs can be what does not let it go on.
            _ if has_problem => self.inventory(&lab::all(&self.paths)?),
            Some(lab) if self.shows_machines(lab) => self.inventory_of(lab),
            _ => Inventory::default(),
        };
        let next = lab.as_ref().and_then(|lab| {
            let provider = self.provider_of(lab).ok()?;
            next_exercise(lab, id, |other| {
                let other = &resolved["exercises"][other];
                other.is_null()
                    || support::problems_in(resolved, other, provider, &self.environments)
                        .is_empty()
            })
        });
        let preferred = &self.settings()?["environment"];
        let place_of_lab = self.environments.in_order(resolved, declared, preferred);
        let place_of_lab = place_of_lab.first().copied();
        // The one that the learner chose, if the lab cannot be made there.
        let elsewhere = place_of_lab
            .filter(|first| !preferred.is_null() && *preferred != first.name())
            .map(|_| preferred.clone());
        let needs = lab::minimum(&self.paths, declared_lab, &resolved["images"], place_of_lab);
        let record = support::record(declared, declared_lab, &resolved["images"], false);
        let missing = self.missing_images(resolved, [(declared_lab, place_of_lab)].into_iter());
        let is_rented = place_of_lab.is_some_and(|first| first.is_rented());
        let of_learner = |amount: u64| if is_rented { 0 } else { amount };
        let place_of_lab = place_of_lab.filter(|first| first.is_remote());
        let mut view = self.operation(&place, &inventory);
        for (name, value) in [
            ("busy", json!(is_busy)),
            ("id", json!(id)),
            ("language", json!(content.language)),
            ("title", declared["title"].clone()),
            ("minutes", declared["minutes"].clone()),
            ("certification", resolved["certification"]["title"].clone()),
            ("scenario", scenarios["title"].clone()),
            ("problems", json!(problems)),
            ("records", json!(record.is_on)),
            ("unrecorded", json!(record.without)),
            (
                "needs",
                json!({
                    "memory-mib": of_learner(needs.memory_mib),
                    "processors": of_learner(needs.processors),
                    "disk-mib": of_learner(needs.disk_mib),
                    "first-disk-mib": of_learner(needs.disk_mib + missing.disk_mib),
                    "download-mib": missing.download_mib,
                }),
            ),
            (
                "lab",
                json!(lab.as_ref().map(|lab| self.lab_view(lab, &inventory))),
            ),
            // Only if it is another computer, which is where the learner would not expect it.
            ("environment", json!(place_of_lab.map(|first| first.name()))),
            ("elsewhere", json!(elsewhere)),
            ("account", json!(lab::cloud(declared_lab))),
            ("plan", plan),
            (
                "next",
                json!(next.map(|id| json!({ "id": id, "title": title(id) }))),
            ),
            (
                "practice",
                self.practice_view(lab.as_ref().filter(|_| is_drawn))?,
            ),
            ("attempt", json!(attempt)),
            ("asks", json!(asks)),
            ("trial", self.trial(&content, id, None)),
        ] {
            view[name] = value;
        }
        Ok(view)
    }

    /// The practice that was drawn in a lab, with how each of its exercises is.
    fn practice_view(&self, lab: Option<&Lab>) -> Result<Value> {
        let Some(lab) = lab else {
            return Ok(Value::Null);
        };
        let achieved = exercise::achieved_in(&self.store, lab)?;
        let current = lab.current.as_ref().map(|current| &current.exercise);
        let known = lab.drawn.iter().filter(|id| !lab.exercise(id).is_null());
        let exercises = known.map(|id| {
            let state = match lab.done.contains(id) {
                true if achieved.contains(id) => "passed",
                // The learner went on without it.
                true => "solved",
                false if current == Some(id) => "current",
                false => "new",
            };
            json!({ "id": id, "title": lab.exercise(id)["title"], "state": state })
        });
        Ok(json!({ "scenario": lab.scenario, "exercises": exercises.collect::<Vec<_>>() }))
    }

    /// The scenarios of a certification that draw their practices, with the one that each one has open.
    pub fn practices(&self, content: &Content) -> Result<Value> {
        let resolved = &content.resolved;
        let labs = lab::all(&self.paths)?;
        let drawn = sorted(resolved, "scenarios", |one| one["draw"].is_object());
        let practices = drawn.into_iter().map(|(id, scenario)| {
            let own = sorted(resolved, "exercises", |one| one["scenario"] == id);
            let draw = scenario["draw"].as_object().into_iter().flatten();
            let (mut amount, mut problems) = (0, BTreeSet::new());
            for (block, wanted) in draw {
                let wanted = wanted.as_u64().unwrap_or_default() as usize;
                amount += wanted;
                let of_block = own.iter().filter(|(_, one)| one["block"] == block.as_str());
                let reasons = of_block
                    .map(|(_, exercise)| support::problems(resolved, exercise, &self.environments));
                let (possible, others): (Vec<_>, Vec<_>) =
                    reasons.partition(|reasons| reasons.is_empty());
                if possible.len() < wanted {
                    problems.extend(others.into_iter().flatten());
                }
            }
            let place = place(&content.key, id);
            let lab = labs.iter().find(|lab| lab.place() == place);
            let open = lab.filter(|lab| !lab.drawn.is_empty()).map(|lab| {
                let is_left = |id: &&String| !lab.done.contains(id);
                let current = lab.current.as_ref().map(|current| &current.exercise);
                let current = current.filter(|id| lab.drawn.contains(id));
                json!({
                    "exercise": current.or(lab.drawn.iter().find(is_left)).or(lab.drawn.last()),
                    "done": lab.drawn.iter().filter(|id| lab.done.contains(id)).count(),
                    "total": lab.drawn.len(),
                })
            });
            json!({
                "id": id,
                "title": scenario["title"],
                "amount": amount,
                "exercises": own.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                "problems": problems,
                "busy": self.is_reserved(&place),
                "open": open,
            })
        });
        Ok(practices.collect())
    }

    /// What the images of some labs that are not ready yet take, with where each one would be made.
    pub(in crate::labs) fn missing_images<'a>(
        &self,
        resolved: &Value,
        labs: impl Iterator<Item = (&'a Value, Option<&'a dyn Provider>)>,
    ) -> Missing {
        let sources = labs.flat_map(|(lab, provider)| {
            let machines = list(&lab["machines"]).iter();
            let images: Vec<_> = machines
                .filter_map(|machine| resolved["images"].get(machine["image"].as_str()?))
                .collect();
            let sources = images.into_iter().filter_map(move |image| {
                let provider = provider?;
                Some((images::source_for(image, provider)?, provider.name()))
            });
            sources.collect::<Vec<_>>()
        });
        let sources = sources.map(|(source, provider)| {
            let id = images::id(source, provider);
            (id, (source, provider))
        });
        let sources: BTreeMap<_, _> = sources.collect();
        let missing = sources
            .into_values()
            .filter(|(source, provider)| images::ready(&self.paths, source, provider).is_none());
        missing.fold(Missing::default(), |total, (source, provider)| Missing {
            // One of the learner is already here.
            download_mib: total.download_mib
                + source["size-mib"]
                    .as_u64()
                    .filter(|_| source["kind"] != "own")
                    .unwrap_or(0),
            disk_mib: total.disk_mib + images::needed_disk(&self.paths, source, provider),
            memory_mib: total.memory_mib.max(images::needed_memory(source)),
        })
    }

    /// What is happening in a place, and what failed the last time.
    pub(in crate::labs) fn operation(&self, place: &str, found: &Inventory) -> Value {
        let mut problem = json!(self.lab_problems.lock().unwrap().get(place));
        // In a cloud, those that are off go on taking what is free.
        let error = problem["error"].as_str().unwrap_or_default();
        if error == Code::NotEnoughMemory.name() {
            let facts = &problem["facts"];
            let environment = [&facts["environment"], &facts[room::OWN]];
            let environment = environment.into_iter().find_map(Value::as_str);
            problem["labs"] = self.labs_on(place, environment, found);
        } else if error == Code::FullSimulator.name() {
            problem["labs"] = self.labs_on(place, Some(cml::NAME), found);
        }
        json!({
            "place": place,
            "busy": self.is_reserved(place),
            "stage": self.stage(place),
            "problem": problem,
        })
    }

    /// The other labs that are on, with the memory that each one takes. The learner decides whether
    /// any of them can wait. Only those of the environment that lacks it, or of this computer without
    /// one, can give it.
    fn labs_on(&self, place: &str, environment: Option<&str>, found: &Inventory) -> Value {
        let is_near = |lab: &Lab| match environment {
            Some(name) => lab.environment == name,
            None => self.provider_of(lab).is_ok_and(|one| !one.is_remote()),
        };
        let labs = lab::all(&self.paths).unwrap_or_default().into_iter();
        let others = labs.filter(|lab| lab.complete && lab.place() != place && is_near(lab));
        let views = others.filter_map(|lab| {
            let on = lab.machines.iter().filter_map(|machine| {
                let mut found = found.machines.iter();
                let found = found.find(|found| found.name == machine.name)?;
                // Not every environment says it.
                let memory = match found.memory_mib {
                    0 => machine.memory_mib,
                    said => said,
                };
                (found.power == Power::On).then_some(memory)
            });
            let memory: u64 = on.sum();
            let view = json!({ "id": lab.id, "title": lab_title(&lab), "memory-mib": memory });
            (memory > 0).then_some(view)
        });
        views.collect()
    }
}

/// When the first system that has an end stops working, and whether it is one with Windows, which say it
/// themselves.
pub(super) fn expiry(lab: &Lab) -> Option<(i64, bool)> {
    const DAY: i64 = 24 * 60 * 60;
    let images = lab.content["images"].as_object()?.values();
    let declared = images
        .filter(|image| !windows::is_system(image))
        .filter_map(|image| image["license"]["expires-days"].as_i64())
        .map(|days| (lab.created + days * DAY, false));
    let said = lab.machines.iter().filter_map(|machine| machine.expires);
    declared.chain(said.map(|date| (date, true))).min()
}
