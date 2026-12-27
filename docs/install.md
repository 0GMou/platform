<picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-install-small.svg">
  <img src="images/guide/cover-install.svg" alt="Guide: Install. Download it, open it and it appears in your browser." width="100%">
</picture>

<p align="center">

[Español](install.es.md) · [Guide](README.md)

</p>

<p align="center">
<a href="https://github.com/0GMou/platform/releases/latest/download/platform-windows-x86-64.msi"><img src="images/guide/card-windows.svg" alt="Download for Windows. .msi installer" width="468"></a>
<a href="https://github.com/0GMou/platform/releases/latest/download/platform-linux-x86-64.tar.gz"><img src="images/guide/card-linux.svg" alt="Download for Linux. .tar.gz file" width="468"></a>
</p>

## On Windows

1. Download `platform-windows-x86-64.msi` from the [latest version](https://github.com/0GMou/platform/releases/latest).
2. Open it and follow its steps.
3. Open the application from the Start menu. It appears in your browser.

> [!NOTE]
> The program is not signed yet, so Windows may warn you that it does not recognize it. What to do is in [Windows does not open the program](problems.md#windows-does-not-open-the-program).

## On Linux

1. Download `platform-linux-x86-64.tar.gz` from the [latest version](https://github.com/0GMou/platform/releases/latest).
2. Unpack it and run `./install.sh` as your own user, without `sudo`.
3. Open the application from the menu of your desktop. It appears in your browser.

## Update

When there is a new version, the application says so in **Home**. Install it on top, with the same steps. Your progress is kept.

Certifications are updated separately, from the application itself. In **Settings** you choose whether they update on their own.

## Where your data is

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

To take your progress to another computer, use **Settings**, **Save a backup**, and on the other one **Restore a backup**. It is a single file, without keys or the material of the certifications, which is downloaded again.

## Uninstall

1. In the application, choose **Settings**, **Delete everything**. It deletes the labs on this computer, on your server and in the cloud, and then your data. **It cannot be undone:** if you want to keep your progress, save a backup first.
2. Uninstall the program. On Windows, from **Settings**, **Apps**. On Linux, with `~/.local/opt/learning-platform/install.sh --uninstall`.

> [!WARNING]
> If you skip the first step, your progress stays in the data folder in case you come back. But the machines of your labs also stay where they are, and those in the cloud may keep costing money.

If the application gave your user permission to use Hyper-V, **Delete everything** also takes it back, and Windows asks you about it. `platform --erase` does the same as **Delete everything** without opening the application.

## Direct download or Microsoft Store

The direct download is the main one. The application will also be in the Microsoft Store, for those who prefer to install it from there. It is the same program, with these differences:

| | Direct download | Microsoft Store |
| --- | --- | --- |
| Updates | By installing the new version | Automatic |
| Setting up Hyper-V | The application does it, if you want | By hand, with [these steps](prepare.md#hyper-v) |
| Cutting off internet for the whole computer during a mock exam | Yes | No, only for the machines |
| Data folder | `%LOCALAPPDATA%\learning-platform` | `%USERPROFILE%\.learning-platform` |

Each one has its own data. To move from one to the other, save a backup and restore it in the other.

<br>

<p align="center">
<b>Next</b><br><br>
<a href="start.md"><img src="images/guide/card-start.svg" alt="Your first lab. From zero to a graded exercise" width="468"></a>
</p>
