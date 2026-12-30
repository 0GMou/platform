//! What the computer has free, and how the labs share it. A machine never has less than its
//! certification declares. Above that, the ones that are on give up what they do not use when
//! another lab needs it.

use std::time::{Duration, Instant};
use std::{slice, thread};

use serde_json::{Value, json};

use super::cloud::{SETTLING, insist_for};
use super::guest::{Guest, is_nested};
use super::lab::{self, Lab, Machine, minimum};
use super::provider::{Found, Power, Provider};
use super::{Work, seed, windows};
use crate::app::App;
use crate::error::{Code, Error, Result};

/// What a machine that gives up memory keeps free, so that the next program that it opens fits.
const MARGIN_MIB: u64 = 64;
/// With less than this free, going back to a point later could need more than what there is: other
/// programs also take memory.
const TIGHT_MIB: i64 = 2048;
/// Part of the memory of this computer that is left free of what the machines could go without. The
/// other programs of the learner cannot take it back from them.
const COMFORT: u64 = 4;
/// How many times its least memory a machine can have, where its system sees it all from the start. It
/// uses one part in 64 to keep account of it, which here is a quarter of the least.
const ACCOUNTABLE: u64 = 16;
/// How long the memory that a machine gives up takes to be free, at most.
const RELEASE_LIMIT: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(200);

/// Fails if there is not enough of something, and says how much.
pub fn check(code: Code, needed: u64, free: u64) -> Result<()> {
    if needed <= free {
        return Ok(());
    }
    let error = Error::new(code, format!("{needed} > {free}"));
    Err(error.with(json!({ "needed": needed, "free": free })))
}

/// The environment whose own memory is what lacks, among the facts of an error.
pub const OWN: &str = "own";

/// The same with what an environment gives. If it is not this computer, it says which one it is.
pub fn check_in(provider: &dyn Provider, code: Code, needed: u64, free: u64) -> Result<()> {
    check(code, needed, free).map_err(|error| {
        let mut facts = error.facts.clone();
        if provider.is_remote() {
            facts["environment"] = json!(provider.name());
        }
        error.with(facts)
    })
}

/// What is left of an amount that could be negative with something more.
fn sum(amount: i64, more: u64) -> u64 {
    amount.saturating_add_unsigned(more).max(0) as u64
}

/// Whether the memory of a machine cannot change while it is on: one that has machines inside, or whose
/// system does not give it back.
fn is_fixed(provider: &dyn Provider, lab: &Lab, machine: &Machine) -> bool {
    is_nested(lab, machine) || (windows::is(lab, machine) && !provider.resizes_windows())
}

/// Shares an amount in proportion to the most that each one takes, without passing it.
pub fn split(amount: u64, limits: &[u64]) -> Vec<u64> {
    let total: u64 = limits.iter().sum();
    if amount >= total {
        return limits.to_vec();
    }
    let part = |limit: &u64| (u128::from(*limit) * u128::from(amount) / u128::from(total)) as u64;
    let mut parts: Vec<u64> = limits.iter().map(part).collect();
    let mut left = amount - parts.iter().sum::<u64>();
    for (part, limit) in parts.iter_mut().zip(limits) {
        let more = left.min(limit - *part);
        *part += more;
        left -= more;
    }
    parts
}

/// Hyper-V only admits even amounts, and no other environment minds.
pub fn even(memory_mib: u64) -> u64 {
    memory_mib.next_multiple_of(2)
}

/// A machine that is on and has more than it needs.
pub(super) struct Holder<'a> {
    provider: &'a dyn Provider,
    name: String,
    memory_mib: u64,
    spare: u64,
}

/// Least and most memory that a machine of a lab can have.
pub(super) fn limits(declared: &Value) -> (u64, u64) {
    // Without knowing what is installed in it, nobody could take from it what it does not use.
    let number = |name: &str| declared["memory-mib"][name].as_u64().unwrap_or(0);
    let least = even(number("minimum"));
    match declared["empty"] == true {
        true => (least, least),
        false => (least, even(number("ideal")).max(least)),
    }
}

/// The same, with no more than what the machine can have where it is.
pub(super) fn limits_in(provider: &dyn Provider, declared: &Value) -> Result<(u64, u64)> {
    let (least, most) = limits(declared);
    if !provider.shows_limit() {
        return Ok((least, most));
    }
    let whole = provider.whole_memory()? & !1;
    let most = most.min(whole).min(least * ACCOUNTABLE);
    Ok((least, most.max(least)))
}

impl App {
    /// What has to be left in this computer, apart from what the learner has said, before a machine has
    /// more than what it needs.
    fn comfort(&self, provider: &dyn Provider) -> Result<u64> {
        if provider.is_remote() {
            return Ok(0);
        }
        let reserve = self.settings()?["memory-reserve-mib"].as_u64();
        let comfort = provider.whole_memory()? / COMFORT;
        Ok(comfort.saturating_sub(reserve.unwrap_or(0)))
    }

    /// Memory for the labs. It is negative when the computer already has less than what has to be
    /// left for it. What a machine gives up covers that first.
    fn free_memory(&self, provider: &dyn Provider) -> Result<i64> {
        let free = provider.capacity(&self.paths.labs)?.memory_mib;
        let mut promised = 0;
        let labs = lab::all(&self.paths)?;
        for name in lab::environments(&labs) {
            if !self.environments.share_computer(name, provider.name()) {
                continue;
            }
            // One that does not answer has nothing on that is known.
            let provider = self.environments.get(name);
            let own = provider.and_then(|provider| provider.promised_memory());
            promised += own.unwrap_or(0);
        }
        let reserve = self.settings()?["memory-reserve-mib"].as_i64();
        let free = free as i64 - promised as i64 - reserve.unwrap_or(0);
        // What is left for the other programs and environments does not come out of this one.
        let own = provider.own_memory()?;
        Ok(own.map_or(free, |own| free.min(own as i64)))
    }

    /// Space that the labs that exist can still take, because it was promised to them.
    pub(super) fn promised_disk(&self, provider: &dyn Provider) -> Result<u64> {
        let labs = self.labs_beside(provider.name())?;
        let sizes = provider.sizes(Duration::ZERO)?;
        let left = labs.iter().map(|lab| {
            let used = match &sizes {
                Some(sizes) => lab.size_in(sizes),
                None => lab.size(&self.paths),
            };
            let used = used / (1024 * 1024);
            let (declared, images) = (&lab.content["lab"], &lab.content["images"]);
            let provider = self.provider_of(lab).ok();
            let promised = minimum(&self.paths, declared, images, provider);
            promised.disk_mib.saturating_sub(used)
        });
        Ok(left.sum())
    }

    /// Labs that take what they need from the same computer as an environment.
    pub(super) fn labs_beside(&self, environment: &str) -> Result<Vec<Lab>> {
        let mut labs = lab::all(&self.paths)?;
        labs.retain(|lab| {
            self.environments
                .share_computer(&lab.environment, environment)
        });
        Ok(labs)
    }

    /// What is free, and who can give up the rest. It fails if both together are not enough.
    fn find_memory(&self, provider: &dyn Provider, needed: u64) -> Result<(i64, Vec<Holder<'_>>)> {
        let free = self.free_memory(provider)?;
        let mut is_own_full = false;
        let holders = match needed as i64 > free {
            true => {
                let mut labs = self.labs_beside(provider.name())?;
                // What another environment gives up does not reach one whose own memory is full.
                is_own_full = provider.own_memory()?.is_some_and(|own| own < needed);
                if is_own_full {
                    labs.retain(|lab| lab.environment == provider.name());
                }
                self.holders(&labs)?
            }
            false => Vec::new(),
        };
        let spare: u64 = holders.iter().map(|holder| holder.spare).sum();
        let checked = check_in(provider, Code::NotEnoughMemory, needed, sum(free, spare));
        checked.map_err(|mut error| {
            if is_own_full {
                error.facts[OWN] = json!(provider.name());
            }
            error
        })?;
        Ok((free, holders))
    }

    /// Fails if some memory could not be got, without taking it from anyone yet.
    pub(super) fn check_memory(&self, provider: &dyn Provider, needed: u64) -> Result<()> {
        self.find_memory(provider, needed).map(drop)
    }

    /// The machines of some labs that could give up memory now.
    fn holders(&self, labs: &[Lab]) -> Result<Vec<Holder<'_>>> {
        // Without knowing what any of them has, it would seem that there is no room.
        let found = self.inventory(labs).answered(labs.len())?.machines;
        let mut holders = Vec::new();
        for lab in labs {
            let provider = self.provider_of(lab)?;
            let folder = lab.folder(&self.paths);
            for machine in &lab.machines {
                let declared = seed::declared(lab, machine);
                let is_it = |found: &&Found| found.name == machine.name;
                let Some(found) = found.iter().find(is_it) else {
                    continue;
                };
                let above = found.memory_mib.saturating_sub(limits(declared).0);
                // One that has machines inside cannot change while it is on.
                let is_fixed = is_fixed(provider, lab, machine);
                if above == 0 || is_fixed || found.power != Power::On {
                    continue;
                }
                // One that does not say what it uses keeps what it has.
                let unused = Guest::new(provider, lab, machine, &folder).unused_memory();
                let unused = unused.unwrap_or(0).saturating_sub(MARGIN_MIB);
                holders.push(Holder {
                    provider,
                    name: machine.name.clone(),
                    memory_mib: found.memory_mib,
                    spare: above.min(unused) & !1,
                });
            }
        }
        Ok(holders)
    }

    /// Turns on a machine that is not of any lab, with the memory that it needs.
    pub(super) fn start_alone(
        &self,
        provider: &dyn Provider,
        machine: &str,
        memory_mib: u64,
        work: &Work,
    ) -> Result<()> {
        let _turn = self
            .room
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        self.make_room(provider, memory_mib, work)?;
        provider.start(&[machine], false)
    }

    /// Gets some memory, from the machines that have too much if needed. Returns what is left.
    fn make_room(&self, provider: &dyn Provider, needed: u64, work: &Work) -> Result<u64> {
        let (free, holders) = self.find_memory(provider, needed)?;
        let left = free - needed as i64;
        if left >= 0 {
            return Ok(left as u64);
        }
        // Each part can be rounded up.
        let missing = left.unsigned_abs() + 2 * holders.len() as u64;
        let spare: Vec<u64> = holders.iter().map(|holder| holder.spare).collect();
        for (holder, part) in holders.iter().zip(split(missing, &spare)) {
            let memory = holder.memory_mib - (even(part)).min(holder.spare);
            work.log(&format!(
                "{}: {} → {memory} MiB",
                holder.name, holder.memory_mib
            ));
            if let Err(error) = holder.provider.resize(&holder.name, memory) {
                work.log(&error.to_string());
            }
        }
        let start = Instant::now();
        loop {
            let free = sum(self.free_memory(provider)?, 0);
            if needed <= free || start.elapsed() > RELEASE_LIMIT {
                return check_in(provider, Code::NotEnoughMemory, needed, free)
                    .map(|()| free - needed);
            }
            thread::sleep(PAUSE);
        }
    }

    /// Takes from the machines of a lab what they do not use. A saved machine only goes on with the
    /// memory that it had, so with less it is easier that it fits.
    pub(super) fn shrink_machines(&self, lab: &Lab) -> Result<()> {
        let _turn = self
            .room
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        for holder in self.holders(slice::from_ref(lab))? {
            let memory = holder.memory_mib - holder.spare;
            holder.provider.resize(&holder.name, memory)?;
        }
        Ok(())
    }

    /// Before a point is made, takes from the machines what they do not use, if there is little left. They
    /// go back to it with the memory that they had then. Returns whoever has given something up.
    pub(super) fn tighten(&self, lab: &Lab) -> Result<Vec<Holder<'_>>> {
        let _turn = self
            .room
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        if self.free_memory(self.provider_of(lab)?)? >= TIGHT_MIB {
            return Ok(Vec::new());
        }
        let mut holders = self.holders(slice::from_ref(lab))?;
        holders.retain(|holder| {
            let memory = holder.memory_mib - holder.spare;
            holder.spare > 0 && holder.provider.resize(&holder.name, memory).is_ok()
        });
        Ok(holders)
    }

    /// Gives them back what they had, or what is left of it.
    pub(super) fn loosen(&self, lab: &Lab, holders: &[Holder<'_>]) -> Result<()> {
        if holders.is_empty() {
            return Ok(());
        }
        let _turn = self
            .room
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let free = sum(self.free_memory(self.provider_of(lab)?)?, 0);
        let spare: Vec<u64> = holders.iter().map(|holder| holder.spare).collect();
        for (holder, part) in holders.iter().zip(split(free, &spare)) {
            let memory = holder.memory_mib - holder.spare + (part & !1);
            holder.provider.resize(&holder.name, memory)?;
        }
        Ok(())
    }

    /// Every machine of a lab. A cloud may not show for a moment one that it has just made.
    fn machines_of(&self, provider: &dyn Provider, lab: &Lab) -> Result<Vec<Found>> {
        let look = || {
            let found = provider.list(&lab.prefix())?.machines;
            let is_shown = |name: &&str| found.iter().any(|found| found.name == *name);
            match lab.names().into_iter().find(|name| !is_shown(name)) {
                Some(name) => Err(Error::new(Code::MissingMachine, name)),
                None => Ok(found),
            }
        };
        let patience = provider.lease().map_or(Duration::ZERO, |_| SETTLING);
        insist_for(patience, look, |error| error.code == Code::MissingMachine)
    }

    /// Turns on the machines of a lab that are not, each one with the memory that it can have now.
    /// Returns their names.
    pub(super) fn start_machines(&self, lab: &Lab, work: &Work) -> Result<Vec<String>> {
        let provider = self.provider_of(lab)?;
        self.wake_simulator(provider, work)?;
        // Two labs that start at the same time do not count on the same memory.
        let _turn = self
            .room
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let found = self.machines_of(provider, lab)?;
        let mut starting = Vec::new();
        for machine in &lab.machines {
            let found = found.iter().find(|found| found.name == machine.name);
            let found = found.ok_or(Code::MissingMachine)?;
            let declared = seed::declared(lab, machine);
            let (least, most) = match is_fixed(provider, lab, machine) && !found.points.is_empty() {
                true => (found.memory_mib, found.memory_mib),
                false => limits_in(provider, declared)?,
            };
            let needed = match found.power {
                Power::On => continue,
                Power::Off => least,
                Power::Saved => found.memory_mib,
                // It is frozen, and still has its memory.
                Power::Moving => 0,
            };
            starting.push((found, machine, needed, most));
        }
        if starting.is_empty() {
            return Ok(Vec::new());
        }
        let needed = starting.iter().map(|(_, _, needed, _)| needed).sum();
        let spare = self.make_room(provider, needed, work)?;
        let spare = spare.saturating_sub(self.comfort(provider)?);
        let wanted = starting
            .iter()
            .map(|(found, _, needed, most)| match found.power {
                Power::Moving => 0,
                _ => most.saturating_sub(*needed),
            });
        let extra = split(spare, &wanted.collect::<Vec<_>>());
        let targets = starting.iter().zip(&extra);
        for ((found, _, needed, _), extra) in targets.clone() {
            let memory = (needed + extra) & !1;
            if found.power == Power::Off && memory != found.memory_mib {
                provider.resize(&found.name, memory)?;
            }
        }
        let names: Vec<&str> = lab.names();
        let is_starting = |name: &&str| starting.iter().any(|(found, ..)| found.name == **name);
        let names: Vec<&str> = names.into_iter().filter(is_starting).collect();
        for name in &names {
            work.log(name);
        }
        provider.start(&names, !lab.offline)?;
        for ((found, machine, needed, _), extra) in targets {
            let is_fixed = is_fixed(provider, lab, machine);
            if found.power == Power::Saved && *extra > 1 && !is_fixed {
                // It works the same without what is left over.
                if let Err(error) = provider.resize(&found.name, (needed + extra) & !1) {
                    work.log(&error.to_string());
                }
            }
        }
        Ok(names.into_iter().map(str::to_string).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amount_is_shared_in_proportion() {
        assert_eq!(split(300, &[100, 500]), [50, 250]);
        assert_eq!(split(900, &[100, 500]), [100, 500]);
        assert_eq!(split(0, &[100, 500]), [0, 0]);
        assert_eq!(split(5, &[]), [0; 0]);
        for amount in 0..=31 {
            let parts = split(amount, &[7, 0, 13, 11]);
            assert_eq!(parts.iter().sum::<u64>(), amount);
            assert!(
                parts
                    .iter()
                    .zip([7, 0, 13, 11])
                    .all(|(part, limit)| *part <= limit)
            );
        }
    }
}
