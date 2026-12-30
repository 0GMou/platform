//! The page itself, in a browser: each walk goes through a part of it as a person does, with machines that only
//! exist in memory, and any error in its console is a failure. Together they have to use all of the page, so what
//! nobody walks through is a failure too.
//!
//! It needs Chrome, Chromium or Edge. `WALK=exercise cargo test --test page` only goes for one of the walks.

#[path = "common/browser.rs"]
mod browser;
mod common;

use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use browser::{Browser, PATIENCE, Page, Window};
use common::machines::{
    ACCOUNT, Bench, Fake, Made, NETWORK, ROUTER, START, Space, WRITTEN, bench, bench_with,
    bench_with_account, bench_with_windows, draft, follow, reopen_with, small_disk,
};
use common::{Catalog, open, wait, workspace};
use platform::app::App;
use platform::connections::Connections;
use platform::embedded::FILES;
use platform::engine::questions::right_answer;
use platform::exam;
use platform::labs::environments::Environments;
use platform::labs::lab::Lab;
use platform::labs::own;
use platform::labs::provider::{Cost, Power, Provider};
use platform::routes::Server;
use platform::system::keys::Secret;
use serde_json::{Value, json};
use standard::catalog::INDEX;
use web_server::{Body, Request, Response};

type Walk = fn(&Browser, &str);

const WALKS: [(&str, Walk); 16] = [
    ("library", library),
    ("lessons", lessons),
    ("questions", questions),
    ("exercise", exercise),
    ("labs", labs),
    ("exam", exam_of_questions),
    ("tasks", tasks),
    ("practices", practices),
    ("consoles", consoles),
    ("account", account),
    ("connections", connections),
    ("systems", systems),
    ("settings", settings),
    ("author", author),
    ("tabs", tabs),
    ("rare", rare),
];

/// How many go on at the same time. A part of what they do is waiting.
const TOGETHER: usize = 8;

/// Functions that nobody can walk through here, by their file and how they begin, and why.
const APART: [(&str, &str, &str); 1] = [(
    "app.js",
    "() => {}",
    "a screen can only end like that with an error, which is already a failure",
)];

#[test]
fn all_of_the_page_is_walked_through_without_any_error() {
    let browser = Browser::open(&workspace("browser"));
    let chosen = env::var("WALK").ok();
    let walks = WALKS
        .iter()
        .filter(|(name, _)| chosen.as_deref().is_none_or(|chosen| chosen == *name));
    let left = Mutex::new(walks);
    let failed = Mutex::new(Vec::new());
    let work = || {
        loop {
            let Some((name, walk)) = left.lock().unwrap().next() else {
                return;
            };
            let start = Instant::now();
            // The others go on, so that all that is wrong is known at once.
            if panic::catch_unwind(AssertUnwindSafe(|| walk(&browser, name))).is_err() {
                failed.lock().unwrap().push(name);
            }
            println!("{name}: {} ms", start.elapsed().as_millis());
        }
    };
    thread::scope(|scope| {
        for _ in 0..TOGETHER {
            scope.spawn(work);
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "{failed:?}");
    if chosen.is_none() {
        assert_all_used(&browser);
    }
}

/// Fails with the functions of the page that no walk has called.
fn assert_all_used(browser: &Browser) {
    let used = browser.used();
    let mut left = Vec::new();
    let mut apart = APART.to_vec();
    for (path, content) in FILES {
        let Some(file) = path.strip_prefix("web/js/") else {
            continue;
        };
        let content = std::str::from_utf8(content).unwrap();
        // The browser counts as JavaScript does.
        let whole: Vec<u16> = content.encode_utf16().collect();
        let mut own = used
            .iter()
            .filter(|((name, ..), _)| name == file)
            .peekable();
        if own.peek().is_none() {
            left.push(format!("{file} is not even read"));
        }
        for ((_, start, end), (name, is_used)) in own {
            let text = String::from_utf16_lossy(&whole[*start as usize..*end as usize]);
            let known = apart
                .iter()
                .position(|(own, begin, _)| *own == file && text.starts_with(begin));
            match known {
                Some(index) if !is_used => drop(apart.remove(index)),
                _ if *is_used => {}
                _ => {
                    let line = 1 + whole[..*start as usize]
                        .iter()
                        .filter(|one| **one == u16::from(b'\n'))
                        .count();
                    let first = text.lines().next().unwrap_or_default();
                    left.push(format!("web/js/{file}:{line} {name}: {first}"));
                }
            }
        }
    }
    assert!(
        left.is_empty(),
        "nobody uses {} functions:\n{}",
        left.len(),
        left.join("\n")
    );
    assert!(apart.is_empty(), "these are used: {apart:?}");
}

/// What is answered to a request of the page, such as `PUT connections/proxmox`, with what it sends and with what
/// the application would answer. It is for what cannot happen here, such as a server that nobody has.
type Between = dyn Fn(&str, &Value, &dyn Fn() -> Response) -> Response + Send + Sync;

/// Opens the page of an application in a window of its own.
fn visit(browser: &Browser, name: &str, app: &Arc<App>) -> (Window, Page) {
    visit_with(browser, name, app, |_, _, answer| answer())
}

fn visit_with(
    browser: &Browser,
    name: &str,
    app: &Arc<App>,
    between: impl Fn(&str, &Value, &dyn Fn() -> Response) -> Response + Send + Sync + 'static,
) -> (Window, Page) {
    let mut window = browser.window(name, "es");
    let page = window.open(&serve(app, Box::new(between)));
    (window, page)
}

/// Serves the page of an application. It gives the address that opens it.
fn serve(app: &Arc<App>, between: Box<Between>) -> String {
    let listener = web_server::bind(0).unwrap();
    let server = Server {
        app: app.clone(),
        port: listener.local_addr().unwrap().port(),
        session: "secret".into(),
        // How soon it finds out that a tab has been closed.
        heartbeat: Duration::from_secs(1),
    };
    let address = server.entry();
    let answer = move |request: &Request| {
        let Some(path) = request.path.strip_prefix(&["api".to_string()]) else {
            return server.respond(request);
        };
        let Ok(sent) = request.content.read(1 << 24) else {
            return Response::new("text/plain", "");
        };
        let asked = format!("{} {}", request.method, path.join("/"));
        let body = serde_json::from_slice(&sent).unwrap_or_default();
        // It can only be read once.
        let request = Request {
            method: request.method.clone(),
            path: request.path.clone(),
            query: request.query.clone(),
            headers: request.headers.clone(),
            content: sent.into(),
        };
        between(&asked, &body, &|| server.respond(&request))
    };
    thread::spawn(move || web_server::serve(listener, answer));
    address
}

fn say(status: u16, content: &Value) -> Response {
    Response {
        status,
        ..Response::new("application/json", content.to_string())
    }
}

/// The same answer with something else in it.
fn changed(answer: Response, change: impl FnOnce(&mut Value)) -> Response {
    let Body::Whole(content) = answer.body else {
        panic!("it does not end");
    };
    let mut content = serde_json::from_slice(&content).unwrap();
    change(&mut content);
    say(answer.status, &content)
}

/// The text of a Markdown, as it is read.
fn plain(text: &str) -> String {
    let text = markdown::revealed(text);
    let mut plain = String::new();
    let mut rest = text.as_str();
    // Of an image, its description.
    while let Some((before, image)) = rest.split_once("![") {
        let (alt, after) = image.split_once("](").unwrap();
        plain += before;
        plain += alt;
        rest = after.split_once(')').unwrap().1;
    }
    plain += rest;
    plain
        .replace("```bash", "")
        .replace(['`', '*'], "")
        .trim()
        .to_string()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Gives an answer to the question that is on the screen, which is as the application receives it.
fn answer(page: &mut Page, question: &Value, answer: &Value) {
    let has = |id: &Value| answer == id || list(answer).contains(id);
    match text(&question["kind"]) {
        "single" | "multiple" => {
            for option in list(&question["options"]) {
                if question["kind"] == "multiple" || has(&option["id"]) {
                    page.mark(&plain(text(&option["text"])), has(&option["id"]));
                }
            }
        }
        "hotspot" => {
            for area in list(&question["areas"]) {
                if list(&question["answers"]).len() > 1 || has(&area["id"]) {
                    page.mark(text(&area["title"]), has(&area["id"]));
                }
            }
        }
        "order" => {
            let options = list(&question["options"]);
            let mut order: Vec<_> = options.iter().map(|option| &option["id"]).collect();
            let raised = |id: &Value| {
                let option = options.iter().find(|option| option["id"] == *id).unwrap();
                format!("Subir {}", plain(text(&option["text"])))
            };
            // One that is already so is only answered if something is moved.
            if order.iter().copied().eq(list(answer)) {
                page.press(&raised(order[1]));
                page.press(&raised(order[0]));
            }
            for (place, id) in list(answer).iter().enumerate() {
                let now = order.iter().position(|other| *other == id).unwrap();
                for _ in place..now {
                    page.press(&raised(id));
                }
                let moved = order.remove(now);
                order.insert(place, moved);
            }
        }
        "match" => {
            for pair in list(&question["pairs"]) {
                if let Some(choice) = answer[text(&pair["id"])].as_u64() {
                    let choice = &question["choices"][choice as usize];
                    page.choose(&plain(text(&pair["left"])), &plain(text(choice)));
                }
            }
        }
        "gaps" => {
            for (index, gap) in list(&question["gaps"]).iter().enumerate() {
                let given = &answer[text(&gap["id"])];
                let given = given[0].as_str().unwrap_or(text(given));
                let name = format!("Hueco {}", index + 1);
                match gap["choices"].is_array() {
                    true => page.choose(&name, given),
                    false => page.write(&name, given),
                }
            }
        }
        "text" => page.write("question.text", answer[0].as_str().unwrap_or(text(answer))),
        "number" => page.write("question.number", &answer.to_string()),
        other => panic!("{other}"),
    }
}

/// An answer that has nothing right.
fn wrong_answer(question: &Value) -> Value {
    let right = right_answer(question);
    let all = |name: &str| {
        list(&question[name])
            .iter()
            .map(|one| one["id"].clone())
            .collect::<Vec<_>>()
    };
    let other = |mut ids: Vec<Value>| {
        ids.retain(|id| *id != right && !list(&right).contains(id));
        ids.truncate(1);
        ids
    };
    match text(&question["kind"]) {
        "single" => other(all("options"))[0].clone(),
        "multiple" => json!(other(all("options"))),
        "hotspot" => json!(other(all("areas"))),
        "order" => {
            let mut order = list(&right).to_vec();
            order.rotate_left(1);
            json!(order)
        }
        "match" => {
            let amount = list(&question["choices"]).len() as u64;
            let pairs = right.as_object().unwrap().iter();
            pairs
                .map(|(id, choice)| (id.clone(), json!((choice.as_u64().unwrap() + 1) % amount)))
                .collect()
        }
        "gaps" => {
            let wrong = |gap: &Value| {
                let mut choices = list(&gap["choices"]).iter();
                let other = choices.find(|choice| **choice != right[text(&gap["id"])]);
                (
                    text(&gap["id"]).to_string(),
                    other.cloned().unwrap_or(json!("nothing")),
                )
            };
            list(&question["gaps"]).iter().map(wrong).collect()
        }
        "text" => json!("nothing"),
        "number" => json!(right.as_f64().unwrap() + 1000.0),
        other => panic!("{other}"),
    }
}

/// What an attempt of a test asks, with its answers.
fn asked(app: &App, id: i64) -> Vec<Value> {
    let store = app.store.lock();
    let read = "SELECT content FROM attempts WHERE id = ?";
    let content: String = store.query_row(read, [id], |row| row.get(0)).unwrap();
    let content: Value = serde_json::from_str(&content).unwrap();
    list(&content["questions"]).to_vec()
}

fn attempt_of(page: &mut Page) -> i64 {
    page.settle();
    let path = page.path();
    path.strip_prefix("/attempts/")
        .unwrap_or_else(|| panic!("{path}"))
        .parse()
        .unwrap()
}

/// The application with the certifications of the tests, and some of them installed.
fn with(name: &str, certifications: &[&str]) -> (Arc<App>, Catalog) {
    let (app, catalog, _) = common::start(name);
    for id in certifications {
        app.install(&catalog.key(id)).unwrap();
        wait(&app);
    }
    (app, catalog)
}

/// The folder of what is installed of a certification.
fn version_of(app: &App, key: &str) -> PathBuf {
    let all = fs::read_dir(app.paths.certifications.join(key)).unwrap();
    let mut all = all.map(|one| one.unwrap().path());
    all.find(|one| one.is_dir()).unwrap()
}

/// Finding certifications, and having them here.
fn library(browser: &Browser, name: &str) {
    let folder = workspace(name);
    let catalog = Catalog::serve(&folder);
    let app = open(&folder.join("app"));
    let (_window, mut page) = visit(browser, name, &app);

    // At first there is nothing anywhere.
    for (place, text) in [
        ("/", "library.empty"),
        ("/certifications", "library.empty"),
        ("/progress", "progress.empty"),
        ("/labs", "labs.empty"),
        ("/labs/12345678", "labs.gone.help"),
        ("/systems", "systems.empty"),
        ("/activity", "activity.empty"),
        ("/connections/nothing", "error.not-found"),
        ("/nothing", "error.not-found"),
    ] {
        page.go(place);
        page.sees(text);
    }
    page.press("menu.home");
    page.press("library.open-catalog");
    page.sees("catalog.others.help");

    // One is linked, after a wrong address and another that is not one.
    page.refuses("/api/catalogs");
    page.press("catalog.link");
    page.press("cancel");
    page.press("catalog.link");
    page.write("catalog.address", "nowhere");
    page.press("catalog.link");
    page.sees("error.invalid-address");
    page.write("catalog.address", &catalog.address);
    page.key("Enter");
    page.sees(SERVER);
    page.misses("catalog.address");

    // It is not installed at the first try.
    page.press_in(SERVER, "install");
    page.press("cancel");
    catalog.silent.store(true, Ordering::Relaxed);
    page.press_in(SERVER, "install");
    page.press("install");
    page.press_in(SERVER, "cancel");
    page.sees("error.cancelled");
    catalog.silent.store(false, Ordering::Relaxed);
    page.press_in(SERVER, "install");
    page.press("install");
    page.sees_in(SERVER, "installed");
    page.press_in("Cartografía de Lumen", "install");
    page.press("install");
    page.press_in("Cartografía de Lumen", "open");
    page.sees("Teoría y preguntas sobre una isla inventada");

    // Another version comes, and goes away.
    catalog.publish_later("single-server");
    page.go("/catalog");
    page.press("catalog.refresh");
    page.press_in(SERVER, "update.to");
    page.press("update");
    page.press_in(SERVER, "open");
    page.press("module.about");
    page.press("roll-back.to");
    page.press("roll-back");
    page.go("/certifications");
    page.press("El servidor de Lumen");
    page.press("update.to");
    page.press("module.about");
    page.press("roll-back.to");
    page.press("cancel");
    page.choose("about.language", "Inglés");
    page.sees("Accounts");

    // Its material disappears, and is brought again.
    let key = catalog.key("single-server");
    fs::remove_dir_all(app.paths.certifications.join(&key)).unwrap();
    page.go("/certifications");
    page.press_in("install.again", "remove");
    page.press("cancel");
    page.press("install.again");
    page.misses("install.again");

    // The one that is chosen in the menu is the one that is removed.
    page.choose("menu.library", "Cartografía de Lumen");
    page.sees("Teoría y preguntas sobre una isla inventada");
    page.press("module.about");
    page.press("remove");
    page.press("remove");
    page.sees("library.more");
    let is_here = |id| app.paths.certifications.join(catalog.key(id)).exists();
    assert!(is_here("single-server") && !is_here("reading-room"));

    // The catalog is not there, and then it is of another version.
    catalog.online.store(false, Ordering::Relaxed);
    page.go("/catalog");
    page.press("catalog.refresh");
    page.sees("error.refused");
    catalog.online.store(true, Ordering::Relaxed);
    let index = catalog.folder.join(INDEX);
    let written = fs::read_to_string(&index).unwrap();
    let newer = written.replace("\"standard\": \"1.", "\"standard\": \"9.");
    fs::write(&index, newer).unwrap();
    page.press("catalog.refresh");
    page.sees("catalog.newer");
    page.press("catalog.unlink");
    page.press("catalog.unlink");
    page.sees("catalog.none");
}

const SERVER: &str = "El servidor de Lumen";

/// Reading lessons, with their pictures and videos.
fn lessons(browser: &Browser, name: &str) {
    let (app, catalog) = with(name, &["reading-room", "lighthouse", "shipyard"]);
    let (_window, mut page) = visit(browser, name, &app);
    page.go(&format!(
        "/certifications/{}/theory",
        catalog.key("reading-room")
    ));
    page.press("La isla de Lumen");
    page.press("lesson.finish-and-go-on");
    page.sees("Las dos rutas");
    page.press("lesson.finish");
    page.press("La isla de Lumen");
    page.sees("lesson.read");
    page.press("lesson.forget");
    page.misses("lesson.forget");
    page.press("Las dos rutas");
    page.press("lesson.back");
    page.press("module.summary");

    // The headings of a text are reached with its own links, and with an address.
    let key = catalog.key("shipyard");
    page.go(&format!("/certifications/{key}/lessons/cargo"));
    page.press("lo que cambió el segundo año");
    page.finds("decodeURIComponent(location.hash) === '#año-2-el-manifiesto-y-después'");
    page.press("copy");
    page.finds("document.querySelector('.copyable button .icon.check') !== null");
    page.finds("document.querySelector('.copyable button .icon.copy') !== null");
    assert_eq!(page.copied(), "peso = volumen × 1,025");
    page.sees("Descárgalo");
    page.go(&format!("/certifications/{key}/lessons/flags"));
    page.press("se llega igual");
    page.press("lo que cambió el segundo año");
    page.sees("Los papeles");
    page.finds("scrollY > 100");
    page.key("Tab");
    page.run("history.back()");
    page.sees("Alfa avisa de un buzo.");

    // A sound with its subtitles, which are read next to it. It ends soon.
    page.run("document.querySelector('audio').loop = true");
    page.finds("document.querySelector('audio').play()");
    page.finds("document.querySelector('.spoken').textContent !== ''");

    // What is being played goes on although the screen is drawn again.
    let key = catalog.key("lighthouse");
    page.go(&format!("/certifications/{key}"));
    page.sees("syllabus");
    page.press("module.about");
    page.go(&format!("/certifications/{key}/lessons/lamp"));
    page.finds("document.querySelector('video')?.play()");
    page.finds("document.querySelector('video').currentTime > 0");
    fs::remove_dir_all(&app.paths.backups).unwrap();
    fs::write(&app.paths.backups, "").unwrap();
    app.change_settings(&json!({ "theme": "light" })).unwrap();
    app.save_copy();
    page.sees("warning.no-copy");
    page.finds("document.querySelector('video').currentTime > 0");

    // The version of an old attempt is no longer there.
    for folder in ["assets", "translations/es/assets"] {
        fs::remove_dir_all(version_of(&app, &key).join(folder)).unwrap();
    }
    page.refuses("/assets/lamp.webm");
    page.refuses("/assets/plan.svg");
    page.reload();
    page.sees("file.gone");
    page.finds("document.querySelectorAll('.message.notice').length >= 2");

    // Nobody knows why it cannot be shown, because the application does not answer either.
    page.run(
        "const ask = fetch;
        const fail = async () => { throw new TypeError() };
        globalThis.fetch = (path, how) => (path.includes('/assets/') ? fail : ask)(path, how)",
    );
    page.go("/progress");
    page.go(&format!("/certifications/{key}/lessons/lamp"));
    page.sees("player.download");
}

/// Tests: every kind of question, answered in every way.
fn questions(browser: &Browser, name: &str) {
    let (app, catalog) = with(name, &["loose-questions", "paper-exams"]);
    let (_window, mut page) = visit(browser, name, &app);
    page.press("test.start");
    page.sees("Pregunta 1 de");
    let key = catalog.key("loose-questions");
    for set in [
        "Elegir",
        "Unir",
        "Completar",
        "Señalar",
        "El cuaderno del farero",
    ] {
        page.go(&format!("/certifications/{key}/tests"));
        page.press_in(set, "test.start");
        let id = attempt_of(&mut page);
        let questions = asked(&app, id);
        for (index, question) in questions.iter().enumerate() {
            page.sees(&format!("Pregunta {} de", index + 1));
            answer(&mut page, question, &right_answer(question));
            // A command is copied with what is written in it.
            let command = page.run("document.querySelector('.gaps pre')?.textContent");
            if let Some(Value::String(command)) = command {
                page.run("document.querySelector('.gaps [name]').click()");
                page.press("copy");
                let copied = page.copied();
                assert!(
                    copied.len() > command.len() && !copied.contains('…'),
                    "{copied}"
                );
            }
            page.press("question.check");
            was(&mut page, index, questions.len(), "Correcta");
            let is_last = index + 1 == questions.len();
            page.press(if is_last {
                "test.see-result"
            } else {
                "question.next"
            });
        }
        page.sees("progress.result");
    }

    // One of each kind, all of them wrong. What is lacking is said before anything is corrected.
    let key = catalog.key("paper-exams");
    page.go(&format!("/certifications/{key}/tests"));
    page.press_in(KINDS, "test.start");
    let id = attempt_of(&mut page);
    let questions = asked(&app, id);
    page.press("question.check");
    page.sees("question.lacks.answer");
    page.press("question.skip");
    page.sees("Pregunta 2 de");
    page.press_in("test.questions", "Pregunta 1 de");
    for (index, question) in questions.iter().enumerate() {
        if question["kind"] == "number" {
            page.write("question.number", "a few");
            page.press("question.check");
            page.sees("question.lacks.number");
        }
        answer(&mut page, question, &wrong_answer(question));
        page.press("question.check");
        was(&mut page, index, questions.len(), "Incorrecta");
        let is_last = index + 1 == questions.len();
        page.press(if is_last {
            "test.see-result"
        } else {
            "question.next"
        });
    }

    // Another one that is left halfway, and is still there later. Something of it is partly right.
    page.press("test.again");
    let id = attempt_of(&mut page);
    let questions = asked(&app, id);
    let order = questions
        .iter()
        .position(|question| question["kind"] == "order")
        .unwrap();
    page.press(&format!("Pregunta {} de", order + 1));
    let mut nearly = list(&right_answer(&questions[order])).to_vec();
    nearly.swap(0, 1);
    answer(&mut page, &questions[order], &json!(nearly));
    page.press("question.check");
    was(&mut page, order, questions.len(), "Correcta en parte");
    page.go(&format!("/certifications/{key}/tests"));
    page.press_in(KINDS, "test.continue");
    page.press("test.finish");
    page.sees("question.blank");

    // One whose data change each time can be done with the same ones.
    let key = catalog.key("loose-questions");
    page.go(&format!("/certifications/{key}/tests"));
    page.press_in("El cuaderno del farero", "test.start");
    let id = attempt_of(&mut page);
    page.press("test.finish");
    page.press("test.repeat");
    let again = another(&mut page, id);
    assert_eq!(asked(&app, id), asked(&app, again));

    // The picture of a question is not there, and what was marked in it still is.
    fs::remove_dir_all(version_of(&app, &key).join("assets")).unwrap();
    page.refuses("/assets/");
    page.go(&format!("/certifications/{key}/tests"));
    page.press_in("Señalar", "test.start");
    page.sees("file.gone");
}

const KINDS: &str = "One of each kind";

/// Waits until something is so in the application.
#[track_caller]
fn is_so(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < PATIENCE, "it is never so that {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until the correction of a question is the one that it should have.
fn was(page: &mut Page, index: usize, total: usize, result: &str) {
    let name = format!("Pregunta {} de {total}. {result}", index + 1);
    page.finds(&format!(
        "document.querySelector('[aria-label=\"{name}\"]') !== null"
    ));
}

/// Waits until another attempt is on the screen, and gives its number.
fn another(page: &mut Page, before: i64) -> i64 {
    page.finds(&format!("!person.path().endsWith('/{before}')"));
    attempt_of(page)
}

/// What the exam of a page asks, with its answers.
fn asked_in_exam(app: &App, id: i64) -> Vec<Value> {
    let content = exam::read(&app.store, id).unwrap().content;
    list(&content["items"])
        .iter()
        .map(|item| item["question"].clone())
        .collect()
}

/// Leaves some seconds of the time of an exam.
fn leave_seconds(app: &App, id: i64, seconds: i64) {
    let end = platform::paths::now() + seconds;
    exam::change(&app.store, id, |attempt| {
        attempt.state.deadline = Some(end);
        Ok(())
    })
    .unwrap();
}

/// Mock exams of questions, with all the ways of going through them.
fn exam_of_questions(browser: &Browser, name: &str) {
    let bench = bench_with(name, "paper-exams", &[]);
    let app = &bench.app;
    let exams = format!("/certifications/{}/exam", bench.key);
    // The answer that takes the learner to another exam can arrive after the news of it.
    let holds = Arc::new(AtomicBool::new(false));
    let held = holds.clone();
    let begins = format!("POST {}s/", &exams[1..]);
    let between = move |asked: &str, _: &Value, answer: &dyn Fn() -> Response| {
        let answer = answer();
        while asked.starts_with(&begins) && held.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
        answer
    };
    let (_window, mut page) = visit_with(browser, name, app, between);

    // The first one is prepared twice, and every question is answered.
    page.go(&exams);
    page.press("Everything explained");
    page.press("exam.prepare");
    page.press("exam.discard");
    page.press("exam.discard");
    page.press("exam.prepare");
    page.choose("exam.extra", "50 % más");
    page.press("exam.start");
    page.sees("exam.time");
    let id = attempt_of(&mut page);
    let questions = asked_in_exam(app, id);
    for (index, question) in questions.iter().enumerate() {
        page.sees(&format!("Pregunta {} de {}", index + 1, questions.len()));
        let right = right_answer(question);
        let given = if index % 2 == 0 {
            right
        } else {
            wrong_answer(question)
        };
        answer(&mut page, question, &given);
        if question["kind"] == "number" {
            page.key("Enter");
        }
        if index == 0 {
            page.press("exam.mark");
            page.press("exam.unmark");
            page.press("exam.mark");
        }
        if index + 1 < questions.len() {
            page.press("question.next");
        }
    }
    page.press("exam.previous");
    page.press_in("exam.time", "Pregunta 8 de 8");
    // What was answered is still there, also in another page.
    page.reload();
    page.finds("document.querySelector('main form input:checked') !== null");
    page.press("exam.finish");
    page.sees("exam.finish.marked");
    page.press("exam.finish");
    page.sees("progress.result");
    // Half of them were right.
    for (result, amount) in [("Correcta", 4), ("Incorrecta", 4), ("Sin responder", 0)] {
        page.finds(&format!(
            "document.querySelector('main').innerText.split('\\n').filter((line) => line === '{result}').length === {amount}"
        ));
    }
    // This one can no longer be looked at as soon as there is another one, and that is not said.
    page.refuses(&format!("/api/attempts/{id}"));
    holds.store(true, Ordering::Relaxed);
    page.press("test.repeat");
    page.waits_refusals();
    page.sees_meanwhile("progress.result");
    holds.store(false, Ordering::Relaxed);
    page.sees("exam.ready");
    page.press("exam.discard");
    page.press("exam.discard");
    page.sees("exam.past");

    // One without any way back, that can be stopped, with a time for each part and a break after the first one.
    page.go(&exams);
    page.press("No way back");
    page.press("exam.prepare");
    page.press("exam.start");
    page.sees("exam.time.part");
    let id = attempt_of(&mut page);
    page.press("exam.pause.now");
    page.sees("exam.paused");
    page.press("exam.resume");
    page.sees("exam.time.part");
    leave_seconds(app, id, 1);
    page.sees("exam.resting");
    page.press("exam.pause.now");
    page.press("exam.resume");
    page.press("exam.resting.go-on");
    page.sees("Sheets");
    page.press("exam.pause.now");
    page.press("exam.finish");
    page.press("exam.finish");
    page.sees("exam.failed");
    page.sees("question.blank");

    // One with a report, which is reviewed after it.
    page.go(&exams);
    page.press("Con un parte");
    page.press("exam.prepare");
    page.press("exam.start");
    page.press("exam.finish");
    page.press("exam.finish");
    page.mark("Nombra dos luces.", true);
    page.mark("Dice desde dónde las viste.", true);
    page.mark("Nombra dos luces.", false);
    page.reload();
    page.finds("document.querySelectorAll('main input:checked').length === 1");

    // One that cuts the internet of the whole computer, which is asked first.
    page.go(&exams);
    page.press("Without internet");
    page.press("exam.prepare");
    page.mark("exam.cut", true);
    page.press("exam.start");
    page.press("exam.cut.start");
    page.sees("exam.internet.computer-offline");
    bench.desk.is_cut.store(false, Ordering::Relaxed);
    page.reload();
    page.press("exam.cut.again");
    page.sees("exam.internet.computer-offline");
    page.press("exam.finish");
    page.press("exam.finish");
    page.sees("exam.failed");
}

const CREATE_USER: &str = "certifications/single-server/exercises/create-user.toml";
/// A work that the application cannot grade.
const REPORT: &str = "[[apply]]\nrun = \"id\"\n\n[deliverable]\ntitle = \"El parte\"\ninstructions = \"Nombra a `{{var.user}}`.\"\nminutes = 15\n\
                      checklist = [\"Nombra a `{{var.user}}`.\", \"Es corto.\"]\n\n[[objectives]]";

/// Exercises, from their beginning to their end, and again.
fn exercise(browser: &Browser, name: &str) {
    let changes = [
        (CREATE_USER, "[[objectives]]", REPORT),
        (
            CREATE_USER,
            "title = \"Se usó useradd\"",
            "title = \"Se usó useradd\"\nadvice = \"Mira `man useradd`.\"",
        ),
    ];
    let bench = bench_with(name, "single-server", &changes);
    let (_window, mut page) = visit(browser, name, &bench.app);

    // From the beginning to the first exercise.
    page.press("test.start");
    page.sees("exercise.makes-lab");
    page.press("exercise.start");
    page.sees("exercise.help");
    page.press("exercise.hint.show");
    page.sees("El programa se llama groupadd");
    page.press("exercise.solution.show");
    page.sees("Ejecuta sudo groupadd");
    page.misses("exercise.solution.show");

    // First badly, and then well.
    page.press("exercise.check");
    page.sees("exercise.not-achieved");
    page.press("exercise.why");
    page.sees("reason.exists");
    let team = bench.value("team");
    bench.fake.learner(&format!("groupadd {team}"));
    page.press("exercise.check");
    page.sees("exercise.state.passed");
    page.press("exercise.next");

    // The next one goes on in the same machine. Once it is right, its report is reviewed.
    page.sees("Crear un usuario");
    page.sees("exam.work.later");
    page.press("exercise.check");
    page.press("exercise.advice");
    page.sees("Mira man useradd");
    bench.create_user();
    page.press("exercise.check");
    page.mark("Es corto.", true);
    page.reload();
    page.finds("document.querySelector('main input:checked') !== null");
    page.press("exercise.restart");
    page.press("exercise.restart");
    page.sees("exam.work.later");

    // One that forbids a program, and depends on another one.
    let practice = format!("/certifications/{}/practice", bench.key);
    page.go(&practice);
    page.press("exercise.filter.passed");
    page.misses("Recibir a una visita");
    page.press("exercise.filter.pending");
    page.press("Dar sitio a la visita con un programa concreto");
    page.sees("exercise.applies");
    page.press("exercise.start");
    page.sees("exercise.help");
    let lab = lab_of(&bench.app, "seat-visitor");
    let machine = format!("{}-server", lab.id);
    page.press("Copiar el acceso a server");
    bench.fake.state().machine(&machine).inside.gap = json!("log");
    page.press("exercise.check");
    page.sees("limit.unknown");
    bench.fake.state().machine(&machine).inside.gap = Value::Null;
    bench
        .fake
        .learner_in(&machine, &lab.values["visitors"]["editor"]);
    page.press("exercise.check");
    page.sees("limit.used");

    // One that is answered here. It was found out before the page was drawn again.
    page.go(&practice);
    page.press("Averiguar cuándo se escribió en un archivo");
    page.press("exercise.start");
    page.sees("exercise.abandons");
    page.press("exercise.start");
    page.sees("exercise.help");
    // What is written just before leaving is saved, however the page goes away.
    page.write("exercise.answer", "agosto");
    page.run("dispatchEvent(new PageTransitionEvent('pagehide'))");
    page.reload();
    page.press("exercise.check");
    page.sees("exercise.not-achieved");
    page.write("exercise.answer", "abril");
    page.reload();
    page.press("exercise.check");
    page.sees("exercise.state.passed");

    // Any attempt can be seen later, and done again with the same data.
    page.go("/progress");
    page.press("Averiguar cuándo");
    page.sees("exercise.points");
    page.press("exercise.open");
    page.sees("exercise.attempt");
    page.go("/progress");
    page.press("Crear un grupo");
    page.press("test.repeat");
    page.press("test.repeat");
    page.sees("exercise.help");
}

/// The lab where an exercise is being done.
fn lab_of(app: &App, exercise: &str) -> Lab {
    wait(app);
    let labs = app.labs().unwrap()["labs"].clone();
    let lab = list(&labs)
        .iter()
        .find(|lab| lab["current"]["exercise"] == exercise);
    app.lab(text(
        &lab.unwrap_or_else(|| panic!("{exercise}: {labs}"))["id"],
    ))
    .unwrap()
}

/// The labs, with everything that can be done with their machines.
fn labs(browser: &Browser, name: &str) {
    let bench = bench(name);
    let other = bench.catalog.key("small-network");
    bench.app.install(&other).unwrap();
    bench.open("create-user");
    let (_window, mut page) = visit(browser, name, &bench.app);
    page.go("/labs");
    page.press("La tripulación");
    page.sees("points.help");
    let copied = "document.querySelector('.toasts')?.textContent.includes('Copiado')";
    page.press("copy");
    page.finds(copied);
    // While it is seen, it does not keep anyone from pressing what is under it.
    page.run("globalThis.box = document.querySelector('.toast').getBoundingClientRect()");
    page.finds("!document.elementFromPoint(box.x + 9, box.y + 9).closest('.toast')");
    page.finds(copied);

    // It is turned off and on in every way.
    page.press("labs.save");
    page.sees("labs.power.saved");
    page.press("labs.start");
    page.sees("labs.power.on");
    page.press("labs.restart");
    page.press("labs.save");
    page.sees("labs.power.saved");
    page.press("labs.stop");
    page.press("labs.stop");
    page.sees("labs.power.off");
    page.press("labs.start");
    page.sees("labs.power.on");

    // A point needs a name, and brings back what there was.
    page.press("points.add");
    page.press("points.add");
    page.write("points.name", "Antes de tocar nada");
    page.press("points.add");
    page.sees("Antes de tocar nada");
    page.press("points.add");
    page.write("points.name", "Otro");
    page.key("Enter");
    page.press("Quitar «Otro»");
    page.misses("Otro");
    let team = bench.value("team");
    bench.fake.learner("useradd -m somebody");
    page.press_in("Antes de tocar nada", "points.restore");
    page.press("points.restore");
    page.sees("labs.power.on");
    wait(&bench.app);
    assert!(
        !bench
            .fake
            .state()
            .machine("")
            .inside
            .users
            .contains_key("somebody")
    );
    assert!(bench.fake.state().machine("").inside.groups.contains(&team));

    // Someone turns it off from outside, and the page finds out by itself.
    bench.fake.state().machine("").power = Power::Off;
    page.sees("labs.power.off");
    page.press("labs.start");
    page.sees("labs.power.on");

    // Another lab does not fit, until this one is saved.
    bench.fake.state().memory_mib = Some(2800);
    page.go(&format!("/certifications/{other}/exercises/copy-notice"));
    page.press("exercise.start");
    page.sees("labs.others");
    page.press("labs.save-other");
    page.misses("labs.others");
    page.press("exercise.start");
    page.sees("exercise.help");
    page.press("lab.title");
    page.sees("labs.networks");

    // One is deleted, and the other one cannot be at first.
    page.press("labs.delete");
    page.press("labs.delete");
    page.sees("labs.gone.help");
    page.press("menu.labs");
    bench.fake.state().is_unreachable = true;
    page.press("La tripulación");
    page.press("labs.delete");
    page.press("labs.delete");
    page.sees("labs.delete-again");
    bench.fake.state().is_unreachable = false;
    page.press("labs.delete-again");
    page.sees("labs.gone.help");
    page.go("/activity");
    page.press("technical-detail");

    // Nobody answers in a machine, and the learner does not wait.
    bench.fake.state().memory_mib = None;
    bench.fake.state().silent = true;
    page.go(&format!(
        "/certifications/{}/exercises/create-user",
        bench.key
    ));
    page.press("exercise.start");
    page.press("cancel");
    page.go("/activity");
    page.sees("activity.state.cancelled");
    bench.fake.state().silent = false;

    // The list also finds out what happens outside, and has what another version made.
    bench.open("create-user");
    page.go("/labs");
    page.sees("labs.power.on");
    bench.fake.state().machine("").power = Power::Off;
    page.sees("labs.power.off");
    let file = bench.app.paths.labs.join(bench.lab()).join("lab.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    record["format"] = json!(1000);
    fs::write(&file, record.to_string()).unwrap();
    bench.app.events.changed("labs");
    page.sees("labs.foreign.help");
    page.press("labs.delete");
    page.press("labs.delete");
    page.misses("labs.foreign.help");
}

/// Mock exams with machines.
fn tasks(browser: &Browser, name: &str) {
    const ACCOUNTS: &str = "certifications/single-server/exams/accounts.toml";
    let rules = "duration-minutes = 20\nmax-restores = 1\nreboot = true";
    let bench = bench_with(
        name,
        "single-server",
        &[(ACCOUNTS, "duration-minutes = 20", rules), WRITTEN],
    );
    let (app, fake) = (&bench.app, &bench.fake);
    let (_window, mut page) = visit(browser, name, app);
    page.go(&format!("/certifications/{}/exam", bench.key));
    page.press("Simulacro de cuentas");
    page.press("exam.prepare");
    page.press("exam.start");
    page.sees("Crear un grupo");
    let id = attempt_of(&mut page);

    // The first task is undone once, which is all that is allowed.
    fake.learner("groupadd another");
    page.press("exam.restore");
    page.press("exam.restore");
    page.misses("exam.restore");
    // It says that it is not possible as soon as it begins.
    wait(app);
    let content = exam::read(&app.store, id).unwrap().content;
    let team = content["values"]["crew"]["crew"]["team"].clone();
    fake.learner(&format!("groupadd {}", text(&team)));

    // Another password does not let the application enter, and the learner goes on anyway.
    fake.state().machine("").inside.is_locked = true;
    page.press("question.next");
    page.sees("exam.locked.help");
    page.press("exam.locked.go");
    page.sees("Crear un usuario");
    page.write("exercise.answer", "the team");
    fake.state().machine("").inside.is_locked = false;

    // It is not graded at first, because its machines do not answer.
    fake.state().is_missing = true;
    page.press("exam.finish");
    page.press("exam.finish");
    page.sees("exam.give-up");
    page.press("exam.grade-again");
    page.sees("exam.give-up");
    fake.state().is_missing = false;
    page.press("exam.grade-again");
    page.sees("progress.result");
    page.press("exercise.solution");
    page.press("exam.another");
    page.sees("exam.past");

    // The other one is given up.
    page.press("exam.prepare");
    page.press("exam.start");
    page.sees("Crear un grupo");
    fake.state().machines.clear();
    page.press("exam.finish");
    page.press("exam.finish");
    page.press("exam.give-up");
    page.press("exam.give-up");
    page.sees("exam.partial");

    // One whose parts have a minimum, with questions before the machines and time to rest between them.
    let lighthouse = bench.catalog.key("lighthouse");
    app.install(&lighthouse).unwrap();
    bench.place_image_of(&lighthouse, "debian");
    page.go(&format!("/certifications/{lighthouse}/exam"));
    page.press("exam.prepare");
    page.press("exam.start");
    for index in 1..5 {
        page.sees(&format!("Pregunta {index} de"));
        page.press("question.next");
    }
    page.press("exam.part.end");
    page.press("exam.part.end");
    page.sees("exam.resting.go-on");
    // The task is not seen until its machines are on.
    let holds = Arc::new(AtomicBool::new(true));
    let held = holds.clone();
    fake.state().moment = Some(Arc::new(move |what| {
        while what == "start" && held.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
    }));
    page.press("exam.resting.go-on");
    page.sees("exam.waiting");
    holds.store(false, Ordering::Relaxed);
    page.misses("exam.waiting");
    page.sees("Automatizar");
    page.press("exam.finish");
    page.press("exam.finish");
    page.sees("exam.sections");
    page.sees("exam.below");

    // The same task alone, whose machines are cleaned when it is checked.
    page.go(&format!(
        "/certifications/{lighthouse}/exercises/automate-beacon"
    ));
    page.press("exercise.start");
    page.sees("exercise.clean");
}

/// Practices that are drawn each time.
fn practices(browser: &Browser, name: &str) {
    let drawn = (
        "certifications/single-server/scenarios/crew.toml",
        "title =",
        "draw = { accounts = 1 }\ntitle =",
    );
    let bench = bench_with(name, "night-shift", &[drawn]);
    let (_window, mut page) = visit(browser, name, &bench.app);

    // It is the first thing to do in a certification that has nothing else.
    let server = bench.catalog.key("single-server");
    bench.app.install(&server).unwrap();
    bench.place_image_of(&server, "debian");
    page.go(&format!("/certifications/{server}"));
    page.press("practice.new");
    page.sees("practice.this");
    page.sees("exercise.help");

    // Another one can be begun with one halfway.
    let practice = format!("/certifications/{}/practice", bench.key);
    page.go(&practice);
    page.press_in("El turno", "practice.new");
    page.sees("exercise.help");
    page.go(&practice);
    page.press_in("El fin de semana", "practice.new");
    page.sees("exercise.help");
    page.go("/");
    page.sees("next.practice");
    page.go(&practice);
    page.press_in("El fin de semana", "test.continue");
    let first = practice_after(&bench, &mut page, "");
    page.press("practice.another");
    page.press("practice.new");
    let second = practice_after(&bench, &mut page, &first.0);
    page.press("practice.repeat");
    page.press("practice.repeat");
    let third = practice_after(&bench, &mut page, &second.0);
    assert_eq!(second.1, third.1);
    page.press("exercise.check");
    page.sees("exercise.not-achieved");

    // Without its lab, all of it can be repeated from what was done.
    page.press("lab.title");
    page.press("labs.delete");
    page.press("labs.delete");
    page.sees("labs.gone.help");
    page.go("/progress");
    page.settle();
    page.run("document.querySelector('main td a').click()");
    page.press("practice.repeat");
    page.press("practice.repeat");
    let last = practice_after(&bench, &mut page, &third.0);
    assert_eq!(third.1, last.1);
}

/// Waits until a practice that is not the one before is on the screen. It gives the code of its attempt, and what
/// was drawn.
fn practice_after(bench: &Bench, page: &mut Page, before: &str) -> (String, Value) {
    let mut found = (String::new(), Value::Null);
    is_so("another practice is on the screen", || {
        let path = text(&page.run("person.path()").unwrap()).to_string();
        let Some((_, exercise)) = path.split_once("/exercises/") else {
            return false;
        };
        let view = bench.app.exercise(&bench.key, exercise, "es").unwrap();
        let Some(id) = view["attempt"]["id"].as_i64() else {
            return false;
        };
        // The one before can be deleted meanwhile.
        let Ok(made) = platform::exercise::conditions(&bench.app.store, id) else {
            return false;
        };
        let code = text(&view["attempt"]["code"]).to_string();
        found = (code, json!([made.drawn, made.values]));
        found.0 != before
    });
    page.sees("exercise.help");
    found
}

/// Machines that are not entered as the others: only by their console, through another one, or in their desk.
fn consoles(browser: &Browser, name: &str) {
    // Nothing is downloaded in the tests.
    let router = (
        ROUTER,
        "https://downloads.openwrt.org",
        "https://127.0.0.1:1",
    );
    let bench = bench_with_windows(name, &[router]);
    let (app, catalog) = (&bench.app, &bench.catalog);
    let (routers, start) = (catalog.key("many-disks"), catalog.key(START));
    for (key, image) in [(&routers, "openwrt"), (&start, "debian")] {
        app.install(key).unwrap();
        bench.place_image_of(key, image);
    }
    let (mut window, mut page) = visit(browser, name, app);

    page.go(&format!(
        "/certifications/{}/exercises/create-account",
        bench.key
    ));
    page.press("exercise.start");
    page.press("Abrir el escritorio de desk");
    page.press("Copiar el acceso a desk");
    page.sees("labs.password");
    page.press("lab.title");
    page.press_in("desk", "labs.screen");
    page.settle();
    assert_eq!(bench.fake.state().screens.len(), 2);

    // The page of a router is opened through its neighbour.
    bench.fake.state().routers = Some(Duration::ZERO);
    page.go(&format!("/certifications/{routers}/exercises/reach-router"));
    page.press("exercise.start");
    page.sees("labs.page.through");
    page.press("Abrir «El panel del router»");
    page.press("lab.title");
    page.press("Abrir «El panel del router»");
    page.settle();
    window.opens("http://localhost:", 2);

    // One that has to be repaired from its console.
    page.go(&format!("/certifications/{start}/exercises/recover-root"));
    page.press("exercise.start");
    page.press("Copiar la consola de server");
    page.press("Apagar y encender server");
    page.settle();
    page.press("lab.title");
    page.sees("labs.console");
    page.go(&format!("/certifications/{start}/exam"));
    page.press("Simulacro en una sola máquina");
    page.press("exam.prepare");
    page.press("exam.start");
    page.press("Dejar un aviso a quien entre");
    page.sees("labs.console.shared");
}

/// Labs in an account of the cloud.
fn account(browser: &Browser, name: &str) {
    let (bench, cloud) = bench_with_account(name, &ACCOUNT);
    let (mut window, mut page) = visit(browser, name, &bench.app);
    let exercise = |id: &str| format!("/certifications/{}/exercises/{id}", bench.key);
    for (id, made) in [("create-network", "warehouse"), ("add-room", "annex")] {
        page.go(&exercise(id));
        page.press("exercise.start");
        page.sees("cost.made");
        page.press("cost.accept");
        page.sees("exercise.help.account");
        page.sees(made);
    }

    // What is made in one of them is still there when the other one is begun again, which closes the key of the first.
    let made = ["attic", "vault"].map(|name| {
        let mut state = cloud.state();
        state
            .account
            .as_mut()
            .unwrap()
            .make("AWS::EC2::VPC", name, &Value::Null)
    });
    page.go(&exercise("create-network"));
    page.press("exercise.restart");
    page.press("exercise.restart");
    page.sees("exercise.help.account");
    let [first, second] = ["create-network", "add-room"].map(|id| lab_of(&bench.app, id).id);

    // The learner says that it is not of its lab, so it could be of the other one.
    page.go(&format!("/labs/{second}"));
    page.sees("account.displaced");
    for thing in &made {
        page.press_in(thing, "account.not-own");
        page.press("account.not-own");
        page.misses(thing);
    }
    page.press("labs.delete");
    page.sees("account.delete.question");
    page.press("cancel");
    page.go(&format!("/labs/{first}"));
    page.sees("account.unclear");
    page.press_in(&made[0], "account.own");
    page.press_in(&made[1], "account.others");
    page.misses("account.unclear");
    page.go("/settings");
    page.press("erase");
    page.sees(&made[0]);
    page.press("cancel");

    // One that also has machines.
    let server = bench.catalog.key("single-server");
    bench.app.install(&server).unwrap();
    bench.place_image_of(&server, "debian");
    page.go(&format!("/certifications/{server}/exercises/create-group"));
    page.press("exercise.start");
    page.press("cost.accept");
    page.sees("lab.machines");
    page.sees("exercise.help.both");

    // Its key is asked for each time that it is used.
    page.go(&exercise("create-network"));
    page.press("account.open");
    page.settle();
    window.opens("https://console.example/", 1);
    page.press("account.copy");
    page.sees("account.copied");
    assert!(page.copied().contains("AWS_REGION=\"eu-west-1\""));
}

/// The servers and accounts, which are connected, used and forgotten.
fn connections(browser: &Browser, name: &str) {
    const ABOUT: &str = "certifications/small-network/certification.toml";
    const DATUM: &str = "[[learner-data]]\nid = \"activation-key\"\ntitle = \"La clave\"\ninstructions = \"Pide **una**.\"\n\
                         pattern = \"[A-Z]+-[0-9]+\"\nurl = \"https://example.org\"\n\n[[blocks]]";
    const LAST: &str =
        "interfaces = [{ network = \"back\", address = \"{{var.storage-address}}\" }]";
    let release =
        format!("{LAST}\n\n[[release]]\nmachine = \"web\"\nrun = \"registration-tool --remove\"");
    let asks = "learner-data = [\"activation-key\"]\nvariables =";
    let changes = [
        (ABOUT, "[[blocks]]", DATUM),
        (NETWORK, LAST, &release),
        (NETWORK, "variables =", asks),
    ];
    let mut bench = bench_with(name, "small-network", &changes);
    // Everything is made in a server, for which the learner also pays.
    let (server, amazon) = (bench.fake.clone(), Fake::default());
    server.state().server = Some(1 << 30);
    server.state().account = Some(Space::default());
    server.state().cost = Some(Cost {
        on_hour: 0.05,
        off_month: 3.0,
        copy_month: 0.1,
    });
    bench.place_image();
    amazon.state().account = Some(Space::default());
    let left = json!({ "is-active": true, "left": 87.5, "until": "2027-01-31T00:00:00Z", "is-free": true });
    amazon.state().balance = Some(left);
    let all = [&server, &amazon].map(|one| Arc::new(one.clone()) as Arc<dyn Provider>);
    bench.app = reopen_with(&bench.folder, Environments::new(all.to_vec()), &bench.desk);
    // Another computer left something there.
    let left = format!("{}server", common::prefix("0abc1234"));
    server
        .state()
        .machines
        .insert(left.clone(), Made::new(&left, 1024));

    let known = Connections::new(&bench.app.paths, Box::new(common::Pocket::default()));
    let app = bench.app.clone();
    let connect = move |name: &str, settings: Value| {
        known.save(name, settings, &Secret::new("key")).unwrap();
        app.events.changed("labs");
        say(200, &json!({}))
    };
    let folder = bench.folder.clone();
    let [is_down, is_inside] = [(); 2].map(|()| Arc::new(AtomicBool::new(false)));
    let (down, inside) = (is_down.clone(), is_inside.clone());
    let between = move |asked: &str, body: &Value, answer: &dyn Fn() -> Response| {
        let refuse = |error: &str, detail: &str, facts: Value| {
            say(
                409,
                &json!({ "error": error, "detail": detail, "facts": facts }),
            )
        };
        match asked {
            "PUT connections/proxmox" if body["fingerprint"].is_null() => refuse(
                "unknown-certificate",
                "",
                json!({ "fingerprint": "AA:BB:CC" }),
            ),
            "PUT connections/proxmox" => connect(
                "proxmox",
                json!({ "address": body["address"], "token": body["token"] }),
            ),
            "PUT connections/cloud:aws" => match text(&body["id"]) {
                "wrong" => refuse("invalid-request", "id", Value::Null),
                "old" => refuse("no-cloud-access", "", Value::Null),
                _ => connect(
                    "cloud:aws",
                    json!({ "account": "123456789012", "region": body["region"] }),
                ),
            },
            "POST files" if body["folder"].is_null() => {
                let folders = json!([{ "name": "app", "path": folder.join("app") }]);
                say(
                    200,
                    &json!({ "folder": folder, "parent": null, "folders": folders, "files": [] }),
                )
            }
            "GET connections/cloud:aws"
            | "GET connections/cloud:aws/balance"
            | "GET connections/proxmox/lost"
                if down.load(Ordering::Relaxed) =>
            {
                refuse("unreachable", "", Value::Null)
            }
            // The simulator is in a machine of this computer.
            "GET connections" if inside.load(Ordering::Relaxed) => changed(answer(), |view| {
                let mut all = view.as_array_mut().unwrap().iter_mut();
                let simulator = all.find(|one| one["name"] == "simulator:cml").unwrap();
                simulator["settings"] = json!({ "lab": "0abc1234" });
                simulator["home"] = json!({ "lab": "0abc1234" });
            }),
            _ => answer(),
        }
    };
    let (_window, mut page) = visit_with(browser, name, &bench.app, between);
    page.go("/connections");

    // The server says who it is, and the learner has to look.
    page.refuses("/api/connections/proxmox");
    page.press_in("environment.proxmox", "connection.connect");
    page.press_in("connection.prepare", "copy");
    page.sees("labs.copied");
    page.write("connection.proxmox.address", "https://server:8006");
    page.write("connection.proxmox.token", "labs@pve!key");
    page.write("connection.proxmox.key", "secret");
    page.press("connection.connect");
    page.sees("AA:BB:CC");
    page.press("connection.compare.no");
    page.press("connection.connect");
    page.press("connection.compare.yes");
    page.sees_in("environment.proxmox", "connection.works");
    page.sees("0abc1234");
    page.press_in("0abc1234", "lost.delete");
    page.press("lost.delete");
    page.misses("0abc1234");
    page.press("connection.undo");
    page.press("connection.script.copy");

    // The account of Amazon, with a wrong datum and another that is not known yet.
    page.refuses("/api/connections/cloud:aws");
    page.press_in("connection.cloud:aws.help", "connection.connect");
    page.press_in("connection.make-key", "copy");
    page.write("connection.cloud:aws.key", "secret");
    for (id, said) in [
        ("wrong", "connection.wrong"),
        ("old", "connection.see-step"),
    ] {
        page.write("connection.cloud:aws.id", id);
        page.press("connection.connect");
        page.sees(said);
    }
    page.write("connection.cloud:aws.id", "right");
    page.write("connection.cloud:aws.region", "eu-south-2");
    page.press("connection.connect");
    page.sees_in("environment.cloud:aws", "connection.works");
    page.sees("connection.balance.free");
    page.sees("connection.spent");
    page.press("connection.policy");
    page.press("connection.policy.copy");
    page.choose("connection.limit", "connection.limit.none");
    page.choose("connections.where", "environment.proxmox");
    page.reload();
    page.finds("document.getElementById('ui:cloud-limit').value === '0'");
    page.finds("document.getElementById('ui:environment').value === 'proxmox'");

    // What cannot be known of them is left out.
    is_down.store(true, Ordering::Relaxed);
    is_inside.store(true, Ordering::Relaxed);
    page.refuses("/api/connections/cloud:aws/balance");
    page.refuses("/api/connections/proxmox/lost");
    page.go("/");
    page.go("/connections");
    page.sees("connection.home.ready");
    page.sees_in("environment.cloud:aws", "error.unreachable");
    page.misses("connection.balance.free");
    is_down.store(false, Ordering::Relaxed);
    is_inside.store(false, Ordering::Relaxed);
    page.reload();
    page.press_in("environment.cloud:aws", "connection.forget");
    page.press("connection.forget");
    page.sees("connection.cloud:aws.help");

    // The other two.
    page.press_in("environment.cloud:oci", "connection.connect");
    page.sees("connection.cloud:oci.answer");
    page.go("/connections");
    page.press_in("environment.simulator:cml", "connection.connect");
    page.refuses("/api/connections/simulator:cml/install");
    page.press("connection.home.choose");
    page.press("app");
    page.press("files.up");
    page.press("files.folder.use");
    page.sees("error.no-cml-files");
    page.press("cancel");

    // What a certification asks of the learner.
    page.go("/connections");
    page.refuses("/api/learner-data/");
    page.press("data.write");
    page.write("La clave", "wrong");
    page.press("data.write");
    page.sees("error.invalid-data");
    page.write("La clave", "KEY-1234");
    page.press("data.write");
    page.sees("data.given");
    page.press_in("La clave", "data.change");
    page.press("cancel");

    // A lab that uses it. What it had outside cannot be given back.
    page.go(&format!(
        "/certifications/{}/exercises/copy-notice",
        bench.key
    ));
    page.press("exercise.start");
    page.sees("cost.before");
    page.press("cost.accept");
    page.sees("exercise.help");
    page.go("/labs");
    page.sees("cost.now");
    page.press("The notice");
    page.press("labs.stop");
    page.sees("labs.power.off");
    server.state().fails = Some("--remove".into());
    page.press("labs.delete");
    page.press("labs.delete");
    page.sees("labs.gone.help");
    // Also in its own screen, and not only in the notice.
    page.finds("document.querySelector('main .message.bad') !== null");
    page.sees("error.not-released");
    page.go("/labs");
    page.sees("error.not-released");

    // The server is not there any more, with a lab in it.
    page.go(&format!(
        "/certifications/{}/exercises/copy-notice",
        bench.key
    ));
    page.press("exercise.start");
    page.press("cost.accept");
    page.sees("exercise.help");
    page.press("lab.title");
    server.state().is_unreachable = true;
    page.press("labs.delete");
    page.press("labs.delete");
    page.press("labs.forget");
    page.press("labs.forget");
    page.sees("labs.gone.help");
    page.go("/connections");
    page.press("data.forget");
    page.press("data.forget");
    page.sees("data.none");
}

/// The systems of the labs, and the disks of the learner.
fn systems(browser: &Browser, name: &str) {
    let bench = bench(name);
    let own = bench.catalog.key("own-system");
    let office = bench.catalog.key("windows-office");
    for key in [&own, &office] {
        bench.app.install(key).unwrap();
        wait(&bench.app);
    }
    let disks = bench.folder.join("disks");
    let gone = bench.folder.join("gone");
    for folder in [&disks, &gone] {
        fs::create_dir(folder).unwrap();
    }
    fs::write(disks.join("mine.raw"), small_disk(1)).unwrap();
    let folder = bench.folder.clone();
    let between = move |asked: &str, body: &Value, answer: &dyn Fn() -> Response| {
        // Nothing is said of the folders of whoever runs the tests.
        if asked != "POST files" || !body["folder"].is_null() {
            return answer();
        }
        say(200, &own::browse(folder.to_str(), own::ENDINGS).unwrap())
    };
    let (_window, mut page) = visit_with(browser, name, &bench.app, between);

    // An exercise says what is missing.
    page.go(&format!("/certifications/{own}/exercises/add-volume"));
    page.press("own.choose");
    page.sees("own.any");
    page.sees("own.windows");
    page.press_in(SERVER, "own.choose");
    page.sees("gone");
    fs::remove_dir(&gone).unwrap();
    page.refuses("/api/files");
    page.press("gone");
    page.sees("error.no-path");
    page.press("disks");
    page.press("mine.raw");
    page.press("files.use");
    page.sees_in(SERVER, "own.yours");
    page.press_in(SERVER, "own.change");
    page.press("cancel");
    page.press_in(SERVER, "own.leave");
    page.press("own.leave");
    page.press_in("Small", "systems.delete");
    page.press("systems.delete");
    page.misses("Small");
}

/// What the learner chooses, and the copies of their data.
fn settings(browser: &Browser, name: &str) {
    let bench = bench(name);
    let (mut window, mut page) = visit(browser, name, &bench.app);
    let folder = bench.folder.join("downloads");
    fs::create_dir(&folder).unwrap();
    window.download_to(&folder);
    page.go("/settings");
    page.press("theme.light");
    page.finds("document.documentElement.style.colorScheme === 'light'");
    page.press("theme.use-dark");
    page.finds("document.documentElement.style.colorScheme === 'dark'");
    page.mark("settings.updates.automatic", true);
    page.mark("settings.labs.keep", true);
    page.choose("settings.reserve", "4 GB");
    page.reload();
    page.finds("document.getElementById('ui:reserve').value === '4096'");
    page.finds("document.getElementById('ui:labs-on-close').checked");
    page.finds("document.getElementById('ui:automatic-updates').checked");

    // In another language, everything changes at once.
    page.choose("settings.language", "Inglés");
    page.language = "en";
    page.sees("settings.updates.automatic");
    page.choose("settings.language", "settings.language.browser");
    page.language = "es";
    page.sees("settings.updates.automatic");

    // A copy is saved, and brought back after changing something.
    page.press("backup.export");
    let start = Instant::now();
    let copy = loop {
        let mut files = fs::read_dir(&folder)
            .unwrap()
            .map(|file| file.unwrap().path());
        if let Some(whole) = files.find(|file| file.extension().is_some_and(|kind| kind == "json"))
        {
            break whole;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the copy does not arrive"
        );
        thread::sleep(Duration::from_millis(20));
    };
    page.press("theme.light");
    page.finds("document.documentElement.style.colorScheme === 'light'");
    page.give("backup.import", &copy);
    page.sees("backup.import.question");
    page.press("backup.import");
    page.finds("document.documentElement.style.colorScheme === 'dark'");
    page.press("backup.automatic");
    page.press("backup.restore");
    page.press("backup.import");
    page.settle();

    // Everything is erased, and the page says that the application is closed.
    bench.open("create-user");
    page.press("erase");
    page.press("erase");
    page.sees("closed.title");
    bench.assert_nothing_left();
}

/// What the author of a certification sees in it.
fn author(browser: &Browser, name: &str) {
    let bench = draft(name, "single-server");
    let (_window, mut page) = visit(browser, name, &bench.app);
    let exercise = format!("/certifications/{}/exercises/create-group", bench.key);
    page.go(&exercise);
    page.press("author.try");
    page.sees("author.passed");
    page.press("exercise.start");
    page.sees("exercise.help");
    page.press("author.try");
    page.press("author.try");
    // It leaves the exercise when it ends.
    page.misses("exercise.help");
    page.sees("author.passed");

    // An error in its folder, and another one in that of another certification.
    let about = |id: &str| format!("certifications/{id}/certification.toml");
    for id in ["single-server", "many-tongues"] {
        bench.catalog.change(&about(id), "title = ", "titel = ");
    }
    follow(&bench);
    bench.app.events.changed("library");
    page.sees("author.stopped");
    page.press("author.see");
    page.sees("author.error");
    page.go("/catalog");
    page.press("catalog.refresh");
    page.sees("many-tongues");
}

/// The page in several tabs and in a narrow window, until the application is closed.
fn tabs(browser: &Browser, name: &str) {
    let bench = bench(name);
    let address = serve(&bench.app, Box::new(|_, _, answer| answer()));
    let mut window = browser.window(name, "es");
    let mut first = window.open(&address);
    let mut page = window.open(&address);
    first.go("/labs");
    page.go("/settings");
    page.press("menu.labs");
    page.run("history.back()");
    page.press("theme.light");
    first.finds("document.documentElement.style.colorScheme === 'light'");

    // One goes away before its turn to listen, and then the one that listens, whose place is for the other one.
    let mut third = window.open(&address);
    third.run("dispatchEvent(new PageTransitionEvent('pagehide'))");
    third.close();
    first.close();
    // Nothing of this screen is asked for again, so it is heard.
    bench
        .app
        .change_settings(&json!({ "theme": "dark" }))
        .unwrap();
    page.finds("document.documentElement.style.colorScheme === 'dark'");
    bench.open("create-user");
    page.press("menu.labs");
    page.press("La tripulación");
    page.sees("labs.power.on");

    // The browser can bring back a page as it was, which no longer hears anything, so it is loaded again.
    page.run(
        "globalThis.isOld = true;
        dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }))",
    );
    page.finds("!globalThis.isOld");
    // What was used in the one that went away is not always known.
    page.run("dispatchEvent(new PageTransitionEvent('pageshow'))");
    page.sees("labs.power.on");

    page.resize(500, 800);
    page.press("menu");
    page.key("Escape");
    page.press("menu");
    page.press("menu.settings");
    page.press("menu");
    let mut other = window.open(&address);
    page.press("close");
    page.press("close");
    page.sees("closed.title");
    other.sees("closed.title");
}

/// What only happens in some computers, or when something does not answer.
fn rare(browser: &Browser, name: &str) {
    let bench = bench(name);
    let fails = Arc::new(AtomicBool::new(false));
    let is_slow = Arc::new(AtomicBool::new(false));
    let holds = Arc::new(AtomicBool::new(false));
    let held = holds.clone();
    let exercise = format!("certifications/{}/exercises/create-group", bench.key);
    let last = Arc::new(Mutex::new(Instant::now()));
    let now = last.clone();
    let between = {
        let (fails, is_slow, view) = (fails.clone(), is_slow.clone(), format!("GET {exercise}"));
        move |asked: &str, _: &Value, answer: &dyn Fn() -> Response| {
            *now.lock().unwrap() = Instant::now();
            if asked == "GET labs" && fails.load(Ordering::Relaxed) {
                return say(
                    500,
                    &json!({ "error": "storage", "detail": "", "facts": null }),
                );
            }
            if is_slow.load(Ordering::Relaxed) && asked.starts_with("POST attempts") {
                thread::sleep(Duration::from_millis(1500));
            }
            while asked == "GET progress" && held.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(20));
            }
            if asked.ends_with("/power") {
                return say(
                    500,
                    &json!({ "error": "files", "detail": "", "facts": null }),
                );
            }
            let is_it = asked == view;
            let problem =
                json!({ "error": "no-hypervisor", "detail": "", "facts": { "can-prepare": true } });
            match is_it {
                true => changed(answer(), |view| view["problem"] = problem),
                false => answer(),
            }
        }
    };
    let (_window, mut page) = visit_with(browser, name, &bench.app, between);
    page.go(&format!("/{exercise}"));
    page.press("hyper-v.prepare");
    page.sees("hyper-v.restart");
    page.press("understood");

    // Some browsers do not let a page copy.
    bench.open("create-user");
    page.go("/labs");
    page.press("La tripulación");
    page.run("navigator.clipboard.writeText = async () => { throw new Error('no') }");
    page.press("copy");
    page.sees("labs.not-copied");
    page.press("understood");

    // Something fails, and stays said until it is closed.
    page.refuses("/api/labs/");
    page.press("labs.save");
    page.sees("error.files");
    page.press("notice.close");
    page.misses("error.files");

    // The screen says that it cannot be shown, until it can.
    page.go("/labs");
    page.sees("labs.save");
    is_so("the page has heard everything about the lab", || {
        last.lock().unwrap().elapsed() > Duration::from_millis(400)
    });
    page.refuses("/api/labs");
    fails.store(true, Ordering::Relaxed);
    // What is looked at now and then does not say anything if it fails.
    page.waits_refusals();
    page.sees("labs.save");
    bench.app.events.changed("labs");
    page.sees("error.storage");
    // Meanwhile it says how everything else goes.
    bench.app.change_power(&bench.lab(), "saved").unwrap();
    page.sees("activity.done");
    fails.store(false, Ordering::Relaxed);
    bench.app.events.changed("labs");
    page.sees("labs.power.saved");

    // The application takes too long to save what is written.
    page.go(&format!(
        "/certifications/{}/exercises/date-ledger",
        bench.key
    ));
    page.press("exercise.start");
    page.sees("exercise.help");
    is_slow.store(true, Ordering::Relaxed);
    page.write("exercise.answer", "abril");
    page.sees_meanwhile("ui.unsaved");
    page.misses("ui.unsaved");

    // A screen that takes too long says it.
    page.go("/progress");
    holds.store(true, Ordering::Relaxed);
    page.reload_seeing("loading");
    holds.store(false, Ordering::Relaxed);
    page.misses("loading");
    page.run("history.back()");
    page.finds("document.querySelector('main input[type=text]')?.value === 'abril'");
    page.run("document.querySelector('main input[type=text]').focus()");

    // What is written meanwhile waits for its turn, and is not lost with the page either.
    for month in ["mayo", "junio"] {
        page.run(&format!(
            "document.activeElement.value = '{month}';
            document.activeElement.dispatchEvent(new Event('input', {{ bubbles: true }}))"
        ));
        thread::sleep(Duration::from_millis(500));
    }
    page.reload();
    is_so("what is written last is saved", || {
        let view = bench.app.exercise(&bench.key, "date-ledger", "es").unwrap();
        view["attempt"]["given"]["month"] == "junio"
    });
    page.reload();
    page.finds("document.querySelector('main input[type=text]').value === 'junio'");

    // The browser goes on, with the connections that it keeps, but there is nobody using the application.
    is_so("somebody listens", || bench.app.events.are_listened());
    page.close();
    is_so("nobody listens", || !bench.app.events.are_listened());
}
