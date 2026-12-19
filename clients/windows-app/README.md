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
    can also be off.
  - A small pill at the bottom of the screen says what happens: Listening,
    Heard, Thinking, then how many steps were planned. It never takes the
    focus and is left out of every screen capture.
  - The popover shows the last thing you said and what came of it.
  - Esc twice cannot reach Freefall while an administrator window has the
    focus. Click a normal window first.
- The popover also takes a typed request, for when talking is not an option.
- Settings live in `%APPDATA%\Freefall\settings.json` (the model, the
  voice, the talk keys, Allow Drive and the last mode picked).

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

The companion overlay comes in a later step.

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
