# Platform

[Español](README.es.md)

A local, single-user platform for hands-on learning. It reads certifications (complete courses described in plain text files), prepares real labs on your own computer, on your server or in your account in the cloud, and grades the result automatically.

**Status:** version 1.0. It has theory, quizzes, progress, backups, exercises in labs of several virtual machines or containers, on this computer or on others, and mock exams, in Spanish and English.

## Use

1. Download the [latest version](https://github.com/0GMou/platform/releases/latest). On Windows, open `platform-windows-x86-64.msi`. On Linux, unpack `platform-linux-x86-64.tar.gz` and run its `install.sh`. When you open the application, it appears in the browser and closes with its last tab.
2. In **Catalog**, link a repository of certifications and install one. After that, it works without internet.

**If Windows does not open the program.** It is not signed yet, so Windows may warn that it does not know it, and lets you choose “Run anyway”. If the computer has Smart App Control of Windows 11 turned on, it may block the program without that choice, even if you have built it yourself.

| System | Data folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

**To uninstall it,** first choose **Settings**, **Delete everything**: it deletes the labs of this computer, of your server and of the cloud, and then everything else. If you only take the program out, your progress stays in the data folder, and the machines of your labs where they are. `platform --erase` does the same without opening it.

What it sends and to whom is in [Privacy](PRIVACY.md).

### Labs

Each exercise uses the environment that it needs, and each lab stays in its own:

| Environment | System | Requirements |
| --- | --- | --- |
| Hyper-V | Windows, except the Home edition | Those below |
| KVM | 64-bit Linux (x86-64) | QEMU 7.2 or later, its UEFI firmware and OpenSSH |
| Containers | Windows and Linux | Podman or Docker |
| Proxmox | Any | A server with Proxmox VE 9 or later. From 9.1 for the exercises with only a console or with Windows |
| Cisco Modeling Labs | Any | Yours, version 2.11 or later, or the one that the application installs in Hyper-V or KVM. The free edition is enough. Only for network devices |
| Oracle Cloud | Any | An account. Only what is free in it is used, with Arm machines |
| AWS | Any | An account. Amazon charges you for what the labs use |

**Hyper-V.** The application prepares it if you want, with a button that appears when a lab needs it. By hand, it is done once, in PowerShell **as administrator**:

1. Turn Hyper-V on: `Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All`
2. Let your user use it: `Add-LocalGroupMember -SID S-1-5-32-578 -Member $env:USERNAME`. It is a broad permission: the programs you run will be able to manage virtual machines and disks almost like an administrator
3. Restart the computer.

**KVM.** It is prepared once, and virtualization must be turned on in the BIOS:

1. Install QEMU. On Debian and Ubuntu: `sudo apt install qemu-system-x86 qemu-utils ovmf openssh-client`
2. Let your user use it: `sudo usermod -aG kvm $USER`
3. Load the channel with the machines now and in each start: `echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf && sudo modprobe vhost_vsock`
4. Log out and in again.

The application itself does not need to be administrator. When you start an exercise it downloads the system image (only once), creates the machines and the networks of the lab and gives you the command to enter from your own terminal. When you check the exercise it looks at how the machines have ended up, without using their network. Deleting a lab deletes its machines, its disks and its networks, and nothing else. If the application closes, its machines are saved and stop using memory; this can be changed in **Settings**.

Several labs can be on at the same time:

- **Memory:** each machine gets up to the ideal amount that its certification declares, and never less than the minimum. If another lab needs it, they give up what they do not use. If it still does not fit, it does not start: the application says how much is missing and lets you choose which one to save. In **Settings** you choose how much is always left free for the computer.
- **Network:** each lab has its own networks, apart from the others. If the certification asks for internet, its machines go out without seeing other labs, this computer or your network, except to ask this computer for their address and for the names of the internet. In Hyper-V they do it through its `Default Switch` network, and in KVM through the application itself. No NAT network and no firewall is created or changed.

Some exercises also check which programs you use. Only then, and telling you before, the machines write down those that you run, with everything that you write after their name. That record does not leave the lab and is deleted with it.

Some exercises leave a machine that does not start, or that nobody can enter. In them you only have its **console**: what its screen would show from the moment it is turned on, with the menu of the start, in your own terminal and with the command that the page gives you. There are consoles in Hyper-V, KVM and Proxmox.

A **container** starts in a moment and takes very little, but it is not a whole machine:

- It has no system services, no disks of its own and no record of the programs that you use. An exercise that needs them asks for a machine.
- When it is saved or goes back to a point it keeps its files, but not what was running. That is why it is not used in the mock exams.
- It can only have internet on Linux with Podman, `ip` and `nsenter`, because with Docker it would see your network.
- With Docker, two labs cannot use the same addresses at once.

**Proxmox**, **Cisco Modeling Labs**, **Oracle Cloud** and **AWS** are connected in **Servers and cloud**, which says what to do step by step. On Linux the key needs a credential store such as GNOME Keyring or KWallet, and `secret-tool`.

- **Keys:** they are only in the credential store of the system. They are not in the backups or in the records, and no certification receives them. Those of Proxmox and Oracle Cloud only manage what you have prepared for the labs.
- **Choice:** this computer is used first, then your server, and the cloud only if nothing else can do the exercise. You can choose another order in the same page.
- **Cost:** before creating machines that cost money you see their price in your region, on and off, and nothing is created until you accept. If the certification creates anything else in your account, you see all of it first, but its price cannot be known: check it on the Amazon page. If something changes or the price goes up when a lab is created again, you are asked again. There is no spending limit, so use an account just for the labs. What goes on being paid is always in sight in the top bar.
- **Free in Oracle Cloud:** 2 processors, 12 GB of memory, 200 GB of disk and 5 copies of disks, all the labs and everything else in the account together. Before making or turning on anything it asks the cloud how much is taken, and what does not fit is not made. A lab that is off goes on counting until you delete it. The labs that need more, or a machine in two networks, say why they cannot be there. It does not know what the account used earlier in the month: the free hours are for 2 processors on all the time.
- **Turning off:** the machines in the cloud are always turned off when the application closes. If this computer stops answering, they turn themselves off after half an hour, and those of Proxmox after four hours. Oracle Cloud goes on counting as on a machine that turned itself off, until you open the application again and it stops it. In AWS you keep paying for the disks until you delete the lab and, if the machine turned itself off, also for its IP address until you open the application again. A machine that hangs cannot turn itself off: if this computer breaks down with an AWS lab on, check the Amazon console.
- **Deleting:** everything is written down before making it and carries the mark of its lab, and only that is deleted. If there is no connection, it is tried again until it is done, also after closing the application by force. What has the mark but is not of any lab of this computer is shown so that you can delete it.

**Network devices** happen in your Cisco Modeling Labs, because the license of Cisco only lets its images be used there. The application downloads none of them and gives none to anyone. It can install it on this computer from the two files that you download from Cisco: it creates a virtual machine with 8 GB of memory, turns it on when a lab needs it and off afterwards.

- **Consoles:** you enter each device by its console, with a command for your terminal. While the application checks an exercise it uses that console, and gives it back to you afterwards.
- **Points:** the simulator does not keep the memory of a device. When a lab is saved or goes back to a point, each device starts with the configuration that it had.
- **Limit:** the free edition turns on 5 devices at once, and yours count.

**Tested with Cisco Modeling Labs Free 2.11**, installed by the application in Hyper-V, with `iol-xe` routers, `ioll2-xe` switches and `alpine` computers. In KVM, in a server of yours or with other devices, it has only been tested against something that behaves like it.

Some exercises happen in your own account of AWS: you make in it what they ask for. The application gives you a key that lasts for an hour and can only manage those kinds of things, and writes down what appears while the lab is open. That is what it deletes at the end. If something appeared while it was not looking, or is not yours, you say so before anything is deleted. If the region already has something that works, or can work, with a role, of a kind that the key can change, the lab is not opened: the key could be used to act with the permissions of that role. For the same reason, do not make something like that on your own while it is open.

In the cloud, a machine that is saved keeps its files but not what was running, so there are no mock exams in it.

**Not tested in a physical server yet:** Proxmox VE has only been tested in a server made for the tests, inside a container. If something does not work in yours, open an issue.

**AWS and Oracle Cloud, tested in real accounts:** one of AWS in Ireland and one of Oracle Cloud in Madrid, on Windows. Making, entering, grading, going back to a point, turning off and on, and deleting, also closing the application by force halfway, without leaving anything in the account. Several machines at once in Oracle Cloud, other regions, connecting from Linux, and the labs that have machines and resources of the account at once have only been tested against something that behaves like them.

**Windows.** The exercises with Windows ask for the ISO that the certification says, which is chosen in “Images”, and they work in Hyper-V, KVM and Proxmox VE. The first time, the application installs it by itself in a few minutes.

- **Entering:** by the desktop or by a terminal. In KVM, the desktop needs the viewer of TigerVNC (`vncviewer`). In Proxmox VE it opens in the page of the server, where you have to have entered before.
- **Evaluation:** the lab says until when it works. That of Windows 11 has to be activated through the internet from the first day, or it turns itself off every hour. The application does not activate anything.

### Mock exams

All the machines are created and every task is prepared first; the clock begins later, when you say so. Each exercise has its own starting point, so a mistake in one does not affect the others, and you can go back to a previous one as you left it. When you hand it in, or when the time ends, the machines are frozen, you can no longer enter and it is graded. The result only shows what the certification says, which can be nothing, as in the real exam. While a mock exam is open, the tests and the exercises of that certification cannot be done, because they could give away the answers.

- **Time:** on Windows, if the exam asks for it, it is shown in a small window above the others. It stops while the application gets the machines of a task ready, and then neither the task nor the machines are available. Unless it can be paused, it goes on even if you close the application.
- **Internet:** if the exam asks for it, the machines have no internet. If it asks to cut it in the whole computer, that only happens if you turn it on and confirm it. A separate process does it, which needs the permission of an administrator and can do nothing else. The system undoes the cut as soon as that process ends, also if the application is killed. On Linux that process is `nft`, and `pkexec` asks for the permission; if either is missing, or if the machines are on a server, only the machines are cut off.

`platform --help` lists the options, such as using another folder.

To try your own certifications without publishing them, link the folder of your catalog: what you save in it is seen at once. `platform --test <folder>` tries all its exercises with their solutions. The [author guide](https://github.com/0GMou/standard/blob/main/author-kit/guide.md) explains how to write them.

### Direct download or Microsoft Store

The direct download is the main one. The application will also be in the Microsoft Store, for whoever prefers to install it from there. It is the same program, with the same code:

| | Direct download | Microsoft Store |
| --- | --- | --- |
| Updates | Installing the new version | Automatic |
| Prepare Hyper-V | The application, if you want | By hand, with the steps above |
| Cut the internet of the whole computer in a mock exam | Yes | No, only that of the machines: the Store does not admit programs that ask for the permission of an administrator |
| Data folder | `%LOCALAPPDATA%\learning-platform` | `%USERPROFILE%\.learning-platform` |

Each one has its own data. To go from one to the other, save a copy in **Settings** and restore it in the other one.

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
| 0.9 | Full author kit, security review, installers, documentation |
| 1.0 | Machines with Windows, network devices, your own images, starts to repair, exams by parts |

## Build

Requires Git, [Rust](https://www.rust-lang.org/tools/install) with rustup, which downloads the version of `rust-toolchain.toml`, and a C compiler. On Windows it is the one in the Visual Studio Build Tools, which the installer of Rust offers; on Debian and Ubuntu, `sudo apt install build-essential gcc-mingw-w64-x86-64`, where the second one is for the program that goes inside the machines with Windows.

```sh
git clone https://github.com/0GMou/platform
cd platform
cargo run --release
```

The first time takes a few minutes. The program is left in `target/release/` and can be opened from there. To develop, `cargo run` is enough and builds faster.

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
| `web/locales/` | One file per language. Adding a file adds the language; for the page shown without a session, also add it in `web/js/app.js` |
| `brand/` | Name, logo, colors and typography. Changing the brand only needs this folder |

`cargo test --workspace` needs [mocks](https://github.com/0GMou/mocks) next to this repository, and uses machines that only exist in memory. These others only run when they are asked for:

| Test | What it uses |
| --- | --- |
| `cargo test --test real -- --ignored --nocapture` | Real machines, in Hyper-V or in KVM. They are the same tests in both |
| `cargo test --test containers -- --ignored --nocapture` | Real containers, with Podman or Docker |
| `cargo test --test proxmox -- --ignored --nocapture --test-threads=1` | A server of Proxmox VE, with the variables that `../mocks/servers/proxmox/start.sh .` says. That script makes one in Docker |
| `CML=https://127.0.0.1:9443 cargo test --test cml -- --ignored --test-threads=1` | Something that behaves like Cisco Modeling Labs, with real routers of FRR. `sudo python3 ../mocks/servers/cml/server.py <folder> 9443` starts it, on Linux |
| `cargo test --test cloud -- --ignored` | Something that behaves like AWS, without machines. `../mocks/servers/cloud/start.sh` starts it, and `MOTO` has its address |
| `cargo test --test aws -- --ignored --nocapture --test-threads=1` | The same with real machines of QEMU. They do not prove that Amazon admits what is asked |
| `cargo test --test oracle -- --ignored` | Something that behaves like Oracle Cloud, without machines. The same script starts it, and `ORACLE` has its address |
| `cargo test --test ampere -- --ignored --nocapture --test-threads=1 an_exercise the_life` | The same with real machines of QEMU, which emulates the Arm processor and is slow. `../mocks/servers/cloud/oracle.py` says how to start it |
| `cargo test --test cut -- --ignored` | Leaves the computer without internet for a moment. It needs an administrator on Windows, and `sudo` without a password on Linux |

## Contributing and security

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md) and the [code of conduct](CODE_OF_CONDUCT.md). They apply to the four repositories.

## License

[GNU AGPL 3.0](LICENSE). The typography in `brand/` has its own [license](brand/typography-license.txt).

The names of products and brands belong to their owners, and only say what it works with. This project is not affiliated with any of them or endorsed by them. Having the right to use each system, such as Windows or the images of Cisco, is up to you.
