//! A machine that comes from one that was kept still has the cards and the key of the learner of that one.
//! This puts its own in the settings of the system, for its next start.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::facts::User;
use crate::Result;

const SIZE_LIMIT: u64 = 1024 * 1024;

/// What is changed, and for what. Whether it is written in capital letters does not matter in a card.
struct Changes {
    cards: Vec<(String, String)>,
    key: (String, String),
}

/// As the system writes the address of a card.
fn written(hardware: &str) -> String {
    let hardware = hardware.to_lowercase();
    let pairs = hardware.as_bytes().chunks(2).map(String::from_utf8_lossy);
    pairs.collect::<Vec<_>>().join(":")
}

fn pair(value: &Value) -> Result<(String, String)> {
    match (value[0].as_str(), value[1].as_str()) {
        (Some(old), Some(new)) => Ok((old.into(), new.into())),
        _ => Err("each change has two parts".into()),
    }
}

pub fn renew(request: &Value) -> Result<()> {
    let list = |name: &str| request[name].as_array().cloned().unwrap_or_default();
    let cards = list("cards").iter().map(pair).collect::<Result<Vec<_>>>()?;
    let cards = cards.iter().map(|(old, new)| (written(old), written(new)));
    let changes = Changes {
        cards: cards.collect(),
        key: pair(&request["keys"])?,
    };
    for folder in list("folders") {
        if let Some(folder) = whole(folder.as_str().unwrap_or_default())? {
            walk(&folder, &changes)?;
        }
    }
    Ok(())
}

/// A folder, which can begin by the one of a user.
fn whole(folder: &str) -> Result<Option<PathBuf>> {
    let Some((user, rest)) = folder
        .strip_prefix('~')
        .and_then(|rest| rest.split_once('/'))
    else {
        return Ok(Some(folder.into()));
    };
    Ok(User::find(user)?.map(|user| Path::new(&user.home).join(rest)))
}

fn walk(folder: &Path, changes: &Changes) -> io::Result<()> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), changes)?;
        } else if kind.is_file() && entry.metadata()?.len() <= SIZE_LIMIT {
            let content = fs::read(entry.path())?;
            let own = changes.apply(&content);
            if own != content {
                // In the same file, to keep its owner, its permissions and its label.
                let mut file = OpenOptions::new().write(true).open(entry.path())?;
                file.write_all(&own)?;
                file.set_len(own.len() as u64)?;
            }
        }
    }
    Ok(())
}

impl Changes {
    /// Everything at once, so that what is new is not changed again.
    fn apply(&self, content: &[u8]) -> Vec<u8> {
        let mut own = Vec::with_capacity(content.len());
        let mut left = content;
        while let Some(first) = left.first() {
            let (old, new) = &self.key;
            if !old.is_empty() && left.starts_with(old.as_bytes()) {
                own.extend(new.as_bytes());
                left = &left[old.len()..];
                continue;
            }
            let is_it = |old: &str| {
                let start = left.get(..old.len());
                !old.is_empty()
                    && start.is_some_and(|start| start.eq_ignore_ascii_case(old.as_bytes()))
            };
            if let Some((old, new)) = self.cards.iter().find(|(old, _)| is_it(old)) {
                let (found, rest) = left.split_at(old.len());
                let is_loud = !found.iter().any(u8::is_ascii_lowercase)
                    && found.iter().any(u8::is_ascii_uppercase);
                match is_loud {
                    true => own.extend(new.to_uppercase().as_bytes()),
                    false => own.extend(new.as_bytes()),
                }
                left = rest;
                continue;
            }
            own.push(*first);
            left = &left[1..];
        }
        own
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_receives_its_own_cards_and_key() {
        let changes = Changes {
            cards: vec![
                (written("02AABBCCDD01"), written("02AABBCCDD02")),
                (written("02AABBCCDD02"), written("02AABBCCDD03")),
            ],
            key: ("ssh-ed25519 OLD".into(), "ssh-ed25519 NEWER".into()),
        };
        let content = "mac 02:aa:bb:cc:dd:01, 02:AA:BB:CC:DD:02; ssh-ed25519 OLD\u{f1} 02:aa";
        let wanted = "mac 02:aa:bb:cc:dd:02, 02:AA:BB:CC:DD:03; ssh-ed25519 NEWER\u{f1} 02:aa";
        assert_eq!(changes.apply(content.as_bytes()), wanted.as_bytes());
    }
}
