//! Turning the machines on and off, and what has to be done around it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{at_once, in_each};
use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::labs::guest::{Guest, is_by_console, is_forgetful, is_nested, is_unattended};
use crate::labs::lab::{Lab, Machine};
use crate::labs::provider::{Found, Power};
use crate::labs::{Silent, Work, seed, windows};

const STOP_LIMIT: Duration = Duration::from_secs(90);

/// Windows ends what it was installing before it stops, and cutting its power then would break it.
const WINDOWS_STOP_LIMIT: Duration = Duration::from_secs(15 * 60);

/// The same for one in which there may be nothing that listens to its button.
const BUTTON_LIMIT: Duration = Duration::from_secs(20);

/// How often the machines that nobody can enter yet are told again, before they open by themselves.
const HELD_AGAIN: Duration = Duration::from_secs(20);

/// How many times one of those is asked to stop. The first one, it could have just gone on.
const CONSOLE_TRIES: usize = 3;
pub(in crate::labs) const PAUSE: Duration = Duration::from_millis(500);

/// Does something each time that this passes, until the work ends.
fn repeating<T>(every: Duration, again: impl Fn() + Sync, work: impl FnOnce() -> T) -> T {
    let (end, ended) = mpsc::channel::<()>();
    thread::scope(|scope| {
        scope.spawn(|| {
            let ended = ended;
            while ended.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {
                again();
            }
        });
        let result = work();
        drop(end);
        result
    })
}

impl App {
    /// Opens the screen of a machine in the desktop of the learner.
    pub fn show_screen(&self, id: &str, machine: &str) -> Result<()> {
        let lab = self.lab(id)?;
        let machine = lab.machine(&json!(machine))?;
        let provider = self.provider_of(&lab)?;
        let is_over = lab.exam.is_some() && lab.current.is_none();
        if is_over || !windows::has_screen(&lab, machine, provider) {
            return Err(Error::new(Code::NotFound, &machine.id));
        }
        provider.show_screen(&machine.name)
    }

    /// Turns off and on a machine of which the learner only has the console, as its button would. It
    /// does not wait for it, because the learner wants to see how it starts.
    pub fn press_power(self: &Arc<Self>, id: &str, machine: &str) -> Result<()> {
        let lab = self.lab(id)?;
        self.refuse_idle(&lab)?;
        let is_empty = |known: &Machine| known.is_empty && known.id == machine;
        if !lab.consoles().contains(machine) && !lab.machines.iter().any(is_empty) {
            return Err(Error::new(Code::InvalidRequest, machine));
        }
        let machine = json!(machine);
        self.operate_lab("machine-restart", id, move |app, lab, work| {
            work.stage("restart");
            let name = &lab.machine(&machine)?.name;
            app.provider_of(lab)?.cut_power(name)?;
            app.start_machines(lab, work).map(drop)
        })
    }

    /// In an exam, the power is only of the learner in the task that is being done, and while there is
    /// time.
    pub(in crate::labs) fn refuse_idle(&self, lab: &Lab) -> Result<()> {
        if lab.exam.is_some() {
            let open = self.exam_of(lab)?;
            if lab.current.is_none() || !open.is_some_and(|(_, clock)| clock.is_running()) {
                return Err(Error::new(Code::ExamOpen, &lab.id));
            }
        }
        Ok(())
    }

    pub fn change_power(self: &Arc<Self>, id: &str, wanted: &str) -> Result<()> {
        self.refuse_idle(&self.lab(id)?)?;
        match wanted {
            "on" => self.operate_lab("lab-start", id, |app, lab, work| {
                app.settle_kept(lab, work)?;
                app.turn_on(lab, work)
            }),
            // What is in it is kept by each of its devices.
            "saved" if self.lab(id)?.is_simulator() => self.change_power(id, "off"),
            "saved" => self.operate_lab("lab-save", id, |app, lab, work| {
                work.stage("stop");
                app.save_machines(lab)
            }),
            "off" => self.operate_lab("lab-stop", id, |app, lab, work| {
                app.settle_kept(lab, work)?;
                app.turn_off(lab, work)
            }),
            "restart" => self.operate_lab("lab-restart", id, |app, lab, work| {
                app.settle_kept(lab, work)?;
                if !lab.consoles().is_empty() {
                    app.stop_machines(lab)?;
                    return app.turn_on(lab, work);
                }
                app.turn_on_anyway(lab, work)?;
                match app.save_devices(lab) {
                    // There is no other way out of one that does not answer.
                    Err(error) if [Code::Unreachable, Code::NoCml].contains(&error.code) => {
                        work.log(&error.to_string());
                    }
                    saved => saved?,
                }
                let silent = app.restart_machines(lab, work)?;
                app.renew_expiry(lab, |machine| !silent.contains_key(&machine.id))?;
                match silent.into_values().next() {
                    Some(error) => Err(error),
                    None => Ok(()),
                }
            }),
            other => Err(Error::new(Code::InvalidRequest, other)),
        }
    }

    pub(super) fn found(&self, lab: &Lab) -> Result<Vec<Found>> {
        Ok(self.provider_of(lab)?.list(&lab.prefix())?.machines)
    }

    pub(in crate::labs) fn machines_on(&self, lab: &Lab) -> Result<Vec<Machine>> {
        let found = self.found(lab)?;
        let is_on = |machine: &&Machine| {
            let is_it = |found: &Found| found.name == machine.name && found.power == Power::On;
            found.iter().any(is_it)
        };
        Ok(lab.systems().filter(is_on).cloned().collect())
    }

    /// Before the machines of an exam are frozen. When they go on, the clock is stopped until all of
    /// them are ready, and nobody can enter before. If the learner has broken what this needs, that is
    /// not a failure.
    pub(in crate::labs) fn hold_access(&self, lab: &Lab, machines: &[Machine]) -> Result<()> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        // In those with only their console there is nothing to hold, and they may not answer.
        let consoles = lab.consoles();
        let can_enter = |machine: &&Machine| !consoles.contains(&machine.id);
        in_each(machines.iter().filter(can_enter), |machine| {
            if seed::declared(lab, machine)["learner-access"] != false {
                let _ = Guest::new(provider, lab, machine, &folder).hold_access();
            }
            Ok(())
        })
    }

    /// Does something for which nobody can enter meanwhile in some machines of an exam. Each one opens by
    /// itself after a while, and a busy computer can take longer to freeze them.
    pub(in crate::labs) fn while_held<T>(
        &self,
        lab: &Lab,
        machines: &[Machine],
        work: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.hold_access(lab, machines)?;
        let again = || {
            let _ = self.hold_access(lab, machines);
        };
        repeating(HELD_AGAIN, again, work)
    }

    /// Lets the learner enter in the machines that go on in an exam. Those that were already on could
    /// be held, if the application was killed before they were ready. If the learner has broken what
    /// this needs, that is not a failure. Returns whether all of them have done it.
    pub(in crate::labs) fn give_access(&self, lab: &Lab, machines: &[Machine]) -> Result<bool> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        let consoles = lab.consoles();
        // Opening one that only has its console does not need its answer.
        let can_enter = |machine: &&Machine| {
            (!consoles.contains(&machine.id) || is_by_console(lab, machine))
                && seed::declared(lab, machine)["learner-access"] != false
        };
        let is_silent = AtomicBool::new(false);
        in_each(machines.iter().filter(can_enter), |machine| {
            if Guest::new(provider, lab, machine, &folder)
                .give_access()
                .is_err()
            {
                is_silent.store(true, Ordering::Relaxed);
            }
            Ok(())
        })?;
        Ok(!is_silent.into_inner())
    }

    /// Names of the machines that will start from nothing.
    pub(in crate::labs) fn off(&self, lab: &Lab) -> Result<Vec<String>> {
        self.those(lab, Power::Off)
    }

    fn those(&self, lab: &Lab, power: Power) -> Result<Vec<String>> {
        let found = self.found(lab)?.into_iter();
        let those = found.filter(|found| found.power == power);
        Ok(those.map(|found| found.name).collect())
    }

    /// The machines that stopped with what they have in their memory. In an environment that does not keep it,
    /// they are starting or stopping.
    fn frozen(&self, lab: &Lab) -> Result<Vec<String>> {
        match self.provider_of(lab)?.keeps_memory() {
            true => self.those(lab, Power::Moving),
            false => Ok(Vec::new()),
        }
    }

    /// Turns off the machines that only seem to be on.
    fn cut_lost(&self, lab: &Lab, work: &Work) -> Result<()> {
        let provider = self.provider_of(lab)?;
        for name in lab.names() {
            if provider.is_lost(name)? {
                work.log(&format!("{name}: no answer"));
                provider.cut_power(name)?;
            }
        }
        Ok(())
    }

    /// Turns on what is not, if the computer has room for it, and waits until it answers.
    pub(in crate::labs) fn turn_on(&self, lab: &mut Lab, work: &Work) -> Result<()> {
        self.check_budget(lab)?;
        // A previous version could have written it in another way.
        self.write_access(lab)?;
        // One that is still starting does not answer.
        self.wake_simulator(self.provider_of(lab)?, work)?;
        work.stage("start");
        self.cut_lost(lab, work)?;
        let off = self.off(lab)?;
        // The clock of one that goes on after being frozen is late, also where that of a saved one is not.
        let frozen = self.frozen(lab)?;
        let started = match self.start_machines(lab, work) {
            Ok(started) => started,
            Err(error) => {
                // Some of them could have started, and alone they are of no use.
                if let Err(left) = self.save_machines(lab) {
                    work.log(&left.to_string());
                }
                return Err(error);
            }
        };
        // The learner sees now what each one has.
        if !std::mem::take(&mut lab.lost).is_empty() {
            lab.save(&self.paths)?;
        }
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        // In an exam nobody works before it is ready, because the clock is stopped. If the learner has
        // broken what it needs, that is not a failure.
        let consoles = lab.consoles();
        let answers = |machine: &&Machine| !consoles.contains(&machine.id);
        let answering = || lab.systems().filter(answers);
        let is_held = |machine: &Machine| {
            lab.exam.is_some()
                && started.contains(&machine.name)
                && seed::declared(lab, machine)["learner-access"] != false
        };
        let ready = |name: &String| answering().any(|machine| machine.name == *name);
        let ready: Vec<_> = started.iter().filter(|name| ready(name)).cloned().collect();
        let held = Mutex::new(Vec::new());
        let hold = |machine: &Machine| {
            let _ = Guest::new(provider, lab, machine, &folder).hold_access();
        };
        let get_ready = || {
            // All at once: one that waited for its turn would be open meanwhile.
            in_each(answering(), |machine| {
                let guest = Guest::new(provider, lab, machine, &folder);
                guest.wait_on(work, off.contains(&machine.name))?;
                if is_held(machine) {
                    hold(machine);
                    held.lock().unwrap().push(machine.clone());
                }
                let is_late = !provider.keeps_clock() || frozen.contains(&machine.name);
                if is_late && started.contains(&machine.name) {
                    // What it does with the time also depends on what the learner has done with it.
                    let _ = guest.set_clock();
                }
                Ok(())
            })?;
            self.wait_links(lab, &ready, work)?;
            in_each(answering(), |machine| {
                if machine.internet.is_some() && !lab.offline && started.contains(&machine.name) {
                    // The learner may have changed its network. That is not a failure.
                    let _ = Guest::new(provider, lab, machine, &folder).wait_internet();
                }
                Ok(())
            })
        };
        // Each one opens by itself after a while, and the others can take longer.
        let hold_again = || {
            let held = held.lock().unwrap().clone();
            held.iter().for_each(hold);
        };
        let is_ready = repeating(HELD_AGAIN, hold_again, get_ready);
        let open: Vec<_> = match &is_ready {
            Ok(()) => lab.systems().cloned().collect(),
            // The others open by themselves, except those that only have their console.
            Err(error) if self.goes_on_without(lab, error) => {
                let mut open = held.into_inner().unwrap();
                let consoles = lab.systems().filter(|machine| is_by_console(lab, machine));
                open.extend(consoles.cloned());
                open
            }
            Err(_) => Vec::new(),
        };
        if lab.exam.is_some() {
            self.give_access(lab, &open)?;
        }
        is_ready?;
        let is_connected = !lab.offline;
        self.renew_expiry(lab, |machine| {
            ready.contains(&machine.name) || (is_connected && machine.internet.is_some())
        })
    }

    /// The same when nothing is lost without what the machines had in their memory, which cannot always be
    /// brought back: those of a point were kept some time ago.
    pub(in crate::labs) fn turn_on_anyway(&self, lab: &mut Lab, work: &Work) -> Result<()> {
        match self.turn_on(lab, work) {
            Err(error) if error.code == Code::LostMemory => {
                self.drop_memory(lab, &error, work)?;
                self.turn_on(lab, work)
            }
            result => result,
        }
    }

    /// The same without waiting for them. Returns the names of those that it turns on, and of those that
    /// were off.
    pub(in crate::labs) fn start_anyway(&self, lab: &Lab, work: &Work) -> Result<[Vec<String>; 2]> {
        self.wake_simulator(self.provider_of(lab)?, work)?;
        let off = self.off(lab)?;
        match self.start_machines(lab, work) {
            Err(error) if error.code == Code::LostMemory => {
                self.drop_memory(lab, &error, work)?;
                let off = self.off(lab)?;
                Ok([self.start_machines(lab, work)?, off])
            }
            started => Ok([started?, off]),
        }
    }

    /// Leaves off the machines that are still saved after a failure to turn them on. What they had in their
    /// memory is only of use with the same processor, which an update of the computer can change. Their
    /// disks are whole.
    fn drop_memory(&self, lab: &Lab, error: &Error, work: &Work) -> Result<()> {
        work.log(&error.to_string());
        let provider = self.provider_of(lab)?;
        let mut found = self.found(lab)?.into_iter();
        found.try_for_each(|found| {
            if found.power != Power::Saved {
                return Ok(());
            }
            work.log(&format!("{}: it starts from its disk", found.name));
            provider.cut_power(&found.name)
        })
    }

    /// An evaluation can be again as it was in a point, and with internet it is activated by itself some
    /// minutes after its first start.
    fn renew_expiry(&self, lab: &mut Lab, is_asked: impl Fn(&Machine) -> bool) -> Result<()> {
        let folder = lab.folder(&self.paths);
        let mut has_changed = false;
        for index in 0..lab.machines.len() {
            let machine = &lab.machines[index];
            if machine.expires.is_none() || !is_asked(machine) {
                continue;
            }
            let guest = Guest::new(self.provider_of(lab)?, lab, machine, &folder);
            // The learner may have broken what it needs.
            if let Ok(expires) = guest.expiry() {
                has_changed |= expires != machine.expires;
                lab.machines[index].expires = expires;
            }
        }
        match has_changed {
            true => lab.save(&self.paths),
            false => Ok(()),
        }
    }

    /// Waits until the network of the machines that have been turned on is steady, for the environments
    /// in which it takes a while.
    pub(in crate::labs) fn wait_links(
        &self,
        lab: &Lab,
        started: &[String],
        work: &Work,
    ) -> Result<()> {
        let provider = self.provider_of(lab)?;
        if !provider.drops_links() {
            return Ok(());
        }
        let folder = lab.folder(&self.paths);
        thread::scope(|scope| {
            let has_cards = |machine: &&Machine| {
                let cards = !machine.cards.is_empty() || machine.internet.is_some();
                cards && started.contains(&machine.name)
            };
            for machine in lab.systems().filter(has_cards) {
                let guest = Guest::new(provider, lab, machine, &folder);
                scope.spawn(move || {
                    // The learner may have broken what it needs. That is not a failure.
                    if let Err(error) = guest.wait_links() {
                        work.log(&error.to_string());
                    }
                });
            }
        });
        Ok(())
    }

    /// Turns on the machines to grade them. The learner can have broken one so that it does not start:
    /// that is a result, and not a failure. Returns those, and why.
    pub(in crate::labs) fn wake(&self, lab: &Lab, work: &Work) -> Result<Silent> {
        // Before grading, they have gone back to a point or were off.
        let [started, off] = self.start_anyway(lab, work)?;
        let folder = lab.folder(&self.paths);
        let consoles = lab.consoles();
        let provider = self.provider_of(lab)?;
        // Those that do not start would add up what is waited for each one.
        let waited = at_once(lab.systems(), |machine| {
            let guest = Guest::new(provider, lab, machine, &folder);
            let was_off = off.contains(&machine.name);
            let answered = match consoles.contains(&machine.id) {
                true => guest.wait_repaired(work, was_off),
                false => guest.wait_on(work, was_off),
            };
            (machine, answered)
        });
        let mut silent = Silent::new();
        for (machine, answered) in waited {
            match answered {
                Err(error) if error.code == Code::NoAnswer => {
                    silent.insert(machine.id.clone(), error);
                }
                result => result?,
            }
        }
        let answers = |name: &String| {
            lab.systems()
                .any(|one| one.name == *name && !silent.contains_key(&one.id))
        };
        let started: Vec<_> = started.into_iter().filter(answers).collect();
        self.wait_links(lab, &started, work)?;
        Ok(silent)
    }

    /// Turns on the machines, and all of them have to answer.
    pub(in crate::labs) fn wake_all(&self, lab: &Lab, work: &Work) -> Result<()> {
        work.stage("start");
        match self.wake(lab, work)?.into_values().next() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// Restarts all the machines at once. Returns those that do not answer afterwards, and why.
    pub(in crate::labs) fn restart_machines(&self, lab: &Lab, work: &Work) -> Result<Silent> {
        work.stage("restart");
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        // Hyper-V sometimes takes minutes to bring back a machine that restarts by itself, or never does
        // it. In a cloud, turning it off is slower and changes its address.
        let has_unknown = !lab.consoles().is_empty() || lab.systems().count() < lab.machines.len();
        if provider.first_start().is_some() || has_unknown {
            self.stop_machines(lab)?;
            return self.wake(lab, work);
        }
        let mut silent = Silent::new();
        let mut restarting = Vec::new();
        let launched = at_once(&lab.machines, |machine| {
            let guest = Guest::new(provider, lab, machine, &folder);
            let launched = guest.launch_restart();
            (machine, guest, launched)
        });
        for (machine, guest, launched) in launched {
            match launched {
                Ok(boot) => restarting.push((machine, guest, boot)),
                Err(error) if error.code == Code::NoAnswer => {
                    silent.insert(machine.id.clone(), error);
                }
                Err(error) => return Err(error),
            }
        }
        // What stops does not go on by itself, and each wait would only turn on its own machine.
        let off = self.off(lab)?;
        let own = restarting.iter().map(|(machine, ..)| machine.name.as_str());
        let own: Vec<_> = own.filter(|own| off.iter().any(|off| off == own)).collect();
        if !own.is_empty() {
            provider.start(&own, !lab.offline)?;
        }
        let waited = at_once(restarting, |(machine, guest, boot)| {
            (machine, guest.wait(work, Some(&boot)))
        });
        for (machine, answered) in waited {
            match answered {
                Err(error) if error.code == Code::NoAnswer => {
                    silent.insert(machine.id.clone(), error);
                }
                result => result?,
            }
        }
        Ok(silent)
    }

    /// Asks the system of each machine to stop, and cuts the power of the one that does not.
    pub(in crate::labs) fn turn_off(&self, lab: &mut Lab, work: &Work) -> Result<()> {
        let found = self.found(lab)?;
        // Without what is in its memory, a saved or frozen machine would lose what it had not written yet.
        let is_saved = found.iter().any(|machine| machine.power == Power::Saved);
        if is_saved || !self.frozen(lab)?.is_empty() {
            match self.turn_on(lab, work) {
                // Its power is cut, as with any other that does not stop by itself.
                Err(error) if error.code == Code::NoAnswer => work.log(&error.to_string()),
                // The learner knows that it can be lost, and there would be no other way out.
                Err(error) if [Code::LostMemory, Code::Hypervisor].contains(&error.code) => {
                    self.drop_memory(lab, &error, work)?;
                }
                result => result?,
            }
        }
        // They are on if it was saved with them.
        self.save_devices(lab)?;
        work.stage("stop");
        self.halt(lab)
    }

    /// Asks the systems of the machines to turn off, and waits until they are.
    pub(super) fn halt(&self, lab: &Lab) -> Result<()> {
        self.stop_machines(lab)?;
        self.provider_of(lab)?.rest(&lab.prefix())
    }

    pub(in crate::labs) fn stop_machines(&self, lab: &Lab) -> Result<()> {
        self.stop(lab, |_| true)
    }

    /// Turns off the machines whose memory cannot be kept, because of what they have inside. Returns
    /// whether there was any.
    pub(super) fn stop_nested(&self, lab: &Lab) -> Result<bool> {
        if self.provider_of(lab)?.keeps_nested() {
            return Ok(false);
        }
        let found = self.found(lab)?;
        let is_on = |machine: &Machine| {
            let is_it = |found: &Found| {
                found.name == machine.name && matches!(found.power, Power::On | Power::Moving)
            };
            is_nested(lab, machine) && found.iter().any(is_it)
        };
        let has_any = lab.machines.iter().any(is_on);
        if has_any {
            self.stop(lab, is_on)?;
        }
        Ok(has_any)
    }

    fn stop(&self, lab: &Lab, is_included: impl Fn(&Machine) -> bool) -> Result<()> {
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        let consoles = lab.consoles();
        let machines = lab.machines.iter();
        let machines: Vec<_> = machines.filter(|machine| is_included(machine)).collect();
        // The order does not end until a device is off, so they are not asked one after another.
        in_each(machines.iter().copied(), |machine| {
            if is_unattended(lab, machine) {
                let _ = provider.press_button(&machine.name);
                return Ok(());
            }
            let guest = Guest::new(provider, lab, machine, &folder);
            if !consoles.contains(&machine.id) {
                let _ = guest.launch_stop();
                return Ok(());
            }
            // One that does not answer is in the middle of its start, and nobody else would stop it.
            let mut tries = (0..CONSOLE_TRIES).map(|_| guest.launch_stop());
            match tries.any(|asked| asked.is_ok()) {
                true => Ok(()),
                false => provider.cut_power(&machine.name),
            }
        })?;
        let start = Instant::now();
        loop {
            let found = self.found(lab)?;
            let is_left = |found: &&Found| {
                found.power != Power::Off && machines.iter().any(|one| one.name == found.name)
            };
            let left: Vec<_> = found.iter().filter(is_left).collect();
            if left.is_empty() {
                return Ok(());
            }
            for found in left {
                let own = lab.systems().find(|machine| machine.name == found.name);
                let limit = match own {
                    Some(own) if windows::is(lab, own) => WINDOWS_STOP_LIMIT,
                    Some(_) => STOP_LIMIT,
                    None => BUTTON_LIMIT,
                };
                if start.elapsed() > limit {
                    provider.cut_power(&found.name)?;
                }
            }
            thread::sleep(PAUSE);
        }
    }

    /// Fails if there is a device that could not be kept, once the others are.
    pub(in crate::labs) fn save_machines(&self, lab: &Lab) -> Result<()> {
        let left = self.keep_machines(lab)?.into_iter().next();
        left.map_or(Ok(()), |(_, error)| Err(error))
    }

    /// Saves the machines that are on. It returns the devices that go on as they were, because what they
    /// have could not be kept.
    pub(super) fn keep_machines(&self, lab: &Lab) -> Result<Vec<(String, Error)>> {
        // It can also be saved with all that it has.
        let _ = self.shrink_machines(lab);
        self.stop_nested(lab)?;
        let found = self.found(lab)?;
        let is_on = |found: &&Found| matches!(found.power, Power::On | Power::Moving);
        let mut on: Vec<_> = found
            .iter()
            .filter(is_on)
            .map(|found| found.name.as_str())
            .collect();
        let provider = self.provider_of(lab)?;
        let folder = lab.folder(&self.paths);
        // What the learner of an exam has left in a task is already in a point.
        let is_kept = lab.exam.is_some() && lab.current.is_none();
        let (mut kept, mut left) = (Vec::new(), Vec::new());
        let forgetful = |machine: &&Machine| is_forgetful(provider, lab, machine);
        for machine in lab.machines.iter().filter(forgetful) {
            let Some(place) = on.iter().position(|name| *name == machine.name) else {
                continue;
            };
            let guest = Guest::new(provider, lab, machine, &folder);
            match guest.sync() {
                Err(error) if error.code != Code::Locked || !is_kept => {
                    on.remove(place);
                    left.push((machine.id.clone(), error));
                }
                _ => kept.push(guest),
            }
        }
        kept.iter().try_for_each(Guest::begin_saving)?;
        if !on.is_empty() {
            provider.save(&on)?;
        }
        // One that fails does not leave the others without what they had.
        let ended: Vec<_> = kept.iter().map(Guest::end_saving).collect();
        ended.into_iter().collect::<Result<()>>()?;
        Ok(left)
    }

    /// Saves a lab whose machines go off with the application, whatever happens. What could not be kept is
    /// told to the learner when they open it again.
    pub(super) fn keep_or_tell(&self, lab: &Lab) -> Result<()> {
        let left = match self.keep_machines(lab) {
            // Nobody knows how they are.
            Err(error) if [Code::Unreachable, Code::NoCml].contains(&error.code) => {
                let all = lab.machines.iter();
                all.map(|machine| (machine.id.clone(), error.clone()))
                    .collect()
            }
            left => left?,
        };
        let Some((_, first)) = left.first() else {
            return Ok(());
        };
        let views = left.iter().map(|(id, error)| {
            let mut view = error.view();
            view["facts"]["machines"] = json!([id]);
            view
        });
        let mut own = self.lab(&lab.id)?;
        own.lost = views.collect();
        own.save(&self.paths)?;
        Err(first.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn something_is_repeated_only_while_the_work_lasts() {
        let times = Mutex::new(0);
        let every = Duration::from_millis(20);
        let count = || *times.lock().unwrap() += 1;
        repeating(every, count, || {
            while *times.lock().unwrap() < 3 {
                thread::sleep(Duration::from_millis(1));
            }
        });
        let ended = *times.lock().unwrap();
        thread::sleep(every * 3);
        assert_eq!(*times.lock().unwrap(), ended);
        // It is not waited for when there is nothing left to do.
        let start = Instant::now();
        repeating(Duration::from_secs(60), count, || ());
        assert!(start.elapsed() < Duration::from_secs(30));
    }
}
