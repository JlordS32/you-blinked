# How it works

The code has no comments. This page holds the reasons.

## Three threads

| Thread | Files | Job |
| --- | --- | --- |
| Window | `window.rs`, `watch.rs` | Draws, listens for windows appearing and vanishing. Must never wait, or it would miss a flash. |
| Keeper | `keeper.rs`, `procs.rs` | Tracks every process and decides which one a window belonged to |
| Explainer | `explain.rs`, `report.rs` | Reads files, signatures, startup items and tasks, and writes the words |

They pass messages one way: window, keeper, explainer, and back to the window. Nothing is shared, so there are no locks.

## The other files

| File | Job |
| --- | --- |
| `why.rs` | Finds who is to blame in a chain of processes |
| `script.rs` | Finds the script that a shell or interpreter was told to run |
| `tasks.rs` | Finds the scheduled task that started a program, and turns tasks on and off |
| `startup.rs` | Finds the startup item that started a program |
| `signature.rs` | Asks Windows who signed a program |
| `decode.rs` | Reads PowerShell commands that were scrambled with base64 |
| `view.rs`, `eye.rs` | Draw the window and the eye. See [art.md](art.md). |
| `access.rs` | Describes the window to screen readers |
| `tray.rs` | The icon next to the clock and its menu |
| `settings.rs` | What is remembered between runs |
| `system.rs` | Clipboard, showing a file and asking for admin rights |
| `clock.rs` | Times and dates |

## Noticing a flash

Windows sends an event each time a window appears, hides or closes (`SetWinEventHook`). No admin rights are needed. A window counts as a flash when all of these are true:

- It was gone within 5 seconds.
- It is a console, or a normal window with a title bar and a real size. Menus, tooltips and invisible helper windows are ignored.
- It does not belong to a visible parent window, so ordinary dialogs are ignored.
- For anything but a console: one second later its program has no window on screen, and neither has anything that program started. So splash screens and launchers are ignored.
- It is not a File Explorer window, because those open when you ask.

A window of a Store app belongs to `ApplicationFrameHost.exe`, so the app looks at the `CoreWindow` inside it to find the real program. If there is none, the flash is dropped rather than blamed on the frame. Store apps often start out hidden, so many of their flashes are missed.

### What it cannot see

If a program that already has a window on screen flashes a second one, the check for remaining windows drops it. If Windows Terminal is set to open new consoles as tabs in a window that is already there, no window appears at all, so there is nothing to notice.

### Watching costs little

On GitHub's Windows machine, with a hidden console starting every 150 ms as noise, the app used about 0.1 s of processor time in 10 s and 7.5 MB of memory. While a window is being watched, a timer checks it every 50 ms as well, because a program that is killed does not always send the closing event. The timer stops when there is nothing to watch.

## Knowing who it was

By the time a window has vanished, its program has usually closed too, and Windows forgets closed programs at once. So the keeper writes down every process as it starts. It keeps closed ones for 15 minutes, and at most 5,000 of them.

It does this in two ways:

- **Every 15 ms it asks for newborns.** `NtGetNextProcess` returns the process that comes after a given one in Windows' own list, and new processes join at the end. The keeper holds on to the last one it saw, so asking "anything after this?" is a single call that takes well under a microsecond. Holding it also keeps its place in the list after it closes.
- **Every 3 seconds, and for each watched window, it lists everything.** `NtQuerySystemInformation` also shows processes the app may not open, such as system ones. It takes 5 to 10 ms, which is far too slow to do all the time.

If `NtGetNextProcess` is missing, the keeper falls back to a full list every 100 ms.

The Windows SDK marks some fields of the full list as reserved, so `RawProcess` in `procs.rs` spells out the layout and checks its size when compiling.

Process ids get reused. A process only counts as a parent if it started before its child.

### Classic consoles

Windows reports the real program as the owner of a classic console window. If it reports `conhost.exe`, the answer is its parent.

### Windows Terminal

When Windows Terminal is the default, the flashing window belongs to Terminal, which knows nothing useful. But Windows leaves a trail each time:

1. The real program starts, and Windows starts a `conhost.exe` under it.
2. That conhost hands the console over to a new `OpenConsole.exe`.
3. Terminal opens the window.

The keeper follows it backwards:

- **Window to OpenConsole.** The moment a Terminal window opens, it claims the oldest `OpenConsole.exe` from the last 15 seconds that no other window has claimed. An `OpenConsole.exe` started by Terminal itself does not count: that is a Terminal you opened.
- **OpenConsole to conhost.** Programs that run hidden consoles, such as an editor calling git, have a conhost too. But the conhost that handed over waits for its `OpenConsole.exe`, so both end at nearly the same moment. The conhost whose end is closest wins. The keeper holds a handle to these two kinds of process, because that gives the exact end time.

If another conhost ended almost as close, or another `OpenConsole.exe` was waiting, the app says "That was most likely". It says the same when a console was handed over but the chain could not be followed, as on a very slow start.

## Knowing why

The app walks up from the program to its parent, and skips go-betweens such as `cmd.exe` and `powershell.exe`, because blaming them says nothing. The first real name is the reason:

| First real parent | Answer |
| --- | --- |
| The Task Scheduler service | A scheduled task, looked up by name |
| `services.exe` | A Windows service |
| `explorer.exe` | A startup item, if one matches and is not disabled in Task Manager. Otherwise you, or a shortcut. |
| `wininit.exe`, `winlogon.exe` | Windows itself |
| `WmiPrvSE.exe` | Windows' management service. Any program can ask it to start something, so the app says that the trail is not complete. |
| `svchost.exe`, `dllhost.exe`, `RuntimeBroker.exe` | A Windows service, with the same warning |
| Anything else | That app |
| Nobody, it already closed | The app says the trail ends there |

These special meanings count only when the file really is in one of Windows' own program folders. A `svchost.exe` in any other folder, even `C:\Windows\Temp`, is treated as an ordinary app, and the answer says that it is not the one that comes with Windows. If Windows won't reveal a path, the name is believed.

If the program was running a script, the script's name is the headline, because "update.bat" says more than "Command Prompt". Then the signature is left out, since it would only say that Microsoft made Command Prompt. When a shell ran a plain command, the app says that the shell is part of Windows and that the command is what matters, because a signed shell proves nothing about its command.

Only a file in the position that runs counts as the script: the first word after `cmd /c`, the value of `-File`, or the first plain argument of Python or Node. A script that is merely mentioned, as in `del old.bat`, does not.

If the owner of a window closed before it could be read, the app still reports the flash and says that it has no name for it. Such a flash cannot be ignored or counted, since there is nothing to recognise it by.

### Which task

The app reads every scheduled task it is allowed to see and looks for one that runs the same program. Then either the arguments must match, or the task must have run within 15 seconds of that moment. A match in time wins over a match in arguments. Unless both match, the app says "most likely". Reading all tasks can take seconds, so each search has its own thread, and the answer is filled in when it arrives.

To turn a task off, the app tries as itself first. If Windows refuses, it starts a second copy of itself with `--task-off` and the task's path, and Windows asks for admin rights.

### Who signed it

`WinVerifyTrust` checks the signature inside the file, and then the catalogues that Windows keeps for its own files. It uses only what is already on the PC, so nothing goes online. That also means a certificate that was withdrawn recently still counts. There are three answers: signed by someone, not signed, or signed in a way that Windows could not confirm.

## Privacy

What the app sees is never written to disk and never leaves the computer. Command lines can hold passwords, so they only live in memory, until you press "Copy details".

These go in the registry under `HKEY_CURRENT_USER\Software\YouBlinked`:

- whether to tell you about each flash
- whether the "Still watching" hint was shown
- what to ignore: the file and the program that started it. For a shell, an interpreter or a tool that comes with Windows, a 64-bit fingerprint of the command is added, so that ignoring one command does not ignore them all. The command itself is never saved.

"Start with Windows" adds one entry to the usual `Run` key.

## Testing

`cargo test` runs on Windows, and under Wine from Linux. Some checks skip themselves in Wine, because it cannot read command lines or signatures.

`scripts/screenshots.ps1` tests the whole app on GitHub's Windows machines. It flashes real windows from invented Acme programs, as a normal user with hidden consoles running as noise, and checks every answer. It also takes the pictures for the README and pushes them to the `ci-shots` branch. It changes terminal settings, so it refuses to run anywhere else.

## Releasing

Raise the version in `Cargo.toml`, add it to `CHANGELOG.md`, and push a tag such as `v1.0.1`. `release.yml` tests, builds for x64 and ARM64, checks that the x64 app starts, and publishes the zips with checksums.

To rehearse, run the Release workflow by hand from the Actions tab. It does everything except publish, and keeps the zips and the notes as an artifact.
