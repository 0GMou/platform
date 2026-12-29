//! The index of a catalog that is a folder of this computer. It is always made again, so its author needs
//! no other tool.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};
use standard::catalog::{CATALOG, CERTIFICATIONS, needs, translations};
use standard::certification::{self, Certification};
use standard::diagnostic::{Diagnostic, Language};
use standard::resolution::resolve;

use crate::embedded::languages;
use crate::error::{Code, Error, Result};
use crate::paths::{digest, remove_folder, unique};

/// The index. A certification with errors only has its name and what is wrong with it, and the others can
/// be used without it. Fails if what is wrong is the catalog.
pub fn index(root: &Path, staging: &Path) -> Result<Vec<u8>> {
    let report = standard::catalog::read(root);
    if let Some(index) = report.index {
        return Ok(index.into_bytes());
    }
    let mut broken: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    let mut of_catalog: Vec<&Diagnostic> = Vec::new();
    for found in report.diagnostics.iter().filter(|found| found.is_error()) {
        match certification_of(&found.file) {
            Some(name) => broken.entry(name).or_default().push(problem(found)),
            None => of_catalog.push(found),
        }
    }
    if !of_catalog.is_empty() {
        return Err(Error::new(Code::InvalidIndex, told(of_catalog)));
    }
    let mut index = without_certifications(root, &staging.join(unique()))?;
    let mut entries: BTreeMap<String, Value> = BTreeMap::new();
    for (name, problems) in broken {
        entries.insert(
            name.to_string(),
            json!({ "id": name, "problems": problems }),
        );
    }
    for folder in fs::read_dir(root.join(CERTIFICATIONS))? {
        // Without one that cannot be read, the learner would lose it without knowing why.
        let folder = folder?;
        let name = folder.file_name().to_string_lossy().into_owned();
        if folder.path().is_dir() && !entries.contains_key(&name) {
            // What has just been changed is read again in a moment.
            let read = certification::check(&folder.path()).certification;
            let entry = read.and_then(|read| entry(&read, &format!("{CERTIFICATIONS}/{name}")));
            entries.insert(name.clone(), entry.unwrap_or_else(|| json!({ "id": name })));
        }
    }
    index["certifications"] = entries.into_values().collect();
    Ok(index.to_string().into_bytes())
}

/// Problems that a message tells. Its author solves these ones first.
const TOLD: usize = 20;

/// What the standard says, one in each line.
pub fn told<'a>(found: impl IntoIterator<Item = &'a Diagnostic>) -> String {
    let mut found = found.into_iter();
    let first = found.by_ref().take(TOLD);
    let mut lines: Vec<_> = first
        .map(|found| found.display(Language::default()).to_string())
        .collect();
    let rest = found.count();
    if rest > 0 {
        lines.push(format!("+{rest}"));
    }
    lines.join("\n")
}

/// What the index says of the catalog. Only the standard knows how to read it.
fn without_certifications(root: &Path, empty: &Path) -> Result<Value> {
    fs::create_dir_all(empty)?;
    let read =
        fs::copy(root.join(CATALOG), empty.join(CATALOG)).map(|_| standard::catalog::read(empty));
    let _ = remove_folder(empty);
    let index = read?.index.unwrap_or_default();
    serde_json::from_str(&index).map_err(|error| Error::new(Code::InvalidIndex, error))
}

/// The certification of which a file of the catalog is.
pub fn certification_of(file: &str) -> Option<&str> {
    let rest = file.strip_prefix(CERTIFICATIONS)?.strip_prefix('/')?;
    rest.split('/').next()
}

fn problem(found: &Diagnostic) -> Value {
    let texts = languages().map(|name| {
        let language = Language::from_tag(name).unwrap_or_default();
        (name.to_string(), json!(found.message(language)))
    });
    json!({ "file": found.file, "line": found.line, "texts": texts.collect::<Map<_, _>>() })
}

/// The same as the standard says of a certification in an index.
fn entry(certification: &Certification, folder: &str) -> Option<Value> {
    let resolved = resolve(certification, None);
    let mut entry = needs(&resolved);
    entry["translations"] = translations(certification);
    for name in [
        "id",
        "standard",
        "version",
        "language",
        "title",
        "description",
        "image",
        "license",
    ] {
        entry[name] = resolved["certification"][name].clone();
    }
    entry["folder"] = json!(folder);
    entry["modules"] = resolved["modules"].clone();
    let files = certification.files.iter().map(|path| {
        let content = fs::read(certification.root.join(path)).ok()?;
        Some(json!({ "path": path, "size": content.len(), "sha256": digest(&content) }))
    });
    entry["files"] = Value::Array(files.collect::<Option<_>>()?);
    Some(entry)
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;

    /// What says that a certification has changed is the same with an error in another one as without it.
    #[test]
    fn what_is_right_is_said_as_the_standard_does() {
        let staging = env::temp_dir().join(format!("folder-{}", unique()));
        let root = staging.join("catalog");
        fs::create_dir_all(&staging).unwrap();
        standard::template::create_catalog(&root).unwrap();
        for name in ["one", "two"] {
            let folder = root.join(CERTIFICATIONS).join(name);
            standard::template::create(&folder, standard::template::EXAMPLE).unwrap();
        }
        let read = || serde_json::from_slice::<Value>(&index(&root, &staging).unwrap()).unwrap();
        let whole = read();
        let file = root.join(CERTIFICATIONS).join("two/certification.toml");
        let manifest = fs::read_to_string(&file).unwrap();
        fs::write(&file, manifest.replacen("title", "titel", 1)).unwrap();
        let partial = read();
        assert_eq!(partial["certifications"][0], whole["certifications"][0]);
        assert_eq!(partial["title"], whole["title"]);
        let broken = &partial["certifications"][1];
        assert_eq!(broken["id"], "two");
        assert_eq!(
            broken["problems"][0]["file"],
            "certifications/two/certification.toml"
        );
        fs::write(root.join(CATALOG), "title = 1").unwrap();
        assert_eq!(index(&root, &staging).unwrap_err().code, Code::InvalidIndex);
        fs::remove_dir_all(&staging).unwrap();
    }
}
