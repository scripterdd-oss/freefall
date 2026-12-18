//! The hold to talk shortcut: a Windows hotkey (RegisterHotKey), so the
//! keys never reach the app in front. Windows only says when it goes down;
//! this watches the key until it comes up. Esc while holding cancels.

use std::sync::mpsc;
use std::time::Duration;

/// What the shortcut did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Talk {
    Down,
    Up,
    /// Esc while holding: drop the recording.
    Cancel,
}

pub const DEFAULT_KEYS: &str = "Ctrl+Space";

/// A parsed shortcut: modifier bits (MOD_ALT 1, MOD_CONTROL 2, MOD_SHIFT 4,
/// MOD_WIN 8) and one virtual key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keys {
    pub mods: u32,
    pub vk: u32,
}

const MODS: [(&str, u32); 4] = [("Ctrl", 2), ("Alt", 1), ("Shift", 4), ("Win", 8)];

/// Named keys besides letters, digits and F1-F24.
const NAMED: [(&str, u32); 12] = [
    ("Space", 0x20),
    ("Enter", 0x0D),
    ("Tab", 0x09),
    ("Insert", 0x2D),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Pause", 0x13),
    ("ScrollLock", 0x91),
    ("`", 0xC0),
    ("CapsLock", 0x14),
];

fn key_code(name: &str) -> Option<u32> {
    if let Some((_, vk)) = NAMED.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Some(*vk);
    }
    let up = name.to_ascii_uppercase();
    let mut chars = up.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_ascii_alphanumeric()
    {
        return Some(c as u32); // VK_A..VK_Z and VK_0..VK_9 are the ASCII codes
    }
    let n: u32 = up.strip_prefix('F')?.parse().ok()?;
    (1..=24).contains(&n).then_some(0x70 + n - 1)
}

fn key_name(vk: u32) -> String {
    if let Some((n, _)) = NAMED.iter().find(|(_, v)| *v == vk) {
        return n.to_string();
    }
    match vk {
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        _ => char::from_u32(vk).map(String::from).unwrap_or_default(),
    }
}

impl Keys {
    /// "Ctrl+Space", "ctrl + shift + k", "Alt+F9". One key and at least one
    /// modifier (a bare key would be taken from every app), or F13-F24 alone.
    pub fn parse(text: &str) -> Result<Keys, String> {
        let mut mods = 0;
        let mut vk = None;
        for part in text.split('+').map(str::trim) {
            if let Some((_, bit)) = MODS
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(part) || (*n == "Ctrl" && part.eq_ignore_ascii_case("Control")))
            {
                mods |= bit;
            } else if vk.is_none() {
                vk = Some(key_code(part).ok_or_else(|| format!("Freefall cannot use the key {part:?}."))?);
            } else {
                return Err("Use one key with Ctrl, Alt, Shift or Win.".into());
            }
        }
        let vk = vk.ok_or("Add a key to the modifiers, like Ctrl+Space.")?;
        if mods == 0 && !(0x7C..=0x87).contains(&vk) {
            return Err("Add Ctrl, Alt, Shift or Win: a key alone would stop working in every app.".into());
        }
        Ok(Keys { mods, vk })
    }

    /// The canonical text: "Ctrl+Shift+Space".
    pub fn text(&self) -> String {
        let mut parts: Vec<String> = MODS
            .iter()
            .filter(|(_, bit)| self.mods & bit != 0)
            .map(|(n, _)| n.to_string())
            .collect();
        parts.push(key_name(self.vk));
        parts.join("+")
    }
}

/// The registered shortcut. Dropping it unregisters it.
pub struct Hotkey {
    thread_id: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Hotkey {
    /// Register `keys` and call `on` from the hotkey's own thread. Fails when
    /// another app holds the same keys.
    pub fn register(keys: Keys, on: impl Fn(Talk) + Send + 'static) -> Result<Hotkey, String> {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || imp::run(keys, tx, on));
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(thread_id)) => Ok(Hotkey {
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("The talk keys did not register.".into()),
        }
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        imp::quit(self.thread_id);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, PostThreadMessageW, WM_HOTKEY, WM_QUIT};

    const ID: i32 = 1;
    const VK_ESCAPE: i32 = 0x1B;

    fn down(vk: i32) -> bool {
        // SAFETY: reads the global key state; no pointers.
        unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
    }

    pub fn run(keys: Keys, ready: mpsc::Sender<Result<u32, String>>, on: impl Fn(Talk)) {
        // SAFETY: a thread hotkey (no window) and this thread's own queue.
        unsafe {
            let mods = HOT_KEY_MODIFIERS(keys.mods) | MOD_NOREPEAT;
            if RegisterHotKey(None, ID, mods, keys.vk).is_err() {
                let _ = ready.send(Err(format!(
                    "{} is taken by another app. Pick other talk keys in Settings > Voice.",
                    keys.text()
                )));
                return;
            }
            let _ = ready.send(Ok(GetCurrentThreadId()));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message != WM_HOTKEY {
                    continue;
                }
                on(Talk::Down);
                // Held until the key comes up; Esc drops it.
                let ended = loop {
                    std::thread::sleep(Duration::from_millis(15));
                    if down(VK_ESCAPE) {
                        break Talk::Cancel;
                    }
                    if !down(keys.vk as i32) {
                        break Talk::Up;
                    }
                };
                on(ended);
            }
            let _ = UnregisterHotKey(None, ID);
        }
    }

    pub fn quit(thread_id: u32) {
        // SAFETY: posts WM_QUIT to the hotkey thread's queue.
        unsafe {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn run(_: Keys, ready: mpsc::Sender<Result<u32, String>>, _: impl Fn(Talk)) {
        let _ = ready.send(Err("No talk keys here.".into()));
    }
    pub fn quit(_: u32) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_parse_and_print() {
        let k = Keys::parse("ctrl + space").unwrap();
        assert_eq!(k, Keys { mods: 2, vk: 0x20 });
        assert_eq!(k.text(), "Ctrl+Space");
        assert_eq!(Keys::parse("Shift+Ctrl+k").unwrap().text(), "Ctrl+Shift+K");
        assert_eq!(Keys::parse("Alt+F9").unwrap(), Keys { mods: 1, vk: 0x78 });
        assert_eq!(Keys::parse("F13").unwrap().text(), "F13");
        assert_eq!(Keys::parse(DEFAULT_KEYS).unwrap().text(), DEFAULT_KEYS);
    }

    #[test]
    fn a_key_alone_or_two_keys_are_refused() {
        assert!(Keys::parse("Space").is_err());
        assert!(Keys::parse("Ctrl").is_err());
        assert!(Keys::parse("Ctrl+A+B").is_err());
        assert!(Keys::parse("Ctrl+Nope").is_err());
    }
}
