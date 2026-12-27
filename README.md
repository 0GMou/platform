<div align="center">

<img src="brand/banner.svg" alt="" width="100%">

# Learn on real machines

Theory, quizzes, labs that grade themselves and mock exams.<br>
On your own computer, with Windows or Linux, free and without signing up.

**[Download](https://github.com/0GMou/platform/releases/latest)** · [Get started](#get-started) · [Create content](#create-your-own-content) · [Documentation](#documentation) · [Español](README.es.md)

</div>

<br>

<img src="docs/images/exercise.webp" alt="An exercise that has been graded: the task, the objectives achieved, the score and the two machines of the lab" width="100%">

## Practice, and know if you got it right

Each exercise creates its own machines, and you connect from your terminal. To grade it, the application looks at how you left them and tells you which objectives you achieved. Names, addresses and ports can change in each attempt, and so can the exercises of each practice and of each mock exam, so memorizing does not help.

## Make mistakes without fear

Save a recovery point before you try something, and go back to it if it goes wrong. Each lab has its own networks, separate from the others, and deleting it removes its machines and its disks.

<img src="docs/images/lab.webp" alt="The machines of a lab, its recovery points and its network" width="100%">

## Reach the exam having already done it

A mock exam has its clock, its tasks and its allowed material. If the exam is without internet, so is the mock exam. When you hand it in, the machines are frozen and graded.

<img src="docs/images/exam.webp" alt="A mock exam in progress: the task, its objectives, the time left and the machines" width="100%">

## Everything stays in your hands

- **Your data is yours.** Your progress stays on your computer, and the application [collects nothing about you](PRIVACY.md).
- **The content is open.** Each certification is a complete course written in text files, with a [standard](https://github.com/0GMou/standard) that anyone can use.
- **So is the code.** You can read it, change it and share it.

## Where labs run

On your computer first. If it cannot run them, on your server, and in the cloud only if nothing else works. You can choose another order.

| Where | With what | What you need |
| --- | --- | --- |
| **Your computer** | Hyper-V | Windows, except the Home edition |
| | KVM | 64-bit Linux (x86-64) |
| | Podman or Docker | Windows or Linux |
| **Your server** | Proxmox VE | A server that runs it |
| | Cisco Modeling Labs | Yours, or the one that the application installs on your computer |
| **The cloud** | Oracle Cloud | An account. It only uses what is free |
| | AWS, experimental | An account. Amazon charges you for what you use |

The exact requirements, the costs, the limits and how far each one has been tested are in [Labs](docs/labs.md).

## Get started

1. Download the [latest version](https://github.com/0GMou/platform/releases/latest) and install it.
   - **Windows:** open `platform-windows-x86-64.msi`.
   - **Linux:** unpack `platform-linux-x86-64.tar.gz` and run its `install.sh`.
2. Open it. It appears in your browser.
3. In **Catalog**, install a certification. To add those of someone else, or your own, choose **Link a catalog** and enter its address or its folder.
4. Start with the theory, a quiz or an exercise. If your computer is missing something for a lab, the application tells you.

If Windows does not open the program, or you want to know where your data is, see [Install](docs/install.md).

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

The [author guide](https://github.com/0GMou/standard/blob/main/author-kit/guide.md) explains it step by step, also for doing it with an AI.

## The platform and the standard

The application knows nothing about any specific certification. It reads any catalog that follows the standard, and all of them are linked in the same way.

| Repository | Content |
| --- | --- |
| [platform](https://github.com/0GMou/platform) | The application |
| [standard](https://github.com/0GMou/standard) | The format for certifications, its validator and the author guide |
| [certs](https://github.com/0GMou/certs) | The catalog of [0GMou](https://github.com/0GMou). Anyone can publish their own |

## Documentation

| To | Read |
| --- | --- |
| Know what each environment needs, costs and cannot do | [Labs](docs/labs.md) |
| Know how the clock, the internet cut and handing in work | [Mock exams](docs/exams.md) |
| Install it, find your data or remove it without leaving anything | [Install](docs/install.md) |
| Know what it connects to and what it sends | [Privacy](PRIVACY.md) |
| See what has changed | [Changelog](CHANGELOG.md) |

## Contributing and security

Issues and pull requests are welcome, in English or Spanish. Before you open a pull request, read the [contribution rules](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md). Security problems are reported [in private](SECURITY.md). Contributors assign the rights over what they contribute, with [an agreement](AGREEMENT.md) that is signed in the pull request itself.

## License

[GNU AGPL 3.0](LICENSE). The typography in `brand/` has its own [license](brand/typography-license.txt).

The names of products and brands belong to their owners, and only say what it works with. This project is not affiliated with any of them or endorsed by them. Having the right to use each system, such as Windows or the images of Cisco, is up to you.
