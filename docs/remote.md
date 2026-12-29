<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-remote-small.svg">
  <img src="images/guide/cover-remote.svg" alt="Guide: Servers and cloud. In case your computer cannot run a lab, or you would rather not use it." width="100%">
</picture></p>

[Español](remote.es.md) · [Guide](README.md)

<p align="center">
<a href="#proxmox-ve"><img src="images/guide/card-proxmox.svg" alt="Proxmox VE. On your server, with mock exams. It costs nothing more." width="468"></a>
<a href="#cisco-modeling-labs"><img src="images/guide/card-cisco.svg" alt="Cisco Modeling Labs. Network devices only. The free edition is enough." width="468"></a>
<a href="#oracle-cloud"><img src="images/guide/card-oracle.svg" alt="Oracle Cloud. Arm machines, without mock exams. It only uses what is free." width="468"></a>
<a href="#aws"><img src="images/guide/card-aws.svg" alt="AWS. No mock exams. Amazon charges for what you use." width="468"></a>
</p>

You do it all on the **Servers and cloud** page, which explains each step and gives you what you need to copy.

**What is used first:** your computer, then your server, and the cloud only if nothing else will do. You can choose another order on the same page.

**Your keys** are only in the credential store of the system. They are not in backups or logs, and no certification receives them. Linux needs a store such as GNOME Keyring or KWallet, and `secret-tool`.

## Proxmox VE

You need version 9 or later.

1. In **Servers and cloud**, copy the script and paste it into the node's shell, as root. It creates a user, a storage and two networks just for the labs, `labs` and `labsout`. If the server already has others with those names, or changes of its network that are not applied yet, it tells you and does nothing.
2. At the end it shows the address, the token, the secret and the fingerprint. Enter them in the application.
3. Compare the fingerprint the application shows you with the one from the script. If they are different, do not go on.

To use the same server from another computer, do the same there. Each one has its own token and its own copy of the systems.

The key only manages what you have set up for the labs, and cannot see your other machines. Exercises with only a console, or with Windows, need Proxmox VE 9.1. The Windows desktop opens on the server's web page, where you must have logged in before.

## Cisco Modeling Labs

Exercises with Cisco devices run here because its license only allows its images to be used in it. The application does not download any of them or give them to anyone.

- **Install it on this computer.** Download the two CML-Free files from the Cisco page, without unpacking them, and choose their folder. The application creates a virtual machine in Hyper-V or KVM, turns it on when a lab needs it and off afterwards. It needs 8 GB of free memory and up to 40 GB of disk space.
- **Use the one you already have.** From version 2.11, with its address and its user.

When using it:

- **Connecting:** through the console of each device, with a command for your terminal. While grading, the application uses that console, and then gives it back to you.
- **Whatever you leave open is closed.** Before grading or saving, the application leaves with `exit` the sessions that you have open in the console, also with other devices by `telnet` or `ssh`, and enters again with the passwords of the exercise. Otherwise it could take the other device as this one. If you have set a password that is not the one of the exercise, it cannot enter, and tells you.
- **Its own console only.** From a device you can reach the console of another one only through a console server, and there `exit` leaves you in the same place. If you use one, close that connection yourself before grading or saving.
- **Saving or going back to a point:** each device starts with the configuration it had, because the simulator does not keep its memory. A device without a command to save, such as the computers with Alpine, keeps nothing else: the files that you leave in it are lost. If you close the application and it cannot enter a device, that one goes on from the last thing that was saved in it. The others keep what they had, and the application tells you when you open it again.
- **In a mock exam that restarts the machines:** only what you have saved in each device counts. If you leave a task and come back to it, what you had done is already saved.
- **Limit of the free edition:** 5 devices on at once, counting yours.

## Oracle Cloud

It only uses what your account has for free: 2 processors, 12 GB of memory, 200 GB of disk and 5 disk copies, **shared by all the labs and everything else in the account**. Before creating or turning on anything it asks how much is taken, and what does not fit is not created.

- A lab that is off still counts until you delete it.
- The free hours are for 2 processors on all the time. The application does not know what the account used earlier in the month.
- Labs that need more, a machine on two networks, machines inside others or IPv6 cannot run here, and the application says why.

## AWS

> **Caution. Amazon charges you for what you use.** Use an account just for this: the key can change everything the account has in the services your certifications use. Delete the labs when you finish.

- **Before anything is created** you see what it costs in your region, on and off, and you have to accept it. If something changes later or the price goes up, you are asked again.
- **What cannot be known:** if the certification creates anything else in your account, you see all of it first, but you have to look up its price on the Amazon page.
- **While it exists,** whatever keeps costing money is always in sight in the top bar.
- **Limit per month:** it is 5 dollars at first, and you change it in **Servers and cloud**. The application counts what the machines that are on and the disks cost, tells you at 80% and, when it is reached, shuts the machines down and does not turn on or create any more. Disks keep costing money until you delete the lab.
- **What the limit does not count:** recovery points, traffic, what you create in the account yourself and machines whose price was not known. For that, also create a budget with a notice by email in the Amazon console, which is free.
- **Only one region:** the permissions you copy only allow changes in the region you choose when you connect.
- **What does not run here:** labs with machines inside others, with IPv6, or with addresses that Amazon does not let be together. The application says why before you start.

### Exercises in your own account

In some exercises you create the resources in your account yourself:

1. The application gives you a key that lasts one hour and can only manage the kinds of resources in the exercise.
2. While the lab is open, it writes down what appears. That is what it deletes at the end.
3. If something appeared while it was not looking, or is not yours, you say so before anything is deleted.

If you open another lab that can create the same kinds of resources in the account, the key of the first one is closed: with both open, nobody would know which one something belongs to. What you had created in it stays. Entering it again, or starting one of its exercises, opens it and closes the other one. If you have used the key a short while ago, changing labs or deleting one can take a minute more, which is what Amazon can take to show something new.

If the region already has something that works, or can work, with a role, and it is of a kind that the key can change, the lab does not open: the key could be used to act with the permissions of that role. For the same reason, do not create something like that yourself while it is open.

## What happens when you close, and if something fails

| | When you close the application | If your computer stops responding | What still counts or costs |
| --- | --- | --- | --- |
| **Proxmox** | They are saved, unless you choose to keep them on | They shut themselves down after 4 hours | Nothing |
| **Oracle Cloud** | They are always shut down | They shut themselves down after half an hour | Oracle counts them as on until you open the application again |
| **AWS** | They are always shut down | They shut themselves down after half an hour | The disks, until you delete the lab. If the machine shut itself down, also its IP address, until you open the application again |

> **Warning.** A machine that has hung cannot shut itself down. If your computer breaks down with an AWS lab on, check the Amazon console.

**When deleting,** only what carries the mark of the lab is deleted. If there is no connection, it is tried again until it is done, even after killing the application. Whatever carries the mark but does not belong to any lab on this computer is shown so that you can delete it.

In the cloud, a saved machine keeps its files, but not what was running.

## What has been tested

| Environment | Tested for real | Only against something that behaves like it |
| --- | --- | --- |
| **Proxmox VE** | On a server made for the tests, inside a container | A physical server is untested. If something does not work on yours, open an issue |
| **Cisco Modeling Labs** | CML-Free 2.11 installed by the application in Hyper-V, with `iol-xe`, `ioll2-xe` and `alpine` | In KVM, on a server of yours or with other devices |
| **Oracle Cloud** | One account in Madrid, from Windows | Several machines at once, other regions and from Linux |
| **AWS** | One account in Ireland, from Windows | Other regions, from Linux, and machines and account resources at once |

In both clouds we have tested creating, connecting, grading, going back to a point, shutting down, turning on and deleting, also killing the application halfway, without leaving anything in the account. In AWS, also creating resources of the account, the limit per month and what its key cannot do.
