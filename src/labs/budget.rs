//! What the paid labs have cost this month, more or less, and the most that the learner wants to spend.
//! The cloud says it hours later, so here it is counted from the prices with which each lab was made.
//! What is made in the account by hand has no known price, and is not here.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use signatures::moment;

use super::cloud::LEASE;
use super::lab::{self, Lab};
use super::provider::{Cost, Power};
use crate::app::App;
use crate::error::{Code, Error, Result};
use crate::paths::{now, read, write_whole};

const RECORD: &str = "spent.json";
/// The setting with the limit, in dollars a month. Zero is none.
const LIMIT: &str = "cloud-limit";
/// What the learner is told, by its name in the texts of the interface.
const NEAR: &str = "cloud-near";
const REACHED: &str = "cloud-reached";
/// Part of the limit from which the learner is told.
const WARNING: f64 = 0.8;
/// Hours of a month, with which the cloud turns its prices.
const HOURS: f64 = 730.0;
const DAY: i64 = 24 * 60 * 60;

/// What has been counted in a month.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Spent {
    /// As `202612`.
    month: String,
    amount: f64,
    /// Until when each lab has been counted, and whether it was on.
    labs: BTreeMap<String, (i64, bool)>,
}

/// When the month of a moment began.
fn month_start(now: i64) -> i64 {
    let day: i64 = moment::stamp(now)[6..8].parse().unwrap_or(1);
    now - now.rem_euclid(DAY) - (day - 1) * DAY
}

/// What a lab has cost this month, from the last time that it was counted. If nobody was looking, the
/// machines that were on have turned themselves off since then.
fn cost_of(cost: &Cost, was_on: bool, since: i64, now: i64) -> f64 {
    let lease = if was_on { LEASE.as_secs() as i64 } else { 0 };
    let stop = now.min(since + lease);
    let start = since.max(month_start(now));
    let hours = |from: i64, to: i64| (to - from).max(0) as f64 / 3600.0;
    hours(start, stop) * cost.on_hour + hours(start.max(stop), now) * cost.off_month / HOURS
}

impl Spent {
    /// Counts some labs until `now`, each one with its price, when it was made and whether it is on. If
    /// that is not known, it is as it was.
    fn count<'a>(
        &mut self,
        labs: impl IntoIterator<Item = (&'a str, &'a Cost, i64, Option<bool>)>,
        now: i64,
    ) {
        let month = moment::stamp(now)[..6].to_string();
        if self.month != month {
            self.amount = 0.0;
            self.month = month;
        }
        let mut counted = BTreeMap::new();
        for (id, cost, created, is_on) in labs {
            let (since, was_on) = *self.labs.get(id).unwrap_or(&(created, true));
            self.amount += cost_of(cost, was_on, since, now);
            counted.insert(id.to_string(), (now, is_on.unwrap_or(was_on)));
        }
        self.labs = counted;
    }
}

impl App {
    fn spent_file(&self) -> PathBuf {
        self.paths.data.join(RECORD)
    }

    /// It fails if it cannot be read, which is not the same as having spent nothing: the limit would be of no use.
    fn spent(&self) -> Result<Spent> {
        match read(&self.spent_file()) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Spent::default()),
            content => Ok(serde_json::from_slice(&content?).unwrap_or_default()),
        }
    }

    fn limit(&self) -> Result<Option<f64>> {
        let limit = self.settings()?[LIMIT].as_f64();
        Ok(limit.filter(|limit| *limit > 0.0))
    }

    /// What is known of this month, for whoever looks at the account.
    pub(super) fn budget(&self) -> Result<Value> {
        let spent = self.spent()?;
        let is_now = moment::stamp(now()).starts_with(&spent.month) && !spent.month.is_empty();
        let amount = if is_now { spent.amount } else { 0.0 };
        Ok(json!({ "amount": amount, "limit": self.limit()? }))
    }

    /// Fails if a paid lab would be turned on or made once the limit has been reached. A mock exam that
    /// has begun can be finished, because its clock does not wait.
    pub(super) fn check_budget(&self, lab: &Lab) -> Result<()> {
        if !self.is_paid(lab) || (lab.exam.is_some() && lab.complete) {
            return Ok(());
        }
        let budget = self.budget()?;
        match (budget["amount"].as_f64(), budget["limit"].as_f64()) {
            (Some(amount), Some(limit)) if amount >= limit => {
                Err(Error::new(Code::SpendingLimit, format!("{amount:.2} USD")))
            }
            _ => Ok(()),
        }
    }

    /// Counts what the paid labs have cost since the last time. Once it is the limit, it turns them off.
    pub fn count_spending(self: &Arc<Self>) -> Result<()> {
        let (labs, unread) = lab::look(&self.paths)?;
        let paid: Vec<_> = labs.iter().filter(|lab| lab.cost.is_some()).collect();
        let mut spent = self.spent()?;
        if paid.is_empty() && spent.month.is_empty() {
            return Ok(());
        }
        let is_on = |lab: &Lab| {
            let found = self.provider_of(lab).ok()?.list(&lab.prefix()).ok()?;
            let mut machines = found.machines.iter();
            Some(machines.any(|machine| machine.power != Power::Off))
        };
        let known: Vec<_> = paid.iter().map(|lab| (*lab, is_on(lab))).collect();
        let counted = known.iter().filter_map(|(lab, is_on)| {
            Some((lab.id.as_str(), lab.cost.as_ref()?, lab.created, *is_on))
        });
        let before = spent.labs.clone();
        spent.count(counted, now());
        if unread.is_some() {
            // One that cannot be read now goes on from its last time, and not from when it was made.
            for (id, last) in before {
                spent.labs.entry(id).or_insert(last);
            }
        }
        write_whole(&self.spent_file(), json!(spent).to_string().as_bytes())?;
        self.tell_budget()?;
        for (lab, is_on) in known {
            let is_over = |error: Error| error.code == Code::SpendingLimit;
            if is_on != Some(false) && self.check_budget(lab).is_err_and(is_over) {
                // One that is busy is turned off the next time.
                let _ = self.change_power(&lab.id, "saved");
            }
        }
        Ok(())
    }

    /// Tells the learner how near the limit is.
    pub(crate) fn tell_budget(&self) -> Result<()> {
        let budget = self.budget()?;
        let amount = budget["amount"].as_f64().unwrap_or(0.0);
        let part = budget["limit"].as_f64().map_or(0.0, |limit| amount / limit);
        self.warn(NEAR, (WARNING..1.0).contains(&part));
        self.warn(REACHED, part >= 1.0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;
    /// The 27th of December of 2026, at noon.
    const NOON: i64 = 1_798_372_800;

    #[test]
    fn each_lab_is_counted_as_it_was() {
        let cost = Cost {
            on_hour: 0.02,
            off_month: 7.3,
            copy_month: 0.05,
        };
        let mut spent = Spent::default();
        let is_near = |spent: &Spent, wanted: f64| {
            assert!((spent.amount - wanted).abs() < 1e-9, "{spent:?}");
        };
        // From when it was made, although it was not looked at yet.
        spent.count([("a", &cost, NOON - 60, Some(true))], NOON);
        is_near(&spent, 0.02 / 60.0);
        spent.amount = 0.0;
        spent.count([("a", &cost, NOON, Some(false))], NOON + 60);
        is_near(&spent, 0.02 / 60.0);
        // Off, only its disk. What the cloud does not say is as it was.
        spent.amount = 0.0;
        spent.count([("a", &cost, NOON, None)], NOON + 60 + HOUR);
        is_near(&spent, 0.01);
        // With the application closed, the machines turn themselves off after a while.
        spent.labs.insert("a".into(), (NOON, true));
        spent.amount = 0.0;
        spent.count([("a", &cost, NOON, Some(false))], NOON + 2 * HOUR);
        is_near(&spent, 0.5 * 0.02 + 1.5 * 0.01);
        // What is deleted stays counted, until the next month.
        spent.count([], NOON + 3 * HOUR);
        assert!(spent.labs.is_empty());
        is_near(&spent, 0.025);
        // Of what nobody counted, only what is of the new month.
        spent.labs.insert("a".into(), (NOON, false));
        let january = NOON + 4 * 24 * HOUR + 12 * HOUR;
        spent.count([("a", &cost, NOON, None)], january + 3 * HOUR);
        assert_eq!(spent.month, "202701");
        is_near(&spent, 0.03);
        spent.labs.insert("a".into(), (january - HOUR / 4, true));
        spent.month.clear();
        spent.count([("a", &cost, NOON, None)], january + HOUR);
        is_near(&spent, 0.25 * 0.02 + 0.75 * 0.01);
    }
}
