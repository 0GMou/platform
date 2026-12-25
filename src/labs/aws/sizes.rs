//! Sizes of the machines that are used, from the cheapest one. They are of the family that costs least
//! without being used all the time. The smallest one is not here: an account in the free plan of Amazon
//! only admits some sizes, and that one is not among them.

use crate::error::{Code, Error, Result};
use crate::labs::provider::Needs;

pub struct Size {
    pub name: &'static str,
    pub memory_mib: u64,
    pub processors: u64,
    /// Cards that it can have.
    cards: u64,
}

const fn size(name: &'static str, memory_mib: u64, processors: u64, cards: u64) -> Size {
    Size {
        name,
        memory_mib,
        processors,
        cards,
    }
}

pub const ALL: [Size; 6] = [
    size("t3.micro", 1024, 2, 2),
    size("t3.small", 2048, 2, 3),
    size("t3.medium", 4096, 2, 3),
    size("t3.large", 8192, 2, 3),
    size("t3.xlarge", 16384, 4, 4),
    size("t3.2xlarge", 32768, 8, 4),
];

impl Size {
    pub fn that_fits(memory_mib: u64, processors: u64, cards: u64) -> Result<&'static Self> {
        let fits = |size: &&Size| {
            size.memory_mib >= memory_mib && size.processors >= processors && size.cards >= cards
        };
        ALL.iter().find(fits).ok_or_else(|| {
            let asked = format!("{memory_mib} MiB, {processors} CPU, {cards}");
            Error::new(Code::NotSupported, asked)
        })
    }

    pub fn for_needs(needs: &Needs) -> Result<&'static Self> {
        // One more, by which the application reaches it.
        Self::that_fits(needs.memory_mib, needs.processors, needs.cards + 1)
    }

    pub fn named(name: &str) -> Option<&'static Self> {
        ALL.iter().find(|size| size.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cheapest_that_is_enough_is_used() {
        let name = |memory, processors, cards| {
            Size::that_fits(memory, processors, cards).map(|size| size.name)
        };
        assert_eq!(name(512, 1, 2).unwrap(), "t3.micro");
        assert_eq!(name(512, 1, 3).unwrap(), "t3.small");
        assert_eq!(name(1025, 2, 2).unwrap(), "t3.small");
        assert_eq!(name(512, 4, 2).unwrap(), "t3.xlarge");
        assert!(name(65536, 1, 2).is_err());
        assert!(name(512, 1, 5).is_err());
        assert!(ALL.is_sorted_by_key(|size| size.memory_mib));
    }
}
