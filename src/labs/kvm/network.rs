//! The networks of a lab. A process of the application carries what its machines send to each other,
//! by sockets that only its user can open, so no other lab can see it and no administrator is needed.
//! It also decides what can go out to the internet. It lives while some machine of the lab is on,
//! even if the application closes.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, process, thread};

use super::machine::{self, OUTSIDE, network_socket};

/// Option with which the application starts this process. It is not for people.
pub const OPTION: &str = "--carry-networks";
/// Socket by which the application knows that it is ready, and keeps it alive.
pub const CONTROL: &str = "networks";
/// What it says then.
pub const READY: &[u8; 5] = b"ready";

/// Largest thing that QEMU sends at once.
const FRAME_LIMIT: usize = 128 * 1024;
/// What can be waiting for a machine that does not read, such as one that is frozen. A real network
/// also loses what does not fit.
const QUEUE: usize = 1024;
/// Addresses that are remembered. Beyond that, someone is making them up.
const KNOWN_LIMIT: usize = 4096;
const IDLE: Duration = Duration::from_secs(5);
/// How long the addresses of this computer are considered the same.
const FRESH: Duration = Duration::from_secs(5);

type Frame = Arc<[u8]>;

/// How many connections are open.
type Uses = Arc<Mutex<usize>>;

#[derive(Default)]
struct Network {
    ports: HashMap<u64, SyncSender<Frame>>,
    /// In which port each address was heard for the last time.
    known: HashMap<[u8; 6], u64>,
    next: u64,
}

impl Network {
    fn join(&mut self, port: SyncSender<Frame>) -> u64 {
        self.next += 1;
        self.ports.insert(self.next, port);
        self.next
    }

    fn leave(&mut self, port: u64) {
        self.ports.remove(&port);
        self.known.retain(|_, known| *known != port);
    }

    fn carry(&mut self, from: u64, frame: Frame) {
        let Some((addresses, _)) = frame.split_first_chunk::<12>() else {
            return;
        };
        let (mut to, mut own) = ([0; 6], [0; 6]);
        to.copy_from_slice(&addresses[..6]);
        own.copy_from_slice(&addresses[6..]);
        // The last bit of the first part says that it is for several.
        let is_single = |address: &[u8; 6]| address[0] & 1 == 0;
        if is_single(&own) {
            if self.known.len() >= KNOWN_LIMIT {
                self.known.clear();
            }
            self.known.insert(own, from);
        }
        match self.known.get(&to).filter(|_| is_single(&to)) {
            Some(port) if *port == from => {}
            Some(port) => {
                if let Some(port) = self.ports.get(port) {
                    let _ = port.try_send(frame);
                }
            }
            None => {
                for (_, port) in self.ports.iter().filter(|(port, _)| **port != from) {
                    let _ = port.try_send(frame.clone());
                }
            }
        }
    }
}

/// Carries the networks of the lab of a folder until none of its machines is on.
pub fn serve(folder: &Path) -> io::Result<()> {
    env::set_current_dir(folder)?;
    let machines = machine::all(Path::new("."));
    let uses = Uses::default();
    let cards = machines.iter().flat_map(|machine| &machine.cards);
    let networks: BTreeSet<_> = cards.map(|card| &card.network).collect();
    for network in networks {
        let shared = Arc::default();
        listen(&network_socket(network), &uses, move |stream| {
            attend(stream, &shared, |_| true);
        })?;
    }
    for machine in machines.iter().filter(|machine| machine.internet.is_some()) {
        let shared: Arc<Mutex<Network>> = Arc::default();
        let inside = shared.clone();
        listen(&machine.file("in"), &uses, move |stream| {
            let mut own = OwnAddresses::default();
            attend(stream, &inside, |frame| {
                can_go_out(frame, |address| own.contains(address))
            });
        })?;
        listen(&machine.file("out"), &uses, move |stream| {
            attend(stream, &shared, |_| true);
        })?;
    }
    // The last one: whoever connects to it finds all the others.
    listen(CONTROL, &uses, |mut stream| {
        let _ = stream.write_all(READY);
        let _ = stream.read(&mut [0]);
    })?;
    let mut last = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(500));
        // Nobody else can enter while it is looked at.
        let uses = uses.lock().unwrap();
        if *uses > 0 {
            last = Instant::now();
        } else if last.elapsed() > IDLE {
            let _ = fs::remove_file(CONTROL);
            process::exit(0);
        }
    }
}

fn listen(
    name: &str,
    uses: &Uses,
    attend: impl FnMut(UnixStream) + Clone + Send + 'static,
) -> io::Result<()> {
    let _ = fs::remove_file(name);
    let listener = UnixListener::bind(name)?;
    let uses = uses.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            *uses.lock().unwrap() += 1;
            let (uses, mut attend) = (uses.clone(), attend.clone());
            thread::spawn(move || {
                attend(stream);
                *uses.lock().unwrap() -= 1;
            });
        }
    });
    Ok(())
}

/// Carries what arrives by a connection, until it is closed. Each thing goes after its size.
fn attend(
    mut stream: UnixStream,
    network: &Mutex<Network>,
    mut is_allowed: impl FnMut(&[u8]) -> bool,
) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let (sender, frames) = sync_channel::<Frame>(QUEUE);
    let port = network.lock().unwrap().join(sender);
    thread::spawn(move || {
        for frame in frames {
            let size = (frame.len() as u32).to_be_bytes();
            if writer.write_all(&[&size, &frame[..]].concat()).is_err() {
                return;
            }
        }
    });
    let mut read = || {
        let mut size = [0; 4];
        stream.read_exact(&mut size)?;
        let size = u32::from_be_bytes(size) as usize;
        if size > FRAME_LIMIT {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        let mut frame = vec![0; size];
        stream.read_exact(&mut frame)?;
        Ok(frame)
    };
    while let Ok(frame) = read() {
        if is_allowed(&frame) {
            network.lock().unwrap().carry(port, frame.into());
        }
    }
    network.lock().unwrap().leave(port);
}

/// The addresses of this computer. One of them could be public, and be reached through the internet.
#[derive(Clone, Default)]
struct OwnAddresses {
    read: Option<Instant>,
    addresses: Vec<Ipv4Addr>,
}

impl OwnAddresses {
    fn contains(&mut self, address: Ipv4Addr) -> bool {
        if self.read.is_none_or(|read| read.elapsed() > FRESH) {
            let routes = fs::read_to_string("/proc/net/fib_trie").unwrap_or_default();
            self.addresses = own_addresses(&routes);
            self.read = Some(Instant::now());
        }
        self.addresses.contains(&address)
    }
}

/// In that file, the kind of an address goes in the line after it.
fn own_addresses(routes: &str) -> Vec<Ipv4Addr> {
    let lines = routes.lines().zip(routes.lines().skip(1));
    let own = lines.filter(|(_, kind)| kind.trim() == "/32 host LOCAL");
    own.filter_map(|(line, _)| line.trim().strip_prefix("|-- ")?.parse().ok())
        .collect()
}

const DHCP: u16 = 67;
const NAMES: u16 = 53;
const TCP: u8 = 6;
const UDP: u8 = 17;

/// Whether what a machine sends can go to the internet. It never reaches this computer nor its
/// network, except for what gives it an address and the names.
fn can_go_out(frame: &[u8], mut is_own: impl FnMut(Ipv4Addr) -> bool) -> bool {
    let Some((kind, packet)) = frame.get(12..).and_then(|rest| rest.split_first_chunk()) else {
        return false;
    };
    match u16::from_be_bytes(*kind) {
        // Asking who has an address, which stays in its own network.
        0x0806 => return true,
        0x0800 => {}
        _ => return false,
    }
    if packet.len() < 20 {
        return false;
    }
    let to = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
    let start = usize::from(packet[0] & 0xf) * 4;
    let is_first = u16::from_be_bytes([packet[6], packet[7]]) & 0x1fff == 0;
    let port = packet.get(start + 2..start + 4).filter(|_| is_first);
    let port = port.map(|port| u16::from_be_bytes([port[0], port[1]]));
    let router = Ipv4Addr::from(OUTSIDE.router);
    match (packet[9], port) {
        (UDP, Some(DHCP)) if to == router || to == Ipv4Addr::BROADCAST => return true,
        (UDP | TCP, Some(NAMES)) if to == Ipv4Addr::from(OUTSIDE.names) => return true,
        _ => {}
    }
    is_public(to) && !is_own(to)
}

fn is_public(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || first == 0
        // Shared by the clients of a provider.
        || (first == 100 && second & 0xc0 == 64)
        // For several, reserved and for everyone.
        || first >= 224)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::Receiver;

    use super::*;

    fn packet(protocol: u8, to: [u8; 4], port: u16) -> Vec<u8> {
        let mut frame = vec![0; 12];
        frame.extend([0x08, 0x00, 0x45]);
        frame.extend([0; 8]);
        frame.push(protocol);
        frame.extend([0; 6]);
        frame.extend(to);
        frame.extend([0, 99]);
        frame.extend(port.to_be_bytes());
        frame
    }

    #[test]
    fn only_the_internet_can_be_reached() {
        let own = Ipv4Addr::new(203, 0, 113, 7);
        let goes = |frame: &[u8]| can_go_out(frame, |address| address == own);
        for to in [
            [1, 1, 1, 1],
            [172, 15, 0, 1],
            [172, 32, 0, 1],
            [100, 128, 0, 1],
        ] {
            assert!(goes(&packet(TCP, to, 443)), "{to:?}");
        }
        for to in [
            [10, 0, 2, 2],
            [172, 16, 0, 1],
            [172, 29, 0, 2],
            [172, 31, 255, 255],
            [192, 168, 1, 1],
            [169, 254, 169, 254],
            [100, 64, 0, 1],
            [100, 127, 0, 1],
            [127, 0, 0, 1],
            [0, 0, 0, 0],
            [224, 0, 0, 1],
            [255, 255, 255, 255],
            own.octets(),
        ] {
            assert!(!goes(&packet(TCP, to, 443)), "{to:?}");
            assert!(!goes(&packet(1, to, 0)), "{to:?}");
        }
        // Its address and the names, and nothing more of who gives them.
        assert!(goes(&packet(UDP, [255; 4], DHCP)));
        assert!(goes(&packet(UDP, OUTSIDE.router, DHCP)));
        assert!(goes(&packet(UDP, OUTSIDE.names, NAMES)));
        assert!(goes(&packet(TCP, OUTSIDE.names, NAMES)));
        assert!(!goes(&packet(UDP, OUTSIDE.router, NAMES)));
        assert!(!goes(&packet(UDP, [192, 168, 1, 1], NAMES)));
        // What goes after the first part of something says no port.
        let mut rest = packet(UDP, OUTSIDE.names, NAMES);
        rest[21] = 1;
        assert!(!goes(&rest));
        // Other protocols, and what is cut.
        let mut other = packet(TCP, [1, 1, 1, 1], 443);
        other[12..14].copy_from_slice(&[0x86, 0xdd]);
        assert!(!goes(&other));
        for size in 0..34 {
            assert!(!goes(&packet(TCP, [1, 1, 1, 1], 443)[..size]), "{size}");
        }
    }

    #[test]
    fn the_addresses_of_this_computer_are_known() {
        let routes = "Main:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 203.0.113.0\n        /24 link UNICAST\n     \
                      |-- 203.0.113.7\n        /32 host LOCAL\n     |-- 203.0.113.255\n        \
                      /32 link BROADCAST\n";
        assert_eq!(own_addresses(routes), [Ipv4Addr::new(203, 0, 113, 7)]);
    }

    #[test]
    fn a_network_learns_where_each_one_is() {
        let mut network = Network::default();
        let mut ports: Vec<(u64, Receiver<Frame>)> = Vec::new();
        for _ in 0..3 {
            let (sender, receiver) = sync_channel(4);
            ports.push((network.join(sender), receiver));
        }
        let frame = |to: u8, from: u8| -> Frame { [[to; 6], [from; 6]].concat().into() };
        let heard = |ports: &[(u64, Receiver<Frame>)]| -> Vec<usize> {
            ports
                .iter()
                .map(|(_, port)| port.try_iter().count())
                .collect()
        };
        // Nobody knows where it is, so it goes to all the others.
        network.carry(ports[0].0, frame(4, 2));
        assert_eq!(heard(&ports), [0, 1, 1]);
        network.carry(ports[1].0, frame(2, 4));
        assert_eq!(heard(&ports), [1, 0, 0]);
        network.carry(ports[0].0, frame(4, 2));
        assert_eq!(heard(&ports), [0, 1, 0]);
        // For everyone.
        network.carry(ports[2].0, frame(0xff, 6));
        assert_eq!(heard(&ports), [1, 1, 0]);
        // What does not fit is lost, and nobody waits.
        for _ in 0..9 {
            network.carry(ports[0].0, frame(4, 2));
        }
        assert_eq!(heard(&ports), [0, 4, 0]);
        // One that leaves is forgotten.
        network.leave(ports[1].0);
        network.carry(ports[0].0, frame(4, 2));
        assert_eq!(heard(&ports), [0, 0, 1]);
        network.carry(ports[0].0, vec![0; 5].into());
    }
}
