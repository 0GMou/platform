//! The pieces of a machine, as the server writes them.

use serde_json::Value;

use super::server::name;

/// How the server is told what every machine has, and what makes this one different.
pub(super) struct Hardware<'a> {
    pub(super) name: &'a str,
    pub(super) is_windows: bool,
    pub(super) has_bios: bool,
    /// Whether it can have machines inside.
    pub(super) is_nested: bool,
    pub(super) processors: u64,
    pub(super) memory_mib: u64,
    pub(super) memory_limit_mib: u64,
}

impl Hardware<'_> {
    /// Windows only has drivers for what any computer could have.
    pub(super) fn fields(&self) -> Vec<(String, String)> {
        let storage = name();
        let (system, balloon) = match self.is_windows {
            true => ("win11", 0),
            false => ("l26", self.memory_mib),
        };
        // In a domain, Windows would protect its keys with a hypervisor of its own, and its start does not
        // end inside another machine. The servers before 9.1 do not have this name.
        let processor = match self.is_windows && !self.is_nested {
            true => "host,flags=-nested-virt",
            false => "host",
        };
        let mut fields = vec![
            ("name", self.name.to_string()),
            ("pool", storage.into()),
            ("ostype", system.into()),
            ("machine", "q35".into()),
            ("cpu", processor.into()),
            ("cores", self.processors.to_string()),
            ("memory", self.memory_limit_mib.to_string()),
            ("balloon", balloon.to_string()),
            // The application decides the memory of each machine, and not the server.
            ("shares", "0".into()),
            ("scsihw", "virtio-scsi-pci".into()),
            ("serial0", "socket".into()),
            ("vmstatestorage", storage.into()),
        ];
        if self.has_bios {
            fields.push(("bios", "seabios".into()));
        } else {
            let settings = format!("{storage}:1,format=qcow2,efitype=4m,pre-enrolled-keys=0");
            fields.extend([("bios", "ovmf".into()), ("efidisk0", settings)]);
        }
        let fields = fields.into_iter();
        fields
            .map(|(name, value)| (name.to_string(), value))
            .collect()
    }
}

/// Where the disks of a machine are. The first one has its system.
pub(super) fn bus(is_windows: bool) -> &'static str {
    match is_windows {
        true => "sata",
        false => "scsi",
    }
}

/// The disk of the system of a machine, by the name that it has in its settings.
pub(super) fn system_disk(settings: &Value) -> Option<(&'static str, &str)> {
    let mut disks = ["sata0", "scsi0"].into_iter();
    disks.find_map(|disk| Some((disk, settings[disk].as_str()?)))
}

pub(super) fn borrowed(fields: &[(String, String)]) -> Vec<(&str, &str)> {
    let fields = fields.iter();
    fields
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// The disc of the learner, while a system is installed.
pub(super) fn installer_disc(machine: &str) -> String {
    format!("{machine}-disc.iso")
}

/// The address of a machine in the network that goes to the internet, which has room for all.
pub(super) fn outside(hardware: &str) -> [u8; 4] {
    let part = |at: usize| u8::from_str_radix(hardware.get(at..at + 2).unwrap_or("1"), 16);
    let (high, low) = (part(8).unwrap_or(1), part(10).unwrap_or(1));
    // The first ones are of the server, and the last one is for all of them.
    [172, 29, high.clamp(1, 254), low]
}

/// Whether a processor with these instructions has a level, by one of those that each one adds.
pub(super) fn reaches(flags: &str, level: &str) -> bool {
    let wanted = match level {
        "x86-64-v2" => "sse4_2",
        "x86-64-v3" => "avx2",
        "x86-64-v4" => "avx512vl",
        _ => return true,
    };
    // A server that does not say it is not refused.
    flags.is_empty() || flags.split_whitespace().any(|flag| flag == wanted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_addresses_to_go_out_are_never_those_of_the_server() {
        assert_eq!(outside("02AABBCCDDEE"), [172, 29, 0xdd, 0xee]);
        assert_eq!(outside("02AABBCC0001"), [172, 29, 1, 1]);
        assert_eq!(outside("02AABBCCFFFF"), [172, 29, 254, 255]);
    }

    #[test]
    fn windows_only_has_what_it_knows() {
        let machine = |is_windows| Hardware {
            name: "one",
            is_windows,
            has_bios: !is_windows,
            is_nested: false,
            processors: 2,
            memory_mib: 1024,
            memory_limit_mib: 2048,
        };
        let has = |machine: Hardware, name: &str, value: &str| {
            machine
                .fields()
                .contains(&(name.to_string(), value.to_string()))
        };
        // Its memory does not change while it is on.
        assert!(has(machine(true), "balloon", "0") && has(machine(false), "balloon", "1024"));
        assert!(has(machine(true), "ostype", "win11") && has(machine(false), "ostype", "l26"));
        assert!(has(machine(true), "cpu", "host,flags=-nested-virt"));
        assert!(has(machine(false), "cpu", "host"));
        assert!(has(machine(true), "bios", "ovmf") && has(machine(false), "bios", "seabios"));
        let mut fields = machine(false).fields().into_iter();
        assert!(!fields.any(|(name, _)| name == "efidisk0"));
        for (settings, wanted) in [
            (
                json!({ "sata0": "labs:9/disk" }),
                Some(("sata0", "labs:9/disk")),
            ),
            (
                json!({ "scsi0": "labs:9/disk" }),
                Some(("scsi0", "labs:9/disk")),
            ),
            (json!({ "ide2": "none" }), None),
        ] {
            assert_eq!(system_disk(&settings), wanted);
        }
    }

    #[test]
    fn a_processor_has_the_levels_of_its_instructions() {
        let modern = "fpu sse4_1 sse4_2 avx avx2";
        assert!(reaches(modern, "x86-64-v2") && reaches(modern, "x86-64-v3"));
        assert!(!reaches(modern, "x86-64-v4"));
        assert!(!reaches("fpu sse4_1 avx", "x86-64-v2"));
        assert!(reaches("", "x86-64-v3"));
    }
}
