//! What each address of the application answers, and who can ask.

use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use serde_json::{Value, json};
use standard::SUPPORTED_STANDARD;
use standard::certification::list;
use web_server::{Body, Request, Response};

use crate::app::App;
use crate::embedded::{self, BRAND, languages};
use crate::error::{Code, Error, Result};
use crate::labs::{cml, own};
use crate::paths;
use crate::system::permission;
use crate::{activity, attempts, backup, exam, exercise, install, practice, progress};

/// The secret, in the address that opens the application.
const SESSION: &str = "session";
/// And as a cookie. The browser shares them between all the programs of `127.0.0.1`, whatever their port
/// is, and keeps them after they end, so its name says whose it is and the folder of its data. With the
/// port, which is another one in each run, they would pile up.
const COOKIE: &str = "platform-session";
const PAGE: &str = "index.html";
/// The most that the page sends, apart from a copy of the data.
const CONTENT_LIMIT: u64 = 4 * 1024 * 1024;
const COPY_LIMIT: u64 = 512 * 1024 * 1024;
/// How often a page without events is checked to be still there.
pub const HEARTBEAT: Duration = Duration::from_secs(15);

/// The page only loads what the application itself serves.
const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    img-src 'self'; media-src 'self'; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; \
    frame-ancestors 'none'";
/// A file of a certification cannot run anything, even when it is opened alone.
const CONTENT_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

pub struct Server {
    pub app: Arc<App>,
    pub port: u16,
    /// Secret that only the page opened by the application knows.
    pub session: String,
    pub heartbeat: Duration,
}

impl Server {
    /// Address that opens the application with permission to use it.
    pub fn entry(&self) -> String {
        format!("http://127.0.0.1:{}/?{SESSION}={}", self.port, self.session)
    }

    /// Name of the cookie. Each run of a folder replaces that of the one before.
    pub fn cookie(&self) -> String {
        format!("{COOKIE}-{}", self.app.paths.id)
    }

    pub fn respond(&self, request: &Request) -> Response {
        let response = answer(|| self.route(request));
        let has = |name| response.headers.iter().any(|(known, _)| *known == name);
        let (policy, cache) = (has("Content-Security-Policy"), has("Cache-Control"));
        let mut response = response
            .with("X-Content-Type-Options", "nosniff")
            .with("Referrer-Policy", "no-referrer")
            .with("Cross-Origin-Resource-Policy", "same-origin");
        if !policy {
            response = response.with("Content-Security-Policy", PAGE_POLICY);
        }
        if !cache {
            response = response.with("Cache-Control", "no-store");
        }
        response
    }

    fn route(&self, request: &Request) -> Result<Response> {
        self.admit(request)?;
        let path: Vec<&str> = request.path.iter().map(String::as_str).collect();
        if let (true, Some(session)) = (path.is_empty(), request.query(SESSION)) {
            return self.start_session(session);
        }
        // The interface itself has no data, so it can explain that the session is missing.
        let has_session = request.cookie(&self.cookie()) == Some(&self.session);
        match path.as_slice() {
            ["api" | "cards" | "content", ..] if !has_session => Err(Code::NoSession.into()),
            ["api", path @ ..] => self.api(request, path),
            ["cards", catalog, name] => self.card(catalog, name),
            // An attempt shows the files of its own version.
            ["content", key, "versions", version, path @ ..] => {
                self.content(key, Some(version), &path.join("/"), request)
            }
            ["content", key, path @ ..] => self.content(key, None, &path.join("/"), request),
            // The page also has to speak without a session.
            ["locales"] => {
                let known = json!(languages().collect::<Vec<_>>());
                Ok(Response::new(kind(".json"), known.to_string()))
            }
            path => Ok(interface(&path.join("/"))),
        }
    }

    /// Rejects what another page, open in the same browser, could send.
    fn admit(&self, request: &Request) -> Result<()> {
        let refuse = |detail: &str| Err(Error::new(Code::NoSession, detail));
        let host = request.header("host").unwrap_or_default();
        let own = format!("127.0.0.1:{}", self.port);
        if host != own {
            return refuse("host");
        }
        let changes = request.method != "GET";
        let origin = request.header("origin");
        if changes && origin != Some(&format!("http://{own}")) {
            return refuse("origin");
        }
        // Another program of `127.0.0.1` is the same site for the browser, so its pages send the cookie.
        // They cannot read the answers, but they could use up the connections. Any page can have a link
        // to this one.
        let from = request.header("sec-fetch-site").unwrap_or("none");
        let first = request.path.first().map_or("", String::as_str);
        let is_link = request.header("sec-fetch-mode") == Some("navigate")
            && !matches!(first, "api" | "cards" | "content");
        if !matches!(from, "same-origin" | "none") && !is_link {
            return refuse("site");
        }
        Ok(())
    }

    /// Changes the secret of the address for a cookie, so that it does not stay in the history.
    fn start_session(&self, session: &str) -> Result<Response> {
        if session != self.session {
            return Ok(interface(PAGE));
        }
        let cookie = format!(
            "{}={session}; HttpOnly; SameSite=Strict; Path=/",
            self.cookie()
        );
        let response = Response {
            status: 303,
            ..Response::new("text/plain", "")
        };
        Ok(response.with("Location", "/").with("Set-Cookie", cookie))
    }

    fn api(&self, request: &Request, path: &[&str]) -> Result<Response> {
        let app = &self.app;
        let language = request.query("language").unwrap_or("en");
        app.speak(language);
        let body = || -> Result<Value> {
            let content = request.content.read(CONTENT_LIMIT)?;
            Ok(serde_json::from_slice(&content)?)
        };
        let number = |text: &str| -> Result<i64> {
            text.parse().map_err(|_| Error::new(Code::NotFound, text))
        };
        let result = match (request.method.as_str(), path) {
            ("GET", ["state"]) => json!({
                "brand": { "name": BRAND["name"], "guide": BRAND["guide"] },
                "version": env!("CARGO_PKG_VERSION"),
                "newer-version": app.newer(),
                "standard": SUPPORTED_STANDARD,
                "repository": BRAND["repository"],
                "languages": languages().collect::<Vec<_>>(),
                "settings": app.settings()?,
                "warnings": app.warnings(),
                "has-permission": permission::is_given(&app.paths),
                "folder": app.paths.data.parent().map(|folder| folder.display().to_string()),
            }),
            ("PATCH", ["settings"]) => {
                app.change_settings(&body()?)?;
                app.settings()?
            }
            ("GET", ["events"]) => return Ok(self.events()),
            ("GET", ["activity"]) => json!(activity::list(&app.store)?),
            ("POST", ["close"]) => {
                app.close();
                done(())
            }

            ("POST", ["erase"]) => done(app.start_erasing()?),

            ("GET", ["catalogs"]) => app.catalogs(language)?,
            ("POST", ["catalogs"]) => done(app.link(text(&body()?, "address")?)?),
            ("POST", ["catalogs", "refresh"]) => done(app.refresh()?),
            ("DELETE", ["catalogs", key]) => done(app.unlink(key)?),

            ("GET", ["certifications"]) => app.library(language)?,
            ("GET", ["certifications", key]) => app.certification(key, language)?,
            ("PATCH", ["certifications", key]) => {
                done(app.set_content_language(key, &body()?["language"])?)
            }
            ("DELETE", ["certifications", key]) => done(app.remove(key)?),
            ("POST", ["certifications", key, "install"]) => done(app.install(key)?),
            ("POST", ["certifications", key, "roll-back"]) => done(app.roll_back(key)?),
            ("GET", ["certifications", key, "lessons", lesson]) => {
                progress::lesson(&app.store, &app.content(key, language)?, lesson)?
            }
            ("PUT", ["certifications", key, "lessons", lesson]) => {
                let read = body()?["read"] == true;
                progress::lesson(&app.store, &app.content(key, language)?, lesson)?;
                done(progress::set_read(&app.store, key, lesson, read)?)
            }
            ("POST", ["certifications", key, "sets", set]) => {
                exam::refuse_open(&app.store, Some(key))?;
                let content = app.content(key, language)?;
                json!({ "id": practice::start(&app.store, &content, set)? })
            }
            ("GET", ["certifications", key, "exercises", id]) => app.exercise(key, id, language)?,
            ("POST", ["certifications", key, "exercises", id]) => {
                let body = body()?;
                let accepts_cost = body["accepts-cost"] == true;
                done(app.open_exercise(
                    key,
                    id,
                    language,
                    body["attempt"].as_i64(),
                    accepts_cost,
                )?)
            }
            ("POST", ["certifications", key, "scenarios", id]) => {
                json!({ "exercise": app.open_practice(key, id, language)? })
            }

            ("POST", ["certifications", key, "exercises", id, "test"]) => {
                done(app.try_exercise(key, id, language, None)?)
            }
            ("GET", ["certifications", key, "exams", id]) => app.exam(key, id, language)?,
            ("POST", ["certifications", key, "exams", id]) => {
                let repeated = body()?["attempt"].as_i64();
                json!({ "id": app.open_exam(key, id, language, repeated)? })
            }
            ("GET", ["exam"]) => app.open_exam_summary()?,

            ("GET", ["connections"]) => app.connections()?,
            ("GET", ["connections", name]) => done(app.check_connection(name)?),
            ("PUT", ["connections", name]) => done(app.connect(name, &body()?)?),
            ("DELETE", ["connections", name]) => done(app.disconnect(name)?),
            ("GET", ["connections", name, "balance"]) => app.balance(name)?,
            ("GET", ["connections", name, "lost"]) => app.lost_labs(name)?,
            ("DELETE", ["connections", name, "lost", id]) => done(app.delete_lost(name, id)?),
            ("POST", ["connections", cml::NAME, "install"]) => {
                done(app.install_simulator(text(&body()?, "folder")?)?)
            }

            ("POST", ["hyper-v"]) => json!({ "next": app.prepare_hyper_v()? }),
            ("GET", ["labs"]) => app.labs()?,
            ("DELETE", ["labs", id]) => done(app.delete_lab(id)?),
            ("POST", ["labs", id, "forget"]) => done(app.forget_lab(id)?),
            ("POST", ["labs", id, "machines", machine, "restart"]) => {
                done(app.press_power(id, machine)?)
            }
            ("POST", ["labs", id, "machines", machine, "pages", page]) => {
                app.open_page(id, machine, page)?
            }
            ("POST", ["labs", id, "power"]) => {
                done(app.change_power(id, text(&body()?, "power")?)?)
            }
            ("POST", ["labs", id, "machines", machine, "screen"]) => {
                done(app.show_screen(id, machine)?)
            }
            ("POST", ["labs", id, "grade"]) => done(app.grade(id)?),
            ("POST", ["labs", id, "entry"]) => json!(app.enter_space(id)?),
            ("POST", ["labs", id, "resources"]) => {
                let body = body()?;
                let names = list(&body["resources"])
                    .iter()
                    .map(|one| Ok((text(one, "kind")?.to_string(), text(one, "id")?.to_string())));
                let names = names.collect::<Result<Vec<_>>>()?;
                done(app.claim_resources(id, &names, body["own"] == true)?)
            }
            ("POST", ["labs", id, "points"]) => done(app.save_point(id, text(&body()?, "title")?)?),
            ("POST", ["labs", id, "points", point]) => done(app.restore_point(id, point)?),
            ("DELETE", ["labs", id, "points", point]) => done(app.remove_point(id, point)?),
            ("DELETE", ["images", id]) => done(app.remove_image(id)?),
            ("GET", ["own-images"]) => app.own_images(language)?,
            ("PUT", ["own-images", key, image]) => {
                done(app.choose_image(key, image, text(&body()?, "path")?)?)
            }
            ("DELETE", ["own-images", key, image]) => done(app.leave_image(key, image)?),
            ("GET", ["learner-data"]) => app.learner_data(language)?,
            ("PUT", ["learner-data", key, id]) => {
                done(app.give_data(key, id, text(&body()?, "value")?)?)
            }
            ("DELETE", ["learner-data", key, id]) => done(app.forget_data(key, id)?),
            ("POST", ["files"]) => {
                let body = body()?;
                let endings = match body["for"].as_str() {
                    Some(cml::NAME) => cml::home::ENDINGS,
                    _ => own::ENDINGS,
                };
                own::browse(body["folder"].as_str(), endings)?
            }
            ("POST", ["cancel"]) => {
                app.cancel(text(&body()?, "place")?);
                done(())
            }

            (method, ["attempts", id, action @ ..]) if exam::is_one(&app.store, number(id)?)? => {
                self.exam(method, number(id)?, action, &body)?
            }
            ("GET", ["attempts", id]) => {
                let id = number(id)?;
                // It can have the answers of what the exam asks.
                exam::refuse_practice(&app.store, id)?;
                match exercise::is_one(&app.store, id)? {
                    true => exercise::view(&app.store, id)?,
                    false => practice::view(&app.store, id)?,
                }
            }
            ("POST", ["attempts", id, action]) => self.practice(number(id)?, action, &body)?,
            ("GET", ["progress"]) => app.progress(language)?,

            ("GET", ["backup"]) => {
                // It has the answers of the exam that is open.
                exam::refuse_unanswered(&app.store)?;
                backup::export(&app.store)?
            }
            ("POST", ["backup"]) => {
                let copy = request.content.read(COPY_LIMIT)?;
                done(app.import(&backup::from_outside(&copy)?)?)
            }
            ("GET", ["backups"]) => json!(backup::list(&app.paths)?),
            ("POST", ["backups", date]) => {
                done(app.import(&backup::read(&app.paths, number(date)?)?)?)
            }
            _ => return Err(Error::new(Code::NotFound, path.join("/"))),
        };
        Ok(as_json(&result))
    }

    /// What is asked of an attempt. Another page can have begun again what this one goes on showing, and
    /// then the number is already of the new one.
    fn asked_of(&self, id: i64, body: &dyn Fn() -> Result<Value>) -> Result<Value> {
        let body = body()?;
        attempts::refuse_other(&self.app.store, id, &body["code"])?;
        Ok(body)
    }

    /// What can be done with an attempt of practice, of questions or of an exercise.
    fn practice(&self, id: i64, action: &str, body: &dyn Fn() -> Result<Value>) -> Result<Value> {
        let store = &self.app.store;
        exam::refuse_practice(store, id)?;
        let body = self.asked_of(id, body)?;
        if exercise::is_one(store, id)? {
            match action {
                "hint" => exercise::hint(store, id)?,
                "answers" => exercise::answer(store, id, &body["answer"])?,
                "review" => exercise::review(store, id, &body["checked"])?,
                _ => return Err(Error::new(Code::NotFound, action)),
            }
            return exercise::view(store, id);
        }
        match action {
            "answers" => {
                let position = body["position"].as_u64().ok_or(Code::InvalidRequest)?;
                practice::answer(store, id, position as usize, &body["answer"])?;
            }
            "finish" => practice::finish(store, id)?,
            "repeat" => return Ok(json!({ "id": practice::repeat(store, id)? })),
            _ => return Err(Error::new(Code::NotFound, action)),
        }
        practice::view(store, id)
    }

    /// What can be done with an attempt of a mock exam. It always answers how it is left.
    fn exam(
        &self,
        method: &str,
        id: i64,
        action: &[&str],
        body: &dyn Fn() -> Result<Value>,
    ) -> Result<Value> {
        let app = &self.app;
        let body = match method {
            "GET" => Value::Null,
            _ => self.asked_of(id, body)?,
        };
        let position = || -> Result<usize> {
            let position = body["position"].as_u64().ok_or(Code::InvalidRequest)?;
            Ok(position as usize)
        };
        match (method, action) {
            // The result of another one can have the same questions.
            ("GET", []) if exam::clock(&app.store, id)?.is_none() => {
                exam::refuse_practice(&app.store, id)?;
            }
            ("GET", []) => {}
            ("DELETE", []) => {
                app.discard_exam(id)?;
                return Ok(done(()));
            }
            ("POST", ["start"]) => {
                let extra = body["extra"].as_i64().unwrap_or(0);
                app.begin_exam(id, body["whole-computer"] == true, extra)?;
            }
            ("POST", ["cut"]) => app.cut_again(id)?,
            ("POST", ["visit"]) => {
                app.visit_exam(id, position()?, body["insists"] == true)?;
            }
            ("POST", ["answers"]) => {
                app.answer_exam(id, position()?, &body["answer"])?;
            }
            ("POST", ["marks"]) => {
                app.mark_exam(id, position()?, body["marked"] == true)?;
            }
            ("POST", ["go-on"]) => app.end_rest(id)?,
            ("POST", ["restore"]) => app.restart_task(id)?,
            ("POST", ["pause"]) => app.pause_exam(id)?,
            ("POST", ["resume"]) => app.resume_exam(id)?,
            ("POST", ["finish"]) => app.hand_in(id)?,
            ("POST", ["give-up"]) => app.give_up_grading(id)?,
            ("POST", ["review"]) => exam::review(&app.store, id, &body["checked"])?,
            _ => return Err(Error::new(Code::NotFound, action.join("/"))),
        }
        app.exam_attempt(id)
    }

    /// Events for a page, for as long as it is open.
    fn events(&self) -> Response {
        let listener = self.app.events.listen();
        let heartbeat = self.heartbeat;
        let write = move |output: &mut dyn Write| loop {
            match listener.next(heartbeat) {
                Ok(event) => write!(output, "data: {event}\n\n")?,
                // It also finds out whether the page is still there.
                Err(RecvTimeoutError::Timeout) => write!(output, ":\n\n")?,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            output.flush()?;
        };
        Response {
            body: Body::Stream(Box::new(write)),
            ..Response::new("text/event-stream", "")
        }
    }

    fn card(&self, catalog: &str, name: &str) -> Result<Response> {
        if !(is_plain(catalog) && is_plain(name)) {
            return Err(Error::new(Code::NotFound, name));
        }
        file(&self.app.paths.cache.join(catalog).join(name))
    }

    fn content(
        &self,
        key: &str,
        version: Option<&str>,
        path: &str,
        request: &Request,
    ) -> Result<Response> {
        let missing = || Error::new(Code::NotFound, path);
        if !(markdown::is_open(path) && is_plain(key)) {
            return Err(missing());
        }
        let installed = install::read(&self.app.paths, key).ok_or_else(missing)?;
        // The name of a folder is never made from an address.
        let kept = installed.kept(version).ok_or_else(missing)?;
        let is_download = markdown::is_download(path);
        if is_download && !self.app.gives_file(key, version, path)? {
            return Err(missing());
        }
        let folder = install::folder(&self.app.paths, key, kept);
        let response = file(&folder.join(path))?;
        Ok(match is_download {
            true => response.with("Content-Disposition", "attachment"),
            false => response.part(request.header("range")),
        })
    }
}

fn as_json(value: &Value) -> Response {
    Response::new("application/json", value.to_string())
}

fn failure(error: &Error) -> Response {
    Response {
        status: error.code.status(),
        ..as_json(&error.view())
    }
}

/// The answer of what has nothing to say.
fn done((): ()) -> Value {
    json!({})
}

fn text<'a>(body: &'a Value, name: &str) -> Result<&'a str> {
    let text = body[name].as_str();
    text.ok_or_else(|| Error::new(Code::InvalidRequest, name))
}

fn is_plain(name: &str) -> bool {
    !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
}

/// Files of the interface. Any other address opens the page, which knows what to show.
fn interface(path: &str) -> Response {
    let found = [format!("web/{path}"), path.to_string()]
        .iter()
        .find_map(|name| embedded::file(name));
    let (path, content) = match found {
        Some(content) => (path, content),
        None => (
            PAGE,
            embedded::file("web/index.html").expect("the page is embedded"),
        ),
    };
    Response::new(kind(path), content).with("Cache-Control", "no-cache")
}

/// A file of a certification, which cannot do anything in the page.
fn file(path: &std::path::Path) -> Result<Response> {
    let content = paths::read(path).map_err(|error| Error::new(Code::NotFound, error))?;
    let kind = kind(&path.to_string_lossy());
    Ok(Response::new(kind, content)
        .with("Content-Security-Policy", CONTENT_POLICY)
        .with("Cache-Control", "no-cache"))
}

fn kind(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "vtt" => "text/vtt; charset=utf-8",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// A failure of the program itself is also an answer. Without one, the page would think that the
/// application has been closed.
fn answer(work: impl FnOnce() -> Result<Response>) -> Response {
    let response = catch_unwind(AssertUnwindSafe(work));
    let response = response.unwrap_or_else(|panic| Err(Error::from_panic(&*panic)));
    response.unwrap_or_else(|error| failure(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_of_the_program_is_also_an_answer() {
        let response = answer(|| panic!("out of its place"));
        assert_eq!(response.status, Code::Unexpected.status());
        let web_server::Body::Whole(content) = response.body else {
            panic!("it is not whole")
        };
        let said: Value = serde_json::from_slice(&content).unwrap();
        assert_eq!(said["detail"], "out of its place");
    }

    #[test]
    fn a_name_cannot_lead_out_of_its_folder() {
        assert!(is_plain("3f2a.png") && is_plain("abc"));
        for name in [
            ".", "..", ".hidden", "a/b", r"a\b", "c:a", "a b", "%2e", "ñ",
        ] {
            assert!(!is_plain(name), "{name}");
        }
    }
}
