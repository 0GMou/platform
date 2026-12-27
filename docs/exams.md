# Take a mock exam

[Español](exams.es.md) · [Guide](README.md)

## From start to finish

<img src="images/guide/how-exams-work.svg" alt="Four numbered steps: a machine, a clock, a machine frozen inside a glass box and a sheet with the result" width="100%">

1. **Prepare.** The machines for every task are created. The clock is not running yet.
2. **Start the clock.** When you say so.
3. **Hand in.** When you do, or when time runs out, the machines are frozen and you can no longer get in.
4. **Result.** It shows only what the certification says, which may be nothing, as in the real exam.

Before starting you see the conditions: how long it lasts, whether you can go back, whether it can be paused and which material is allowed.

If the certification has more tasks than fit in one exam, they are drawn each time: as many of each topic as it says, always about as long and as hard. You can also repeat an attempt with the same ones.

## During the exam

<img src="images/guide/exam.webp" alt="A mock exam in progress, with six numbered parts: the time left, the tasks, Hand in, the machines, the allowed material and Go back to the start of the exercise" width="100%">

1. **Time left.** If the exam asks for it, it is also shown in a small window above the others.
2. **Tasks.** You can move between them, if the certification allows it. Each one stays as you left it.
3. **Hand in.**
4. **Machines** of the task you are on.
5. **Allowed material.**
6. **Go back to the start of the exercise** undoes only this task. Each one has its own starting point, so a mistake does not affect the others, unless the conditions say that they share the machines.

> [!IMPORTANT]
> If it cannot be paused, the clock keeps running even if you close the application. It only stops while the machines of a task are being prepared, and then you can see neither the task nor the machines.

While a mock exam is open, you cannot do the quizzes or the exercises of that certification, because they could give away the answers.

## Without internet

| The exam asks for | What happens |
| --- | --- |
| Machines without internet | They have none. Your computer stays the same |
| The whole computer without internet | Only if you turn it on and confirm it. Otherwise, only the machines are cut off |

Cutting off the whole computer affects your other programs. A separate process does it, which needs administrator permission and can do nothing else. The system undoes it as soon as that process ends, even if the application is killed.

## What it needs

- **Complete machines.** There are no mock exams with containers or in the cloud, because they cannot stay as they were when you move from one task to another.
- **On Linux, for the time window:** a desktop with X11 or XWayland, such as GNOME.
- **On Linux, to cut off internet for the whole computer:** `nft` and `pkexec`. If either is missing, or if the machines are on a server, only the machines are cut off.
