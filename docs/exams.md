# Mock exams

[Español](exams.es.md) · [Back to the README](../README.md)

All the machines are created and every task is prepared first; the clock begins later, when you say so. Each exercise has its own starting point, so a mistake in one does not affect the others, and you can go back to a previous one as you left it. When you hand it in, or when the time ends, the machines are frozen, you can no longer enter and it is graded. The result only shows what the certification says, which can be nothing, as in the real exam. While a mock exam is open, the tests and the exercises of that certification cannot be done, because they could give away the answers.

- **Tasks:** if the certification has more than those of an exam, they are drawn each time, as many of each topic as it says and always about as long and as hard. You can repeat an attempt with the same ones.
- **Time:** if the exam asks for it, it is shown in a small window above the others. On Linux it needs a desktop with X11 or with XWayland, such as GNOME. It stops while the application gets the machines of a task ready, and then neither the task nor the machines are available. Unless it can be paused, it goes on even if you close the application.
- **Internet:** if the exam asks for it, the machines have no internet. If it asks to cut it in the whole computer, that only happens if you turn it on and confirm it. A separate process does it, which needs the permission of an administrator and can do nothing else. The system undoes the cut as soon as that process ends, also if the application is killed. On Linux that process is `nft`, and `pkexec` asks for the permission; if either is missing, or if the machines are on a server, only the machines are cut off.
