//! What it is told to run, with the PowerShell that every Windows has.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use guest::PATIENCE;
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

use super::native::{Child, Environment, Session, checked, create_folder, random};
use super::system_folder;
use crate::Result;
use crate::agent::{number, text};

const OUTPUT_LIMIT: u64 = 1024 * 1024;
/// Without its mark, Windows PowerShell does not read a file as UTF-8.
const MARK: &str = "\u{feff}";
/// As PowerShell does with a command: that of the last program, or whether the last order worked.
const LAST_CODE: &str =
    "if ($?) { exit 0 } elseif ($LASTEXITCODE) { exit $LASTEXITCODE } else { exit 1 }";
/// The system and the administrators can do everything, and whoever enters can read and run.
const RIGHTS: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FRFX;;;AU)";

/// What the scripts write is read as UTF-8, and what they show of their progress is not an error. They run
/// in this scope, because the orders of the modules, as those of the network, only stop with an error if it
/// is said here.
fn before(path: &Path) -> String {
    let path = path.display();
    format!(
        "{MARK}[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; \
         $OutputEncoding = [Console]::OutputEncoding; $ProgressPreference = 'SilentlyContinue'; \
         . '{path}'; exit $LASTEXITCODE\r\n"
    )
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
    let path = folder.join("script.ps1");
    let content = content.strip_prefix(MARK.as_bytes()).unwrap_or(content);
    fs::write(&path, [MARK.as_bytes(), content].concat())?;
    let first = folder.join("run.ps1");
    fs::write(&first, before(&path))?;
    let shell = system_folder()?.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let command = format!(
        "\"{}\" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\"",
        shell.display(),
        first.display()
    );
    let session = match request["user"].as_str() {
        Some(name) => Some(Session::open(name, text(request, "password")?)?),
        None => None,
    };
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
    fn a_line_ends_in_the_same_way_as_in_any_other_system() {
        let path = std::env::temp_dir().join(random().unwrap());
        fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let said = read(File::open(&path).unwrap()).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(said, "one\ntwo\n");
    }
}
