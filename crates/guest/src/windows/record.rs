//! What people run: the programs that they start and the orders of PowerShell, as Windows itself writes
//! them in its records. What the system or the application does is not there.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows_sys::Win32::System::EventLog::{
    EVT_HANDLE, EVT_VARIANT, EvtClose, EvtCreateRenderContext, EvtNext, EvtQuery,
    EvtQueryChannelPath, EvtQueryForwardDirection, EvtQueryReverseDirection, EvtRender,
    EvtRenderContextValues, EvtRenderEventValues, EvtVarTypeFileTime, EvtVarTypeSid,
    EvtVarTypeString, EvtVarTypeUInt64,
};

use super::native::{self, checked, registry, wide};
use super::system_folder;
use crate::Result;

const PROGRAMS: &str = "Security";
const ORDERS: &str = "Microsoft-Windows-PowerShell/Operational";
const AUDIT: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System\Audit";
const POLICIES: &str = r"SOFTWARE\Policies\Microsoft\Windows\PowerShell\ModuleLogging";
const LIMIT: usize = 100_000;
/// The system and its own services.
const OWN: [&str; 3] = ["S-1-5-18", "S-1-5-19", "S-1-5-20"];
const WAIT: u32 = 10_000;
/// What PowerShell adds, always in this order, to those with which it looks for how to complete what is
/// being written. In the record nothing else distinguishes them from the ones that someone writes.
const LOOKING: &str = "-ErrorAction Ignore -WarningAction Ignore -InformationAction Ignore \
                       -Verbose False -Debug False";

pub struct Record {
    /// Where each record was when it began.
    marks: PathBuf,
}

/// When it was, the program and its arguments.
type Use = (u64, String, String);

impl Record {
    pub fn new(folder: PathBuf) -> Self {
        Record {
            marks: folder.join("procedure"),
        }
    }

    pub fn stop(&self) -> io::Result<()> {
        match fs::remove_file(&self.marks) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    pub fn start(&self) -> Result<()> {
        // The creation of processes, by the identifier that it has in every language.
        let creation = "/subcategory:{0CCE922B-69AE-11D9-BED3-505054503030}";
        tool("auditpol.exe", &["/set", creation, "/success:enable"])?;
        registry::set_number(AUDIT, "ProcessCreationIncludeCmdLine_Enabled", 1)?;
        registry::set_number(POLICIES, "EnableModuleLogging", 1)?;
        registry::set_text(&format!(r"{POLICIES}\ModuleNames"), "*", "*")?;
        for log in [PROGRAMS, ORDERS] {
            tool("wevtutil.exe", &["sl", log, "/ms:268435456"])?;
        }
        fs::write(
            &self.marks,
            format!("{} {}", last(PROGRAMS)?, last(ORDERS)?),
        )?;
        Ok(())
    }

    /// What has been done with some programs.
    pub fn read(&self, asked: &[Value]) -> Result<Vec<Value>> {
        // What has just happened can still be on its way.
        thread::sleep(Duration::from_secs(1));
        let marks = fs::read_to_string(&self.marks)?;
        let (programs, orders) = marks.split_once(' ').ok_or("the record is not whole")?;
        let mut used: Vec<Use> = Vec::new();
        let data = |name: &str| format!("Event/EventData/Data[@Name='{name}']");
        let time = "Event/System/TimeCreated/@SystemTime".to_string();
        let asked_for = [
            time.clone(),
            data("SubjectUserSid"),
            data("NewProcessName"),
            data("CommandLine"),
        ];
        each(PROGRAMS, &after(4688, programs), &asked_for, |values| {
            // Whoever it runs as, it is of whoever started it.
            if let [Known::Number(time), who, Known::Text(program), command] = values
                && !OWN.contains(&who.text())
            {
                used.push((*time, program.clone(), rest(command.text()).into()));
            }
        })?;
        let asked_for = [
            time,
            "Event/System/Security/@UserID".into(),
            data("Payload"),
        ];
        each(ORDERS, &after(4103, orders), &asked_for, |values| {
            if let [Known::Number(time), Known::Text(who), payload] = values
                && !OWN.contains(&who.as_str())
            {
                let orders = invocations(payload.text()).into_iter();
                used.extend(orders.map(|(order, arguments)| (*time, order, arguments)));
            }
        })?;
        used.sort_by_key(|(time, ..)| *time);
        let asked: Vec<&str> = asked.iter().filter_map(Value::as_str).collect();
        let used = used.iter().filter_map(|(_, program, arguments)| {
            let is_it = |name: &&&str| bare(name) == bare(program);
            let name = asked.iter().find(is_it)?;
            Some(json!({ "program": name, "arguments": arguments }))
        });
        Ok(used.collect())
    }
}

fn tool(program: &str, arguments: &[&str]) -> Result<()> {
    let ended = Command::new(system_folder()?.join(program))
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    match ended.success() {
        true => Ok(()),
        false => Err(format!("{program}: {ended}").into()),
    }
}

/// The events of a kind that came after another one.
fn after(kind: u32, number: &str) -> String {
    format!("*[System[EventID={kind} and EventRecordID>{number}]]")
}

/// The number of the last event of a record.
fn last(log: &str) -> Result<u64> {
    let query = Events::open(log, None, EvtQueryReverseDirection)?;
    let context = Events::context(&["Event/System/EventRecordID".into()])?;
    let Some(event) = query.next()? else {
        return Ok(0);
    };
    match event.values(&context)?[..] {
        [Known::Number(number)] => Ok(number),
        _ => Err(format!("{log} does not say its number").into()),
    }
}

fn each(log: &str, query: &str, asked: &[String], mut take: impl FnMut(&[Known])) -> Result<()> {
    let events = Events::open(log, Some(query), EvtQueryForwardDirection)?;
    let context = Events::context(asked)?;
    for _ in 0..LIMIT {
        let Some(event) = events.next()? else {
            break;
        };
        take(&event.values(&context)?);
    }
    Ok(())
}

/// What an event says.
enum Known {
    Text(String),
    Number(u64),
    Nothing,
}

impl Known {
    fn text(&self) -> &str {
        match self {
            Known::Text(text) => text,
            _ => "",
        }
    }
}

/// Something of the records of Windows: a list, one of its events, or what is asked of them.
struct Events(EVT_HANDLE);

impl Drop for Events {
    fn drop(&mut self) {
        // SAFETY: it is open, and nobody else closes it.
        unsafe { EvtClose(self.0) };
    }
}

impl Events {
    fn new(handle: EVT_HANDLE) -> io::Result<Self> {
        checked((handle != 0).into())?;
        Ok(Events(handle))
    }

    fn open(log: &str, query: Option<&str>, direction: u32) -> io::Result<Self> {
        let query = query.map(wide);
        let query = query.as_ref().map_or(null(), Vec::as_ptr);
        let flags = EvtQueryChannelPath | direction;
        // SAFETY: the texts live until the call ends.
        Events::new(unsafe { EvtQuery(0, wide(log).as_ptr(), query, flags) })
    }

    fn context(paths: &[String]) -> io::Result<Self> {
        let paths: Vec<_> = paths.iter().map(wide).collect();
        let places: Vec<_> = paths.iter().map(Vec::as_ptr).collect();
        let (size, places) = (places.len() as u32, places.as_ptr());
        // SAFETY: there are as many texts as it is said, and they live until the call ends.
        Events::new(unsafe { EvtCreateRenderContext(size, places, EvtRenderContextValues) })
    }

    fn next(&self) -> io::Result<Option<Events>> {
        let (mut event, mut count) = (0, 0);
        // SAFETY: there is room for one, which belongs to nobody else.
        match checked(unsafe { EvtNext(self.0, 1, &raw mut event, WAIT, 0, &raw mut count) }) {
            Ok(()) => Ok(Some(Events(event))),
            Err(error) if error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// What it says of what is asked.
    fn values(&self, context: &Events) -> io::Result<Vec<Known>> {
        let render = |place: *mut EVT_VARIANT, room: u32, size: &mut u32, count: &mut u32| {
            let kind = EvtRenderEventValues;
            // SAFETY: the room is that of the place, and the numbers live until the call ends.
            unsafe { EvtRender(context.0, self.0, kind, room, place.cast(), size, count) }
        };
        // First it says how much it needs.
        let (mut size, mut count) = (0, 0);
        render(null_mut(), 0, &mut size, &mut count);
        let one = size_of::<EVT_VARIANT>();
        // SAFETY: a value of numbers can be empty.
        let mut values = vec![unsafe { std::mem::zeroed() }; (size as usize).div_ceil(one)];
        checked(render(values.as_mut_ptr(), size, &mut size, &mut count))?;
        // SAFETY: each value has what its kind says, and what it leads to is in this same list.
        let known = values[..count as usize]
            .iter()
            .map(|value: &EVT_VARIANT| unsafe {
                Ok(match value.Type as i32 {
                    kind if kind == EvtVarTypeString => {
                        Known::Text(native::read(value.Anonymous.StringVal))
                    }
                    kind if kind == EvtVarTypeSid => {
                        Known::Text(native::account(value.Anonymous.SidVal)?)
                    }
                    kind if kind == EvtVarTypeUInt64 => Known::Number(value.Anonymous.UInt64Val),
                    kind if kind == EvtVarTypeFileTime => {
                        Known::Number(value.Anonymous.FileTimeVal)
                    }
                    _ => Known::Nothing,
                })
            });
        known.collect()
    }
}

/// Windows does not distinguish between capital letters, nor needs the ending of a program.
fn bare(program: &str) -> String {
    let name = program
        .rsplit('\\')
        .next()
        .unwrap_or(program)
        .to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).into()
}

/// The arguments of a command, without its program.
fn rest(command: &str) -> &str {
    let command = command.trim();
    let end = match command.strip_prefix('"') {
        Some(inside) => inside.find('"').map(|end| end + 2),
        None => command.find(char::is_whitespace),
    };
    end.map_or("", |end| command[end..].trim_start())
}

/// Each line says what it is, of which order, and a value. The words change with the language:
/// `CommandInvocation(Get-Item): "Get-Item"` and `ParameterBinding(Get-Item): name="Path"; value="C:\"`.
/// What the Tab key looks for is not there, because nobody has ordered it.
fn invocations(payload: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in payload.lines() {
        let Some((order, said)) = line
            .split_once('(')
            .and_then(|(_, line)| line.split_once("): "))
        else {
            continue;
        };
        if said.starts_with('"') {
            found.push((order.into(), String::new()));
        } else if let Some((name, value)) = binding(said)
            && let Some((_, arguments)) = found.last_mut()
        {
            let space = if arguments.is_empty() { "" } else { " " };
            arguments.push_str(&format!("{space}-{name} {value}"));
        }
    }
    found.retain(|(_, arguments)| !arguments.starts_with(LOOKING));
    found
}

fn binding(said: &str) -> Option<(&str, &str)> {
    let (_, said) = said.split_once("=\"")?;
    let (name, said) = said.split_once("\"; ")?;
    let (_, value) = said.split_once("=\"")?;
    Some((name, value.trim_end().strip_suffix('"')?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_orders_are_known_in_any_language() {
        let payload = "CommandInvocation(New-Item): \"New-Item\"\r\n\
             Enlace de par\u{e1}metros(New-Item): nombre=\"Path\"; valor=\"C:\\a \"b\"\"\r\n\
             ParameterBinding(New-Item): name=\"Force\"; value=\"True\"\r\n\
             CommandInvocation(Out-Null): \"Out-Null\"\r\n\r\n";
        let found = invocations(payload);
        let first = ("New-Item".into(), "-Path C:\\a \"b\" -Force True".into());
        assert_eq!(found, [first, ("Out-Null".into(), String::new())]);
    }

    #[test]
    fn what_the_tab_key_looks_for_is_not_an_order() {
        let looking = "CommandInvocation(Get-Service): \"Get-Service\"\r\n\
             ParameterBinding(Get-Service): name=\"ErrorAction\"; value=\"Ignore\"\r\n\
             ParameterBinding(Get-Service): name=\"WarningAction\"; value=\"Ignore\"\r\n\
             ParameterBinding(Get-Service): name=\"InformationAction\"; value=\"Ignore\"\r\n\
             ParameterBinding(Get-Service): name=\"Verbose\"; value=\"False\"\r\n\
             ParameterBinding(Get-Service): name=\"Debug\"; value=\"False\"\r\n\
             ParameterBinding(Get-Service): name=\"Name\"; value=\"Spool*\"\r\n";
        assert_eq!(invocations(looking), []);
        let typed = "CommandInvocation(Get-Service): \"Get-Service\"\r\n\
             ParameterBinding(Get-Service): name=\"ErrorAction\"; value=\"Ignore\"\r\n\
             ParameterBinding(Get-Service): name=\"Name\"; value=\"Spooler\"\r\n";
        assert_eq!(invocations(typed).len(), 1);
    }

    #[test]
    fn a_program_is_the_same_however_it_is_written() {
        assert_eq!(bare(r"C:\Windows\System32\PING.EXE"), bare("ping"));
        assert_eq!(rest(r#" "C:\a b\ping.exe"  -n 1 "#), "-n 1");
        assert_eq!((rest("ping -n 1"), rest("ping")), ("-n 1", ""));
    }
}
