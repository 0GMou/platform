//! Running what the application says, as the administrator or as a user.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Permissions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use guest::{PATIENCE, interpreter};
use serde_json::{Value, json};

use super::facts::User;
use super::{TEMPORARY, checked, scratch, temporary};
use crate::Result;
use crate::agent::{number, text};

pub const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
const OUTPUT_LIMIT: u64 = 1024 * 1024;
/// Times that what a program has started is looked for when it is ended.
const ROUNDS: usize = 100;

pub fn command(request: &Value) -> Result<Value> {
    run(&["/bin/sh", "-c", text(request, "command")?], request)
}

pub fn script(request: &Value, content: &[u8]) -> Result<Value> {
    let folder = temporary()?;
    fs::create_dir(&folder)?;
    let work = || {
        fs::set_permissions(&folder, Permissions::from_mode(0o755))?;
        let path = folder.join("script");
        fs::write(&path, content)?;
        fs::set_permissions(&path, Permissions::from_mode(0o755))?;
        // Its interpreter is called by hand because temporary folders may not allow programs.
        let mut arguments = interpreter(content);
        arguments.push(path.display().to_string());
        run(&arguments, request)
    };
    let done = work();
    let _ = fs::remove_dir_all(&folder);
    done
}

fn run(arguments: &[impl AsRef<str>], request: &Value) -> Result<Value> {
    let start = Instant::now();
    let mut environment: BTreeMap<String, String> = [
        ("PATH", PATH),
        ("LANG", "C.UTF-8"),
        ("HOME", "/root"),
        ("USER", "root"),
        ("LOGNAME", "root"),
    ]
    .map(|(name, value)| (name.into(), value.into()))
    .into();
    let user = match request["user"].as_str().filter(|name| !name.is_empty()) {
        Some(name) => Some(User::find(name)?.ok_or_else(|| format!("without the user {name}"))?),
        None => None,
    };
    let mut identity = None;
    if let Some(user) = user {
        identity = Some((user.uid, user.gid, user.groups()?));
        environment.insert("XDG_RUNTIME_DIR".into(), format!("/run/user/{}", user.uid));
        environment.insert("HOME".into(), user.home);
        environment.insert("USER".into(), user.name.clone());
        environment.insert("LOGNAME".into(), user.name);
    }
    if let Some(folder) = unusual(&temporary()?) {
        environment.insert("TMPDIR".into(), folder);
    }
    for (name, value) in request["environment"].as_object().into_iter().flatten() {
        let value = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_string);
        environment.insert(name.clone(), value);
    }
    let home = Path::new(&environment["HOME"]);
    let folder = if home.is_dir() { home } else { Path::new("/") };
    // Files instead of pipes: a program left in the background does not keep the answer waiting.
    let (output, errors) = (scratch()?, scratch()?);
    let mut command = Command::new(arguments[0].as_ref());
    command
        .args(arguments[1..].iter().map(AsRef::as_ref))
        .env_clear()
        .envs(&environment)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(errors.try_clone()?);
    // SAFETY: it only calls the system, and uses what was already there before dividing the process.
    unsafe {
        command.pre_exec(move || {
            checked(libc::setsid())?;
            if let Some((uid, gid, groups)) = &identity {
                checked(libc::setgroups(groups.len() as _, groups.as_ptr()))?;
                checked(libc::setgid(*gid))?;
                checked(libc::setuid(*uid))?;
            }
            Ok(())
        });
    }
    // Nobody waits anymore for what it would do.
    if start.elapsed() > PATIENCE {
        return Err("it could not begin in time".into());
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{}: {error}", arguments[0].as_ref()))?;
    let process = child.id() as i32;
    let (sender, ended) = mpsc::channel();
    thread::spawn(move || sender.send(child.wait()));
    let limit = Duration::from_secs(number(request, "timeout")?);
    let code = match ended.recv_timeout(limit) {
        Ok(status) => {
            let status = status?;
            // As any shell says it, which is what the learner sees.
            let ended_by = || 128 + status.signal().unwrap_or_default();
            Some(status.code().unwrap_or_else(ended_by))
        }
        Err(_) => {
            end_with_all(process);
            ended.recv()??;
            None
        }
    };
    Ok(json!({ "code": code, "output": read(output)?, "errors": read(errors)? }))
}

/// The folder of what is temporary, if there is no room in the usual one. What a program starts would not know
/// it: some shells write there what an order reads.
fn unusual(place: &Path) -> Option<String> {
    let folder = place
        .parent()
        .filter(|folder| *folder != Path::new(TEMPORARY[0]))?;
    Some(folder.display().to_string())
}

/// Ends a program and everything that hangs from it, also what has a group or a session of its own. What
/// hangs from the system, as a service does, was left apart on purpose.
pub fn end_with_all(program: i32) {
    // SAFETY: it only sends a signal.
    let send = |process: i32, signal| unsafe { libc::kill(process, signal) };
    let mut family = BTreeSet::new();
    let mut found = vec![program];
    // What is stopped cannot start anything more meanwhile. Something that never ends to start others
    // does not keep this going on for ever.
    for _ in 0..ROUNDS {
        if found.is_empty() {
            break;
        }
        for process in found {
            send(process, libc::SIGSTOP);
            family.insert(process);
        }
        found = relatives(&family);
    }
    for process in family {
        send(process, libc::SIGKILL);
    }
}

/// The processes that some others have started, or that are in a group or a session of theirs.
fn relatives(family: &BTreeSet<i32>) -> Vec<i32> {
    let all = fs::read_dir("/proc").into_iter().flatten().flatten();
    let ids = all.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
    let is_relative = |id: &i32| {
        let about = fs::read_to_string(format!("/proc/{id}/stat")).unwrap_or_default();
        // Its name can have anything. After it go its state, who started it, its group and its session.
        let about = about.rsplit(')').next().unwrap_or_default();
        let mut related = about.split_whitespace().skip(1).take(3);
        !family.contains(id) && related.any(|id| id.parse().is_ok_and(|id| family.contains(&id)))
    };
    ids.filter(is_relative).collect()
}

fn read(mut file: File) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut content = Vec::new();
    file.take(OUTPUT_LIMIT).read_to_end(&mut content)?;
    Ok(String::from_utf8_lossy(&content).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_ended_by_a_signal_gives_the_same_code_as_in_a_shell() {
        let code = |command: &str| {
            let environment = json!({ "HOME": "/" });
            let request = json!({ "command": command, "timeout": 20, "environment": environment });
            super::command(&request).unwrap()["code"].clone()
        };
        assert_eq!(code("kill -TERM $$"), 143);
        assert_eq!(code("kill -KILL $$"), 137);
        assert_eq!(code("exit 3"), 3);
    }

    #[test]
    fn a_program_is_told_where_there_is_room() {
        assert_eq!(unusual(Path::new("/tmp/lab-1")), None);
        assert_eq!(
            unusual(Path::new("/dev/shm/lab-1")).as_deref(),
            Some("/dev/shm")
        );
        let environment = json!({ "HOME": "/" });
        let command = "echo \"$TMPDIR\"";
        let request = json!({ "command": command, "timeout": 20, "environment": environment });
        let usual = super::command(&request).unwrap()["output"].clone();
        assert_eq!(usual, "\n");
    }

    #[test]
    fn nothing_that_a_program_has_started_outlives_its_time() {
        let command = "setsid sleep 98761 & timeout 98762 sleep 98763";
        let request = json!({ "command": command, "timeout": 1, "environment": { "HOME": "/" } });
        assert_eq!(super::command(&request).unwrap()["code"], Value::Null);
        let lives = || {
            let all = fs::read_dir("/proc").unwrap().flatten();
            let orders = all.filter_map(|entry| fs::read(entry.path().join("cmdline")).ok());
            let mut orders = orders.filter(|order| order.starts_with(b"sleep\09876"));
            orders.next().is_some()
        };
        // They take a moment to go away.
        let start = Instant::now();
        while lives() && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!lives());
    }
}
