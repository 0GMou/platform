//! What whoever writes a certification needs: to see each change as soon as it is saved, and to try all
//! its exercises at once.

use std::collections::BTreeMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use standard::catalog::{CATALOG, CERTIFICATIONS};
use standard::certification::list;
use standard::diagnostic::{Diagnostic, Language};

use crate::app::App;
use crate::catalog::folder::certification_of;
use crate::catalog::source::{self, Source};
use crate::catalog::{self, Catalog};
use crate::engine::order;
use crate::error::{Code, Error, Result};
use crate::install::{self, Installed};
use crate::labs::{lab, support};
use crate::library::Content;
use crate::{exam, library};

/// Time between two looks at the folders. A change is read once it is the same in both, because an
/// editor can be halfway.
const PAUSE: Duration = Duration::from_secs(1);

/// Whether a certification comes from a folder of this computer, which is where its author works.
pub fn is_own(installed: &Installed) -> bool {
    Path::new(&installed.catalog).is_absolute()
}

/// Something that tells whether anything has changed in a catalog, without reading its files.
fn mark(catalog: &Path) -> u64 {
    fn look(path: &Path, hasher: &mut DefaultHasher) {
        // Nor what a link leads to, which can be a folder that has the link inside.
        let Ok(data) = fs::symlink_metadata(path) else {
            return;
        };
        (path, data.len(), data.modified().ok()).hash(hasher);
        if data.is_dir() {
            let entries = fs::read_dir(path).into_iter().flatten().flatten();
            let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
            paths.sort();
            paths.iter().for_each(|path| look(path, hasher));
        }
    }
    let mut hasher = DefaultHasher::new();
    look(&catalog.join(CATALOG), &mut hasher);
    look(&catalog.join(CERTIFICATIONS), &mut hasher);
    hasher.finish()
}

impl App {
    /// Installs again what changes in the catalogs that are folders of this computer, while the
    /// application is open.
    pub fn watch_folders(self: &Arc<Self>) {
        let app = self.clone();
        thread::spawn(move || {
            // By address: the last look, and the one whose content is already here.
            let mut seen: BTreeMap<String, (u64, Option<u64>)> = BTreeMap::new();
            while !app.closing.load(Ordering::Relaxed) {
                thread::sleep(PAUSE);
                // Going through all the files is only worth it while someone sees what changes.
                if !app.events.are_listened() {
                    continue;
                }
                for catalog in catalog::list(&app.store).unwrap_or_default() {
                    let Ok((_, Source::Folder(folder))) = source::parse(&catalog.address) else {
                        continue;
                    };
                    let now = mark(&folder);
                    let (last, read) = seen.entry(catalog.address.clone()).or_default();
                    let is_steady = *last == now;
                    *last = now;
                    // What is busy now is tried in the next look.
                    if is_steady && *read != Some(now) && app.follow(&catalog, &folder).is_ok() {
                        *read = Some(now);
                    }
                }
            }
        });
    }

    /// Reads a folder that has changed. With errors, what is installed stays as it was. Fails if it has
    /// to be tried again.
    pub fn follow(self: &Arc<Self>, catalog: &Catalog, folder: &Path) -> Result<()> {
        {
            let _reservation = self.reserve("catalogs")?;
            let found = standard::catalog::read(folder).diagnostics;
            self.drafts
                .lock()
                .unwrap()
                .insert(catalog.address.clone(), found);
            // Its problems are already known, and they are told with the certification.
            let _ = catalog::read_again(&self.store, &self.paths, catalog);
        }
        self.events.changed("library");
        let index = catalog::saved(&self.paths, catalog);
        for entry in index.into_iter().flat_map(|index| index.entries) {
            let Some(installed) = install::read(&self.paths, &entry.key) else {
                continue;
            };
            if installed.catalog != catalog.address
                || installed.rejected.as_ref() == Some(&entry.version)
                || entry.check().is_err()
                || install::is_same(&self.paths, &entry.key, &installed, &entry)
            {
                continue;
            }
            exam::refuse_open(&self.store, Some(&entry.key))?;
            let reservation = self.reserve(&entry.key)?;
            // Its result is in the record.
            let _ = self.bring(&reservation, &catalog.address, &entry);
            drop(reservation);
            self.events.changed("library");
        }
        Ok(())
    }

    /// Where the author has a certification, and what the standard says of it. Null if it comes from
    /// another place.
    pub(crate) fn draft(&self, installed: &Installed, language: &str) -> Value {
        if !is_own(installed) {
            return Value::Null;
        }
        let language = Language::from_tag(language).unwrap_or_default();
        let drafts = self.drafts.lock().unwrap();
        // What is wrong in another certification is told with it.
        let matters = |found: &&Diagnostic| {
            certification_of(&found.file).is_none_or(|name| name == installed.id)
        };
        let mut found: Vec<_> = drafts
            .get(&installed.catalog)
            .into_iter()
            .flatten()
            .filter(matters)
            .collect();
        found.sort_by_key(|found| !found.is_error());
        let found = found.into_iter().map(|found| {
            json!({
                "file": found.file,
                "line": found.line,
                "text": found.message(language).to_string(),
                "is-error": found.is_error(),
            })
        });
        json!({ "folder": installed.catalog, "problems": found.collect::<Vec<_>>() })
    }

    /// Tries the exercises of a catalog, one by one, and tells how each one goes. `wanted` is a
    /// certification, or one of its exercises after a `/`. Returns whether all that could be tried went
    /// well.
    pub fn try_all(
        self: &Arc<Self>,
        folder: &Path,
        wanted: Option<&str>,
        mut say: impl FnMut(&str),
    ) -> Result<bool> {
        let folder = fs::canonicalize(folder)?;
        let address = folder.to_string_lossy();
        // Windows adds this to the paths that it completes.
        let address = address.strip_prefix(r"\\?\").unwrap_or(&address);
        let (address, _) = source::parse(address)?;
        let find = || -> Result<_> {
            let mut catalogs = catalog::list(&self.store)?.into_iter();
            Ok(catalogs.find(|one| one.address == address))
        };
        match find()? {
            Some(catalog) => catalog::read_again(&self.store, &self.paths, &catalog)?,
            None => self.link(&address)?,
        }
        let (wanted, exercise) = match wanted {
            Some(wanted) => wanted
                .split_once('/')
                .map_or((Some(wanted), None), |(one, two)| (Some(one), Some(two))),
            None => (None, None),
        };
        let index = find()?.and_then(|catalog| catalog::saved(&self.paths, &catalog));
        let is_wanted = |id: &str| wanted.is_none_or(|wanted| wanted == id);
        let (mut found, mut tried, mut failed, mut broken) = (0, 0, 0, 0);
        let (entries, unreadable) =
            index.map_or_else(Default::default, |index| (index.entries, index.unreadable));
        for one in unreadable.iter().filter(|one| is_wanted(&one.id)) {
            broken += 1;
            say(&format!("broken    {}", one.id));
            for problem in list(&one.view("en")["problems"]) {
                let text = |name: &str| problem[name].as_str().unwrap_or_default();
                say(&format!(
                    "     {}:{}: {}",
                    text("file"),
                    problem["line"],
                    text("text")
                ));
            }
        }
        for entry in entries.into_iter().filter(|entry| is_wanted(&entry.id)) {
            self.install(&entry.key)?;
            self.wait();
            let content = self.content(&entry.key, "en")?;
            for (id, declared) in library::sorted(&content.resolved, "exercises", |_| true) {
                if exercise.is_some_and(|wanted| wanted != id) {
                    continue;
                }
                found += 1;
                let problems = support::problems(&content.resolved, declared, &self.environments);
                let name = format!("{}/{id}", entry.id);
                if !problems.is_empty() {
                    say(&format!("skipped   {name}: {}", problems.join(", ")));
                    continue;
                }
                tried += 1;
                let mut is_right = self.try_one(&content, id, None, &name, &mut say)?;
                // Another one can leave the same, and it has to be of use too.
                for after in order::other_ways(&content.resolved["exercises"], id)? {
                    let name = format!("{name}, after {after}");
                    is_right &= self.try_one(&content, id, Some(&after), &name, &mut say)?;
                }
                failed += usize::from(!is_right);
            }
            self.delete_all_labs()?;
        }
        if found + broken == 0 {
            return Err(Error::new(Code::NotFound, wanted.unwrap_or(&address)));
        }
        say(&format!("{tried} tried, {failed} failed"));
        Ok(failed + broken == 0)
    }

    fn try_one(
        self: &Arc<Self>,
        content: &Content,
        id: &str,
        after: Option<&str>,
        name: &str,
        say: &mut impl FnMut(&str),
    ) -> Result<bool> {
        self.try_exercise(&content.key, id, "en", after)?;
        self.wait();
        let result = self.trial(content, id, after);
        let Some(state) = result["state"].as_str() else {
            let scenario = &content.resolved["exercises"][id]["scenario"];
            let place = lab::place(&content.key, scenario.as_str().unwrap_or_default());
            let problems = self.lab_problems.lock().unwrap();
            let problem = problems.get(&place).cloned().unwrap_or_default();
            let text = |name: &str| problem[name].as_str().unwrap_or_default().to_string();
            say(&format!(
                "failed    {name}: {} {}",
                text("error"),
                text("detail")
            ));
            return Ok(false);
        };
        let is_right = state != "failed";
        say(&format!("{state:9} {name}"));
        for objective in list(&result["objectives"]) {
            let title = objective["title"].as_str().unwrap_or_default();
            if objective["result"]["achieved"] == false {
                say(&format!("     not achieved by its solution: {title}"));
                for reason in list(&objective["result"]["reasons"]) {
                    say(&format!("       {reason}"));
                }
            }
            if objective["before"] == true {
                say(&format!("     already achieved at the beginning: {title}"));
            }
        }
        Ok(is_right)
    }

    /// Waits until nothing is happening.
    pub(crate) fn wait(&self) {
        while self.is_busy() {
            thread::sleep(PAUSE / 10);
        }
    }

    fn delete_all_labs(self: &Arc<Self>) -> Result<()> {
        for lab in lab::all(&self.paths)? {
            self.delete_lab(&lab.id)?;
        }
        self.wait();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_change_in_the_files_is_noticed() {
        let folder = std::env::temp_dir().join(format!("author-{}", crate::paths::unique()));
        let lessons = folder.join(CERTIFICATIONS).join("one/lessons");
        fs::create_dir_all(&lessons).unwrap();
        fs::write(lessons.join("a.md"), "a").unwrap();
        let first = mark(&folder);
        assert_eq!(mark(&folder), first);
        fs::write(lessons.join("a.md"), "ab").unwrap();
        let second = mark(&folder);
        assert_ne!(second, first);
        // Something else in the folder does not matter.
        fs::write(folder.join("notes.txt"), "").unwrap();
        assert_eq!(mark(&folder), second);
        fs::remove_file(lessons.join("a.md")).unwrap();
        assert_ne!(mark(&folder), second);
        fs::remove_dir_all(folder).unwrap();
    }

    /// In Windows, one that does not need any permission.
    fn link(to: &Path, from: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, from).unwrap();
        #[cfg(windows)]
        {
            let mut command = std::process::Command::new("cmd");
            command.args(["/c", "mklink", "/J"]).args([from, to]);
            assert!(command.output().unwrap().status.success());
        }
    }

    #[test]
    fn a_link_is_noticed_without_following_it() {
        let folder = std::env::temp_dir().join(format!("author-{}", crate::paths::unique()));
        let own = folder.join(CERTIFICATIONS).join("one");
        let other = folder.join("other");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(&other).unwrap();
        let before = mark(&folder);
        link(&other, &own.join("other"));
        let with_link = mark(&folder);
        assert_ne!(with_link, before);
        fs::write(other.join("a.md"), "a").unwrap();
        assert_eq!(mark(&folder), with_link);
        // Following these ones would have no end.
        link(&folder.join(CERTIFICATIONS), &own.join("first"));
        link(&folder.join(CERTIFICATIONS), &own.join("second"));
        assert_ne!(mark(&folder), with_link);
        fs::remove_dir_all(folder).unwrap();
    }
}
