<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-exams-small.svg">
  <img src="images/guide/cover-exams.svg" alt="Guide: Take a mock exam. The clock does not run until you say so." width="100%">
</picture></p>

[Español](exams.es.md) · [Guide](README.md)

## Before starting

The application shows you the conditions: how long it lasts, whether you can go back, whether it can be paused and which material is allowed. Then it creates the machines for every task.

If the certification has more tasks than fit in one exam, they are drawn each time: as many of each topic as it says, always about as long and as hard. You can also repeat an attempt with the same ones.

## During the exam

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/exam-small.webp">
  <img src="images/guide/exam.webp" alt="A mock exam in progress, with six numbered parts: the time left, the tasks, Hand in, the machines, the allowed material and Go back to the start of the exercise" width="100%">
</picture></p>

1. **Time left.** If the exam asks for it, it is also shown in a small window above the others. When it reaches zero, the exam is handed in on its own.
2. **Tasks.** The one with the red border is the one you are seeing. You can go to another one, if the certification allows it, and each one stays as you left it.
3. **Hand in.** It ends the exam. The machines are frozen and you can no longer get in.
4. **Machines** of the task you are on.
5. **Allowed material.** What you can look at while it lasts.
6. **Go back to the start of the exercise.** It undoes only this task. The others do not change, unless the conditions say that they share the machines.

> **Important.** If it cannot be paused, the clock keeps running even if you close the application. It only stops while the machines of a task are being prepared, and then you can see neither the task nor the machines.

If it can be paused, closing the application or turning off the computer also pauses it. The break between two parts can be paused too.

While a mock exam is open, you cannot do the quizzes or the exercises of that certification, because they could give away the answers.

## The result

It shows only what the certification says, which may be nothing, as in the real exam.

## Without internet

It depends on what the exam asks for:

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cutoff-small.svg">
  <img src="images/guide/cutoff.svg" alt="Only the machines: your computer stays the same. The whole computer: only if you turn it on and confirm it. Otherwise, only the machines are cut off." width="100%">
</picture></p>

Cutting off the whole computer affects your other programs. A separate process does it, which needs administrator permission and can do nothing else. The system undoes it as soon as that process ends, even if the application is killed.

## What it needs

- **Complete machines.** There are no mock exams with containers or in the cloud, because they cannot stay as they were when you move from one task to another.
- **On Linux, for the time window:** a desktop with X11 or XWayland, such as GNOME.
- **On Linux, to cut off internet for the whole computer:** `nft` and `pkexec`. If either is missing, or if the machines are on a server, only the machines are cut off.
