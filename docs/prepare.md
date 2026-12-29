<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-prepare-small.svg">
  <img src="images/guide/cover-prepare.svg" alt="Guide: Set up your computer. Labs run on what your system already knows how to use." width="100%">
</picture></p>

[Español](prepare.es.md) · [Guide](README.md)

<p align="center">
<a href="#hyper-v"><img src="images/guide/card-hyperv.svg" alt="Hyper-V. Windows Pro, Enterprise or Education" width="308"></a>
<a href="#containers"><img src="images/guide/card-containers.svg" alt="Containers. Windows or Linux, with Podman or Docker" width="308"></a>
<a href="#kvm"><img src="images/guide/card-kvm.svg" alt="KVM. 64-bit Linux (x86-64)" width="308"></a>
</p>

Windows Home does not have Hyper-V: use containers, [a server or the cloud](remote.md).

Processor virtualization must be turned on in the BIOS. Cisco network devices are a separate matter, in [Servers and cloud](remote.md#cisco-modeling-labs).

## Hyper-V

**With a button.** When a lab needs it, the application offers to **Set up Hyper-V**. Accept the Windows prompt and do what it asks at the end: sign out or restart.

**By hand.** In PowerShell, **as administrator**:

1. Turn Hyper-V on.

   ```powershell
   Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All
   ```

2. Let your user use it.

   ```powershell
   Add-LocalGroupMember -SID S-1-5-32-578 -Member $env:USERNAME
   ```

3. Restart the computer.

> **Warning.** The second step is a broad permission: the programs you open will be able to manage virtual machines and disks almost like an administrator. If the computer is not yours, ask first.

## KVM

You need QEMU 7.2 or later, its UEFI firmware and OpenSSH. You only do this once. The commands are for Debian and Ubuntu:

1. Install QEMU.

   ```sh
   sudo apt install qemu-system-x86 qemu-utils ovmf openssh-client
   ```

2. Let your user use it.

   ```sh
   sudo usermod -aG kvm $USER
   ```

3. Load the channel to the machines, now and at every start.

   ```sh
   echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf && sudo modprobe vhost_vsock
   ```

4. Log out and back in.

## Containers

Install Podman or Docker. A container starts in a moment and takes up very little, but it is not a complete machine:

- **Docker on Linux:** it only answers the users of the `docker` group. To add yours, run `sudo usermod -aG docker $USER`, log out and back in ([steps of Docker](https://docs.docker.com/engine/install/linux-postinstall/)). **Being in that group is the same as being an administrator.** Podman does not need it.
- **It is not enough for everything.** It has no system services, no disks of its own and no record of the programs you use. An exercise that needs them asks for a machine, and so do mock exams.
- **When it is saved** it keeps its files, but not what was running.
- **Internet:** only on Linux with Podman, `ip` and `nsenter`, because with Docker it would see your network.
- **Addresses:** with Docker, two labs cannot use the same ones at once.
- **If you have both:** new labs are made with Podman, and those you already have stay in the one that made them.
- **On Windows:** both work inside a virtual machine, and labs only have its memory and processors. If you have limited them, it is in `.wslconfig` or in the settings of the program.

## Exercises with Windows

1. Download the ISO that the certification asks for.
2. In **Images**, select it with **Choose your own disk**.
3. Start the exercise. The first time, the application installs Windows by itself, in a few minutes.

They work on Hyper-V, KVM and Proxmox VE. You connect through the desktop or a terminal. On KVM, the desktop needs the TigerVNC viewer (`vncviewer`).

The lab says how long the evaluation lasts. The Windows 11 one has to be activated over the internet from the first day, or it shuts down every hour. The application does not activate anything.

## What has been tested

| Environment | With what |
| --- | --- |
| Hyper-V | Real machines |
| KVM | Real machines, on GitHub's computers |
| Containers | Real ones, on Linux, with Podman and with Docker |

The rest is in [Servers and cloud](remote.md#what-has-been-tested).

<br>

<p align="center">
<b>Next</b><br><br>
<a href="labs.md"><img src="images/guide/card-labs.svg" alt="Use the labs. Saving, going back, memory and networks" width="468"></a>
</p>
