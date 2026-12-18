# Freefall for Windows: the tray app

A tray icon and a small popover around the Windows client (`../windows`).
Built with Tauri 2 and plain HTML, so there is no web build step.

What it does today:

- Lives in the tray. Left click opens the popover, right click opens the menu.
- Starts and stops the brain on this computer, the same way
  `freefall-windows` does: the bundled Python, a fresh owner token, and the
  next free port when another program holds 8765. A brain someone else
  started is not used.
- Quitting the app, or the app ending any other way, stops the brain it
  started.
- "Start at sign-in" adds or removes a sign-in entry
  (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`). A start at sign-in
  stays in the tray without opening the popover.

Nothing here shares the screen yet. Settings, voice, consent and the overlay
come in later steps.

## Build and run (development)

It is its own Cargo workspace, so the clients' `Cargo.lock` and their
`--locked` builds stay as they are.

```powershell
cd clients\windows-app
$env:CARGO_TARGET_DIR = "C:\ft"   # a short path: long ones break MSVC
cargo build
# A development build finds the brain through FREEFALL_PYTHON:
$env:FREEFALL_PYTHON = "C:\path\to\freefall\.venv\Scripts\python.exe"
C:\ft\debug\freefall-app.exe
```

An installed app uses `brain\python\python.exe` next to it and ignores
`FREEFALL_PYTHON`.
