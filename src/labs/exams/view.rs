//! What the interface shows of an exam that has been started.

use serde_json::{Value, json};
use standard::certification::list;

use crate::app::App;
use crate::attempts;
use crate::error::Result;
use crate::exam::{self, Phase};
use crate::labs::lab::{Current, exam_place};
use crate::labs::provider::{Inventory, Power};

impl App {
    /// An attempt with the lab of its current exercise.
    pub fn exam_attempt(&self, id: i64) -> Result<Value> {
        let mut view = exam::view(&self.store, id)?;
        if view["phase"] == json!(Phase::Done) {
            return Ok(view);
        }
        let attempt = exam::read(&self.store, id)?;
        let place = exam_place(&attempt.certification, &attempt.exam);
        let labs = self.exam_labs(id)?;
        let is_held = view["held"] == true;
        // While its machines are made ready, the lab is already that of the task.
        let item = view["item"]["id"].as_str().filter(|_| is_held);
        let next = item.and_then(|item| self.task(id, item).ok());
        let next = next.map(|(mut lab, task)| {
            lab.current = Some(Current {
                exercise: task.exercise,
                attempt: id,
                start: task.start,
            });
            lab
        });
        let current = next
            .as_ref()
            .or_else(|| labs.iter().find(|lab| lab.current.is_some()));
        let has_problem = self.lab_problems.lock().unwrap().contains_key(&place);
        let is_shown = view["phase"] == json!(Phase::Running) && current.is_some();
        // Asking how they are would wait for what the environment is doing.
        let found = match !is_held && (is_shown || has_problem) {
            true => self.inventory(&labs)?,
            false => Inventory::default(),
        };
        let operation = self.operation(&place, &found);
        for (name, value) in operation.as_object().into_iter().flatten() {
            view[name] = value.clone();
        }
        let current = current.filter(|_| is_shown);
        let exercise = current.and_then(|lab| Some(lab.current.as_ref()?.exercise.clone()));
        view["task"] = json!(exercise);
        view["lab"] = json!(current.map(|lab| {
            let mut shown = self.lab_view(lab, &found);
            let task = lab.current.as_ref().map(|current| &current.exercise);
            let own = task.map_or(&Value::Null, |task| &lab.exercise(task)["console"]);
            for machine in shown["machines"].as_array_mut().into_iter().flatten() {
                if is_held {
                    machine["power"] = json!(Power::Moving.name());
                }
                // The tasks that share the machines also share this way in.
                let is_own = machine["empty"] == true || list(own).contains(&machine["id"]);
                machine["console-of-another"] = json!(machine["console"].is_string() && !is_own);
            }
            shown
        }));
        view["cut"] = json!({
            "possible": self.can_cut(Some(id))?,
            "accepted": attempt.state.whole_computer,
            "on": self.is_cut(),
        });
        Ok(view)
    }

    /// The exam that is open, for any page.
    pub fn open_exam_summary(&self) -> Result<Value> {
        let Some(open) = exam::open(&self.store)? else {
            return Ok(Value::Null);
        };
        let attempt = exam::read(&self.store, open.id)?;
        Ok(json!({
            "id": open.id,
            "language": attempts::language(&self.store, open.id)?,
            "title": attempt.content["title"],
            "phase": attempt.state.phase,
            "pausable": attempt.content["pausable"],
            "deadline": attempt.state.deadline,
            "left": attempt.state.left,
        }))
    }
}
