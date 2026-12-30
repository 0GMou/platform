//! Leaves nothing of the application on this computer, on the servers nor in the accounts of the
//! learner, before it is uninstalled.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use super::lab::Lab;
use super::{images, lab};
use crate::app::App;
use crate::error::{Code, Error, Result};

impl App {
    /// The same while the application is open, which closes when there is only its folder left.
    pub fn start_erasing(self: &Arc<Self>) -> Result<()> {
        if self.has_exam_running() {
            return Err(Code::ExamOpen.into());
        }
        if self.is_busy() {
            return Err(Code::Busy.into());
        }
        let app = self.clone();
        thread::spawn(move || {
            if app.record("erase", "", |_| app.erase()).is_ok() {
                app.is_erased.store(true, Ordering::Relaxed);
                app.close();
            }
        });
        Ok(())
    }

    /// Deletes all the labs, the images and the keys. If a lab cannot be deleted, the rest stays: it is
    /// needed to try again.
    pub fn erase(self: &Arc<Self>) -> Result<()> {
        // What the last run left halfway is already being deleted.
        self.wait();
        for foreign in lab::foreign(&self.paths)? {
            self.understand(&foreign.id)?;
        }
        for id in lab::damaged(&self.paths)? {
            self.find_again(&id)?;
        }
        let (homes, labs) = lab::all(&self.paths)?
            .into_iter()
            .partition::<Vec<_>, _>(Lab::is_simulator);
        self.delete_labs(labs)?;
        // The devices of the others were in it.
        self.delete_labs(homes)?;
        if let Some(left) = lab::every(&self.paths)?.first() {
            return Err(Error::new(Code::LabsExist, &left.id));
        }
        if let Some(id) = lab::folders(&self.paths)?.first() {
            // It has no record that says where its machines are, and somewhere nobody has answered.
            return Err(Error::new(Code::Unreachable, id));
        }
        for image in images::list_ready(&self.paths)? {
            let id = image["id"].as_str().unwrap_or_default();
            match self.remove_image(id) {
                // It is not only of the application, and nobody opens an engine to uninstall another program.
                Err(error) if error.code == Code::ClosedEngine => images::remove(&self.paths, id)?,
                removed => removed?,
            }
        }
        for name in self.connections.names()? {
            self.connections.remove(&name)?;
        }
        Ok(())
    }

    fn delete_labs(self: &Arc<Self>, labs: Vec<Lab>) -> Result<()> {
        for lab in labs {
            // Those of an exam are in the same place, and only one thing is done in it at once.
            if self.is_reserved(&lab.place()) {
                self.wait();
            }
            let title = lab.content["scenario"]["title"].as_str().unwrap_or(&lab.id);
            self.operate("lab-delete", lab.place(), title.into(), {
                let lab = lab.clone();
                move |app, work| app.close_lab(&lab, work)
            })?;
        }
        self.wait();
        Ok(())
    }
}
