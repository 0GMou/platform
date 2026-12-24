//! The index of a catalog. It comes from outside, so everything is checked before using it.

use serde_json::{Value, json};
use standard::SUPPORTED_STANDARD;
use standard::certification::list;
use standard::folder;

use crate::error::{Code, Error, Result};
use crate::paths::key;

/// Most that a certification can take, without its system images.
pub const SIZE_LIMIT: u64 = 1024 * 1024 * 1024;
const FILES_LIMIT: usize = 20_000;

pub struct Index {
    pub title: String,
    pub description: String,
    pub standard: String,
    pub entries: Vec<Entry>,
}

/// A certification of a catalog.
#[derive(Clone, Debug)]
pub struct Entry {
    pub key: String,
    pub id: String,
    pub folder: String,
    pub version: String,
    pub standard: String,
    pub files: Vec<File>,
    /// Everything else, only to show it.
    pub card: Value,
}

#[derive(Clone, Debug)]
pub struct File {
    pub path: String,
    pub size: u64,
    pub digest: String,
}

impl Index {
    pub fn parse(address: &str, content: &[u8]) -> Result<Self> {
        let invalid = |detail: &str| Error::new(Code::InvalidIndex, detail);
        let index: Value = serde_json::from_slice(content)
            .map_err(|error| Error::new(Code::InvalidIndex, error))?;
        let text = |name: &str| index[name].as_str().unwrap_or_default().to_string();
        if index["certifications"].as_array().is_none() || text("title").is_empty() {
            return Err(invalid("title, certifications"));
        }
        let entries = list(&index["certifications"]).iter().map(|entry| {
            let name = entry["id"].as_str().unwrap_or("?").to_string();
            Entry::parse(address, entry).ok_or_else(|| invalid(&name))
        });
        Ok(Index {
            title: text("title"),
            description: text("description"),
            standard: text("standard"),
            entries: entries.collect::<Result<_>>()?,
        })
    }
}

impl Entry {
    fn parse(address: &str, entry: &Value) -> Option<Self> {
        let text = |name: &str| entry[name].as_str().map(str::to_string);
        let (id, folder) = (text("id")?, text("folder")?);
        let path = format!("{folder}/{}", folder::MANIFEST);
        // The folder of a certification has the name of its id, which `admits` knows how to check.
        let safe_folder = folder
            .split('/')
            .all(|name| folder::admits(&format!("files/{name}")));
        if !safe_folder || !path.contains(&format!("/{id}/")) {
            return None;
        }
        let files = entry["files"].as_array()?.iter().map(File::parse);
        let files: Vec<File> = files.collect::<Option<_>>()?;
        let mut card = entry.clone();
        card.as_object_mut()?.remove("files");
        Some(Entry {
            key: key(&[address, &id]),
            id,
            folder,
            version: text("version").filter(|version| parts(version).len() == 3)?,
            standard: text("standard").filter(|version| parts(version).len() == 2)?,
            files,
            card,
        })
    }

    pub fn title(&self) -> &str {
        self.card["title"].as_str().unwrap_or(&self.id)
    }

    /// Bytes to download, without the system images.
    pub fn size(&self) -> u64 {
        self.files
            .iter()
            .fold(0, |total: u64, file| total.saturating_add(file.size))
    }

    pub fn image(&self) -> Option<&File> {
        let image = self.card["image"].as_str()?;
        self.files.iter().find(|file| file.path == image)
    }

    pub fn check(&self) -> Result<()> {
        match compatibility(&self.standard) {
            Compatibility::Supported => {}
            _ => {
                let detail = format!("{} != {SUPPORTED_STANDARD}", self.standard);
                return Err(Error::new(Code::IncompatibleStandard, detail));
            }
        }
        if self.size() > SIZE_LIMIT || self.files.len() > FILES_LIMIT {
            let detail = format!("{} files, {} bytes", self.files.len(), self.size());
            return Err(Error::new(Code::TooLarge, detail));
        }
        Ok(())
    }
}

impl File {
    fn parse(file: &Value) -> Option<Self> {
        let path = file["path"].as_str().filter(|path| folder::admits(path))?;
        let digest = file["sha256"].as_str()?;
        let hexadecimal = digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit());
        hexadecimal.then_some(File {
            path: path.to_string(),
            size: file["size"].as_u64()?,
            digest: digest.to_lowercase(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compatibility {
    Supported,
    /// The application must be updated.
    Newer,
    /// The certification must be updated by its author.
    Older,
}

impl Compatibility {
    pub fn name(self) -> &'static str {
        match self {
            Compatibility::Supported => "supported",
            Compatibility::Newer => "newer",
            Compatibility::Older => "older",
        }
    }
}

/// Before 1.0, each version of the standard is only compatible with itself.
pub fn compatibility(standard: &str) -> Compatibility {
    match parts(standard).cmp(&parts(SUPPORTED_STANDARD)) {
        std::cmp::Ordering::Equal => Compatibility::Supported,
        std::cmp::Ordering::Greater => Compatibility::Newer,
        std::cmp::Ordering::Less => Compatibility::Older,
    }
}

pub fn is_newer(version: &str, than: &str) -> bool {
    parts(version) > parts(than)
}

fn parts(version: &str) -> Vec<u64> {
    let numbers: Option<Vec<u64>> = version.split('.').map(|part| part.parse().ok()).collect();
    numbers.unwrap_or_default()
}

/// Card texts in the closest language: `translations` of the index, or the original.
pub fn card_texts(card: &Value, language: &str) -> Value {
    let translated = &card["translations"][language];
    let text = |name: &str| translated.get(name).unwrap_or(&card[name]).clone();
    json!({ "title": text("title"), "description": text("description") })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(change: impl Fn(&mut Value)) -> Result<Index> {
        let mut entry = json!({
            "id": "one", "folder": "certifications/one", "version": "1.2.0", "standard": "0.2",
            "title": "One", "files": [{ "path": "certification.toml", "size": 1, "sha256": "a".repeat(64) }],
        });
        change(&mut entry);
        let index = json!({ "title": "T", "certifications": [entry] });
        Index::parse("https://example.org", index.to_string().as_bytes())
    }

    #[test]
    fn a_dangerous_index_is_rejected() {
        assert_eq!(index(|_| ()).unwrap().entries.len(), 1);
        let changes: [(&str, Value); 7] = [
            ("/files/0/path", json!("../../outside")),
            ("/files/0/path", json!("/etc/passwd")),
            ("/files/0/path", json!("files/con.txt")),
            ("/files/0/sha256", json!("no")),
            ("/files/0/size", json!(-1)),
            ("/folder", json!("certifications/../../one")),
            ("/version", json!("1.0")),
        ];
        for (pointer, value) in changes {
            let changed = index(|entry| *entry.pointer_mut(pointer).unwrap() = value.clone());
            assert!(changed.is_err(), "{pointer} {value}");
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(is_newer("1.10.0", "1.9.9") && !is_newer("1.0.0", "1.0.0"));
        assert_eq!(compatibility(SUPPORTED_STANDARD), Compatibility::Supported);
        assert_eq!(compatibility("0.10"), Compatibility::Newer);
        assert_eq!(compatibility("0.1"), Compatibility::Older);
    }
}
