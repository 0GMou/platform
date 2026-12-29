//! A browser without a window, for the tests that use the page as a person does: they press what is seen, by its
//! name, and what goes wrong in the page is a failure. It is the Chrome of the computer, which is told what to do by
//! the protocol of its own tools: https://chromedevtools.github.io/devtools-protocol.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::net::TcpStream;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use std::{env, fs};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use platform::embedded;
use serde::Deserialize;
use serde_json::{Value, json};
use websocket::{Socket, TEXT};

/// What a screen can take. The computers of GitHub do many other things meanwhile.
pub const PATIENCE: Duration = Duration::from_secs(180);
const PAUSE: Duration = Duration::from_millis(10);
/// What a person does in a page.
const PERSON: &str = include_str!("browser.js");

pub struct Browser {
    process: Child,
    port: u16,
    /// Where it listens.
    line: String,
    folder: PathBuf,
    used: Arc<Mutex<Used>>,
}

/// Where the browser is, in the order in which they are tried. Any of them has the same engine.
fn program() -> PathBuf {
    if let Some(chosen) = env::var_os("TEST_BROWSER") {
        return chosen.into();
    }
    let folders: Vec<PathBuf>;
    let names: &[&str];
    if cfg!(windows) {
        let places = ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"];
        folders = places
            .iter()
            .filter_map(env::var_os)
            .map(PathBuf::from)
            .collect();
        names = &[
            r"Google\Chrome\Application\chrome.exe",
            r"Chromium\Application\chrome.exe",
            r"Microsoft\Edge\Application\msedge.exe",
        ];
    } else {
        folders = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect();
        names = &[
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
        ];
    }
    let all = names
        .iter()
        .flat_map(|name| folders.iter().map(move |folder| folder.join(name)));
    let mut found = all.filter(|place| place.is_file());
    found.next().expect(
        "the tests of the page need Chrome, Chromium or Edge, or the path of one of them in TEST_BROWSER",
    )
}

impl Browser {
    /// Opens one that knows nothing of any other, with its things in `folder`.
    pub fn open(folder: &Path) -> Self {
        let mut command = Command::new(program());
        command.args([
            "--headless",
            "--remote-debugging-port=0",
            "--no-first-run",
            "--no-default-browser-check",
            "--password-store=basic",
            "--mute-audio",
            "--disable-gpu",
            "--window-size=1400,1000",
            // All the pages go on at the same time, although only one of them could be in front.
            "--disable-background-timer-throttling",
            "--disable-backgrounding-occluded-windows",
            "--disable-renderer-backgrounding",
            // Nothing leaves this computer.
            "--no-proxy-server",
            "--disable-background-networking",
            "--disable-component-update",
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
            // In Windows it chooses its ports at random, and once in thousands of times it is one that is taken,
            // which is a failure.
            "--disable-features=TcpPortRandomizationWin",
            // The memory that a container gives for it is not enough.
            "--disable-dev-shm-usage",
        ]);
        command.arg(format!("--user-data-dir={}", folder.display()));
        // It refuses to protect itself when it runs as root, as in a container.
        #[cfg(unix)]
        if unsafe { libc::geteuid() } == 0 {
            command.arg("--no-sandbox");
        }
        let said = fs::File::create(folder.join("said.txt")).unwrap();
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(said);
        let mut process = command.arg("about:blank").spawn().unwrap();

        // It writes there where it listens.
        let place = folder.join("DevToolsActivePort");
        let start = Instant::now();
        let (port, line) = loop {
            let written = fs::read_to_string(&place).unwrap_or_default();
            if let Some((port, line)) = written.split_once('\n') {
                break (port.parse().unwrap(), line.trim().to_string());
            }
            let is_over = process.try_wait().unwrap().is_some();
            if is_over || start.elapsed() > PATIENCE {
                let _ = process.kill();
                let said = fs::read_to_string(folder.join("said.txt")).unwrap_or_default();
                panic!("the browser does not start: {said}");
            }
            thread::sleep(PAUSE);
        };
        Browser {
            process,
            port,
            line,
            folder: folder.into(),
            used: Arc::default(),
        }
    }

    /// A window with nothing of the others, as that of another person. What goes wrong in it leaves a picture that
    /// is called like it.
    pub fn window(&self, name: &str, language: &'static str) -> Window {
        let mut line = Line::open(self.port, &self.line);
        let version = line.ask("Browser.getVersion", json!({}));
        let context = line.ask("Target.createBrowserContext", json!({}))["browserContextId"].take();
        let permissions = json!({
            "browserContextId": context,
            "permissions": ["clipboardReadWrite", "clipboardSanitizedWrite"],
        });
        line.ask("Browser.grantPermissions", permissions);
        Window {
            port: self.port,
            line,
            context,
            agent: text(&version["userAgent"]).replace("Headless", ""),
            language,
            picture: self.folder.join(name).with_extension("png"),
            used: self.used.clone(),
        }
    }

    /// The functions of the page that have been called in any window, and those that have not.
    pub fn used(&self) -> Used {
        self.used.lock().unwrap().clone()
    }
}

/// Each function of the scripts of the page, by its file and where it begins and ends in it, with its name and
/// whether anything has called it.
pub type Used = BTreeMap<(String, u64, u64), (String, bool)>;

impl Drop for Browser {
    fn drop(&mut self) {
        // Asked for it, it ends what it had begun. Only its first program is ours. If it does not even listen, it
        // is ended without asking.
        let _line = panic::catch_unwind(AssertUnwindSafe(|| {
            let mut line = Line::open(self.port, &self.line);
            line.tell("Browser.close", json!({}));
            line
        }));
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if let Ok(Some(_)) = self.process.try_wait() {
                return;
            }
            thread::sleep(PAUSE);
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// A conversation with the browser or with one of its pages.
struct Line {
    socket: Socket<TcpStream>,
    asked: u64,
    /// What it has told without being asked.
    told: Vec<Value>,
}

impl Line {
    fn open(port: u16, path: &str) -> Self {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_nodelay(true).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let headers = websocket::headers([7; 16]);
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}\r\n"
        )
        .unwrap();
        // Nobody else is between them, so the mask does not have to be a secret.
        let socket = Socket::open(stream, || [1, 2, 3, 4]).unwrap();
        Line {
            socket,
            asked: 0,
            told: Vec::new(),
        }
    }

    fn tell(&mut self, method: &str, values: Value) {
        self.asked += 1;
        let message = json!({ "id": self.asked, "method": method, "params": values });
        self.socket
            .send(TEXT, message.to_string().as_bytes())
            .unwrap();
    }

    fn try_ask(&mut self, method: &str, values: Value) -> Result<Value, String> {
        self.tell(method, values);
        loop {
            // Each message is an object, so nothing of the next one is read.
            let mut messages = serde_json::Deserializer::from_reader(&mut self.socket);
            let mut message = Value::deserialize(&mut messages)
                .unwrap_or_else(|error| panic!("the browser does not answer to {method}: {error}"));
            if message["id"] != self.asked {
                self.told.push(message);
                continue;
            }
            return match message["error"].take() {
                Value::Null => Ok(message["result"].take()),
                error => Err(format!("{method}: {error}")),
            };
        }
    }

    fn ask(&mut self, method: &str, values: Value) -> Value {
        self.try_ask(method, values).unwrap()
    }
}

pub struct Window {
    port: u16,
    line: Line,
    context: Value,
    agent: String,
    language: &'static str,
    picture: PathBuf,
    used: Arc<Mutex<Used>>,
}

impl Window {
    /// Opens a tab with an address.
    pub fn open(&mut self, address: &str) -> Page {
        let values = json!({ "url": "about:blank", "browserContextId": self.context });
        let id = self.line.ask("Target.createTarget", values)["targetId"].take();
        let mut line = Line::open(self.port, &format!("/devtools/page/{}", text(&id)));
        for (method, values) in [
            ("Page.enable", json!({})),
            ("Runtime.enable", json!({})),
            ("Log.enable", json!({})),
            ("Profiler.enable", json!({})),
            (
                "Profiler.startPreciseCoverage",
                json!({ "callCount": true, "detailed": false }),
            ),
            (
                "Emulation.setFocusEmulationEnabled",
                json!({ "enabled": true }),
            ),
            // Drawing what turns is most of the work of the browser.
            (
                "Emulation.setEmulatedMedia",
                json!({ "features": [{ "name": "prefers-reduced-motion", "value": "reduce" }] }),
            ),
            (
                "Emulation.setUserAgentOverride",
                json!({ "userAgent": self.agent, "acceptLanguage": format!("{}-ES", self.language) }),
            ),
            (
                "Page.addScriptToEvaluateOnNewDocument",
                json!({ "source": format!("{PERSON}\nperson.prefixes = {};", *PREFIXES) }),
            ),
            ("Page.navigate", json!({ "url": address })),
        ] {
            line.ask(method, values);
        }
        let mut page = Page {
            line,
            language: self.language,
            picture: self.picture.clone(),
            refusals: Vec::new(),
            faults: Vec::new(),
            asked: None,
            is_closed: false,
            used: self.used.clone(),
        };
        page.settle();
        page
    }

    /// Waits until some of its tabs are at an address that begins like this.
    #[track_caller]
    pub fn opens(&mut self, address: &str, amount: usize) {
        let start = Instant::now();
        loop {
            let mut found = self.line.ask("Target.getTargets", json!({}))["targetInfos"].take();
            let all = found.as_array_mut().unwrap();
            all.retain(|one| one["browserContextId"] == self.context && one["type"] == "page");
            let opened = |one: &&Value| text(&one["url"]).starts_with(address);
            if all.iter().filter(opened).count() == amount {
                return;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{address} is not opened: {all:?}"
            );
            thread::sleep(PAUSE);
        }
    }

    /// Where what is downloaded is left.
    pub fn download_to(&mut self, folder: &Path) {
        let values = json!({
            "behavior": "allow",
            "browserContextId": self.context,
            "downloadPath": folder,
        });
        self.line.ask("Browser.setDownloadBehavior", values);
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // The browser may be what has failed, and it is closed at the end anyway.
        if thread::panicking() {
            return;
        }
        let values = json!({ "browserContextId": self.context });
        let _ = self.line.try_ask("Target.disposeBrowserContext", values);
    }
}

/// The texts of the interface in each language.
static TEXTS: LazyLock<BTreeMap<&str, BTreeMap<String, String>>> = LazyLock::new(|| {
    let read = |language| {
        let file = embedded::file(&format!("web/locales/{language}.json")).unwrap();
        (language, serde_json::from_slice(file).unwrap())
    };
    embedded::languages().map(read).collect()
});

/// How the names of the texts begin, to know one that is seen instead of its text.
static PREFIXES: LazyLock<Value> = LazyLock::new(|| {
    let names = TEXTS["en"].keys().filter_map(|name| name.split_once('.'));
    json!(names.map(|(prefix, _)| prefix).collect::<BTreeSet<_>>())
});

/// Whether an address ends with this path, or goes through it when it ends with `/`.
fn is_in(address: &str, path: &str) -> bool {
    let address = address.split('?').next().unwrap_or_default();
    address.ends_with(path) || path.ends_with('/') && address.contains(path)
}

/// A tab. Whoever uses it says what is pressed by the name of its text of the interface or, for what is not of the
/// interface, by its own text. What a person has to wait for, it waits for too.
pub struct Page {
    line: Line,
    pub language: &'static str,
    picture: PathBuf,
    /// What the application is going to refuse, and whether it has already done it.
    refusals: Vec<(String, bool)>,
    faults: Vec<String>,
    /// The field that asks for a file.
    asked: Option<Value>,
    is_closed: bool,
    used: Arc<Mutex<Used>>,
}

impl Page {
    /// All the ways in which the interface says a text, with its plurals. None if it is not of the interface.
    fn known(&self, name: &str) -> Vec<String> {
        let texts = &TEXTS[self.language];
        let plurals =
            ["one", "two", "few", "many", "other"].map(|plural| format!("{name}.{plural}"));
        let all = plurals.iter().map(String::as_str).chain([name]);
        all.filter_map(|name| texts.get(name).cloned()).collect()
    }

    fn is_known(&self, name: &str) -> bool {
        !self.known(name).is_empty()
    }

    fn said(&self, name: &str) -> Vec<String> {
        let known = self.known(name);
        if known.is_empty() {
            vec![name.to_string()]
        } else {
            known
        }
    }

    /// Runs something in the page. Nothing, if the page is going to another one.
    #[track_caller]
    pub fn run(&mut self, code: &str) -> Option<Value> {
        // Some things can only be done while a person is pressing.
        let values = json!({ "expression": code, "returnByValue": true, "userGesture": true, "awaitPromise": true });
        let mut answer = self.line.try_ask("Runtime.evaluate", values).ok()?;
        let failure = &answer["exceptionDetails"];
        assert!(failure.is_null(), "{code}: {failure}");
        Some(answer["result"]["value"].take())
    }

    /// Asks for something until the page does it.
    #[track_caller]
    fn until(&mut self, function: &str, values: &Value) {
        self.until_so(function, &values.to_string());
    }

    /// The same, with what it receives as it is written in its language.
    #[track_caller]
    fn until_so(&mut self, function: &str, values: &str) {
        let start = Instant::now();
        loop {
            let done = self.run(&format!("person.act({function:?}, {values})"));
            self.listen();
            if let Some([faults, lack]) = done.as_ref().and_then(|done| done.as_array()?.as_array())
            {
                let faults = faults.as_array().unwrap().iter();
                self.faults
                    .extend(faults.map(|fault| text(fault).to_string()));
                self.check();
                if lack.is_null() {
                    return;
                }
            }
            if start.elapsed() > PATIENCE {
                self.fail(&format!("{function} {values}: {done:?}"));
            }
            thread::sleep(PAUSE);
        }
    }

    /// What the page has told: what has gone wrong in it.
    fn listen(&mut self) {
        for told in std::mem::take(&mut self.line.told) {
            let values = &told["params"];
            match text(&told["method"]) {
                "Runtime.exceptionThrown" => {
                    let details = &values["exceptionDetails"];
                    let said = details["exception"]["description"].as_str();
                    let said = said.unwrap_or(text(&details["text"]));
                    self.faults.push(format!(
                        "{said} ({}:{})",
                        text(&details["url"]),
                        details["lineNumber"]
                    ));
                }
                "Runtime.consoleAPICalled"
                    if matches!(text(&values["type"]), "error" | "warning" | "assert") =>
                {
                    self.faults
                        .push(format!("the console says: {}", values["args"]));
                }
                "Log.entryAdded" if values["entry"]["level"] == "error" => {
                    let entry = &values["entry"];
                    let address = text(&entry["url"]);
                    let mut is_known = false;
                    for (path, has_happened) in &mut self.refusals {
                        if entry["source"] == "network" && is_in(address, path) {
                            (is_known, *has_happened) = (true, true);
                        }
                    }
                    if !is_known {
                        self.faults
                            .push(format!("{} ({address})", text(&entry["text"])));
                    }
                }
                "Page.fileChooserOpened" => self.asked = Some(values["backendNodeId"].clone()),
                _ => {}
            }
        }
    }

    #[track_caller]
    fn check(&mut self) {
        if !self.faults.is_empty() {
            let faults = std::mem::take(&mut self.faults).join("\n");
            self.fail(&faults);
        }
    }

    /// Ends the test, with what a person would have seen.
    #[track_caller]
    fn fail(&mut self, reason: &str) -> ! {
        let seen = self.run("[person.path(), person.text()]");
        let picture = self.line.try_ask("Page.captureScreenshot", json!({}));
        if let Ok(picture) = picture
            && let Ok(picture) = STANDARD.decode(text(&picture["data"]))
        {
            let _ = fs::write(&self.picture, picture);
        }
        panic!("{reason}\n{seen:?}\n{}", self.picture.display());
    }

    /// Waits until the screen that was asked for is there.
    #[track_caller]
    pub fn settle(&mut self) {
        self.until("rest", &Value::Null);
    }

    /// Presses a button or a link.
    #[track_caller]
    pub fn press(&mut self, name: &str) {
        self.until(
            "press",
            &json!({ "name": self.said(name), "whole": self.is_known(name) }),
        );
    }

    /// The same, in the piece of the screen that says something.
    #[track_caller]
    pub fn press_in(&mut self, piece: &str, name: &str) {
        let values = json!({ "name": self.said(name), "whole": self.is_known(name), "within": self.said(piece) });
        self.until("press", &values);
    }

    /// Leaves an option chosen or not.
    #[track_caller]
    pub fn mark(&mut self, name: &str, marked: bool) {
        self.until(
            "mark",
            &json!({ "name": self.said(name), "marked": marked }),
        );
    }

    #[track_caller]
    pub fn write(&mut self, name: &str, text: &str) {
        self.until("write", &json!({ "name": self.said(name), "text": text }));
    }

    /// Chooses one of a list.
    #[track_caller]
    pub fn choose(&mut self, name: &str, option: &str) {
        self.until(
            "choose",
            &json!({ "name": self.said(name), "option": self.said(option) }),
        );
    }

    /// Waits until something is seen.
    #[track_caller]
    pub fn sees(&mut self, name: &str) {
        self.until("sees", &json!({ "said": self.said(name) }));
    }

    /// The same, also before what was asked for has arrived.
    #[track_caller]
    pub fn sees_meanwhile(&mut self, name: &str) {
        self.until("meanwhile", &json!({ "said": self.said(name) }));
    }

    #[track_caller]
    pub fn sees_in(&mut self, piece: &str, name: &str) {
        self.until(
            "sees",
            &json!({ "said": self.said(name), "within": self.said(piece) }),
        );
    }

    /// Waits until something is no longer seen.
    #[track_caller]
    pub fn misses(&mut self, name: &str) {
        self.until("misses", &json!({ "said": self.said(name) }));
    }

    /// Goes to an address of the application, as with a link.
    #[track_caller]
    pub fn go(&mut self, path: &str) {
        self.until("go", &json!(path));
    }

    /// The address of the screen.
    pub fn path(&mut self) -> String {
        text(&self.run("person.path()").unwrap_or_default()).to_string()
    }

    /// Waits until something of the page is true, which is told in its language.
    #[track_caller]
    pub fn finds(&mut self, condition: &str) {
        self.until_so("finds", &format!("() => ({condition})"));
    }

    /// The last text that the page has copied.
    pub fn copied(&mut self) -> String {
        text(&self.run("person.copied()").unwrap_or_default()).to_string()
    }

    /// Tells that the application is going to refuse this path, or any that goes through it when it ends with `/`.
    /// The browser writes it in its console.
    pub fn refuses(&mut self, path: &str) {
        self.refusals.push((path.into(), false));
    }

    /// Waits until everything that was going to be refused has been, and the page has had time to say it.
    #[track_caller]
    pub fn waits_refusals(&mut self) {
        let start = Instant::now();
        while !self.refusals.iter().all(|(_, has_happened)| *has_happened) {
            assert!(start.elapsed() < PATIENCE, "nothing has been refused");
            self.run("true");
            self.listen();
            thread::sleep(PAUSE);
        }
        thread::sleep(Duration::from_millis(200));
    }

    /// Presses a key.
    pub fn key(&mut self, name: &str) {
        let code = match name {
            "Escape" => 27,
            "Enter" => 13,
            "Tab" => 9,
            _ => panic!("{name}"),
        };
        let written = if name == "Enter" { "\r" } else { "" };
        for kind in ["keyDown", "keyUp"] {
            let values = json!({ "type": kind, "key": name, "code": name, "windowsVirtualKeyCode": code, "text": written });
            self.line.ask("Input.dispatchKeyEvent", values);
        }
    }

    /// The width and the height of its window.
    pub fn resize(&mut self, width: u32, height: u32) {
        let values =
            json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false });
        self.line.ask("Emulation.setDeviceMetricsOverride", values);
    }

    /// Loads it again, with nothing of what the browser had kept.
    #[track_caller]
    pub fn reload(&mut self) {
        self.note();
        self.line.ask("Page.reload", json!({ "ignoreCache": true }));
        self.settle();
    }

    /// The same, with something that is only there until everything arrives.
    #[track_caller]
    pub fn reload_seeing(&mut self, name: &str) {
        self.note();
        self.line.ask("Page.reload", json!({ "ignoreCache": true }));
        self.sees_meanwhile(name);
    }

    /// Closes it.
    #[track_caller]
    pub fn close(mut self) {
        self.settle();
        self.note();
        self.line.ask("Page.close", json!({}));
        self.is_closed = true;
    }

    /// Gives a file to the button that asks for one.
    #[track_caller]
    pub fn give(&mut self, name: &str, file: &Path) {
        self.line.ask(
            "Page.setInterceptFileChooserDialog",
            json!({ "enabled": true }),
        );
        self.press(name);
        let start = Instant::now();
        while self.asked.is_none() {
            if start.elapsed() > PATIENCE {
                self.fail("no file is asked for");
            }
            self.settle();
        }
        let field = self.asked.take();
        let values = json!({ "files": [file], "backendNodeId": field });
        self.line.ask("DOM.setFileInputFiles", values);
    }

    /// Keeps which functions have been called until now.
    fn note(&mut self) {
        let taken = self.line.ask("Profiler.takePreciseCoverage", json!({}))["result"].take();
        let mut used = self.used.lock().unwrap();
        for script in taken.as_array().unwrap() {
            let Some((_, file)) = text(&script["url"]).split_once("/js/") else {
                continue;
            };
            for function in script["functions"].as_array().unwrap() {
                let place = &function["ranges"][0];
                let [start, end, count] =
                    ["startOffset", "endOffset", "count"].map(|name| place[name].as_u64().unwrap());
                let name = text(&function["functionName"]).to_string();
                let known = used
                    .entry((file.to_string(), start, end))
                    .or_insert((name, false));
                known.1 |= count > 0;
            }
        }
    }
}

impl Drop for Page {
    /// Nothing can have gone wrong until its end.
    fn drop(&mut self) {
        if self.is_closed || thread::panicking() {
            return;
        }
        self.settle();
        self.note();
        let missing = self.refusals.iter().find(|(_, has_happened)| !has_happened);
        if let Some((path, _)) = missing {
            let reason = format!("{path} has not been refused");
            self.fail(&reason);
        }
    }
}
