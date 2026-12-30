# Changes

[Español](CHANGELOG.es.md)

## 1.0.0

First version with a download.

- **Your data:** the backup is also made while you use the application, and if something is damaged it says so at the top until it is solved. Another one is made before a new version changes your data. It only uses folders of its own, and does not delete what it has not created.
- **What costs money:** you see everything that a certification is going to create in your account, and you are asked again if it changes. AWS has a spending limit per month, which is 5 dollars at first: when it is reached, the machines are turned off. Its key needs new permissions: copy them again in “Servers and cloud”.
- **Mock exams that cannot be graded:** they can be finished without losing what is already graded.
- **Hyper-V:** it explains which permission it gives to your user, and takes it back when you delete everything or uninstall.
- **Labs of another version:** they are shown and can be deleted.
- **Messages:** those of something that has failed stay until you close them.
- **New versions:** the application says in Home when there is one, and you decide whether to install it.
- **Without a mouse and in low windows:** the menu can be skipped, the edges of what can be pressed are clearer, and “Settings” is always in sight.
- **Network devices:** labs with routers and switches of Cisco, in your Cisco Modeling Labs, which the application can install on this computer from what you download from Cisco. You enter by their console, and the application configures and checks them by it. The format is ready for those of other brands.
- **Your own images:** in “Images” you can use a disk of yours, with whatever Linux you have, instead of the one that the certification downloads. It is checked before being used, and a certification can say which files it admits, by their SHA-256. They work in Hyper-V, KVM and Proxmox, and not in containers or in a cloud.
- **Systems from their ISO:** if the certification says how, the installation ISO of a system of the Red Hat family is enough. The application installs it by itself once, without a network, and uses that disk in every lab. If the installer fails or stops by itself, as can happen with a very busy computer, it tries once more. In Hyper-V and KVM.
- **Machines with Windows:** exercises with Windows Server and Windows 11, alone or in a domain, in Hyper-V, KVM and Proxmox VE. You give the ISO and the application installs it by itself, without asking for any key. You enter by the desktop or by a terminal, and the lab says when an evaluation stops working.
- **Labs that take long to prepare:** if the certification asks for it, they are prepared once and the next ones begin from there, as with a cluster that is already set up. What is kept can be seen and deleted in “Images”. In Hyper-V and KVM.
- **What only you have:** a certification can ask you for the key of a subscription, for example. It is kept in the key store of the system, only its labs receive it, and it does not appear in the records. Deleting a lab gives back what it had in your account.
- **Machines and cloud in the same lab:** an exercise can have machines and resources in your AWS account, and grade both sides. Not in mock exams yet.
- **Machines that do not start:** exercises to recover a lost password or to repair a start, in which you only have the console of the machine, in your own terminal. In practice and in mock exams, with Hyper-V, KVM and Proxmox. If you already had a Proxmox server connected, run its script again.
- **Machines installed by the network:** an exercise can have an empty machine that starts by the network, for you to prepare the server that installs it. With Hyper-V, KVM and Proxmox.
- **Format 1.0:** it is the first stable one. Certifications written for an earlier format have to be adapted.
- **Practices that are never memorized:** a certification can have a battery of exercises for each topic, and each practice links some of them at random, with other values. Those that you have done fewer times go first, what you skip is left solved for the next one, and you can repeat a practice as it was. Mock exams also draw as many tasks of each topic as the real one has, and always about as long and as hard. Tests take some questions each time.
- **Exercises with an answer:** they can ask you to write what you find out inside the machines. In practice you are told if it is right, and in a mock exam not until the end.
- **Penalty of a mock exam:** each one can say what a wrong answer takes away, as a part of its points. A question left blank never takes anything away.
- **Systems with BIOS:** a machine can use one that does not start with UEFI. In Hyper-V, KVM and Proxmox.
- **Links without addresses:** some exercises can leave the addresses of a network up to you. Not in containers nor in a cloud.
- **Exercises in your account:** they can begin with something already made, and go on from another exercise.
- **Mock exams on the same machines:** the exercises of a scenario can happen in the same ones, as in the exams with a single environment.
- **Mock exams by parts:** each one can have its time, a rest after it, a minimum score and its own questions of each topic.
- **Questions:** answers with a number and its margin, gaps to complete, areas of an image, options that are worth a part and cases with several questions together.
- **Lessons:** videos and sounds with subtitles, notices, files to download and links to any other part.
- **Official syllabus:** how far you are in each point, and how you did in it in a mock exam. When you fail an objective, what to review.
- **Clock of the mock exams on Linux:** it is also in a window above the others, which you can move. It needs a desktop with X11 or with XWayland, such as GNOME.
- **Automation:** an exercise can be checked in machines that have just been prepared, to know that what you wrote does it. Then you get everything back as you left it. In a container or in a cloud, the other machines are not touched, so that what you have running in them goes on.
- **Pages of the machines:** a button opens in your browser those that a lab offers, even if it has no internet.
- **Authors:** what you save in the folder of your catalog is seen at once, with its mistakes. Each exercise can be tried with its solution, from its page or all of them with `--test`, which also does it after each one that can go before it.
- **Installer of Windows:** it is now an MSI, made with what Windows already has. The application prepares Hyper-V, with a button, when a lab needs it.
- **Program of the machines:** the one that answers the application from inside is now a single small program for Linux and Windows. It no longer needs Python, nor Windows to compile it in its first start.
- **Less code of others:** one in four of the libraries that the program contained are gone, and it is built with fixed versions of official sources.

Fixed after trying the application with certifications made to break it:

- **Hangs:** a certification could leave the application without answering or without memory. The format now has limits, far above what a real one needs.
- **Scores:** exams that are passed when left blank or that cannot be passed are rejected, and so are right answers that cannot be written.
- **Catalogs:** a badly made entry no longer hides the others, and the application says which ones it cannot read.
- **What a certification asks for:** if its license, its labs or its images do not match what the catalog said once it is downloaded, it is not installed.
- **Networks:** a lab cannot use reserved addresses, such as those of the computer itself.

Fixed after trying the labs in real accounts of AWS and Oracle Cloud:

- **AWS, turning on:** a machine could turn on without an address, or not be found just after being made.
- **AWS, points:** two points saved in a row failed, and a disk deleted while it was being copied stayed in the account for hours.
- **Oracle Cloud, points:** a lab with a second disk could not go back to a point, nor start an exercise again if you had saved one of your own.
- **Oracle Cloud, turning off:** a machine that turns itself off is recovered when it is needed. The quotas of the account also limit the whole region, so copy them again if you had already connected it.
- **Connecting Oracle Cloud:** you copy and paste in its web, as in AWS, without running any script. The steps are in “Servers and cloud” and, if something is missing, the application says which one to check.

A certification that is already installed and does not respect the new limits is shown with its mistakes.

Fixed after closing it, unplugging it and filling its disk in the worst moments:

- **Opening it again:** closing it by force while a mock exam was being graded, or restoring a damaged backup, could leave it unable to open.
- **Power cuts:** a certification that had just been installed could be left empty, and the machines of a lab without anyone to delete them.
- **Damaged files:** the machines of a lab whose record cannot be read are found and deleted. A damaged backup is rejected before changing anything.
- **Proxmox:** making a lab failed, as if the key had no permission, if another one was being deleted in the same server at that moment.
- **Entering after a forced close:** if the application was killed while a mock exam changed task, its machines did not let you in for up to a minute, or until they were restarted in the case of network devices. Now they open when it starts again.
- **Clock of the computer:** changing it during a mock exam neither gives nor takes time.
- **Full disk:** a mock exam whose time ends without room in the disk is handed in when there is some again. If it fills up while its machines are got ready, that wait takes no time. In Hyper-V, a lab that runs out of room says so and goes on where it was when there is some again, and going back to a point without room no longer breaks it.
- **Disks in use:** if another program has a disk of a Hyper-V lab open, turning it on or off, or going back to a point, says so and changes nothing.
- **Starts that do not end:** once in a while Hyper-V does not get to turn on a machine. In the exercises with only a console that counted as a start that you had not repaired. Now it is turned off and on again before saying so.
- **Mock exams:** while one is open, the answers of what you practised in its certification cannot be looked up. Starting it twice at once no longer brings the internet back.
- **Backups:** with the clock wrong for a while, the daily ones stopped being made.
- **Other programs:** a web server of yours in this same computer could close the session of the application in your browser.

Fixed after reviewing the known bugs of the libraries:

- **Uploads to Proxmox:** if the file became shorter while it was sent, the upload never ended.
- **Slow connections:** with IPv6 badly set up, or if Windows could not ask whether a certificate is revoked, a catalog or an image could seem offline.
- **Terminal of a machine in a cloud:** in Windows it could stay open after finishing.
- **Backups:** some marks with decimals came back with a tiny difference.
- **Images:** a TAR that ends before its disk is rejected, instead of giving an incomplete disk.

## 0.9.0

Security review, installers and a complete author kit.

- **Oracle Cloud:** the exercises with machines, in your account, on Arm processors and only with what it has for free. What does not fit in it is not made. It has not been tested in a real account yet, only against something that behaves like it.
- **Installer of Windows:** it closes the previous version saving its labs, prepares Hyper-V if you want, and warns before uninstalling if there are labs left.
- **Installer of Linux:** for your user, without being administrator.
- **Microsoft Store:** the same program in its package. None of the three has been published yet.
- **Delete everything:** in Settings, before uninstalling. It deletes the labs wherever they are, also those of an unfinished mock exam, the images, the keys and your progress.
- **Author kit:** a complete example, the whole guide in a single text for an AI, and the way to try a certification before publishing it. It is in [standard](https://github.com/0GMou/standard/blob/main/author-kit/guide.md).

Fixed in the security review:

- **Orders in your computer:** with Podman on Linux, a malicious certification could run orders outside its container by means of the address of a machine.
- **Backups:** a manipulated copy could make the application write or delete in other folders when restoring it.
- **Other users of the computer:** on Linux they could enter the application while it was open. The folders of the data are now only yours.
- **Images:** a disk that depends on another file of the computer is rejected, and one that would fill the disk when it is unpacked is not finished.
- **Limits:** for what a page sends without permission, for what a machine answers and for the programs of a container.

The labs of 0.8 still work.

## 0.8.0

Labs on other computers: a server of Proxmox VE, or an account of AWS.

- **Proxmox:** the same exercises and mock exams, on your server. A script prepares it once, and the key of the application cannot see anything else there.
- **AWS:** the exercises with machines, in networks of their own. The price is asked to Amazon and nothing is made until you accept it. It has not been tested in a real account yet, only against something that behaves like it.
- **Your account:** some exercises are done in the account itself, with a key that lasts for an hour. The application grades what you make and deletes it at the end, and nothing else.
- **Keys:** in the credential store of the system, and nowhere else.
- **Nothing left on:** what is deleted is tried again until it is done, also after a forced close or without connection. The machines turn themselves off if this computer stops answering, and the remains of other labs are shown so that you can delete them.
- **Servers and cloud:** a new page to connect them and to choose where the labs are made.

The labs of 0.7 still work.

## 0.7.0

Labs on Linux, and containers.

- **KVM:** the same exercises and mock exams as in Hyper-V, with the same result. It uses QEMU directly, without being administrator and without installing any service.
- **Containers:** with Podman or Docker, on Windows and on Linux, for the exercises that do not need a whole machine. Those that do say so before starting.
- **Several environments at once:** each exercise goes to the first one that can do it, and its lab stays there. If one stops answering, the labs of the others go on working.
- **Mock exams on Linux:** internet can also be cut in the whole computer. The clock is still only in the page.
- **Clock of the mock exams:** it stops while the application gets the machines ready, when going to another task or back to its start.
- **Starts that do not end:** now and then, the system of a machine does not get to answer when it is turned on. Instead of failing after five minutes, it is turned off and on again, without losing anything of its disk; if it is new, the lab is made again. What the machine said stays in the activity.

Fixed in Hyper-V:

- **Network:** when turning on a lab or going back to a point, the machines had no network for some seconds when they could already be used. Now it is not ready, and the clock of a mock exam does not begin, until the network works. It takes some seconds more.
- **Restarts:** sometimes Hyper-V takes minutes to bring back a machine that restarts, or never does it. The application turns it off and on instead.
- **Labs of 0.5:** an exercise that had already been started lost the points of the programs used, which were not recorded then. Now they do not count for the score.

The labs of 0.6 still work.

## 0.6.0

Complete mock exams, from beginning to end.

- **Preparation:** the questions and the tasks are chosen, and all the machines are created before the clock begins.
- **Clock:** always in sight in the page and, on Windows, in a window above the others. When the time ends it is handed in by itself. It can be paused if the exam allows it.
- **Independent exercises:** each one begins at its own point, and stays as you leave it when you go to another.
- **Internet:** cut in the machines or, if you turn it on and confirm it, in the whole computer. It comes back when you hand it in, and also if the application is killed.
- **Handing in:** it freezes the machines, closes your access and grades, restarting them first if the certification asks for it. A machine that no longer starts counts as a task that is not achieved.
- **Result:** the score, the blocks or everything corrected, as the real exam shows it. Written works are reviewed with a list.
- **Procedure:** the exercises can check which programs you have used, and limit some of them. You are told before, and the record is deleted with the lab.
- **Repeating:** another mock exam, or the same one with the same questions and values.

The interface is tidier:

- **Menu:** always in sight, without folding. It changes from one certification to another.
- **Screens:** the title is in the top bar, and all follow the same rule: each box is as large as its content, and they are stacked in three columns, with the same space between them and shared out so that the columns end as close as possible. None is moved while a lab is worked with: what is being done takes the place of the buttons. The order is always the same: what to do now, the content, and the data to look up. The home and the summary of each certification show the next thing to do, with its button.
- **Labs:** each one shows a drawing of its networks, with the machines that each one joins, and how much memory and disk all of them use.
- **Look:** rounder corners, on and off switches, and no scroll bar in sight. What goes on fades at the edge.

Fixed:

- **Killing the application:** the labs are saved also when Windows takes a while to release the files of the application, and opening it again at that moment no longer leads to a page that does not answer.
- **Turning on a lab:** it no longer fails if another machine of Hyper-V is deleted at the same time.

## 0.5.0

Complete labs: several machines and networks, and several labs at the same time.

- **Several machines:** they are created, frozen, saved and taken back together, so they stay connected to each other.
- **Linked exercises:** when you pass one, you go on to the next one in the same lab.
- **Shared memory:** the labs that are on give up the memory that they do not use, and none goes below the minimum of its certification. If another one does not fit, the application says how much is missing and you can choose which one to save. If what runs out is that of Docker or Podman, it only offers the ones with containers.
- **Internet:** only in the labs that ask for it, without access to the others, to your computer or to your network. It lives with the NAT networks that you already have.
- **Entering:** the command that the application gives also works in the terminal of Git for Windows.
- **Grading:** it can check whether a machine reaches another one. The final line break of a file no longer makes a regular expression fail.

It also has a new interface, in black, gray and white, with red for the main action, for where you are and for what is wrong.

- **Side menu:** always in sight and in groups, with the sections of the certification that you are using. It can be folded, and in a narrow window it opens over the screen.
- **Top bar:** it changes from one certification to another, and shows the operations that are running and the labs that are on from any screen.
- **Home:** what you can go on with, your labs, your certifications and the last things that have happened.
- **Exercises:** the task and its objectives at one side; the score, "Check" and the machines always in sight at the other. Quizzes follow the same layout.
- **Labs:** each one has its own screen, with its machines, its networks and its recovery points.
- **Theme:** dark or light, as you choose.

The labs of 0.4 still work.

## 0.4.0

First labs: one Linux machine in Hyper-V, on Windows.

- **Exercises:** the application creates the machine, solves what the exercise needs before and leaves it ready. You enter from your own terminal.
- **Grading:** by the final state of the machine, also after a restart, and it says what is missing in each objective. It works even if the network of the lab is broken.
- **Going back:** recovery points, starting an exercise again, and repeating an old attempt with the same data.
- **No traces:** a lab is deleted with everything it created, also if the application closes by force halfway. On closing, the machines are saved, or stay on if you prefer.
- **Clear limits:** what this version cannot do yet, or what your computer does not reach, is said before creating anything.

The data of 0.3 is kept. Once 0.4 has opened it, 0.3 can no longer use it.

## 0.3.0

First version of the application. It has no labs (0.4) or mock exams (0.6) yet: it only lists them.

- **Catalog:** link repositories on GitHub or folders on your computer, install certifications, update them (by hand or automatically) and go back to the previous version.
- **Adaptive interface:** each certification shows only the sections it has.
- **Learning:** theory with exercises, quizzes, and progress by block and by attempt. A question that an update changes keeps its result, with a label.
- **Offline:** everything installed works without internet.
- **Backups:** automatic, and as a file to export or import.
- **Languages:** Spanish and English.

The program is not signed, so Windows may show a warning the first time it is opened.
