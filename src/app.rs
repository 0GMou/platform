//! Everything the application can do, for whoever serves the interface.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::{fs, thread};

use serde_json::{Value, json};
use standard::SUPPORTED_STANDARD;
use standard::certification::strings;
use standard::diagnostic::Diagnostic;

use crate::activity::{self, Events, Task};
use crate::catalog::index::{card_texts, compatibility, is_newer, translate_needs};
use crate::catalog::{self, index::Entry, source};
use crate::connections::Connections;
use crate::embedded::{BRAND, languages};
use crate::error::{Code, Error, Result};
use crate::labs::environments::Environments;
use crate::labs::{Turns, UNDOING, given, lab, own};
use crate::library::{self, Content, Library, Record};
use crate::paths::{DATA, Paths, now};
use crate::store::{Store, VERSION};
use crate::system::{self, Cut, Desktop};
use crate::{backup, exam, exercise, install, practice, progress};

/// Settings with their initial values, as JSON.
const SETTINGS: [(&str, &str); 8] = [
    // Null follows the browser.
    ("language", "null"),
    ("theme", r#""dark""#),
    // The last one opened, which the menu keeps at hand.
    ("current-certification", "null"),
    ("automatic-updates", "false"),
    // What to do with the machines that are on: `save` or `keep`.
    ("labs-on-close", r#""save""#),
    // The environment that goes before the others.
    ("environment", "null"),
    // Memory that the labs never take, so that the computer goes on well.
    ("memory-reserve-mib", "1024"),
    // The most that the paid labs can cost in a month, in dollars. Zero is without a limit.
    ("cloud-limit", "5"),
];

pub struct App {
    pub paths: Paths,
    pub store: Arc<Store>,
    pub events: Arc<Events>,
    library: Library,
    /// What is being changed now: a certification, a lab, or everything.
    busy: Mutex<BTreeMap<String, Operation>>,
    pub(crate) environments: Environments,
    /// How to reach those that are in other computers.
    pub(crate) connections: Arc<Connections>,
    /// Only one lab at a time decides how much memory it takes.
    pub(crate) room: Mutex<()>,
    /// Each image is prepared by only one lab, and only one system is installed at a time.
    pub(crate) importing: Turns,
    /// What failed in each lab the last time.
    pub(crate) lab_problems: Mutex<BTreeMap<String, Value>>,
    /// Ports of this computer that lead to the pages of the machines.
    pub(crate) pages: Mutex<BTreeMap<String, SocketAddr>>,
    /// What the last trial of each exercise gave.
    pub(crate) trials: Mutex<BTreeMap<String, Value>>,
    /// What the standard says of the catalogs that are folders, by address.
    pub(crate) drafts: Mutex<BTreeMap<String, Vec<Diagnostic>>>,
    pub(crate) desktop: Box<dyn Desktop>,
    /// That of the last page, for what is written down without any.
    language: Mutex<String>,
    /// Only one exam is open at a time.
    pub(crate) exams: Mutex<()>,
    /// What keeps the computer without internet.
    pub(crate) cut: Mutex<Option<Box<dyn Cut>>>,
    /// Whoever cuts internet holds it while the learner is asked.
    pub(crate) cutting: Mutex<()>,
    /// Clocks that are running.
    pub(crate) exam_runs: AtomicUsize,
    /// The last exam whose clock this run has stopped to get its machines ready.
    pub(crate) held_exam: AtomicI64,
    /// What the learner has to know in any screen, by its name in the texts of the interface.
    warnings: Mutex<BTreeSet<&'static str>>,
    /// The last version of the application, if it is newer than this one.
    newer: Mutex<Option<String>>,
    pub closing: AtomicBool,
    /// Whether the learner has deleted everything, so its folder goes after the application closes.
    pub is_erased: AtomicBool,
}

const EVERYTHING: &str = "";
/// What is reserved while the catalogs are read again.
pub(crate) const CATALOGS: &str = "catalogs";

/// The most memory that can be left free, in MiB. No computer that this is for has more.
const RESERVE_LIMIT: u64 = 1024 * 1024;

/// When the data was used for the first time. It is not something that the learner chooses.
const STARTED: &str = "started";

/// The data was damaged or missing, and that of the last copy has taken its place.
const RECOVERED: &str = "recovered";
/// The record of the servers and accounts was damaged.
const NO_CONNECTIONS: &str = "no-connections";
/// What the learner does is not being copied.
const NO_COPY: &str = "no-copy";
pub const WARNINGS: [&str; 3] = [RECOVERED, NO_CONNECTIONS, NO_COPY];

/// Stage of an operation that has been asked to stop.
const CANCEL: &str = "cancel";

/// Something that is happening.
#[derive(Default)]
struct Operation {
    cancelled: bool,
    /// Name of the part of the work, and how much of it is done.
    stage: Option<(String, Option<u64>)>,
    /// Nothing is done meanwhile in the labs of what is reserved.
    alone: bool,
}

/// Whether a place is of a lab, an exam or a system of a certification.
fn is_place_of(place: &str, key: &str) -> bool {
    place.split('/').nth(1) == Some(key)
}

/// Keeps something reserved while it exists.
pub(crate) struct Reservation {
    app: Arc<App>,
    pub(crate) what: String,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.app.busy.lock().unwrap().remove(&self.what);
    }
}

impl App {
    /// Opens the data and repairs what a previous run could have left halfway.
    pub fn open(root: &Path) -> Result<Arc<Self>> {
        let paths = Paths::create(root)?;
        let connections = Arc::new(Connections::new(&paths, Box::new(system::keys::Own)));
        let environments = Environments::of_the_learner(&paths, &connections);
        App::open_with(root, environments, connections, Box::new(system::Own))
    }

    /// The same with the machines in other environments, and another way to use the computer.
    pub fn open_with(
        root: &Path,
        environments: Environments,
        connections: Arc<Connections>,
        desktop: Box<dyn Desktop>,
    ) -> Result<Arc<Self>> {
        let paths = Paths::create(root)?;
        let (store, is_recovered) = open_store(&paths)?;
        let store = Arc::new(store);
        let app = Arc::new(App {
            paths,
            store,
            events: Arc::default(),
            library: Library::default(),
            busy: Mutex::default(),
            environments,
            connections,
            room: Mutex::default(),
            importing: Turns::default(),
            lab_problems: Mutex::default(),
            pages: Mutex::default(),
            trials: Mutex::default(),
            drafts: Mutex::default(),
            desktop,
            language: Mutex::default(),
            exams: Mutex::default(),
            cut: Mutex::default(),
            cutting: Mutex::default(),
            exam_runs: AtomicUsize::new(0),
            held_exam: AtomicI64::new(0),
            warnings: Mutex::default(),
            newer: Mutex::default(),
            closing: AtomicBool::new(false),
            is_erased: AtomicBool::new(false),
        });
        // With the disk full nothing can be written, and the learner has to open it to make room. What is
        // ignored here is done in another start.
        let _ = activity::recover(&app.store);
        app.warn(RECOVERED, is_recovered);
        let aside = app.connections.repair()?;
        if let Some(aside) = &aside {
            app.warn(NO_CONNECTIONS, true);
            let _ = activity::note(&app.store, "recover", &aside.display());
        }
        install::sweep(&app.paths)?;
        let _ = library::recover(&app.store, &app.paths);
        if app.store.setting(STARTED)?.is_null() {
            for address in strings(&BRAND["catalogs"]) {
                catalog::remember(&app.store, address, None)?;
            }
            app.store.set_setting(STARTED, &json!(now()))?;
        }
        catalog::sweep(&app.store, &app.paths)?;
        app.save_copy();
        app.recover_exams()?;
        app.recover_labs(aside.is_none())?;
        Ok(app)
    }

    pub fn is_busy(&self) -> bool {
        !self.busy.lock().unwrap().is_empty()
    }

    pub(crate) fn is_reserved(&self, what: &str) -> bool {
        self.busy.lock().unwrap().contains_key(what)
    }

    /// Asks an operation to stop as soon as it can.
    pub fn cancel(&self, what: &str) {
        if let Some(operation) = self.busy.lock().unwrap().get_mut(what) {
            operation.cancelled = true;
        }
        self.set_stage(what, CANCEL, None);
    }

    pub(crate) fn cancel_all(&self) {
        let busy: Vec<_> = self.busy.lock().unwrap().keys().cloned().collect();
        for what in busy {
            self.cancel(&what);
        }
    }

    pub(crate) fn check_cancelled(&self, what: &str) -> Result<()> {
        match self.busy.lock().unwrap().get(what) {
            Some(operation) if operation.cancelled => Err(Code::Cancelled.into()),
            _ => Ok(()),
        }
    }

    /// The same for what only downloads, which has nothing to end when the application closes.
    pub(crate) fn check_download(&self, what: &str) -> Result<()> {
        match self.closing.load(Ordering::Relaxed) {
            true => Err(Code::Cancelled.into()),
            false => self.check_cancelled(what),
        }
    }

    pub(crate) fn stage(&self, what: &str) -> Value {
        let busy = self.busy.lock().unwrap();
        let view = busy.get(what).and_then(|operation| {
            let (name, percent) = operation.stage.as_ref()?;
            Some(json!({ "name": name, "percent": percent, "cancelled": operation.cancelled }))
        });
        json!(view)
    }

    pub(crate) fn set_stage(&self, what: &str, name: &str, percent: Option<u64>) {
        let stage = Some((name.to_string(), percent));
        let is_undoing = |name: &str| UNDOING.contains(&name);
        match self.busy.lock().unwrap().get_mut(what) {
            Some(operation) if operation.stage != stage => {
                let now = operation.stage.as_ref().map_or("", |(now, _)| now);
                // Of one that has been cancelled, only that it stops and what is undone are of interest.
                let is_shown = match name {
                    CANCEL => now != CANCEL && !is_undoing(now),
                    _ => !operation.cancelled || is_undoing(name),
                };
                if !is_shown {
                    return;
                }
                operation.stage = stage;
            }
            _ => return,
        }
        self.events
            .send(&json!({ "type": "stage", "place": what, "name": name, "percent": percent }));
    }

    pub(crate) fn set_progress(&self, what: &str, percent: u64) {
        let name = match self.busy.lock().unwrap().get(what) {
            Some(Operation {
                stage: Some((name, _)),
                ..
            }) => name.clone(),
            _ => return,
        };
        self.set_stage(what, &name, Some(percent));
    }

    pub(crate) fn reserve(self: &Arc<Self>, what: &str) -> Result<Reservation> {
        let mut busy = self.busy.lock().unwrap();
        let is_closing = self.closing.load(Ordering::Relaxed);
        let blocked =
            is_closing || busy.contains_key(EVERYTHING) || (what == EVERYTHING && !busy.is_empty());
        let mut others = busy.iter();
        let is_closed = others.any(|(name, other)| other.alone && is_place_of(what, name));
        if blocked || is_closed || busy.contains_key(what) {
            return Err(Error::new(Code::Busy, what));
        }
        busy.insert(what.to_string(), Operation::default());
        Ok(Reservation {
            app: self.clone(),
            what: what.to_string(),
        })
    }

    /// Reserves a certification when nothing is being done in its labs, and keeps it so.
    fn reserve_alone(self: &Arc<Self>, key: &str) -> Result<Reservation> {
        let reservation = self.reserve(key)?;
        let mut busy = self.busy.lock().unwrap();
        let place = busy.keys().find(|place| is_place_of(place, key)).cloned();
        if let (None, Some(operation)) = (&place, busy.get_mut(key)) {
            operation.alone = true;
        }
        // Whoever gives up needs it to leave what it had reserved.
        drop(busy);
        match place {
            Some(place) => Err(Error::new(Code::Busy, place)),
            None => Ok(reservation),
        }
    }

    /// Runs an operation and leaves it in the record.
    pub(crate) fn record(
        self: &Arc<Self>,
        kind: &str,
        subject: &str,
        work: impl FnOnce(&Task) -> Result<()>,
    ) -> Result<()> {
        let task = Task::start(&self.store, &self.events, kind, subject);
        #[cfg(windows)]
        let _awake = crate::system::awake::Awake::start();
        // A failure of the program itself does not leave the operation without an end.
        let result = catch_unwind(AssertUnwindSafe(|| work(&task)));
        let result = result.unwrap_or_else(|panic| Err(Error::from_panic(&*panic)));
        let result = result.map_err(|error| Error {
            detail: task.cover(&error.detail),
            ..error
        });
        task.finish(&result);
        self.events.changed("library");
        result
    }

    // Settings.

    pub fn settings(&self) -> Result<Value> {
        let mut settings = json!({});
        for (name, initial) in &SETTINGS {
            let value = self.store.setting(name)?;
            // A copy of the data can have any.
            settings[*name] = match value.is_null() || !self.is_setting(name, &value) {
                true => serde_json::from_str(initial)?,
                false => value,
            };
        }
        Ok(settings)
    }

    fn is_setting(&self, name: &str, value: &Value) -> bool {
        match name {
            "language" => value.is_null() || languages().any(|language| value == language),
            "theme" => value == "dark" || value == "light",
            "current-certification" => value.is_null() || value.is_string(),
            "automatic-updates" => value.is_boolean(),
            "labs-on-close" => value == "save" || value == "keep",
            "memory-reserve-mib" => value.as_u64().is_some_and(|mib| mib <= RESERVE_LIMIT),
            "cloud-limit" => value.as_u64().is_some_and(|limit| limit <= 10_000),
            "environment" => {
                let mut names = self.environments.iter().map(|one| one.name());
                value.is_null() || names.any(|name| value == name)
            }
            _ => false,
        }
    }

    /// Remembers in which language a page is seen.
    pub fn speak(&self, language: &str) {
        let mut known = self.language.lock().unwrap();
        if *known != language {
            *known = language.to_string();
        }
    }

    /// The language of the interface. Without any page yet, it is the one that the learner has chosen.
    pub(crate) fn language(&self) -> String {
        let known = self.language.lock().unwrap().clone();
        let chosen = || {
            self.settings().ok()?["language"]
                .as_str()
                .map(str::to_string)
        };
        match known.is_empty() {
            true => chosen().unwrap_or_default(),
            false => known,
        }
    }

    pub fn change_settings(&self, changes: &Value) -> Result<()> {
        for (name, value) in changes.as_object().into_iter().flatten() {
            if !self.is_setting(name, value) {
                return Err(Error::new(Code::InvalidRequest, name));
            }
            self.store.set_setting(name, value)?;
        }
        // The settings are already saved, and what is spent is told again when it is counted.
        let _ = self.tell_budget();
        self.events.changed("settings");
        Ok(())
    }

    // Catalogs.

    /// Catalogs with the state of each certification.
    pub fn catalogs(&self, language: &str) -> Result<Value> {
        let mut result = Vec::new();
        let records = library::records(&self.store)?;
        let chosen = |key: &str| {
            let record = records.iter().find(|record| record.key == key);
            record.and_then(|record| record.language.as_deref())
        };
        for catalog in catalog::list(&self.store)? {
            let index = catalog::saved(&self.paths, &catalog);
            let entries = index.iter().flat_map(|index| &index.entries);
            let cards = entries.map(|entry| {
                let language = chosen(&entry.key).unwrap_or(language);
                self.card(&catalog.key, entry, language)
            });
            let cards: Vec<_> = cards.collect();
            let unreadable = index.iter().flat_map(|index| &index.unreadable);
            let unreadable: Vec<_> = unreadable.map(|one| one.view(language)).collect();
            let partial = || Code::UnreadableEntries.name().to_string();
            let partial = (!unreadable.is_empty()).then(partial);
            let problem = catalog.problem.or(partial);
            result.push(json!({
                "key": catalog.key,
                "address": catalog.address,
                "refreshed": catalog.refreshed,
                "problem": problem,
                "language": index.as_ref().map(|index| &index.language),
                "title": index.as_ref().map(|index| &index.title),
                "description": index.as_ref().map(|index| &index.description),
                "certifications": cards,
                "unreadable": unreadable,
            }));
        }
        Ok(Value::Array(result))
    }

    fn card(&self, catalog: &str, entry: &Entry, language: &str) -> Value {
        let installed = install::read(&self.paths, &entry.key);
        let mut card = entry.card.clone();
        let texts = card_texts(&card, language);
        card["title"] = texts["title"].clone();
        card["description"] = texts["description"].clone();
        // `language` is the one in which it was written.
        let shown = texts["language"].as_str().unwrap_or_default();
        translate_needs(&mut card, shown);
        card["shown-in"] = json!(shown);
        card["key"] = json!(entry.key);
        for image in card["images"].as_array_mut().into_iter().flatten() {
            let notice = &image["license"]["notice"];
            if let Some(notice) = notice
                .as_str()
                .map(|text| markdown::render(text, &entry.key))
            {
                image["license"]["notice"] = json!(notice);
            }
        }
        card["image"] = catalog::card_address(&self.paths, catalog, entry);
        card["size"] = json!(entry.size());
        card["compatibility"] = json!(compatibility(&entry.standard));
        card["supported-standard"] = json!(SUPPORTED_STANDARD);
        card["installed"] = json!(installed.as_ref().map(library::version_state));
        card["update"] = json!(
            installed.is_some_and(|installed| is_newer(&entry.version, &installed.current.version))
        );
        card["busy"] = json!(self.is_reserved(&entry.key));
        card
    }

    pub fn link(self: &Arc<Self>, address: &str) -> Result<()> {
        let subject = source::parse(address).map_or(address.to_string(), |(address, _)| address);
        self.record("link", &subject, |_| {
            let check = || self.check_download(CATALOGS);
            catalog::link(&self.store, &self.paths, address, &check)
        })
    }

    pub fn unlink(self: &Arc<Self>, key: &str) -> Result<()> {
        let catalogs = catalog::list(&self.store)?;
        let catalog = catalogs.into_iter().find(|catalog| catalog.key == key);
        let catalog = catalog.ok_or_else(|| Error::new(Code::NotFound, key))?;
        self.record("unlink", &catalog.address, |_| {
            catalog::unlink(&self.store, &self.paths, key)
        })
    }

    /// Reads the catalogs again and, if the learner wants, installs what is new.
    pub fn refresh(self: &Arc<Self>) -> Result<()> {
        let reservation = self.reserve(CATALOGS)?;
        let app = self.clone();
        thread::spawn(move || {
            // One catalog without connection does not prevent updating from the others. What fails
            // stays in the record.
            let _ = app.record("refresh", "", |task| {
                let check = || app.check_download(CATALOGS);
                catalog::refresh(&app.store, &app.paths, task, &check)
            });
            let settings = app.settings();
            if settings.is_ok_and(|settings| settings["automatic-updates"] == true) {
                let _ = app.update_all();
            }
            drop(reservation);
            app.events.changed("library");
        });
        Ok(())
    }

    fn update_all(self: &Arc<Self>) -> Result<()> {
        for catalog in catalog::list(&self.store)? {
            let index = catalog::saved(&self.paths, &catalog);
            for entry in index.into_iter().flat_map(|index| index.entries) {
                self.check_download(CATALOGS)?;
                let Some(installed) = install::read(&self.paths, &entry.key) else {
                    continue;
                };
                let rejected = installed.rejected.as_ref() == Some(&entry.version);
                let supported = compatibility(&entry.standard) == "supported";
                let in_exam = exam::refuse_open(&self.store, Some(&entry.key)).is_err();
                if is_newer(&entry.version, &installed.current.version)
                    && supported
                    && !rejected
                    && !in_exam
                {
                    // One that is in use waits until the next time.
                    let Ok(reservation) = self.reserve(&entry.key) else {
                        continue;
                    };
                    // Its result is in the record.
                    let _ = self.bring(&reservation, &catalog.address, &entry);
                    drop(reservation);
                    self.events.changed("library");
                }
            }
        }
        Ok(())
    }

    /// Installs or updates a certification in the background.
    pub fn install(self: &Arc<Self>, key: &str) -> Result<()> {
        let (catalog, entry) = catalog::find(&self.store, &self.paths, key)?;
        entry.check()?;
        exam::refuse_open(&self.store, Some(key))?;
        let reservation = self.reserve(key)?;
        let app = self.clone();
        thread::spawn(move || {
            let _ = app.bring(&reservation, &catalog.address, &entry);
            drop(reservation);
            app.events.changed("library");
        });
        Ok(())
    }

    pub(crate) fn bring(
        self: &Arc<Self>,
        _: &Reservation,
        address: &str,
        entry: &Entry,
    ) -> Result<()> {
        let old = install::read(&self.paths, &entry.key);
        let kind = if old.is_some() { "update" } else { "install" };
        let chosen = library::record(&self.store, &entry.key).ok();
        let language = chosen.and_then(|record| record.language);
        let texts = card_texts(&entry.card, &language.unwrap_or_else(|| self.language()));
        let title = texts["title"].as_str().unwrap_or(&entry.id);
        self.record(kind, title, |task| {
            let (_, source) = source::parse(address)?;
            // Its author installs the same version again and again.
            if old.is_some_and(|old| old.current.version != entry.version) {
                backup::save(&self.store, &self.paths)?;
            }
            let check = || self.check_download(&entry.key);
            let installed = install::install(&self.paths, address, &source, entry, task, &check)?;
            self.library.sweep(&self.paths, &entry.key);
            library::add(&self.store, &entry.key, &installed)
        })
    }

    // Library.

    /// A certification with the disks that the learner has chosen for it.
    pub fn content(&self, key: &str, language: &str) -> Result<Content> {
        let mut content = self.declared_content(key, language)?;
        let folder = install::folder(&self.paths, key, &content.installed.current);
        own::put_in(&self.store, key, &folder, &mut content.resolved)?;
        given::mark(&self.connections, key, &mut content.resolved);
        Ok(content)
    }

    /// The same as it was published.
    pub(crate) fn declared_content(&self, key: &str, language: &str) -> Result<Content> {
        self.library.open(&self.store, &self.paths, key, language)
    }

    /// The title that the learner sees. Without its material, only the original one is known.
    fn title_of(&self, record: &Record) -> String {
        let content = self.declared_content(&record.key, &self.language());
        let title = content.ok().and_then(|content| {
            let title = content.resolved["certification"]["title"].as_str();
            title.map(str::to_string)
        });
        title.unwrap_or_else(|| record.title.clone())
    }

    /// Certifications of the learner, with their progress.
    pub fn library(&self, language: &str) -> Result<Value> {
        let mut items = Vec::new();
        for record in library::records(&self.store)? {
            if record.in_library {
                items.push(self.summary(&record, language)?);
            }
        }
        Ok(Value::Array(items))
    }

    fn summary(&self, record: &Record, language: &str) -> Result<Value> {
        let update = catalog::find(&self.store, &self.paths, &record.key).ok();
        let content = match self.content(&record.key, language) {
            Ok(content) => content,
            // The material is missing after recovering a copy, or it has been damaged.
            Err(error) => {
                return Ok(json!({
                    "key": record.key,
                    "title": record.title,
                    "catalog": record.catalog,
                    "problem": error.code.name(),
                    "detail": error.detail,
                    "available": update.is_some(),
                    "busy": self.is_reserved(&record.key),
                }));
            }
        };
        let overview = progress::overview(&self.store, &content, &self.environments)?;
        let mut summary = json!({});
        for name in [
            "key",
            "catalog",
            "language",
            "title",
            "description",
            "image",
            "installed",
            "modules",
            "done",
            "total",
        ] {
            summary[name] = overview[name].clone();
        }
        let blocks = overview["blocks"].as_array().into_iter().flatten();
        let blocks = blocks.map(|block| {
            json!({ "title": block["title"], "done": block["done"], "total": block["total"] })
        });
        summary["blocks"] = blocks.collect();
        let newer =
            |(_, entry): &(_, Entry)| is_newer(&entry.version, &content.installed.current.version);
        summary["update"] = json!(update.filter(newer).map(|(_, entry)| entry.version));
        summary["busy"] = json!(self.is_reserved(&record.key));
        Ok(summary)
    }

    pub fn certification(&self, key: &str, language: &str) -> Result<Value> {
        let content = self.content(key, language)?;
        let mut overview = progress::overview(&self.store, &content, &self.environments)?;
        let available = catalog::find(&self.store, &self.paths, key).ok();
        let newer = available
            .filter(|(_, entry)| is_newer(&entry.version, &content.installed.current.version));
        overview["update"] = json!(newer.map(|(_, entry)| entry.version));
        overview["busy"] = json!(self.is_reserved(key));
        overview["practices"] = self.practices(&content)?;
        overview["draft"] = self.draft(&content.installed, language);
        Ok(overview)
    }

    pub fn set_content_language(&self, key: &str, language: &Value) -> Result<()> {
        let content = self.content(key, "")?;
        let known = |language: &str| content.languages.iter().any(|known| known == language);
        match language {
            Value::Null => {}
            Value::String(language) if known(language) => {}
            _ => return Err(Error::new(Code::InvalidRequest, "language")),
        }
        library::set_language(&self.store, key, language.as_str())
    }

    pub fn roll_back(self: &Arc<Self>, key: &str) -> Result<()> {
        exam::refuse_open(&self.store, Some(key))?;
        let _reservation = self.reserve(key)?;
        let record = library::record(&self.store, key)?;
        self.record("roll-back", &self.title_of(&record), |_| {
            backup::save(&self.store, &self.paths)?;
            let installed = install::roll_back(&self.paths, key)?;
            self.library.sweep(&self.paths, key);
            library::add(&self.store, key, &installed)
        })
    }

    pub fn remove(self: &Arc<Self>, key: &str) -> Result<()> {
        exam::refuse_open(&self.store, Some(key))?;
        let _reservation = self.reserve_alone(key)?;
        let labs = lab::every(&self.paths)?;
        if labs.iter().any(|lab| lab.certification == key) {
            return Err(Error::new(Code::LabsExist, key));
        }
        let record = library::record(&self.store, key)?;
        let title = self.title_of(&record);
        self.record("remove", &title, |_| {
            install::remove(&self.paths, key)?;
            self.forget_all_data(key)?;
            library::take_out(&self.store, key, &title)
        })
    }

    // Progress.

    /// Everything done, also in certifications that are no longer in the library.
    pub fn progress(&self, language: &str) -> Result<Value> {
        let mut items = Vec::new();
        for record in library::records(&self.store)? {
            let mut attempts = practice::history(&self.store, &record.key)?;
            attempts.extend(exercise::history(&self.store, &record.key)?);
            attempts.extend(exam::history(&self.store, &record.key)?);
            attempts.sort_by_key(|attempt| std::cmp::Reverse(attempt["id"].as_i64()));
            if !record.in_library && attempts.is_empty() {
                continue;
            }
            let mut item = match record.in_library {
                true => self.summary(&record, language)?,
                false => {
                    json!({ "key": record.key, "title": record.title, "catalog": record.catalog, "removed": true })
                }
            };
            item["attempts"] = json!(attempts);
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    /// Whether the learner can have now a file of a certification.
    pub fn gives_file(&self, key: &str, version: Option<&str>, path: &str) -> Result<bool> {
        let in_exam = exam::refuse_open(&self.store, Some(key)).is_err();
        self.library.gives(&self.paths, key, version, path, in_exam)
    }

    // Copies of the data.

    /// Keeps a copy of what has changed. If it cannot, the learner has to know it.
    pub fn save_copy(&self) {
        let result = backup::save_changes(&self.store, &self.paths);
        if self.warn(NO_COPY, result.is_err()) && result.is_err() {
            Task::start(&self.store, &self.events, "copy", "").finish(&result);
        }
    }

    pub fn warnings(&self) -> Vec<&'static str> {
        let warnings = self.warnings.lock().unwrap();
        warnings.iter().copied().collect()
    }

    pub fn newer(&self) -> Option<String> {
        self.newer.lock().unwrap().clone()
    }

    pub(crate) fn set_newer(&self, version: String) {
        *self.newer.lock().unwrap() = Some(version);
        self.events.changed("settings");
    }

    /// Whether it has changed.
    pub(crate) fn warn(&self, what: &'static str, is_so: bool) -> bool {
        let mut warnings = self.warnings.lock().unwrap();
        let has_changed = match is_so {
            true => warnings.insert(what),
            false => warnings.remove(what),
        };
        drop(warnings);
        if has_changed {
            self.events.changed("settings");
        }
        has_changed
    }

    pub fn import(self: &Arc<Self>, copy: &Value) -> Result<()> {
        exam::refuse_open(&self.store, None)?;
        let _reservation = self.reserve(EVERYTHING)?;
        self.record("restore", "", |_| {
            backup::save(&self.store, &self.paths)?;
            backup::import(&self.store, copy)?;
            // Without it, the next start would put another copy in its place.
            self.store.set_setting(STARTED, &json!(now()))?;
            library::recover(&self.store, &self.paths)?;
            self.recover_exams()
        })?;
        self.events.changed("settings");
        // The copy could have been made in the middle of one.
        self.go_on_with_exam()
    }

    pub fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
        self.events.send(&json!({ "type": "closed" }));
    }
}

/// Opens the data. If the file is damaged, it is set aside and the last copy takes its place, as it does
/// if there is no file. It says whether something of that happened.
fn open_store(paths: &Paths) -> Result<(Store, bool)> {
    let file = paths.data.join(DATA);
    let open = || -> Result<Store> {
        let store = Store::open(&file)?;
        // With the disk full it is not possible, and what is opened is what makes room.
        if (1..VERSION).contains(&store.version()?) {
            let _ = backup::save(&store, paths);
        }
        store.migrate(VERSION)?;
        Ok(store)
    };
    let (store, damage) = match open() {
        Ok(store) => (store, None),
        Err(error) if is_damaged(&file) => {
            let aside = set_aside(paths, &file)?;
            (open()?, Some(format!("{error}\n{}", aside.display())))
        }
        Err(error) => return Err(error),
    };
    // Data that has not started but has copies is that of a file that was lost. A recovery that did not
    // end also leaves it like that.
    let copy = match store.setting(STARTED)?.is_null() {
        true => backup::import_last(&store, paths)?,
        false => None,
    };
    let copy = copy.map(|copy| copy.display().to_string());
    let detail: Vec<_> = [damage, copy].into_iter().flatten().collect();
    if !detail.is_empty() {
        activity::note(&store, "recover", &detail.join("\n"))?;
    }
    Ok((store, !detail.is_empty()))
}

/// Takes the file of the data away without losing it. It says where it is now.
fn set_aside(paths: &Paths, file: &Path) -> Result<PathBuf> {
    let aside = paths.data.join(format!("damaged-{}.sqlite", now()));
    fs::rename(file, &aside)?;
    for extra in ["-wal", "-shm"] {
        // The first one can have the last things that were done. In its place it would damage the new one.
        let old = paths.data.join(format!("{DATA}{extra}"));
        let mut new = aside.clone().into_os_string();
        new.push(extra);
        if fs::rename(&old, new).is_err() {
            let _ = fs::remove_file(old);
        }
    }
    Ok(aside)
}

/// Whether the file itself is wrong, and not something passing such as a full disk.
fn is_damaged(file: &Path) -> bool {
    use rusqlite::{Connection, ErrorCode, OpenFlags};
    let check = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(
        |connection| {
            connection.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
        },
    );
    match check {
        Ok(state) => state != "ok",
        Err(error) => matches!(
            error.sqlite_error_code(),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
        ),
    }
}
