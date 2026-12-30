<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-problems-small.svg">
  <img src="images/guide/cover-problems.svg" alt="Guide: Solve problems. Search this page for part of the message you see." width="100%">
</picture></p>

[Español](problems.es.md) · [Guide](README.md)

<p align="center">
<a href="#when-opening-the-application"><img src="images/guide/card-opening.svg" alt="When opening the application" width="308"></a>
<a href="#when-starting-a-lab"><img src="images/guide/card-starting.svg" alt="When starting a lab" width="308"></a>
<a href="#when-doing-an-exercise"><img src="images/guide/card-doing.svg" alt="When doing an exercise" width="308"></a>
<a href="#with-your-own-image"><img src="images/guide/card-image.svg" alt="With your own image" width="308"></a>
<a href="#with-a-server-or-the-cloud"><img src="images/guide/card-server.svg" alt="With a server or the cloud" width="308"></a>
<a href="#with-your-data"><img src="images/guide/card-data.svg" alt="With your data" width="308"></a>
</p>

If something has failed, **Activity** keeps every operation with its technical detail.

## When opening the application

### Windows does not open the program

It is not signed yet, so Windows does not recognize it. In the warning, choose **More info** and **Run anyway**. If the computer has Smart App Control of Windows 11 turned on, it may block the program without giving you that option.

If it used to open and no longer does, open its installer again: it puts its files back. You can also uninstall it, from **Settings**, **Apps**. Either way your progress and your labs stay.

### “Open the application from your computer”

You opened the page from a bookmark or an old tab. Start the application and it will open by itself.

## When starting a lab

| Message | What to do |
| --- | --- |
| **Hyper-V is not available on this computer** | Choose **Set up Hyper-V** or follow [the steps by hand](prepare.md#hyper-v). The Home edition does not have it |
| **Your user cannot use Hyper-V** | Sign out of Windows and back in. If nothing changes, do [the second step](prepare.md#hyper-v) |
| **It was already set up**, and it does not work | Restart the computer. If nothing changes, turn on processor virtualization in the BIOS |
| **KVM or QEMU is missing** | Follow [the KVM steps](prepare.md#kvm) and check virtualization in the BIOS |
| **Your user cannot use KVM** | Do steps 2 and 3 [of KVM](prepare.md#kvm), log out and back in |
| **Creating containers requires Podman or Docker** | Install one of them, or open it if you already have it. With Docker on Linux, your user has to be in the `docker` group: see [Containers](prepare.md#containers) |
| **This lab was made with Docker, which is not responding now** (or with Podman) | Each lab stays in the one that made it: open that one to use the lab. If Docker is already open on Linux, your user is not in the `docker` group: see [Containers](prepare.md#containers). If it is no longer installed, the lab can only be deleted |
| **There is not enough free memory** | Save another lab, close programs or lower **Memory to keep free** in **Settings** |
| **There is not enough free space on the disk** | Delete labs you do not use and, in **Images**, the ones that are unused |
| **Hyper-V cannot provide it: its “Default Switch” network is missing** | It is the network through which Hyper-V gives internet. Restart the computer so that Windows creates it again |
| **Another network on this computer already uses the same addresses** | With containers, delete the other lab that uses them |

## When doing an exercise

| What happens | What to do |
| --- | --- |
| **I cannot copy the command** | If the browser does not allow it, the page shows it already selected: press `Ctrl+C` |
| **The OpenSSH client is missing** | Install it. On Windows it is in **Settings**, **Optional features** |
| **A machine is not responding** | In the lab, choose **Restart**. If that is not enough, go back to a point or **Start again** |
| **A saved lab does not turn on again** | After some updates of the computer, what its machines had in memory can no longer be recovered. Choose **Shut down** and then **Turn on**: the disks are kept, and only what had not been written to them is lost |
| **A machine is missing** | Someone deleted it from outside. Delete the lab and start again |
| **The console shows nothing** | Press Enter. If the application is grading, wait until it gives it back to you |
| **An objective is not achieved and I think it is right** | **See why** shows what was expected and what was found. If the exercise is wrong, use **Report a mistake**, in **About** in the certification |

## With your own image

| Message | What to do |
| --- | --- |
| **This is an installation ISO** | That certification does not know how to install it. Choose the virtual machine disk (`.qcow2`, `.vhdx`, `.vhd` or `.raw`), which is usually on the same page |
| **The file is compressed** | Extract it and choose the disk inside it |
| **The certification does not accept this file** | Download exactly the version it asks for |
| **Your disk has changed or is no longer where it was** | Choose it again in **Images** |

## With a server or the cloud

| Message | What to do |
| --- | --- |
| **The system’s credential store is not responding** | On Linux, install GNOME Keyring or KWallet, and `secret-tool` |
| **The key is missing a permission** | In Proxmox, paste the script again. In the cloud, copy the permissions again. Both are in **Servers and cloud** |
| **The server has left a machine locked** | It happens if the server goes off while it does something with the machine. Copy the command in the technical details, and run it in the shell of the server |
| **The server’s certificate is not the one you accepted** | Compare the fingerprint again. If you do not recognize it, do not go on |
| **The cloud does not accept the key** | If you have just created it, wait a few minutes and try with the same one |
| **The clock of this computer is wrong** | Set the date, the time and the time zone of the system. The key is good |
| **Oracle has no Arm machines available** | Try later. It does not depend on your account |
| **It does not fit in your account’s free tier** | Delete another lab: one that is off still counts |
| **The record of what this lab has in your account is damaged** | Delete the lab: its machines are deleted and its key is closed. Then delete what you created for it in the console of the cloud, and choose **Forget it without deleting it** |
| **There are other labs** | They belong to another computer of yours, or are leftovers that may cost money. Choose **Delete** only if they are leftovers |

## With your data

**I broke something, or I want to go back.** The application saves automatic backups. They are in **Settings**, **Backup**.

**“Your data is from a newer version”.** You have installed an older version than the one you were using. Install the [latest](https://github.com/0GMou/platform/releases/latest).

## If it is not here

[Open an issue](https://github.com/0GMou/platform/issues), in English or Spanish, with the message, its technical detail and the version, which is in **Settings**. First check that there is nothing private in it. If it is a security problem, report it [in private](../SECURITY.md).
