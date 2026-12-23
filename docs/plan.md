# Plan for 1.0

The small version names the program behind a flash and says why it ran. A fresh reviewer scored it 7.6 out of 10. This plan takes it from there to something worth launching.

**Who it is for:** anyone who has seen a black window pop up, vanish, and leave them wondering if they have a virus.

**The promise:** one clear answer, in plain words, that you can trust and act on. Every feature below has to serve that. Anything else stays out.

## 1. Trust the answer

- Pair each Windows Terminal window with its own handoff, in order, so two flashes close together get two right names.
- Tell the real program from hidden consoles by when each helper process ended, not only by when it started.
- Keep the window's thread free. One thread tracks processes, another works out the words. A slow disk must not make the app miss a flash.
- Ignore launchers that close as they open the real app.
- Limit how much is remembered on busy computers.

## 2. Act on it

- **Show the script**, not Command Prompt, when a script flashed.
- **Turn the task off**, and on again. The app asks first, and Windows asks for admin rights when the task needs them.
- **Ignore** something once you know what it is.
- **Who signed it**, because "is this a virus?" is the real question. The app never claims that something is safe.
- **Decode hidden PowerShell.** Some commands arrive scrambled in base64. Show what they say.

## 3. Comfort

- Say which startup item it was, when Windows started it at sign-in.
- Spot a rhythm: "about every 10 minutes".
- Optional notification for each flash, off by default.
- Work with screen readers and the keyboard.
- Never leave an old answer on screen when a new flash was caught.

## 4. Platforms

- Windows 10 and 11, on Intel, AMD and ARM.
- **Not Linux or macOS.** Wayland does not let one app see another app's windows. macOS needs the screen recording permission for it, and console windows do not flash there. The mystery this app solves is a Windows one.

## 5. Launch

- README with a logo, real screenshots and a star history graph.
- A release file: push a version tag, and GitHub tests, builds and attaches the downloads with checksums.
- Changelog.

## Left out on purpose

- History saved to disk. Command lines can hold passwords.
- Virus scanning or online lookups. Nothing leaves the computer.
- Stopping programs, or deleting files.
