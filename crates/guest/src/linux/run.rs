//! Running what the application says, as the administrator or as a user.

use std::collections::BTreeMap;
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
use super::{checked, scratch, temporary};
use crate::Result;
use crate::agent::{number, text};

pub const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
const OUTPUT_LIMIT: u64 = 1024 * 1024;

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
            // SAFETY: it only sends a signal to the group that was made for it.
            unsafe { libc::killpg(process, libc::SIGKILL) };
            ended.recv()??;
            None
        }
    };
    Ok(json!({ "code": code, "output": read(output)?, "errors": read(errors)? }))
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
}
