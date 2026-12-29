<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-labs-small.svg">
  <img src="images/guide/cover-labs.svg" alt="Guide: Use the labs. Go in, try things, go back and continue another day." width="100%">
</picture></p>

[Español](labs.es.md) · [Guide](README.md)

## What happens when you start an exercise

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/how-labs-work-small.svg">
  <img src="images/guide/how-labs-work.svg" alt="A screen, marked with a 1, connected by a cable to a group of three machines with their own network, marked with a 2. The application, marked with a 3, reaches the machines another way" width="100%">
</picture></p>

1. **You connect from your terminal**, with the command the application gives you.
2. **The machines are on their own network.** They are created for the exercise and deleted with the lab.
3. **The application looks at them another way**, without using that network. That is why it can grade even if you have left it broken.

## The page of the lab

Open it with the **Lab** link of the exercise, or from **Labs**. Besides the machines, it has:

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/lab-small.webp">
  <img src="images/guide/lab.webp" alt="Three numbered parts of the page of a lab: the recovery points, the networks and the Delete the lab button" width="100%">
</picture></p>

1. **Recovery points.** Choose **Create a point** before trying something delicate, and **Go back to this point** if it goes wrong. Whatever you did after it is lost.
2. **Networks.** Which machine is on each one, and with which address.
3. **Delete the lab.** It frees up the disk: its machines, points and networks are deleted.

## Stop and continue

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/stop-small.svg">
  <img src="images/guide/stop.svg" alt="Save and stop: it stops using memory. When you return, everything is still running where it was. Shut down: like a computer: the disks are kept, but not what was running. Start again: back to the start of the exercise. You lose what you have done in it." width="100%">
</picture></p>

When you close the application, labs are saved on their own. In **Settings** you can keep them on.

## Practices that change

Some certifications draw their practices. Each one links several exercises, and the next one continues on the same machines. If you skip one that another needs, the application leaves it solved.

- **Another practice** creates a new lab, with other exercises and other values.
- **Repeat the practice** creates the same one again.

## When not everything fits

Several labs can be on at once. Each machine gets up to the ideal amount its certification declares, and never less than the minimum. What goes above the minimum always leaves a quarter of your computer's memory free, for your other programs. If another lab needs memory, the others give up what they are not using.

If it still does not fit, the application says how much is missing and lets you choose which lab to save. In **Settings**, **Memory to keep free** sets some aside for your computer.

## Networks and internet

A lab cannot see the others, nor your computer, nor your network. That is why you can have two with the same addresses, except with Docker.

If the certification asks for internet, its machines go out without seeing anything else, except to ask your computer for their address and for internet names. In Hyper-V they do it through the `Default Switch` network, and in KVM through the application itself. No NAT network and no firewall is created or changed.

## Special cases

**You only have the console.** Some exercises leave a machine that does not start or that nobody can get into. Then the page gives you the command for its console: what its screen would show from the moment it is turned on, with the boot menu. If nothing appears, press Enter. To leave, press `Ctrl+]`. There are consoles in Hyper-V, KVM and Proxmox.

**You enter by the console.** Network devices, and Linux systems that nobody prepares, have no other way in. The page gives you the same command and, for a Linux system, the user and the password that it comes with. Before grading, the application ends the session that you have open in it, and enters with the passwords of the exercise.

**You change your password in Windows.** What is checked as your user goes on working, except what needs that password: reaching other machines as you, or opening what Windows protects with it. If your account ends up locked or disabled, nothing can be checked as your user until you put it back as it was.

**A machine has others inside.** In KVM and Proxmox, what it had running cannot be saved. When you save the lab or create a point, that machine turns off, and then it starts again. What is in its disk is still there.

**The programs you use are checked.** Only in some exercises, and you are told beforehand. The machines write down when you use the ones that the exercise asks about, with everything you type after their name. What the system, its scheduled tasks or the session when it opens start by themselves does not count. That record does not leave the lab and is deleted with it. If the record is not whole, for example because you have turned off the audit of the system or cleared its logs, what cannot be known does not count as right, and the result says why. A network device writes nothing down: the exercise says so before you start, and what it asks about programs does not count there.

<br>

<p align="center">
<b>Next</b><br><br>
<a href="exams.md"><img src="images/guide/card-exams.svg" alt="Take a mock exam. The clock, cutting off internet and handing in" width="468"></a>
</p>
