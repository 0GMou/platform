//! The index of a catalog. It comes from outside, so everything is checked before using it.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Value, json};
use standard::certification::list;
use standard::folder;
use standard::{SUPPORTED_STANDARD, Support, support};

use crate::error::{Code, Error, Result};
use crate::language::closest;
use crate::paths::key;

/// Most that a certification can take, without its system images.
pub const SIZE_LIMIT: u64 = 1024 * 1024 * 1024;

pub struct Index {
    /// That of the title and the description.
    pub language: String,
    pub title: String,
    pub description: String,
    pub standard: String,
    pub entries: Vec<Entry>,
    /// Those that are wrong. The others can be used without them.
    pub unreadable: Vec<Unreadable>,
}

/// A certification of a catalog that cannot be shown.
#[derive(Debug)]
pub struct Unreadable {
    pub id: String,
    /// What the standard says of it, which is only known of what is in this computer.
    pub problems: Vec<Value>,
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
        let mut entries: Vec<Entry> = Vec::new();
        let mut unreadable = Vec::new();
        let mut seen = BTreeSet::new();
        let is_own = Path::new(address).is_absolute();
        for entry in list(&index["certifications"]) {
            // With the same id they would be the same certification for the learner.
            let parsed = Entry::parse(address, entry).filter(|entry| seen.insert(entry.id.clone()));
            match parsed {
                Some(entry) => entries.push(entry),
                None => unreadable.push(Unreadable {
                    id: entry["id"].as_str().unwrap_or("?").to_string(),
                    problems: match is_own {
                        true => list(&entry["problems"]).to_vec(),
                        false => Vec::new(),
                    },
                }),
            }
        }
        Ok(Index {
            language: text("language"),
            title: text("title"),
            description: text("description"),
            standard: text("standard"),
            entries,
            unreadable,
        })
    }
}

impl Unreadable {
    /// What is shown of it, in a language of the interface.
    pub fn view(&self, language: &str) -> Value {
        let problems = self.problems.iter().map(|problem| {
            let texts = &problem["texts"];
            let text = texts.get(language).unwrap_or(&texts["en"]);
            json!({ "file": problem["file"], "line": problem["line"], "text": text })
        });
        json!({ "id": self.id, "problems": problems.collect::<Vec<_>>() })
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
        let mut names = BTreeSet::new();
        if !files
            .iter()
            .all(|file| names.insert(file.path.to_lowercase()))
        {
            return None;
        }
        let standard = text("standard").filter(|version| parts(version).len() == 2)?;
        let mut card = entry.clone();
        let own = card.as_object_mut()?;
        own.remove("files");
        if support(&standard) == Support::Supported {
            is_shown(entry).then_some(())?;
        } else {
            // Of another version only this is known, and it cannot be installed.
            own.retain(|name, value| CARD.contains(&name.as_str()) && value.is_string());
        }
        Some(Entry {
            key: key(&[address, &id]),
            id,
            folder,
            version: text("version").filter(|version| parts(version).len() == 3)?,
            standard,
            files,
            card,
        })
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
        if support(&self.standard) != Support::Supported {
            let detail = format!("{} != {SUPPORTED_STANDARD}", self.standard);
            return Err(Error::new(Code::IncompatibleStandard, detail));
        }
        let is_large = |file: &File| file.size > folder::largest(&file.path) as u64;
        if let Some(file) = self.files.iter().find(|file| is_large(file)) {
            let detail = format!("{}, {} bytes", file.path, file.size);
            return Err(Error::new(Code::TooLarge, detail));
        }
        if self.size() > SIZE_LIMIT || self.files.len() > folder::FILES_LIMIT {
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

/// Texts of a card.
const CARD: [&str; 7] = [
    "id",
    "folder",
    "standard",
    "version",
    "title",
    "description",
    "image",
];

/// Whether an entry has everything that the learner sees before installing it, as it is expected.
fn is_shown(entry: &Value) -> bool {
    let texts = |value: &Value, names: &[&str]| names.iter().all(|name| value[*name].is_string());
    let all = |value: &Value, is_right: &dyn Fn(&Value) -> bool| {
        value
            .as_array()
            .is_some_and(|items| items.iter().all(is_right))
    };
    let translations = entry["translations"].as_object();
    let is_lab = |lab: &Value| {
        let memory = &lab["memory-mib"];
        let amounts = [
            &lab["machines"],
            &lab["disk-gib"],
            &memory["minimum"],
            &memory["ideal"],
        ];
        let cloud = lab.get("cloud");
        texts(lab, &["title"])
            && all(&lab["providers"], &Value::is_string)
            && amounts.iter().all(|amount| amount.is_u64())
            && cloud.is_none_or(|cloud| all(&cloud["permissions"], &Value::is_string))
    };
    let is_image = |image: &Value| {
        let license = image.get("license");
        texts(image, &["title"])
            && all(&image["sources"], &|source| texts(source, &["kind"]))
            && license.is_none_or(|license| texts(license, &["name"]))
    };
    texts(entry, &["title", "description", "language", "license"])
        && translations.is_some_and(|all| all.values().all(|card| texts(card, &CARD[4..6])))
        && all(&entry["modules"], &Value::is_string)
        && all(&entry["labs"], &is_lab)
        && all(&entry["images"], &is_image)
}

/// Whether this version can read a certification that declares some version of the standard. When it is
/// `newer`, the application must be updated, and when it is `older`, its author must update it.
pub fn compatibility(standard: &str) -> &'static str {
    match support(standard) {
        Support::Supported => "supported",
        Support::Newer => "newer",
        Support::Older => "older",
    }
}

pub fn is_newer(version: &str, than: &str) -> bool {
    parts(version) > parts(than)
}

fn parts(version: &str) -> Vec<u64> {
    let numbers: Option<Vec<u64>> = version.split('.').map(|part| part.parse().ok()).collect();
    numbers.unwrap_or_default()
}

/// Texts of a card in the language in which its certification would be read, and which one that is.
pub fn card_texts(card: &Value, wanted: &str) -> Value {
    let original = card["language"].as_str();
    let translations = card["translations"].as_object().into_iter().flatten();
    let languages = original
        .into_iter()
        .chain(translations.map(|(name, _)| name.as_str()));
    let language = closest(wanted, languages);
    let translated = &card["translations"][language];
    let text = |name: &str| translated.get(name).unwrap_or(&card[name]).clone();
    json!({ "title": text("title"), "description": text("description"), "language": language })
}

/// Puts in a card what its labs and its images ask for as one of its translations says it.
pub fn translate_needs(card: &mut Value, language: &str) {
    const TEXTS: [(&str, &str, &str); 4] = [
        ("labs", "title", "/title"),
        ("labs", "permissions", "/cloud/permissions"),
        ("images", "title", "/title"),
        ("images", "notice", "/license/notice"),
    ];
    let translated = card["translations"][language].clone();
    for (kind, name, place) in TEXTS {
        for one in card[kind].as_array_mut().into_iter().flatten() {
            let said = &translated[kind][one["id"].as_str().unwrap_or_default()][name];
            let is_list = !list(said).is_empty() && list(said).iter().all(Value::is_string);
            if let Some(own) = one.pointer_mut(place)
                && (own.is_string() && said.is_string() || own.is_array() && is_list)
            {
                *own = said.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(change: impl Fn(&mut Value)) -> Result<Index> {
        let mut entry = json!({
            "id": "one", "folder": "certifications/one", "version": "1.2.0", "standard": "1.0",
            "title": "One", "description": "D", "language": "en", "license": "MIT", "translations": {},
            "modules": ["theory"], "images": [],
            "labs": [{
                "title": "L", "providers": ["kvm"], "machines": 1, "disk-gib": 1,
                "memory-mib": { "minimum": 1, "ideal": 1 }, "cloud": { "permissions": ["p"] },
            }],
            "files": [{ "path": "certification.toml", "size": 1, "sha256": "a".repeat(64) }],
        });
        change(&mut entry);
        let index = json!({ "title": "T", "certifications": [entry] });
        Index::parse("https://example.org", index.to_string().as_bytes())
    }

    #[test]
    fn a_dangerous_entry_is_left_out() {
        let right = index(|_| ()).unwrap();
        assert!(right.entries.len() == 1 && right.unreadable.is_empty());
        let changes: [(&str, Value); 13] = [
            ("/files/0/path", json!("../../outside")),
            ("/files/0/path", json!("/etc/passwd")),
            ("/files/0/path", json!("files/con.txt")),
            ("/files/0/sha256", json!("no")),
            ("/files/0/size", json!(-1)),
            ("/folder", json!("certifications/../../one")),
            ("/version", json!("1.0")),
            ("/version", json!("99999999999999999999.0.0")),
            ("/title", json!({ "a": 1 })),
            ("/modules", json!(5)),
            ("/labs/0/providers", json!(null)),
            ("/labs/0/memory-mib", json!(null)),
            ("/labs/0/cloud/permissions", json!("all")),
        ];
        for (pointer, value) in changes {
            let changed = index(|entry| *entry.pointer_mut(pointer).unwrap() = value.clone());
            let changed = changed.unwrap();
            assert!(changed.entries.is_empty(), "{pointer} {value}");
            assert_eq!(changed.unreadable[0].id, "one");
        }
    }

    #[test]
    fn a_file_is_only_once_and_within_its_limit() {
        let file =
            |path: &str, size: u64| json!({ "path": path, "size": size, "sha256": "a".repeat(64) });
        let twice = json!([file("README.es.md", 1), file("README.ES.md", 1)]);
        let twice = index(|entry| entry["files"] = twice.clone()).unwrap();
        assert!(twice.entries.is_empty());
        for (path, size, is_right) in [
            ("files/large", 50 << 20, true),
            ("files/large", (50 << 20) + 1, false),
            ("certification.toml", (1 << 20) + 1, false),
        ] {
            let index = index(|entry| entry["files"] = json!([file(path, size)])).unwrap();
            assert_eq!(index.entries[0].check().is_ok(), is_right, "{path} {size}");
        }
        let many = (0..=folder::FILES_LIMIT).map(|number| file(&format!("files/{number}"), 1));
        let many = json!(many.collect::<Vec<_>>());
        let many = index(|entry| entry["files"] = many.clone()).unwrap();
        assert_eq!(many.entries[0].check().unwrap_err().code, Code::TooLarge);
    }

    #[test]
    fn of_another_version_only_the_card_is_known() {
        let index = index(|entry| {
            entry["standard"] = json!("9.0");
            entry["modules"] = json!(5);
        });
        let entry = &index.unwrap().entries[0];
        assert!(entry.card["title"] == "One" && entry.card.get("modules").is_none());
        assert_eq!(entry.check().unwrap_err().code, Code::IncompatibleStandard);
    }

    #[test]
    fn a_card_is_read_in_the_same_language_as_its_certification() {
        let translated = |title: &str| json!({ "title": title, "description": title });
        let card = json!({
            "title": "O barco", "description": "O barco", "language": "pt-BR",
            "translations": { "es-419": translated("El barco"), "fr": translated("Le bateau") },
        });
        for (wanted, title) in [
            ("es", "El barco"),
            ("fr-CA", "Le bateau"),
            ("pt", "O barco"),
            ("de", "O barco"),
        ] {
            assert_eq!(card_texts(&card, wanted)["title"], title, "{wanted}");
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(is_newer("1.10.0", "1.9.9") && !is_newer("1.0.0", "1.0.0"));
        assert_eq!(compatibility(SUPPORTED_STANDARD), "supported");
        assert_eq!(compatibility("1.0"), "supported");
        assert_eq!(compatibility("1.10"), "newer");
        assert_eq!(compatibility("0.3"), "older");
    }
}
