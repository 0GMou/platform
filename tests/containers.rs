//! Labs with real containers, made with the program that this computer has. They only run when they
//! are asked for: `cargo test --test containers -- --ignored --nocapture`.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use std::{fs, thread};

use platform::app::App;
use platform::error::Code;
use platform::labs::container::Containers;
use platform::labs::environments::Environments;
use platform::paths::Paths;
use serde_json::{Value, json};
use standard::catalog::INDEX;

const CERTIFICATION: &str = "other-environments";

struct Bench {
    folder: PathBuf,
    app: Arc<App>,
    key: String,
    /// Podman or Docker.
    engine: String,
}

/// The catalog of the tests with some files more. Its images are the real ones.
fn bench(name: &str, files: &[(&str, &str)]) -> Bench {
    let folder = common::workspace(name);
    let catalog = common::Catalog::serve(&folder);
    for (file, content) in files {
        let certification = catalog.folder.join("certifications").join(CERTIFICATION);
        let file = certification.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    let index = standard::catalog::read(&catalog.folder).index;
    fs::write(catalog.folder.join(INDEX), index.expect("a valid catalog")).unwrap();
    let app = open(&folder.join("app"));
    app.link(&catalog.address).unwrap();
    let key = catalog.key(CERTIFICATION);
    app.install(&key).unwrap();
    finish(&app);
    let engine = ["podman", "docker"].into_iter().find(|engine| {
        let output = Command::new(engine).arg("info").output();
        output.is_ok_and(|output| output.status.success())
    });
    Bench {
        engine: engine.expect("Podman or Docker").to_string(),
        folder,
        app,
        key,
    }
}

/// A test that fails does not leave its containers.
impl Drop for Bench {
    fn drop(&mut self) {
        finish(&self.app);
        let labs = self.app.labs().unwrap_or_default();
        for lab in labs["labs"].as_array().into_iter().flatten() {
            let _ = self.app.delete_lab(lab["id"].as_str().unwrap_or_default());
        }
        finish(&self.app);
    }
}

fn open(folder: &Path) -> Arc<App> {
    let paths = Paths::create(folder).unwrap();
    let containers = Arc::new(Containers::new(&paths));
    common::open_with(folder, Environments::new(vec![containers]))
}

/// Downloading an image takes longer than what the other tests wait.
fn finish(app: &App) {
    while app.is_busy() {
        thread::sleep(Duration::from_millis(50));
    }
}

impl Bench {
    fn exercise(&self, id: &str) -> Value {
        finish(&self.app);
        let view = self.app.exercise(&self.key, id, "es").unwrap();
        assert!(view["problem"].is_null(), "{}", view["problem"]);
        view
    }

    fn open(&self, id: &str) -> Value {
        self.app
            .open_exercise(&self.key, id, "es", None, false)
            .unwrap();
        self.exercise(id)
    }

    fn grade(&self, id: &str) -> Value {
        let lab = self.exercise(id)["lab"]["id"].clone();
        self.app.grade(lab.as_str().unwrap()).unwrap();
        self.exercise(id)["attempt"].clone()
    }

    /// Writes something in the terminal of the learner, who enters with the command of the page.
    fn learner(&self, view: &Value, machine: usize, command: &str) -> String {
        let access = &view["lab"]["machines"][machine]["access"];
        let access = access.as_str().unwrap().replace(" -it ", " -i ");
        let mut words = access.split(' ');
        let mut process = Command::new(words.next().unwrap())
            .args(words)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = process.stdin.take().unwrap();
        writeln!(input, "{command}").unwrap();
        drop(input);
        let output = process.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let errors = String::from_utf8_lossy(&output.stderr);
        println!("$ {command}\n{said}{errors}");
        said
    }

    /// Everything that the program has of a lab.
    fn left(&self, lab: &str) -> Vec<String> {
        let ask = |arguments: &[&str]| {
            let output = Command::new(&self.engine).args(arguments).output().unwrap();
            assert!(output.status.success());
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let all = [
            ask(&["ps", "--all", "--format", "{{.Names}}"]),
            ask(&["network", "ls", "--format", "{{.Name}}"]),
            ask(&["images", "--format", "{{.Repository}}:{{.Tag}}"]),
        ];
        let all = all.iter().flat_map(|names| names.lines());
        all.filter(|name| name.contains(lab))
            .map(str::to_string)
            .collect()
    }

    /// What the program has of labs that are not in this test nor in those that run at once.
    fn lost(&self) -> Vec<String> {
        let mut left = self.left(common::identifier());
        for test in fs::read_dir(self.folder.parent().unwrap()).unwrap() {
            let labs = fs::read_dir(test.unwrap().path().join("app/labs"));
            for lab in labs.into_iter().flatten().flatten() {
                let lab = lab.file_name().to_string_lossy().into_owned();
                left.retain(|name| !name.contains(&lab));
            }
        }
        left
    }

    fn delete(&self, lab: &str) {
        self.app.delete_lab(lab).unwrap();
        finish(&self.app);
        assert_eq!(self.app.labs().unwrap()["labs"], json!([]));
        assert_eq!(self.left(lab), Vec::<String>::new());
        for folder in ["labs", "staging"] {
            let folder = self.folder.join("app").join(folder);
            assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
        }
    }
}

#[test]
#[ignore = "needs Podman or Docker"]
fn a_container_from_beginning_to_end() {
    let bench = bench("container-life", &[]);
    let view = bench.open("write-note");
    let lab = view["lab"]["id"].as_str().unwrap().to_string();
    assert_eq!(view["lab"]["machines"][0]["power"], "on");
    assert_eq!(bench.grade("write-note")["points"], 0.0);

    let power = |wanted: &str| {
        bench.app.change_power(&lab, wanted).unwrap();
        bench.exercise("write-note")["lab"]["machines"][0]["power"].clone()
    };
    assert_eq!(bench.learner(&view, 0, "pwd; hostname"), {
        let user = view["lab"]["machines"][0]["user"].as_str().unwrap();
        format!("/home/{user}\nbox")
    });
    // The names that it knows are kept too, although they are of the program for each start.
    bench.learner(
        &view,
        0,
        "echo one > note; echo '10.9.9.9 far' | sudo tee -a /etc/hosts",
    );
    let read = |view: &Value| bench.learner(view, 0, "cat note; getent hosts far | cut -d' ' -f1");
    for (first, last) in [("saved", "off"), ("off", "off"), ("restart", "on")] {
        assert_eq!(power(first), last);
        assert_eq!(power("on"), "on");
        assert_eq!(read(&view), "one\n10.9.9.9");
    }

    bench.app.save_point(&lab, "Antes").unwrap();
    let points = bench.exercise("write-note")["lab"]["points"].clone();
    let point = points[0]["id"].as_str().unwrap();
    bench.learner(&view, 0, "echo two > note; echo | sudo tee /etc/hosts");
    // As the solution says.
    bench.learner(&view, 0, "echo Lumen | sudo tee /srv/note");
    let passed = bench.grade("write-note");
    assert_eq!(passed["points"], passed["maximum"], "{passed}");
    for _ in 0..2 {
        bench.app.restore_point(&lab, point).unwrap();
        let view = bench.exercise("write-note");
        assert_eq!(read(&view), "one\n10.9.9.9");
        assert_eq!(bench.grade("write-note")["points"], 0.0);
    }
    bench.app.remove_point(&lab, point).unwrap();
    assert_eq!(bench.exercise("write-note")["lab"]["points"], json!([]));

    // It goes on after closing the application, and starting again takes back what was done.
    let image = bench.app.labs().unwrap()["images"][0]["id"].clone();
    let refused = bench.app.remove_image(image.as_str().unwrap());
    assert_eq!(refused.unwrap_err().code, Code::LabsExist);
    let view = bench.open("write-note");
    let note = "cat note 2>/dev/null; echo .";
    assert_eq!(bench.learner(&view, 0, note), ".");
    assert_eq!(view["lab"]["id"], *lab);

    // Deleted by other means, it is known.
    let name = bench.left(&lab)[0].clone();
    let removed = Command::new(&bench.engine)
        .args(["rm", "-f", &name])
        .output();
    assert!(removed.unwrap().status.success());
    let view = bench.exercise("write-note");
    assert_eq!(view["lab"]["machines"][0]["power"], "missing");
    bench.delete(&lab);

    // Cancelled halfway.
    for wait in [100, 400, 900] {
        let opened = bench
            .app
            .open_exercise(&bench.key, "write-note", "es", None, false);
        opened.unwrap();
        thread::sleep(Duration::from_millis(wait));
        let lab = bench.app.labs().unwrap()["labs"][0].clone();
        println!("{wait} ms: {}", lab["stage"]);
        if let Some(place) = lab["place"].as_str() {
            bench.app.cancel(place);
        }
        finish(&bench.app);
        // It could have ended before.
        match bench.app.labs().unwrap()["labs"][0]["id"].as_str() {
            Some(lab) => bench.delete(lab),
            None => {
                // Another test can be deleting its own now.
                if !bench.lost().is_empty() {
                    thread::sleep(Duration::from_secs(10));
                }
                assert_eq!(bench.lost(), Vec::<String>::new());
            }
        }
    }
    bench.app.remove_image(image.as_str().unwrap()).unwrap();
}

const LAB: &str = r#"
title = "Two containers"

[[networks]]
id = "front"
cidr = "FRONT.0.0/24"
INTERNET

[[networks]]
id = "back"
cidr = "BACK.0.0/24"

[[machines]]
id = "client"
image = "debian-container"
cpus = { minimum = 1, ideal = 1 }
memory-mib = { minimum = 64, ideal = 128 }
disk-gib = 1
interfaces = [{ network = "front", address = "FRONT.0.1" }]

[[machines]]
id = "server"
image = "debian-container"
cpus = { minimum = 1, ideal = 1 }
memory-mib = { minimum = 64, ideal = 128 }
disk-gib = 1
interfaces = [
  { network = "front", address = "FRONT.0.20" },
  { network = "back", address = "BACK.0.20" },
]
"#;

const SCENARIO: &str = r#"
title = "Two containers"
lab = "pair"

[[prepare]]
machine = "server"
file = "files/listen.pl"
to = "/usr/local/bin/listen"
mode = "755"

[[prepare]]
machine = "server"
run = "groupadd -g 3000 crew && useradd -m -u 3001 -G crew ana && echo 'ana:one $1 two' | chpasswd && { nohup listen > /dev/null 2>&1 & }"

[[prepare]]
machine = "server"
file = "files/listen.pl"
to = "/srv/special"
owner = "ana"
mode = "6750"
"#;

/// There are few programs in the image, and this is one of them.
const PROGRAM: &str = r#"#!/usr/bin/perl
use IO::Socket::INET;
my $door = IO::Socket::INET->new(Listen => 5, LocalPort => 7000, ReuseAddr => 1) or die;
while (my $visit = $door->accept) { print $visit "hello\n"; close $visit; }
"#;

const EXERCISE: &str = r#"
block = "container"
title = "Look at everything"
scenario = "pair"
statement = "Create `/srv/shared` in `server`, for `ana` and `crew`."
solution = "Run `sudo install -d -o ana -g crew -m 750 /srv/shared`."

[[objectives]]
id = "ready"
title = "What was prepared is there"
checks = [
  { kind = "user", machine = "server", name = "ana", uid = 3001, groups = ["crew"], password = "one $1 two" },
  { kind = "group", machine = "server", name = "crew", gid = 3000 },
  { kind = "group", machine = "server", name = "other", exists = false },
  { kind = "file", machine = "server", path = "/srv/special", owner = "ana", mode = "6750" },
  { kind = "port", machine = "server", port = 7000, open = true },
  { kind = "port", machine = "server", port = 7001, open = false },
  { kind = "port", machine = "server", port = 7000, open = true, from = "client" },
  { kind = "port", machine = "server", port = 7001, open = false, from = "client" },
  { kind = "command", machine = "client", run = "echo one; exit 3", exit-code = 3, output-equals = "one" },
  { kind = "command", machine = "client", run = "id -un", as-learner = true, output-matches = "^[a-z]+$" },
]

[[objectives]]
id = "folder"
title = "The folder is right"
checks = [{ kind = "file", machine = "server", path = "/srv/shared", type = "directory", owner = "ana", group = "crew", mode = "750" }]
"#;

const APPLYING: &str = r#"
block = "container"
title = "Apply it in a new one"
scenario = "pair"
statement = "It is checked in a `server` as you found it."
solution = "There is nothing to do."
clean = ["server"]

[[apply]]
machine = "server"
run = "test ! -e /srv/word && echo applied > /srv/word"

[[objectives]]
id = "word"
title = "The word is written"
checks = [{ kind = "file", machine = "server", path = "/srv/word", contains = "applied" }]
"#;

/// Each test has its own networks: with Docker, two labs cannot have the same addresses at once.
fn pair(name: &str, networks: [&str; 2], internet: &str) -> Bench {
    let lab = LAB.replace("INTERNET", internet);
    let lab = lab
        .replace("FRONT", networks[0])
        .replace("BACK", networks[1]);
    let files = [
        ("labs/pair.toml", lab.as_str()),
        ("scenarios/pair.toml", SCENARIO),
        ("exercises/look.toml", EXERCISE),
        ("exercises/apply.toml", APPLYING),
        ("files/listen.pl", PROGRAM),
    ];
    bench(name, &files)
}

/// Program that tries to reach an address.
fn tries(address: &str, port: u16) -> String {
    format!("timeout 5 bash -c '</dev/tcp/{address}/{port}' 2>/dev/null && echo yes || echo no")
}

#[test]
#[ignore = "needs Podman or Docker"]
fn containers_see_each_other_and_nothing_else() {
    let bench = pair("container-pair", ["10.41", "10.42"], "");
    let view = bench.open("look");
    let lab = view["lab"]["id"].as_str().unwrap().to_string();
    let graded = bench.grade("look");
    let results = &graded["objectives"];
    assert_eq!(results[0]["result"]["achieved"], true, "{results}");
    assert_eq!(results[1]["result"]["achieved"], false, "{results}");
    let solve = "sudo install -d -o ana -g crew -m 750 /srv/shared";
    bench.learner(&view, 1, solve);
    let graded = bench.grade("look");
    assert_eq!(graded["points"], graded["maximum"], "{graded}");

    // No engine tells a machine the names of the others: that can be what an exercise asks for.
    let names = "timeout 5 getent hosts server || echo unknown";
    assert_eq!(bench.learner(&view, 0, names), "unknown");

    // Neither the internet nor this computer, by any of its addresses.
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let reach = |address: &str, port| bench.learner(&view, 0, &tries(address, port));
    assert_eq!(reach("10.41.0.20", 7000), "yes");
    assert_eq!(reach("1.1.1.1", 443), "no");
    // The server listens in its other network too, but the client is not in it.
    let behind = tries("10.42.0.20", 7000);
    assert_eq!(bench.learner(&view, 1, &behind), "yes");
    assert_eq!(bench.learner(&view, 0, &behind), "no");
    for address in own_addresses().iter().map(String::as_str).chain([
        "10.41.0.254",
        "10.42.0.254",
        "10.41.0.1",
        "169.254.1.1",
        "169.254.1.2",
    ]) {
        assert_eq!(reach(address, port), "no", "{address}");
    }
    bench.delete(&lab);
}

#[test]
#[ignore = "needs Podman or Docker"]
fn what_is_running_goes_on_when_it_is_checked_in_a_clean_container() {
    let bench = pair("container-clean", ["10.43", "10.44"], "");
    let view = bench.open("apply");
    let lab = view["lab"]["id"].as_str().unwrap().to_string();
    bench.learner(&view, 0, "nohup sleep 987 > /dev/null 2>&1 &");
    bench.learner(&view, 1, "echo mine > ~/note");
    for _ in 0..2 {
        let graded = bench.grade("apply");
        assert_eq!(graded["points"], graded["maximum"], "{graded}");
    }
    let sleeping = "cat /proc/[0-9]*/comm | grep -c '^sleep$'";
    assert_eq!(bench.learner(&view, 0, sleeping), "1");
    let kept = "cat ~/note; ls /srv/word 2> /dev/null";
    assert_eq!(bench.learner(&view, 1, kept), "mine");
    bench.delete(&lab);
}

/// The smallest image, whose shell does not collect what others leave.
const SMALL: &str = r#"
title = "Alpine"
os = "linux"
architecture = "x86-64"

[[sources]]
kind = "container"
reference = "docker.io/library/alpine:3.25.1@sha256:4982316723c1242097cdb63f1362899011d8f95168da8a619a774453b7d9e1c1"
size-mib = 4
"#;

const SMALL_LAB: &str = r#"
title = "A small one"

[[machines]]
id = "small"
image = "small-container"
cpus = { minimum = 1, ideal = 1 }
memory-mib = { minimum = 64, ideal = 128 }
disk-gib = 1
"#;

const SMALL_SCENARIO: &str = r#"
title = "A small one"
lab = "small"
"#;

const ENDLESS: &str = r#"
block = "container"
title = "What never ends"
scenario = "small"
statement = "Create `/srv/end`."
solution = "Run `touch /srv/end`."

[[objectives]]
id = "own"
title = "With a session of its own"
checks = [{ kind = "command", run = "[ -e /srv/end ] || setsid sleep 1000", timeout-seconds = 1 }]

[[objectives]]
id = "other"
title = "As someone else"
checks = [{ kind = "command", run = "[ -e /srv/end ] || su - student -c 'sleep 1000'", timeout-seconds = 1 }]
"#;

#[test]
#[ignore = "needs Podman or Docker"]
fn nothing_is_left_of_what_is_checked() {
    let files = [
        ("images/small-container.toml", SMALL),
        ("labs/small.toml", SMALL_LAB),
        ("scenarios/small.toml", SMALL_SCENARIO),
        ("exercises/endless.toml", ENDLESS),
    ];
    let bench = bench("container-small", &files);
    let view = bench.open("endless");
    let lab = view["lab"]["id"].as_str().unwrap().to_string();
    assert_eq!(bench.grade("endless")["points"], 0.0);
    bench.learner(&view, 0, "touch /srv/end");
    let graded = bench.grade("endless");
    assert_eq!(graded["points"], graded["maximum"], "{graded}");
    // What `timeout` leaves there takes a second to end.
    let dead = "sleep 3; cat /proc/[0-9]*/stat | grep -c ') Z '; pgrep sleep";
    assert_eq!(bench.learner(&view, 0, dead), "0");
    bench.delete(&lab);
}

fn own_addresses() -> Vec<String> {
    let output = Command::new("hostname").arg("-I").output();
    let said = output.map(|output| output.stdout).unwrap_or_default();
    let said = String::from_utf8_lossy(&said).into_owned();
    said.split_whitespace()
        .filter(|address| !address.contains(':'))
        .map(str::to_string)
        .collect()
}

/// Podman can give a container the internet without the network of the learner. Docker cannot, nor an
/// administrator, so it is refused before making anything.
#[test]
#[ignore = "needs Podman or Docker"]
fn a_container_only_gets_the_internet() {
    let bench = pair("container-internet", ["10.45", "10.46"], "internet = true");
    let user = Command::new("id").arg("-u").output();
    let is_administrator = user.is_ok_and(|user| user.stdout == b"0\n");
    if bench.engine == "docker" || is_administrator {
        let opened = bench
            .app
            .open_exercise(&bench.key, "look", "es", None, false);
        let code = opened.map_or_else(
            |error| error.code.name().to_string(),
            |()| {
                finish(&bench.app);
                let view = bench.app.exercise(&bench.key, "look", "es").unwrap();
                view["problem"]["error"].as_str().unwrap().to_string()
            },
        );
        assert_eq!(code, "no-container-internet");
        assert_eq!(bench.app.labs().unwrap()["labs"], json!([]));
        return;
    }
    let view = bench.open("look");
    let lab = view["lab"]["id"].as_str().unwrap().to_string();
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let reach = |address: &str, port| bench.learner(&view, 0, &tries(address, port));
    let check = || {
        assert_eq!(reach("deb.debian.org", 443), "yes");
        for address in own_addresses().iter().map(String::as_str).chain([
            "169.254.1.1",
            "169.254.1.2",
            "169.254.169.254",
            "host.containers.internal",
        ]) {
            assert_eq!(reach(address, port), "no", "{address}");
        }
    };
    check();
    // The way out cannot be opened from inside.
    let status = bench.learner(&view, 0, "grep CapEff /proc/self/status; ls /usr/sbin/ip");
    assert!(status.contains("CapEff"));
    for power in ["off", "on"] {
        bench.app.change_power(&lab, power).unwrap();
        finish(&bench.app);
    }
    check();
    bench.delete(&lab);
}
