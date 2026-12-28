//! A Linux whose image has nothing that prepares its first start. The application enters by its console with
//! the credentials of the image, as anyone would, and leaves there what the others take from cloud-init.
//! The learner enters in the same way.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::device::Shell;
use super::guest::image;
use super::lab::{Lab, Machine};
use super::seed::name;
use crate::error::Result;

/// Name of the disc that has what it needs. It is not the one that cloud-init looks for.
pub const LABEL: &str = "setup";
pub const SCRIPT: &str = "setup.sh";
const TOOLS: &str = include_str!("../../guest/setup.sh");
/// What is read when it has not ended well. The order writes it in another way, because the console repeats
/// what is written in it.
const FAILURE: &str = "setup-failed";

pub fn is_system(image: &Value) -> bool {
    image["os"] == "linux" && image["initialization"] == "none" && image["credentials"].is_object()
}

/// Whether a machine has it. Not for containers, which have no start to prepare.
pub fn is(lab: &Lab, machine: &Machine) -> bool {
    is_system(image(lab, machine))
}

/// User and password with which everyone enters it.
pub fn credentials(lab: &Lab, machine: &Machine) -> [String; 2] {
    let own = &image(lab, machine)["credentials"];
    ["user", "password"].map(|name| own[name].as_str().unwrap_or_default().to_string())
}

/// How its console is, whatever the distribution.
pub fn shell(image: &Value) -> Result<Shell> {
    let own = &image["credentials"];
    // The first start of some asks for the password of its administrator, twice, and locks it without one.
    let is_asked = own["user"] == "root" && own["password"] != "";
    let answers =
        is_asked.then(|| json!([{ "when": "(?i)new root password", "write": own["password"] }]));
    let known = json!({
        "credentials": own,
        "shell": {
            "prompt": r"[#$%>] ?$",
            "error": format!("^{FAILURE}"),
            "answers": answers,
        },
    });
    let mut shell = Shell::of(&known, &[])?;
    shell.tells = true;
    Ok(shell)
}

/// What is written in its console to run what the disc has. Whoever is not the administrator asks for it.
pub fn order() -> String {
    let (start, end) = FAILURE.split_at(FAILURE.len() / 2);
    format!(
        "s=; [ $(id -u) = 0 ] || s=sudo; d=$(mktemp -d); $s mount -o ro LABEL={LABEL} $d && \
         $s sh $d/{SCRIPT} && $s umount $d || echo {start}\"{end}\""
    )
}

/// The same that cloud-init would do with these settings, apart from its user.
pub fn script(host: &str, user_data: &Value, networks: &Value) -> String {
    let files = list(&user_data["write_files"]).iter().map(|file| {
        let part = |name: &str| file[name].as_str().unwrap_or_default();
        let (path, mode, content) = (part("path"), part("permissions"), part("content"));
        match file["encoding"].is_null() {
            true => put(path, mode, content),
            false => put_encoded(path, &format!("{mode} 'gzip -d'"), content),
        }
    });
    let cards = networks["ethernets"].as_object().into_iter().flatten();
    let cards: Vec<_> = cards
        .map(|(id, card)| (format!("{}-{id}", name()), card))
        .collect();
    let connections = cards.iter().map(|(id, card)| {
        let path = format!("/etc/NetworkManager/system-connections/{id}.nmconnection");
        put(&path, "0600", &connection(id, card))
    });
    // It goes before what the system could have for every card.
    let units = cards.iter().map(|(id, card)| {
        let path = format!("/etc/systemd/network/05-{id}.network");
        put(&path, "0644", &unit(card))
    });
    let ids: Vec<_> = cards.iter().map(|(id, _)| id.as_str()).collect();
    // The last one starts what answers the application, so how it ends is how everything does.
    let commands = list(&user_data["runcmd"]).iter();
    let commands = commands.map(|command| line(&strings(command).collect::<Vec<_>>()));
    [
        TOOLS.to_string(),
        line(&["name", host]),
        files.collect(),
        "if is_managed; then\n".into(),
        connections.collect(),
        "else\n".into(),
        units.collect(),
        "fi\n".into(),
        line(&[&["join"], &ids[..]].concat()),
        commands.collect(),
    ]
    .concat()
}

fn line(words: &[&str]) -> String {
    let words = words.iter();
    let words: Vec<_> = words
        .map(|word| format!("'{}'", word.replace('\'', r"'\''")))
        .collect();
    format!("{}\n", words.join(" "))
}

fn put(path: &str, mode: &str, content: &str) -> String {
    put_encoded(path, mode, &STANDARD.encode(content))
}

/// `how` is its mode, and what unpacks it.
fn put_encoded(path: &str, how: &str, content: &str) -> String {
    format!("put '{path}' {how} << 'END'\n{content}\nEND\n")
}

/// What the settings of a card say.
struct Card<'a> {
    hardware: &'a str,
    /// Those of the fourth version of the protocol, and those of the sixth.
    addresses: [Vec<&'a str>; 2],
    asks: bool,
    router: Option<&'a str>,
    names: Vec<&'a str>,
}

impl<'a> Card<'a> {
    fn of(card: &'a Value) -> Self {
        let is_new = |address: &&str| address.contains(':');
        let addresses = strings(&card["addresses"]);
        let (new, old) = addresses.partition(is_new);
        Card {
            hardware: card["match"]["macaddress"].as_str().unwrap_or_default(),
            addresses: [old, new],
            asks: card["dhcp4"] == true,
            router: card["gateway4"].as_str(),
            names: strings(&card["nameservers"]["addresses"]).collect(),
        }
    }
}

/// The settings of a card for NetworkManager.
fn connection(id: &str, card: &Value) -> String {
    let card = Card::of(card);
    let [old, new] = card.addresses.map(|addresses| {
        let addresses = addresses.iter().enumerate();
        addresses
            .map(|(index, address)| format!("address{}={address}\n", index + 1))
            .collect::<String>()
    });
    let how = |addresses: &str, other: &'static str| match addresses {
        "" => other,
        _ => "manual",
    };
    let router = card.router.map(|router| format!("gateway={router}\n"));
    let names = card.names.iter().map(|name| format!("{name};"));
    let names = Some(names.collect::<String>()).filter(|names| !names.is_empty());
    let names = names.map(|names| format!("dns={names}\n"));
    format!(
        "[connection]\nid={id}\ntype=ethernet\nautoconnect-priority=100\n\
         [ethernet]\nmac-address={}\n\
         [ipv4]\nmethod={}\n{old}{}{}\
         [ipv6]\nmethod={}\n{new}",
        card.hardware,
        how(&old, if card.asks { "auto" } else { "disabled" }),
        router.unwrap_or_default(),
        names.unwrap_or_default(),
        how(&new, "link-local"),
    )
}

/// The same for the service of the system.
fn unit(card: &Value) -> String {
    let card = Card::of(card);
    let addresses = card.addresses.concat();
    let lines = |name: &str, values: &[&str]| {
        let values = values.iter();
        values
            .map(|value| format!("{name}={value}\n"))
            .collect::<String>()
    };
    format!(
        "[Match]\nMACAddress={}\n[Link]\nRequiredForOnline=no\n[Network]\nDHCP={}\n\
         ConfigureWithoutCarrier={}\n{}{}{}",
        card.hardware,
        if card.asks { "ipv4" } else { "no" },
        if addresses.is_empty() { "no" } else { "yes" },
        lines("Address", &addresses),
        lines("Gateway", card.router.as_slice()),
        lines("DNS", &card.names),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io::{self, Read, Write};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::error::Code;
    use crate::labs::device::Console;

    #[test]
    fn a_system_that_nobody_prepares_receives_the_same_as_the_others() {
        let user_data = json!({
            "write_files": [
                { "path": "/etc/one", "permissions": "0600", "content": "it's\n" },
                { "path": "/opt/two", "permissions": "0755", "content": "H4sI", "encoding": "gz+b64" },
            ],
            "runcmd": [["systemctl", "enable", "--now", "one.service"]],
        });
        let networks = json!({ "ethernets": {
            "card0": {
                "match": { "macaddress": "02:00:00:00:00:01" },
                "addresses": ["10.0.0.2/24", "fd00::2/64"],
                "dhcp4": false,
            },
            "internet": {
                "match": { "macaddress": "02:00:00:00:00:02" },
                "addresses": ["192.0.2.2/24"],
                "dhcp4": false,
                "gateway4": "192.0.2.1",
                "nameservers": { "addresses": ["1.1.1.1", "9.9.9.9"] },
            },
        }});
        let text = script("server", &user_data, &networks);
        let written = text.strip_prefix(TOOLS).unwrap();
        assert!(written.starts_with("'name' 'server'\n"), "{written}");
        assert!(written.contains("put '/etc/one' 0600 << 'END'\naXQncwo=\nEND\n"));
        assert!(written.contains("put '/opt/two' 0755 'gzip -d' << 'END'\nH4sI\nEND\n"));
        assert!(written.ends_with("'systemctl' 'enable' '--now' 'one.service'\n"));
        let content = |path: &str| {
            let (_, rest) = written.split_once(&format!("{path}' ")).unwrap();
            let content = rest.split('\n').nth(1).unwrap();
            String::from_utf8(STANDARD.decode(content).unwrap()).unwrap()
        };
        let own = name();
        let card = format!("{own}-card0");
        assert_eq!(
            content(&format!("/etc/systemd/network/05-{card}.network")),
            "[Match]\nMACAddress=02:00:00:00:00:01\n[Link]\nRequiredForOnline=no\n[Network]\nDHCP=no\n\
             ConfigureWithoutCarrier=yes\nAddress=10.0.0.2/24\nAddress=fd00::2/64\n"
        );
        assert_eq!(
            content(&format!(
                "/etc/NetworkManager/system-connections/{own}-internet.nmconnection"
            )),
            format!(
                "[connection]\nid={own}-internet\ntype=ethernet\nautoconnect-priority=100\n\
                 [ethernet]\nmac-address=02:00:00:00:00:02\n\
                 [ipv4]\nmethod=manual\naddress1=192.0.2.2/24\ngateway=192.0.2.1\ndns=1.1.1.1;9.9.9.9;\n\
                 [ipv6]\nmethod=link-local\n"
            )
        );
        assert!(written.contains(&format!("fi\n'join' '{card}' '{own}-internet'\n")));
    }

    /// The console of a system whose user has a password, also to be the administrator.
    struct Tty {
        asks: &'static str,
        line: String,
        said: Vec<u8>,
        ends_well: bool,
    }

    const LOGIN: &str = "vessel login: ";
    const PROMPT: &str = "\x1b[?2004h\x1b[01;32mpilot@vessel\x1b[00m:~$ ";

    impl Tty {
        fn new(ends_well: bool) -> Self {
            Tty {
                asks: LOGIN,
                line: String::new(),
                said: Vec::new(),
                ends_well,
            }
        }
    }

    impl Write for Tty {
        fn write(&mut self, content: &[u8]) -> io::Result<usize> {
            for byte in content {
                if *byte != b'\r' {
                    self.line.push((*byte).into());
                    if !self.asks.contains("assword") {
                        self.said.push(*byte);
                    }
                    continue;
                }
                let line = std::mem::take(&mut self.line);
                let line = line.trim_start_matches('\x03');
                let mut output = "";
                self.asks = match (self.asks, line) {
                    (LOGIN, "pilot") => "Password: ",
                    (LOGIN, _) => LOGIN,
                    ("Password: ", "buoy") => PROMPT,
                    ("Password: ", _) => LOGIN,
                    (PROMPT, line) if line == order() => "[sudo] password for pilot: ",
                    (PROMPT, "exit") => LOGIN,
                    (PROMPT, _) => PROMPT,
                    (_, "buoy") => {
                        output = match self.ends_well {
                            true => "Created symlink.\r\n",
                            false => "mount: no such disc\r\nsetup-failed\r\n",
                        };
                        PROMPT
                    }
                    (asks, _) => asks,
                };
                let said = format!("\r\n{output}{}", self.asks);
                self.said.extend(said.bytes());
            }
            Ok(content.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for Tty {
        fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
            if self.said.is_empty() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let size = target.len().min(self.said.len());
            target[..size].copy_from_slice(&self.said[..size]);
            self.said.drain(..size);
            Ok(size)
        }
    }

    #[test]
    fn it_is_prepared_by_whoever_can_be_its_administrator() {
        let shell = |password: &str| {
            shell(&json!({ "credentials": { "user": "pilot", "password": password } })).unwrap()
        };
        let limit = Duration::from_secs(5);
        let right = shell("buoy");
        for ends_well in [true, false] {
            let mut console = Console::new(Box::new(Tty::new(ends_well)), &right);
            console.greet(limit).unwrap();
            console.enter(limit).unwrap();
            let facts = console.run(&order(), limit).unwrap();
            assert_eq!(facts["code"], i64::from(!ends_well), "{facts}");
            console.end().unwrap();
        }
        let wrong = shell("anchor");
        let refused = Console::new(Box::new(Tty::new(true)), &wrong).greet(limit);
        assert_eq!(refused.unwrap_err().code, Code::Locked);
    }

    /// The console of a system that asks how to configure itself in its first start, as systemd does. What
    /// is written before a question answers it.
    struct Wizard {
        begins: Instant,
        step: usize,
        /// It has already been said what it asks.
        has_asked: bool,
        written: VecDeque<u8>,
        password: Option<String>,
        said: Vec<u8>,
    }

    const ANY_KEY: usize = 0;
    const NEW_PASSWORD: usize = 2;
    const AGAIN: usize = 3;
    const USER: usize = 4;
    const ASKED: [&str; 7] = [
        "\r\nWelcome!\r\n-- Press any key to proceed --\r\n[  OK  ] Finished something.\r\n",
        "\r\nPlease enter the new timezone name or number (empty to skip): ",
        "\r\nPlease enter the new root password (empty to skip): (press TAB for no echo) ",
        "\r\nPlease enter the new root password again: (press TAB for no echo) ",
        "\r\nvessel login: ",
        "\r\nPassword: ",
        "\r\nroot@vessel:~# ",
    ];

    impl Wizard {
        fn answer(&mut self) -> Option<String> {
            if self.step == ANY_KEY {
                return self.written.pop_front().map(|_| String::new());
            }
            let end = self.written.iter().position(|byte| *byte == b'\r')?;
            let line: Vec<u8> = self.written.drain(..=end).collect();
            let line = String::from_utf8(line).unwrap();
            Some(line.trim_matches(['\r', '\x15', '\x03']).to_string())
        }

        fn go_on(&mut self) {
            if !self.has_asked {
                self.said.extend(ASKED[self.step].bytes());
                self.has_asked = true;
            }
            let Some(line) = self.answer() else {
                return;
            };
            self.has_asked = false;
            self.step = match self.step {
                // Without one, nobody enters.
                NEW_PASSWORD if line.is_empty() => USER,
                AGAIN if self.password.as_ref() != Some(&line) => NEW_PASSWORD,
                USER if line != "root" => USER,
                5 if self.password.as_ref() != Some(&line) => USER,
                6 => 6,
                step => step + 1,
            };
            if self.step == AGAIN {
                self.password = Some(line);
            }
        }
    }

    impl Write for Wizard {
        fn write(&mut self, content: &[u8]) -> io::Result<usize> {
            self.written.extend(content);
            Ok(content.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for Wizard {
        fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
            if self.begins <= Instant::now() {
                self.go_on();
            }
            if self.said.is_empty() {
                thread::sleep(Duration::from_millis(20));
                return Err(io::ErrorKind::TimedOut.into());
            }
            let size = target.len().min(self.said.len());
            target[..size].copy_from_slice(&self.said[..size]);
            self.said.drain(..size);
            Ok(size)
        }
    }

    #[test]
    fn the_first_start_that_asks_for_a_password_receives_it() {
        let own = |user: &str| json!({ "credentials": { "user": user, "password": "buoy" } });
        let shell = shell(&own("root")).unwrap();
        // Longer than what it takes to ask again in silence.
        let wizard = Wizard {
            begins: Instant::now() + Duration::from_secs(7),
            step: ANY_KEY,
            has_asked: false,
            written: VecDeque::new(),
            password: None,
            said: Vec::new(),
        };
        let mut console = Console::new(Box::new(wizard), &shell);
        console.greet(Duration::from_secs(60)).unwrap();
        let facts = console.run("id", Duration::from_secs(5)).unwrap();
        assert_eq!(facts["code"], 0, "{facts}");
    }
}
