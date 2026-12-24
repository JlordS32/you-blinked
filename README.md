<h1 align="center">
  <img src="assets/logo.svg" alt="You Blinked" width="420">
</h1>

<p align="center"><b>A window flashed and vanished. This tells you what it was and why.</b></p>

<p align="center">
  <img src="https://img.shields.io/badge/licence-MIT-FFD21F?labelColor=17130F" alt="MIT licence">
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-FFD21F?labelColor=17130F" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/x64%20%7C%20ARM64-FFD21F" alt="x64 and ARM64">
  <img src="https://img.shields.io/badge/made%20with-Rust-F2542D?labelColor=17130F" alt="Made with Rust">
  <img src="https://img.shields.io/badge/goes%20online-never-F2542D?labelColor=17130F" alt="Never goes online">
</p>

<p align="center">
  <img src="assets/story.svg" alt="A window flashes and vanishes. The eye blinks and says it was check-for-updates.bat, run by Task Scheduler." width="720">
</p>

<p align="center">
  <a href="#download">Download</a> ·
  <a href="#what-it-tells-you">What it tells you</a> ·
  <a href="#questions">Questions</a> ·
  <a href="docs/how-it-works.md">How it works</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

---

You are typing. A black window pops up and disappears before you can read it. Is it an update? A script you forgot about? A virus?

You Blinked is a free, open source Windows app that finds out why a Command Prompt or PowerShell window keeps popping up and disappearing. It sits next to the clock and never looks away. When something flashes, it names the program or script, says what started it, and lets you do something about it.

<p align="center">
  <img src="assets/screens/task.png" alt="You Blinked explains a Command Prompt window that flashed. That was check-for-updates.bat, run by Command Prompt. Task Scheduler ran it for the task Acme Update Check, which runs again at 15:00." width="49%">
  <img src="assets/screens/hidden-command.png" alt="You Blinked explains a PowerShell window that popped up. That was PowerShell, started by Acme Launcher, with its hidden command decoded." width="49%">
</p>

## Download

1. Get the zip for your PC from [Releases](https://github.com/JlordS32/you-blinked/releases/latest). Pick **x64**, or **arm64** for a Windows on ARM laptop. The arm64 build has not been tried on a real device yet, so please say if something is off.
2. Unzip it somewhere you will keep it, and run `youblinked.exe`. There is nothing to install.
3. Right-click the eye next to the clock and tick **Start with Windows**, so it also catches what flashes when you sign in.

The app is not signed, so Windows may show a blue "Windows protected your PC" box the first time. Choose **More info**, then **Run anyway**. If Smart App Control is on, Windows may block the app with no way past it. You can check the zip against `SHA256SUMS.txt`, or [build it yourself](#build).

## What it tells you

| It says | It means |
| --- | --- |
| **That was** `backup.bat` | The script or program behind the window, even inside Command Prompt, PowerShell or Windows Terminal |
| Task Scheduler ran it for the task "Backup" | The scheduled task, what it is for and when it runs again |
| It is set to start by itself when you sign in | The startup item, by name |
| Discord started it | The app that opened it |
| Hidden command: ... | What a scrambled PowerShell command really says |
| Signed by Acme Software | Who made the program, checked by Windows |
| Comes back about every 10 minutes | It has flashed three times or more, at a steady pace |
| Not the svchost.exe that comes with Windows | It borrows the name of a Windows program but sits in another folder. Take a closer look. |
| That was **most likely** ... | Several programs started at the same moment, so this is the best match |

<p align="center">
  <img src="assets/screens/repeat.png" alt="That was most likely check-for-updates.bat. It comes back about every 8 seconds." width="49%">
  <img src="assets/screens/waiting.png" alt="The eye, half asleep, while nothing has flashed" width="49%">
</p>

Then you can **copy the details**, **show the file**, **turn the task off** (and on again), or **ignore** it from now on.

**Keys:** arrows pick a flash, Tab moves between the buttons, Ctrl+C copies, Delete ignores, Home jumps to the newest, Esc hides the window.

## Questions

**Is it a virus?** You Blinked tells you what ran and who signed it. It does not judge whether that is safe. If something has no signature and you do not know the app that started it, search for the copied details or run a virus scan.

**Does it send anything anywhere?** No. It never goes online, and it keeps what it saw in memory only. Quitting forgets it all. The names of things you chose to ignore are saved in your registry.

**Does it need admin rights?** Not to watch. Windows asks for them only when you turn off a task that needs them.

**What does it miss?** Anything that flashed before it was running, windows without a title bar, windows that stay longer than 5 seconds, and folders you open yourself. If a program closes within a few thousandths of a second, its name can be lost, or the flash missed. It also misses a second window from an app that is already open, and consoles that open as a tab in a Windows Terminal you already have.

**Why not Linux or macOS?** [The plan](docs/plan.md#4-platforms) explains. In short, this is a Windows mystery.

## Build

    cargo build --release

You need Rust and Windows 10 or 11. [How it works](docs/how-it-works.md) explains every part, because the code has no comments. [Art direction](docs/art.md) covers the look.

## Star history

<a href="https://star-history.com/#JlordS32/you-blinked&Date">
  <img src="https://api.star-history.com/svg?repos=JlordS32/you-blinked&type=Date" alt="Star history of You Blinked" width="640">
</a>

## Licence

[MIT](LICENSE). It is built on [these Rust crates](THIRD-PARTY.md).
