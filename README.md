# Platform

[Español](README.es.md)

A local, single-user platform for hands-on learning. It reads certifications (complete courses described in plain text files), prepares real labs on your own computer, and grades the result automatically.

**Status:** early development (0.6). It has theory, quizzes, progress, backups, exercises in labs of several virtual machines and mock exams, in Spanish and English.

## Use

1. Download the program from the [releases page](https://github.com/0GMou/platform/releases) and open it. The application appears in the browser and closes with its last tab.
2. In **Catalog**, link a repository of certifications and install one. After that, it works without internet.

**If Windows does not open the program.** It is not signed yet, so the notice "Windows protected your PC" appears after downloading it. If you downloaded it from the releases page of this repository, choose **More info** and then **Run anyway**. To check first that the file is the original one, compare the result of `Get-FileHash platform-windows-x86-64.zip` in PowerShell with the one in `SHA256SUMS`, on the same page. If the computer has Smart App Control of Windows 11 turned on, it may block the program without offering that option.

| System | Data folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

### Labs

For now they need Windows with Hyper-V, which the Home edition does not have. It is prepared once, in PowerShell **as administrator**:

1. Turn Hyper-V on: `Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All`
2. Let your user use it: `Add-LocalGroupMember -SID S-1-5-32-578 -Member $env:USERNAME`
3. Restart the computer.

The application itself does not need to be administrator. When you start an exercise it downloads the system image (only once), creates the machines and the networks of the lab and gives you the command to enter from your own terminal. When you check the exercise it looks at how the machines have ended up, without using their network. Deleting a lab deletes its machines, its disks and its networks, and nothing else. If the application closes, its machines are saved and stop using memory; this can be changed in **Settings**.

Several labs can be on at the same time:

- **Memory:** each machine gets up to the ideal amount that its certification declares, and never less than the minimum. If another lab needs it, they give up what they do not use. If it still does not fit, it does not start: the application says how much is missing and lets you choose which one to save. In **Settings** you choose how much is always left free for the computer.
- **Network:** each lab has its own networks, apart from the others. If the certification asks for internet, its machines go out through the `Default Switch` network of Hyper-V, without seeing other labs, this computer or your network. The application does not create or change any NAT network.

Some exercises also check which programs you use. Only then, and telling you before, the machines write down those that you run, with everything that you write after their name. That record does not leave the lab and is deleted with it.

This version cannot do exercises with Windows machines, containers or the cloud: each one says why.

### Mock exams

All the machines are created and every task is prepared first; the clock begins later, when you say so. Each exercise has its own starting point, so a mistake in one does not affect the others, and you can go back to a previous one as you left it. When you hand it in, or when the time ends, the machines are frozen, you can no longer enter and it is graded. The result only shows what the certification says, which can be nothing, as in the real exam. While a mock exam is open, the tests and the exercises of that certification cannot be done, because they could give away the answers.

- **Time:** on Windows, if the exam asks for it, it is shown in a small window above the others. Unless it can be paused, the clock goes on even if you close the application.
- **Internet:** if the exam asks for it, the machines have no internet. If it asks to cut it in the whole computer, that only happens if you turn it on and confirm it. A separate process does it, which needs the permission of an administrator and can do nothing else. Windows undoes the cut as soon as that process ends, also if the application is killed.

`platform --help` lists the options, such as using another folder.

To try your own certifications without publishing them, link the folder of your catalog. The [author guide](https://github.com/0GMou/standard/blob/main/author-kit/guide.md) explains how to write them.

## Repositories

| Repository | Content |
| --- | --- |
| [platform](https://github.com/0GMou/platform) | The application |
| [standard](https://github.com/0GMou/standard) | The format for certifications, its validator, conformance tests and author kit |
| [certs](https://github.com/0GMou/certs) | The official catalog |
| [mocks](https://github.com/0GMou/mocks) | Fictional certifications for testing the application |

The application knows nothing about any specific certification. Every catalog, including the official one, is linked in the same way.

## Roadmap

| Version | Scope |
| --- | --- |
| 0.1 | Repositories and first tests with Hyper-V |
| 0.2 | Standard, validator, conformance tests and first author kit |
| 0.3 | Base application: catalog, theory, quizzes, progress |
| 0.4 | First lab: one Hyper-V machine, graded by final state |
| 0.5 | Several machines and networks, resource balancing |
| 0.6 | Mock exams |
| 0.7 | Linux: KVM and containers |
| 0.8 | Remote environments: Proxmox and cloud |
| 0.9 | Full author kit, security review, signed installer, documentation |

## Build

Requires a stable [Rust](https://www.rust-lang.org/tools/install) toolchain.

```sh
cargo run
```

| Folder | Content |
| --- | --- |
| `src/engine/` | Values of the variables and grading |
| `src/exam/` | Attempts of the mock exams and their score |
| `src/labs/` | Labs. Each environment, such as `hyperv/`, is a folder that implements `provider.rs` |
| `src/system/` | Clock above the other windows, and cut of internet |
| `guest/` | Program that answers from inside each machine |
| `src/catalog/` | Linked catalogs |
| `src/store/` | The learner's data |
| `src/http/` | Local server of the interface |
| `web/` | Interface. Each file of `web/js/modules/` is a part that only appears when a certification uses it |
| `web/locales/` | One file per language. Adding a file adds the language |
| `brand/` | Name, logo, colors and typography. Changing the brand only needs this folder |

`cargo test` needs [mocks](https://github.com/0GMou/mocks) next to this repository, and uses machines that only exist in memory. `cargo test --test hyperv -- --ignored --nocapture` uses real ones in Hyper-V. `cargo test --test cut -- --ignored`, as administrator on Windows, leaves the computer without internet for a moment.

## Contributing and security

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md). Both apply to the four repositories.

## License

[GNU AGPL 3.0](LICENSE). The typography in `brand/` has its own [license](brand/typography-license.txt).
