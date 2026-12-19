//! The microphone, for hold to talk: the default recording device through
//! WASAPI in shared mode. Windows converts it to what the brain takes
//! (24 kHz mono PCM16), so nothing here resamples. The recording stays in
//! this process until the run sends it, after the consent step. `stream`
//! hands the sound out as it comes, for the wake word (wake.rs).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Duration;

/// The brain's format: 24 kHz, mono, 16-bit little-endian.
pub const RATE: u32 = 24_000;
pub const BYTES_PER_SECOND: usize = RATE as usize * 2;
/// The brain transcribes at most 120 s at a time; stop a little before.
pub const MAX_SECONDS: usize = 115;

/// A recording under way. `stop` ends it and returns the PCM.
pub struct Recorder {
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    full: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<Vec<u8>, String>>>,
}

impl Recorder {
    /// Open the default microphone and start recording. Fails at once
    /// (with words for the user) when there is no microphone or Windows
    /// does not let desktop apps use it.
    pub fn start() -> Result<Recorder, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let full = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (s, l, f) = (stop.clone(), level.clone(), full.clone());
        let thread = std::thread::spawn(move || imp::record(&s, &l, &f, ready_tx));
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Recorder {
                stop,
                level,
                full,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                Err("The microphone did not start.".into())
            }
        }
    }

    /// The loudness of the last few milliseconds, 0.0 to 1.0.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// The recording reached MAX_SECONDS and stopped taking sound.
    pub fn full(&self) -> bool {
        self.full.load(Ordering::Relaxed)
    }

    pub fn stop(mut self) -> Result<Vec<u8>, String> {
        self.stop.store(true, Ordering::SeqCst);
        match self.thread.take().map(|t| t.join()) {
            Some(Ok(pcm)) => pcm,
            _ => Err("The microphone stopped.".into()),
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // Cancelled: the thread ends and the recording is dropped.
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The microphone as it comes, for the wake word: chunks of PCM go to `tx`
/// until `stop` is set, the receiver is gone or the device goes away (the
/// thread then ends). Fails at once like `Recorder::start`.
pub fn stream(stop: Arc<AtomicBool>, tx: Sender<Vec<u8>>) -> Result<JoinHandle<()>, String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let s = stop.clone();
    let thread = std::thread::spawn(move || imp::stream(&s, ready_tx, tx));
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(thread),
        Ok(Err(e)) => Err(e),
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            Err("The microphone did not start.".into())
        }
    }
}

/// Peak of a PCM16 chunk, 0.0 to 1.0.
fn peak(pcm: &[u8]) -> f32 {
    pcm.chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
        .max()
        .map_or(0.0, |p| p as f32 / i16::MAX as f32)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::mpsc::Sender;
    use windows::Win32::Foundation::E_ACCESSDENIED;
    use windows::core::HRESULT;

    /// No such device: HRESULT_FROM_WIN32(ERROR_NOT_FOUND).
    const E_NOTFOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, eCapture, eConsole,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};

    /// Words for the user for a failed open.
    fn why(e: windows::core::Error) -> String {
        match e.code() {
            c if c == E_NOTFOUND => "No microphone found. Plug one in, then try again.".into(),
            c if c == E_ACCESSDENIED => "Windows blocks the microphone. Turn on Settings > Privacy & security > \
                 Microphone > Let desktop apps access your microphone."
                .into(),
            _ => format!("The microphone did not start ({e})."),
        }
    }

    /// The default microphone, started, on this thread's COM.
    ///
    /// SAFETY: plain WASAPI calls on this thread's own COM objects.
    unsafe fn open() -> windows::core::Result<(IAudioClient, IAudioCaptureClient)> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: BYTES_PER_SECOND as u32,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            // Shared mode converts the device's own format to this one.
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                2_000_000, // a 200 ms buffer, in 100 ns units
                0,
                &format,
                None,
            )?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok((client, capture))
        }
    }

    /// The wake word's endless stream: what arrived every 10 ms goes to `tx`.
    pub fn stream(stop: &AtomicBool, ready: Sender<Result<(), String>>, tx: Sender<Vec<u8>>) {
        // SAFETY: as in `record`.
        unsafe {
            let (client, capture) = match open() {
                Ok(c) => {
                    let _ = ready.send(Ok(()));
                    c
                }
                Err(e) => {
                    let _ = ready.send(Err(why(e)));
                    return;
                }
            };
            'run: while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
                let mut chunk = Vec::new();
                loop {
                    match capture.GetNextPacketSize() {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(_) => break 'run,
                    }
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                    if capture
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                        .is_err()
                    {
                        break 'run;
                    }
                    let bytes = frames as usize * 2;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        chunk.resize(chunk.len() + bytes, 0);
                    } else {
                        chunk.extend_from_slice(std::slice::from_raw_parts(data, bytes));
                    }
                    let _ = capture.ReleaseBuffer(frames);
                }
                if !chunk.is_empty() && tx.send(chunk).is_err() {
                    break;
                }
            }
            let _ = client.Stop();
        }
    }

    pub fn record(
        stop: &AtomicBool,
        level: &AtomicU32,
        full: &AtomicBool,
        ready: Sender<Result<(), String>>,
    ) -> Result<Vec<u8>, String> {
        // SAFETY: plain WASAPI calls on this thread's own COM objects; the
        // buffer GetBuffer hands out is read only before ReleaseBuffer.
        unsafe {
            let (client, capture) = match open() {
                Ok(c) => {
                    let _ = ready.send(Ok(()));
                    c
                }
                Err(e) => {
                    let e = why(e);
                    let _ = ready.send(Err(e.clone()));
                    return Err(e);
                }
            };
            let max = BYTES_PER_SECOND * MAX_SECONDS;
            let mut pcm = Vec::with_capacity(BYTES_PER_SECOND * 10);
            let result = loop {
                if stop.load(Ordering::SeqCst) {
                    break Ok(());
                }
                std::thread::sleep(Duration::from_millis(10));
                let mut chunk_peak = None;
                loop {
                    match capture.GetNextPacketSize() {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(e) => return Err(why(e)),
                    }
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                    if let Err(e) = capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) {
                        return Err(why(e));
                    }
                    let bytes = frames as usize * 2;
                    let start = pcm.len();
                    if pcm.len() + bytes > max {
                        full.store(true, Ordering::Relaxed);
                    } else if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        pcm.resize(start + bytes, 0);
                    } else {
                        pcm.extend_from_slice(std::slice::from_raw_parts(data, bytes));
                    }
                    let _ = capture.ReleaseBuffer(frames);
                    let p = peak(&pcm[start..]);
                    chunk_peak = Some(chunk_peak.map_or(p, |q: f32| q.max(p)));
                }
                if let Some(p) = chunk_peak {
                    level.store(p.to_bits(), Ordering::Relaxed);
                }
            };
            let _ = client.Stop();
            result.map(|()| pcm)
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn record(
        _: &AtomicBool,
        _: &AtomicU32,
        _: &AtomicBool,
        ready: std::sync::mpsc::Sender<Result<(), String>>,
    ) -> Result<Vec<u8>, String> {
        let _ = ready.send(Err("No microphone support here.".into()));
        Err("No microphone support here.".into())
    }
    pub fn stream(_: &AtomicBool, ready: std::sync::mpsc::Sender<Result<(), String>>, _: Sender<Vec<u8>>) {
        let _ = ready.send(Err("No microphone support here.".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_is_the_loudest_sample() {
        let pcm: Vec<u8> = [0i16, -16384, 8192].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert!((peak(&pcm) - 0.5).abs() < 0.001);
        assert_eq!(peak(&[]), 0.0);
    }
}
