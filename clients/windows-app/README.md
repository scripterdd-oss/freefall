# Freefall for Windows: the tray app

A tray icon and a small popover around the Windows client (`../windows`).
Built with Tauri 2 and plain HTML, so there is no web build step.

## Install

The installer (`Freefall-<version>-x64.msi`) puts the tray app, the
terminal client and the brain in `C:\Program Files\Freefall`. The brain
runs on python.org's signed Python, which comes with it: there is nothing
else to install. Setup asks for administrator rights once.

- Start menu: **Freefall** opens the tray app. **Freefall (terminal)** is
  the terminal client, as before.
- The last page has **Start Freefall now** ticked. The first start opens the
  setup.
- Windows 10 or 11, x64, with the Microsoft Edge WebView2 Runtime. Windows 11
  has it; on Windows 10 it comes with Microsoft Edge.

### Not signed yet: SmartScreen

The installer and the app are not code-signed yet, so Windows warns the
first time:

1. SmartScreen says "Windows protected your PC" (only for a downloaded
   file). Click **More info**, then **Run anyway**.
2. The administrator prompt says "Unknown publisher". Click **Yes**.

Smart App Control (Windows Security > App & browser control), when it is on,
can block the unsigned app outright, with no Run anyway button. Only the
brain's Python is signed.

To check a download, compare `Get-FileHash Freefall-<version>-x64.msi` with
the SHA-256 the build printed.

### Remove

Settings > Apps > Installed apps > Freefall > Uninstall. Quit Freefall from
the tray first, and turn off "Start at sign-in" if you turned it on (or a
dead sign-in entry stays behind). These stay, delete them by hand to remove
everything: `%APPDATA%\Freefall` (settings), the `Freefall/...` keys in
Credential Manager, and `%USERPROFILE%\.freefall` (consent answers and
speech models).

### Build the installer

Needs Rust, the .NET SDK (for WiX) and a Python 3.13 that runs pip for the
brain. Leave `CARGO_TARGET_DIR` unset: the script takes each exe from its
workspace's own `target` folder.

```powershell
clients\windows\packaging\build-msi.ps1 -HostPython C:\path\to\python3.13.exe
```

It writes `clients\windows\packaging\out\Freefall-<version>-x64.msi`, not
signed, and prints its SHA-256. `check-msi.ps1 -Msi <file>` installs it,
checks it and removes it (as administrator, on a machine you can throw away).

## What it does today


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
  4. Drive: the Allow Drive switch, off by default. The page says what Drive
     does (real clicks and keys on this PC) before it can be turned on.
  5. Test: a dry run on the real screen with a line you type. It says what it
     would do and touches nothing. The consent question is the core gate's own
     words and file (`~/.freefall/client-consent.json`), the same as the
     terminal client; Accept and Don't share stand in for Enter and n.
     Closing the window while it asks is a no.
- Hold to talk: hold Ctrl+Space anywhere, talk, let go.
  - The keys are a Windows hotkey, so Ctrl+Space is taken from other apps
    while Freefall runs. Settings > Voice changes them (one key plus Ctrl,
    Alt, Shift or Win, or F13 to F24 alone). Esc while holding drops the
    recording.
  - The microphone (the Windows default recording device) is recorded in
    the app only, at most 115 seconds. Nothing is sent until you let go and
    the consent question, which names who hears your voice, is answered.
  - The brain turns the recording into text and plans the task. Speech to
    text is local (parakeet, about 670 MB, installed from Settings > Voice
    into `~/.freefall/models`) or OpenAI when the OpenAI key is saved. Voice
    can also be off. The installer's brain ships the local speech engine
    (ONNX Runtime and onnx-asr, hash-locked like the rest); only the model
    is downloaded. ONNX Runtime also needs the Microsoft Visual C++
    Redistributable (x64), which most PCs already have.
  - A small pill at the bottom of the screen says what happens: Listening,
    Heard, Thinking, then how many steps were planned. It never takes the
    focus and is left out of every screen capture.
  - The popover shows the last thing you said and what came of it.
  - Esc twice cannot reach Freefall while an administrator window has the
    focus. Click a normal window first.
- Listen for "freefall" (Settings > Voice, or the tray menu): no keys, say
  "freefall, open Notepad".
  - Off until you turn it on, and never on while the voice is off. It needs
    the speech model on this PC, whichever voice is picked.
  - The microphone stays open, so Windows shows its microphone icon the whole
    time. A Bluetooth headset may drop to its call sound while it listens.
  - The app cuts the sound into phrases by loudness. A helper with the
    brain's Python (`src/wake.py`, low priority, no window) turns the start
    of each phrase into text on this PC. A phrase that does not start with
    "freefall" (after at most two words like "hey" or "ok") is dropped there:
    nothing is kept or sent.
  - "freefall" said alone waits 8 seconds for the request. What came after
    the wake word goes to the brain as a typed request would, through the
    same consent question and Allow cards. Esc twice stops it.
  - It does not listen while a request runs or while you hold the talk keys.
- The popover also takes a typed request, for when talking is not an option.
- Settings live in `%APPDATA%\Freefall\settings.json` (the model, the
  voice, the talk keys, Listen for "freefall", Allow Drive and the last mode
  picked).

## Dry run and Drive

The popover has a Dry run / Drive picker. Hold to talk and typed requests
both use it. Dry run says what it would do and touches nothing. Drive stays
locked until Settings > Drive allows it.

In Drive, Freefall clicks and types on the real screen:

- Only the app drives, through the core's drive entry, after the consent
  question. The terminal client still refuses `--mode drive`.
- Sending, deleting, paying or typing a password (the brain's own check, for
  example Ctrl+Enter or a Delete button) opens an ask card in the popover:
  the step, Allow and Deny, and a countdown. No answer in time is Deny.
  Clicking the card is not a takeover. Esc twice is Deny and stops the task.
- Esc twice stops everything at any time and lets go of the mouse and keys.
  It cannot reach Freefall while an administrator (elevated) window has the
  focus: click a normal window first.
- Typing goes one character per call with a 15 ms pause, on purpose: faster
  typing corrupted text in Notepad. The brain refuses a type line over 1000
  characters.
- `--private WindowsTerminal` and `--private ApplicationFrameHost` are
  refused on purpose.
- Drive cannot start apps yet (`open "Notepad"` is refused): open the app
  first, then ask.
- A model on this PC (Ollama, LM Studio) can take 20 s a step. The app gives
  its brain 300 s a task (`FREEFALL_MAX_SECONDS`, unless you set it) instead
  of 120 s, and waits 320 s. Cloud models keep 120 s.

## The buddy

A small orange Drop on the screen shows what Freefall is doing, like the
companion on the Mac. Settings > Voice turns it off ("Show the buddy") or
keeps it still ("Follow my mouse").

- It sits next to the mouse pointer and follows it. With "Follow my mouse"
  off it stays where it is until a task starts.
- A label under it says what the voice pill says (Listening, Thinking, how
  many steps). What it heard and longer replies go in a speech bubble.
  Done gives a small burst, an error a shake.
- For each step it flies to the spot it would click or type, with a short
  trail, and ripples where it lands. In a dry run that is all that happens.
- When a step needs your OK it shows a countdown. Allow and Deny stay in the
  popover, so the buddy can never be clicked by mistake.
- It never takes the focus, every click goes through it to the window below,
  and it is left out of every screen capture, so the model never sees it.
- When idle it hides in front of full-screen apps (games, videos), and stops
  moving after 20 s with nothing new.
- With Windows animation effects off it jumps instead of flying.
- One overlay window per monitor. It follows monitors being added, removed
  or rescaled.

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

### Testing hold to talk without a microphone

Development builds only (release builds ignore these):

- `FREEFALL_TALK_WAV=C:\path\to\speech.wav` (24 kHz mono 16-bit) replaces
  what the microphone recorded with the file.
- With it set, a second launch with `--debug-talk` runs one talk request
  (down, 1.2 s, up), so a test needs no keys and no clicks:
  `freefall-app.exe --debug-talk`.
- `FREEFALL_PILL_IN_CAPTURES=1` leaves the pill in screen captures, for
  screenshots of it.
- Each brain line of a talk run is printed to stderr as `talk: ...`.
- `FREEFALL_KEEP_POPOVER=1` keeps the popover open when it loses the focus,
  so UI Automation can click it.
