# Platform

[Español](README.es.md)

A local, single-user platform for hands-on learning. It reads certifications (complete courses described in plain text files), prepares real labs on your own computer, and grades the result automatically.

**Status:** early development (0.1). There is nothing to install or use yet.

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
cargo build
```

## Contributing and security

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md). Both apply to the four repositories.

## License

[GNU AGPL 3.0](LICENSE).
