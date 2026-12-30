//! What only happens in the machines of QEMU. They have no system, because that is not what matters here.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use platform::labs::kvm::Kvm;
use platform::labs::provider::{Firmware, NewMachine, Power, Provider};
use platform::paths::{Paths, unique};
use serde_json::Value;

use crate::battery::{empty_folder, with_others};

const NAME: &str = "learning-platform-point";
const POINT: &str = "before";

struct Bench {
    folder: PathBuf,
    disk: PathBuf,
    kvm: Kvm,
}

impl Bench {
    /// A machine that is on, with a point of that moment.
    fn new() -> Self {
        let folder = empty_folder(&unique());
        let paths = Paths::create(&folder).unwrap();
        let lab = paths.labs.join("point");
        // From here on, whatever fails, nothing is left of it.
        let bench = Self {
            folder,
            disk: lab.join(format!("{NAME}.disk.qcow2")),
            kvm: Kvm::with_program(&paths, env!("CARGO_BIN_EXE_platform").into()),
        };
        fs::create_dir(&lab).unwrap();
        let new = NewMachine {
            name: NAME,
            host: "point",
            folder: &lab,
            base: None,
            seed: None,
            files: &[],
            memory_mib: 256,
            memory_limit_mib: 256,
            processors: 1,
            disk_gib: 1,
            extra_disks_gib: Vec::new(),
            extra_bases: &[],
            cards: Vec::new(),
            internet: None,
            nested: false,
            firmware: Firmware::Bios,
            is_windows: false,
            by_network: false,
        };
        bench.kvm.create_machine(&new).unwrap();
        bench.kvm.start(&[NAME], false).unwrap();
        bench.kvm.add_point(&[NAME], POINT).unwrap();
        bench
    }

    fn tool(&self, order: &str, extra: &[&str]) -> Value {
        let mut tool = Command::new("qemu-img");
        let tool = tool.arg(order).arg(&self.disk).args(extra);
        let start = Instant::now();
        loop {
            let output = tool.output().unwrap();
            // With 3 it says that there is room that nothing uses, as when a machine is turned off at once.
            if matches!(output.status.code(), Some(0 | 3)) {
                return serde_json::from_slice(&output.stdout).unwrap_or_default();
            }
            // A process that has just been killed takes a moment to leave the disk.
            assert!(start.elapsed().as_secs() < 30, "{order}: {output:?}");
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn size(&self) -> u64 {
        // The machine can be on.
        let facts = self.tool("info", &["-U", "--output=json"]);
        facts["virtual-size"].as_u64().unwrap()
    }

    /// How much the disk has besides its points. Nothing writes in it, so it is only what it keeps of its memory.
    fn pieces(&self) -> u64 {
        let said = self.tool("check", &["--output=json"]);
        said["allocated-clusters"].as_u64().unwrap_or(0)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = self.kvm.cut_power(NAME);
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// If it did, the next time that it was kept it would wait for the disk twice for each piece.
#[test]
#[ignore = "needs real machines"]
fn a_machine_does_not_share_its_memory_with_the_point_that_it_went_on_from() {
    let _others = with_others();
    let bench = Bench::new();
    bench.kvm.restore_point(&[NAME], POINT).unwrap();
    assert!(bench.pieces() > 0);
    bench.kvm.start(&[NAME], false).unwrap();
    bench.kvm.cut_power(NAME).unwrap();
    assert_eq!(bench.pieces(), 0);
    bench.kvm.restore_point(&[NAME], POINT).unwrap();
    bench.kvm.start(&[NAME], false).unwrap();
}

/// Whoever turns off a saved lab wants its room back.
#[test]
#[ignore = "needs real machines"]
fn a_saved_machine_that_is_turned_off_keeps_nothing_of_its_memory() {
    let _others = with_others();
    let bench = Bench::new();
    let size = bench.size();
    for is_saved in [true, false] {
        if is_saved {
            bench.kvm.save(&[NAME]).unwrap();
        } else {
            bench.kvm.restore_point(&[NAME], POINT).unwrap();
        }
        bench.kvm.cut_power(NAME).unwrap();
        assert_eq!((bench.pieces(), bench.size()), (0, size), "{is_saved}");
        // What the point has is still whole.
        bench.kvm.restore_point(&[NAME], POINT).unwrap();
        bench.kvm.start(&[NAME], false).unwrap();
    }
}

/// A system that turns itself off ends QEMU. Whoever waits for it to be off can need its memory at once.
#[test]
#[ignore = "needs real machines"]
fn a_machine_that_turns_itself_off_is_known_until_its_memory_is_free() {
    let _others = with_others();
    let bench = Bench::new();
    let power = || bench.kvm.list(NAME).unwrap().machines[0].power;
    let written = bench.disk.with_file_name(format!("{NAME}.pid"));
    let read = || fs::read_to_string(&written).map(|number| number.trim().to_string());
    let number = read().unwrap();
    assert_eq!(power(), Power::On);
    // With this signal it ends in order, as when its system does it.
    let asked = Command::new("kill").arg(&number).status().unwrap();
    assert!(asked.success());
    let start = Instant::now();
    while power() != Power::Off {
        assert!(start.elapsed().as_secs() < 30);
    }
    // Without its number, nobody would see that it is still leaving.
    assert_eq!(read().unwrap(), number);
    bench.kvm.start(&[NAME], false).unwrap();
    assert_eq!(power(), Power::On);
}

/// The computer can go off while a machine that is being turned on has its disk bigger.
#[test]
#[ignore = "needs real machines"]
fn a_disk_has_its_size_again_after_a_cut() {
    let _others = with_others();
    let bench = Bench::new();
    for goes_on in [true, false] {
        bench.kvm.restore_point(&[NAME], POINT).unwrap();
        let size = bench.size();
        bench.tool("resize", &["+1G"]);
        assert_ne!(bench.size(), size);
        if goes_on {
            bench.kvm.start(&[NAME], false).unwrap();
        }
        bench.kvm.cut_power(NAME).unwrap();
        assert_eq!(bench.size(), size, "{goes_on}");
    }
}
