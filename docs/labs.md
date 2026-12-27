# Use the labs

[Español](labs.es.md) · [Guide](README.md)

## What happens when you start an exercise

<img src="images/guide/how-labs-work.svg" alt="A screen, marked with a 1, connected by a cable to a group of three machines with their own network, marked with a 2. The application, marked with a 3, reaches the machines another way" width="100%">

1. **You connect from your terminal**, with the command the application gives you.
2. **The machines are on their own network.** They are created for the exercise and deleted with the lab.
3. **The application looks at them another way**, without using that network. That is why it can grade even if you have left it broken.

## What you have at hand

<img src="images/guide/lab.webp" alt="Three numbered parts of the page of a lab: the machines, the recovery points and the networks" width="100%">

1. **Machines.** Copy the access command and paste it into a terminal.
2. **Recovery points.** **Create a point** before trying something delicate, and **Go back to this point** if it goes wrong. Whatever you did after it is lost.
3. **Networks.** Which machine is on each one, and with which address.

| To | Choose | What happens |
| --- | --- | --- |
| Continue another day | **Save and stop** | It stops using memory and picks up where it was |
| Turn it off like a computer | **Shut down** | The disks are kept |
| Go back to the beginning of the exercise | **Start again** | You lose what you have done in it |
| Free up disk space | **Delete the lab** | Its machines, disks, points and networks are deleted. Your results are kept |

When you close the application, labs are saved on their own. In **Settings** you can keep them on.

## Practices that change

Some certifications draw their practices. Each one links several exercises, and the next one continues on the same machines. If you skip one that another needs, the application leaves it solved.

- **Another practice** creates a new lab, with other exercises and other values.
- **Repeat the practice** creates the same one again.

## When not everything fits

Several labs can be on at once. Each machine gets up to the ideal amount its certification declares, and never less than the minimum. If another lab needs memory, the others give up what they are not using.

If it still does not fit, the application says how much is missing and lets you choose which lab to save. In **Settings**, **Memory to keep free** sets some aside for your computer.

## Networks and internet

<img src="images/guide/how-networks-work.svg" alt="Two labs, marked with a 1 and a 2, and your computer, marked with a 3, separated from each other" width="100%">

A lab (1) cannot see another one (2), nor your computer or your network (3). So you can have two with the same addresses, except with Docker.

If the certification asks for internet, its machines go out without seeing anything else, except to ask your computer for their address and for internet names. In Hyper-V they do it through the `Default Switch` network, and in KVM through the application itself. No NAT network and no firewall is created or changed.

## Special cases

**You only have the console.** Some exercises leave a machine that does not start or that nobody can get into. Then the page gives you the command for its console: what its screen would show from the moment it is turned on, with the boot menu. If nothing appears, press Enter. To leave, press `Ctrl+]`. There are consoles in Hyper-V, KVM and Proxmox.

**The programs you use are checked.** Only in some exercises, and you are told beforehand. The machines write down the ones you run, with everything you type after their name. That record does not leave the lab and is deleted with it.

---

Next: **[Take a mock exam](exams.md)**
