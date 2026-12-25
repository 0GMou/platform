//! What the tests with real machines ask to this computer without using the application, which is
//! different in each system.

pub use system::*;

/// The machine of a lab that is on or saved, as the tests write it.
pub const SAVED: &str = "Saved";

#[cfg(windows)]
mod system {
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command};
    use std::sync::Arc;

    use platform::app::App;

    pub fn open(folder: &Path) -> Arc<App> {
        App::open(folder).unwrap()
    }

    pub const ENVIRONMENT: &str = "hyperv";
    pub const SSH: &str = r"C:\Windows\System32\OpenSSH\ssh.exe";
    /// Whether what is running goes on where it was.
    pub const KEEPS_MEMORY: bool = true;
    /// Whether what takes long to prepare can be kept.
    pub const KEEPS_LABS: bool = true;
    /// All the machines go to the internet by the same network, where each one has its address.
    pub const SHARES_INTERNET: bool = true;

    fn powershell(script: &str) -> String {
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", script])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// The same command in each terminal, with the name of each one.
    pub fn in_every_terminal(command: &str) -> Vec<(&'static str, Command)> {
        let bash = r"C:\Program Files\Git\bin\bash.exe";
        let terminals = [("powershell", "-Command"), ("cmd", "/c"), (bash, "-lc")];
        let terminals = terminals
            .into_iter()
            .filter(|(terminal, _)| *terminal != bash || Path::new(bash).exists());
        let all = terminals.map(|(terminal, option)| {
            let mut program = Command::new(terminal);
            match terminal {
                // It does not read its arguments as the others.
                "cmd" => program.raw_arg(format!("{option} \"{command}\"")),
                _ => program.args([option, command]),
            };
            (terminal, program)
        });
        all.collect()
    }

    /// The state of each machine of a folder, one in each line.
    pub fn states(folder: &Path) -> String {
        powershell(&format!(
            "Get-VM | Where-Object Path -like '{}\\*' | ForEach-Object {{ \"$($_.State)\" }}",
            folder.display()
        ))
    }

    /// Every machine and network of this computer.
    pub fn names() -> Vec<String> {
        let names = powershell("(Get-VM).Name; (Get-VMSwitch).Name");
        names.lines().map(str::to_string).collect()
    }

    pub fn remove_machine(_: &Path, name: &str) {
        powershell(&format!(
            "Stop-VM {name} -TurnOff -Force; Remove-VM {name} -Force"
        ));
    }

    /// What the labs should not change.
    pub fn networks() -> String {
        powershell(
            "(Get-NetNat | Sort-Object Name | ForEach-Object { $_.Name + $_.InternalIPInterfaceAddressPrefix }) -join ','; (Get-VMSwitch).Count",
        )
    }

    pub fn free_memory_mib() -> u64 {
        let free = "[long]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024)";
        powershell(free).parse().unwrap()
    }

    /// Something that answers in this computer or in its network, which no lab should reach.
    pub fn hidden() -> Vec<(String, u16)> {
        let router = "Get-NetRoute -DestinationPrefix 0.0.0.0/0 | Sort-Object RouteMetric | Select-Object -First 1 -ExpandProperty NextHop";
        vec![(powershell(router), 80)]
    }

    /// Ends a program with everything that it has started, but not its machines.
    pub fn kill_all(program: &Child) {
        let id = program.id().to_string();
        // Some of them end by themselves meanwhile, and it says so.
        let mut kill = Command::new("taskkill");
        kill.args(["/F", "/T", "/PID", &id]).output().unwrap();
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::fs;
    use std::net::TcpListener;
    use std::path::Path;
    use std::process::{Child, Command};
    use std::sync::Arc;

    use platform::app::App;
    use platform::labs::environments::Environments;
    use platform::labs::kvm::{Kvm, network};
    use platform::paths::Paths;
    use platform::system::Own;

    /// The application starts itself to carry the networks, and here it is the test that runs.
    pub fn open(folder: &Path) -> Arc<App> {
        let program = env!("CARGO_BIN_EXE_platform").into();
        let kvm = Kvm::with_program(&Paths::create(folder).unwrap(), program);
        let environments = Environments::new(vec![Arc::new(kvm)]);
        App::open_with(
            folder,
            environments,
            crate::common::connections(folder),
            Box::new(Own),
        )
        .unwrap()
    }

    pub const ENVIRONMENT: &str = "kvm";
    pub const SSH: &str = "ssh";
    /// Whether what is running goes on where it was.
    pub const KEEPS_MEMORY: bool = true;
    /// Whether what takes long to prepare can be kept.
    pub const KEEPS_LABS: bool = true;
    /// Each machine has its own way to the internet, and there all of them have the same address.
    pub const SHARES_INTERNET: bool = false;

    fn run(program: &str, arguments: &[&str]) -> String {
        let output = Command::new(program).args(arguments).output().unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// Number and words of each process of this computer.
    fn processes() -> Vec<(u32, Vec<String>)> {
        let all = fs::read_dir("/proc").unwrap().flatten();
        let numbers = all.filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok());
        let read = |number: u32| {
            let words = fs::read(format!("/proc/{number}/cmdline")).ok()?;
            let words = String::from_utf8_lossy(&words).into_owned();
            Some((number, words.split('\0').map(str::to_string).collect()))
        };
        numbers.filter_map(read).collect()
    }

    /// Those that are machines, with the name of each one.
    fn machines() -> Vec<(u32, String, Vec<String>)> {
        let named = processes().into_iter().filter_map(|(number, words)| {
            let is_machine = words[0].contains("qemu-system");
            let name = words.iter().position(|word| word == "-name")?;
            let name = words.get(name + 1).filter(|_| is_machine)?.clone();
            Some((number, name, words))
        });
        named.collect()
    }

    pub fn in_every_terminal(command: &str) -> Vec<(&'static str, Command)> {
        let terminals = ["sh", "bash"].map(|terminal| {
            let mut program = Command::new(terminal);
            program.args(["-c", command]);
            (terminal, program)
        });
        terminals.into()
    }

    /// Of a machine that is not on, only its files say something.
    pub fn states(folder: &Path) -> String {
        let labs = folder.join("labs").display().to_string();
        let mut on: Vec<String> = Vec::new();
        for (_, name, words) in machines() {
            if words.iter().any(|word| word.contains(&labs)) {
                on.push(name);
            }
        }
        let mut states = vec!["Running"; on.len()];
        let labs = fs::read_dir(&labs).into_iter().flatten().flatten();
        let files = labs.flat_map(|lab| fs::read_dir(lab.path()).into_iter().flatten().flatten());
        for file in files.map(|file| file.path()) {
            let name = file.file_stem().unwrap().to_str().unwrap();
            if file.extension().is_none_or(|kind| kind != "machine")
                || on.iter().any(|on| on == name)
            {
                continue;
            }
            let record = fs::read(&file).unwrap();
            let record: serde_json::Value = serde_json::from_slice(&record).unwrap();
            states.push(match record["resume"].is_null() {
                true => "Off",
                false => super::SAVED,
            });
        }
        states.join("\n")
    }

    pub fn names() -> Vec<String> {
        machines().into_iter().map(|(_, name, _)| name).collect()
    }

    pub fn remove_machine(folder: &Path, name: &str) {
        for (number, own, _) in machines() {
            if own == name {
                run("kill", &["-9", &number.to_string()]);
            }
        }
        for lab in fs::read_dir(folder.join("labs")).unwrap().flatten() {
            let _ = fs::remove_file(lab.path().join(format!("{name}.machine")));
        }
    }

    pub fn networks() -> String {
        ["link", "route"].map(|what| run("ip", &[what])).join("\n")
    }

    pub fn free_memory_mib() -> u64 {
        let facts = fs::read_to_string("/proc/meminfo").unwrap();
        let line = facts.lines().find(|line| line.starts_with("MemAvailable"));
        let free = line.unwrap().split_whitespace().nth(1).unwrap();
        free.parse::<u64>().unwrap() / 1024
    }

    pub fn hidden() -> Vec<(String, u16)> {
        // It listens until the test ends.
        let listener = Box::leak(Box::new(TcpListener::bind("0.0.0.0:0").unwrap()));
        let port = listener.local_addr().unwrap().port();
        let route = run("ip", &["route", "get", "1.1.1.1"]);
        let after = |word: &str| {
            let mut words = route.split_whitespace().skip_while(|one| *one != word);
            words.nth(1).unwrap().to_string()
        };
        let own = after("src");
        assert!(std::net::TcpStream::connect((own.as_str(), port)).is_ok());
        // The second one is this computer for a machine of QEMU, if nobody prevents it.
        vec![(own, port), ("172.29.0.2".into(), port), (after("via"), 80)]
    }

    /// The machines and their networks are not of the program that turns them on.
    pub fn kill_all(program: &Child) {
        let mut found = vec![program.id()];
        let mut next = 0;
        while let Some(number) = found.get(next) {
            let own = run("ps", &["-o", "pid=", "--ppid", &number.to_string()]);
            let own = own.lines().filter_map(|line| line.trim().parse().ok());
            found.extend(own.collect::<Vec<u32>>());
            next += 1;
        }
        for (number, words) in processes() {
            let is_apart = words[0].contains("qemu-system")
                || words.iter().any(|word| word == network::OPTION);
            if found.contains(&number) && !is_apart {
                run("kill", &["-9", &number.to_string()]);
            }
        }
    }
}
