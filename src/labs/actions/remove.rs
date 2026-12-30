//! Leaving nothing behind: labs, images and what an unexpected close interrupted.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use serde_json::json;
use standard::certification::list;

use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::exercise;
use crate::labs::lab::{self, Lab};
use crate::labs::provider::Provider;
use crate::labs::{Work, cml, images};

impl App {
    pub fn delete_lab(self: &Arc<Self>, id: &str) -> Result<()> {
        self.understand(id)?;
        let lab = self.lab(id)?;
        if self.exam_of(&lab)?.is_some() {
            return Err(Error::new(Code::ExamOpen, id));
        }
        if lab.is_simulator() {
            self.refuse_labs(cml::NAME)?;
        }
        self.discard_lab(id)
    }

    fn discard_lab(self: &Arc<Self>, id: &str) -> Result<()> {
        self.operate_lab("lab-delete", id, |app, lab, work| app.close_lab(lab, work))
    }

    /// Forgets a lab without deleting what is left of it in a server that is no longer there. The
    /// learner has to have asked for it to be deleted before.
    pub fn forget_lab(self: &Arc<Self>, id: &str) -> Result<()> {
        let lab = self.lab(id)?;
        let is_here = !self.is_remote(&lab) && !self.found(&lab)?.is_empty();
        let is_in_use = lab.complete || self.exam_of(&lab)?.is_some();
        if is_in_use || !self.is_elsewhere(&lab) || is_here {
            return Err(Error::new(Code::InvalidRequest, id));
        }
        self.operate_lab("lab-forget", id, |app, lab, _| {
            app.leave_space(lab, |_| true)?;
            lab.remove_files(&app.paths)?;
            match &lab.current {
                Some(current) => exercise::leave(&app.store, &current.attempt),
                None => Ok(()),
            }
        })
    }

    pub(in crate::labs) fn close_lab(&self, lab: &Lab, work: &Work) -> Result<()> {
        self.destroy_lab(lab, work)?;
        match lab.current.as_ref().filter(|_| lab.exam.is_none()) {
            Some(current) => exercise::leave(&self.store, &current.attempt),
            None => Ok(()),
        }
    }

    /// Deletes what a previous run left halfway.
    pub(crate) fn recover_labs(self: &Arc<Self>) -> Result<()> {
        for id in lab::damaged(&self.paths)? {
            // If it cannot be written, as with the disk full, it is found again in another start.
            let _ = self.find_again(&id);
        }
        for lab in lab::all(&self.paths)? {
            if !lab.lost.is_empty() {
                let machines = lab
                    .lost
                    .iter()
                    .flat_map(|one| list(&one["facts"]["machines"]));
                let machines: Vec<_> = machines.collect();
                let error = Error::new(Code::NotKept, &lab.id);
                let error = error.with(json!({ "machines": machines, "why": lab.lost }));
                self.lab_problems
                    .lock()
                    .unwrap()
                    .insert(lab.place(), error.view());
            }
            if !lab.complete {
                // That of an exam that was being graded is deleted too, and the exam ends afterwards. One
                // that has to wait for others is deleted in another start.
                let _ = match lab.is_simulator() {
                    true => self.delete_lab(&lab.id),
                    false => self.discard_lab(&lab.id),
                };
            }
        }
        Ok(())
    }

    /// Leaves a lab of another version so that this one can delete it.
    pub(in crate::labs) fn understand(&self, id: &str) -> Result<()> {
        let is_foreign = |id: &str| -> Result<bool> {
            let foreign = lab::foreign(&self.paths)?;
            Ok(foreign.iter().any(|(other, _)| other == id))
        };
        if is_foreign(id)? {
            self.find_again(id)?;
            // It could be where nobody has answered.
            if is_foreign(id)? {
                return Err(Error::new(Code::Unreachable, id));
            }
        }
        Ok(())
    }

    /// Writes the record of a lab again from what it has in the environments, to delete it. Nobody can
    /// enter in its machines without what was in the old one.
    fn find_again(&self, id: &str) -> Result<()> {
        let prefix = lab::prefix_of(id);
        let mut lost: Option<Lab> = None;
        let mut is_sure = true;
        for provider in self.environments.iter() {
            let found = provider.names(&prefix).ok();
            let found = found.and_then(|names| Some((names, provider.list(&prefix).ok()?)));
            let Some((names, found)) = found else {
                is_sure &= provider.is_absent(&self.paths.labs.join(id));
                continue;
            };
            // If it is in none of them, there are only files.
            if lost.is_some() && names.is_empty() {
                continue;
            }
            let mut lab = Lab::lost(id, provider.name(), &names);
            lab.adopt(provider);
            let is_network = |name: &String| found.networks.contains(name);
            lab.machines.retain(|machine| !is_network(&machine.name));
            lab.networks = found
                .networks
                .iter()
                .map(|name| lab::Network {
                    id: name.clone(),
                    name: name.clone(),
                })
                .collect();
            lost = Some(match lost {
                Some(other) => other.join(lab),
                None => lab,
            });
        }
        match lost {
            Some(mut lab) if is_sure || !(lab.machines.is_empty() && lab.networks.is_empty()) => {
                self.adopt_space(&mut lab)?;
                lab.save(&self.paths)
            }
            // It could be where nobody has answered, so its files stay until another start.
            _ => Ok(()),
        }
    }

    /// Cancels what is halfway and, if the learner wants, saves what is on. Those of an exam are
    /// always saved. It returns when there is nothing left to do.
    pub fn stop_labs(&self) -> Result<()> {
        self.closing.store(true, Ordering::Relaxed);
        self.pause_on_close()?;
        self.cancel_all();
        while self.is_busy() {
            thread::sleep(Duration::from_millis(100));
        }
        let saves = self.settings()?["labs-on-close"] == "save";
        // One that fails does not leave the others on, nor one of which nothing can be read now.
        let (mut labs, unread) = lab::look(&self.paths)?;
        let mut sealed = Vec::new();
        labs.retain(|lab| {
            // Nobody would be looking at what is made.
            sealed.push(self.seal_space(lab));
            // Nor does what is paid, or what there is little of, stay on without anyone.
            let is_scarce = self.provider_of(lab).is_ok_and(Provider::is_scarce);
            let is_saved = saves || lab.exam.is_some() || is_scarce;
            if !is_saved {
                self.hold(lab);
            }
            is_saved
        });
        // Where the devices are is the last one, because until then they are in it.
        labs.sort_by_key(Lab::is_simulator);
        let has_simulator = labs.iter().any(Lab::is_simulator);
        let save = |lab: &Lab| match lab.is_simulator() {
            true => self.halt(lab),
            false if has_simulator && lab.environment == cml::NAME => self.keep_or_tell(lab),
            false => self.save_machines(lab),
        };
        let saved: Vec<_> = labs.iter().map(save).collect();
        let unread = unread.map(Err);
        saved.into_iter().chain(sealed).chain(unread).collect()
    }

    /// Whether something that was halfway has not been deleted.
    pub fn is_anything_left(&self) -> bool {
        let labs = lab::all(&self.paths);
        labs.is_ok_and(|labs| labs.iter().any(|lab| !lab.complete))
    }

    pub fn remove_image(&self, id: &str) -> Result<()> {
        // Nothing can start using it meanwhile.
        let _turn = self.importing.wait(id)?;
        let used = self.images_of(&lab::every(&self.paths)?);
        if used.iter().any(|used| used == id) {
            return Err(Error::new(Code::LabsExist, id));
        }
        if !self.paths.images.join(id).is_dir() {
            let (base, environment) = images::origin(&self.paths, id)?;
            if let Ok(provider) = self.environments.get(&environment) {
                provider.forget(&base)?;
            }
        }
        images::remove(&self.paths, id)?;
        self.events.changed("labs");
        Ok(())
    }

    pub(in crate::labs) fn images_of(&self, labs: &[Lab]) -> Vec<String> {
        let used = labs.iter().flat_map(|lab| {
            // One that comes from what was kept does not need the images.
            let images = lab.content["images"].as_object();
            let images = images.filter(|_| lab.kept.is_none()).into_iter().flatten();
            let images = images.filter_map(|(_, image)| {
                let source = images::source_for(image, self.provider_of(lab).ok()?)?;
                Some(images::id(source, &lab.environment))
            });
            images.chain(lab.kept.clone())
        });
        used.collect()
    }
}
