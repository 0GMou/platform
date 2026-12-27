# Install, update and uninstall

[Español](install.es.md) · [Back to the README](../README.md)

No version has been published yet: the first one will be 1.0. Until then, [build the application](development.md#build).

**If Windows does not open the program.** It is not signed yet. If the computer has Smart App Control of Windows 11 turned on, it may block the program even if you have built it yourself.

## Where your data is

| System | Data folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

## Uninstall

Before taking it out, choose **Settings**, **Delete everything**: it deletes the labs of this computer, of your server and of the cloud, and then everything else. If you only take the program out, your progress stays in the data folder, and the machines of your labs where they are. `platform --erase` does the same without opening it.

## Direct download or Microsoft Store

These will be the two ways to install it:

It is the same program, with the same code. The direct download is the main one, and the Store is for whoever prefers to install it from there:

| | Direct download | Microsoft Store |
| --- | --- | --- |
| Updates | Installing the new version | Automatic |
| Prepare Hyper-V | The application, if you want | By hand, with [these steps](labs.md#hyper-v) |
| Cut the internet of the whole computer in a mock exam | Yes | No, only that of the machines: the Store does not admit programs that ask for the permission of an administrator |
| Data folder | `%LOCALAPPDATA%\learning-platform` | `%USERPROFILE%\.learning-platform` |

Each one has its own data. To go from one to the other, save a copy in **Settings** and restore it in the other one.
