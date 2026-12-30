//! How this computer enters machines that are in another one, and ends a program. Each test uses a part.
#![allow(dead_code)]

pub use system::*;

#[cfg(windows)]
mod system {
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command};

    pub const SSH: &str = r"C:\Windows\System32\OpenSSH\ssh.exe";

    pub fn powershell(script: &str) -> String {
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

    pub fn free_memory_mib() -> u64 {
        let free = "[long]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024)";
        powershell(free).parse().unwrap()
    }

    /// Ends a program with everything that it has started, but not its machines.
    pub fn kill_all(program: &Child) {
        let id = program.id().to_string();
        // Some of them end by themselves meanwhile, and it says so.
        let mut kill = Command::new("taskkill");
        kill.args(["/F", "/T", "/PID", &id]).output().unwrap();
    }
}

#[cfg(unix)]
mod system {
    use std::fs;
    use std::process::{Child, Command};

    pub const SSH: &str = "ssh";

    pub fn in_every_terminal(command: &str) -> Vec<(&'static str, Command)> {
        let terminals = ["sh", "bash"].map(|terminal| {
            let mut program = Command::new(terminal);
            program.args(["-c", command]);
            (terminal, program)
        });
        terminals.into()
    }

    pub fn free_memory_mib() -> u64 {
        let facts = fs::read_to_string("/proc/meminfo").unwrap();
        let free = facts.lines().find(|line| line.starts_with("MemAvailable"));
        let free = free.unwrap().split_whitespace().nth(1).unwrap();
        free.parse::<u64>().unwrap() / 1024
    }

    /// The machines are not even in this computer.
    pub fn kill_all(program: &Child) {
        let mut found = vec![program.id().to_string()];
        let mut next = 0;
        while let Some(number) = found.get(next) {
            let own = Command::new("ps")
                .args(["-o", "pid=", "--ppid", number])
                .output();
            let own = String::from_utf8(own.unwrap().stdout).unwrap();
            found.extend(own.split_whitespace().map(str::to_string));
            next += 1;
        }
        Command::new("kill").arg("-9").args(found).output().unwrap();
    }
}
