//! What the page shows of a mock exam, in each moment of it.

use std::collections::BTreeSet;

use markdown::{Origin, render};
use serde_json::{Value, json};
use standard::certification::list;

use super::{Attempt, KIND, Phase, exercises, read, score};
use crate::attempts;
use crate::engine::checks;
use crate::error::Result;
use crate::exercise::{objectives_view, work as work_view};
use crate::practice::{Closed, question_view};
use crate::store::Store;

/// What is said of a task whose machines are not ready yet.
const HEADING: [&str; 4] = ["kind", "id", "title", "section"];

/// What the learner knows of an exam before and during it. Without machines, nothing is said of them.
pub fn rules<'a>(exam: &Value, origin: impl Into<Origin<'a>>, has_machines: bool) -> Value {
    let origin = origin.into();
    let html = |text: &Value| json!(text.as_str().map(|text| render(text, origin)));
    let mut rules = json!({ "instructions": html(&exam["instructions"]) });
    for name in [
        "title",
        "duration-minutes",
        "pass",
        "feedback",
        "pausable",
        "navigation",
        "timer",
        "internet",
        "reboot",
        "max-restores",
        "shared-machines",
        "penalty",
    ] {
        rules[name] = exam[name].clone();
    }
    rules["tool-limits"] = json!(limits_of("exam", list(&exam["tool-limits"])));
    let material = list(&exam["allowed-material"]).iter().map(|material| {
        json!({
            "id": material["id"],
            "kind": material["kind"],
            "title": material["title"],
            "url": material["url"],
            "html": html(&material["text"]),
        })
    });
    rules["allowed-material"] = material.collect();
    rules["sources"] = json!(list(&exam["sources"]));
    rules["machines"] = json!(has_machines);
    if rules["internet"] == "lab-offline" {
        rules["internet"] = json!(offline(has_machines));
    }
    rules
}

/// Limits of programs with what they take away: the points of a `task`, or those of the whole `exam`.
fn limits_of(what: &str, limits: &[Value]) -> Vec<Value> {
    let mut limits = limits.to_vec();
    for limit in &mut limits {
        limit["of"] = json!(what);
    }
    limits
}

/// Whether nobody can break a limit without having broken another one that takes as much away.
fn covers(limit: &Value, other: &Value) -> bool {
    let most = |limit: &Value| limit["max-machines"].as_u64().unwrap_or(0);
    let fails = |limit: &Value| limit["on-breach"] == "fail";
    limit["program"] == other["program"]
        && most(limit) <= most(other)
        && (fails(limit) || !fails(other))
}

/// What is left without internet when the whole computer is not.
fn offline(has_machines: bool) -> &'static str {
    if has_machines {
        "lab-offline"
    } else {
        "not-cut"
    }
}

/// What the page shows. During the exam it has nothing that gives an answer away, or that says that
/// something does not count.
pub fn view(store: &Store, id: i64) -> Result<Value> {
    let attempt = read(store, id)?;
    let state = &attempt.state;
    let has_machines = exercises(&attempt.content).next().is_some();
    let mut rules = rules(&attempt.content, attempt.origin(), has_machines);
    let has_begun = ![Phase::Preparing, Phase::Ready].contains(&state.phase);
    if has_begun && state.phase != Phase::Done {
        // Only the allowed material can be consulted while it lasts.
        rules["sources"] = json!([]);
    }
    if has_begun && !state.whole_computer && rules["internet"] == "computer-offline" {
        // The learner has not accepted it.
        rules["internet"] = json!(offline(has_machines));
    }
    let mut view = json!({
        "id": id,
        "code": attempt.content["code"],
        "kind": KIND,
        "certification": attempt.certification,
        "exam": attempt.exam,
        "version": attempt.version,
        "language": attempts::language(store, id)?,
        "title": attempt.content["title"],
        "started": attempt.started,
        "finished": attempt.finished,
        "phase": state.phase,
        "rules": rules,
        "total": attempt.items().len(),
        "deadline": state.deadline,
        "left": state.left,
        "handed": state.handed,
        "restores": state.restores,
        "extra": state.extra,
        "exercises": exercises(&attempt.content).count(),
    });
    match state.phase {
        Phase::Running => {
            view["position"] = json!(state.place);
            view["section"] = attempt.section();
            attempt.close_material(&mut view["rules"]);
            view["items"] = attempt.overview();
            view["held"] = json!(state.held.is_some());
            view["item"] = attempt.item(state.place);
            if state.held.is_some() {
                // Reading it with the clock stopped would be time that the exam does not give.
                let item = view["item"].as_object_mut().into_iter();
                item.for_each(|item| item.retain(|name, _| HEADING.contains(&name.as_str())));
            }
        }
        Phase::Resting => {
            view["rested"] = json!(state.rested);
            view["next"] = attempt.section()["title"].clone();
            // Nothing can be consulted meanwhile.
            view["rules"]["allowed-material"] = json!([]);
        }
        Phase::Paused => view["rest"] = json!(state.rest.map(|rest| rest.max(0))),
        Phase::Done => view["result"] = attempt.result(),
        _ => {}
    }
    Ok(view)
}

impl Attempt {
    fn origin(&self) -> Origin<'_> {
        Origin::of(&self.certification, &self.version)
    }

    /// The section of the current item, if the learner has to know when it ends.
    fn section(&self) -> Value {
        let section = self.section_of(self.state.place).as_u64().unwrap_or(0) as usize;
        let declared = &self.sections()[section];
        let next = self.next_section();
        json!({
            "title": declared["title"],
            "timed": declared["duration-minutes"].is_number() && self.state.beyond > 0,
            "next": next,
            "break-minutes": next.and(declared["break-minutes"].as_i64()),
        })
    }

    /// Leaves out what cannot be consulted in the current section.
    fn close_material(&self, rules: &mut Value) {
        let section = self.section_of(self.state.place).as_u64().unwrap_or(0) as usize;
        let Some(open) = self.sections()[section]["allowed-material"].as_array() else {
            return;
        };
        if let Some(material) = rules["allowed-material"].as_array_mut() {
            material.retain(|material| open.contains(&material["id"]));
        }
    }

    fn overview(&self) -> Value {
        let items = self.items().iter().enumerate().map(|(position, item)| {
            // Without a way back or forward, what comes next is a surprise, as in the real one.
            let is_known = self.state.visited.contains(&position)
                || !(self.is_forward_only() || self.crosses(position));
            let mut objectives = list(&item["exercise"]["objectives"]).iter();
            let is_answerable = item["kind"] == "question" || objectives.any(checks::asks);
            json!({
                "kind": is_known.then_some(&item["kind"]),
                "asks": is_known && is_answerable,
                "title": is_known.then_some(&item["exercise"]["title"]),
                "visited": self.state.visited.contains(&position),
                "answered": self.state.answers.contains_key(&position),
                "marked": self.state.marked.contains(&position),
                "open": self.can_visit(position),
                "apart": self.crosses(position),
            })
        });
        items.collect()
    }

    fn item(&self, position: usize) -> Value {
        let item = &self.items()[position];
        let html = |text: &Value| json!(text.as_str().map(|text| render(text, self.origin())));
        let mut view = match item["kind"] == "question" {
            true => {
                let mut view = question_view(&item["question"], self.origin(), None);
                view["given"] = json!(self.state.answers.get(&position));
                view["introduction"] = html(&item["introduction"]);
                view
            }
            false => {
                let exercise = &item["exercise"];
                json!({
                    "kind": "exercise",
                    "id": item["id"],
                    "title": exercise["title"],
                    "introduction": html(&exercise["introduction"]),
                    "statement": html(&exercise["statement"]),
                    "reboot": crate::exercise::restarts(exercise) || self.content["reboot"] == true,
                    "clean": exercise["clean"],
                    "applies": crate::labs::clean::is_needed(exercise),
                    "grading": exercise["grading"],
                    "tool-limits": self.limits(exercise),
                    "given": self.state.answers.get(&position),
                    "objectives": objectives_view(exercise, &Value::Null, self.origin()),
                })
            }
        };
        let section = item["section"].as_u64().unwrap_or(0) as usize;
        view["section"] = self.sections()[section]["title"].clone();
        view
    }

    /// The limits of a task in this exam, which can be stricter than its own.
    fn limits(&self, exercise: &Value) -> Vec<Value> {
        let whole = limits_of("exam", list(&self.content["tool-limits"]));
        let mut limits = Vec::new();
        for own in limits_of("task", list(&exercise["tool-limits"])) {
            let same = whole
                .iter()
                .find(|limit| limit["program"] == own["program"]);
            let is_own = same.is_none_or(|same| !covers(same, &own));
            limits.extend(is_own.then(|| own.clone()));
            limits.extend(same.filter(|same| !covers(&own, same) || !is_own).cloned());
        }
        limits
    }

    /// The result, with as much detail as the exam wants.
    fn result(&self) -> Value {
        let feedback = self.content["feedback"].as_str().unwrap_or_default();
        let score = &self.state.score;
        let mut view = json!({
            "breaches": limits_of("exam", &self.breaches()),
            "works": self.works(),
            "locked": self.locked(),
        });
        view["partial"] = json!(self.is_partial());
        if feedback == "none" {
            return view;
        }
        if !self.is_partial() {
            view["score"] = score["score"].clone();
            view["passed"] = score["passed"].clone();
            // Without it, a score above the mark would not say why it is not enough.
            view["below"] = self.below();
        }
        if ["blocks", "full"].contains(&feedback) {
            let blocks = list(&self.content["blocks"]);
            let named = list(&score["blocks"]).iter().map(|own| {
                let block = blocks.iter().find(|block| block["id"] == own["id"]);
                json!({ "title": block.map(|block| &block["title"]), "share": own["share"] })
            });
            view["blocks"] = named.collect();
            let points = list(&self.content["syllabus"]);
            let named = list(&score["syllabus"]).iter().map(|own| {
                let point = points.iter().find(|point| point["id"] == own["id"]);
                let of = |name: &str| point.map(|point| &point[name]);
                json!({ "number": of("number"), "title": of("title"), "share": own["share"] })
            });
            view["syllabus"] = named.collect();
            let sections = list(&score["sections"]).iter().map(|own| {
                let title = self.title_of(own);
                json!({ "title": title, "share": own["share"], "minimum": own["minimum"] })
            });
            view["sections"] = sections.collect();
        }
        if feedback == "full" {
            let items = (0..self.items().len()).map(|position| self.corrected(position));
            view["items"] = items.collect();
        }
        view
    }

    /// The parts that have not reached their minimum, without saying how they went.
    fn below(&self) -> Value {
        let number = |value: &Value| value.as_f64().unwrap_or(0.0);
        let below = list(&self.state.score["sections"])
            .iter()
            .filter(|own| !score::reaches(number(&own["share"]), number(&own["minimum"])));
        below
            .map(|own| json!({ "title": self.title_of(own), "minimum": own["minimum"] }))
            .collect()
    }

    /// Name of the part that a result is of.
    fn title_of(&self, own: &Value) -> &Value {
        &self.sections()[own["section"].as_u64().unwrap_or(0) as usize]["title"]
    }

    /// Exercises in which a password of the learner did not let anyone look at a machine. They are told
    /// it however little the exam says, because what they did there could be right.
    fn locked(&self) -> Vec<Value> {
        let mut all = Vec::new();
        for (position, graded) in &self.state.results {
            let reasons = list(&graded.result["objectives"])
                .iter()
                .flat_map(|objective| list(&objective["reasons"]))
                .filter(|reason| reason["property"] == "locked");
            // One that is alone is not named.
            let machines: BTreeSet<_> = reasons.map(|reason| reason["machine"].as_str()).collect();
            if !machines.is_empty() {
                let title = &self.items()[*position]["exercise"]["title"];
                let machines: Vec<_> = machines.into_iter().flatten().collect();
                all.push(json!({ "title": title, "machines": machines }));
            }
        }
        all
    }

    fn corrected(&self, position: usize) -> Value {
        let item = &self.items()[position];
        let mut view = self.item(position);
        if item["kind"] == "question" {
            let closed = Closed {
                answer: self.state.answers.get(&position),
                fraction: self.fraction(position),
            };
            let question = question_view(&item["question"], self.origin(), Some(closed));
            view["result"] = question["result"].clone();
            return view;
        }
        let exercise = &item["exercise"];
        if let Some(graded) = self.state.results.get(&position) {
            view["objectives"] = objectives_view(exercise, &graded.result, self.origin());
            // There is nothing left to look for.
            let objectives = view["objectives"].as_array_mut().into_iter().flatten();
            for (own, objective) in objectives.zip(list(&exercise["objectives"])) {
                own["accepted"] = objective["accepted"].clone();
            }
            view["breaches"] = graded.result["breaches"].clone();
            view["blank"] = json!(graded.result["blank"] == true);
            view["ungraded"] = json!(graded.result["ungraded"] == true);
        }
        let (points, maximum) = self.points(position);
        view["points"] = json!(points);
        view["maximum"] = json!(maximum);
        let solution = exercise["solution"].as_str();
        view["solution"] = json!(solution.map(|text| render(text, self.origin())));
        view
    }

    /// Written works that the learner reviews once the time has ended. Theirs begins when they can see
    /// what is asked, and not while the machines are graded.
    fn works(&self) -> Value {
        let exercises = self
            .items()
            .iter()
            .map(|item| &item["exercise"]["deliverable"]);
        let works = std::iter::once(&self.content["deliverable"]).chain(exercises);
        let works = works.filter(|work| !work.is_null()).enumerate();
        let works = works.map(|(position, work)| {
            let checked = &self.state.review[position];
            work_view(work, self.finished, checked, self.origin())
        });
        works.collect()
    }
}
