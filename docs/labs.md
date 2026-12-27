# Labs

[Español](labs.es.md) · [Back to the README](../README.md)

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

How far each one has been tested is [below](#what-has-been-tested).

## Prepare the computer

### Hyper-V

The application prepares it if you want, with a button that appears when a lab needs it. By hand, it is done once, in PowerShell **as administrator**:

1. Turn Hyper-V on: `Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All`
2. Let your user use it: `Add-LocalGroupMember -SID S-1-5-32-578 -Member $env:USERNAME`. It is a broad permission: the programs you run will be able to manage virtual machines and disks almost like an administrator
3. Restart the computer.

### KVM

It is prepared once, and virtualization must be turned on in the BIOS:

1. Install QEMU. On Debian and Ubuntu: `sudo apt install qemu-system-x86 qemu-utils ovmf openssh-client`
2. Let your user use it: `sudo usermod -aG kvm $USER`
3. Load the channel with the machines now and in each start: `echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf && sudo modprobe vhost_vsock`
4. Log out and in again.

## How they work

The application itself does not need to be administrator. When you start an exercise it downloads the system image (only once), creates the machines and the networks of the lab and gives you the command to enter from your own terminal. When you check the exercise it looks at how the machines have ended up, without using their network. Deleting a lab deletes its machines, its disks and its networks, and nothing else. If the application closes, its machines are saved and stop using memory; this can be changed in **Settings**.

Several labs can be on at the same time:

- **Memory:** each machine gets up to the ideal amount that its certification declares, and never less than the minimum. If another lab needs it, they give up what they do not use. If it still does not fit, it does not start: the application says how much is missing and lets you choose which one to save. In **Settings** you choose how much is always left free for the computer.
- **Network:** each lab has its own networks, apart from the others. If the certification asks for internet, its machines go out without seeing other labs, this computer or your network, except to ask this computer for their address and for the names of the internet. In Hyper-V they do it through its `Default Switch` network, and in KVM through the application itself. No NAT network and no firewall is created or changed.

Some scenarios draw their practices: each one links several exercises at random, and the next one goes on in the same machines. If you skip one that another needs, the application leaves it solved. **Another practice** makes a new lab with other exercises and values, and **Repeat the practice** makes the same one again.

Some exercises also check which programs you use. Only then, and telling you before, the machines write down those that you run, with everything that you write after their name. That record does not leave the lab and is deleted with it.

Some exercises leave a machine that does not start, or that nobody can enter. In them you only have its **console**: what its screen would show from the moment it is turned on, with the menu of the start, in your own terminal and with the command that the page gives you. There are consoles in Hyper-V, KVM and Proxmox.

## Containers

A **container** starts in a moment and takes very little, but it is not a whole machine:

- It has no system services, no disks of its own and no record of the programs that you use. An exercise that needs them asks for a machine.
- When it is saved or goes back to a point it keeps its files, but not what was running. That is why it is not used in the mock exams.
- It can only have internet on Linux with Podman, `ip` and `nsenter`, because with Docker it would see your network.
- With Docker, two labs cannot use the same addresses at once.

## Servers and cloud

**Proxmox**, **Cisco Modeling Labs**, **Oracle Cloud** and **AWS** are connected in **Servers and cloud**, which says what to do step by step. On Linux the key needs a credential store such as GNOME Keyring or KWallet, and `secret-tool`.

- **Keys:** they are only in the credential store of the system. They are not in the backups or in the records, and no certification receives them. Those of Proxmox and Oracle Cloud only manage what you have prepared for the labs.
- **Choice:** this computer is used first, then your server, and the cloud only if nothing else can do the exercise. You can choose another order in the same page.
- **Cost:** before creating machines that cost money you see their price in your region, on and off, and nothing is created until you accept. If the certification creates anything else in your account, you see all of it first, but its price cannot be known: check it on the Amazon page. If something changes or the price goes up when a lab is created again, you are asked again. There is no spending limit, so use an account just for the labs. What goes on being paid is always in sight in the top bar.
- **Free in Oracle Cloud:** 2 processors, 12 GB of memory, 200 GB of disk and 5 copies of disks, all the labs and everything else in the account together. Before making or turning on anything it asks the cloud how much is taken, and what does not fit is not made. A lab that is off goes on counting until you delete it. The labs that need more, or a machine in two networks, say why they cannot be there. It does not know what the account used earlier in the month: the free hours are for 2 processors on all the time.
- **Turning off:** the machines in the cloud are always turned off when the application closes. If this computer stops answering, they turn themselves off after half an hour, and those of Proxmox after four hours. Oracle Cloud goes on counting as on a machine that turned itself off, until you open the application again and it stops it. In AWS you keep paying for the disks until you delete the lab and, if the machine turned itself off, also for its IP address until you open the application again. A machine that hangs cannot turn itself off: if this computer breaks down with an AWS lab on, check the Amazon console.
- **Deleting:** everything is written down before making it and carries the mark of its lab, and only that is deleted. If there is no connection, it is tried again until it is done, also after closing the application by force. What has the mark but is not of any lab of this computer is shown so that you can delete it.

In the cloud, a machine that is saved keeps its files but not what was running, so there are no mock exams in it.

### Exercises in your own AWS account

Some exercises happen in your own account of AWS: you make in it what they ask for. The application gives you a key that lasts for an hour and can only manage those kinds of things, and writes down what appears while the lab is open. That is what it deletes at the end. If something appeared while it was not looking, or is not yours, you say so before anything is deleted. If the region already has something that works, or can work, with a role, of a kind that the key can change, the lab is not opened: the key could be used to act with the permissions of that role. For the same reason, do not make something like that on your own while it is open.

## Network devices

**Network devices** happen in your Cisco Modeling Labs, because the license of Cisco only lets its images be used there. The application downloads none of them and gives none to anyone. It can install it on this computer from the two files that you download from Cisco: it creates a virtual machine with 8 GB of memory, turns it on when a lab needs it and off afterwards.

- **Consoles:** you enter each device by its console, with a command for your terminal. While the application checks an exercise it uses that console, and gives it back to you afterwards.
- **Points:** the simulator does not keep the memory of a device. When a lab is saved or goes back to a point, each device starts with the configuration that it had.
- **Limit:** the free edition turns on 5 devices at once, and yours count.

## Windows

The exercises with Windows ask for the ISO that the certification says, which is chosen in “Images”, and they work in Hyper-V, KVM and Proxmox VE. The first time, the application installs it by itself in a few minutes.

- **Entering:** by the desktop or by a terminal. In KVM, the desktop needs the viewer of TigerVNC (`vncviewer`). In Proxmox VE it opens in the page of the server, where you have to have entered before.
- **Evaluation:** the lab says until when it works. That of Windows 11 has to be activated through the internet from the first day, or it turns itself off every hour. The application does not activate anything.

## What has been tested

**Hyper-V and KVM:** with real machines. Those of KVM, on the computers of GitHub.

**Containers:** with real ones on Linux, with Podman and with Docker.

**Tested with Cisco Modeling Labs Free 2.11**, installed by the application in Hyper-V, with `iol-xe` routers, `ioll2-xe` switches and `alpine` computers. In KVM, in a server of yours or with other devices, it has only been tested against something that behaves like it.

**Not tested in a physical server yet:** Proxmox VE has only been tested in a server made for the tests, inside a container. If something does not work in yours, open an issue.

**AWS and Oracle Cloud, tested in real accounts:** one of AWS in Ireland and one of Oracle Cloud in Madrid, on Windows. Making, entering, grading, going back to a point, turning off and on, and deleting, also closing the application by force halfway, without leaving anything in the account. Several machines at once in Oracle Cloud, other regions, connecting from Linux, and the labs that have machines and resources of the account at once have only been tested against something that behaves like them.

**After those tests, the permissions that the AWS key needs changed.** The new ones have not been tested in a real account yet.
