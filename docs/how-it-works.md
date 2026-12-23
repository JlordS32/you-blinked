# How it works

The code has no comments. This page holds the reasons.

## The files

| File | Job |
| --- | --- |
| `src/main.rs` | Starts the app |
| `src/window.rs` | The window, its messages and what the app remembers |
| `src/view.rs` | Draws everything inside the window |
| `src/eye.rs` | Draws the eye, pixel by pixel, at any size and openness |
| `src/tray.rs` | The icon next to the clock and its menu |
| `src/watch.rs` | Notices windows that appear and vanish |
| `src/procs.rs` | Remembers every process, including ones that already closed |
| `src/why.rs` | Works out who is to blame from a chain of processes |
| `src/tasks.rs` | Finds the scheduled task that started a program |
| `src/report.rs` | Turns all of it into plain words |
| `src/system.rs` | Clipboard, opening folders and starting with Windows |
| `src/clock.rs` | Times and dates |

## Noticing a flash

Windows sends an event each time any window appears, hides or closes (`SetWinEventHook`). No admin rights are needed. A window counts as a flash when all of these are true:

- It was gone within 5 seconds.
- It is a console, or a normal window with a title bar and a real size. Menus, tooltips and invisible helper windows are ignored.
- It does not belong to a visible parent window, so ordinary dialogs are ignored.
- For anything but a console, its program has no other window left on screen. A splash screen is not a mystery. The app waits one second before checking this, because the main window often opens just after the splash closes.
- It is not a File Explorer window, because those only open when you ask.

A timer checks every 50 ms as well, because a program that is killed does not always send the closing event.

## Knowing who it was

By the time a window has vanished, its program has usually closed too, and Windows forgets closed programs at once. So a background thread writes down every process as it starts and keeps the closed ones for 15 minutes.

It does this in two ways:

- **Every 15 ms it asks for newborns.** `NtGetNextProcess` returns the process that comes after a given one in Windows' own list, and new processes join at the end. The app holds on to the last one it saw, so asking "anything after this?" is a single quick call. Holding it also keeps its place in the list after it closes.
- **Every 3 seconds, and whenever a watched window appears, it lists everything.** `NtQuerySystemInformation` also shows processes the app may not open, such as system ones. This took about 10 ms on a busy PC, which is far too slow to do all the time.

If `NtGetNextProcess` is missing, the app falls back to a full list every 100 ms.

The Windows SDK marks some fields of the full list as reserved, so `RawProcess` in `procs.rs` spells out the layout and checks its size when compiling.

Process ids get reused. A process only counts as a parent if it started before its child.

### Classic consoles

Windows reports the real program as the owner of a classic console window. If it reports `conhost.exe`, the answer is its parent.

### Windows Terminal

When Windows Terminal is the default, the flashing window belongs to Terminal, which knows nothing useful. But Windows leaves a trail each time:

1. The real program starts, and Windows starts a `conhost.exe` under it.
2. That conhost hands the window over to a new `OpenConsole.exe`.
3. Terminal opens the window.

So the app finds the `OpenConsole.exe` first, then the `conhost.exe` that started just before it, and the answer is that conhost's parent. Programs that run hidden consoles, such as an editor calling git, have a conhost but never an `OpenConsole.exe`, so they are not blamed. If two programs fit, the one that has closed wins. If there is still more than one, the app says "That was most likely". An `OpenConsole.exe` started by Terminal itself means you opened a Terminal window yourself.

## Knowing why

The app walks up from the program to its parent, and skips go-betweens such as `cmd.exe` and `powershell.exe`, because blaming them says nothing. The first real name is the reason:

| First real parent | Answer |
| --- | --- |
| The Task Scheduler service | A scheduled task, looked up by name |
| `services.exe` | A Windows service |
| `explorer.exe` | You, a shortcut or a startup item |
| `svchost.exe` and similar | Windows itself |
| Anything else | That app |
| Nobody, it already closed | The app says the trail ends there |

If the program was running a script, the script's name is the headline, because "update.bat" says more than "Command Prompt".

### Which task

The app reads every scheduled task it is allowed to see and looks for one that runs the same program. Then either the arguments must match, or the task must have run within 15 seconds of that moment. A match in time wins over a match in arguments. If the arguments differ, the app says "most likely". This runs on its own thread, because reading all tasks can take seconds.

## Privacy

What the app sees is never written to disk and never leaves the computer. Command lines can hold passwords, so they only live in memory, until you press "Copy details".

Two small things go in the registry, under the current user: whether to start with Windows, and whether the "Still watching" hint was shown.
