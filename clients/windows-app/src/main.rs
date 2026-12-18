//! Freefall for Windows: the tray app.
//!
//! A tray icon and a small popover around the Windows client. It starts and
//! stops the brain the same way `freefall-windows` does (the bundled Python,
//! a fresh owner token, the next free port when another program holds 8765)
//! and can start itself at sign-in. Sessions, consent, voice and the overlay
//! come in later steps; nothing here shares the screen.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use freefall_client_core::owner::{self, Place};
use freefall_client_core::protocol::DEFAULT_BRAIN_URL;
use freefall_client_core::transport;
use freefall_windows::brain::{self, StartedBrain};
use serde::Serialize;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, PhysicalPosition, RunEvent, WebviewWindow, WindowEvent, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

const POPOVER: &str = "popover";
const TRAY: &str = "main";
/// Given by the sign-in entry, so a start at sign-in stays in the tray.
const AUTOSTART_ARG: &str = "--autostart";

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
    /// The token the brain proves to this app's sessions (later steps).
    #[allow(dead_code)]
    owner_token: Option<String>,
    /// Why the last start failed or the brain stopped, or a port note.
    note: Option<String>,
}

#[derive(Default)]
struct App {
    brain: Mutex<Brain>,
    /// When the popover last hid on losing focus: a click on the tray icon
    /// takes the focus first, and must not show it again at once.
    hidden_at: Mutex<Option<Instant>>,
}

struct Menus {
    autostart: CheckMenuItem<Wry>,
}

#[derive(Serialize)]
struct Status {
    phase: Phase,
    url: Option<String>,
    note: Option<String>,
    autostart: bool,
    version: &'static str,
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

/// Start a brain this app owns, as `brain::ensure` does for the CLI. A brain
/// someone else runs is not used: the app's sessions need one that proves
/// its token.
fn start_brain() -> Result<(StartedBrain, String, String, Option<String>), String> {
    let python = brain_python()?;
    let asked = transport::loopback_addr(DEFAULT_BRAIN_URL)?;
    match owner::place(asked, &|a| owner::listener(a, Duration::from_secs(1)))? {
        Place::Use(addr) => Err(format!(
            "Another Freefall brain already runs at {}. Close it, then start again.",
            owner::url(addr)
        )),
        Place::Start { addr, moved } => {
            let token = owner::random_hex()?;
            let started = StartedBrain::start(brain::command(&python, addr, &token), addr, brain::START_WAIT)?;
            Ok((started, owner::url(addr), token, moved))
        }
    }
}

fn status(app: &AppHandle) -> Status {
    let state = app.state::<App>();
    let mut b = state.brain.lock().unwrap_or_else(|e| e.into_inner());
    // A brain that exited on its own: say why, once.
    if let Some(started) = b.started.as_mut()
        && let Some(why) = started.exited()
    {
        b.started = None;
        b.phase = Phase::Stopped;
        b.url = None;
        b.owner_token = None;
        b.note = Some(why.lines().last().unwrap_or("The brain stopped.").to_string());
    }
    Status {
        phase: b.phase,
        url: b.url.clone(),
        note: b.note.clone(),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        version: env!("CARGO_PKG_VERSION"),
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

fn begin_start(app: &AppHandle) {
    {
        let state = app.state::<App>();
        let mut b = state.brain.lock().unwrap_or_else(|e| e.into_inner());
        if b.phase != Phase::Stopped {
            return;
        }
        b.phase = Phase::Starting;
        b.note = None;
    }
    set_tooltip(app, Phase::Starting);
    let app = app.clone();
    // Starting waits for the brain to listen (up to a minute): off the UI thread.
    std::thread::spawn(move || {
        let result = start_brain();
        let state = app.state::<App>();
        let mut b = state.brain.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok((started, url, token, moved)) => {
                b.started = Some(started);
                b.url = Some(url);
                b.owner_token = Some(token);
                b.note = moved;
                b.phase = Phase::Running;
            }
            Err(e) => {
                b.phase = Phase::Stopped;
                b.note = Some(e);
            }
        }
        let phase = b.phase;
        drop(b);
        set_tooltip(&app, phase);
    });
}

fn stop(app: &AppHandle) {
    let started = {
        let state = app.state::<App>();
        let mut b = state.brain.lock().unwrap_or_else(|e| e.into_inner());
        if b.phase == Phase::Starting {
            return;
        }
        b.phase = Phase::Stopped;
        b.url = None;
        b.owner_token = None;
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
    let just_hidden = app
        .state::<App>()
        .hidden_at
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|t| t.elapsed() < Duration::from_millis(300));
    if !just_hidden {
        show_popover(&window, near);
    }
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
    if let Some(window) = app.get_webview_window(POPOVER) {
        let _ = window.hide();
    }
}

fn main() {
    let at_sign_in = std::env::args().any(|a| a == AUTOSTART_ARG);
    let app = tauri::Builder::default()
        // A second launch (the Start menu, a shortcut) shows this one's popover.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window(POPOVER) {
                show_popover(&window, None);
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![AUTOSTART_ARG]),
        ))
        .manage(App::default())
        .invoke_handler(tauri::generate_handler![
            get_status,
            start,
            stop_brain,
            autostart,
            quit_app,
            hide_popover
        ])
        .setup(move |app| {
            let handle = app.handle();
            let enabled = handle.autolaunch().is_enabled().unwrap_or(false);
            let open = MenuItem::with_id(handle, "open", "Open Freefall", true, None::<&str>)?;
            let start_item = MenuItem::with_id(handle, "start", "Start brain", true, None::<&str>)?;
            let stop_item = MenuItem::with_id(handle, "stop", "Stop brain", true, None::<&str>)?;
            let sign_in = CheckMenuItem::with_id(handle, "autostart", "Start at sign-in", true, enabled, None::<&str>)?;
            let quit_item = MenuItem::with_id(handle, "quit", "Quit Freefall", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(handle)?;
            let sep2 = PredefinedMenuItem::separator(handle)?;
            let menu = Menu::with_items(
                handle,
                &[&open, &sep, &start_item, &stop_item, &sign_in, &sep2, &quit_item],
            )?;
            app.manage(Menus {
                autostart: sign_in.clone(),
            });
            let icon = handle.default_window_icon().cloned().ok_or("no app icon")?;
            TrayIconBuilder::with_id(TRAY)
                .icon(icon)
                .tooltip("Freefall: brain stopped")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => toggle_popover(app, None),
                    "start" => begin_start(app),
                    "stop" => stop(app),
                    "autostart" => {
                        let on = !app.autolaunch().is_enabled().unwrap_or(false);
                        let _ = set_autostart(app, on);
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
            // A first launch shows where Freefall lives; a start at sign-in stays quiet.
            if !at_sign_in && let Some(window) = handle.get_webview_window(POPOVER) {
                show_popover(&window, None);
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // The popover hides when it loses focus, and closing it only hides it.
            WindowEvent::Focused(false) if window.label() == POPOVER => {
                let _ = window.hide();
                *window
                    .state::<App>()
                    .hidden_at
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
            }
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("Freefall could not start");
    app.run(|app, event| {
        // However the app ends, the brain it started stops with it.
        if let RunEvent::Exit = event {
            stop(app);
        }
    });
}
