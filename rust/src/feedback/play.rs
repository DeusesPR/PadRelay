//! One worker replaces queued cues. Platform sinks stay off the mapper path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use std::time::Duration;

pub trait AudioDevice: Send + Sync {
    fn play(&self, wav: &[u8]) -> bool;
    fn idle_after(&self) -> Option<Duration> {
        None
    }
    fn idle(&self) {}
}
pub type AudioOutput = Arc<dyn AudioDevice>;

impl<F: Fn(&[u8]) + Send + Sync> AudioDevice for F {
    fn play(&self, wav: &[u8]) -> bool {
        self(wav);
        true
    }
}

enum Clip {
    Pcm(Vec<u8>),
    Preview(Vec<u8>, crate::locator::Level),
    Local(PathBuf, crate::sounds::Selection),
    Stop,
    Cue {
        directory: PathBuf,
        id: String,
        entering: bool,
    },
}

impl Clip {
    fn render(self) -> Vec<u8> {
        match self {
            Self::Pcm(bytes) => bytes,
            Self::Preview(wav, level) => crate::sounds::speaker_wav(wav, level).unwrap_or_default(),
            Self::Local(root, source) => source
                .audio(&root)
                .and_then(|wav| crate::sounds::speaker_wav(wav, source.level))
                .unwrap_or_default(),
            Self::Stop => Vec::new(),
            Self::Cue {
                directory,
                id,
                entering,
            } => {
                let file = super::read_stored_wav(&directory, &id).ok();
                super::resolve_pcm(&id, entering, file.as_deref())
            }
        }
    }
}
struct Shared {
    pending: Mutex<Option<Clip>>,
    wake: Condvar,
    stop: AtomicBool,
    failed: AtomicBool,
}

/// Starts its worker on the first non-empty [`Player::submit`].
pub struct Player {
    shared: Arc<Shared>,
    output: AudioOutput,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Player {
    pub fn new(output: impl Fn(&[u8]) + Send + Sync + 'static) -> Self {
        Self::with_output(Arc::new(output))
    }

    pub fn with_output(output: AudioOutput) -> Self {
        Self {
            shared: Arc::new(Shared {
                pending: Mutex::new(None),
                wake: Condvar::new(),
                stop: AtomicBool::new(false),
                failed: AtomicBool::new(false),
            }),
            output,
            worker: Mutex::new(None),
        }
    }

    pub fn take_failure(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
            && self.shared.failed.swap(false, Ordering::Relaxed)
    }

    pub fn submit(&self, pcm: &[u8]) {
        if pcm.is_empty() || self.shared.stop.load(Ordering::SeqCst) {
            return;
        }
        self.enqueue(Clip::Pcm(pcm.to_vec()));
    }

    /// Keep reading, verifying and scaling longer recordings off the UI.
    pub fn play_local(&self, root: PathBuf, source: crate::sounds::Selection) {
        self.enqueue(Clip::Local(root, source));
    }

    /// Transfer the trim buffer to the audio worker without copying or
    /// applying gain on the editor thread.
    pub fn preview(&self, wav: Vec<u8>, level: crate::locator::Level) {
        self.enqueue(Clip::Preview(wav, level));
    }

    pub fn stop_playback(&self) {
        self.enqueue(Clip::Stop);
    }

    /// Resolve and verify custom audio on the playback worker.
    pub fn play_cue(&self, directory: PathBuf, cue: &super::Switch) {
        if cue.wants_audio() {
            self.enqueue(Clip::Cue {
                directory,
                id: cue.audio_id().to_owned(),
                entering: cue.entering,
            });
        }
    }

    fn enqueue(&self, clip: Clip) {
        self.ensure();
        let mut pending = lock(&self.shared.pending);
        if self.shared.stop.load(Ordering::SeqCst) {
            return;
        }
        *pending = Some(clip);
        self.shared.wake.notify_one();
    }

    pub fn close(&self) {
        // Set the predicate while holding the same lock as Condvar::wait.
        // Otherwise close can lose its wake-up just before the worker sleeps.
        {
            let _pending = lock(&self.shared.pending);
            self.shared.stop.store(true, Ordering::SeqCst);
        }
        self.shared.wake.notify_all();
        if let Some(worker) = lock(&self.worker).take()
            && worker.thread().id() != std::thread::current().id()
        {
            let _ = worker.join();
        }
    }

    fn ensure(&self) {
        let mut worker = lock(&self.worker);
        if worker.is_some() || self.shared.stop.load(Ordering::SeqCst) {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let output = Arc::clone(&self.output);
        *worker = std::thread::Builder::new()
            .name("padrelay-feedback".into())
            .spawn(move || run(shared, output))
            .ok();
        if worker.is_none() {
            self.shared.failed.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.close();
    }
}

fn run(shared: Arc<Shared>, output: AudioOutput) {
    let mut idle = None;
    loop {
        let mut pending = lock(&shared.pending);
        if let Some(clip) = pending.take() {
            drop(pending);
            if matches!(clip, Clip::Stop) {
                output.idle();
                idle = None;
                continue;
            }
            // Short action-set cues and submitted PCM drain on close. A
            // longer local sound or trim preview should never start on exit.
            let discard_on_exit = matches!(clip, Clip::Local(..) | Clip::Preview(..));
            let pcm = clip.render();
            if lock(&shared.pending).is_some()
                || (discard_on_exit && shared.stop.load(Ordering::Relaxed))
            {
                continue;
            }
            let ok = !pcm.is_empty() && output.play(&pcm);
            shared.failed.store(!ok, Ordering::Relaxed);
            idle = output.idle_after().map(|timeout| {
                if let Some((rate, channels, data)) = pcm_of(&pcm) {
                    let bytes_per_second = rate as u64 * channels as u64 * 2;
                    timeout.max(Duration::from_secs(
                        (data.len() as u64).div_ceil(bytes_per_second) + 1,
                    ))
                } else {
                    timeout
                }
            });
        } else if shared.stop.load(Ordering::Relaxed) {
            drop(pending);
            output.idle();
            return;
        } else if let Some(delay) = idle.take() {
            let (guard, _) = shared
                .wake
                .wait_timeout_while(pending, delay, |p| {
                    p.is_none() && !shared.stop.load(Ordering::Relaxed)
                })
                .unwrap_or_else(|err| err.into_inner());
            let quiet = guard.is_none();
            drop(guard);
            if quiet {
                output.idle();
            }
        } else {
            drop(
                shared
                    .wake
                    .wait(pending)
                    .unwrap_or_else(|err| err.into_inner()),
            );
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

/// Loads `path` (the SDL3 library input already uses), balances its own audio subsystem reference on drop.
pub fn sdl_output(path: &Path) -> Result<AudioOutput, String> {
    Ok(Arc::new(SdlSink::bind(path)?))
}

#[cfg(windows)]
/// `winmm` `PlaySoundW` in memory. The next cue stops the previous one.
pub fn winmm_output() -> Result<AudioOutput, String> {
    Ok(Arc::new(Winmm::bind()?))
}

struct SdlSink {
    init: unsafe extern "C" fn(u32) -> bool,
    quit_audio: unsafe extern "C" fn(u32),
    open: unsafe extern "C" fn(
        u32,
        *const SdlSpec,
        *mut std::ffi::c_void,
        *mut std::ffi::c_void,
    ) -> *mut std::ffi::c_void,
    resume: unsafe extern "C" fn(*mut std::ffi::c_void) -> bool,
    clear: unsafe extern "C" fn(*mut std::ffi::c_void) -> bool,
    put: unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, i32) -> bool,
    flush: unsafe extern "C" fn(*mut std::ffi::c_void) -> bool,
    destroy: unsafe extern "C" fn(*mut std::ffi::c_void),
    state: Mutex<SdlState>,
    _lib: libloading::Library,
}

struct SdlState {
    stream: *mut std::ffi::c_void,
    rate: i32,
    channels: i32,
    ready: bool,
}
unsafe impl Send for SdlState {}

#[repr(C)]
struct SdlSpec {
    format: i32,
    channels: i32,
    freq: i32,
}

impl SdlSink {
    fn bind(path: &Path) -> Result<Self, String> {
        let lib = unsafe { libloading::Library::new(path) }
            .map_err(|err| format!("SDL3 audio library: {err}"))?;
        unsafe {
            #[cfg(unix)]
            {
                // The editor has its own SDL instance, separate from the
                // relay. Slint owns its event loop and never pumps the quit
                // events SDL would otherwise substitute for SIGTERM/SIGINT.
                use std::ffi::{c_char, c_int};
                let set_hint: unsafe extern "C" fn(*const c_char, *const c_char, c_int) -> bool =
                    sym(&lib, b"SDL_SetHintWithPriority\0")?;
                const SDL_HINT_OVERRIDE: c_int = 2;
                if !set_hint(
                    c"SDL_NO_SIGNAL_HANDLERS".as_ptr(),
                    c"1".as_ptr(),
                    SDL_HINT_OVERRIDE,
                ) {
                    return Err("Could not initialize desktop audio safely.".into());
                }
            }
            Ok(Self {
                init: sym(&lib, b"SDL_InitSubSystem\0")?,
                quit_audio: sym(&lib, b"SDL_QuitSubSystem\0")?,
                open: sym(&lib, b"SDL_OpenAudioDeviceStream\0")?,
                resume: sym(&lib, b"SDL_ResumeAudioStreamDevice\0")?,
                clear: sym(&lib, b"SDL_ClearAudioStream\0")?,
                put: sym(&lib, b"SDL_PutAudioStreamData\0")?,
                flush: sym(&lib, b"SDL_FlushAudioStream\0")?,
                destroy: sym(&lib, b"SDL_DestroyAudioStream\0")?,
                state: Mutex::new(SdlState {
                    stream: std::ptr::null_mut(),
                    rate: 0,
                    channels: 0,
                    ready: false,
                }),
                _lib: lib,
            })
        }
    }

    fn release(&self, state: &mut SdlState) {
        if !state.stream.is_null() {
            unsafe { (self.destroy)(state.stream) };
            state.stream = std::ptr::null_mut();
        }
        if state.ready {
            unsafe { (self.quit_audio)(0x10) };
            state.ready = false;
        }
    }
}

impl AudioDevice for SdlSink {
    fn play(&self, wav: &[u8]) -> bool {
        let Some((rate, channels, pcm)) = pcm_of(wav) else {
            return false;
        };
        let mut state = lock(&self.state);
        if !state.ready {
            state.ready = unsafe { (self.init)(0x10) };
            if !state.ready {
                return false;
            }
        }
        if state.stream.is_null() || state.rate != rate || state.channels != channels {
            if !state.stream.is_null() {
                unsafe { (self.destroy)(state.stream) };
            }
            let spec = SdlSpec {
                format: 0x8010,
                channels,
                freq: rate,
            };
            state.stream = unsafe {
                (self.open)(
                    0xFFFF_FFFF,
                    &spec,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if state.stream.is_null() || !unsafe { (self.resume)(state.stream) } {
                self.release(&mut state);
                return false;
            }
            state.rate = rate;
            state.channels = channels;
        }
        let len = i32::try_from(pcm.len()).unwrap_or(i32::MAX);
        let ok = unsafe {
            (self.clear)(state.stream)
                && (self.put)(state.stream, pcm.as_ptr(), len)
                && (self.flush)(state.stream)
        };
        if !ok {
            self.release(&mut state);
        }
        ok
    }

    fn idle_after(&self) -> Option<Duration> {
        // The worker extends this for long clips. Avoid mixing silence for the rest of a game.
        Some(Duration::from_secs(8))
    }

    fn idle(&self) {
        self.release(&mut lock(&self.state));
    }
}

impl Drop for SdlSink {
    fn drop(&mut self) {
        self.idle();
    }
}

unsafe fn sym<T: Copy>(lib: &libloading::Library, name: &[u8]) -> Result<T, String> {
    unsafe { lib.get(name) }
        .map(|symbol| *symbol)
        .map_err(|_| format!("SDL3 missing {}", String::from_utf8_lossy(name)))
}

fn pcm_of(wav: &[u8]) -> Option<(i32, i32, &[u8])> {
    if wav.len() < 44 || &wav[..4] != b"RIFF" {
        return None;
    }
    let channels = i32::from(u16::from_le_bytes([wav[22], wav[23]]));
    let rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]) as i32;
    (channels > 0 && rate > 0).then_some((rate, channels, &wav[44..]))
}

#[cfg(windows)]
struct Winmm {
    play: unsafe extern "system" fn(*const u16, *mut std::ffi::c_void, u32) -> i32,
    buf: Mutex<Vec<u8>>,
    _lib: libloading::Library,
}

#[cfg(windows)]
impl Winmm {
    fn bind() -> Result<Self, String> {
        const SYSTEM32: u32 = 0x800;
        let lib =
            unsafe { libloading::os::windows::Library::load_with_flags("winmm.dll", SYSTEM32) }
                .map(libloading::Library::from)
                .map_err(|err| format!("winmm: {err}"))?;
        Ok(Self {
            play: unsafe { sym(&lib, b"PlaySoundW\0") }?,
            buf: Mutex::new(Vec::new()),
            _lib: lib,
        })
    }
}

#[cfg(windows)]
impl AudioDevice for Winmm {
    fn idle(&self) {
        let mut buf = lock(&self.buf);
        if !buf.is_empty() {
            unsafe { (self.play)(std::ptr::null(), std::ptr::null_mut(), 0) };
            buf.clear();
        }
    }

    fn play(&self, wav: &[u8]) -> bool {
        let mut buf = lock(&self.buf);
        unsafe { (self.play)(std::ptr::null(), std::ptr::null_mut(), 0) };
        buf.clear();
        buf.extend_from_slice(wav);
        let ok = unsafe { (self.play)(buf.as_ptr() as *const u16, std::ptr::null_mut(), 0x0007) };
        if ok == 0 {
            buf.clear();
        }
        ok != 0
    }
}

#[cfg(windows)]
impl Drop for Winmm {
    fn drop(&mut self) {
        unsafe { (self.play)(std::ptr::null(), std::ptr::null_mut(), 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    #[test]
    fn stop_silences_a_long_preview_and_allows_a_new_clip() {
        use crate::{feedback, locator::Level, sounds};
        use std::sync::mpsc;

        struct Speaker(mpsc::Sender<Option<Vec<u8>>>);
        impl AudioDevice for Speaker {
            fn play(&self, bytes: &[u8]) -> bool {
                self.0.send(Some(bytes.to_vec())).is_ok()
            }
            fn idle(&self) {
                let _ = self.0.send(None);
            }
        }

        let (tx, rx) = mpsc::channel();
        let speaker = Player::with_output(Arc::new(Speaker(tx)));
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let wav = feedback::write_pcm(8000, 1, &[850, -850].repeat(120_000));
        let expected = sounds::speaker_wav(wav.clone(), Level::Quiet).unwrap();
        speaker.preview(wav, Level::Quiet);
        assert!(next().as_deref() == Some(expected.as_slice()));
        speaker.stop_playback();
        assert_eq!(next(), None);
        speaker.submit(&[3, 4]);
        assert_eq!(next(), Some(vec![3, 4]));
        speaker.close();
        assert_eq!(next(), None);
        assert!(!speaker.take_failure());
    }

    #[test]
    fn playback_error_is_reported_once_and_an_idle_device_can_recover() {
        use std::sync::mpsc;
        struct Sink {
            errors: AtomicUsize,
            slept: mpsc::Sender<()>,
        }
        impl AudioDevice for Sink {
            fn play(&self, _wav: &[u8]) -> bool {
                self.errors.fetch_add(1, Ordering::Relaxed) > 0
            }
            fn idle_after(&self) -> Option<Duration> {
                Some(Duration::from_millis(5))
            }
            fn idle(&self) {
                let _ = self.slept.send(());
            }
        }
        let (slept, done) = mpsc::channel();
        let speaker = Player::with_output(Arc::new(Sink {
            errors: AtomicUsize::new(0),
            slept,
        }));
        speaker.submit(&[1]);
        done.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(speaker.take_failure());
        assert!(!speaker.take_failure());
        speaker.submit(&[2]);
        done.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!speaker.take_failure());
        speaker.close();
    }

    #[test]
    fn empty_submit_is_silent() {
        let hits = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&hits);
        let player = Player::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });
        player.submit(&[]);
        player.close();
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        let got = Arc::new(Mutex::new(Vec::new()));
        let slot = Arc::clone(&got);
        let player = Player::new(move |pcm: &[u8]| slot.lock().unwrap().extend_from_slice(pcm));
        player.submit(&[7, 8, 9]);
        player.close();
        assert_eq!(got.lock().unwrap().as_slice(), &[7, 8, 9]);
    }
}

#[cfg(all(target_os = "linux", test))]
mod linux;
