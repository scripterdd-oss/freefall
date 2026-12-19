//! Freefall for Windows: the tray app.
//!
//! A tray icon and a small popover around the Windows client. It starts and
//! stops the brain the same way `freefall-windows` does (the bundled Python,
//! a fresh owner token, the next free port when another program holds 8765)
//! and can start itself at sign-in.
//!
//! The setup window picks the model, keeps its API key in Windows
//! Credential Manager, says what leaves the PC and runs one dry run on the
//! real screen. The brain gets the model as `--app-provider` and the key in
//! its own environment, as from the Mac app.
//!
//! Hold to talk (talk.rs): hold the talk keys, say what you want, let go.
//! The brain turns the recording into text (`--stt`) and plans. With Listen
//! for "freefall" on (wake.rs), "freefall, open Notepad" does the same with
//! no keys. The popover also takes a typed request. Both are dry runs until the user allows Drive
//! in Settings > Drive and picks Drive in the popover; a drive run asks in
//! the popover before each send, delete, pay or password step. The setup's
//! test is always a dry run.
//!
//! The buddy (overlay.rs): a small orange Drop by the mouse that flies to
//! where each step acts and says what Freefall does. It never takes a click
//! and no screen capture shows it. Allow and Deny stay in the popover.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod creds;
mod hotkey;
mod local;
mod mic;
mod overlay;
mod settings;
mod talk;
mod test_run;
mod wake;

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use freefall_client_core::disclosure;
use freefall_client_core::owner::{self, Place};
use freefall_client_core::protocol::DEFAULT_BRAIN_URL;
use freefall_client_core::transport;
use freefall_windows::brain::{self, StartedBrain};
use serde::Serialize;
use settings::{PROVIDERS, Provider, Settings};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent, Wry,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

const POPOVER: &str = "popover";
const SETUP: &str = "setup";
const TRAY: &str = "main";
/// Given by the sign-in entry, so a start at sign-in stays in the tray.
const AUTOSTART_ARG: &str = "--autostart";
/// Tells the brain which key variables the app put in its environment
/// (names only), as the Mac app does.
const APP_KEYS_ENV: &str = "FREEFALL_APP_KEYS";
/// No console window for the brain's Python.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    #[default]
    Stopped,
    Starting,
    Running,
}

/// The brain this app started, if any. Dropping `started` stops it.
#[derive(Default)]
struct Brain {
    phase: Phase,
    started: Option<StartedBrain>,
    url: Option<String>,
    /// The token the brain proves to this app's sessions.
    owner_token: Option<String>,
    /// The model and speech to text it was started with (Settings::launch).
    spec: Option<String>,
    /// Why the last start failed or the brain stopped, or a port note.
    note: Option<String>,
}

#[derive(Default)]
struct App {
    brain: Mutex<Brain>,
    settings: Mutex<Settings>,
    /// When the popover last hid on losing focus: a click on the tray icon
    /// takes the focus first, and must not show it again at once.
    hidden_at: Mutex<Option<Instant>>,
    /// A run is under way (the setup's test or a talk request): one at a
    /// time. `answer` is where its consent answer goes.
    busy: AtomicBool,
    answer: Mutex<Option<Sender<bool>>>,
    talk: talk::TalkState,
    wake: wake::WakeState,
    /// The local speech model is downloading.
    installing: AtomicBool,
}

struct Menus {
    autostart: CheckMenuItem<Wry>,
    wake: CheckMenuItem<Wry>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Serialize)]
struct Status {
    phase: Phase,
    url: Option<String>,
    note: Option<String>,
    autostart: bool,
    version: &'static str,
    /// "OpenRouter, anthropic/claude-haiku-5.5"
    model: String,
    talk: TalkView,
    /// The question a run waits on, for the popover to show.
    ask: Option<String>,
    /// "consent" or "confirm"
    ask_kind: Option<&'static str>,
    /// Seconds left before no answer is Deny (confirm only).
    ask_left: Option<u64>,
    /// "drive" or "dry-run": what the next request does.
    mode: &'static str,
    /// Why Drive cannot be picked now.
    drive_blocked: Option<&'static str>,
    busy: bool,
    /// A development build with FREEFALL_TALK_WAV: the popover offers a
    /// button that talks with that file.
    debug_talk: bool,
}

#[derive(Serialize)]
struct TalkView {
    on: bool,
    keys: String,
    /// Why the talk keys do not work.
    problem: Option<String>,
    /// The last talk request and how it ended.
    last: Option<String>,
}

/// The brain's Python: the bundled one in an install; in a development
/// build only, the one FREEFALL_PYTHON names (as the client's e2e tests).
fn brain_python() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find this app: {e}"))?;
    if let Some(python) = brain::bundled_python(&exe) {
        return Ok(python);
    }
    if cfg!(debug_assertions)
        && let Some(python) = std::env::var_os("FREEFALL_PYTHON")
    {
        return Ok(python.into());
    }
    Err("No brain is installed next to this app.".into())
}

/// Start a brain this app owns, as `brain::ensure` does for the CLI, with
/// the model the settings name and its key. A brain someone else runs is
/// not used: the app's sessions need one that proves its token.
fn start_brain(s: &Settings) -> Result<(StartedBrain, String, String, Option<String>), String> {
    settings::check(s)?;
    let p = s.provider();
    let mut keys = Vec::new();
    if let Some(env) = p.key_env {
        match creds::load(env) {
            Some(k) if !k.is_empty() => keys.push((env, k)),
            _ => return Err(format!("Add your {} key in Settings first.", p.name)),
        }
    }
    // Speech to text with OpenAI needs its key too (the same one when the
    // model is OpenAI's).
    if let Some(env) = s.stt_key()
        && !keys.iter().any(|(e, _)| *e == env)
    {
        match creds::load(env) {
            Some(k) if !k.is_empty() => keys.push((env, k)),
            _ => return Err("Add your OpenAI key in Settings > Voice, or pick another way to hear you.".into()),
        }
    }
    let python = brain_python()?;
    let asked = transport::loopback_addr(DEFAULT_BRAIN_URL)?;
    match owner::place(asked, &|a| owner::listener(a, Duration::from_secs(1)))? {
        Place::Use(addr) => Err(format!(
            "Another Freefall brain already runs at {}. Close it, then start again.",
            owner::url(addr)
        )),
        Place::Start { addr, moved } => {
            let token = owner::random_hex()?;
            let mut cmd = brain::command(&python, addr, &token);
            cmd.arg("--app-provider").arg(s.spec()).arg("--stt").arg(s.stt());
            no_window(&mut cmd);
            if p.on_this_pc() && std::env::var_os("FREEFALL_MAX_SECONDS").is_none() {
                cmd.env("FREEFALL_MAX_SECONDS", settings::LOCAL_TASK_SECONDS.to_string());
            }
            if !keys.is_empty() {
                let names: Vec<&str> = keys.iter().map(|(e, _)| *e).collect();
                cmd.env(APP_KEYS_ENV, names.join(","));
            }
            for (env, k) in keys {
                cmd.env(env, k);
            }
            let started = StartedBrain::start(cmd, addr, brain::START_WAIT)?;
            Ok((started, owner::url(addr), token, moved))
        }
    }
}

fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

fn model_label(s: &Settings) -> String {
    let p = s.provider();
    if p.vendor == "fake" {
        "Demo (no key, nothing leaves this PC)".into()
    } else {
        format!("{}, {}", p.name, s.model())
    }
}

fn status(app: &AppHandle) -> Status {
    let state = app.state::<App>();
    let mut b = lock(&state.brain);
    // A brain that exited on its own: say why, once.
    if let Some(started) = b.started.as_mut()
        && let Some(why) = started.exited()
    {
        b.started = None;
        b.phase = Phase::Stopped;
        b.url = None;
        b.owner_token = None;
        b.spec = None;
        b.note = Some(why.lines().last().unwrap_or("The brain stopped.").to_string());
    }
    let (phase, url, note) = (b.phase, b.url.clone(), b.note.clone());
    drop(b);
    let s = lock(&state.settings).clone();
    let asking = lock(&state.talk.asking).clone();
    Status {
        phase,
        url,
        note,
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        version: env!("CARGO_PKG_VERSION"),
        model: model_label(&s),
        talk: TalkView {
            on: s.voice() != "off",
            keys: hotkey::Keys::parse(&s.talk_keys).map_or(s.talk_keys.clone(), |k| k.text()),
            problem: lock(&state.talk.problem).clone(),
            last: lock(&state.talk.last).clone(),
        },
        ask: asking.as_ref().map(|a| a.text.clone()),
        ask_kind: asking.as_ref().map(|a| a.kind),
        ask_left: asking
            .as_ref()
            .and_then(|a| a.until)
            .map(|t| t.saturating_duration_since(Instant::now()).as_secs()),
        mode: if s.drive() { "drive" } else { "dry-run" },
        drive_blocked: s.drive_blocked(),
        busy: state.busy.load(Ordering::SeqCst),
        debug_talk: talk::debug::enabled(),
    }
}

fn set_tooltip(app: &AppHandle, phase: Phase) {
    let text = match phase {
        Phase::Stopped => "Freefall: brain stopped",
        Phase::Starting => "Freefall: starting the brain",
        Phase::Running => "Freefall: brain running",
    };
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some(text));
    }
}

/// Start the brain and wait for it. Ok at once when it runs; waits for a
/// start already under way.
fn start_blocking(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<App>();
    {
        let mut b = lock(&state.brain);
        match b.phase {
            Phase::Running => return Ok(()),
            Phase::Starting => {
                drop(b);
                loop {
                    std::thread::sleep(Duration::from_millis(200));
                    let b = lock(&state.brain);
                    match b.phase {
                        Phase::Starting => continue,
                        Phase::Running => return Ok(()),
                        Phase::Stopped => return Err(b.note.clone().unwrap_or("The brain did not start.".into())),
                    }
                }
            }
            Phase::Stopped => {
                b.phase = Phase::Starting;
                b.note = None;
            }
        }
    }
    set_tooltip(app, Phase::Starting);
    let s = lock(&state.settings).clone();
    let result = start_brain(&s);
    let mut b = lock(&state.brain);
    let outcome = match result {
        Ok((started, url, token, moved)) => {
            b.started = Some(started);
            b.url = Some(url);
            b.owner_token = Some(token);
            b.spec = Some(s.launch());
            b.note = moved;
            b.phase = Phase::Running;
            Ok(())
        }
        Err(e) => {
            b.phase = Phase::Stopped;
            b.note = Some(e.clone());
            Err(e)
        }
    };
    let phase = b.phase;
    drop(b);
    set_tooltip(app, phase);
    outcome
}

fn begin_start(app: &AppHandle) {
    let app = app.clone();
    // Starting waits for the brain to listen (up to a minute): off the UI thread.
    std::thread::spawn(move || {
        let _ = start_blocking(&app);
    });
}

fn stop(app: &AppHandle) {
    let started = {
        let state = app.state::<App>();
        let mut b = lock(&state.brain);
        if b.phase == Phase::Starting {
            return;
        }
        b.phase = Phase::Stopped;
        b.url = None;
        b.owner_token = None;
        b.spec = None;
        b.note = None;
        b.started.take()
    };
    // Dropping it stops the brain (and the brain also exits when its stdin closes).
    drop(started);
    set_tooltip(app, Phase::Stopped);
}

fn set_autostart(app: &AppHandle, on: bool) -> Result<bool, String> {
    let launch = app.autolaunch();
    if on { launch.enable() } else { launch.disable() }.map_err(|e| e.to_string())?;
    let now = launch.is_enabled().unwrap_or(false);
    let _ = app.state::<Menus>().autostart.set_checked(now);
    Ok(now)
}

fn quit(app: &AppHandle) {
    stop(app);
    app.exit(0);
}

/// Show the popover above the tray icon (the taskbar is at the bottom on
/// most desktops), kept on the screen.
fn show_popover(window: &WebviewWindow, near: Option<PhysicalPosition<f64>>) {
    let size = window.outer_size().unwrap_or_default();
    let (w, h) = (size.width as i32, size.height as i32);
    let monitor = window.primary_monitor().ok().flatten();
    let (mw, mh) = monitor
        .as_ref()
        .map_or((1920, 1080), |m| (m.size().width as i32, m.size().height as i32));
    let (x, y) = match near {
        Some(p) => (p.x as i32 - w / 2, p.y as i32 - h - 16),
        None => (mw - w - 16, mh - h - 64),
    };
    let x = x.clamp(8, (mw - w - 8).max(8));
    let y = y.clamp(8, (mh - h - 8).max(8));
    let _ = window.set_position(PhysicalPosition::new(x, y));
    let _ = window.show();
    let _ = window.set_focus();
}

fn toggle_popover(app: &AppHandle, near: Option<PhysicalPosition<f64>>) {
    let Some(window) = app.get_webview_window(POPOVER) else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
        return;
    }
    let just_hidden = lock(&app.state::<App>().hidden_at).is_some_and(|t| t.elapsed() < Duration::from_millis(300));
    if !just_hidden {
        show_popover(&window, near);
    }
}

/// The setup window: the first-run pages, and Settings later. Made on its
/// own thread: on Windows a window made in a command or an event handler
/// never draws (wry #583).
fn open_setup(app: &AppHandle) {
    if let Some(popover) = app.get_webview_window(POPOVER) {
        let _ = popover.hide();
    }
    let app = app.clone();
    std::thread::spawn(move || show_setup(&app));
}

fn show_setup(app: &AppHandle) {
    let title = if lock(&app.state::<App>().settings).onboarded {
        "Freefall settings"
    } else {
        "Freefall setup"
    };
    let window = match app.get_webview_window(SETUP) {
        Some(w) => w,
        None => match WebviewWindowBuilder::new(app, SETUP, WebviewUrl::App("setup.html".into()))
            .title(title)
            .inner_size(560.0, 720.0)
            .resizable(false)
            .maximizable(false)
            .center()
            .build()
        {
            Ok(w) => w,
            Err(_) => return,
        },
    };
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

#[tauri::command]
fn get_status(app: AppHandle) -> Status {
    status(&app)
}

#[tauri::command]
fn start(app: AppHandle) {
    begin_start(&app);
}

#[tauri::command]
fn stop_brain(app: AppHandle) {
    stop(&app);
}

#[tauri::command]
fn autostart(app: AppHandle, on: bool) -> Result<bool, String> {
    set_autostart(&app, on)
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    quit(&app);
}

#[tauri::command]
fn hide_popover(app: AppHandle) {
    // Putting the question away is a no: nothing is shared.
    decline_ask(&app);
    if let Some(window) = app.get_webview_window(POPOVER) {
        let _ = window.hide();
    }
}

/// A question left unanswered in the popover (consent or a drive step): no.
fn decline_ask(app: &AppHandle) {
    let state = app.state::<App>();
    if lock(&state.talk.asking).is_some()
        && let Some(tx) = lock(&state.answer).as_ref()
    {
        let _ = tx.send(false);
    }
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    open_setup(&app);
}

/// A provider as the setup shows it: never the key, only whether one is saved.
#[derive(Serialize)]
struct ProviderView {
    #[serde(flatten)]
    provider: &'static Provider,
    key_saved: bool,
}

#[derive(Serialize)]
struct SetupState {
    providers: Vec<ProviderView>,
    provider: String,
    model: String,
    onboarded: bool,
    allow_drive: bool,
    show_buddy: bool,
    follow_cursor: bool,
}

#[tauri::command]
fn get_setup(app: AppHandle) -> SetupState {
    let s = lock(&app.state::<App>().settings).clone();
    SetupState {
        providers: PROVIDERS
            .iter()
            .map(|p| ProviderView {
                provider: p,
                key_saved: p.key_env.is_some_and(creds::saved),
            })
            .collect(),
        provider: s.provider,
        model: s.model,
        onboarded: s.onboarded,
        allow_drive: s.allow_drive,
        show_buddy: s.show_buddy,
        follow_cursor: s.follow_cursor,
    }
}

/// Settings > Voice: the buddy by the mouse, and whether it follows the
/// mouse while nothing runs. Off: the pill at the bottom of the screen.
#[tauri::command]
fn set_buddy(app: AppHandle, show: bool, follow: bool) -> Result<(), String> {
    let state = app.state::<App>();
    let mut next = lock(&state.settings).clone();
    next.show_buddy = show;
    next.follow_cursor = follow;
    settings::save(&next)?;
    *lock(&state.settings) = next;
    overlay::apply(&app);
    Ok(())
}

/// Settings > Drive: let Freefall use the mouse and keyboard. The page
/// explains it before it sends `true`. Turning it off also puts the popover
/// back on Dry run.
#[tauri::command]
fn set_drive(app: AppHandle, allow: bool) -> Result<(), String> {
    let state = app.state::<App>();
    let mut next = lock(&state.settings).clone();
    next.allow_drive = allow;
    if !allow {
        next.mode = "dry-run".into();
    }
    settings::save(&next)?;
    *lock(&state.settings) = next;
    Ok(())
}

/// The popover's Dry run / Drive pick. Drive only once it is allowed and the
/// model can drive.
#[tauri::command]
fn set_mode(app: AppHandle, mode: String) -> Result<(), String> {
    let state = app.state::<App>();
    let mut next = lock(&state.settings).clone();
    match mode.as_str() {
        "dry-run" => {}
        "drive" => {
            if let Some(why) = next.drive_blocked() {
                return Err(why.into());
            }
        }
        _ => return Err("Pick Dry run or Drive.".into()),
    }
    next.mode = mode;
    settings::save(&next)?;
    *lock(&state.settings) = next;
    Ok(())
}

/// A request typed in the popover. It runs on the window in front once the
/// popover is gone, as a dry run or in Drive, as the popover picked.
#[tauri::command]
fn ask_text(app: AppHandle, text: String) -> Result<(), String> {
    let text = text.trim().to_string();
    if text.is_empty() || text.len() > 500 || text.contains(['\r', '\n']) {
        return Err("Type what you want, in one short line.".into());
    }
    talk::typed(&app, text)
}

/// Save the model and, when given, its key. A running brain restarts when
/// its model or key changed, so the next run uses them.
#[tauri::command]
fn save_setup(app: AppHandle, provider: String, model: String, key: Option<String>) -> Result<(), String> {
    let state = app.state::<App>();
    let mut next = lock(&state.settings).clone();
    next.provider = provider;
    next.model = model.trim().to_string();
    settings::check(&next)?;
    let p = next.provider();
    let key = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    if let (Some(env), Some(k)) = (p.key_env, &key) {
        check_key(k)?;
        creds::save(env, k)?;
    }
    if p.key_env.is_some_and(|env| !creds::saved(env)) {
        return Err(format!("Paste your {} key.", p.name));
    }
    settings::save(&next)?;
    let launch = next.launch();
    *lock(&state.settings) = next;
    restart_if_changed(&app, &launch, key.is_some());
    Ok(())
}

fn check_key(k: &str) -> Result<(), String> {
    if k.len() > 500 || k.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("That does not look like an API key: paste it again.".into());
    }
    Ok(())
}

/// A running brain restarts when what it was started with changed (or a
/// key it uses was replaced), so the next run uses the new settings. Not
/// during a run.
fn restart_if_changed(app: &AppHandle, launch: &str, new_key: bool) {
    let state = app.state::<App>();
    let restart = {
        let b = lock(&state.brain);
        b.phase == Phase::Running && (b.spec.as_deref() != Some(launch) || new_key)
    };
    if restart && !state.busy.load(Ordering::SeqCst) {
        stop(app);
        begin_start(app);
    }
}

#[tauri::command]
fn remove_key(app: AppHandle, provider: String) -> Result<(), String> {
    let p = settings::provider(&provider).ok_or("Pick a model service.")?;
    if let Some(env) = p.key_env {
        creds::remove(env)?;
        // A brain started with that key keeps it in memory: stop it.
        let state = app.state::<App>();
        let uses = {
            let s = lock(&state.settings);
            s.provider == p.name || s.stt_key() == Some(env)
        };
        if uses && !state.busy.load(Ordering::SeqCst) {
            stop(&app);
        }
    }
    Ok(())
}

/// Who receives the screen with this model: None when it stays on this PC.
#[tauri::command]
fn recipient(provider: String, model: String) -> Option<String> {
    let s = Settings {
        provider,
        model,
        ..Settings::default()
    };
    disclosure::recipient(&s.spec(), &disclosure::env_base_url)
}

#[tauri::command]
async fn local_models(vendor: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || local::models(&vendor))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Clone, Serialize)]
struct TestEvent {
    kind: &'static str,
    text: String,
}

/// The setup's test: start the brain if needed, then one dry run on the real
/// screen. Progress, the consent question and the end come as "test" events.
#[tauri::command]
fn run_test(app: AppHandle, text: String) -> Result<(), String> {
    let text = text.trim().to_string();
    if text.is_empty() || text.len() > 500 || text.contains(['\r', '\n']) {
        return Err("Type what you want Freefall to try, in one short line.".into());
    }
    let state = app.state::<App>();
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("A test or a talk request is already running.".into());
    }
    let (tx, rx) = mpsc::channel();
    *lock(&state.answer) = Some(tx);
    std::thread::spawn(move || {
        let out = app.clone();
        let send: Arc<dyn Fn(&'static str, String) + Send + Sync> = Arc::new(move |kind, text| {
            let _ = out.emit_to(SETUP, "test", TestEvent { kind, text });
        });
        let result = (|| {
            if lock(&app.state::<App>().brain).phase != Phase::Running {
                send("line", "Starting the brain. Up to a minute the first time.".into());
            }
            start_blocking(&app)?;
            let (url, token) = {
                let state = app.state::<App>();
                let b = lock(&state.brain);
                (b.url.clone().ok_or("The brain stopped.")?, b.owner_token.clone())
            };
            let lines = send.clone();
            let buddy = app.clone();
            let emit: test_run::Emit = Arc::new(move |e| match e {
                test_run::Event::Line(l) => lines("line", l),
                test_run::Event::Ask(q) => lines("ask", q),
                // A dry run never asks before a step.
                test_run::Event::Confirm(..) | test_run::Event::Answered => {}
                // The buddy flies to each planned step.
                test_run::Event::Live(l) => overlay::live(&buddy, l, false),
            });
            test_run::run(&url, token, &test_run::Request::Text(text), None, rx, None, emit)
        })();
        let state = app.state::<App>();
        *lock(&state.answer) = None;
        state.busy.store(false, Ordering::SeqCst);
        let (kind, said) = if result.is_ok() {
            ("done", "Done")
        } else {
            ("error", "Stopped")
        };
        overlay::status(&app, kind, said, Some(4));
        match result {
            Ok(()) => send("done", "Done. Freefall planned and did nothing on your screen.".into()),
            Err(e) => send("error", e),
        }
    });
    Ok(())
}

/// The user's answer to the consent question the test showed.
#[tauri::command]
fn test_answer(app: AppHandle, accept: bool) {
    if let Some(tx) = lock(&app.state::<App>().answer).as_ref() {
        let _ = tx.send(accept);
    }
}

#[derive(Serialize)]
struct VoiceState {
    /// "local", "openai" or "off"
    voice: &'static str,
    keys: String,
    openai_key_saved: bool,
    /// The local model: "ready", "missing", "needs-runtime", "unavailable"
    /// or "unknown".
    local: String,
    installing: bool,
    problem: Option<String>,
    /// Listen for "freefall", and why it does not listen when it should.
    wake: bool,
    wake_problem: Option<String>,
}

/// `python -m freefall.cli speech-model ...`, the way the brain runs.
fn speech_model(python: &Path, action: &str) -> Command {
    let mut cmd = Command::new(python);
    cmd.args([
        "-I",
        "-B",
        "-m",
        "freefall.cli",
        "speech-model",
        action,
        settings::LOCAL_SPEECH,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    no_window(&mut cmd);
    cmd
}

/// Whether the local speech model is on this PC.
fn local_speech_status() -> String {
    let Ok(python) = brain_python() else {
        return "unavailable".into();
    };
    let Ok(out) = speech_model(&python, "status").output() else {
        return "unknown".into();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines().map(str::trim);
    match lines.next() {
        Some(first @ ("unavailable" | "needs-runtime")) => first.into(),
        Some(_) => {
            let mine = text
                .lines()
                .find_map(|l| l.trim().strip_prefix(settings::LOCAL_SPEECH))
                .map(str::trim);
            match mine {
                Some("ready") => "ready".into(),
                Some(_) => "missing".into(),
                None => "unknown".into(),
            }
        }
        None => "unknown".into(),
    }
}

#[tauri::command]
async fn get_voice(app: AppHandle) -> VoiceState {
    let (voice, keys, problem, installing, wake, wake_problem) = {
        let state = app.state::<App>();
        let s = lock(&state.settings);
        (
            s.voice(),
            hotkey::Keys::parse(&s.talk_keys).map_or(s.talk_keys.clone(), |k| k.text()),
            lock(&state.talk.problem).clone(),
            state.installing.load(Ordering::SeqCst),
            s.wake(),
            lock(&state.wake.problem).clone(),
        )
    };
    let local = tauri::async_runtime::spawn_blocking(local_speech_status)
        .await
        .unwrap_or_else(|_| "unknown".into());
    VoiceState {
        voice,
        keys,
        openai_key_saved: creds::saved(settings::OPENAI_KEY),
        local,
        installing,
        problem,
        wake,
        wake_problem,
    }
}

/// Save how Freefall hears you and the talk keys. The keys are registered
/// before anything is saved: keys another app holds are refused.
#[tauri::command]
async fn save_voice(app: AppHandle, voice: String, keys: String, key: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || save_voice_now(&app, &voice, &keys, key))
        .await
        .map_err(|e| e.to_string())?
}

fn save_voice_now(app: &AppHandle, voice: &str, keys: &str, key: Option<String>) -> Result<String, String> {
    if !matches!(voice, "local" | "openai" | "off") {
        return Err("Pick how Freefall hears you.".into());
    }
    let keys = hotkey::Keys::parse(keys)?.text();
    let key = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    if voice == "openai" {
        if let Some(k) = &key {
            check_key(k)?;
            creds::save(settings::OPENAI_KEY, k)?;
        }
        if !creds::saved(settings::OPENAI_KEY) {
            return Err("Paste your OpenAI key.".into());
        }
    }
    let state = app.state::<App>();
    let old = lock(&state.settings).clone();
    let mut next = old.clone();
    next.voice = voice.into();
    next.talk_keys = keys.clone();
    *lock(&state.settings) = next.clone();
    if let Err(e) = talk::apply(app) {
        *lock(&state.settings) = old;
        let _ = talk::apply(app);
        return Err(e);
    }
    settings::save(&next)?;
    // Voice off: no listening for "freefall" either.
    wake::apply(app);
    show_wake(app);
    restart_if_changed(app, &next.launch(), key.is_some() && voice == "openai");
    Ok(keys)
}

/// Settings > Voice and the tray menu: listen for "freefall". It needs the
/// voice on and the speech model on this PC, which checks every phrase.
#[tauri::command]
async fn set_wake(app: AppHandle, on: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || set_wake_now(&app, on))
        .await
        .map_err(|e| e.to_string())?
}

fn set_wake_now(app: &AppHandle, on: bool) -> Result<(), String> {
    let result = (|| {
        let state = app.state::<App>();
        if on {
            if lock(&state.settings).voice() == "off" {
                return Err("Turn the voice on first: Settings > Voice.".into());
            }
            if local_speech_status() != "ready" {
                return Err("Download the speech model on this PC first: Settings > Voice, On this PC.".into());
            }
        }
        let mut next = lock(&state.settings).clone();
        next.wake_word = on;
        settings::save(&next)?;
        *lock(&state.settings) = next;
        wake::apply(app);
        Ok(())
    })();
    show_wake(app);
    result
}

/// The tray menu's tick says whether Freefall listens for "freefall".
fn show_wake(app: &AppHandle) {
    let on = lock(&app.state::<App>().settings).wake();
    if let Some(menus) = app.try_state::<Menus>() {
        let _ = menus.wake.set_checked(on);
    }
}

/// The Voice page records new talk keys: the current ones must not fire.
#[tauri::command]
async fn talk_pause(app: AppHandle, on: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || talk::pause(&app, on)).await;
}

#[derive(Clone, Serialize)]
struct SpeechEvent {
    /// progress, ready or error
    kind: &'static str,
    value: f32,
    text: String,
}

/// Download the local speech model. Progress comes as "speech" events.
#[tauri::command]
fn install_speech(app: AppHandle) -> Result<(), String> {
    let state = app.state::<App>();
    if state.installing.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let python = match brain_python() {
        Ok(p) => p,
        Err(e) => {
            state.installing.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    std::thread::spawn(move || {
        let send = |kind, value, text: String| {
            let _ = app.emit_to(SETUP, "speech", SpeechEvent { kind, value, text });
        };
        let mut ended = None;
        match speech_model(&python, "install").spawn() {
            Ok(mut child) => {
                if let Some(out) = child.stdout.take() {
                    for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                        let line = line.trim();
                        if let Some(p) = line.strip_prefix("progress ") {
                            send("progress", p.parse().unwrap_or(0.0), String::new());
                        } else if line == "ready" {
                            ended = Some(Ok(()));
                        } else if let Some(why) = line.strip_prefix("error ") {
                            ended = Some(Err(why.to_string()));
                        }
                    }
                }
                let _ = child.wait();
            }
            Err(e) => ended = Some(Err(format!("The download did not start: {e}"))),
        }
        app.state::<App>().installing.store(false, Ordering::SeqCst);
        match ended {
            Some(Ok(())) => {
                send("ready", 1.0, String::new());
                // A brain started before the model was here reloads it.
                if lock(&app.state::<App>().settings).voice() == "local" {
                    restart_if_changed(&app, "", false);
                }
            }
            Some(Err(why)) => send("error", 0.0, why),
            None => send("error", 0.0, "The download stopped. Try again.".into()),
        }
    });
    Ok(())
}

/// Development builds with FREEFALL_TALK_WAV: hold the talk keys for a
/// moment without a keyboard. The WAV stands in for what was recorded.
#[tauri::command]
fn debug_talk(app: AppHandle) -> Result<(), String> {
    if !talk::debug::enabled() {
        return Err("Only in a development build with FREEFALL_TALK_WAV.".into());
    }
    std::thread::spawn(move || {
        talk::down(&app);
        std::thread::sleep(Duration::from_millis(1200));
        talk::up(&app);
    });
    Ok(())
}

#[tauri::command]
fn finish_setup(app: AppHandle) -> Result<(), String> {
    let state = app.state::<App>();
    let mut next = lock(&state.settings).clone();
    next.onboarded = true;
    settings::save(&next)?;
    *lock(&state.settings) = next;
    if let Some(w) = app.get_webview_window(SETUP) {
        let _ = w.close();
    }
    if let Some(window) = app.get_webview_window(POPOVER) {
        show_popover(&window, None);
    }
    Ok(())
}

fn main() {
    let at_sign_in = std::env::args().any(|a| a == AUTOSTART_ARG);
    let app = tauri::Builder::default()
        // A second launch (the Start menu, a shortcut) shows this one's popover.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // Development builds: a second launch with this flag runs the
            // test recording, so a test needs no click on the popover.
            if talk::debug::enabled() && args.iter().any(|a| a == talk::debug::TALK_ARG) {
                let _ = debug_talk(app.clone());
                return;
            }
            // Development builds: a short scripted task on the buddy.
            if cfg!(debug_assertions) && args.iter().any(|a| a == overlay::debug::ARG) {
                overlay::debug::demo(app, &args);
                return;
            }
            if let Some(window) = app.get_webview_window(POPOVER) {
                show_popover(&window, None);
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![AUTOSTART_ARG]),
        ))
        .manage(App {
            settings: Mutex::new(settings::load()),
            ..App::default()
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            start,
            stop_brain,
            autostart,
            quit_app,
            hide_popover,
            open_settings,
            get_setup,
            save_setup,
            remove_key,
            recipient,
            local_models,
            run_test,
            test_answer,
            get_voice,
            save_voice,
            talk_pause,
            install_speech,
            debug_talk,
            finish_setup,
            set_drive,
            set_mode,
            ask_text,
            set_buddy,
            set_wake,
            overlay::buddy_screen
        ])
        .setup(move |app| {
            let handle = app.handle();
            let enabled = handle.autolaunch().is_enabled().unwrap_or(false);
            let open = MenuItem::with_id(handle, "open", "Open Freefall", true, None::<&str>)?;
            let settings_item = MenuItem::with_id(handle, "settings", "Settings", true, None::<&str>)?;
            let start_item = MenuItem::with_id(handle, "start", "Start brain", true, None::<&str>)?;
            let stop_item = MenuItem::with_id(handle, "stop", "Stop brain", true, None::<&str>)?;
            let sign_in = CheckMenuItem::with_id(handle, "autostart", "Start at sign-in", true, enabled, None::<&str>)?;
            let wake_on = lock(&handle.state::<App>().settings).wake();
            let wake_item =
                CheckMenuItem::with_id(handle, "wake", "Listen for \"freefall\"", true, wake_on, None::<&str>)?;
            let quit_item = MenuItem::with_id(handle, "quit", "Quit Freefall", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(handle)?;
            let sep2 = PredefinedMenuItem::separator(handle)?;
            let menu = Menu::with_items(
                handle,
                &[
                    &open,
                    &settings_item,
                    &sep,
                    &start_item,
                    &stop_item,
                    &wake_item,
                    &sign_in,
                    &sep2,
                    &quit_item,
                ],
            )?;
            app.manage(Menus {
                autostart: sign_in.clone(),
                wake: wake_item.clone(),
            });
            let icon = handle.default_window_icon().cloned().ok_or("no app icon")?;
            TrayIconBuilder::with_id(TRAY)
                .icon(icon)
                .tooltip("Freefall: brain stopped")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => toggle_popover(app, None),
                    "settings" => open_setup(app),
                    "start" => begin_start(app),
                    "stop" => stop(app),
                    "autostart" => {
                        let on = !app.autolaunch().is_enabled().unwrap_or(false);
                        let _ = set_autostart(app, on);
                    }
                    "wake" => {
                        let app = app.clone();
                        std::thread::spawn(move || {
                            let on = !lock(&app.state::<App>().settings).wake();
                            if let Err(e) = set_wake_now(&app, on) {
                                talk::pill(&app, "error", e, Some(8));
                            }
                        });
                    }
                    "quit" => quit(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        position,
                        ..
                    } = event
                    {
                        toggle_popover(tray.app_handle(), Some(position));
                    }
                })
                .build(handle)?;
            talk::init_pill(handle);
            overlay::init(handle);
            // Keys another app holds: the popover and Settings > Voice say so.
            let _ = talk::apply(handle);
            wake::apply(handle);
            // A first launch opens the setup, later ones show where Freefall
            // lives; a start at sign-in stays quiet.
            if !at_sign_in {
                if lock(&handle.state::<App>().settings).onboarded {
                    if let Some(window) = handle.get_webview_window(POPOVER) {
                        show_popover(&window, None);
                    }
                } else {
                    open_setup(handle);
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // The popover hides when it loses focus, and closing it only
            // hides it. A consent question in it stays until answered.
            WindowEvent::Focused(false) if window.label() == POPOVER => {
                if lock(&window.state::<App>().talk.asking).is_none() && !talk::debug::keep_popover() {
                    let _ = window.hide();
                    *lock(&window.state::<App>().hidden_at) = Some(Instant::now());
                }
            }
            WindowEvent::CloseRequested { api, .. } if window.label() == POPOVER => {
                api.prevent_close();
                decline_ask(window.app_handle());
                let _ = window.hide();
            }
            // Closing the setup while the test asks for consent is a no:
            // nothing is shared.
            WindowEvent::Destroyed if window.label() == SETUP => {
                let state = window.state::<App>();
                if lock(&state.talk.asking).is_none() {
                    lock(&state.answer).take();
                }
                // Talk keys paused for the Voice page come back.
                if state.talk.paused() {
                    let app = window.app_handle().clone();
                    std::thread::spawn(move || talk::pause(&app, false));
                }
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("Freefall could not start");
    app.run(|app, event| match event {
        // Closing the setup window must not end the tray app.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        // However the app ends, the brain it started stops with it.
        RunEvent::Exit => stop(app),
        _ => {}
    });
}
