//! What the learner can do with the labs. Everything long happens in the background, one thing at a
//! time in each lab.

pub(super) mod grade;
pub(super) mod open;
mod points;
mod power;
mod remove;
mod view;

use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::Value;

use crate::app::{App, Reservation};
use crate::error::{Code, Error, Result};
use crate::labs::Work;
use crate::labs::lab::{self, Lab, Machine, mark, place};
use crate::labs::provider::{Inventory, Provider};

/// Operations after which there is more memory free.
const FREEING: [&str; 3] = ["lab-save", "lab-stop", "lab-delete"];
/// Operations that have nothing to do if where the lab is is off.
const AT_REST: [&str; 3] = ["lab-save", "lab-stop", "lab-forget"];
/// Those that do not turn anything on.
const FREE: [&str; 5] = [
    "lab-save",
    "lab-stop",
    "lab-forget",
    "lab-delete",
    "point-remove",
];

impl App {
    /// Runs something with the lab of a scenario in the background. What fails stays in the record
    /// and with the lab, until the next operation.
    pub(in crate::labs) fn operate(
        self: &Arc<Self>,
        kind: &'static str,
        place: String,
        subject: String,
        work: impl FnOnce(&App, &Work) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let turn = self.reserve(&place)?;
        self.operate_in(turn, kind, subject, work);
        Ok(())
    }

    /// The same in a place that was already reserved for it.
    pub(in crate::labs) fn operate_in(
        self: &Arc<Self>,
        turn: Reservation,
        kind: &'static str,
        subject: String,
        work: impl FnOnce(&App, &Work) -> Result<()> + Send + 'static,
    ) {
        let place = turn.what.clone();
        self.lab_problems.lock().unwrap().remove(&place);
        let app = self.clone();
        self.events.changed("labs");
        thread::spawn(move || {
            let result = app.record(kind, &subject, |task| {
                let tools = Work {
                    app: &app,
                    task,
                    place: &place,
                    unreleased: &Mutex::default(),
                };
                tools.end(work(&app, &tools))
            });
            if let Err(error) = result {
                if error.code != Code::Cancelled {
                    app.lab_problems.lock().unwrap().insert(place, error.view());
                }
            } else if FREEING.contains(&kind) {
                // What did not fit before may fit now.
                let is_other = |_: &String, problem: &mut Value| {
                    problem["error"] != Code::NotEnoughMemory.name()
                };
                app.lab_problems.lock().unwrap().retain(is_other);
            }
            drop(turn);
            app.events.changed("labs");
        });
    }

    /// The same with a lab that already exists.
    fn operate_lab(
        self: &Arc<Self>,
        kind: &'static str,
        id: &str,
        work: impl FnOnce(&App, &mut Lab, &Work) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let lab = self.lab(id)?;
        let id = id.to_string();
        self.operate(kind, lab.place(), lab_title(&lab), move |app, tools| {
            // It could have changed while waiting.
            let mut lab = app.lab(&id)?;
            if !FREE.contains(&kind) {
                app.check_budget(&lab)?;
            }
            if !AT_REST.contains(&kind) {
                app.wake_simulator(app.provider_of(&lab)?, tools)?;
            }
            work(app, &mut lab, tools)
        })
    }

    pub fn lab(&self, id: &str) -> Result<Lab> {
        let found = lab::find(&self.paths, |lab| lab.id == id)?;
        found.ok_or_else(|| Error::new(Code::NotFound, id))
    }

    pub(in crate::labs) fn lab_of(
        &self,
        certification: &str,
        scenario: &str,
    ) -> Result<Option<Lab>> {
        let place = place(certification, scenario);
        lab::find(&self.paths, |lab| lab.place() == place)
    }

    /// What only makes sense when practising.
    fn refuse_exams(&self, id: &str) -> Result<()> {
        match self.lab(id)?.exam {
            Some(_) => Err(Error::new(Code::ExamOpen, id)),
            None => Ok(()),
        }
    }

    pub fn has_labs(&self) -> bool {
        std::fs::read_dir(&self.paths.labs).is_ok_and(|mut labs| labs.next().is_some())
    }

    /// Whether its machines or its account can cost money.
    pub(in crate::labs) fn is_paid(&self, lab: &Lab) -> bool {
        let names = lab.cloud().into_iter().chain([lab.environment.clone()]);
        let mut providers = names.map(|name| self.environments.get(&name));
        providers.any(|provider| provider.is_ok_and(Provider::is_paid))
    }

    pub(in crate::labs) fn provider_of(&self, lab: &Lab) -> Result<&dyn Provider> {
        self.environments.get(&lab.environment)
    }

    /// Everything that some labs have in their environments.
    pub(in crate::labs) fn inventory(&self, labs: &[Lab]) -> Inventory {
        self.environments.list(labs, &mark())
    }

    /// The same with a single lab, without asking for the others.
    pub(in crate::labs) fn inventory_of(&self, lab: &Lab) -> Inventory {
        let labs = std::slice::from_ref(lab);
        self.environments.list(labs, &lab.prefix())
    }
}

/// Does the same in some machines at once, and returns what it gives in each of them.
fn at_once<I: Send, T: Send>(
    items: impl IntoIterator<Item = I>,
    work: impl Fn(I) -> T + Sync,
) -> Vec<T> {
    thread::scope(|scope| {
        let work = &work;
        let started = items
            .into_iter()
            .map(|item| scope.spawn(move || work(item)));
        let started: Vec<_> = started.collect();
        let ended = started
            .into_iter()
            .map(|one| one.join().expect("it does not panic"));
        ended.collect()
    })
}

/// The same, and fails if one of them fails.
fn in_each<'a>(
    machines: impl IntoIterator<Item = &'a Machine>,
    work: impl Fn(&Machine) -> Result<()> + Sync,
) -> Result<()> {
    at_once(machines, work).into_iter().collect()
}

pub(in crate::labs) fn lab_title(lab: &Lab) -> String {
    let title = lab.content["scenario"]["title"].as_str();
    title.unwrap_or(&lab.scenario).to_string()
}
