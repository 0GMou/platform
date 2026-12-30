//! What whoever writes a certification needs: to see each change as soon as it is saved, and to try all
//! its exercises at once.

use std::collections::BTreeMap;
use std::fs::{self, Metadata};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use standard::catalog::{CATALOG, CERTIFICATIONS};
use standard::certification::list;
use standard::diagnostic::{Diagnostic, Language};

use crate::app::{App, CATALOGS};
use crate::catalog::folder::certification_of;
use crate::catalog::index::Entry;
use crate::catalog::source::{self, Source};
use crate::catalog::{self, Catalog};
use crate::engine::order;
use crate::error::{Code, Error, Result};
use crate::install::{self, Installed};
use crate::labs::lab::{self, Lab};
use crate::labs::support;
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
    // Nor what a link leads to, which can be a folder that has the link inside. What a folder says of its files is
    // enough, and asking each of them is what takes long in Windows.
    fn look(path: &Path, data: io::Result<Metadata>, hasher: &mut DefaultHasher) {
        let Ok(data) = data else {
            return;
        };
        path.hash(hasher);
        // What a folder says of another one, such as when it changed, can be late in Windows.
        if data.is_symlink() {
            fs::read_link(path).ok().hash(hasher);
        } else if data.is_dir() {
            let entries = fs::read_dir(path).into_iter().flatten().flatten();
            let mut entries: Vec<_> = entries.map(|one| (one.path(), one.metadata())).collect();
            entries.sort_by(|(one, _), (other, _)| one.cmp(other));
            for (path, data) in entries {
                look(&path, data, hasher);
            }
        } else {
            (data.len(), data.modified().ok()).hash(hasher);
        }
    }
    let mut hasher = DefaultHasher::new();
    for name in [CATALOG, CERTIFICATIONS] {
        let path = catalog.join(name);
        look(&path, fs::symlink_metadata(&path), &mut hasher);
    }
    hasher.finish()
}

impl App {
    /// Installs again what changes in the catalogs that are folders of this computer, while the
    /// application is open.
    pub fn watch_folders(self: &Arc<Self>) {
        let app = self.clone();
        thread::spawn(move || {
            // By address: the last look and, once what was in it has been read, what waits to be installed.
            let mut seen: BTreeMap<String, (u64, Option<Vec<Entry>>)> = BTreeMap::new();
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
                    let (last, waiting) = seen.entry(catalog.address.clone()).or_default();
                    if *last != now {
                        (*last, *waiting) = (now, None);
                        continue;
                    }
                    // What is busy now is tried in the next look.
                    *waiting = match waiting.take() {
                        None => app.follow(&catalog, &folder).ok(),
                        Some(entries) => Some(app.bring_changes(&catalog, entries)),
                    };
                }
            }
        });
    }

    /// Reads a folder that has changed, and installs what is new in it. With errors, what is installed
    /// stays as it was. Returns what has to wait, and fails if it has to be read again.
    pub fn follow(self: &Arc<Self>, catalog: &Catalog, folder: &Path) -> Result<Vec<Entry>> {
        {
            let _reservation = self.reserve(CATALOGS)?;
            let found = standard::catalog::read(folder).diagnostics;
            self.drafts
                .lock()
                .unwrap()
                .insert(catalog.address.clone(), found);
            // Its problems are already known, and they are told with the certification.
            let check = || self.check_download(CATALOGS);
            let _ = catalog::read_again(&self.store, &self.paths, catalog, &check);
        }
        self.events.changed("library");
        let index = catalog::saved(&self.paths, catalog);
        Ok(self.bring_changes(catalog, index.map_or_else(Vec::new, |index| index.entries)))
    }

    /// Installs again those that have changed. Returns the ones that have to wait, because of an exam or of
    /// what is being done with them.
    fn bring_changes(self: &Arc<Self>, catalog: &Catalog, entries: Vec<Entry>) -> Vec<Entry> {
        let mut waiting = Vec::new();
        for entry in entries {
            let Some(installed) = install::read(&self.paths, &entry.key) else {
                continue;
            };
            if installed.catalog != catalog.address
                || installed.rejected.as_ref() == Some(&entry.version)
                || entry.check().is_err()
            {
                continue;
            }
            // First of all: looking at whether they are the same reads all their files.
            if exam::refuse_open(&self.store, Some(&entry.key)).is_err() {
                waiting.push(entry);
                continue;
            }
            if install::is_same(&self.paths, &entry.key, &installed, &entry) {
                continue;
            }
            let Ok(reservation) = self.reserve(&entry.key) else {
                waiting.push(entry);
                continue;
            };
            // Its result is in the record.
            let _ = self.bring(&reservation, &catalog.address, &entry);
            drop(reservation);
            self.events.changed("library");
        }
        waiting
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
        let check = || self.check_download(CATALOGS);
        match find()? {
            Some(catalog) => catalog::read_again(&self.store, &self.paths, &catalog, &check)?,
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
            let mut exercises = library::sorted(&content.resolved, "exercises", |_| true);
            exercises.retain(|(id, _)| exercise.is_none_or(|wanted| wanted == *id));
            // While a lab exists, all the disk that it can take is kept for it. So the one of each scenario goes away
            // before the next one is made.
            exercises.sort_by_key(|(_, declared)| declared["scenario"].as_str());
            for together in
                exercises.chunk_by(|one, other| one.1["scenario"] == other.1["scenario"])
            {
                for &(id, declared) in together {
                    found += 1;
                    let problems =
                        support::problems(&content.resolved, declared, &self.environments);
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
                self.delete_labs_if(|lab| lab.scenario == together[0].1["scenario"])?;
            }
            self.delete_labs_if(|_| true)?;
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

    fn delete_labs_if(self: &Arc<Self>, is_one: impl Fn(&Lab) -> bool) -> Result<()> {
        for lab in lab::all(&self.paths)?.into_iter().filter(is_one) {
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
