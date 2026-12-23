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
| `src/clock.rs` | Times and dates |

## Noticing a flash

Windows sends an event each time any window appears, hides or closes (`SetWinEventHook`). No admin rights are needed. A window counts as a flash when all of these are true:

- It was gone within 5 seconds.
- It is a console, or a normal window with a title bar and a real size. Menus, tooltips and invisible helper windows are ignored.
- It does not belong to a visible parent window, so ordinary dialogs are ignored.
- For anything but a console, its program has no other window left on screen. A splash screen is not a mystery.

A timer checks every 50 ms as well, because a program that is killed does not always send the closing event.

## Knowing who it was

By the time a window has vanished, its program has usually closed too, and Windows forgets closed programs at once. So a background thread lists all processes every 40 ms and keeps the closed ones for 15 minutes. One listing takes well under a millisecond, and only new processes are looked at closely.

The list comes from `NtQuerySystemInformation`, because one call gives the name, parent and start time of everything. The Windows SDK marks some of those fields as reserved, so `RawProcess` in `procs.rs` spells out the layout and checks its size when compiling.

Process ids get reused. A process only counts as a parent if it started before its child.

### Classic consoles

Windows reports the real program as the owner of a classic console window. If it reports `conhost.exe`, the answer is its parent.

If the window is already gone when the event arrives, the event still carries a thread id. If that thread belonged to a `conhost.exe`, its parent is the answer.

### Windows Terminal

When Windows Terminal is the default, the flashing window belongs to Terminal, which knows nothing useful. But Windows first starts a hidden `conhost.exe` under the real program and then hands the window over. So the answer is the parent of the newest `conhost.exe` started in the 6 seconds before the window appeared. If several programs fit, the app says "That was most likely".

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

The app reads every scheduled task it is allowed to see and looks for one that runs the same program. Then either the arguments must match, or the task must have run within 15 seconds of that moment. A match in time wins over a match in arguments. This runs on its own thread, because reading all tasks can take seconds.

## Privacy

Nothing is written to disk and nothing leaves the computer. Command lines can hold passwords, so they only live in memory.
