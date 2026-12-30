//! What there is in the machine.

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::net::{IpAddr, TcpStream};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::Duration;

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST;
use windows_sys::Win32::Globalization::CP_ACP;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, TCP_TABLE_OWNER_PID_LISTENER, UDP_TABLE_OWNER_PID,
};
use windows_sys::Win32::NetworkManagement::NetManagement::{
    LG_INCLUDE_INDIRECT, MAX_PREFERRED_LENGTH, NERR_UserNotFound, NetApiBufferFree,
    NetGroupGetInfo, NetLocalGroupGetInfo, NetUserGetGroups, NetUserGetInfo, NetUserGetLocalGroups,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
    SC_STATUS_PROCESS_INFO, SERVICE_AUTO_START, SERVICE_DEMAND_START, SERVICE_QUERY_STATUS,
    SERVICE_RUNNING, SERVICE_STATUS_PROCESS,
};

use super::native::{self, checked, registry, right, wide};
use super::tool;
use crate::Result;
use crate::agent::{number, text};

const FILE_LIMIT: u64 = 8 * 1024 * 1024;
/// Whoever tries to reach something waits this long.
const PATIENCE: Duration = Duration::from_secs(3);

pub fn write(request: &Value, content: &[u8]) -> Result<Value> {
    let place = expanded(text(request, "path")?)?;
    let path = Path::new(&place);
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    fs::write(path, content)?;
    if let Some(owner) = request["owner"].as_str().filter(|owner| !owner.is_empty()) {
        // Here the owner of a file cannot write in it just because of that.
        let everything = format!("{owner}:F");
        for right in [["/setowner", owner], ["/grant", &everything]] {
            tool("icacls.exe", &[&[place.as_str()], &right[..]].concat())?;
        }
    }
    Ok(json!({}))
}

/// With the values of the machine in the place of their names.
fn expanded(path: &str) -> Result<String> {
    let mut place = vec![0; 32 * 1024];
    // SAFETY: the texts live until the call ends, and the size is the one of the place.
    let size = unsafe {
        ExpandEnvironmentStringsW(wide(path).as_ptr(), place.as_mut_ptr(), place.len() as u32)
    };
    match size as usize {
        0 => Err(io::Error::last_os_error().into()),
        size => Ok(String::from_utf16_lossy(
            &place[..size.min(place.len()) - 1],
        )),
    }
}

pub fn file(request: &Value) -> Result<Value> {
    let path = expanded(text(request, "path")?)?;
    let path = Path::new(&path);
    let about = match path.symlink_metadata() {
        Ok(about) => about,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(json!({ "exists": false })),
        Err(error) => return Err(error.into()),
    };
    let is_folder = path.is_dir();
    let kind = if is_folder { "directory" } else { "file" };
    let mut facts = json!({ "exists": true, "type": kind });
    let is_special = about.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    // It can also be another thing, such as a file that is in the cloud.
    if is_special && let Ok(target) = fs::read_link(path) {
        facts["type"] = json!("link");
        facts["target"] = json!(target.to_string_lossy());
    }
    if request["content"] == true && path.is_file() {
        let mut content = Vec::new();
        File::open(path)?
            .take(FILE_LIMIT)
            .read_to_end(&mut content)?;
        facts["content"] = json!(read(&content, CP_ACP)?.replace("\r\n", "\n"));
    }
    Ok(facts)
}

/// A text, in the way that its first bytes say. Without them it is UTF-8, or of the code page of the
/// system, with which PowerShell and many other programs of Windows write if they are not told.
fn read(content: &[u8], page: u32) -> io::Result<String> {
    let wide = |content: &[u8], number: fn([u8; 2]) -> u16| {
        let letters = content.as_chunks().0.iter().map(|pair| number(*pair));
        String::from_utf16_lossy(&letters.collect::<Vec<_>>())
    };
    // The last letter of a long one can be cut.
    let is_cut = content.len() as u64 == FILE_LIMIT;
    Ok(match content {
        [0xff, 0xfe, content @ ..] => wide(content, u16::from_le_bytes),
        [0xfe, 0xff, content @ ..] => wide(content, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, content @ ..] => String::from_utf8_lossy(content).into(),
        content => match str::from_utf8(content) {
            Err(error) if !is_cut || error.error_len().is_some() => native::paged(content, page)?,
            _ => String::from_utf8_lossy(content).into(),
        },
    })
}

/// The names of a list that Windows makes, which has nothing else.
fn names(ask: impl Fn(*mut *mut u8, *mut u32) -> u32) -> Result<Vec<String>> {
    let (mut list, mut count) = (null_mut(), 0);
    right(ask(&raw mut list, &raw mut count))?;
    // SAFETY: there are as many texts as it says, and the list is released after reading them.
    unsafe {
        let places = list.cast::<*const u16>();
        let names = (0..count as usize).map(|place| native::read(*places.add(place)));
        let names = names.collect();
        NetApiBufferFree(list.cast());
        Ok(names)
    }
}

/// Whether Windows knows something. What it says about it is not needed.
fn is_known(ask: impl Fn(*mut *mut u8) -> u32) -> u32 {
    let mut about = null_mut();
    let code = ask(&raw mut about);
    if !about.is_null() {
        // SAFETY: Windows has just made it.
        unsafe { NetApiBufferFree(about.cast::<c_void>()) };
    }
    code
}

/// In a controller these are the users and the groups of its domain.
pub fn user(request: &Value) -> Result<Value> {
    let name = wide(text(request, "name")?);
    let name = name.as_ptr();
    // SAFETY: the name lives until the end, and the places are those that the functions give.
    unsafe {
        match is_known(|about| NetUserGetInfo(null(), name, 0, about)) {
            #[allow(non_upper_case_globals)]
            NERR_UserNotFound => return Ok(json!({ "exists": false })),
            code => right(code)?,
        }
        let mut total = 0;
        let total = &raw mut total;
        let all = MAX_PREFERRED_LENGTH;
        let flags = LG_INCLUDE_INDIRECT;
        let mut groups = names(|list, count| {
            NetUserGetLocalGroups(null(), name, 0, flags, list, all, count, total)
        })?;
        groups.extend(names(|list, count| {
            NetUserGetGroups(null(), name, 0, list, all, count, total)
        })?);
        // Outside a domain, every user has this one, which is not a group of the machine.
        groups.retain(|group| group != "None");
        let mut own: Vec<String> = Vec::new();
        for group in groups {
            if !own.contains(&group) {
                own.push(group);
            }
        }
        Ok(json!({ "exists": true, "groups": own }))
    }
}

pub fn group(request: &Value) -> Result<Value> {
    let name = wide(text(request, "name")?);
    let name = name.as_ptr();
    // SAFETY: the name lives until the calls end.
    let exists = unsafe {
        is_known(|about| NetLocalGroupGetInfo(null(), name, 0, about)) == 0
            || is_known(|about| NetGroupGetInfo(null(), name, 0, about)) == 0
    };
    Ok(json!({ "exists": exists }))
}

/// How a service is, and which process it has.
pub fn status(name: &str) -> io::Result<SERVICE_STATUS_PROCESS> {
    let mut status = SERVICE_STATUS_PROCESS::default();
    // SAFETY: the texts and the status live until the calls end, and what is opened is closed once.
    unsafe {
        let services = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        checked((!services.is_null()).into())?;
        let service = OpenServiceW(services, wide(name).as_ptr(), SERVICE_QUERY_STATUS);
        let asked = match service.is_null() {
            true => Err(io::Error::last_os_error()),
            false => checked(QueryServiceStatusEx(
                service,
                SC_STATUS_PROCESS_INFO,
                (&raw mut status).cast(),
                size_of_val(&status) as u32,
                &mut 0,
            )),
        };
        if !service.is_null() {
            CloseServiceHandle(service);
        }
        CloseServiceHandle(services);
        asked?;
    }
    Ok(status)
}

pub fn service(request: &Value) -> Result<Value> {
    let name = text(request, "name")?;
    let status = match status(name) {
        Err(error) if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST as i32) => {
            return Ok(json!({ "running": "inactive", "enabled": "not-found" }));
        }
        status => status?,
    };
    let is_running = status.dwCurrentState == SERVICE_RUNNING;
    let start = registry::number(
        registry::MACHINE,
        &format!(r"SYSTEM\CurrentControlSet\Services\{name}"),
        "Start",
    );
    let enabled = match start {
        Some(start) if start <= SERVICE_AUTO_START => "enabled",
        Some(SERVICE_DEMAND_START) => "manual",
        _ => "disabled",
    };
    Ok(json!({
        "running": if is_running { "active" } else { "inactive" },
        "enabled": enabled,
    }))
}

/// The ports of a list of Windows, whose rows have this many numbers, with the one of the port in this place.
fn ports(row: usize, place: usize, ask: impl Fn(*mut c_void, *mut u32) -> u32) -> Result<Vec<u16>> {
    let mut size = 0;
    ask(null_mut(), &raw mut size);
    loop {
        // With room for those that appear meanwhile.
        size += 1024;
        let mut list = vec![0_u32; size as usize / 4];
        size = size_of_val(&list[..]) as u32;
        let room = size;
        match ask(list.as_mut_ptr().cast(), &raw mut size) {
            0 => {
                let rows = list[1..].chunks_exact(row).take(list[0] as usize);
                return Ok(rows.map(|row| u16::from_be(row[place] as u16)).collect());
            }
            _ if size > room => {}
            code => right(code)?,
        }
    }
}

pub fn port(request: &Value) -> Result<Value> {
    let port = number(request, "port")?;
    let families = [u32::from(AF_INET), u32::from(AF_INET6)];
    // SAFETY: the list has the size that is given with it.
    let known = unsafe {
        let tcp = |family| {
            move |list, size| {
                GetExtendedTcpTable(list, size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0)
            }
        };
        let udp = |family| {
            move |list, size| GetExtendedUdpTable(list, size, 0, family, UDP_TABLE_OWNER_PID, 0)
        };
        match text(request, "protocol")? {
            "udp" => [
                ports(3, 1, udp(families[0]))?,
                ports(7, 5, udp(families[1]))?,
            ],
            _ => [
                ports(6, 2, tcp(families[0]))?,
                ports(14, 5, tcp(families[1]))?,
            ],
        }
    };
    let is_open = known
        .concat()
        .into_iter()
        .any(|open| u64::from(open) == port);
    Ok(json!({ "open": is_open }))
}

/// Refused, without a way to it or without an answer: for whoever tries, it is closed.
pub fn reach(request: &Value) -> Result<Value> {
    let place: IpAddr = text(request, "address")?.parse()?;
    let port = number(request, "port")?.try_into()?;
    let is_open = TcpStream::connect_timeout(&(place, port).into(), PATIENCE).is_ok();
    Ok(json!({ "open": is_open }))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn a_text_is_read_as_its_first_bytes_say() {
        for content in [
            &b"\xc3\xb1"[..],
            b"\xef\xbb\xbf\xc3\xb1",
            b"\xff\xfe\xf1\0",
            b"\xfe\xff\0\xf1",
        ] {
            assert_eq!(read(content, 1252).unwrap(), "\u{f1}");
        }
        for (content, text) in [
            (&b"caf\xe9 con a\xf1os"[..], "caf\u{e9} con a\u{f1}os"),
            (b"caf\xe9", "caf\u{e9}"),
            (b"", ""),
        ] {
            assert_eq!(read(content, 1252).unwrap(), text);
        }
        assert_eq!(read(b"\xe9", 1251).unwrap(), "\u{439}");
    }

    #[test]
    fn a_file_is_of_the_owner_that_is_asked_for() {
        let path = std::env::temp_dir().join(native::random().unwrap());
        let owner = std::env::var("USERNAME").unwrap();
        let mut request = json!({ "path": path, "owner": owner });
        write(&request, b"one").unwrap();
        let rights = Command::new("icacls").arg(&path).output().unwrap().stdout;
        request["owner"] = json!("nobody-has-this-name");
        let refused = write(&request, b"one").is_err();
        fs::remove_file(&path).unwrap();
        // The rights that it has from its folder are said in another way.
        let rights = String::from_utf8_lossy(&rights).to_lowercase();
        let own = format!("{}:(f)", owner.to_lowercase());
        assert!(rights.contains(&own), "{rights}");
        assert!(refused);
    }

    #[test]
    fn a_file_is_written_where_a_variable_of_the_machine_says() {
        let name = native::random().unwrap();
        let path = std::env::temp_dir().join(&name);
        write(&json!({ "path": format!("%TEMP%\\{name}") }), b"one").unwrap();
        let content = fs::read(&path);
        let _ = fs::remove_file(&path);
        assert_eq!(content.unwrap(), b"one");
    }

    #[test]
    fn a_long_text_does_not_change_because_its_last_letter_is_cut() {
        let mut content = "\u{f1}".repeat(FILE_LIMIT as usize / 2).into_bytes();
        content.insert(0, b'a');
        content.truncate(FILE_LIMIT as usize);
        assert!(read(&content, 1252).unwrap().starts_with("a\u{f1}\u{f1}"));
    }
}
