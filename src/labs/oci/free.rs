//! What Oracle gives for free to each account, whatever it pays for. Nothing is made or turned on here
//! that does not fit in it, counting everything else that the account has: the rest would be charged.
//! <https://docs.oracle.com/en-us/iaas/Content/FreeTier/resourceref.htm>

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Cloud, hold};
use crate::aws::signature::stamp;
use crate::error::{Code, Error, Result};
use crate::labs::provider::Needs;
use crate::oci::LIMITS;
use crate::paths::now;

/// In the main region of the account, all of its machines and disks together.
pub const ALL: Amount = Amount {
    processors: 2,
    memory_gib: 12,
    disk_gib: 200,
    copies: 5,
};
/// Nor does it make a smaller disk.
const LEAST_DISK_GIB: u64 = 50;
/// Cards of a machine with one processor or two, without the one by which it is entered.
const CARDS: u64 = 1;
/// Time that what has just been made can take to be counted by the cloud.
const SETTLING: Duration = Duration::from_secs(10 * 60);
const PAUSE: Duration = Duration::from_secs(3);

/// Something that is taken from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Amount {
    /// Also those that are off: the cloud goes on counting them.
    pub processors: u64,
    pub memory_gib: u64,
    pub disk_gib: u64,
    pub copies: u64,
}

impl Amount {
    fn each(self) -> [(&'static str, u64); 4] {
        [
            ("processors", self.processors),
            ("memory", self.memory_gib),
            ("disk", self.disk_gib),
            ("copies", self.copies),
        ]
    }

    fn join(self, other: Amount, how: fn(u64, u64) -> u64) -> Amount {
        Amount {
            processors: how(self.processors, other.processors),
            memory_gib: how(self.memory_gib, other.memory_gib),
            disk_gib: how(self.disk_gib, other.disk_gib),
            copies: how(self.copies, other.copies),
        }
    }

    pub fn plus(self, other: Amount) -> Amount {
        self.join(other, u64::saturating_add)
    }

    pub fn minus(self, other: Amount) -> Amount {
        self.join(other, u64::saturating_sub)
    }
}

/// Processors and memory of a machine, with the units that the cloud admits.
pub fn size(processors: u64, memory_mib: u64) -> (u64, u64) {
    let processors = processors.max(1);
    (processors, memory_mib.div_ceil(1024).max(processors))
}

pub fn disk(gib: u64) -> u64 {
    gib.max(LEAST_DISK_GIB)
}

/// What some machines take.
pub fn of(machines: &[Needs]) -> Amount {
    let each = machines.iter().map(|needs| {
        let (processors, memory_gib) = size(needs.processors, needs.memory_mib);
        let extra = needs.extra_disks_gib.iter().map(|size| disk(*size));
        Amount {
            processors,
            memory_gib,
            disk_gib: disk(needs.disk_gib) + extra.sum::<u64>(),
            copies: 0,
        }
    });
    each.fold(Amount::default(), Amount::plus)
}

/// What some machines take, with the room that they need to go back to a point: each first disk is made
/// before deleting the old one, when the others have already been deleted.
pub fn with_spare(machines: &[Needs]) -> Amount {
    let first = machines.iter().map(|needs| disk(needs.disk_gib)).max();
    let extra = machines.iter().flat_map(|needs| &needs.extra_disks_gib);
    let extra: u64 = extra.map(|size| disk(*size)).sum();
    let spare = Amount {
        disk_gib: first.unwrap_or(0).saturating_sub(extra),
        ..Amount::default()
    };
    of(machines).plus(spare)
}

/// Whether some machines would fit if there was nothing else.
pub fn admits(machines: &[Needs]) -> bool {
    machines.iter().all(|needs| needs.cards <= CARDS)
        && check(Amount::default(), with_spare(machines)).is_ok()
}

/// Fails if something does not fit with what there already is, and says what.
pub fn check(used: Amount, asked: Amount) -> Result<()> {
    let each = ALL.each().into_iter().zip(used.each()).zip(asked.each());
    for (((what, all), (_, used)), (_, asked)) in each {
        let free = all.saturating_sub(used);
        // Whatever the account already has beyond it is not touched.
        if asked > 0 && asked > free {
            let facts = json!({ "what": what, "needed": asked, "free": free, "all": all });
            return Err(
                Error::new(Code::FreeLimit, format!("{what}: {asked} > {free}")).with(facts),
            );
        }
    }
    Ok(())
}

/// What the rest of the account takes, as far as it is known. The cloud only says how much the whole
/// account has, and not of whom it is, nor at once.
#[derive(Default)]
pub struct Others(Mutex<Option<Amount>>);

impl Others {
    /// What others had until now, and the most that they can have. `own` is what the labs have, `settled`
    /// the part that they already had a while ago, and `everything` what the cloud says that there is.
    fn of(&self, own: Amount, settled: Amount, everything: Amount) -> (Amount, Amount) {
        let mut known = hold(&self.0);
        // What the labs have just deleted can still be in it, so it can be too much.
        let now = everything.minus(own);
        let before = match *known {
            // What they have just made may not be in it, unless there is nothing like that.
            Some(before) if settled == own => before.join(now, u64::min),
            Some(before) => before,
            None => everything.minus(settled),
        };
        *known = Some(before);
        (before, before.join(now, u64::max))
    }

    /// Fails if something else does not fit with everything that there is. `look` says what the labs
    /// have, the part of it that is settled and the part that is not in `asked`, and what the cloud says.
    pub fn check(
        &self,
        asked: Amount,
        patience: Duration,
        look: impl Fn() -> Result<[Amount; 4]>,
    ) -> Result<()> {
        let start = Instant::now();
        loop {
            let [own, settled, rest, everything] = look()?;
            let (before, most) = self.of(own, settled, everything);
            let result = check(most.plus(rest), asked);
            // Someone else has just taken it, or the cloud still counts what the labs have deleted.
            if result.is_ok() || check(before.plus(rest), asked).is_err() {
                return result;
            }
            if start.elapsed() > patience {
                *hold(&self.0) = Some(most);
                return result;
            }
            thread::sleep(PAUSE);
        }
    }
}

/// Whether something was made long enough ago for the cloud to count it.
pub fn is_settled(one: &Value) -> bool {
    let made = one["timeCreated"].as_str().unwrap_or("9");
    let made: String = made.chars().filter(|c| !"-:".contains(*c)).collect();
    // Both begin with the same digits, from the year to the second.
    let limit = stamp(now() - SETTLING.as_secs() as i64);
    made.get(..15).is_some_and(|made| made < &limit[..15])
}

/// Whether each limit of the cloud is of each part of the region, or of all of it.
pub type Limits = Mutex<BTreeMap<String, bool>>;

/// How the cloud limits each thing that is free: its service, how a quota calls it, and its names there.
/// The machines have two: in each part of the region and in all of it. If any of them does not admit one,
/// it is not made.
const LIMITED: [(&str, &str, &[&str]); 4] = [
    (
        "compute",
        "compute-core",
        &["standard-a1-core-count", "standard-a1-core-regional-count"],
    ),
    (
        "compute",
        "compute-memory",
        &[
            "standard-a1-memory-count",
            "standard-a1-memory-regional-count",
        ],
    ),
    ("block-storage", "block-storage", &["total-storage-gb"]),
    ("block-storage", "block-storage", &["backup-count"]),
];

/// What the whole account has in its main region. Those that are off are also here.
pub fn everything(cloud: &Cloud) -> Result<Amount> {
    let used = |(service, _, names): (&str, &str, &[&str])| -> Result<u64> {
        let mut most = 0;
        for name in names {
            let each = availability(cloud, service, name, &cloud.account)?;
            let used = each.iter().map(|part| part["used"].as_u64());
            // Without knowing it, nothing could be said to be free.
            let used = used.sum::<Option<u64>>();
            let unknown = || Error::new(Code::Cloud, format!("{service}: {name}"));
            // A machine can be in both of them, so they are not added.
            most = most.max(used.ok_or_else(unknown)?);
        }
        Ok(most)
    };
    let [processors, memory, disk, copies] = LIMITED;
    Ok(Amount {
        processors: used(processors)?,
        memory_gib: used(memory)?,
        disk_gib: used(disk)?,
        copies: used(copies)?,
    })
}

/// What makes Oracle itself refuse to a part of the account whatever is not free. The last one that says
/// something of a thing wins.
pub fn quotas(place: &str) -> Vec<String> {
    let none = ["compute-core", "compute-memory"];
    let none = none.map(|family| format!("zero {family} quotas in compartment {place}"));
    let mut all = Vec::from(none);
    for ((_, family, names), (_, most)) in LIMITED.into_iter().zip(ALL.each()) {
        let set = |name| format!("set {family} quota {name} to {most} in compartment {place}");
        all.extend(names.iter().map(set));
    }
    all
}

/// Fails unless Oracle itself refuses to the labs whatever is not free, and nothing else. The learner can
/// have changed the quotas, or have those of another version.
pub fn check_quotas(cloud: &Cloud) -> Result<()> {
    for ((service, _, names), (_, most)) in LIMITED.into_iter().zip(ALL.each()) {
        for name in names {
            for part in availability(cloud, service, name, &cloud.place)? {
                // It is only there when there is a quota.
                let quota = part["effectiveQuotaValue"].as_f64();
                if quota.is_none_or(|quota| quota < 1.0 || quota > most as f64) {
                    let found = quota.map_or("-".into(), |quota| quota.to_string());
                    return Err(Error::new(Code::NoQuota, format!("{name}: {found}")));
                }
            }
        }
    }
    Ok(())
}

/// What there is of something in a part of the account, in each part of the region if it is counted so.
fn availability(cloud: &Cloud, service: &str, name: &str, place: &str) -> Result<Vec<Value>> {
    let known = hold(&cloud.limits).get(name).copied();
    let is_of_each = match known {
        Some(known) => known,
        None => {
            let account = ("compartmentId", cloud.account.as_str());
            let fields = [account, ("serviceName", service), ("name", name)];
            let found = cloud.oci.all(LIMITS, "/limitDefinitions", &fields)?;
            let found = found.iter().find(|one| one["name"] == name);
            let unknown = || Error::new(Code::Cloud, format!("{service}: {name}"));
            let is_of_each = found.ok_or_else(unknown)?["scopeType"] == "AD";
            hold(&cloud.limits).insert(name.into(), is_of_each);
            is_of_each
        }
    };
    let path = format!("/services/{service}/limits/{name}/resourceAvailability");
    let ask = |domain: Option<&String>| {
        let mut fields = vec![("compartmentId", place)];
        fields.extend(domain.map(|domain| ("availabilityDomain", domain.as_str())));
        cloud.oci.get(LIMITS, &path, &fields)
    };
    match is_of_each {
        true => cloud
            .domains()?
            .iter()
            .map(|domain| ask(Some(domain)))
            .collect(),
        false => Ok(vec![ask(None)?]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn needs(processors: u64, memory_mib: u64, cards: u64, extra: &[u64]) -> Needs<'static> {
        Needs {
            image: "",
            memory_mib,
            processors,
            cards,
            disk_gib: 8,
            extra_disks_gib: extra.to_vec(),
        }
    }

    #[test]
    fn only_what_is_free_is_admitted() {
        assert!(admits(&[
            needs(1, 512, 1, &[1]),
            needs(1, 11 * 1024, 1, &[])
        ]));
        assert!(admits(&[needs(2, 12 * 1024, 1, &[])]));
        // Three processors, too much memory, too much disk and too many cards.
        assert!(!admits(&[needs(1, 512, 1, &[]), needs(2, 512, 1, &[])]));
        assert!(!admits(&[
            needs(1, 6 * 1024 + 1, 1, &[]),
            needs(1, 6 * 1024, 1, &[])
        ]));
        assert!(!admits(&[needs(1, 512, 1, &[1, 1, 1, 1])]));
        assert!(!admits(&[needs(1, 512, 2, &[])]));
        // One that fits, and could not go back to a point.
        let alone = Needs {
            disk_gib: 101,
            ..needs(1, 512, 1, &[])
        };
        assert!(check(Amount::default(), of(std::slice::from_ref(&alone))).is_ok());
        assert!(!admits(&[alone]));
        // A machine does not have less than one processor nor than a GiB.
        assert_eq!(size(0, 100), (1, 1));
        assert_eq!(size(2, 1024), (2, 2));
    }

    #[test]
    fn what_the_account_already_has_counts() {
        let one = of(&[needs(1, 512, 1, &[])]);
        let own = Amount {
            processors: 1,
            memory_gib: 6,
            disk_gib: 150,
            copies: 0,
        };
        check(own, one).unwrap();
        let error = check(own, of(&[needs(2, 512, 1, &[])])).unwrap_err();
        assert_eq!(error.code, Code::FreeLimit);
        assert_eq!(error.facts["what"], "processors");
        assert_eq!(
            (error.facts["needed"].as_u64(), error.facts["free"].as_u64()),
            (Some(2), Some(1))
        );
        let error = check(own, of(&[needs(1, 512, 1, &[1])])).unwrap_err();
        assert_eq!(error.facts["what"], "disk");
        // Someone who already pays for more can still make a point.
        let paid = Amount {
            processors: 8,
            ..own
        };
        let copies = Amount {
            copies: 5,
            ..Amount::default()
        };
        check(paid, copies).unwrap();
        assert!(check(paid, one).is_err());
    }

    #[test]
    fn what_is_not_sure_is_of_others() {
        let some = |processors| Amount {
            processors,
            ..Amount::default()
        };
        let others = Others::default();
        let of = |own, settled, everything| {
            let (before, most) = others.of(some(own), some(settled), some(everything));
            (before.processors, most.processors)
        };
        // The account has one of someone else, and the labs begin with nothing.
        assert_eq!(of(0, 0, 1), (1, 1));
        // They have just made one: neither when it is not counted yet nor afterwards does it change.
        assert_eq!(of(1, 0, 1), (1, 1));
        assert_eq!(of(1, 0, 2), (1, 1));
        // The one of the labs is deleted, and it is still counted for a while.
        assert_eq!(of(0, 0, 2), (1, 2));
        assert_eq!(of(0, 0, 1), (1, 1));
        // The other one is deleted too.
        assert_eq!(of(0, 0, 0), (0, 0));
        // Without having seen anything before, what has just been made could be of anyone.
        let (_, most) = Others::default().of(some(1), some(0), some(1));
        assert_eq!(most, some(1));

        // Someone else takes one, and it does not go away.
        let look = || Ok([some(0), some(0), some(0), some(1)]);
        let error = others.check(some(2), Duration::ZERO, look).unwrap_err();
        assert_eq!(error.code, Code::FreeLimit);
        others.check(some(1), Duration::ZERO, look).unwrap();

        let made = |when: &str| is_settled(&json!({ "timeCreated": when }));
        assert!(made("2026-01-01T10:20:30.123Z"));
        assert!(!made("2999-01-01T10:20:30.123Z") && !made(""));
    }
}
