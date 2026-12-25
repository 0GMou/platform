//! The firmware with which the machines start. It is UEFI, as in the other environments, and each
//! distribution says where it leaves it in some descriptions that QEMU defines.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use standard::certification::{list, strings};

const DESCRIPTIONS: &str = "/usr/share/qemu/firmware";
/// What the machines do not have, or do not need.
const UNWANTED: [&str; 4] = ["requires-smm", "enrolled-keys", "amd-sev", "intel-tdx"];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct File {
    pub path: PathBuf,
    pub format: String,
}

/// The program, which all the machines share, and what each one keeps of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Firmware {
    pub code: File,
    pub settings: File,
}

pub fn find() -> Option<Firmware> {
    find_in(Path::new(DESCRIPTIONS))
}

fn find_in(folder: &Path) -> Option<Firmware> {
    let mut files: Vec<_> = fs::read_dir(folder).ok()?.flatten().collect();
    // Their names say which one goes first.
    files.sort_by_key(|file| file.file_name());
    files.iter().find_map(|file| {
        let description = serde_json::from_slice(&fs::read(file.path()).ok()?).ok()?;
        let firmware = read(&description)?;
        let exists = firmware.code.path.is_file() && firmware.settings.path.is_file();
        exists.then_some(firmware)
    })
}

fn read(description: &Value) -> Option<Firmware> {
    let mapping = &description["mapping"];
    let mut targets = list(&description["targets"]).iter();
    let has_target = targets.any(|target| {
        target["architecture"] == "x86_64"
            && strings(&target["machines"]).any(|machine| machine.starts_with("pc-q35"))
    });
    let is_unwanted = strings(&description["features"])
        .any(|own| UNWANTED.iter().any(|one| own.starts_with(one)));
    let is_uefi = strings(&description["interface-types"]).any(|kind| kind == "uefi");
    let is_split = mapping["mode"].is_null() || mapping["mode"] == "split";
    if !has_target || is_unwanted || !is_uefi || mapping["device"] != "flash" || !is_split {
        return None;
    }
    let file = |part: &Value| {
        let text = |name: &str| part[name].as_str().map(str::to_string);
        Some(File {
            path: text("filename")?.into(),
            format: text("format")?,
        })
    };
    Some(Firmware {
        code: file(&mapping["executable"])?,
        settings: file(&mapping["nvram-template"])?,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_plain_uefi_is_used() {
        let part = |name: &str| json!({ "filename": format!("/{name}.fd"), "format": "raw" });
        let plain = json!({
            "interface-types": ["uefi"],
            "mapping": { "device": "flash", "executable": part("code"), "nvram-template": part("vars") },
            "targets": [{ "architecture": "x86_64", "machines": ["pc-i440fx-*", "pc-q35-*"] }],
            "features": ["acpi-s3", "verbose-dynamic"],
        });
        let found = read(&plain).unwrap();
        assert_eq!(found.code.path, Path::new("/code.fd"));
        assert_eq!(found.settings.path, Path::new("/vars.fd"));
        for (pointer, value) in [
            ("/interface-types", json!(["bios"])),
            ("/mapping/device", json!("memory")),
            ("/mapping/nvram-template", Value::Null),
            ("/targets/0/architecture", json!("aarch64")),
            ("/features", json!(["secure-boot", "requires-smm"])),
            ("/features", json!(["amd-sev-es"])),
        ] {
            let mut other = plain.clone();
            *other.pointer_mut(pointer).unwrap() = value;
            assert_eq!(read(&other), None, "{pointer}");
        }
    }
}
