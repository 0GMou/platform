<div align="center">

<img src="brand/banner.svg" alt="" width="100%">

# Learn on real machines

Theory, quizzes, labs that grade themselves and mock exams.<br>
On your own computer, free and without signing up.

[![CI](https://img.shields.io/github/actions/workflow/status/0GMou/platform/ci.yml?branch=main&style=flat-square&label=tests&labelColor=181818)](https://github.com/0GMou/platform/actions/workflows/ci.yml?query=branch%3Amain)
[![License](https://img.shields.io/github/license/0GMou/platform?style=flat-square&labelColor=181818&color=d1121c)](LICENSE)
![Systems](https://img.shields.io/badge/for-Windows_and_Linux-484848?style=flat-square&labelColor=181818)

**English** · [Español](README.es.md)

[Get started](#get-started) · [Labs](docs/labs.md) · [Mock exams](docs/exams.md) · [Create content](#create-your-own-content) · [Development](docs/development.md)

</div>

![An exercise that has been graded: the task, the objectives achieved and the two machines of the lab](docs/images/exercise.webp)

> [!NOTE]
> No version has been published yet: the first one will be 1.0. Until then you have to [build it](#get-started), and the official catalog is empty.

## What it does

- **Real labs.** It creates the machines and networks that each exercise needs, and you connect from your own terminal.
- **Automatic grading.** It looks at the state you left the machines in and tells you which objectives you achieved. If the exercise asks for it, it restarts them first, to check that your work lasts.
- **Practice you cannot memorize.** Names, addresses and ports can change in each attempt, and you can always repeat one with the same data.
- **Mistakes are free.** Save a recovery point and go back to it if something goes wrong.
- **Mock exams like the real one.** With a clock, without internet if the exam is like that, and with the machines frozen when you hand it in.
- **Your data is yours.** Your progress stays on your computer, and the application [collects nothing about you](PRIVACY.md).
- **Open.** Each certification, which is a complete course, is written in text files. Anyone can create and share their own.

| Your labs | Your mock exams |
| --- | --- |
| ![A running lab, with its two machines, its network and its recovery points](docs/images/lab.webp) | ![A mock exam in progress, with the time left and a task](docs/images/exam.webp) |

<sub>The screenshots show a fictional certification from <a href="https://github.com/0GMou/mocks">mocks</a>, with real machines in Hyper-V.</sub>

## Where labs run

On your computer first. If it cannot run them, on your server, and in the cloud only if nothing else works. You can choose another order.

| Environment | What you need | What it has been tested with |
| --- | --- | --- |
| **Hyper-V** | Windows, except the Home edition | Real machines |
| **KVM** | 64-bit Linux (x86-64) | Real machines |
| **Podman or Docker** | Windows or Linux | Real containers, on Linux |
| **Proxmox VE** | Your server | A test server, not a physical one yet |
| **Cisco Modeling Labs** | Yours, or the one that the application installs | The free edition, in Hyper-V |
| **Oracle Cloud** | An account. It only uses what is free | A real account |
| **AWS** | An account. Amazon charges you for what you use | A real account, before the permissions it asks for changed |

The exact requirements, costs and limits of each one are in [Labs](docs/labs.md).

## Get started

1. Install what you need to build it: [Git](https://git-scm.com/downloads), [Rust](https://www.rust-lang.org/tools/install) and a C compiler.
   - **Windows:** the Visual Studio Build Tools, which the Rust installer offers.
   - **Debian and Ubuntu:** `sudo apt install build-essential gcc-mingw-w64-x86-64`
2. Download it and open it. The first time takes a few minutes, and then it appears in your browser:

   ```sh
   git clone https://github.com/0GMou/platform
   cd platform
   cargo run --release
   ```

3. In **Catalog**, choose **Link a catalog** and enter `https://github.com/0GMou/mocks`. Its certifications are fictional, but you can try everything with them.
4. Install one and start. “Cartography of Lumen” needs no labs. In the others, the application tells you if your computer is missing something.

Where it keeps your data and how to uninstall it is in [Install](docs/install.md). If Windows does not open the program, [this is why](docs/install.md).

## Create your own content

There is no need to program: you describe the lab, the exercise and what has to be checked, and the application does the rest. Link the folder in which you write, and what you save is seen at once.

```toml
title = "Create a user"
statement = "Create the user `{{var.user}}`, with a home folder."

[[objectives]]
id = "exists"
title = "The user {{var.user}} exists"
checks = [{ kind = "user", name = "{{var.user}}" }]
```

The [author guide](https://github.com/0GMou/standard/blob/main/author-kit/guide.md) explains it step by step, also for doing it with an AI. `platform --test <folder>` tries every exercise of a catalog with its solution.

## How it fits together

```mermaid
flowchart LR
    standard["<b>standard</b><br>The format"]
    subgraph catalogs [Catalogs]
        certs["<b>certs</b><br>The official one"]
        mocks["<b>mocks</b><br>The one for testing"]
        yours["Yours, or<br>anyone else's"]
    end
    platform["<b>platform</b><br>The application"]
    labs["Labs on your computer,<br>on your server<br>or in the cloud"]
    standard -.->|defines| catalogs
    catalogs -->|are linked to| platform
    platform -->|creates and grades| labs
```

| Repository | Content |
| --- | --- |
| [platform](https://github.com/0GMou/platform) | The application |
| [standard](https://github.com/0GMou/standard) | The format for certifications, its validator, conformance tests and author kit |
| [certs](https://github.com/0GMou/certs) | The official catalog |
| [mocks](https://github.com/0GMou/mocks) | Fictional certifications for testing the application |

The application knows nothing about any specific certification. Every catalog, including the official one, is linked in the same way.

## Documentation

| To | Read |
| --- | --- |
| Know what each environment needs, costs and cannot do | [Labs](docs/labs.md) |
| Know how the clock, the internet cut and handing in work | [Mock exams](docs/exams.md) |
| Install it, find your data or remove it without leaving anything | [Install](docs/install.md) |
| Know what it connects to and what it sends | [Privacy](PRIVACY.md) |
| Build it, test it and know what is in each folder | [Development](docs/development.md) |
| See what has changed | [Changelog](CHANGELOG.md) |

## Contributing and security

Issues and pull requests are welcome, in English or Spanish. See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md) and the [code of conduct](CODE_OF_CONDUCT.md). They apply to the four repositories.

## License

[GNU AGPL 3.0](LICENSE). The typography in `brand/` has its own [license](brand/typography-license.txt).

The names of products and brands belong to their owners, and only say what it works with. This project is not affiliated with any of them or endorsed by them. Having the right to use each system, such as Windows or the images of Cisco, is up to you.
