//! The buddy: the Drop, a small orange teardrop by the mouse, like the Mac
//! app's. It follows the mouse, flies to where each step acts, and says what
//! Freefall does: a label under it and a speech bubble beside it.
//!
//! One see-through window per screen, always on top. It never takes the
//! focus or a click: every click goes through to the window under it, and
//! the client's check of the window under a click point never sees it. It
//! is left out of every screen capture, so the model never sees it. Nothing
//! here goes to the brain. Allow and Deny stay in the popover.
//!
//! Settings > Voice turns it off (the small pill at the bottom of the screen
//! comes back) or keeps it from following the mouse. While a full screen
//! app (a game, a video) is in front and nothing runs, it hides.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use freefall_client_core::session::Live;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::{App, lock};

/// The windows are "buddy-0", "buddy-1"...: one per screen.
pub const PREFIX: &str = "buddy-";
const TITLE: &str = "Freefall buddy";

/// What the buddy shows. Points are global screen pixels.
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Show {
    /// idle, listening, thinking, working, waiting, paused, error, done, or
    /// hint (a note while the Drop rests).
    State { state: &'static str, text: String },
    /// The microphone's level while listening, 0 to 1.
    Level { level: f32 },
    /// A line Freefall says: a speech bubble.
    Say { text: String },
    /// What the user said, as the brain heard it.
    Heard { text: String },
    /// A drive step waits for Allow in the popover: the step, and the
    /// seconds before no answer is Deny.
    Ask { text: String, secs: f64 },
    /// Where a step acts: the Drop flies there. `drive`: it really acts
    /// there; a dry run only plans.
    Point { x: f64, y: f64, drive: bool },
    /// Settings > Voice: follow the mouse, or stay put while idle.
    Follow { on: bool },
    /// Development builds' demo: put the Drop at a point at once.
    Park { x: f64, y: f64 },
}

/// The labels of the buddy windows now.
static WINDOWS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The buddy windows are on the screen.
static VISIBLE: AtomicBool = AtomicBool::new(false);
/// Something runs or shows (the state is not idle): stay up even in front
/// of a full screen app, and send the mouse even when it does not follow.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Settings > Voice > Follow my cursor, as the last check saw it.
static FOLLOW: AtomicBool = AtomicBool::new(true);
/// Counts state changes, so a timed state goes back to idle only if nothing
/// came after it.
static SHOWN: AtomicU64 = AtomicU64::new(0);
/// Look at the settings and screens now, not at the next check.
static NUDGE: AtomicBool = AtomicBool::new(true);

/// Settings > Voice > Show the buddy is on.
pub fn on(app: &AppHandle) -> bool {
    lock(&app.state::<App>().settings).show_buddy
}

fn follow(app: &AppHandle) -> bool {
    lock(&app.state::<App>().settings).follow_cursor
}

/// The windows now and what they were built for.
#[derive(Default)]
struct Built {
    /// The screens, as `screens` writes them.
    layout: String,
    /// Windows built so far, for new names.
    count: u64,
    /// Built at the last check: tell them their place again, in case the
    /// page was still loading.
    fresh: bool,
}

/// Start the buddy: its windows and the thread that feeds them the mouse.
/// The windows are built on that thread, never in an event handler (a
/// window built there stays blank).
pub fn init(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut built = Built::default();
        let mut checked: Option<Instant> = None;
        let mut last: Option<(f64, f64)> = None;
        loop {
            if NUDGE.swap(false, Ordering::SeqCst) || checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
                check(&app, &mut built);
                checked = Some(Instant::now());
            }
            // The mouse only when the Drop follows it or a task runs: an
            // idle buddy that stays put costs nothing.
            let wanted = FOLLOW.load(Ordering::SeqCst) || ACTIVE.load(Ordering::SeqCst);
            if VISIBLE.load(Ordering::SeqCst) && wanted {
                let now = imp::cursor();
                if now.is_some() && now != last {
                    last = now;
                    let (x, y) = now.unwrap_or_default();
                    emit(&app, "cursor", [x, y]);
                }
                std::thread::sleep(Duration::from_millis(16));
            } else {
                last = None;
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
}

/// The settings changed: show, hide or stop following at once.
pub fn apply(app: &AppHandle) {
    let on = follow(app);
    FOLLOW.store(on, Ordering::SeqCst);
    NUDGE.store(true, Ordering::SeqCst);
    emit(app, "buddy", Show::Follow { on });
}

/// The screens as a string: when it changes, the windows are built again.
fn screens(app: &AppHandle) -> (String, Vec<tauri::Monitor>) {
    let monitors = app.available_monitors().unwrap_or_default();
    let key = monitors
        .iter()
        .map(|m| {
            let (p, s) = (m.position(), m.size());
            format!("{},{},{}x{}@{}", p.x, p.y, s.width, s.height, m.scale_factor())
        })
        .collect::<Vec<_>>()
        .join(";");
    (key, monitors)
}

/// Once a second: build the windows for the screens there are, keep each
/// on its screen, and show or hide them.
fn check(app: &AppHandle, built: &mut Built) {
    FOLLOW.store(follow(app), Ordering::SeqCst);
    if !on(app) {
        set_visible(app, false);
        return;
    }
    let (key, monitors) = screens(app);
    if key != built.layout {
        set_visible(app, false);
        // Out of the lock first: destroying waits on the UI thread.
        let old = std::mem::take(&mut *lock(&WINDOWS));
        for label in old {
            if let Some(w) = app.get_webview_window(&label) {
                let _ = w.destroy();
            }
        }
        let mut labels = Vec::new();
        for i in 0..monitors.len() {
            // A new name each time: a window being destroyed keeps its own.
            built.count += 1;
            let label = format!("{PREFIX}{}-{i}", built.count);
            match build(app, &label) {
                Ok(_) => labels.push(label),
                Err(e) => eprintln!("buddy: no window for a screen: {e}"),
            }
        }
        *lock(&WINDOWS) = labels;
        built.layout = key;
        built.fresh = true;
    }
    // Each window covers its screen. A move between screens with another
    // scale can resize it, so look every time.
    let labels = lock(&WINDOWS).clone();
    for (label, m) in labels.iter().zip(&monitors) {
        let Some(w) = app.get_webview_window(label) else {
            continue;
        };
        let (p, s) = (*m.position(), *m.size());
        // One pixel short of the whole screen, so Windows never takes it for
        // a full screen app (which quiets notifications and hides the taskbar).
        let size = PhysicalSize::new(s.width, s.height.saturating_sub(1));
        let moved = w.outer_position().ok() != Some(p) || w.outer_size().ok() != Some(size);
        if moved {
            let _ = w.set_position(p);
            let _ = w.set_size(size);
        }
        if moved || built.fresh {
            let _ = w.emit_to(label.as_str(), "screen", ());
        }
    }
    built.fresh = false;
    let want = ACTIVE.load(Ordering::SeqCst) || !imp::full_screen_in_front();
    set_visible(app, want);
}

fn build(app: &AppHandle, label: &str) -> tauri::Result<WebviewWindow> {
    let w = WebviewWindowBuilder::new(app, label, WebviewUrl::App("buddy.html".into()))
        .title(TITLE)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .visible(false)
        .build()?;
    w.set_ignore_cursor_events(true)?;
    let ready = w.clone();
    // The window's own styles, on the thread that owns it.
    app.run_on_main_thread(move || {
        imp::tool_window(&ready);
        if !crate::talk::debug::pill_in_captures() {
            crate::talk::imp::exclude_from_capture(&ready);
        }
    })?;
    Ok(w)
}

fn set_visible(app: &AppHandle, on: bool) {
    if VISIBLE.swap(on, Ordering::SeqCst) == on {
        return;
    }
    let labels = lock(&WINDOWS).clone();
    for label in labels {
        if let Some(w) = app.get_webview_window(&label) {
            if on {
                crate::talk::imp::show(&w);
                imp::on_top(&w);
            } else {
                crate::talk::imp::hide(&w);
            }
        }
    }
    if on && let Some((x, y)) = imp::cursor() {
        emit(app, "cursor", [x, y]);
    }
}

fn emit<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    let labels = lock(&WINDOWS).clone();
    for label in labels {
        let _ = app.emit_to(label.as_str(), event, payload.clone());
    }
}

/// Tell the buddy something. Does nothing while it is off.
pub fn send(app: &AppHandle, show: Show) {
    if !on(app) {
        return;
    }
    let state = match &show {
        Show::State { state, .. } => Some(*state),
        Show::Ask { .. } => Some("waiting"),
        _ => None,
    };
    if let Some(state) = state {
        SHOWN.fetch_add(1, Ordering::SeqCst);
        let active = state != "idle";
        ACTIVE.store(active, Ordering::SeqCst);
        if active && !VISIBLE.load(Ordering::SeqCst) {
            set_visible(app, true);
        }
    }
    emit(app, "buddy", show);
}

/// A talk pill state for the buddy: listen, think, work, wait, done, error
/// or hint. After `secs` it goes back to idle, unless something came since.
pub fn status(app: &AppHandle, kind: &str, text: &str, secs: Option<u64>) {
    let state = match kind {
        "listen" => "listening",
        "think" => "thinking",
        "work" => "working",
        "wait" => "waiting",
        "done" => "done",
        "error" => "error",
        _ => "hint",
    };
    send(
        app,
        Show::State {
            state,
            text: text.to_string(),
        },
    );
    if let Some(secs) = secs {
        let shown = SHOWN.load(Ordering::SeqCst);
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(secs));
            if SHOWN.load(Ordering::SeqCst) == shown {
                send(
                    &app,
                    Show::State {
                        state: "idle",
                        text: String::new(),
                    },
                );
            }
        });
    }
}

/// What the session says while a task runs: the brain's labels, its lines
/// and where each step acts. `drive`: steps really act.
pub fn live(app: &AppHandle, l: Live, drive: bool) {
    match l {
        Live::Label { label, detail } => {
            let state = match label.as_str() {
                "Listening" => "listening",
                "Thinking" => "thinking",
                "Working" => "working",
                "Paused" => "paused",
                "Waiting for you" => "waiting",
                // Any other label leaves the Drop as it is.
                _ => return,
            };
            let text = if state == "working" {
                let what: String = detail.unwrap_or(label).chars().take(28).collect();
                if drive { what } else { format!("Plan: {what}") }
            } else {
                label
            };
            send(app, Show::State { state, text });
        }
        Live::Say(text) => send(app, Show::Say { text }),
        Live::Point { x, y } => send(app, Show::Point { x, y, drive }),
    }
}

#[derive(Serialize)]
pub struct Screen {
    /// The window's top left corner, in global screen pixels.
    x: i32,
    y: i32,
    scale: f64,
    follow: bool,
    cursor: Option<(f64, f64)>,
}

/// A buddy window asks where it is on the desktop.
#[tauri::command]
pub fn buddy_screen(window: WebviewWindow) -> Screen {
    let p = window.outer_position().unwrap_or_default();
    Screen {
        x: p.x,
        y: p.y,
        scale: window.scale_factor().unwrap_or(1.0),
        follow: follow(window.app_handle()),
        cursor: imp::cursor(),
    }
}

#[cfg(windows)]
mod imp {
    use tauri::WebviewWindow;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
        HWND_TOPMOST, IsZoomed, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW,
        SetWindowPos, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    pub use crate::talk::imp::cursor;

    fn hwnd(w: &WebviewWindow) -> Option<HWND> {
        w.hwnd().ok().map(|h| HWND(h.0))
    }

    /// Never in Alt+Tab, never activated by a click.
    pub fn tool_window(w: &WebviewWindow) {
        if let Some(h) = hwnd(w) {
            // SAFETY: a window this process owns; only its extended style.
            unsafe {
                let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
                SetWindowLongPtrW(
                    h,
                    GWL_EXSTYLE,
                    style | (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize,
                );
            }
        }
    }

    /// Above windows that went on top since it was made.
    pub fn on_top(w: &WebviewWindow) {
        if let Some(h) = hwnd(w) {
            // SAFETY: as above; it neither moves nor takes the focus, and
            // only posts the change (no wait on the window's thread).
            unsafe {
                let _ = SetWindowPos(
                    h,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
    }

    /// A game, a video or a presentation fills the screen in front.
    pub fn full_screen_in_front() -> bool {
        // SAFETY: reads only: the notification state, the window in front,
        // its class, process, rectangle and screen.
        unsafe {
            if let Ok(s) = SHQueryUserNotificationState()
                && (s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE)
            {
                return true;
            }
            let front = GetForegroundWindow();
            if front.is_invalid() || IsZoomed(front).as_bool() {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(front, Some(&mut pid));
            if pid == GetCurrentProcessId() {
                return false;
            }
            let mut class = [0u16; 64];
            let n = GetClassNameW(front, &mut class).max(0) as usize;
            let class = String::from_utf16_lossy(&class[..n]);
            if matches!(
                class.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
            let mut r = RECT::default();
            if GetWindowRect(front, &mut r).is_err() {
                return false;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
                return false;
            }
            let m = info.rcMonitor;
            r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub use crate::talk::imp::cursor;
    use tauri::WebviewWindow;
    pub fn tool_window(_: &WebviewWindow) {}
    pub fn on_top(_: &WebviewWindow) {}
    pub fn full_screen_in_front() -> bool {
        false
    }
}

/// Development builds only: a second launch with `--debug-overlay` plays a
/// short scripted task on the buddy (nothing runs, no brain), to look at it.
/// Points after the flag (`x,y`, global pixels): where it starts, a field
/// and a button. Without them it plays around the mouse.
pub mod debug {
    use std::time::Duration;

    use tauri::AppHandle;

    use super::{Show, send, status};

    pub const ARG: &str = "--debug-overlay";

    pub fn demo(app: &AppHandle, args: &[String]) {
        if !cfg!(debug_assertions) {
            return;
        }
        let points: Vec<(f64, f64)> = args
            .iter()
            .skip_while(|a| *a != ARG)
            .skip(1)
            .filter_map(|a| {
                let (x, y) = a.split_once(',')?;
                Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
            })
            .collect();
        let (cx, cy) = super::imp::cursor().unwrap_or((600.0, 400.0));
        let at = |i: usize, dx: f64, dy: f64| points.get(i).copied().unwrap_or((cx + dx, cy + dy));
        let (start, field, button) = (at(0, 40.0, 40.0), at(1, -260.0, -140.0), at(2, 220.0, 90.0));
        let app = app.clone();
        std::thread::spawn(move || {
            let wait = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
            let say = |s: Show| send(&app, s);
            say(Show::Follow { on: false });
            say(Show::Park { x: start.0, y: start.1 });
            status(&app, "listen", "Listening", None);
            for i in 0..26 {
                let level = 0.25 + 0.2 * ((i as f32) * 0.9).sin().abs() + 0.15 * ((i as f32) * 2.3).sin().abs();
                say(Show::Level { level });
                wait(60);
            }
            say(Show::Level { level: 0.0 });
            status(&app, "think", "Thinking", None);
            say(Show::Heard {
                text: "Fill in my name and press Save".into(),
            });
            wait(1500);
            say(Show::Say {
                text: "On it. Filling in your name.".into(),
            });
            status(&app, "work", "Typing your name", None);
            wait(400);
            say(Show::Point {
                x: field.0,
                y: field.1,
                drive: true,
            });
            wait(2000);
            status(&app, "work", "Pressing Save", None);
            say(Show::Point {
                x: button.0,
                y: button.1,
                drive: false,
            });
            wait(1600);
            say(Show::Ask {
                text: "Press Save to send the form".into(),
                secs: 15.0,
            });
            wait(3000);
            status(&app, "work", "Pressing Save", None);
            say(Show::Point {
                x: button.0,
                y: button.1,
                drive: true,
            });
            wait(1200);
            status(&app, "done", "Done", Some(4));
            say(Show::Say {
                text: "Saved. Your name is in the form.".into(),
            });
            wait(5000);
            let on = super::follow(&app);
            say(Show::Follow { on });
        });
    }
}
