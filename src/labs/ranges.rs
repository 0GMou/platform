//! The addresses that a cloud admits in the networks of a lab. All of them are parts of one network of
//! the account, and so is the one by which its machines are entered.

use std::fmt;
use std::net::Ipv4Addr;
use std::ops::RangeInclusive;

use standard::network::Network;

use crate::error::{Code, Error, Result};

/// Bits of an address.
const WIDTH: u32 = 32;
/// Bits of the network by which the machines are entered.
const ENTRANCE: u32 = 28;

/// Some addresses that go together, such as `10.20.30.0/24`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    first: u32,
    bits: u32,
}

impl Range {
    pub const fn new(address: [u8; 4], bits: u32) -> Self {
        let first = u32::from_be_bytes(address);
        Range { first, bits }
    }

    pub fn parse(text: &str) -> Option<Self> {
        // The standard says what is one.
        Network::parse(text)?;
        let (address, bits) = text.split_once('/')?;
        let address: Ipv4Addr = address.parse().ok()?;
        Some(Range::new(address.octets(), bits.parse().ok()?))
    }

    /// One of a lab that already exists, where only those that can be there arrive.
    pub fn read(text: &str) -> Result<Self> {
        Range::parse(text).ok_or_else(|| Error::new(Code::NotSupported, text))
    }

    /// Whether all the addresses of another one are its own.
    pub fn has(self, other: Range) -> bool {
        let differs = u64::from(self.first ^ other.first) >> (WIDTH - self.bits);
        self.bits <= other.bits && differs == 0
    }

    fn meets(self, other: Range) -> bool {
        self.has(other) || other.has(self)
    }

    /// Position of the last address that a machine can have.
    fn last(self) -> u32 {
        let size = 1u64 << (WIDTH - self.bits);
        size.saturating_sub(2) as u32
    }

    /// Its last part of a size in which nobody has anything.
    fn free(self, bits: u32, taken: &[Range]) -> Option<Range> {
        let amount = 1u32 << bits.checked_sub(self.bits)?;
        let part = |position| Range {
            first: self.first + (position << (WIDTH - bits)),
            bits,
        };
        let mut parts = (0..amount).rev().map(part);
        parts.find(|part| !taken.iter().any(|taken| taken.meets(*part)))
    }
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}/{}", Ipv4Addr::from(self.first), self.bits)
    }
}

/// Those that are of nobody in the internet.
pub const PRIVATE: [Range; 3] = [
    Range::new([10, 0, 0, 0], 8),
    Range::new([172, 16, 0, 0], 12),
    Range::new([192, 168, 0, 0], 16),
];

/// What a cloud asks of the networks of a lab. Those of IPv6 are never there.
pub struct Rules {
    /// How many fit.
    pub amount: usize,
    /// Bits of the largest one, and of the smallest.
    pub bits: RangeInclusive<u32>,
    /// How many addresses of each one it keeps for itself, from the first one.
    pub kept: u32,
    /// Two networks cannot be together if they are in different ones of these.
    pub apart: &'static [Range],
    /// These cannot be added later, so the network of the account begins with all of the one that is used.
    pub whole: &'static [Range],
}

/// How the network of the account begins.
#[derive(Debug, PartialEq, Eq)]
pub struct Beginning {
    pub range: Range,
    /// The part by which the machines are entered.
    pub entrance: Range,
}

/// What a lab asks of one of its networks.
#[derive(Default)]
pub struct Asked {
    /// The ranges that it can have.
    pub ranges: Vec<String>,
    /// The addresses that its machines can have, if the lab says them.
    pub addresses: Vec<String>,
    pub cards: u32,
}

impl Asked {
    /// Whether its machines use all the addresses of one of the ranges that it can have.
    pub fn is_full(&self) -> bool {
        let mut ranges = self.ranges.iter().filter_map(|range| Range::parse(range));
        ranges.any(|range| range.last() <= self.cards)
    }
}

impl Rules {
    /// The place for some networks and for the entrance, if they can be together.
    pub fn beginning(&self, ranges: &[Range]) -> Option<Beginning> {
        let is_used = |block: &Range| ranges.iter().any(|range| block.has(*range));
        let apart: Vec<_> = self.apart.iter().copied().filter(is_used).collect();
        if apart.len() > 1 {
            return None;
        }
        let whole = self.whole.iter().copied().find(is_used);
        let near = PRIVATE.into_iter().filter(is_used);
        let any = PRIVATE.into_iter().filter(|_| apart.is_empty());
        let places = whole.into_iter().chain(apart.iter().copied());
        let mut places = places.chain(near).chain(any);
        let entrance = places.find_map(|place| place.free(ENTRANCE, ranges))?;
        let range = whole.unwrap_or(entrance);
        Some(Beginning { range, entrance })
    }

    /// The same, as it is when the networks are made.
    pub fn of(&self, ranges: &[&str]) -> Result<Beginning> {
        let read: Result<Vec<_>> = ranges.iter().map(|text| Range::read(text)).collect();
        let beginning = self.beginning(&read?);
        beginning.ok_or_else(|| Error::new(Code::NotSupported, ranges.join(", ")))
    }

    /// Why a lab cannot have its networks there.
    pub fn problems(&self, networks: &[Asked]) -> Vec<&'static str> {
        let known: Vec<(&Asked, Vec<Range>)> = networks
            .iter()
            .map(|network| {
                let ranges = network.ranges.iter();
                let ranges = ranges.filter_map(|range| Range::parse(range));
                (network, ranges.collect())
            })
            .collect();
        let mut written = networks.iter().flat_map(|network| &network.ranges);
        let mut sizes = known.iter().flat_map(|(network, ranges)| {
            let ranges = ranges.iter();
            ranges.map(|range| (range, self.kept + network.cards))
        });
        let mut positions = known.iter().flat_map(|(network, ranges)| {
            let addresses = network.addresses.iter();
            let addresses = addresses.filter_map(|address| address.parse::<Ipv4Addr>().ok());
            addresses.flat_map(|address| {
                let address = Range::new(address.octets(), WIDTH);
                let own = ranges.iter().filter(move |range| range.has(address));
                own.map(move |range| address.first - range.first)
            })
        });
        let ranges: Vec<_> = known.iter().map(|(_, ranges)| &ranges[..]).collect();
        let problems = [
            ("cloud-ipv6", written.any(|range| range.contains(':'))),
            ("network-count", networks.len() > self.amount),
            (
                "network-size",
                sizes.any(|(range, needed)| {
                    !self.bits.contains(&range.bits) || range.last() < needed
                }),
            ),
            ("ranges", !self.are_together(&ranges)),
            (
                "kept-address",
                positions.any(|position| position <= self.kept),
            ),
        ];
        let problems = problems.into_iter().filter(|(_, happens)| *happens);
        problems.map(|(reason, _)| reason).collect()
    }

    /// Whether there is a place for some networks with any of the ranges that each one can have.
    fn are_together(&self, networks: &[&[Range]]) -> bool {
        // Two that change are the same only by chance.
        let fixed = networks.iter().filter(|ranges| ranges.len() == 1);
        let fixed: Vec<_> = fixed.map(|ranges| ranges[0]).collect();
        let meets_another = |(index, range): (usize, &Range)| {
            fixed[..index].iter().any(|other| other.meets(*range))
        };
        let turns = networks.iter().map(|ranges| ranges.len()).max();
        let has_place = |turn: usize| {
            let ranges = networks.iter().filter(|ranges| !ranges.is_empty());
            let ranges: Vec<_> = ranges.map(|ranges| ranges[turn % ranges.len()]).collect();
            self.beginning(&ranges).is_some()
        };
        !fixed.iter().enumerate().any(meets_another) && (0..turns.unwrap_or(0)).all(has_place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It joins anything.
    const OPEN: Rules = Rules {
        amount: 2,
        bits: 16..=30,
        kept: 1,
        apart: &[],
        whole: &[],
    };
    const STRICT: Rules = Rules {
        amount: 4,
        bits: 16..=28,
        kept: 3,
        apart: &PRIVATE,
        whole: &[Range::new([10, 0, 0, 0], 16)],
    };

    fn beginning(rules: &Rules, texts: &[&str]) -> Option<[String; 2]> {
        let ranges: Vec<_> = texts
            .iter()
            .map(|text| Range::parse(text).unwrap())
            .collect();
        let found = rules.beginning(&ranges)?;
        Some([found.range, found.entrance].map(|range| range.to_string()))
    }

    #[test]
    fn the_entrance_is_next_to_the_networks_and_never_in_them() {
        for (texts, entrance) in [
            (&[][..], "10.255.255.240/28"),
            (&["10.30.0.0/24", "10.40.0.0/24"], "10.255.255.240/28"),
            (&["172.20.0.0/24"], "172.31.255.240/28"),
            (&["192.168.7.0/24"], "192.168.255.240/28"),
            (&["203.0.113.0/24"], "10.255.255.240/28"),
            (&["203.0.113.0/24", "192.168.7.0/24"], "192.168.255.240/28"),
            (&["10.255.255.0/24"], "10.255.254.240/28"),
            (&["10.255.0.0/16"], "10.254.255.240/28"),
        ] {
            let expected = Some([entrance, entrance].map(str::to_string));
            assert_eq!(beginning(&STRICT, texts), expected, "{texts:?}");
            assert_eq!(beginning(&OPEN, texts), expected, "{texts:?}");
        }
    }

    #[test]
    fn what_cannot_be_added_later_is_there_from_the_beginning() {
        let whole = "10.0.0.0/16";
        for (texts, entrance) in [
            (&["10.0.1.0/24", "10.0.2.0/24"][..], "10.0.255.240/28"),
            (&["10.1.0.0/24", "10.0.255.0/24"], "10.0.254.240/28"),
            // Nothing is left of it for the entrance.
            (&[whole], "10.255.255.240/28"),
        ] {
            let expected = Some([whole, entrance].map(str::to_string));
            assert_eq!(beginning(&STRICT, texts), expected, "{texts:?}");
        }
    }

    #[test]
    fn those_that_are_apart_are_never_together() {
        for texts in [
            &["10.44.0.0/24", "192.168.44.0/24"][..],
            // Nothing is left of its kind for the entrance.
            &["192.168.0.0/16"],
        ] {
            assert_eq!(beginning(&STRICT, texts), None, "{texts:?}");
            assert!(beginning(&OPEN, texts).is_some(), "{texts:?}");
        }
    }

    #[test]
    fn a_lab_knows_why_its_networks_cannot_be_there() {
        let network = |ranges: &[&str], addresses: &[&str], cards| Asked {
            ranges: ranges.iter().map(|text| text.to_string()).collect(),
            addresses: addresses.iter().map(|text| text.to_string()).collect(),
            cards,
        };
        let plain = |range: &str| network(&[range], &[], 1);
        let either = ["10.0.0.0/24", "10.255.255.0/24"];
        for (networks, strict, open) in [
            (vec![], &[][..], &[][..]),
            (vec![plain("10.1.0.0/24")], &[], &[]),
            (vec![plain("fd00:1::/64")], &["cloud-ipv6"], &["cloud-ipv6"]),
            (
                vec![plain("10.2.0.0/15")],
                &["network-size"],
                &["network-size"],
            ),
            (vec![plain("10.1.0.0/29")], &["network-size"], &[]),
            // Two machines, and only one address that is not of the cloud.
            (
                vec![network(&["10.1.0.0/30"], &[], 2)],
                &["network-size"],
                &["network-size"],
            ),
            (
                vec![plain("10.1.0.0/24"), plain("172.20.0.0/24")],
                &["ranges"],
                &[],
            ),
            (
                vec![plain("10.1.0.0/24"), plain("10.1.0.0/28")],
                &["ranges"],
                &["ranges"],
            ),
            (
                ["10.1.0.0/24", "10.2.0.0/24", "10.3.0.0/24"]
                    .map(plain)
                    .into(),
                &[],
                &["network-count"],
            ),
            (
                vec![network(&["10.1.0.0/24"], &["10.1.0.1"], 1)],
                &["kept-address"],
                &["kept-address"],
            ),
            (
                vec![network(&["10.1.0.0/24"], &["10.1.0.250", "10.1.0.3"], 1)],
                &["kept-address"],
                &[],
            ),
            (vec![network(&["10.1.0.0/24"], &["10.1.0.4"], 1)], &[], &[]),
            // Any of them can have either, and never both the same.
            (
                vec![
                    network(&either, &["10.0.0.9", "10.255.255.9"], 1),
                    network(&either, &[], 1),
                ],
                &[],
                &[],
            ),
        ] {
            let texts: Vec<_> = networks.iter().map(|network| &network.ranges).collect();
            assert_eq!(STRICT.problems(&networks), strict, "{texts:?}");
            assert_eq!(OPEN.problems(&networks), open, "{texts:?}");
        }
    }
}
