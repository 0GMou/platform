//! The program that runs the containers. Podman and Docker understand almost the same orders.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use std::{io, thread};

use standard::network::Network;

use super::super::computer::own_addresses;
use super::super::lab::host;
use super::Container;
use crate::error::{Code, Error, Result};

const PATIENCE: Duration = Duration::from_secs(120);
const PAUSE: Duration = Duration::from_millis(10);
/// The most that is read of what a program says. What runs in a container could never stop.
const OUTPUT_LIMIT: u64 = 64 * 1024 * 1024;
/// Where a container with internet cannot go: this computer, its network and the other labs.
const PRIVATE: [&str; 6] = [
    "10.0.0.0/8",
    "100.64.0.0/10",
    "169.254.0.0/16",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "224.0.0.0/3",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Podman,
    Docker,
}

/// What a program has said and its exit code, if it ended in time.
pub struct Said {
    pub code: Option<i32>,
    pub output: Vec<u8>,
    pub errors: String,
}

impl Engine {
    /// The first one that answers. Podman does not need any administrator.
    pub fn find() -> Result<Self> {
        let mut problems = Vec::new();
        for (engine, question) in [
            (Engine::Podman, ["info", "--format", "{{.Host.OS}}"]),
            (Engine::Docker, ["version", "--format", "{{.Server.Os}}"]),
        ] {
            match engine.ask(&question) {
                Ok(system) if system.trim() == "linux" => return Ok(engine),
                // Docker can also have containers of Windows.
                Ok(system) => problems.push(format!("{}: {}", engine.program(), system.trim())),
                Err(error) => problems.push(error.detail),
            }
        }
        Err(Error::new(Code::NoContainers, problems.join("\n")))
    }

    /// Whether this computer has one of them, even if it does not answer.
    pub fn is_any_installed() -> bool {
        [Engine::Podman, Engine::Docker].iter().any(|engine| {
            let said = run(engine.command(&["--version"]), &[], PATIENCE);
            !said.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        })
    }

    pub fn program(self) -> &'static str {
        match self {
            Engine::Podman => "podman",
            Engine::Docker => "docker",
        }
    }

    fn command<T: AsRef<OsStr>>(self, arguments: &[T]) -> Command {
        let mut command = Command::new(self.program());
        command
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            crate::labs::hyperv::WITHOUT_WINDOW,
        );
        command
    }

    /// Runs an order with something to read, and does not wait more than the limit.
    pub fn run<T: AsRef<OsStr>>(
        self,
        arguments: &[T],
        input: &[u8],
        limit: Duration,
    ) -> Result<Said> {
        run(self.command(arguments), input, limit)
            .map_err(|error| Error::new(Code::NoContainers, format!("{}: {error}", self.program())))
    }

    /// Runs an order that has to end well, and returns what it says.
    pub fn ask<T: AsRef<OsStr>>(self, arguments: &[T]) -> Result<String> {
        let said = self.run(arguments, &[], PATIENCE)?;
        if said.code == Some(0) {
            return Ok(String::from_utf8_lossy(&said.output).into_owned());
        }
        let order = arguments.first().map(|first| first.as_ref());
        let order = order.unwrap_or_default().to_string_lossy();
        let detail = match said.code {
            Some(_) => said.errors,
            None => "no answer".to_string(),
        };
        let program = self.program();
        Err(Error::new(
            Code::Hypervisor,
            format!("{program} {order}: {detail}"),
        ))
    }

    /// Downloads an image, which is verified because its reference has its digest. `say` receives
    /// each line, and also nothing from time to time.
    pub fn pull(self, reference: &str, say: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
        let program = self.program();
        let wrong =
            |error: io::Error| Error::new(Code::NoContainers, format!("{program}: {error}"));
        let mut process = self.command(&["pull", reference]).spawn().map_err(wrong)?;
        let (sender, lines) = channel();
        let sources: [Box<dyn Read + Send>; 2] = [
            Box::new(process.stdout.take().expect("it is piped")),
            Box::new(process.stderr.take().expect("it is piped")),
        ];
        for source in sources {
            let sender = sender.clone();
            thread::spawn(move || {
                for line in BufReader::new(source).lines().map_while(io::Result::ok) {
                    if sender.send(line).is_err() {
                        return;
                    }
                }
            });
        }
        drop(sender);
        let mut last = String::new();
        loop {
            let line = match lines.recv_timeout(Duration::from_millis(500)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => String::new(),
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if let Err(error) = say(line.trim()) {
                let _ = process.kill();
                let _ = process.wait();
                return Err(error);
            }
            if !line.trim().is_empty() {
                last = line;
            }
        }
        match process.wait().map_err(wrong)?.success() {
            true => Ok(()),
            false => Err(Error::new(Code::Offline, format!("{program}: {last}"))),
        }
    }

    /// Arguments that leave the names that a container knows in a file of this computer.
    /// Files of `/etc` that a container has from this computer. Otherwise the engine writes them again in
    /// each start, and with that of Docker the machines know each other by name without anyone saying it.
    pub fn own_files(self) -> &'static [&'static str] {
        match self {
            Engine::Podman => &["hosts"],
            Engine::Docker => &["hosts", "resolv.conf"],
        }
    }

    /// Arguments with which a container has one of them.
    pub fn own_file(self, name: &str, file: &Path) -> Result<[String; 2]> {
        let path = file.to_str();
        let path = path.ok_or_else(|| Error::new(Code::Files, file.display()))?;
        // Some systems only let a container read what is marked as its own.
        let mark = if cfg!(target_os = "linux") { ":Z" } else { "" };
        Ok(["--volume".into(), format!("{path}:/etc/{name}{mark}")])
    }

    /// Whether the application can change the network of a container by itself. Then it also gives it its
    /// addresses, because the engine does not let two labs have the same ones.
    pub fn is_open(self) -> bool {
        let has = |program: &str| {
            let mut command = Command::new(program);
            let command = command.arg("-V").stdin(Stdio::null());
            command.output().is_ok_and(|output| output.status.success())
        };
        self == Engine::Podman && cfg!(target_os = "linux") && has("ip") && has("nsenter")
    }

    /// Arguments with which a container is made in its networks. Docker only admits the first one.
    pub fn networks(self, cards: &[(String, String)], is_open: bool) -> Vec<String> {
        let Some((first, address)) = cards.first() else {
            return vec!["--network".into(), "none".into()];
        };
        match self {
            Engine::Podman => {
                let each = cards.iter().enumerate();
                let each = each.map(|(index, (network, address))| match is_open {
                    true => format!("{network}:interface_name=eth{index}"),
                    false => format!("{network}:ip={}", host(address)),
                });
                each.flat_map(|network| ["--network".to_string(), network])
                    .collect()
            }
            Engine::Docker => ["--network", first, "--ip", host(address)]
                .map(str::to_string)
                .to_vec(),
        }
    }

    /// Those that are connected later.
    pub fn later_networks(self, cards: &[(String, String)]) -> &[(String, String)] {
        match self {
            Engine::Podman => &[],
            Engine::Docker => cards.get(1..).unwrap_or_default(),
        }
    }

    /// Makes a network without internet. The engine keeps the last address for itself.
    pub fn create_network(self, name: &str, range: &str) -> Result<()> {
        if self.is_open() {
            let order = ["network", "create", "--internal", "--disable-dns"];
            let order = [&order[..], &["--ipam-driver", "none", name]].concat();
            return self.ask(&order).map(drop);
        }
        let network = Network::parse(range);
        let network = network.ok_or_else(|| Error::new(Code::InvalidCertification, range))?;
        let own = network.address(network.last_host()).to_string();
        let mut arguments = vec![
            "network",
            "create",
            "--internal",
            "--subnet",
            range,
            "--gateway",
            &own,
        ];
        arguments.extend(match self {
            Engine::Podman => vec!["--disable-dns"],
            // Without an address of this computer in it, it cannot be reached.
            Engine::Docker => vec!["--opt", "com.docker.network.bridge.inhibit_ipv4=true"],
        });
        arguments.push(name);
        self.ask(&arguments).map(drop).map_err(|error| {
            let used = ["overlap", "already used"];
            match used.iter().any(|sign| error.detail.contains(sign)) {
                true => Error::new(Code::NetworkInUse, error.detail),
                false => error,
            }
        })
    }

    /// Makes the network with which one container goes to the internet.
    pub fn create_outside(self, name: &str) -> Result<()> {
        self.ask(&["network", "create", "--opt", "isolate=true", name])
            .map(drop)
    }

    /// With Docker, or with an administrator, the network of the containers is that of this computer,
    /// and they would reach it.
    pub fn check_internet(self) -> Result<()> {
        match self.is_open() && !is_root() {
            true => Ok(()),
            false => Err(Error::new(Code::NoContainerInternet, self.program())),
        }
    }

    /// Leaves the network of a container that has just started as it should be: with its addresses, and
    /// without a way to anything that is not the internet if it is going to have it. The container
    /// cannot undo it, because it is not the administrator of its network.
    pub fn arrange(self, name: &str, container: &Container) -> Result<()> {
        let orders = orders(container);
        if orders.is_empty() {
            return Ok(());
        }
        let process = self.ask(&["inspect", "--format", "{{.State.Pid}}", name])?;
        // They are read as orders of `ip`, and never by a shell of this computer.
        let enter = [
            "nsenter",
            "--target",
            process.trim(),
            "--net",
            "ip",
            "-batch",
            "-",
        ];
        let said = match is_root() {
            true => {
                let mut command = Command::new(enter[0]);
                command.args(&enter[1..]);
                run(command, orders.as_bytes(), PATIENCE)?
            }
            false => self.run(
                &[&["unshare"], &enter[..]].concat(),
                orders.as_bytes(),
                PATIENCE,
            )?,
        };
        match said.code {
            Some(0) => Ok(()),
            _ => Err(Error::new(Code::Hypervisor, format!("ip: {}", said.errors))),
        }
    }

    // What no longer exists is already deleted.

    pub fn remove(self, name: &str) -> Result<()> {
        let mut order = vec!["rm", "--force", "--volumes"];
        // Podman waits for its programs to end.
        if self == Engine::Podman {
            order.extend(["--time", "0"]);
        }
        order.push(name);
        self.remove_with(&order, &["container", "inspect", name])
    }

    pub fn remove_image(self, name: &str) -> Result<()> {
        self.remove_with(&["rmi", name], &["image", "inspect", name])
    }

    pub fn remove_network(self, name: &str) -> Result<()> {
        self.remove_with(&["network", "rm", name], &["network", "inspect", name])
    }

    fn remove_with(self, order: &[&str], question: &[&str]) -> Result<()> {
        match self.ask(order) {
            Err(error) if self.ask(question).is_ok() => Err(error),
            _ => Ok(()),
        }
    }
}

/// Runs a program with something to read, and does not wait more than the limit.
fn run(mut command: Command, input: &[u8], limit: Duration) -> io::Result<Said> {
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut process = command.spawn()?;
    let mut stdin = process.stdin.take().expect("it is piped");
    let input = input.to_vec();
    // It can end without having read it.
    thread::spawn(move || stdin.write_all(&input));
    fn collect(source: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
        thread::spawn(move || {
            let mut content = Vec::new();
            let _ = source.take(OUTPUT_LIMIT).read_to_end(&mut content);
            content
        })
    }
    let output = collect(process.stdout.take().expect("it is piped"));
    let errors = collect(process.stderr.take().expect("it is piped"));
    let start = Instant::now();
    let mut pause = Duration::from_millis(1);
    let code = loop {
        if let Some(status) = process.try_wait()? {
            break Some(status.code().unwrap_or(-1));
        }
        if start.elapsed() > limit {
            let _ = process.kill();
            let _ = process.wait();
            break None;
        }
        thread::sleep(pause);
        pause = (pause * 2).min(PAUSE);
    };
    let errors = errors.join().unwrap_or_default();
    Ok(Said {
        code,
        output: output.join().unwrap_or_default(),
        errors: String::from_utf8_lossy(&errors).trim().to_string(),
    })
}

/// What `ip` has to do in the network of a container, one order in each line.
fn orders(container: &Container) -> String {
    let mut orders = String::new();
    if container.is_open {
        for (index, (_, address)) in container.cards.iter().enumerate() {
            orders += &format!("address add {address} dev eth{index}\n");
        }
    }
    if container.has_internet {
        // The other ones of this computer are already among the private ones.
        let own = own_addresses().into_iter();
        let own = own.filter(|own| !own.is_private() && !own.is_loopback());
        let hidden = PRIVATE.map(str::to_string).into_iter();
        for range in hidden.chain(own.map(|own| own.to_string())) {
            orders += &format!("route replace blackhole {range}\n");
        }
    }
    orders
}

#[cfg(unix)]
fn is_root() -> bool {
    // SAFETY: it only returns a number.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(not(unix))]
fn is_root() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_engine_connects_the_networks_in_its_own_way() {
        let card = |network: &str, address: &str| (network.to_string(), address.to_string());
        let cards = [card("front", "10.0.1.5/24"), card("back", "10.0.2.5/24")];
        let podman = [
            "--network",
            "front:ip=10.0.1.5",
            "--network",
            "back:ip=10.0.2.5",
        ];
        assert_eq!(Engine::Podman.networks(&cards, false), podman);
        let open = Engine::Podman.networks(&cards, true);
        assert_eq!(open[3], "back:interface_name=eth1");
        assert_eq!(Engine::Podman.later_networks(&cards), []);
        let docker = ["--network", "front", "--ip", "10.0.1.5"];
        assert_eq!(Engine::Docker.networks(&cards, false), docker);
        assert_eq!(Engine::Docker.later_networks(&cards), &cards[1..]);
        assert_eq!(Engine::Docker.networks(&[], false), ["--network", "none"]);
        assert_eq!(Engine::Docker.later_networks(&[]), []);
        // Podman already makes its networks without names.
        assert_eq!(Engine::Podman.own_files(), ["hosts"]);
        assert_eq!(Engine::Docker.own_files(), ["hosts", "resolv.conf"]);
    }
}
