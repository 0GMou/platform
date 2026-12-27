//! Leaving nothing behind: labs, images and what an unexpected close interrupted.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::labs::lab::{self, Lab, mark};
use crate::labs::provider::Provider;
use crate::labs::{Work, cml, images};
use crate::{exam, exercise};

impl App {
    pub fn delete_lab(self: &Arc<Self>, id: &str) -> Result<()> {
        self.understand(id)?;
        if let Some(sitting) = &self.lab(id)?.exam
            && exam::clock(&self.store, sitting.attempt)?.is_some()
        {
            return Err(Error::new(Code::ExamOpen, id));
        }
        if self.lab(id)?.is_simulator() {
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
        if lab.complete || lab.exam.is_some() || !self.is_elsewhere(&lab) || is_here {
            return Err(Error::new(Code::InvalidRequest, id));
        }
        self.operate_lab("lab-forget", id, |app, lab, _| {
            lab.remove_files(&app.paths)?;
            match &lab.current {
                Some(current) => exercise::leave(&app.store, current.attempt),
                None => Ok(()),
            }
        })
    }

    pub(in crate::labs) fn close_lab(&self, lab: &Lab, work: &Work) -> Result<()> {
        let released = self.release(lab, work);
        let mut lab = lab.clone();
        lab.holds = false;
        self.destroy_lab(&lab, work)?;
        if let Some(current) = lab.current.filter(|_| lab.exam.is_none()) {
            exercise::leave(&self.store, current.attempt)?;
        }
        // Everything is deleted, but the learner has to know it.
        released.map_err(|error| Error::new(Code::NotReleased, error))
    }

    /// Deletes what a previous run left halfway.
    pub(crate) fn recover_labs(self: &Arc<Self>) -> Result<()> {
        for id in lab::damaged(&self.paths)? {
            self.find_again(&id)?;
        }
        lab::sweep(&self.paths)?;
        for lab in lab::all(&self.paths)? {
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
        let prefix = format!("{}{id}-", mark());
        let mut lost = None;
        let mut is_sure = true;
        for provider in self.environments.iter() {
            let found = provider.names(&prefix).ok();
            let found = found.and_then(|names| Some((names, provider.list(&prefix).ok()?)));
            let Some((names, found)) = found else {
                is_sure &= provider.is_absent();
                continue;
            };
            // If it is in none of them, there are only files.
            if lost.is_some() && names.is_empty() {
                continue;
            }
            let mut lab = Lab::lost(id, provider.name(), &names);
            self.adopt(&lab, provider, &names)?;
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
            lost = Some(lab);
        }
        match lost {
            Some(lab) if is_sure || !(lab.machines.is_empty() && lab.networks.is_empty()) => {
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
        // One that fails does not leave the others on.
        let mut labs = lab::all(&self.paths)?;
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
        let save = |lab: &Lab| match lab.is_simulator() {
            true => self.halt(lab),
            false => self.save_machines(lab),
        };
        let saved: Vec<_> = labs.iter().map(save).collect();
        saved.into_iter().chain(sealed).collect()
    }

    /// Whether something that was halfway has not been deleted.
    pub fn is_anything_left(&self) -> bool {
        let labs = lab::all(&self.paths);
        labs.is_ok_and(|labs| labs.iter().any(|lab| !lab.complete))
    }

    pub fn remove_image(&self, id: &str) -> Result<()> {
        // Nothing can start using it meanwhile.
        let _turn = self
            .importing
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if self.images_in_use()?.iter().any(|used| used == id) {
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

    pub(super) fn images_in_use(&self) -> Result<Vec<String>> {
        let labs = lab::all(&self.paths)?;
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
        Ok(used.collect())
    }
}
