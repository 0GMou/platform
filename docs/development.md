# Development

[Español](development.es.md) · [Guide](README.md)

## Build

Requires Git, [Rust](https://www.rust-lang.org/tools/install) with rustup, which downloads the version of `rust-toolchain.toml`, and a C compiler. On Windows it is the one in the Visual Studio Build Tools, which the installer of Rust offers; on Debian and Ubuntu, `sudo apt install build-essential gcc-mingw-w64-x86-64`, where the second one is for the program that goes inside the machines with Windows.

```sh
git clone https://github.com/0GMou/platform
cd platform
cargo run --release
```

The first time takes a few minutes. The program is left in `target/release/` and can be opened from there. To develop, `cargo run` is enough and builds faster.

## Folders

| Folder | Content |
| --- | --- |
| `src/engine/` | Values of the variables and grading |
| `src/exam/` | Attempts of the mock exams and their score |
| `src/labs/` | Labs. Each environment (`hyperv/`, `kvm/`, `container/`, `proxmox/`, `cml/`, `oci/`, `aws/`) is a folder that implements `provider.rs` |
| `src/aws/`, `src/oci/` | Signed questions to the clouds of Amazon and Oracle |
| `src/system/` | Clock above the other windows, cut of internet and store of the keys |
| `guest/` | Program that answers from inside each machine |
| `src/catalog/` | Linked catalogs |
| `src/store/` | The learner's data |
| `src/program/` | What the program does each time that it is started. `src/main.rs` only calls it |
| `src/routes.rs` | What the application answers to its page |
| `installer/` | Installers of Windows and Linux, the package for the Microsoft Store and their tests |
| `crates/` | Own libraries, one for each piece that needs nothing of the application: disks of machines, web server, reader of XML… Each one has its tests, and can be replaced without touching the rest |
| `web/` | Interface. Each file of `web/js/modules/` is a part that only appears when a certification uses it |
| `web/locales/` | One file per language. Adding a file adds the language |
| `brand/` | Name, logo, colors and typography. Changing the brand only needs this folder |
| `docs/presentation/` | The panels of the READMEs, also those of the standard and the catalog, and the drawings of the guide. `perl docs/presentation/draw.pl` draws them with the name, the colors and the words of the application. `fall.pl` works out how the machine falls apart and `pack.pl` how the application comes out of its box |

## Tests

`cargo test --workspace` needs a test catalog, which is another repository, and says where to download it if it does not find it. It uses machines that only exist in memory.

Among them, `cargo test --test page` walks through the page in a browser without a window, and fails with any error of its console and with any function of `web/js/` that nobody uses. It needs Chrome, Chromium or Edge; if it is somewhere else, `TEST_BROWSER` has its path. With `WALK=exercise` it only goes for that walk, and if something fails it leaves a picture of the screen.

These others only run when they are asked for, and what is in `servers/` belongs to that same repository:

| Test | What it uses |
| --- | --- |
| `cargo test --test real -- --ignored --nocapture` | Real machines, in Hyper-V or in KVM. They are the same tests in both, and KVM has some more of its own |
| `cargo test --test containers -- --ignored --nocapture` | Real containers, with Podman or Docker |
| `cargo test --test proxmox -- --ignored --nocapture --test-threads=1` | A server of Proxmox VE, with the variables that `servers/proxmox/start.sh .` says. That script makes one in Docker |
| `CML=https://127.0.0.1:9443 cargo test --test cml -- --ignored --test-threads=1` | Something that behaves like Cisco Modeling Labs, with real routers of FRR. `sudo python3 servers/cml/server.py <folder> 9443` starts it, on Linux |
| `cargo test --test cloud -- --ignored` | Something that behaves like AWS, without machines. `servers/cloud/start.sh` starts it, and `MOTO` has its address |
| `cargo test --test aws -- --ignored --nocapture --test-threads=1` | The same with real machines of QEMU. They do not prove that Amazon admits what is asked |
| `cargo test --test oracle -- --ignored` | Something that behaves like Oracle Cloud, without machines. The same script starts it, and `ORACLE` has its address |
| `cargo test --test ampere -- --ignored --nocapture --test-threads=1 an_exercise the_life` | The same with real machines of QEMU, which emulates the Arm processor and is slow. `servers/cloud/oracle.py` says how to start it |
| `cargo test --test leftovers -- --ignored --nocapture` | Deletes what the tests have left in real accounts, as the next lines say |
| `cargo test --test cut -- --ignored` | Leaves the computer without internet for a moment. It needs an administrator on Windows, and `sudo` without a password on Linux |

The four tests of AWS and Oracle Cloud also run against real accounts, which is the only thing that proves that the cloud admits what is asked. `REAL_ACCOUNTS` is the folder of the data of an application that is connected to them, opened with `--folder`, and then neither `MOTO` nor `ORACLE` is needed:

- They make machines that spend the balance of the account. Only one test at a time makes things, what it made is deleted at the end, and `leftovers` deletes what a test that was stopped halfway has left.
- `REAL_REGIONS` says in which regions of AWS, with a comma between them, when it is not that of the connection. Each one has its own limits of machines, networks and addresses, so tests in different ones, each with its own `TEST_FOLDER`, fit at the same time. The tests use the first one, and `leftovers` cleans all of them.
- What a real cloud cannot be asked for, such as an error of its own, is not tried, and the test says it.
- The tests that cut the connection need `HTTPS_PROXY=http://127.0.0.1:<free port>`. The test itself serves that address, and only its own connection is cut.
