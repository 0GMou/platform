//! Machines in Hyper-V. The orders go to one PowerShell, which is open while there is work, except those
//! that take long, and the conversations with the machines go through its internal channel.

mod pipe;
pub mod prepare;
mod socket;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::MAX_PATH;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

use super::provider::{
    Capacity, Channel, Firmware, Installer, Inventory, Key, NewMachine, PATIENCE_WITH_MEMORY,
    Provider, Stream,
};
use crate::error::{Code, Error, Result};
use crate::system::package;

const SCRIPT: &str = include_str!("worker.ps1");
pub const WITHOUT_WINDOW: u32 = 0x0800_0000;
/// The same for the client of SSH, which goes a little ahead of the rest. With the processor full, it
/// waited so long for each turn that a new machine of a cloud did not receive its program in time.
pub const AHEAD: u32 = WITHOUT_WINDOW | 0x8000;
/// A machine that is starting does not refuse the connection: it says nothing.
const PATIENCE_TO_CONNECT: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(120);
/// Converting a large image reads and writes it whole.
const PATIENCE_WITH_IMAGES: Duration = Duration::from_secs(3600);
/// Hyper-V deletes the half that it had written of a disk.
const PATIENCE_TO_STOP: Duration = Duration::from_secs(30);
/// How often it looks at whether what takes long is still wanted.
const PAUSE: Duration = Duration::from_millis(200);
/// What Hyper-V says when a machine does not fit in the memory.
const NO_MEMORY: [&str; 3] = ["OutOfMemory", "0x8007000E", "0x800705AA"];
/// What Windows says of a disk that another program has open, or had it when a machine asked for it. The
/// second is for one on which its own depends.
const IN_USE: [&str; 2] = ["0x80070020", "0xC03A0019"];
/// What the script says of a machine that has been stopped because its disk cannot grow, and what Windows says
/// when there is no room for its memory or for a new disk.
const NO_ROOM: [&str; 2] = ["NoRoom", "0x80070070"];
/// What the script says of a saved machine that does not go on.
const LOST_MEMORY: &str = "LostMemory";

type Say<'a> = &'a mut dyn FnMut(u64, u64) -> Result<()>;

#[derive(Default)]
pub struct HyperV {
    worker: Mutex<Option<Worker>>,
}

struct Worker {
    process: Child,
    /// Nothing once it has been told to end.
    orders: Option<ChildStdin>,
    answers: Receiver<String>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The window that Windows has for the machines.
const SCREENS: &str = "vmconnect.exe";

/// Windows says where they are, because any program of the learner can change the environment, and some
/// of these run as administrator.
pub fn system_program(path: &str) -> PathBuf {
    let mut folder = [0; MAX_PATH as usize];
    // SAFETY: it writes at most the size of the buffer, which it is told.
    let size = unsafe { GetSystemDirectoryW(folder.as_mut_ptr(), MAX_PATH) } as usize;
    // Without it there would be a path that depends on the current folder.
    let folder = match folder.get(..size) {
        Some(folder) if size > 0 => OsString::from_wide(folder),
        _ => r"C:\Windows\System32".into(),
    };
    Path::new(&folder).join(path)
}

impl Worker {
    fn start(script: &str) -> Result<Self> {
        let mut process = Command::new(system_program(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(WITHOUT_WINDOW)
            .spawn()
            .map_err(|error| Error::new(Code::NoHypervisor, error))?;
        let orders = process.stdin.take().expect("it is piped");
        let output = BufReader::new(process.stdout.take().expect("it is piped"));
        let (sender, answers) = channel();
        thread::spawn(move || {
            for line in output.lines().map_while(std::io::Result::ok) {
                if sender.send(line).is_err() {
                    return;
                }
            }
        });
        Ok(Worker {
            process,
            orders: Some(orders),
            answers,
        })
    }

    /// `say` receives how much is done, and of how much, and stops it if it fails. Nothing is that it does
    /// not answer or has ended.
    fn ask(&mut self, order: &Value, wait: Duration, say: Say) -> Result<Option<Value>> {
        // Only ASCII, so that the code page of the console does not matter.
        let mut line = String::new();
        for unit in order.to_string().encode_utf16() {
            match u8::try_from(unit) {
                Ok(byte) if byte.is_ascii() => line.push(char::from(byte)),
                _ => line.push_str(&format!("\\u{unit:04x}")),
            }
        }
        line.push('\n');
        let sent = self.orders.as_mut().map(|to| to.write_all(line.as_bytes()));
        if !matches!(sent, Some(Ok(()))) {
            return Ok(None);
        }
        let start = Instant::now();
        let mut done = 0;
        loop {
            match self.answers.recv_timeout(PAUSE) {
                Ok(line) => {
                    let answer: Option<Value> = serde_json::from_str(&line).ok();
                    match answer.as_ref().and_then(|answer| answer["done"].as_u64()) {
                        Some(now) => done = now,
                        None => return Ok(answer),
                    }
                }
                Err(RecvTimeoutError::Timeout) if start.elapsed() < wait => {}
                Err(_) => return Ok(None),
            }
            if let Err(error) = say(done, 100) {
                self.orders = None;
                while self.answers.recv_timeout(PATIENCE_TO_STOP).is_ok() {}
                return Err(error);
            }
        }
    }
}

/// Whether the application can prepare it. The Store does not admit programs that ask for the permission
/// of an administrator.
fn can_prepare() -> Value {
    json!({ "can-prepare": package::family().is_none() })
}

impl HyperV {
    fn ask(&self, name: &str, order: Value, wait: Duration) -> Result<Value> {
        self.ask_while(name, order, wait, &mut |_, _| Ok(()))
    }

    fn ask_while(&self, name: &str, mut order: Value, wait: Duration, say: Say) -> Result<Value> {
        order["do"] = json!(name);
        let mut worker = self
            .worker
            .lock()
            .unwrap_or_else(|broken| broken.into_inner());
        let mut one = match worker.take() {
            Some(one) => one,
            None => Worker::start(SCRIPT)?,
        };
        // If it does not answer or has ended, the next order starts another one.
        let Some(mut answer) = one.ask(&order, wait, say)? else {
            return Err(Error::new(Code::Hypervisor, format!("{name}: no answer")));
        };
        *worker = Some(one);
        match answer["error"].as_str() {
            Some(error) => Err(Error::new(Code::Hypervisor, format!("{name}: {error}"))),
            None => Ok(answer["result"].take()),
        }
    }

    fn tell(&self, name: &str, order: Value) -> Result<()> {
        self.ask(name, order, PATIENCE).map(drop)
    }

    fn read<T: DeserializeOwned>(&self, name: &str, order: Value) -> Result<T> {
        understand(name, self.ask(name, order, PATIENCE)?)
    }
}

/// An order that can take minutes. It has a PowerShell of its own, so what the other labs ask does not wait
/// for it.
fn ask_apart(name: &str, order: Value, wait: Duration) -> Result<Value> {
    HyperV::default().ask(name, order, wait)
}

/// The same with an order that writes whole disks.
fn copy(name: &str, order: Value, say: Say) -> Result<Value> {
    HyperV::default().ask_while(name, order, PATIENCE_WITH_IMAGES, say)
}

/// Why some machines have not started or gone back. What they had in their memory is not to blame if something
/// else can pass.
fn why(error: Error) -> Error {
    let says = |sign: &str| error.detail.contains(sign);
    let code = match error.code {
        _ if NO_MEMORY.into_iter().any(says) => Code::NotEnoughMemory,
        _ if IN_USE.into_iter().any(says) => Code::DiskInUse,
        _ if NO_ROOM.into_iter().any(says) => Code::NotEnoughDisk,
        _ if says(LOST_MEMORY) => Code::LostMemory,
        other => other,
    };
    Error::new(code, error.detail)
}

fn understand<T: DeserializeOwned>(name: &str, answer: Value) -> Result<T> {
    let wrong = |error| Error::new(Code::Hypervisor, format!("{name}: {error}"));
    serde_json::from_value(answer).map_err(wrong)
}

impl Provider for HyperV {
    fn name(&self) -> &'static str {
        "hyper-v"
    }

    fn check(&self) -> Result<()> {
        let state = self.ask("check", json!({}), PATIENCE)?;
        if state["installed"] != true || state["running"] != true {
            return Err(Error::new(Code::NoHypervisor, &state).with(can_prepare()));
        }
        if state["allowed"] != true {
            return Err(Error::new(Code::NoPermission, &state).with(can_prepare()));
        }
        Ok(())
    }

    fn capacity(&self, folder: &Path) -> Result<Capacity> {
        self.read("capacity", json!({ "folder": folder }))
    }

    fn import(
        &self,
        disk: &Path,
        target: &Path,
        say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        let target = target.with_extension("vhdx");
        let order = json!({ "disk": disk, "target": target });
        copy("import", order, say).map_err(|error| match error.code {
            Code::Hypervisor => Error::new(Code::InvalidImage, error.detail),
            _ => error,
        })?;
        Ok(target)
    }

    fn check_internet(&self) -> Result<()> {
        let found = self.tell("check-internet", json!({}));
        found.map_err(|error| Error::new(Code::NoInternet, error.detail))
    }

    fn create_network(&self, name: &str, _: &str) -> Result<()> {
        self.tell("create-network", json!({ "name": name }))
    }

    fn create_machine(&self, machine: &NewMachine) -> Result<String> {
        let cards = machine.cards.iter();
        let cards: Vec<_> = cards.map(|card| (card.network, card.hardware)).collect();
        self.read(
            "create-machine",
            json!({
                "name": machine.name,
                "folder": machine.folder,
                "base": machine.base,
                "seed": machine.seed,
                "memory_mib": machine.memory_mib,
                "processors": machine.processors,
                "disk_gib": machine.disk_gib,
                "extra_disks_gib": machine.extra_disks_gib,
                "extra_bases": machine.extra_bases,
                "cards": cards,
                "internet": machine.internet,
                "nested": machine.nested,
                "windows": machine.is_windows,
                "bios": machine.firmware == Firmware::Bios,
                "unsigned": machine.firmware == Firmware::Any,
                "by_network": machine.by_network,
            }),
        )
    }

    fn create_installer(
        &self,
        machine: &Installer,
        _: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<PathBuf> {
        self.read(
            "create-installer",
            json!({
                "name": machine.name,
                "folder": machine.folder,
                "disc": machine.disc,
                "seed": machine.seed,
                "memory_mib": machine.memory_mib,
                "processors": machine.processors,
                "disk_gib": machine.disk_gib,
                "windows": machine.is_windows,
            }),
        )
    }

    fn runs_windows(&self) -> bool {
        true
    }

    fn press(&self, machine: &str, key: Key) -> Result<()> {
        // The virtual keys of Windows.
        let code = match key {
            Key::Enter => 0x0D,
            Key::Up => 0x26,
        };
        self.tell("press", json!({ "name": machine, "code": code }))
    }

    fn has_screens(&self) -> bool {
        // It comes with the tools of Hyper-V, which can be left out when it is turned on.
        system_program(SCREENS).is_file()
    }

    fn show_screen(&self, machine: &str) -> Result<()> {
        // It goes on when the application is closed.
        Command::new(system_program(SCREENS))
            .args(["localhost", machine])
            .spawn()
            .map(drop)
            .map_err(|error| Error::new(Code::Hypervisor, error))
    }

    fn can_keep(&self) -> bool {
        true
    }

    fn keep(
        &self,
        machine: &str,
        target: &Path,
        say: &mut dyn FnMut(u64, u64) -> Result<()>,
    ) -> Result<Vec<PathBuf>> {
        let order = json!({ "name": machine, "target": target });
        understand("keep", copy("keep", order, say)?)
    }

    fn list(&self, prefix: &str) -> Result<Inventory> {
        // Listing fails when something is deleted at the same time. It does not mean that there is
        // nothing.
        let mut tries = 0;
        loop {
            match self.read("list", json!({ "prefix": prefix })) {
                Err(_) if tries < 10 => tries += 1,
                result => return result,
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    fn cut_internet(&self, machines: &[&str]) -> Result<()> {
        self.tell("cut-internet", json!({ "names": machines }))
    }

    fn start(&self, machines: &[&str], internet: bool) -> Result<()> {
        let order = json!({ "names": machines, "internet": internet });
        ask_apart("start", order, PATIENCE_WITH_MEMORY)
            .map(drop)
            .map_err(why)
    }

    fn check_disk(&self, machine: &str) -> Result<()> {
        self.tell("check-disk", json!({ "name": machine }))
            .map_err(why)
    }
    fn save(&self, machines: &[&str]) -> Result<()> {
        let order = json!({ "names": machines });
        ask_apart("save", order, PATIENCE_WITH_MEMORY)
            .map(drop)
            .map_err(why)
    }

    fn resize(&self, machine: &str, memory_mib: u64) -> Result<()> {
        let order = json!({ "name": machine, "memory_mib": memory_mib });
        self.tell("resize", order)
    }

    fn cut_power(&self, machine: &str) -> Result<()> {
        self.tell("cut-power", json!({ "name": machine }))
    }

    fn has_network_start(&self) -> bool {
        true
    }

    fn screen(&self, machine: &str) -> Option<String> {
        // It comes with the tools of Hyper-V, which can be missing.
        let system = std::env::var_os("SystemRoot")?;
        let viewer = Path::new(&system).join("System32").join("vmconnect.exe");
        viewer
            .is_file()
            .then(|| format!("vmconnect localhost {machine}"))
    }

    fn press_button(&self, machine: &str) -> Result<()> {
        self.tell("press-button", json!({ "name": machine }))
    }

    fn eject(&self, machine: &str) -> Result<()> {
        self.tell("eject", json!({ "name": machine }))
    }

    fn add_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let order = json!({ "names": machines, "point": point });
        ask_apart("add-point", order, PATIENCE_WITH_MEMORY)
            .map(drop)
            .map_err(why)
    }

    fn check_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let order = json!({ "names": machines, "point": point });
        ask_apart("check-point", order, PATIENCE_WITH_MEMORY)
            .map(drop)
            .map_err(why)
    }

    fn restore_point(&self, machines: &[&str], point: &str) -> Result<()> {
        let order = json!({ "names": machines, "point": point });
        ask_apart("restore-point", order, PATIENCE_WITH_MEMORY)
            .map(drop)
            .map_err(why)
    }

    fn remove_point(&self, machine: &str, point: &str) -> Result<()> {
        self.tell("remove-point", json!({ "name": machine, "point": point }))
    }

    fn remove_machine(&self, machine: &str, folder: &Path) -> Result<()> {
        self.tell(
            "remove-machine",
            json!({ "name": machine, "folder": folder }),
        )
    }

    fn remove_network(&self, name: &str) -> Result<()> {
        self.tell("remove-network", json!({ "name": name }))
    }

    fn connect(&self, id: &str, port: u32, wait: Duration) -> Result<Box<dyn Stream>> {
        let stream = socket::connect(id, port, PATIENCE_TO_CONNECT)
            .and_then(|stream| socket::Line::new(stream, wait))
            .map_err(|error| Error::new(Code::NoAnswer, error))?;
        Ok(Box::new(stream))
    }

    fn has_console(&self) -> bool {
        true
    }

    fn console(&self, machine: &str, wait: Duration) -> Result<Box<dyn Stream>> {
        let pipe = pipe::Pipe::open(machine, wait);
        Ok(Box::new(
            pipe.map_err(|error| Error::new(Code::NoAnswer, error))?,
        ))
    }

    fn channel(&self) -> Channel {
        Channel::Direct(Some("hv_sock"))
    }

    fn drops_links(&self) -> bool {
        true
    }

    fn proxy(&self, machine: &str, port: u32) -> String {
        // The terminal of Git gives it to its own shell, which takes each "\" out.
        let program = system_program("hvc.exe").display().to_string();
        format!(
            "\"{}\" nc -t vsock {machine} {port}",
            program.replace('\\', "/")
        )
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;
    use crate::labs::images;
    use crate::labs::provider::Power;
    use crate::paths::{remove_folder, unique};

    /// The orders with something before them. That cannot use the modules of Windows: PowerShell 7 leaves its own in
    /// their place to whoever it starts, until the orders look only for those of Windows.
    fn after(script: &str) -> HyperV {
        let worker = Worker::start(&format!("{script}\n{SCRIPT}")).unwrap();
        HyperV {
            worker: Mutex::new(Some(worker)),
        }
    }

    /// Machines that lost their disk or were left without room for it, as their service says them.
    const CRITICAL: &str = r"
        $made = [ordered]@{}
        $kinds = @{ Running = 2, 5; PausedCritical = 9, 20; OffCritical = 3, 20; SavedCritical = 6, 20 }
        foreach ($name in $kinds.Keys) {
            $state, $health = $kinds[$name]
            $id = [string][guid]::NewGuid()
            $folder = 'C:\lab\' + $name
            $made[$name] = [pscustomobject]@{ Name = $name; Id = $id; State = $state; Health = $health; Path = $folder }
        }
        function Get-CimInstance($Namespace, $ClassName, $Filter) {
            if ($ClassName -ne 'Msvm_ComputerSystem') { return }
            $asked = @($made.Values | Where-Object { -not $Filter -or $Filter.Contains($_.Id) })
            foreach ($one in $asked) {
                @{ ElementName = $one.Name; Name = $one.Id; EnabledState = $one.State; HealthState = $one.Health }
            }
        }
        function Get-VM { @($made.Values) }
        function Start-VM($VM) { throw 'It cannot start.' }
        function Resume-VM($VM) { $VM.State, $VM.Health = 2, 5 }
        function Stop-VM($VM) {
            if ($VM.State -notin 2, 9) { throw 'It is not on.' }
            $VM.State = 3
        }
        function Remove-VM($VM) {
            if ($VM.State -in 2, 9) { throw 'It is on.' }
            $made.Remove($VM.Name)
        }";

    #[test]
    fn a_machine_in_a_critical_state_can_go_on_or_be_deleted() {
        let folder = Path::new(r"C:\lab");
        let hyperv = after(CRITICAL);
        let order = json!({ "names": ["PausedCritical"] });
        hyperv.tell("start", order).unwrap();
        let paused = hyperv.list("PausedCritical").unwrap();
        assert_eq!(paused.machines[0].power, Power::On);
        hyperv.cut_power("OffCritical").unwrap();
        for name in ["Running", "PausedCritical", "OffCritical", "SavedCritical"] {
            hyperv.remove_machine(name, folder).unwrap();
        }
        assert!(hyperv.list("").unwrap().machines.is_empty());

        // While there is still no room, it says so and leaves the machines as they are.
        let full = "function Resume-VM { throw 'It has not recovered yet.' }
            function Get-VMHardDiskDrive { process { } }
            function Suspend-VM { throw 'It should not be asked.' }";
        let hyperv = after(&format!("{CRITICAL}\n{full}"));
        let order = json!({ "names": ["Running", "PausedCritical"], "point": "before" });
        for name in ["start", "save", "add-point"] {
            let refused = hyperv.tell(name, order.clone()).map_err(why);
            assert_eq!(refused.unwrap_err().code, Code::NotEnoughDisk, "{name}");
        }
        let refused = hyperv.check_disk("PausedCritical");
        assert_eq!(refused.unwrap_err().code, Code::NotEnoughDisk);
        hyperv.check_disk("Running").unwrap();

        // Another program that has its disk is another thing.
        let disk = std::env::temp_dir().join(unique());
        let options = File::options()
            .write(true)
            .create(true)
            .share_mode(0)
            .clone();
        let held = options.open(&disk).unwrap();
        let in_use = format!(
            "function Get-VMHardDiskDrive {{ [pscustomobject]@{{ Path = '{}' }} }}",
            disk.display()
        );
        let refused = after(&format!("{CRITICAL}\n{full}\n{in_use}")).check_disk("PausedCritical");
        assert_eq!(refused.unwrap_err().code, Code::DiskInUse);
        drop(held);
        fs::remove_file(&disk).unwrap();

        // As soon as there is, it is kept without turning it on before.
        let room = "function Suspend-VM($VM) { $VM.State = 9 }
            function Save-VM($VM) {
                if ($VM.State -ne 9 -or $VM.Health -ne 5) { throw 'It cannot be kept.' }
                $VM.State = 6
            }
            function Checkpoint-VM($VM) { if ($VM.State -ne 9) { throw 'It is not frozen.' } }";
        let names = ["Running", "PausedCritical"];
        let powers =
            |hyperv: &HyperV| names.map(|name| hyperv.list(name).unwrap().machines[0].power);
        let hyperv = after(&format!("{CRITICAL}\n{room}"));
        hyperv.tell("save", order.clone()).unwrap();
        assert_eq!(powers(&hyperv), [Power::Saved, Power::Saved]);
        let hyperv = after(&format!("{CRITICAL}\n{room}"));
        hyperv.tell("add-point", order).unwrap();
        assert_eq!(powers(&hyperv), [Power::On, Power::Moving]);

        // One that goes on does not lose its files.
        let hyperv = after(&format!("{CRITICAL}\nfunction Stop-VM {{ throw 'No.' }}"));
        hyperv.remove_machine("Running", folder).unwrap_err();
        assert_eq!(hyperv.list("Running").unwrap().machines.len(), 1);
    }

    #[test]
    fn going_back_leaves_everything_as_it_was_if_it_cannot_end() {
        let root = std::env::temp_dir().join(unique());
        fs::create_dir_all(&root).unwrap();
        let hyperv = after(&format!(
            r"
            $root = '{}\'
            function Get-CimInstance($ClassName, $Filter) {{
                if ($Filter) {{ @{{ EnabledState = [IO.File]::ReadAllText($root + $Filter.Split('''')[1]) }} }}
                else {{ @{{ Name = $ClassName }} }}
            }}
            # Below the disk of each point there is another one.
            function Invoke-CimMethod($Arguments) {{
                $under = if ($Arguments.Path.EndsWith('.over')) {{ $Arguments.Path.Replace('.over', '.under') }}
                $value = '<PROPERTY NAME=''ParentPath''><VALUE>' + $under + '</VALUE></PROPERTY>'
                @{{ ReturnValue = 0; SettingData = '<INSTANCE>' + $value + '</INSTANCE>' }}
            }}
            function Get-VM {{ foreach ($name in 'one', 'two') {{ [pscustomobject]@{{ Name = $name; Id = $name }} }} }}
            function Stop-VM($VM) {{ [IO.File]::WriteAllText($root + $VM.Name, '3') }}
            function Get-VMCheckpoint {{
                process {{ [pscustomobject]@{{ Name = 'before'; Of = $_.Name; Id = $_.Name; Path = $root }} }}
            }}
            # What each machine had in its memory at the point.
            function Get-ChildItem($LiteralPath, $Filter) {{
                if ($LiteralPath -ne $root + '\Snapshots' -or $Filter -notin 'one.*', 'two.*') {{ throw $LiteralPath }}
                [pscustomobject]@{{ Length = [long][IO.File]::ReadAllText($root + 'memory') }}
            }}
            function Get-VMHardDiskDrive {{ process {{ [pscustomobject]@{{ Path = $root + $_.Of + '.over' }} }} }}
            function Restore-VMCheckpoint {{ process {{ [IO.File]::WriteAllText($root + $_.Of, '6') }} }}",
            root.display()
        ));
        let names = ["one", "two"];
        let memory = |size: u64| fs::write(root.join("memory"), size.to_string()).unwrap();
        memory(1 << 20);
        for name in names {
            fs::write(root.join(name), "2").unwrap();
            for disk in ["over", "under"] {
                fs::write(root.join(name).with_extension(disk), "").unwrap();
            }
        }
        let order = json!({ "names": names, "point": "before" });
        let look = || names.map(|name| fs::read_to_string(root.join(name)).unwrap());

        for disk in ["two.over", "two.under"] {
            let options = File::options().read(true).share_mode(0).clone();
            let in_use = options.open(root.join(disk)).unwrap();
            for name in ["check-point", "restore-point"] {
                let refused = hyperv.tell(name, order.clone()).map_err(why);
                assert_eq!(refused.unwrap_err().code, Code::DiskInUse, "{name}");
            }
            drop(in_use);
            assert_eq!(look(), ["2", "2"]);
        }
        memory(1 << 60);
        for name in ["check-point", "restore-point"] {
            let refused = hyperv.tell(name, order.clone()).map_err(why);
            assert_eq!(refused.unwrap_err().code, Code::NotEnoughDisk, "{name}");
        }
        memory(1 << 20);
        hyperv.tell("check-point", order.clone()).unwrap();
        assert_eq!(look(), ["2", "2"]);
        hyperv.tell("restore-point", order).unwrap();
        assert_eq!(look(), ["6", "6"]);
        remove_folder(&root).unwrap();
    }

    /// What takes long is done by another PowerShell, and the orders of this one take some seconds to say it.
    #[test]
    fn what_another_program_does_to_a_machine_is_known_at_once() {
        let hyperv = after(
            r"
            $id = [string][guid]::NewGuid()
            $one = @{ ElementName = 'one'; Name = $id; EnabledState = 6; HealthState = 5 }
            function Get-CimInstance($Namespace, $ClassName, $Filter) {
                $mine = 'Microsoft:' + $id
                switch ($ClassName) {
                    'Msvm_ComputerSystem' { $one }
                    'Msvm_MemorySettingData' { @{ InstanceID = $mine + '\one\0'; VirtualQuantity = 512 } }
                    'Msvm_VirtualSystemSettingData' {
                        $point = 'Microsoft:Hyper-V:Snapshot:Realized'
                        @{ VirtualSystemIdentifier = $id; VirtualSystemType = $point; ElementName = 'before' }
                    }
                    'Msvm_VirtualEthernetSwitch' { @{ ElementName = 'one-office' }, @{ ElementName = 'other' } }
                }
            }
            function Get-VM { [pscustomobject]@{ Name = 'one'; Id = $id; State = 'Running'; MemoryStartup = 1GB } }
            function Start-VM { $one.EnabledState = 2 }",
        );
        let look = || {
            let mut found = hyperv.list("one").unwrap();
            assert_eq!(found.networks, ["one-office"]);
            found.machines.remove(0)
        };
        let found = look();
        assert_eq!((found.power, found.memory_mib), (Power::Saved, 512));
        assert_eq!(found.points, ["before"]);
        hyperv.tell("start", json!({ "names": ["one"] })).unwrap();
        assert_eq!(look().power, Power::On);
    }

    /// The application was killed while a point was being made, and the service goes on with it.
    #[test]
    fn what_is_still_being_done_to_a_machine_is_waited_for() {
        let halfway = |order: &str| {
            let hyperv = after(
                r"
            $id = [string][guid]::NewGuid()
            $one = @{ ElementName = 'one'; Name = $id; EnabledState = 9; HealthState = 5 }
            $script:asked = 0
            $script:refused = 0
            $points = [Collections.ArrayList]@()
            function Get-CimInstance($Namespace, $ClassName, $Filter) {
                if ($ClassName -ne 'Msvm_ComputerSystem') { return }
                if ($Filter) { $script:asked++ }
                $one.OperationalStatus = if ($script:asked -lt 3) { 11, 32768 } else { 2 }
                if ($script:asked -eq 3) { $points.Add([pscustomobject]@{ Name = 'halfway' }) | Out-Null }
                $one
            }
            function Get-VM { [pscustomobject]@{ Name = 'one'; Id = $id } }
            filter Get-VMCheckpoint { $points }
            filter Remove-VMCheckpoint([switch]$Confirm) { $one.EnabledState = 3 }
            function Resume-VM {
                if ($script:asked -lt 3 -or $script:refused++ -lt 1) { throw 'It cannot be done in this state.' }
                $one.EnabledState = 2
            }",
            );
            let given = json!({ "names": ["one"], "name": "one", "point": "halfway" });
            hyperv.tell(order, given).unwrap();
            hyperv.list("one").unwrap().machines.remove(0).power
        };
        assert_eq!(halfway("start"), Power::On);
        // Turning it off is how the point says here that it has been deleted.
        assert_eq!(halfway("remove-point"), Power::Off);
    }

    #[test]
    fn only_what_cannot_pass_loses_the_memory_of_a_machine() {
        let disk = std::env::temp_dir().join(unique());
        fs::write(&disk, "").unwrap();
        let start = |state: u16, failure: &str, is_present: bool| {
            let hyperv = after(&format!(
                "function Get-VM {{ [pscustomobject]@{{ Name = 'one'; Id = 'one' }} }}
                function Get-VMHardDiskDrive {{ [pscustomobject]@{{ Path = '{}' }} }}
                function Invoke-CimMethod {{ @{{ SettingData = '<INSTANCE></INSTANCE>' }} }}
                function Start-VM {{ throw '{failure}' }}
                function Get-CimInstance {{ @{{ HypervisorPresent = ${is_present}; EnabledState = {state} }} }}",
                disk.display()
            ));
            let order = json!({ "names": ["one"] });
            why(hyperv.tell("start", order).unwrap_err()).code
        };
        let (off, saved) = (3, 6);
        let other = "Its processor is another one.";
        assert_eq!(start(saved, other, true), Code::LostMemory);
        assert_eq!(start(saved, other, false), Code::Hypervisor);
        assert_eq!(start(off, other, true), Code::Hypervisor);
        let in_use = "Its disk is in use (0x80070020).";
        assert_eq!(start(saved, in_use, true), Code::DiskInUse);
        assert_eq!(start(off, in_use, true), Code::DiskInUse);
        let below = "Something is wrong further up the chain (0xC03A0019).";
        assert_eq!(start(saved, below, true), Code::DiskInUse);
        let options = File::options().read(true).share_mode(0).clone();
        let held = options.open(&disk).unwrap();
        assert_eq!(start(saved, other, true), Code::DiskInUse);
        assert_eq!(start(off, other, true), Code::DiskInUse);
        drop(held);
        let full = "It does not fit (0x8007000E).";
        assert_eq!(start(saved, full, true), Code::NotEnoughMemory);
        assert_eq!(start(off, full, true), Code::NotEnoughMemory);
        let no_room = "There is no space for its memory (0x80070070).";
        assert_eq!(start(saved, no_room, true), Code::NotEnoughDisk);
        assert_eq!(start(off, no_room, true), Code::NotEnoughDisk);
        fs::remove_file(&disk).unwrap();
        assert_eq!(start(saved, other, true), Code::Hypervisor);
    }

    /// The service of the disks takes the path of one as it is, and does the long work in a job.
    const DISKS: &str = r"
        function Get-CimInstance($Namespace, $ClassName, $InputObject) {
            if ($InputObject) { return $job }
            @{ Name = $ClassName }
        }
        function Invoke-CimMethod($InputObject, $MethodName, $Arguments) {
            if ($MethodName -eq 'RequestStateChange') {
                $job.JobState = 8
                return [IO.File]::WriteAllText($place + '\ended', '')
            }
            $given = @{}
            foreach ($property in ([xml]$Arguments.VirtualDiskSettingData).INSTANCE.PROPERTY) {
                $given[$property.NAME] = $property.VALUE
            }
            foreach ($path in $Arguments.Path, $Arguments.SourcePath, $given.ParentPath) {
                if ($path -and -not [IO.File]::Exists($path)) { throw 'It is not an existing disk.' }
            }
            if ($given.Path) {
                [IO.File]::WriteAllText($given.Path, 'disk')
                return @{ ReturnValue = 4096; Job = 'one' }
            }
            $size = '<PROPERTY NAME=''MaxInternalSize''><VALUE>1024</VALUE></PROPERTY>'
            @{ ReturnValue = 0; SettingData = '<INSTANCE>' + $size + '</INSTANCE>' }
        }
        $job = @{ JobState = 7 }
        $place = [IO.Path]::GetDirectoryName($given)
        $memory = $place + '\Virtual Machines\one.VMRS'
        function Get-VM { [pscustomobject]@{ Name = 'one'; Id = 'one'; Path = $place } }
        function New-VM {
            [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($memory))
            [IO.File]::WriteAllText($memory, 'empty')
            Get-VM
        }
        function Get-VMHardDiskDrive { [pscustomobject]@{ Path = $given } }
        foreach ($name in 'Get-VMNetworkAdapter', 'Remove-VMNetworkAdapter', 'Get-VMDvdDrive',
            'Remove-VMDvdDrive', 'Add-VMHardDiskDrive', 'Set-VM', 'Set-VMFirmware', 'Set-VMComPort') {
            Set-Item function:$name { }
        }";

    #[test]
    fn the_paths_can_have_any_character() {
        let root = std::env::temp_dir().join(format!("{} `s [1]", unique()));
        fs::create_dir_all(&root).unwrap();
        let given = root.join("mine [new].vhdx");
        fs::write(&given, "disk").unwrap();
        let hyperv = after(&format!("$given = '{}'\n{DISKS}", given.display()));
        let target = root.join("image");
        let order = json!({ "disk": given, "target": target.with_extension("vhdx") });
        hyperv.tell("import", order).unwrap();
        let order = json!({ "name": "one", "target": target });
        let kept: Vec<PathBuf> = hyperv.read("keep", order).unwrap();
        assert!(kept[0].is_file());
        let order = json!({
            "name": "one",
            "folder": root,
            "base": given,
            "disk_gib": 2,
            "extra_disks_gib": [1],
            "extra_bases": [given],
        });
        hyperv.tell("create-machine", order).unwrap();
        remove_folder(&root.join("Virtual Machines")).unwrap();
        images::remove_all(&root).unwrap();
    }

    /// A new folder with a disk, and the orders with its service before them.
    fn with_disks(more: &str) -> (PathBuf, PathBuf, HyperV) {
        let root = std::env::temp_dir().join(unique());
        fs::create_dir_all(&root).unwrap();
        let given = root.join("mine.vhdx");
        fs::write(&given, "disk").unwrap();
        let script = format!("$given = '{}'\n{DISKS}\n{more}", given.display());
        (root, given, after(&script))
    }

    #[test]
    fn a_copy_that_is_not_wanted_ends_at_once() {
        let (root, given, hyperv) = with_disks("$job = @{ JobState = 4; PercentComplete = 24 }");
        let mut seen = 0;
        let mut say = |done, total| {
            seen = done;
            match (done, total) {
                (0, 100) => Ok(()),
                _ => Err(Code::Cancelled.into()),
            }
        };
        let order = json!({ "disk": given, "target": root.join("image.vhdx") });
        let result = hyperv.ask_while("import", order, PATIENCE, &mut say);
        assert_eq!((result.unwrap_err().code, seen), (Code::Cancelled, 24));
        assert!(root.join("ended").is_file());
        images::remove_all(&root).unwrap();
    }

    #[test]
    fn a_damaged_memory_does_not_keep_a_machine_saved() {
        let (root, given, hyperv) = with_disks(
            r"
            $saved = $place + '\saved'
            function Get-CimInstance($ClassName, $InputObject) {
                if ($InputObject) { return $job }
                @{ Name = $ClassName; EnabledState = if ([IO.File]::Exists($saved)) { 6 } else { 3 } }
            }
            function Stop-VM {
                if ([IO.File]::ReadAllText($memory) -eq 'damaged') { throw 'It cannot be read.' }
                [IO.File]::Delete($saved)
            }",
        );
        let order = json!({ "name": "one", "folder": root, "base": given, "disk_gib": 2 });
        hyperv.tell("create-machine", order).unwrap();
        let memory = root.join("Virtual Machines").join("one.VMRS");
        fs::write(memory, "damaged").unwrap();
        let saved = root.join("saved");
        fs::write(&saved, "").unwrap();
        hyperv.cut_power("one").unwrap();
        assert!(!saved.exists());
        remove_folder(&root.join("Virtual Machines")).unwrap();
        images::remove_all(&root).unwrap();
    }

    #[test]
    fn the_commands_are_those_of_windows() {
        // Those of another program, whose folder goes first.
        let root = std::env::temp_dir().join(unique());
        let folder = root.join("Other");
        fs::create_dir_all(&folder).unwrap();
        let other = "function Get-CimInstance { throw 'It is not this one.' }";
        fs::write(folder.join("Other.psm1"), other).unwrap();
        let hyperv = after(&format!(
            "$env:PSModulePath = '{};' + $env:PSModulePath",
            root.display()
        ));
        hyperv.capacity(&root).unwrap();
        remove_folder(&root).unwrap();
    }
}
