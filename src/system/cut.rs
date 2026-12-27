//! Leaves this computer without internet. Only an administrator can, so another process of the
//! application does it, after Windows asks the learner. That process can do nothing else, and
//! Windows itself deletes its rules when it ends, however that happens.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::{Duration, Instant};
use std::{io, mem, ptr, thread};

use codes::hexadecimal;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FWP_ACTION_BLOCK, FWP_ACTION_PERMIT, FWP_CONDITION_FLAG_IS_LOOPBACK, FWP_CONDITION_VALUE0,
    FWP_CONDITION_VALUE0_0, FWP_MATCH_EQUAL, FWP_MATCH_FLAGS_ALL_SET, FWP_UINT8, FWP_UINT16,
    FWP_UINT32, FWPM_CONDITION_FLAGS, FWPM_CONDITION_IP_PROTOCOL, FWPM_CONDITION_IP_REMOTE_PORT,
    FWPM_FILTER_CONDITION0, FWPM_FILTER0, FWPM_LAYER_ALE_AUTH_CONNECT_V4,
    FWPM_LAYER_ALE_AUTH_CONNECT_V6, FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4,
    FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6, FWPM_LAYER_IPFORWARD_V4, FWPM_LAYER_IPFORWARD_V6,
    FWPM_SESSION_FLAG_DYNAMIC, FWPM_SESSION0, FWPM_SUBLAYER0, FwpmEngineOpen0, FwpmFilterAdd0,
    FwpmSubLayerAdd0, FwpmTransactionBegin0, FwpmTransactionCommit0,
};
use windows_sys::Win32::System::Rpc::RPC_C_AUTHN_WINNT;
use windows_sys::core::GUID;

use super::{Cut, administrator};
use crate::embedded::BRAND;
use crate::error::{Code, Error, Result};
use crate::paths::{digest, random_bytes};

/// Option with which the application starts the process that cuts. It is not for people.
pub const OPTION: &str = "--cut-internet";
/// What that process says when there is no internet anymore.
const DONE: &[u8] = b"cut";
/// Time for that process to start and do it, once the learner has accepted.
const PATIENCE: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(50);
/// Time to say who it is. It connects when it has already done everything.
const GREETING: Duration = Duration::from_secs(2);

/// Its own place among the rules of Windows. Another brand of the application has a different one.
fn own_place() -> GUID {
    let own = digest(format!("{} cut", BRAND["identifier"]).as_bytes());
    GUID::from_u128(u128::from_str_radix(&own[..32], 16).unwrap_or_default())
}

/// Internet is cut while this connection with the process is open.
struct Helper(TcpStream);

impl Cut for Helper {
    fn is_on(&self) -> bool {
        // It never says anything else. If there is something to read, it is that it has ended.
        let read = self.0.peek(&mut [0]);
        read.is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock)
    }
}

/// Asks the learner, and returns once internet is cut.
pub fn ask() -> Result<Box<dyn Cut>> {
    with(|port, secret| administrator::start(&format!("{OPTION} {port} {secret}")).map(drop))
}

/// The same with another way to start the process, which gets a port and a secret.
pub fn with(start: impl FnOnce(u16, &str) -> io::Result<()>) -> Result<Box<dyn Cut>> {
    let refuse = |error: io::Error| Error::new(Code::NoCut, error);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let secret = hexadecimal(&random_bytes::<32>());
    start(listener.local_addr()?.port(), &secret).map_err(refuse)?;
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        match listener.accept() {
            Ok((stream, _)) => {
                // Any other program could also connect.
                if let Ok(helper) = greet(stream, &secret) {
                    return Ok(Box::new(helper));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(PAUSE),
            Err(error) => return Err(refuse(error)),
        }
    }
    Err(refuse(io::ErrorKind::TimedOut.into()))
}

fn greet(mut stream: TcpStream, secret: &str) -> io::Result<Helper> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(GREETING))?;
    let mut said = vec![0; secret.len() + DONE.len()];
    stream.read_exact(&mut said)?;
    if said != [secret.as_bytes(), DONE].concat() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    stream.set_nonblocking(true)?;
    Ok(Helper(stream))
}

/// What the other process does: it cuts internet and waits until the application ends or no longer
/// wants it.
pub fn serve(port: u16, secret: &str) -> io::Result<()> {
    let _rules = block()?;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    stream.write_all(secret.as_bytes())?;
    stream.write_all(DONE)?;
    let _ = stream.read(&mut [0]);
    Ok(())
}

/// The rules exist while this process does.
struct Rules;

/// Blocks everything that goes out of this computer, comes in, or goes through it, such as what the
/// machines of other programs send. Programs of this computer can still talk to each other, and the
/// address that the router gave stays.
fn block() -> io::Result<Rules> {
    let check = |code: u32| match code {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    };
    // SAFETY: every pointer is to a local value that lives until the call ends, and zero is a valid
    // value for all that is not filled in.
    unsafe {
        let mut name: Vec<u16> = "Mock exam\0".encode_utf16().collect();
        let mut session: FWPM_SESSION0 = mem::zeroed();
        session.displayData.name = name.as_mut_ptr();
        session.flags = FWPM_SESSION_FLAG_DYNAMIC;
        let mut engine: HANDLE = ptr::null_mut();
        check(FwpmEngineOpen0(
            ptr::null(),
            RPC_C_AUTHN_WINNT,
            ptr::null(),
            &session,
            &mut engine,
        ))?;
        check(FwpmTransactionBegin0(engine, 0))?;
        let mut place: FWPM_SUBLAYER0 = mem::zeroed();
        place.subLayerKey = own_place();
        place.displayData.name = name.as_mut_ptr();
        place.weight = u16::MAX;
        check(FwpmSubLayerAdd0(engine, &place, ptr::null_mut()))?;

        let mut add = |layer, action, weight, conditions: &mut [FWPM_FILTER_CONDITION0]| {
            let mut filter: FWPM_FILTER0 = mem::zeroed();
            filter.displayData.name = name.as_mut_ptr();
            filter.layerKey = layer;
            filter.subLayerKey = own_place();
            filter.weight.r#type = FWP_UINT8;
            filter.weight.Anonymous.uint8 = weight;
            filter.numFilterConditions = conditions.len() as u32;
            filter.filterCondition = conditions.as_mut_ptr();
            filter.action.r#type = action;
            check(FwpmFilterAdd0(
                engine,
                &filter,
                ptr::null_mut(),
                ptr::null_mut(),
            ))
        };
        for (layer, server) in [
            (FWPM_LAYER_ALE_AUTH_CONNECT_V4, DHCP),
            (FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, DHCP),
            (FWPM_LAYER_ALE_AUTH_CONNECT_V6, DHCP_V6),
            (FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6, DHCP_V6),
        ] {
            add(layer, FWP_ACTION_BLOCK, 0, &mut [])?;
            add(layer, FWP_ACTION_PERMIT, 1, &mut [is_local()])?;
            add(layer, FWP_ACTION_PERMIT, 1, &mut is_address(server))?;
        }
        for layer in [FWPM_LAYER_IPFORWARD_V4, FWPM_LAYER_IPFORWARD_V6] {
            add(layer, FWP_ACTION_BLOCK, 0, &mut [])?;
        }
        check(FwpmTransactionCommit0(engine))?;
    }
    Ok(Rules)
}

/// Ports of the servers that give the addresses.
const DHCP: u16 = 67;
const DHCP_V6: u16 = 547;
const UDP: u8 = 17;

fn is_local() -> FWPM_FILTER_CONDITION0 {
    FWPM_FILTER_CONDITION0 {
        fieldKey: FWPM_CONDITION_FLAGS,
        matchType: FWP_MATCH_FLAGS_ALL_SET,
        conditionValue: FWP_CONDITION_VALUE0 {
            r#type: FWP_UINT32,
            Anonymous: FWP_CONDITION_VALUE0_0 {
                uint32: FWP_CONDITION_FLAG_IS_LOOPBACK,
            },
        },
    }
}

fn is_address(server: u16) -> [FWPM_FILTER_CONDITION0; 2] {
    [
        FWPM_FILTER_CONDITION0 {
            fieldKey: FWPM_CONDITION_IP_PROTOCOL,
            matchType: FWP_MATCH_EQUAL,
            conditionValue: FWP_CONDITION_VALUE0 {
                r#type: FWP_UINT8,
                Anonymous: FWP_CONDITION_VALUE0_0 { uint8: UDP },
            },
        },
        FWPM_FILTER_CONDITION0 {
            fieldKey: FWPM_CONDITION_IP_REMOTE_PORT,
            matchType: FWP_MATCH_EQUAL,
            conditionValue: FWP_CONDITION_VALUE0 {
                r#type: FWP_UINT16,
                Anonymous: FWP_CONDITION_VALUE0_0 { uint16: server },
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_connects_and_says_nothing_does_not_prevent_it() {
        let mut others = Vec::new();
        let cut = with(|port, secret| {
            let connect = || TcpStream::connect((Ipv4Addr::LOCALHOST, port));
            others.push(connect()?);
            let mut wrong = connect()?;
            wrong.write_all(&[b'0'; 128])?;
            let mut own = connect()?;
            own.write_all(secret.as_bytes())?;
            own.write_all(DONE)?;
            others.extend([wrong, own]);
            Ok(())
        });
        assert!(cut.unwrap().is_on());
    }
}
