//! Listen for "freefall" (Settings > Voice, and the tray menu; off until the
//! user turns it on, never while the voice is off).
//!
//! While it is on the microphone stays open, so Windows shows its microphone
//! sign in the taskbar the whole time. The sound is cut into phrases by how
//! loud it is (`Cutter`), and the start of each phrase goes to the speech
//! model on this PC (wake.py, in the brain's Python) to hear whether it
//! starts with "freefall". Only then is the rest of the phrase a request
//! ("freefall, open Notepad"), run like one said with the talk keys: the same
//! consent question, the same Allow card before each send, delete, pay or
//! password step, and Esc twice stops it. "freefall" said alone waits a few
//! seconds for the request. Any other phrase is dropped at once: its sound
//! and words are not kept, and nothing of it leaves this PC.
//!
//! Phrases are not checked while a request runs, while the talk keys record
//! or while the Voice page picks new keys.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::mic::{BYTES_PER_SECOND, RATE};
use crate::{App, Phase, begin_start, lock, settings, talk};

/// The check, run with `python -I -B -c`.
const WAKE_PY: &str = include_str!("wake.py");
/// After "freefall" said alone, how long the request may take to start.
const FOLLOW: Duration = Duration::from_secs(8);

/// The listener the app keeps, and why it is not listening when it should.
#[derive(Default)]
pub struct WakeState {
    listener: Mutex<Option<Listener>>,
    pub problem: Mutex<Option<String>>,
}

/// Dropping it stops the listening: the microphone closes and the speech
/// model's process ends.
struct Listener {
    stop: Arc<AtomicBool>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Listen, or stop listening, as the settings say now.
pub fn apply(app: &AppHandle) {
    let state = app.state::<App>();
    let on = lock(&state.settings).wake();
    let mut slot = lock(&state.wake.listener);
    if on == slot.is_some() {
        return;
    }
    *lock(&state.wake.problem) = None;
    *slot = on.then(|| {
        let stop = Arc::new(AtomicBool::new(false));
        let (s, app) = (stop.clone(), app.clone());
        std::thread::spawn(move || listen(&app, &s));
        Listener { stop }
    });
}

/// Requests and talk keys come first: no phrase is checked meanwhile.
fn free(app: &AppHandle) -> bool {
    let state = app.state::<App>();
    !state.busy.load(Ordering::SeqCst) && !state.talk.recording() && !state.talk.paused()
}

/// Why it does not listen, for Settings > Voice; said once on the buddy.
fn problem(app: &AppHandle, why: String, told: &mut bool) {
    *lock(&app.state::<App>().wake.problem) = Some(why.clone());
    if !*told {
        *told = true;
        talk::pill(app, "error", why, Some(8));
    }
}

fn listen(app: &AppHandle, stop: &AtomicBool) {
    let mut checker: Option<Checker> = None;
    let mut told = false;
    while !stop.load(Ordering::SeqCst) {
        if checker.is_none() {
            match Checker::start() {
                Ok(c) => checker = Some(c),
                Err(Start::Model(why)) => {
                    // No model: nothing to retry until the settings change.
                    problem(app, why, &mut told);
                    return;
                }
                Err(Start::Failed(why)) => {
                    problem(app, why, &mut told);
                    pause(stop, Duration::from_secs(10));
                    continue;
                }
            }
        }
        let (tx, rx) = mpsc::channel();
        let mic_stop = Arc::new(AtomicBool::new(false));
        let mic = match crate::mic::stream(mic_stop.clone(), tx) {
            Ok(t) => t,
            Err(e) => {
                // Unplugged, or Windows blocks it: try again in a while.
                problem(app, e, &mut told);
                pause(stop, Duration::from_secs(5));
                continue;
            }
        };
        told = false;
        *lock(&app.state::<App>().wake.problem) = None;
        let c = checker.as_mut().expect("started above");
        if hear(app, stop, &rx, c).is_err() {
            // The speech model's process ended: start it again.
            checker = None;
        }
        mic_stop.store(true, Ordering::SeqCst);
        let _ = mic.join();
    }
}

fn pause(stop: &AtomicBool, d: Duration) {
    let until = Instant::now() + d;
    while !stop.load(Ordering::SeqCst) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Phrases until `stop`, the microphone ends (Ok) or the check fails (Err).
fn hear(app: &AppHandle, stop: &AtomicBool, rx: &Receiver<Vec<u8>>, checker: &mut Checker) -> Result<(), String> {
    let mut cutter = Cutter::default();
    // The start of this phrase was heard: Some(true) "freefall".
    let mut head: Option<bool> = None;
    // "freefall" said alone: the next phrase is the request, until then.
    let mut follow: Option<Instant> = None;
    while !stop.load(Ordering::SeqCst) {
        let chunk = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(c) => c,
            Err(RecvTimeoutError::Timeout) => Vec::new(),
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        if follow.is_some_and(|until| Instant::now() > until) && !cutter.in_phrase() {
            follow = None;
            talk::pill(app, "hint", "Say what you want after \"freefall\".", Some(3));
        }
        let ready = free(app);
        for cut in cutter.push(&chunk) {
            if !ready {
                (head, follow) = (None, None);
                continue;
            }
            match cut {
                Cut::Head(pcm) => {
                    // After "freefall" alone the whole phrase is the request.
                    if follow.is_none() {
                        let woken = checker.check(false, &pcm)?.0;
                        head = Some(woken);
                        if woken {
                            woke(app);
                        }
                    }
                }
                Cut::End(pcm) => {
                    if follow.take().is_some() {
                        let (_, rest) = checker.check(true, &pcm)?;
                        request(app, rest);
                    } else if let h @ (None | Some(true)) = head.take() {
                        // A short phrase, or one whose start said "freefall":
                        // all of it now, for the words after the wake word.
                        let heard = h.is_some();
                        let (woken, rest) = checker.check(false, &pcm)?;
                        if !woken {
                            if heard {
                                talk::pill(app, "hint", "Didn't catch that. Nothing was sent.", Some(3));
                            }
                        } else if rest.is_empty() {
                            if !heard {
                                woke(app);
                            }
                            follow = Some(Instant::now() + FOLLOW);
                        } else {
                            request(app, rest);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// "freefall" heard: show it listens, and start the brain meanwhile.
fn woke(app: &AppHandle) {
    let state = app.state::<App>();
    if lock(&state.brain).phase == Phase::Stopped {
        begin_start(app);
    }
    talk::pill(app, "listen", "Listening", None);
}

fn request(app: &AppHandle, rest: String) {
    let text: String = rest.chars().filter(|c| !c.is_control()).take(500).collect();
    let text = text.trim().to_string();
    if text.is_empty() {
        talk::pill(app, "hint", "Say what you want after \"freefall\".", Some(3));
    } else {
        talk::woken(app, text);
    }
}

enum Start {
    /// The speech model is not on this PC (or cannot run here).
    Model(String),
    Failed(String),
}

/// The speech model's process (wake.py), loaded once.
struct Checker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Checker {
    fn start() -> Result<Checker, Start> {
        let python = crate::brain_python().map_err(Start::Failed)?;
        let mut cmd = Command::new(python);
        cmd.args(["-I", "-B", "-c", WAKE_PY, settings::LOCAL_SPEECH])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window, and a game or a build in front comes first.
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            cmd.creation_flags(crate::CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| Start::Failed(format!("The speech model did not start ({e}).")))?;
        let input = child
            .stdin
            .take()
            .ok_or(Start::Failed("no pipe to the speech model".into()))?;
        let mut output = BufReader::new(
            child
                .stdout
                .take()
                .ok_or(Start::Failed("no pipe from the speech model".into()))?,
        );
        let mut line = String::new();
        let _ = output.read_line(&mut line);
        let line = line.trim();
        if line == "ready" {
            return Ok(Checker { child, input, output });
        }
        let _ = child.kill();
        let _ = child.wait();
        Err(match line.strip_prefix("error ") {
            Some(_) => Start::Model(
                "Listening for \"freefall\" needs the speech model on this PC. Download it in Settings > Voice.".into(),
            ),
            None => Start::Failed("The speech model stopped while it loaded.".into()),
        })
    }

    /// (woken, the words after "freefall") for one phrase. `follow`: the
    /// phrase after "freefall" said alone, all of it the request.
    fn check(&mut self, follow: bool, pcm: &[u8]) -> Result<(bool, String), String> {
        let mut msg = Vec::with_capacity(5 + pcm.len());
        msg.push(if follow { b'f' } else { b'w' });
        msg.extend((pcm.len() as u32).to_le_bytes());
        msg.extend_from_slice(pcm);
        self.input
            .write_all(&msg)
            .and_then(|()| self.input.flush())
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        if self.output.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("the speech model stopped".into());
        }
        let v: serde_json::Value = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
        Ok((
            v["wake"].as_bool().unwrap_or(false),
            v["rest"].as_str().unwrap_or_default().to_string(),
        ))
    }
}

impl Drop for Checker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 30 ms of sound.
const FRAME: usize = RATE as usize * 3 / 100 * 2;
/// Sound kept from before a phrase starts, so its first word is whole.
const BEFORE: usize = 10;
/// Loud frames in a row that start a phrase.
const START: usize = 3;
/// Quiet frames in a row that end it (0.7 s).
const END: usize = 24;
/// The start of a phrase that is checked for the wake word.
const HEAD: usize = BYTES_PER_SECOND * 18 / 10;
/// A phrase ends here even without a pause.
const LONGEST: usize = BYTES_PER_SECOND * 12;
/// The first frames only learn the room's noise.
const LEARN: usize = 10;

#[derive(Debug, PartialEq)]
pub enum Cut {
    /// The first HEAD bytes of a phrase still going on.
    Head(Vec<u8>),
    /// A whole phrase.
    End(Vec<u8>),
}

/// Cuts the microphone's sound into phrases: a phrase starts when the sound
/// is clearly louder than the room's noise and ends after a pause. The noise
/// level follows the room: down at once, up slowly (a fan, a hum).
pub struct Cutter {
    partial: Vec<u8>,
    floor: f32,
    frames: usize,
    before: VecDeque<Vec<u8>>,
    loud: usize,
    phrase: Option<(Vec<u8>, usize, bool)>,
}

impl Default for Cutter {
    fn default() -> Self {
        Cutter {
            partial: Vec::new(),
            floor: 0.0,
            frames: 0,
            before: VecDeque::new(),
            loud: 0,
            phrase: None,
        }
    }
}

/// The loudness of PCM16, in dB below full scale (-100 for silence).
fn dbfs(pcm: &[u8]) -> f32 {
    let n = pcm.len() / 2;
    if n == 0 {
        return -100.0;
    }
    let sum: f64 = pcm
        .chunks_exact(2)
        .map(|b| {
            let s = i16::from_le_bytes([b[0], b[1]]) as f64;
            s * s
        })
        .sum();
    let rms = (sum / n as f64).sqrt() / 32768.0;
    if rms <= 0.0 {
        -100.0
    } else {
        (20.0 * rms.log10()).max(-100.0) as f32
    }
}

impl Cutter {
    pub fn in_phrase(&self) -> bool {
        self.phrase.is_some()
    }

    pub fn push(&mut self, pcm: &[u8]) -> Vec<Cut> {
        self.partial.extend_from_slice(pcm);
        let mut cuts = Vec::new();
        while self.partial.len() >= FRAME {
            let frame: Vec<u8> = self.partial.drain(..FRAME).collect();
            cuts.extend(self.frame(frame));
        }
        cuts
    }

    fn frame(&mut self, frame: Vec<u8>) -> Option<Cut> {
        let db = dbfs(&frame);
        self.frames += 1;
        if self.frames <= LEARN {
            self.floor = if self.frames == 1 { db } else { self.floor.min(db) };
            return None;
        }
        // Down at once, up slowly; slower still inside a phrase.
        let up = if self.phrase.is_some() { 0.003 } else { 0.01 };
        self.floor += (db - self.floor) * if db < self.floor { 0.3 } else { up };
        let Some((pcm, quiet, headed)) = &mut self.phrase else {
            let loud = db > (self.floor + 10.0).max(-50.0);
            self.loud = if loud { self.loud + 1 } else { 0 };
            self.before.push_back(frame);
            if self.before.len() > BEFORE + START {
                self.before.pop_front();
            }
            if self.loud >= START {
                self.loud = 0;
                self.phrase = Some((self.before.drain(..).flatten().collect(), 0, false));
            }
            return None;
        };
        pcm.extend_from_slice(&frame);
        let still = db < (self.floor + 5.0).max(-55.0);
        *quiet = if still { *quiet + 1 } else { 0 };
        if *quiet >= END || pcm.len() >= LONGEST {
            return self.phrase.take().map(|(pcm, _, _)| Cut::End(pcm));
        }
        // In the pause after the words the end is near: check it all then.
        if !*headed && *quiet == 0 && pcm.len() >= HEAD {
            *headed = true;
            return Some(Cut::Head(pcm.clone()));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `secs` of a tone at `amp` (0 to 1) or of silence.
    fn sound(secs: f32, amp: f32) -> Vec<u8> {
        let n = (secs * RATE as f32) as usize;
        (0..n)
            .flat_map(|i| {
                let s = (amp * 32767.0 * (i as f32 * 0.07).sin()) as i16;
                s.to_le_bytes()
            })
            .collect()
    }

    /// Fed in 10 ms chunks, as the microphone sends it.
    fn cuts(pcm: &[u8]) -> Vec<Cut> {
        let mut c = Cutter::default();
        pcm.chunks(480).flat_map(|ch| c.push(ch)).collect()
    }

    fn kinds(cuts: &[Cut]) -> Vec<&'static str> {
        cuts.iter()
            .map(|c| if matches!(c, Cut::Head(_)) { "head" } else { "end" })
            .collect()
    }

    #[test]
    fn silence_and_steady_noise_are_no_phrase() {
        assert!(cuts(&sound(5.0, 0.0)).is_empty());
        assert!(cuts(&sound(10.0, 0.01)).is_empty(), "a hum the room always has");
    }

    #[test]
    fn a_short_phrase_ends_after_a_pause_with_its_start() {
        let mut pcm = sound(1.0, 0.0);
        pcm.extend(sound(1.0, 0.3));
        pcm.extend(sound(1.5, 0.0));
        let got = cuts(&pcm);
        assert_eq!(kinds(&got), ["end"]);
        let Cut::End(phrase) = &got[0] else { unreachable!() };
        // The tone, the sound kept from before it, and the pause that ended it.
        let secs = phrase.len() as f32 / BYTES_PER_SECOND as f32;
        assert!((1.9..2.2).contains(&secs), "{secs}");
    }

    #[test]
    fn a_long_phrase_is_checked_at_its_start_then_ends() {
        let mut pcm = sound(1.0, 0.0);
        pcm.extend(sound(4.0, 0.3));
        pcm.extend(sound(1.5, 0.0));
        let got = cuts(&pcm);
        assert_eq!(kinds(&got), ["head", "end"]);
        let Cut::Head(head) = &got[0] else { unreachable!() };
        assert_eq!(head.len() / FRAME, HEAD.div_ceil(FRAME));
    }

    #[test]
    fn sound_without_a_pause_is_cut_at_the_longest_phrase() {
        let mut pcm = sound(1.0, 0.0);
        pcm.extend(sound(20.0, 0.3));
        let got = cuts(&pcm);
        assert_eq!(kinds(&got), ["head", "end", "head"]);
        let Cut::End(phrase) = &got[1] else { unreachable!() };
        assert!(phrase.len() >= LONGEST && phrase.len() < LONGEST + FRAME);
    }

    #[test]
    fn a_louder_room_raises_the_bar() {
        // A fan comes on and stays: once the noise level follows it, it is
        // no phrase, and speech over it still is.
        let mut pcm = sound(1.0, 0.0);
        pcm.extend(sound(30.0, 0.02));
        let mut c = Cutter::default();
        let fan: Vec<Cut> = pcm.chunks(480).flat_map(|ch| c.push(ch)).collect();
        // A few long phrases while the noise level climbs to the fan's.
        assert!(fan.len() <= 6, "the fan is learned: {:?}", kinds(&fan));
        let mut more = Vec::new();
        for ch in sound(10.0, 0.02).chunks(480) {
            more.extend(c.push(ch));
        }
        assert!(more.is_empty(), "the fan after it is learned: {:?}", kinds(&more));
        let mut speech = sound(1.0, 0.4);
        speech.extend(sound(1.5, 0.02));
        for ch in speech.chunks(480) {
            more.extend(c.push(ch));
        }
        assert_eq!(kinds(&more), ["end"]);
    }

    #[test]
    fn loudness_in_dbfs() {
        assert_eq!(dbfs(&[]), -100.0);
        assert_eq!(dbfs(&sound(0.1, 0.0)), -100.0);
        let full = dbfs(&sound(0.5, 1.0));
        assert!((full + 3.0).abs() < 0.2, "a full-scale sine is -3 dB: {full}");
    }

    #[test]
    fn the_check_script_is_the_one_shipped() {
        assert!(WAKE_PY.contains("def match(") && WAKE_PY.contains("\"ready\""));
    }
}
