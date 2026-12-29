//! The program that runs the containers. Podman and Docker understand almost the same orders.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::IpAddr;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use std::{io, thread};

use serde_json::Value;
use standard::network::Network;

use super::super::computer::own_addresses;
use super::super::lab::written_hardware;
use super::{Card, Container};
use crate::error::{Code, Error, Result};

const PATIENCE: Duration = Duration::from_secs(120);
const PAUSE: Duration = Duration::from_millis(10);
/// The first Docker that can make a network with only addresses of IPv6, and with none of this computer.
const DOCKER_WITH_IPV6: u32 = 28;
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

/// Orders with which an engine says the names of all that it has.
pub const CONTAINERS: &[&str] = &["ps", "--all", "--format", "{{.Names}}"];
pub const NETWORKS: &[&str] = &["network", "ls", "--format", "{{.Name}}"];
pub const IMAGES: &[&str] = &["images", "--format", "{{.Repository}}:{{.Tag}}"];
/// Where the images that nobody has published seem to be. Docker does not say it.
const OWN: &str = "localhost/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Engine {
    Podman,
    Docker,
}

/// All that an engine has to share out. It can run in a virtual machine, which has less than its computer.
pub struct Size {
    pub processors: u64,
    pub memory_mib: u64,
}

/// What a program has said and its exit code, if it ended in time.
pub struct Said {
    pub code: Option<i32>,
    pub output: Vec<u8>,
    pub errors: String,
}

impl Engine {
    /// From the one that is preferred. Podman does not need any administrator.
    pub const ALL: [Engine; 2] = [Engine::Podman, Engine::Docker];

    /// The first one that answers.
    pub fn find() -> Result<Self> {
        let mut problems = Vec::new();
        for engine in Self::ALL {
            let question = match engine {
                Engine::Podman => ["info", "--format", "{{.Host.OS}}"],
                Engine::Docker => ["version", "--format", "{{.Server.Os}}"],
            };
            match engine.ask(&question) {
                Ok(system) if system.trim() == "linux" => return Ok(engine),
                // Docker can also have containers of Windows.
                Ok(system) => problems.push(format!("{}: {}", engine.program(), system.trim())),
                Err(error) => problems.push(error.detail),
            }
        }
        Err(Error::new(Code::NoContainers, problems.join("\n")))
    }

    /// Whether this computer has it, even if it does not answer.
    pub fn is_installed(self) -> bool {
        let said = run(self.command(&["--version"]), &[], PATIENCE);
        !said.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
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

    pub fn size(self) -> Result<Size> {
        let format = match self {
            Engine::Podman => "{{.Host.CPUs}} {{.Host.MemTotal}}",
            Engine::Docker => "{{.NCPU}} {{.MemTotal}}",
        };
        let said = self.ask(&["info", "--format", format])?;
        let numbers = said.split_whitespace().map_while(|word| word.parse().ok());
        // It could write zeros instead of failing.
        match numbers.filter(|number| *number > 0).collect::<Vec<u64>>()[..] {
            [processors, memory] => Ok(Size {
                processors,
                memory_mib: memory / (1024 * 1024),
            }),
            _ => Err(Error::new(Code::Hypervisor, said)),
        }
    }

    /// The names that one of those orders says.
    pub fn names(self, all: &[&str]) -> Result<Vec<String>> {
        let said = self.ask(all)?;
        let names = said
            .lines()
            .map(|name| name.strip_prefix(OWN).unwrap_or(name));
        Ok(names.map(str::to_string).collect())
    }

    /// What it knows of some containers.
    pub fn facts(self, names: &[&str]) -> Result<Vec<Value>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let said = self.ask(&[&["container", "inspect"], names].concat())?;
        serde_json::from_str(&said).map_err(|error| Error::new(Code::Hypervisor, error))
    }

    /// Points of each container, by the name of the container.
    pub fn points(self) -> Result<BTreeMap<String, Vec<String>>> {
        let mut points = BTreeMap::<String, Vec<String>>::new();
        for image in self.names(IMAGES)? {
            if let Some((name, point)) = image.split_once(':') {
                let own = points.entry(name.to_string()).or_default();
                own.push(point.to_string());
            }
        }
        Ok(points)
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
    pub fn networks(self, cards: &[Card], is_open: bool) -> Vec<String> {
        let Some(first) = cards.first() else {
            return vec!["--network".into(), "none".into()];
        };
        // One that was made before the application gave them has none.
        let hardware = |card: &Card| {
            let own = Some(written_hardware(&card.hardware));
            own.filter(|own| !own.is_empty())
        };
        match self {
            Engine::Podman => {
                let each = cards.iter().enumerate().map(|(index, card)| {
                    let mut options = vec![match is_open {
                        true => format!("interface_name=eth{index}"),
                        false => format!("{}={}", card.option(), card.host()),
                    }];
                    options.extend(hardware(card).map(|own| format!("mac={own}")));
                    format!("{}:{}", card.network, options.join(","))
                });
                each.flat_map(|network| ["--network".to_string(), network])
                    .collect()
            }
            Engine::Docker => {
                let address = format!("--{}", first.option());
                let network = ["--network", &first.network, &address, first.host()];
                let own = hardware(first).into_iter();
                let own = own.flat_map(|own| ["--mac-address".to_string(), own]);
                network.map(str::to_string).into_iter().chain(own).collect()
            }
        }
    }

    /// Those that are connected later.
    pub fn later_networks(self, cards: &[Card]) -> &[Card] {
        match self {
            Engine::Podman => &[],
            Engine::Docker => cards.get(1..).unwrap_or_default(),
        }
    }

    /// Whether it can make a network whose addresses are of IPv6.
    pub fn has_ipv6(self) -> bool {
        match self {
            Engine::Podman => true,
            Engine::Docker => self
                .ask(&["version", "--format", "{{.Server.Version}}"])
                .is_ok_and(|version| is_with_ipv6(&version)),
        }
    }

    /// Makes a network without internet. `used` are the addresses of its machines.
    pub fn create_network(self, name: &str, range: &str, used: &BTreeSet<IpAddr>) -> Result<()> {
        if self.is_open() {
            let order = ["network", "create", "--internal", "--disable-dns"];
            let order = [&order[..], &["--ipam-driver", "none", name]].concat();
            return self.ask(&order).map(drop);
        }
        let network = Network::parse(range);
        let network = network.ok_or_else(|| Error::new(Code::InvalidCertification, range))?;
        let order = self.network_order(name, network, used);
        self.ask(&order).map(drop).map_err(|error| {
            let used = ["overlap", "already used"];
            match used.iter().any(|sign| error.detail.contains(sign)) {
                true => Error::new(Code::NetworkInUse, error.detail),
                false => error,
            }
        })
    }

    /// The order that makes a network in which this computer has no address, so it cannot be reached.
    fn network_order(self, name: &str, network: Network, used: &BTreeSet<IpAddr>) -> Vec<String> {
        let mut order: Vec<String> = ["network", "create", "--internal", "--subnet"]
            .map(str::to_string)
            .to_vec();
        order.push(network.to_string());
        let is_ipv6 = network.address(0).is_ipv6();
        match self {
            Engine::Podman => order.push("--disable-dns".into()),
            Engine::Docker if is_ipv6 => {
                let option = "com.docker.network.bridge.gateway_mode_ipv6=isolated";
                order.extend(["--ipv4=false", "--ipv6", "--opt", option].map(str::to_string));
            }
            Engine::Docker => {
                let option = "com.docker.network.bridge.inhibit_ipv4=true";
                order.extend(["--opt", option].map(str::to_string));
                // It keeps one for itself even so, unless it is recent. It could be that of a machine.
                let hosts = (1..=network.last_host()).rev();
                let mut free = hosts.map(|position| network.address(position));
                if let Some(own) = free.find(|address| !used.contains(address)) {
                    order.extend(["--gateway".into(), own.to_string()]);
                }
            }
        }
        order.push(name.to_string());
        order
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

    pub fn remove(self, name: &str) -> Result<()> {
        let mut order = vec!["rm", "--force", "--volumes"];
        // Podman waits for its programs to end.
        if self == Engine::Podman {
            order.extend(["--time", "0"]);
        }
        order.push(name);
        self.remove_with(&order, name, CONTAINERS)
    }

    pub fn remove_image(self, name: &str) -> Result<()> {
        self.remove_with(&["rmi", name], name, IMAGES)
    }

    pub fn remove_network(self, name: &str) -> Result<()> {
        self.remove_with(&["network", "rm", name], name, NETWORKS)
    }

    /// What no longer exists is already deleted, but only the engine can say that it does not.
    fn remove_with(self, order: &[&str], name: &str, all: &[&str]) -> Result<()> {
        let Err(error) = self.ask(order) else {
            return Ok(());
        };
        let name = name.strip_prefix(OWN).unwrap_or(name);
        match self.names(all)?.iter().any(|left| left == name) {
            true => Err(error),
            false => Ok(()),
        }
    }
}

/// Runs a program with something to read, and does not wait more than the limit.
fn run(mut command: Command, input: &[u8], limit: Duration) -> io::Result<Said> {
    #[cfg(test)]
    if let Some(said) = super::pretended::answer(&command) {
        return said;
    }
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
        for (index, card) in container.cards.iter().enumerate() {
            // Otherwise it cannot be used until it is known that nobody else has it.
            let now = if card.is_ipv6() { " nodad" } else { "" };
            orders += &format!("address add {} dev eth{index}{now}\n", card.address);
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

/// Whether a version of Docker, such as `28.1.1`, can make networks of IPv6.
fn is_with_ipv6(version: &str) -> bool {
    let first = version.trim().split('.').next().unwrap_or_default();
    first
        .parse()
        .is_ok_and(|first: u32| first >= DOCKER_WITH_IPV6)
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
        let card = |network: &str, address: &str, hardware: &str| Card {
            network: network.to_string(),
            address: address.to_string(),
            hardware: hardware.to_string(),
        };
        // With the hardware address that the texts of the certification say.
        let cards = [
            card("front", "10.0.1.5/24", "021F3C005A9E"),
            card("back", "fd00:2::5/64", "021F3C005A9F"),
        ];
        let podman = [
            "--network",
            "front:ip=10.0.1.5,mac=02:1f:3c:00:5a:9e",
            "--network",
            "back:ip6=fd00:2::5,mac=02:1f:3c:00:5a:9f",
        ];
        assert_eq!(Engine::Podman.networks(&cards, false), podman);
        let open = Engine::Podman.networks(&cards, true);
        assert_eq!(open[3], "back:interface_name=eth1,mac=02:1f:3c:00:5a:9f");
        assert_eq!(Engine::Podman.later_networks(&cards), []);
        let docker = "--network front --ip 10.0.1.5 --mac-address 02:1f:3c:00:5a:9e";
        let docker: Vec<_> = docker.split(' ').collect();
        assert_eq!(Engine::Docker.networks(&cards, false), docker);
        let back = Engine::Docker.networks(&cards[1..], false);
        assert_eq!(back[2..4], ["--ip6", "fd00:2::5"]);
        assert_eq!(Engine::Docker.later_networks(&cards), &cards[1..]);
        // Those made before did not say it.
        let old = [card("front", "10.0.1.5/24", "")];
        assert_eq!(Engine::Podman.networks(&old, false)[1], "front:ip=10.0.1.5");
        assert_eq!(Engine::Docker.networks(&old, false).len(), 4);
        assert_eq!(Engine::Docker.networks(&[], false), ["--network", "none"]);
        assert_eq!(Engine::Docker.later_networks(&[]), []);
        // Podman already makes its networks without names.
        assert_eq!(Engine::Podman.own_files(), ["hosts"]);
        assert_eq!(Engine::Docker.own_files(), ["hosts", "resolv.conf"]);
    }

    #[test]
    fn no_engine_takes_the_address_of_a_machine() {
        let order = |engine: Engine, range: &str, used: &[&str]| {
            let used = used.iter().map(|address| address.parse().unwrap());
            let network = Network::parse(range).unwrap();
            let order = engine.network_order("net", network, &used.collect());
            order.join(" ")
        };
        let start = "network create --internal --subnet";
        // Podman gives none to this computer in a network without internet or names.
        for range in ["10.0.1.0/24", "fd00:1::/64"] {
            let podman = format!("{start} {range} --disable-dns net");
            assert_eq!(order(Engine::Podman, range, &[]), podman);
        }
        let quiet = "--opt com.docker.network.bridge.inhibit_ipv4=true";
        for (range, used, own) in [
            ("10.0.1.0/24", &["10.0.1.10"][..], " --gateway 10.0.1.254"),
            (
                "10.0.1.0/24",
                &["10.0.1.254", "10.0.1.253"],
                " --gateway 10.0.1.252",
            ),
            ("10.0.1.0/30", &["10.0.1.2"], " --gateway 10.0.1.1"),
            ("10.0.1.0/30", &["10.0.1.1", "10.0.1.2"], ""),
        ] {
            let docker = format!("{start} {range} {quiet}{own} net");
            assert_eq!(order(Engine::Docker, range, used), docker);
        }
        let docker = format!(
            "{start} fd00:1::/64 --ipv4=false --ipv6 \
             --opt com.docker.network.bridge.gateway_mode_ipv6=isolated net"
        );
        assert_eq!(order(Engine::Docker, "fd00:1::/64", &[]), docker);
    }

    #[test]
    fn only_a_recent_docker_has_networks_of_ipv6() {
        for (version, has) in [
            ("28.0.0\n", true),
            ("29.1.3", true),
            ("27.5.1", false),
            ("26.1.5+dfsg1", false),
            ("", false),
        ] {
            assert_eq!(is_with_ipv6(version), has, "{version}");
        }
    }

    #[test]
    fn a_container_gives_itself_its_addresses() {
        let card = |address: &str| Card {
            network: "net".into(),
            address: address.into(),
            hardware: String::new(),
        };
        let container = Container {
            cards: vec![card("10.0.1.5/24"), card("fd00:1::5/64")],
            is_open: true,
            ..Container::default()
        };
        let orders = orders(&container);
        let expected = "address add 10.0.1.5/24 dev eth0\n\
                        address add fd00:1::5/64 dev eth1 nodad\n";
        assert_eq!(orders, expected);
    }
}
