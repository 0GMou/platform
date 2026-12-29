//! What people run: the programs that they start and the orders of PowerShell, as Windows itself writes
//! them in its logs. What nobody has asked for is not there. If Windows has not written something, or no
//! longer has it, the record says so, because then nobody knows what was not used.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};

use guest::gap;
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows_sys::Win32::System::EventLog::{
    EVT_HANDLE, EVT_VARIANT, EvtClose, EvtCreateRenderContext, EvtNext, EvtQuery,
    EvtQueryChannelPath, EvtQueryForwardDirection, EvtQueryReverseDirection, EvtRender,
    EvtRenderContextValues, EvtRenderEventValues, EvtVarTypeFileTime, EvtVarTypeGuid,
    EvtVarTypeHexInt32, EvtVarTypeHexInt64, EvtVarTypeSid, EvtVarTypeSizeT, EvtVarTypeString,
    EvtVarTypeUInt32, EvtVarTypeUInt64,
};

use super::native::{self, checked, random, registry, wide};
use super::starts::{self, OWN, Start, Starts};
use super::{complain, tool};
use crate::Result;
use crate::uses::Uses;

const PROGRAMS: &str = "Security";
const ORDERS: &str = "Microsoft-Windows-PowerShell/Operational";
/// The events that say that a process has begun, that a session has, that PowerShell has run an order, and
/// that something is written, or is no longer.
const CREATED: u32 = 4688;
const OPENED: u32 = 4624;
const ORDERED: u32 = 4103;
const CHANGED: u32 = 4719;
/// The creation of processes among what can be written, by the name that it has in every language.
const CREATION: &str = "{0CCE922B-69AE-11D9-BED3-505054503030}";
/// What an event says when something that worked is no longer written. Those that failed, or that it is
/// written again, have another number.
const REMOVED: &str = "%%8448";
const AUDIT: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System\Audit";
const POLICIES: &str = r"SOFTWARE\Policies\Microsoft\Windows\PowerShell\ModuleLogging";
const WAIT: u32 = 10_000;
/// Time for what has just happened to be written.
const PATIENCE: Duration = Duration::from_secs(10);
/// What PowerShell adds, always in this order, to those with which it looks for how to complete what is
/// being written. In the record nothing else distinguishes them from the ones that someone writes.
const LOOKING: &str = "-ErrorAction Ignore -WarningAction Ignore -InformationAction Ignore \
                       -Verbose False -Debug False";

pub struct Record {
    /// Where each log was when it began, and why it is not whole, if it is not.
    path: PathBuf,
}

/// Which event of a log it is, and when it was.
type Mark = (u64, u64);

/// When it was, the program and its arguments.
type Use = (u64, String, String);

impl Record {
    pub fn new(folder: PathBuf) -> Self {
        Record {
            path: folder.join("procedure"),
        }
    }

    pub fn stop(&self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// Begins a new record. One that cannot be whole begins by saying it.
    pub fn start(&self) -> Result<()> {
        let is_told = turn_on().and_then(|()| is_told());
        let gap = (!said(is_told)).then_some(gap::AUDIT);
        let marks = [last(PROGRAMS)?, last(ORDERS)?];
        self.keep(&json!({ "marks": marks, "gap": gap, "scheduler": starts::scheduler()? }))
    }

    /// What has been done with some programs, and why there may be more, if there may be.
    pub fn read(&self, asked: &Value) -> Result<Value> {
        let mut about: Value = serde_json::from_str(&fs::read_to_string(&self.path)?)?;
        let [programs, orders]: [Mark; 2] = serde_json::from_value(about["marks"].clone())?;
        // The probe is always done, because it also waits for what has just happened.
        let is_told = said(is_told());
        let found = match is_told && !has_stopped(programs)? {
            false => Some(gap::AUDIT),
            true if !is_there(PROGRAMS, programs)? || !is_there(ORDERS, orders)? => Some(gap::LOG),
            true => None,
        };
        if about["gap"].is_null() && found.is_some() {
            about["gap"] = json!(found);
            self.keep(&about)?;
        }
        if !is_told && let Err(error) = turn_on() {
            complain(&error);
        }
        let mut uses = Uses::of(asked);
        if let Some(cause) = about["gap"].as_str() {
            uses.lose(cause);
        }
        let starts = Starts::new(about["scheduler"].as_u64().unwrap_or(0))?;
        for (_, program, arguments) in found_after(asked, programs, orders, starts)? {
            uses.add(&program, &arguments);
        }
        Ok(uses.answer(asked))
    }

    /// The previous one is there until the new one is whole.
    fn keep(&self, about: &Value) -> Result<()> {
        let new = self.path.with_extension("new");
        fs::write(&new, about.to_string())?;
        Ok(fs::rename(new, &self.path)?)
    }
}

/// Makes Windows write everything that people run.
fn turn_on() -> Result<()> {
    let creation = format!("/subcategory:{CREATION}");
    tool("auditpol.exe", &["/set", &creation, "/success:enable"])?;
    registry::set_number(AUDIT, "ProcessCreationIncludeCmdLine_Enabled", 1)?;
    registry::set_number(POLICIES, "EnableModuleLogging", 1)?;
    registry::set_text(&format!(r"{POLICIES}\ModuleNames"), "*", "*")?;
    let room = "/ms:268435456";
    tool("wevtutil.exe", &["sl", PROGRAMS, room])?;
    // This one can also be turned off by itself.
    tool("wevtutil.exe", &["sl", ORDERS, room, "/e:true"])
}

/// Whether Windows writes what is run: it runs something, and waits until both logs have it.
fn is_told() -> Result<bool> {
    let mark = random()?;
    let before = [last(PROGRAMS)?, last(ORDERS)?];
    let order = format!("Write-Output {mark}");
    let shell = r"WindowsPowerShell\v1.0\powershell.exe";
    tool(
        shell,
        &["-NoProfile", "-NonInteractive", "-Command", &order],
    )?;
    let has = |log, kind, (number, _): Mark, name| -> Result<bool> {
        let mut is_there = false;
        each(log, &after(&[kind], number), &[data(name)], |values| {
            is_there |= values.iter().any(|value| value.text().contains(&mark));
        })?;
        Ok(is_there)
    };
    let start = Instant::now();
    loop {
        let is_told = has(PROGRAMS, CREATED, before[0], "CommandLine")?
            && has(ORDERS, ORDERED, before[1], "Payload")?;
        if is_told || start.elapsed() > PATIENCE {
            return Ok(is_told);
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn said(is_told: Result<bool>) -> bool {
    is_told.unwrap_or_else(|error| {
        complain(&error);
        false
    })
}

/// Whether at some moment after a mark the creation of processes was not written.
fn has_stopped((number, _): Mark) -> Result<bool> {
    let mut has_stopped = false;
    let asked = [data("SubcategoryGuid"), data("AuditPolicyChanges")];
    each(PROGRAMS, &after(&[CHANGED], number), &asked, |values| {
        has_stopped |= is_stop(values);
    })?;
    Ok(has_stopped)
}

/// Whether what an event says of a change, what it is of and how, is that programs are no longer written.
fn is_stop(change: &[Known]) -> bool {
    matches!(change, [what, how] if what.text() == CREATION && how.text().contains(REMOVED))
}

/// Whether a log still has everything since a mark. The oldest ones go when there is no more room, and all
/// of them when someone clears it.
fn is_there(log: &str, mark: Mark) -> Result<bool> {
    let query = format!("*[System[EventRecordID={}]]", mark.0);
    Ok(mark_of(&Events::open(log, Some(&query), EvtQueryForwardDirection)?)? == mark)
}

/// What people have run after some marks, in order.
fn found_after(
    asked: &Value,
    programs: Mark,
    orders: Mark,
    mut starts: Starts,
) -> Result<Vec<Use>> {
    let asked = asked.as_array().into_iter().flatten();
    let asked: Vec<&str> = asked.filter_map(Value::as_str).collect();
    let mut used: Vec<Use> = Vec::new();
    let mut add = |time: u64, program: &str, arguments: &str| {
        if let Some(name) = asked.iter().find(|name| bare(name) == bare(program)) {
            used.push((time, name.to_string(), arguments.into()));
        }
    };
    let time = "Event/System/TimeCreated/@SystemTime".to_string();
    let parts = [
        time.clone(),
        data("NewProcessId"),
        data("NewProcessName"),
        data("CommandLine"),
        data("ProcessId"),
        data("ParentProcessName"),
        data("SubjectUserSid"),
        data("SubjectLogonId"),
        data("TargetUserSid"),
        data("TargetLogonId"),
        data("LogonType"),
    ];
    let events = after(&[CREATED, OPENED], programs.0);
    each(PROGRAMS, &events, &parts, |values| {
        let text = |place: usize| values[place].text();
        let number = |place: usize| values[place].number();
        // Only a session has a kind.
        if let Known::Number(kind) = values[10] {
            return starts.open(number(9), kind);
        }
        let start = Start {
            time: number(0),
            process: number(1),
            program: text(2),
            command: text(3),
            parent: number(4),
            starter: text(5),
            who: text(6),
            session: number(7),
            given: text(8),
            given_session: number(9),
        };
        if starts.is_asked(&start) {
            add(start.time, start.program, rest(start.command));
        }
    })?;
    let parts = [
        time,
        "Event/System/Security/@UserID".into(),
        "Event/System/Execution/@ProcessID".into(),
        data("Payload"),
    ];
    each(ORDERS, &after(&[ORDERED], orders.0), &parts, |values| {
        if let [Known::Number(time), Known::Text(who), process, payload] = values
            && !OWN.contains(&who.as_str())
            && !starts.is_automatic(process.number(), *time)
        {
            for (order, arguments) in invocations(payload.text()) {
                add(*time, &order, &arguments);
            }
        }
    })?;
    used.sort_by_key(|(time, ..)| *time);
    Ok(used)
}

/// Where an event has something of what it says.
fn data(name: &str) -> String {
    format!("Event/EventData/Data[@Name='{name}']")
}

/// The events of some kinds that came after another one.
fn after(kinds: &[u32], number: u64) -> String {
    let kinds: Vec<_> = kinds.iter().map(|kind| format!("EventID={kind}")).collect();
    format!(
        "*[System[({}) and EventRecordID>{number}]]",
        kinds.join(" or ")
    )
}

/// The last event of a log.
fn last(log: &str) -> Result<Mark> {
    mark_of(&Events::open(log, None, EvtQueryReverseDirection)?)
}

/// The first event of a list, or zeros if there is none.
fn mark_of(events: &Events) -> Result<Mark> {
    let context = Events::context(&[
        "Event/System/EventRecordID".into(),
        "Event/System/TimeCreated/@SystemTime".into(),
    ])?;
    let Some(event) = events.next()? else {
        return Ok((0, 0));
    };
    match event.values(&context)?[..] {
        [Known::Number(number), Known::Number(time)] => Ok((number, time)),
        _ => Err("an event does not say its number".into()),
    }
}

fn each(log: &str, query: &str, asked: &[String], mut take: impl FnMut(&[Known])) -> Result<()> {
    let events = Events::open(log, Some(query), EvtQueryForwardDirection)?;
    let context = Events::context(asked)?;
    while let Some(event) = events.next()? {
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

    fn number(&self) -> u64 {
        match self {
            Known::Number(number) => *number,
            _ => 0,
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
                    kind if kind == EvtVarTypeGuid => {
                        Known::Text(native::identifier(&*value.Anonymous.GuidVal))
                    }
                    kind if [EvtVarTypeUInt64, EvtVarTypeHexInt64].contains(&kind) => {
                        Known::Number(value.Anonymous.UInt64Val)
                    }
                    kind if [EvtVarTypeUInt32, EvtVarTypeHexInt32].contains(&kind) => {
                        Known::Number(value.Anonymous.UInt32Val.into())
                    }
                    kind if kind == EvtVarTypeSizeT => {
                        Known::Number(value.Anonymous.SizeTVal as u64)
                    }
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
pub fn bare(program: &str) -> String {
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
    fn only_a_change_that_stops_the_programs_counts() {
        let is_stop =
            |what: &str, how: &str| is_stop(&[what, how].map(|one| Known::Text(one.into())));
        assert!(is_stop(CREATION, "%%8448"));
        assert!(is_stop(CREATION, "%%8448, %%8450"));
        // As when everything is asked to be written, also what fails.
        assert!(!is_stop(CREATION, "%%8451"));
        assert!(!is_stop(CREATION, "%%8449, %%8451"));
        assert!(!is_stop("{0CCE922C-69AE-11D9-BED3-505054503030}", "%%8448"));
    }

    #[test]
    fn it_is_known_that_a_log_no_longer_has_what_it_had() {
        // Anyone can read this one, and every Windows has something in it.
        let log = "Application";
        let (number, time) = last(log).unwrap();
        assert!(is_there(log, (number, time)).unwrap());
        // With another one in its place, as after clearing it, or with none.
        assert!(!is_there(log, (number, time - 1)).unwrap());
        assert!(!is_there(log, (number + 1_000_000, time)).unwrap());
    }

    #[test]
    fn a_program_is_the_same_however_it_is_written() {
        assert_eq!(bare(r"C:\Windows\System32\PING.EXE"), bare("ping"));
        assert_eq!(rest(r#" "C:\a b\ping.exe"  -n 1 "#), "-n 1");
        assert_eq!((rest("ping -n 1"), rest("ping")), ("-n 1", ""));
    }
}
