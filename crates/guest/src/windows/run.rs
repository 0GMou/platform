//! What it is told to run, with the PowerShell that every Windows has.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use guest::PATIENCE;
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER};

use super::native::{Child, Environment, Session, checked, create_folder, random, registry};
use super::system_folder;
use crate::Result;
use crate::agent::{number, text};

const OUTPUT_LIMIT: u64 = 1024 * 1024;
/// Where the policies about PowerShell are, those of the machine and those of each user.
const POLICIES: &str = r"SOFTWARE\Policies\Microsoft\Windows\PowerShell";
/// Without its mark, Windows PowerShell does not read a file as UTF-8.
const MARK: &str = "\u{feff}";
/// As PowerShell does with a command: that of the last program, or whether the last order worked.
const LAST_CODE: &str =
    "if ($?) { exit 0 } elseif ($LASTEXITCODE) { exit $LASTEXITCODE } else { exit 1 }";
/// The system and the administrators can do everything, and whoever enters can read and run.
const RIGHTS: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FRFX;;;AU)";

/// Whether a policy does not let PowerShell run a file that nobody has signed, whatever its parameters say.
/// That of the machine goes before that of the user, if it says something.
fn are_files_forbidden(user: HKEY) -> bool {
    let forbids = |root: HKEY| {
        if registry::number(root, POLICIES, "EnableScripts") == Some(0) {
            return Some(true);
        }
        let policy = registry::text(root, POLICIES, "ExecutionPolicy")?;
        let forbid = ["AllSigned", "Restricted"];
        Some(forbid.iter().any(|name| policy.eq_ignore_ascii_case(name)))
    };
    let found = forbids(registry::MACHINE).or_else(|| forbids(user));
    found.unwrap_or(false)
}

/// Leaves a script in a folder, and gives the order that runs it.
///
/// A file knows where it is and an application control can trust it, so it is read as a text only if files
/// are forbidden. What it writes is read as UTF-8, and what it shows of its progress is not an error. It
/// runs in this scope, because the orders of the modules, as those of the network, only stop with an error
/// if it is said here. One that could not even begin, as with a mistake in how it is written, has no code,
/// and it would seem right.
fn prepare(folder: &Path, content: &[u8], as_text: bool) -> Result<String> {
    let run = |path: &Path| match as_text {
        true => {
            let read = format!("[IO.File]::ReadAllText('{}')", path.display());
            format!(". ([ScriptBlock]::Create({read}))")
        }
        false => format!(". '{}'", path.display()),
    };
    let [first, path] = ["run.ps1", "script.ps1"].map(|name| folder.join(name));
    let content = content.strip_prefix(MARK.as_bytes()).unwrap_or(content);
    fs::write(&path, [MARK.as_bytes(), content].concat())?;
    let before = format!(
        "{MARK}[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; \
         $OutputEncoding = [Console]::OutputEncoding; $ProgressPreference = 'SilentlyContinue'; \
         {}; if (-not ($? -or $LASTEXITCODE)) {{ exit 1 }}; exit $LASTEXITCODE\r\n",
        run(&path)
    );
    fs::write(&first, before)?;
    let shell = system_folder()?.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let order = match as_text {
        true => format!("-Command \"{}\"", run(&first)),
        false => format!("-File \"{}\"", first.display()),
    };
    Ok(format!(
        "\"{}\" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass {order}",
        shell.display()
    ))
}

pub fn command(request: &Value) -> Result<Value> {
    let command = text(request, "command")?;
    script(request, format!("{command}\r\n{LAST_CODE}\r\n").as_bytes())
}

pub fn script(request: &Value, content: &[u8]) -> Result<Value> {
    let root = std::env::var_os("SystemRoot").ok_or("without the folder of the system")?;
    let folder = PathBuf::from(root).join("Temp").join(random()?);
    create_folder(&folder, RIGHTS)?;
    let done = run(request, content, &folder);
    // Something that is still running can have it in use.
    let _ = fs::remove_dir_all(&folder);
    done
}

fn run(request: &Value, content: &[u8], folder: &Path) -> Result<Value> {
    let start = Instant::now();
    let session = match request["user"].as_str() {
        Some(name) => Some(Session::open(name, text(request, "password")?)?),
        None => None,
    };
    let user = session
        .as_ref()
        .map_or(HKEY_CURRENT_USER, Session::registry);
    let command = prepare(folder, content, are_files_forbidden(user))?;
    let mut home = system_folder()?.display().to_string();
    let mut environment = Environment::own();
    if let Some(session) = &session {
        environment = session.environment()?;
        home = environment.get("USERPROFILE").unwrap_or(&home).into();
    }
    for (name, value) in request["environment"].as_object().into_iter().flatten() {
        let value = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_string);
        environment.set(name, &value);
    }
    // Files instead of pipes: a program left in the background does not keep the answer waiting.
    let [input, output, errors] =
        ["input", "output", "errors"].map(|name| inherited(&folder.join(name)));
    let (input, output, errors) = (input?, output?, errors?);
    let files = [&input, &output, &errors].map(AsRawHandle::as_raw_handle);
    // Nobody waits anymore for what it would do.
    if start.elapsed() > PATIENCE {
        return Err("it could not begin in time".into());
    }
    let child = Child::start(session.as_ref(), &command, &home, &environment, Some(files))?;
    let code = child.wait(Duration::from_secs(number(request, "timeout")?))?;
    Ok(json!({ "code": code, "output": read(output)?, "errors": read(errors)? }))
}

fn inherited(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    let file = options.read(true).write(true).create_new(true).open(path)?;
    // SAFETY: the file is open until the call ends.
    checked(unsafe {
        SetHandleInformation(
            file.as_raw_handle(),
            HANDLE_FLAG_INHERIT,
            HANDLE_FLAG_INHERIT,
        )
    })?;
    Ok(file)
}

/// The end of a line is the same one everywhere, as in the files: `$` would not find it otherwise.
fn read(mut file: File) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut content = Vec::new();
    file.take(OUTPUT_LIMIT).read_to_end(&mut content)?;
    Ok(String::from_utf8_lossy(&content).replace("\r\n", "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_ends_in_the_same_way_although_a_policy_forbids_the_files() {
        let folder = std::env::temp_dir().join(random().unwrap());
        fs::create_dir(&folder).unwrap();
        let script = "$name = 'año'\r\nWrite-Output \"$name $env:MARK\"\r\nexit 7\r\n";
        let run = |script: &str, as_text: bool, policy: &str| {
            let command = prepare(&folder, script.as_bytes(), as_text).unwrap();
            // It does the same as the one of the parameters when there is no other.
            let command = command.replace("Bypass", policy);
            let [input, written, errors] =
                [(); 3].map(|()| inherited(&folder.join(random().unwrap())).unwrap());
            let files = [&input, &written, &errors].map(AsRawHandle::as_raw_handle);
            let mut environment = Environment::own();
            environment.set("MARK", "one");
            let home = folder.display().to_string();
            let child = Child::start(None, &command, &home, &environment, Some(files)).unwrap();
            let code = child.wait(Duration::from_secs(60)).unwrap();
            (code, read(written).unwrap())
        };
        let right = (Some(7), "año one\n".to_string());
        assert_eq!(run(script, false, "Bypass"), right);
        assert_ne!(run(script, false, "AllSigned"), right);
        for policy in ["Bypass", "AllSigned", "Restricted"] {
            assert_eq!(run(script, true, policy), right, "{policy}");
        }
        // Also what cannot begin, and what does not say how it ends.
        for (script, code) in [("exit 0\r\nif (", 1), ("cmd /c exit 3", 3), ("[int]'x'", 0)] {
            for as_text in [false, true] {
                assert_eq!(run(script, as_text, "Bypass").0, Some(code), "{script}");
            }
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_line_ends_in_the_same_way_as_in_any_other_system() {
        let path = std::env::temp_dir().join(random().unwrap());
        fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let said = read(File::open(&path).unwrap()).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(said, "one\ntwo\n");
    }
}
