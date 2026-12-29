# Privacy

[Español](PRIVACY.es.md)

The application collects nothing about you, has no accounts of its own and sends nothing to its authors. Your progress, your answers and your settings are only on your computer.

It only connects to others for what you ask it to do, and to know whether there is a new version:

| With | When | What it receives |
| --- | --- | --- |
| The catalogs that you link, such as those of GitHub | When opening the application, if you link one or if you check for updates | Your IP address, as with any page |
| GitHub, to know whether there is a new version of the application | When opening the application, except the one of the Microsoft Store | Your IP address |
| Who offers the system of a lab: its download page or its registry of containers | The first time that you do an exercise with that system | Your IP address |
| GitHub, from where the SSH server of Microsoft is downloaded | The first time that you do an exercise with Windows | Your IP address |
| Your Proxmox server | If you connect it | Your key, and what the labs need |
| Your Cisco Modeling Labs | If you connect it | Your user and password, and what the labs need |
| Cisco, from the Cisco Modeling Labs installed on this computer | If you install it, while it is on | The statistics of use that the program sends. In the free edition [they cannot be turned off](https://developer.cisco.com/docs/modeling-labs/2-9/cml-free/) |
| Ubuntu and Docker, from where what Cisco Modeling Labs asks for is downloaded | If you install it on this computer | Your IP address |
| Your account in a cloud | If you connect it | Your requests, signed with your key, and what the labs need |
| `checkip.amazonaws.com` | If you make labs in a cloud | Your IP address: only it will be able to enter your machines |

- **Keys:** they are only in the credential store of your system. No certification receives them.
- **Programs that you use in a lab:** if an exercise checks them, it says so before. Only the ones that it asks about are recorded, although the system of the machine can write others in its own logs. All of it stays in the lab and is deleted with it, except what the result says of them, which is kept on your computer with your progress.
- **Certifications:** their labs run what their authors have written, inside the machines of the lab. If a certification asks for internet, those machines can connect with others.
- **Delete it:** in **Settings**, **Delete everything**.

If you install it from the Microsoft Store, Microsoft can also collect data, as with any application of its store. It is explained in its [privacy statement](https://privacy.microsoft.com/privacystatement).
