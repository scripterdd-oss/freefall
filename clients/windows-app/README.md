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

- The first launch opens the setup, and the tray menu and the popover open
  it again later as Settings:
  1. Model: OpenRouter, OpenAI, Anthropic, Gemini, Ollama, LM Studio, or the
     Demo model (no key, nothing leaves the PC). For Ollama and LM Studio it
     lists the models the local server has.
  2. Key: kept in Windows Credential Manager as `Freefall/<ENV NAME>` (for
     example `Freefall/OPENAI_API_KEY`), for this Windows user only. The pages
     never get a key back, only whether one is saved. The app hands the key to
     the brain it starts in that brain's environment, with the model as
     `--app-provider`, as the Mac app does. Changing the model or the key
     restarts a running brain; removing the key stops it.
  3. What leaves your computer: who receives the screen with this model, what
     is sent, what stays, and how to stop (Esc twice, and why it may not
     reach Freefall while an administrator window has focus).
  4. Test: a dry run on the real screen with a line you type. It says what it
     would do and touches nothing. The consent question is the core gate's own
     words and file (`~/.freefall/client-consent.json`), the same as the
     terminal client; Accept and Don't share stand in for Enter and n.
     Closing the window while it asks is a no.
- Settings live in `%APPDATA%\Freefall\settings.json` (the model only).

Nothing acts on the screen yet. Voice, drive mode and the overlay come in
later steps.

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
