//! Leaves nothing of the application on this computer, on the servers nor in the accounts of the
//! learner, before it is uninstalled.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use super::actions::PAUSE;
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
        self.wait_for_all();
        let (homes, labs) = lab::all(&self.paths)?
            .into_iter()
            .partition::<Vec<_>, _>(Lab::is_simulator);
        self.delete_labs(labs)?;
        // The devices of the others were in it.
        self.delete_labs(homes)?;
        if let Some(left) = lab::all(&self.paths)?.first() {
            return Err(Error::new(Code::LabsExist, &left.id));
        }
        for image in images::list_ready(&self.paths)? {
            self.remove_image(image["id"].as_str().unwrap_or_default())?;
        }
        for name in self.connections.names() {
            self.connections.remove(&name)?;
        }
        Ok(())
    }

    fn delete_labs(self: &Arc<Self>, labs: Vec<Lab>) -> Result<()> {
        for lab in labs {
            let title = lab.content["title"].as_str().unwrap_or(&lab.id);
            self.operate("lab-delete", lab.place(), title.into(), {
                let lab = lab.clone();
                move |app, work| app.close_lab(&lab, work)
            })?;
        }
        self.wait_for_all();
        Ok(())
    }

    fn wait_for_all(&self) {
        while self.is_busy() {
            thread::sleep(PAUSE);
        }
    }
}
