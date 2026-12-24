# Platform

[Español](README.es.md)

A local, single-user platform for hands-on learning. It reads certifications (complete courses described in plain text files), prepares real labs on your own computer, and grades the result automatically.

**Status:** early development (0.3). It already installs certifications and has theory, quizzes, progress and backups, in Spanish and English. Labs arrive in 0.4 and mock exams in 0.6; until then, it only lists them.

## Use

1. Download the program from the [releases page](https://github.com/0GMou/platform/releases) and open it. The application appears in the browser and closes with its last tab.
2. In **Catalog**, link a repository of certifications and install one. After that, it works without internet.

**If Windows does not open the program.** It is not signed yet, so the notice "Windows protected your PC" appears after downloading it. If you downloaded it from the releases page of this repository, choose **More info** and then **Run anyway**. To check first that the file is the original one, compare the result of `Get-FileHash platform-windows-x86-64.zip` in PowerShell with the one in `SHA256SUMS`, on the same page. If the computer has Smart App Control of Windows 11 turned on, it may block the program without offering that option.

| System | Data folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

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
| `src/catalog/` | Linked catalogs |
| `src/store/` | The learner's data |
| `src/http/` | Local server of the interface |
| `web/` | Interface. Each file of `web/js/modules/` is a part that only appears when a certification uses it |
| `web/locales/` | One file per language. Adding a file adds the language |
| `brand/` | Name, logo, colors and typography. Changing the brand only needs this folder |

## Contributing and security

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md). Both apply to the four repositories.

## License

[GNU AGPL 3.0](LICENSE). The typography in `brand/` has its own [license](brand/typography-license.txt).
