//! Hold to talk. The talk keys (Ctrl+Space unless Settings > Voice says
//! otherwise) record the microphone while they are held. Letting go sends
//! the recording to the brain as one request, after the usual consent
//! question, and the brain turns it into text and plans. A request typed in
//! the popover runs the same way. It is a dry run (nothing is clicked or
//! typed) unless the user allowed Drive in Settings and picked Drive in the
//! popover; then each send, delete, pay or password step waits for the
//! user's Allow on the popover's ask card.
//!
//! The buddy by the mouse (overlay.rs) says what happens; with the buddy
//! off in Settings > Voice, a small pill at the bottom of the screen does.
//! Neither takes the focus or the mouse, and both are left out of every
//! screen capture, so the model never sees them.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use freefall_client_core::runner::Speech;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};

use crate::hotkey::{Hotkey, Keys, Talk};
use crate::mic::Recorder;
use crate::overlay::{self, Show};
use crate::test_run::{self, Event, Request};
use crate::{App, POPOVER, Phase, begin_start, lock, show_popover, start_blocking};

pub const PILL: &str = "pill";
/// Shorter holds are a tap, not a request.
const MIN_HOLD: Duration = Duration::from_millis(300);
/// How long the consent question waits for an answer during a talk run.
const ASK_WAIT: Duration = Duration::from_secs(120);

/// The talk state the app keeps.
#[derive(Default)]
pub struct TalkState {
    hotkey: std::sync::Mutex<Option<Hotkey>>,
    /// Why the talk keys do not work, when they don't.
    pub problem: std::sync::Mutex<Option<String>>,
    /// Held while the Voice page waits for new keys.
    paused: std::sync::atomic::AtomicBool,
    recording: std::sync::Mutex<Option<(Recorder, Instant)>>,
    /// The window in front when the keys went down: it gets the focus back
    /// after a consent question.
    front: std::sync::atomic::AtomicIsize,
    /// The question the popover shows during a run.
    pub asking: std::sync::Mutex<Option<Asking>>,
    /// The last request, for the popover.
    pub last: std::sync::Mutex<Option<String>>,
}

/// A question a run waits on, shown in the popover.
#[derive(Clone)]
pub struct Asking {
    /// "consent" (share the screen?) or "confirm" (allow this drive step?).
    pub kind: &'static str,
    pub text: String,
    /// When no answer becomes a no (confirm only).
    pub until: Option<Instant>,
}

#[derive(Clone, Serialize)]
struct PillEvent {
    /// listen, think, work, wait, done, error or hint
    state: &'static str,
    text: String,
    level: f32,
}

static PILL_SHOWN: AtomicU64 = AtomicU64::new(0);

/// Register the talk keys the settings name, replacing the ones held now.
/// No keys when the voice is off or the Voice page is picking new ones.
pub fn apply(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<App>();
    let s = lock(&state.settings).clone();
    let talk = &state.talk;
    let mut slot = lock(&talk.hotkey);
    // Free the old keys first, so registering the same ones again works.
    *slot = None;
    let result = if s.voice() == "off" || talk.paused.load(Ordering::SeqCst) {
        Ok(())
    } else {
        let handle = app.clone();
        Keys::parse(&s.talk_keys)
            .and_then(|keys| Hotkey::register(keys, move |t| on_talk(&handle, t)))
            .map(|h| *slot = Some(h))
    };
    *lock(&talk.problem) = result.as_ref().err().cloned();
    result
}

/// Let go of the talk keys while the Voice page records new ones, and take
/// them back after.
pub fn pause(app: &AppHandle, on: bool) {
    let state = app.state::<App>();
    state.talk.paused.store(on, Ordering::SeqCst);
    let _ = apply(app);
}

impl TalkState {
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// The talk keys are held: a recording is under way.
    pub fn recording(&self) -> bool {
        lock(&self.recording).is_some()
    }
}

fn on_talk(app: &AppHandle, t: Talk) {
    match t {
        Talk::Down => down(app),
        Talk::Up => up(app),
        Talk::Cancel => {
            if lock(&app.state::<App>().talk.recording).take().is_some() {
                pill(app, "hint", "Cancelled. Nothing was sent.", Some(2));
            }
        }
    }
}

fn keys_text(app: &AppHandle) -> String {
    let s = lock(&app.state::<App>().settings).talk_keys.clone();
    Keys::parse(&s).map(|k| k.text()).unwrap_or(s)
}

pub fn down(app: &AppHandle) {
    let state = app.state::<App>();
    if state.busy.load(Ordering::SeqCst) {
        pill(app, "hint", "Busy with the last request. Esc twice stops it.", Some(3));
        return;
    }
    state.talk.front.store(imp::foreground(), Ordering::SeqCst);
    // Start the brain while the user talks.
    if lock(&state.brain).phase == Phase::Stopped {
        begin_start(app);
    }
    match Recorder::start() {
        Ok(r) => *lock(&state.talk.recording) = Some((r, Instant::now())),
        Err(e) => return pill(app, "error", e, Some(8)),
    }
    pill(app, "listen", "Listening", None);
    let shown = PILL_SHOWN.load(Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        let mut said_full = false;
        loop {
            std::thread::sleep(Duration::from_millis(60));
            let now = lock(&app.state::<App>().talk.recording)
                .as_ref()
                .map(|(r, _)| (r.level(), r.full()));
            // Ended, or the pill already says something newer.
            let Some((level, full)) = now else { break };
            if PILL_SHOWN.load(Ordering::SeqCst) != shown {
                break;
            }
            let text = if full {
                "That is the longest request: let go"
            } else {
                "Listening"
            };
            if overlay::on(&app) {
                if full != said_full {
                    said_full = full;
                    overlay::send(
                        &app,
                        Show::State {
                            state: "listening",
                            text: text.into(),
                        },
                    );
                }
                overlay::send(&app, Show::Level { level });
            } else if full != said_full || !full {
                said_full = full;
                let _ = app.emit_to(
                    PILL,
                    "pill",
                    PillEvent {
                        state: "listen",
                        text: text.into(),
                        level,
                    },
                );
            }
        }
    });
}

pub fn up(app: &AppHandle) {
    let state = app.state::<App>();
    let Some((rec, at)) = lock(&state.talk.recording).take() else {
        return;
    };
    if at.elapsed() < MIN_HOLD {
        drop(rec);
        let keys = keys_text(app);
        return pill(
            app,
            "hint",
            format!("Hold {keys} while you talk, then let go."),
            Some(3),
        );
    }
    let pcm = match rec.stop() {
        Ok(pcm) => pcm,
        Err(e) => return pill(app, "error", e, Some(8)),
    };
    let pcm = debug::recording(pcm);
    if pcm.is_empty() {
        return pill(app, "error", "The microphone sent no sound.", Some(6));
    }
    if state.busy.swap(true, Ordering::SeqCst) {
        return pill(app, "hint", "Busy with the last request. Esc twice stops it.", Some(3));
    }
    let speech = Speech {
        pcm,
        pointer: imp::cursor(),
    };
    let app = app.clone();
    std::thread::spawn(move || run(&app, Request::Speech(speech)));
}

/// A request typed in the popover: runs like a talk request, on the window
/// in front once the popover is gone.
pub fn typed(app: &AppHandle, text: String) -> Result<(), String> {
    let state = app.state::<App>();
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("Busy with the last request. Esc twice stops it.".into());
    }
    if let Some(window) = app.get_webview_window(POPOVER) {
        let _ = window.hide();
    }
    let app = app.clone();
    std::thread::spawn(move || {
        // Let the popover go, so the user's window is in front again.
        std::thread::sleep(Duration::from_millis(300));
        app.state::<App>().talk.front.store(imp::foreground(), Ordering::SeqCst);
        *lock(&app.state::<App>().talk.last) = Some(format!("You asked: {text}"));
        run(&app, Request::Text(text));
    });
    Ok(())
}

/// A request said after "freefall" (wake.rs), already text from the speech
/// model on this PC: it runs like one said with the talk keys, on the window
/// in front.
pub fn woken(app: &AppHandle, text: String) {
    let state = app.state::<App>();
    if state.busy.swap(true, Ordering::SeqCst) {
        return pill(app, "hint", "Busy with the last request. Esc twice stops it.", Some(3));
    }
    state.talk.front.store(imp::foreground(), Ordering::SeqCst);
    *lock(&state.talk.last) = Some(format!("You said: {text}"));
    if overlay::on(app) {
        overlay::send(app, Show::Heard { text: text.clone() });
    }
    let app = app.clone();
    std::thread::spawn(move || run(&app, Request::Text(text)));
}

/// What the pill says while a run works: its kind and text.
fn working(drive: bool) -> (&'static str, &'static str) {
    if drive {
        ("work", "Working. Esc twice stops.")
    } else {
        ("think", "Thinking...")
    }
}

/// One request: the brain (started if needed), then a dry run, or drive
/// when the user allowed it and picked it. Runs with `busy` set; clears it.
fn run(app: &AppHandle, request: Request) {
    let state = app.state::<App>();
    let (drive, seconds) = {
        let s = lock(&state.settings);
        (s.drive(), s.drive_seconds())
    };
    let starting = lock(&state.brain).phase != Phase::Running;
    let (kind, text) = if starting {
        ("think", "Starting the brain...")
    } else {
        working(drive)
    };
    pill(app, kind, text, None);
    if matches!(request, Request::Speech(_)) {
        *lock(&state.talk.last) = None;
    }
    let planned = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let escaped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let result = (|| {
        start_blocking(app)?;
        let (url, token) = {
            let b = lock(&state.brain);
            (b.url.clone().ok_or("The brain stopped.")?, b.owner_token.clone())
        };
        let (kind, text) = working(drive);
        pill(app, kind, text, None);
        let (tx, rx) = mpsc::channel();
        *lock(&state.answer) = Some(tx);
        let out = app.clone();
        let count = planned.clone();
        let esc = escaped.clone();
        let emit: test_run::Emit = Arc::new(move |e| match e {
            Event::Line(line) => on_line(&out, &line, &count, &esc),
            Event::Ask(q) => ask(&out, q),
            Event::Confirm(summary, wait) => confirm(&out, summary, wait),
            Event::Answered => answered(&out, drive),
            Event::Live(l) => overlay::live(&out, l, drive),
        });
        test_run::run(
            &url,
            token,
            &request,
            drive.then_some(seconds),
            rx,
            Some(ASK_WAIT),
            emit,
        )
    })();
    *lock(&state.answer) = None;
    lock(&state.talk.asking).take();
    let _ = app.emit_to(POPOVER, "talk", ());
    state.busy.store(false, Ordering::SeqCst);
    let steps = planned.load(Ordering::SeqCst);
    let (kind, text, secs) = match result {
        Ok(()) if escaped.load(Ordering::SeqCst) => ("hint", "Stopped: you pressed Esc twice.".to_string(), 6),
        Ok(()) if drive => ("done", "Done.".to_string(), 6),
        Ok(()) => (
            "done",
            match steps {
                0 => "Done. Dry run: nothing was clicked or typed.".to_string(),
                1 => "Planned 1 step. Dry run: nothing was clicked or typed.".to_string(),
                n => format!("Planned {n} steps. Dry run: nothing was clicked or typed."),
            },
            6,
        ),
        Err(e) if e == "task stopped" => (
            "hint",
            "Stopped. Freefall let go of the mouse and keyboard.".to_string(),
            8,
        ),
        Err(e) => ("error", e, 8),
    };
    let mut last = lock(&state.talk.last);
    *last = Some(match last.take() {
        Some(said) => format!("{said}\n{text}"),
        None => text.clone(),
    });
    drop(last);
    pill(app, kind, text, Some(secs));
}

fn on_line(
    app: &AppHandle,
    line: &str,
    planned: &std::sync::atomic::AtomicUsize,
    escaped: &std::sync::atomic::AtomicBool,
) {
    #[cfg(debug_assertions)]
    eprintln!("talk: {line}");
    if line.starts_with("stopped: Esc pressed twice") {
        escaped.store(true, Ordering::SeqCst);
    } else if let Some(heard) = line.strip_prefix("heard: ") {
        *lock(&app.state::<App>().talk.last) = Some(format!("You said: {heard}"));
        if overlay::on(app) {
            overlay::send(app, Show::Heard { text: heard.into() });
        } else {
            pill(app, "think", format!("Heard: {heard}"), None);
        }
    } else if let Some(said) = line.strip_prefix("say: ") {
        // The buddy hears what is said from the session (Event::Live).
        if !overlay::on(app) {
            pill(app, "think", said, None);
        }
    } else if line.contains(" ok=true") {
        planned.fetch_add(1, Ordering::SeqCst);
    }
}

/// The consent question: in the popover, which takes the focus to get the
/// answer. A talk run has no window of its own.
fn ask(app: &AppHandle, question: String) {
    let q = question
        .trim_end()
        .trim_end_matches("Press Enter to accept, or type n and Enter to stop:")
        .trim_end()
        .to_string();
    *lock(&app.state::<App>().talk.asking) = Some(Asking {
        kind: "consent",
        text: q,
        until: None,
    });
    pill(app, "wait", "Answer the question in Freefall", None);
    let _ = app.emit_to(POPOVER, "talk", ());
    if let Some(window) = app.get_webview_window(POPOVER) {
        show_popover(&window, None);
    }
}

/// Drive wants to send, delete, pay or type a password: the ask card in the
/// popover, with the step and a countdown. Nothing runs until the user
/// answers; no answer is Deny. The window in front gets the focus back.
fn confirm(app: &AppHandle, summary: String, wait: Duration) {
    let state = app.state::<App>();
    state.talk.front.store(imp::foreground(), Ordering::SeqCst);
    *lock(&state.talk.asking) = Some(Asking {
        kind: "confirm",
        text: summary.clone(),
        until: Some(Instant::now() + wait),
    });
    pill(app, "wait", "Allow or deny the step in Freefall", None);
    overlay::send(
        app,
        Show::Ask {
            text: summary,
            secs: wait.as_secs_f64(),
        },
    );
    let _ = app.emit_to(POPOVER, "talk", ());
    if let Some(window) = app.get_webview_window(POPOVER) {
        show_popover(&window, None);
    }
}

/// The question is answered: put the popover away and give the focus back
/// before the next screen is taken or step runs, so the screen is the
/// user's own and the step lands where it should.
fn answered(app: &AppHandle, drive: bool) {
    let state = app.state::<App>();
    if lock(&state.talk.asking).take().is_none() {
        return;
    }
    if let Some(window) = app.get_webview_window(POPOVER) {
        let _ = window.hide();
    }
    imp::restore_foreground(state.talk.front.load(Ordering::SeqCst));
    // Let the popover leave the screen before the capture.
    std::thread::sleep(Duration::from_millis(250));
    let (kind, text) = working(drive);
    pill(app, kind, text, None);
}

/// Show the pill with `text`; hide it after `secs` (None: until the next
/// call). With the buddy on, the buddy says it and the pill stays hidden.
/// Never call it holding an App lock.
pub fn pill(app: &AppHandle, state: &'static str, text: impl AsRef<str>, secs: Option<u64>) {
    let shown = PILL_SHOWN.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(window) = app.get_webview_window(PILL) else {
        return;
    };
    if overlay::on(app) {
        imp::hide(&window);
        return overlay::status(app, state, text.as_ref(), secs);
    }
    let _ = app.emit_to(
        PILL,
        "pill",
        PillEvent {
            state,
            text: text.as_ref().to_string(),
            level: 0.0,
        },
    );
    place(app, &window);
    imp::show(&window);
    if let Some(secs) = secs {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(secs));
            if PILL_SHOWN.load(Ordering::SeqCst) == shown {
                imp::hide(&window);
            }
        });
    }
}

/// Bottom centre of the screen the mouse is on, above the taskbar.
fn place(app: &AppHandle, window: &WebviewWindow) {
    let (x, y) = imp::cursor().unwrap_or((0.0, 0.0));
    let monitor = app
        .monitor_from_point(x, y)
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(m) = monitor else { return };
    let area = m.work_area();
    let size = window.outer_size().unwrap_or_default();
    let gap = (24.0 * m.scale_factor()) as i32;
    let px = area.position.x + (area.size.width as i32 - size.width as i32) / 2;
    let py = area.position.y + area.size.height as i32 - size.height as i32 - gap;
    let _ = window.set_position(PhysicalPosition::new(px, py));
}

/// Make the pill: click-through, and left out of screen captures.
pub fn init_pill(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(PILL) {
        let _ = window.set_ignore_cursor_events(true);
        if !debug::pill_in_captures() {
            imp::exclude_from_capture(&window);
        }
    }
}

#[cfg(windows)]
pub(crate) mod imp {
    use tauri::WebviewWindow;
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, SW_HIDE, SW_SHOWNOACTIVATE, SetForegroundWindow, SetWindowDisplayAffinity,
        ShowWindowAsync, WDA_EXCLUDEFROMCAPTURE,
    };

    fn hwnd(w: &WebviewWindow) -> Option<HWND> {
        w.hwnd().ok().map(|h| HWND(h.0))
    }

    // ShowWindowAsync: it posts, so a thread holding a lock the UI thread
    // waits for cannot hang the app. SW_SHOWNOACTIVATE keeps the focus
    // where the user has it.
    pub fn show(w: &WebviewWindow) {
        if let Some(h) = hwnd(w) {
            // SAFETY: a window this process owns.
            unsafe {
                let _ = ShowWindowAsync(h, SW_SHOWNOACTIVATE);
            }
        }
    }

    pub fn hide(w: &WebviewWindow) {
        if let Some(h) = hwnd(w) {
            // SAFETY: as above.
            unsafe {
                let _ = ShowWindowAsync(h, SW_HIDE);
            }
        }
    }

    pub fn exclude_from_capture(w: &WebviewWindow) {
        if let Some(h) = hwnd(w) {
            // SAFETY: as above.
            unsafe {
                let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
            }
        }
    }

    /// The mouse, in physical pixels (the client's points on Windows).
    pub fn cursor() -> Option<(f64, f64)> {
        let mut p = POINT::default();
        // SAFETY: writes one POINT.
        unsafe { GetCursorPos(&mut p) }.ok()?;
        Some((p.x as f64, p.y as f64))
    }

    pub fn foreground() -> isize {
        // SAFETY: no arguments.
        unsafe { GetForegroundWindow() }.0 as isize
    }

    pub fn restore_foreground(h: isize) {
        if h != 0 {
            // SAFETY: a window handle; a stale one only fails.
            unsafe {
                let _ = SetForegroundWindow(HWND(h as *mut _));
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) mod imp {
    use tauri::WebviewWindow;
    pub fn show(w: &WebviewWindow) {
        let _ = w.show();
    }
    pub fn hide(w: &WebviewWindow) {
        let _ = w.hide();
    }
    pub fn exclude_from_capture(_: &WebviewWindow) {}
    pub fn cursor() -> Option<(f64, f64)> {
        None
    }
    pub fn foreground() -> isize {
        0
    }
    pub fn restore_foreground(_: isize) {}
}

/// Development builds only: FREEFALL_TALK_WAV stands in for the microphone
/// (a 24 kHz mono 16-bit WAV), so voice runs can be tested without anyone
/// talking. Release builds always use the microphone.
pub mod debug {
    /// A second launch with this runs the test recording (development builds).
    pub const TALK_ARG: &str = "--debug-talk";

    #[cfg(debug_assertions)]
    pub fn recording(pcm: Vec<u8>) -> Vec<u8> {
        match wav() {
            Some(Ok(w)) => w,
            Some(Err(e)) => {
                eprintln!("FREEFALL_TALK_WAV: {e}");
                pcm
            }
            None => pcm,
        }
    }

    #[cfg(not(debug_assertions))]
    pub fn recording(pcm: Vec<u8>) -> Vec<u8> {
        pcm
    }

    pub fn enabled() -> bool {
        cfg!(debug_assertions) && std::env::var_os("FREEFALL_TALK_WAV").is_some()
    }

    /// FREEFALL_PILL_IN_CAPTURES=1 (development builds): leave the pill in
    /// screenshots, to take pictures of it.
    pub fn pill_in_captures() -> bool {
        cfg!(debug_assertions) && std::env::var_os("FREEFALL_PILL_IN_CAPTURES").is_some()
    }

    /// FREEFALL_KEEP_POPOVER=1 (development builds): the popover stays when
    /// it loses the focus, so UI Automation tests can read it.
    pub fn keep_popover() -> bool {
        cfg!(debug_assertions) && std::env::var_os("FREEFALL_KEEP_POPOVER").is_some()
    }

    #[cfg(debug_assertions)]
    fn wav() -> Option<Result<Vec<u8>, String>> {
        let path = std::env::var_os("FREEFALL_TALK_WAV")?;
        Some(std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| pcm(&b)))
    }

    /// The samples of a 24 kHz mono PCM16 WAV.
    #[cfg(any(debug_assertions, test))]
    pub fn pcm(b: &[u8]) -> Result<Vec<u8>, String> {
        if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
            return Err("not a WAV file".into());
        }
        let mut at = 12;
        let mut format_ok = false;
        while at + 8 <= b.len() {
            let id = &b[at..at + 4];
            let len = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]) as usize;
            let body = b.get(at + 8..(at + 8 + len).min(b.len())).ok_or("cut short")?;
            if id == b"fmt " && body.len() >= 16 {
                let tag = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let bits = u16::from_le_bytes([body[14], body[15]]);
                format_ok = tag == 1 && channels == 1 && rate == crate::mic::RATE && bits == 16;
            } else if id == b"data" {
                if !format_ok {
                    return Err("use a 24 kHz mono 16-bit WAV".into());
                }
                return Ok(body[..body.len() & !1].to_vec());
            }
            at += 8 + len + (len & 1);
        }
        Err("no sound in the WAV".into())
    }
}

#[cfg(test)]
mod tests {
    use super::debug::pcm;

    fn wav(rate: u32, channels: u16, data: &[u8]) -> Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(channels.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * 2 * channels as u32).to_le_bytes());
        b.extend((2 * channels).to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        b
    }

    #[test]
    fn a_wav_gives_its_samples_only_in_the_brains_format() {
        assert_eq!(pcm(&wav(24_000, 1, &[1, 2, 3, 4])).unwrap(), vec![1, 2, 3, 4]);
        assert!(pcm(&wav(16_000, 1, &[1, 2])).is_err());
        assert!(pcm(&wav(24_000, 2, &[1, 2])).is_err());
        assert!(pcm(b"nope").is_err());
    }
}
