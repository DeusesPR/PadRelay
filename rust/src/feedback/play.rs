//! One worker replaces queued cues. Platform sinks stay off the mapper path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

pub type AudioOutput = Arc<dyn Fn(&[u8]) + Send + Sync>;

enum Clip {
    Pcm(Vec<u8>),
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
}

/// Starts its worker on the first non-empty [`Player::submit`].
pub struct Player {
    shared: Arc<Shared>,
    output: AudioOutput,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Player {
    pub fn new(output: impl Fn(&[u8]) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                pending: Mutex::new(None),
                wake: Condvar::new(),
                stop: AtomicBool::new(false),
            }),
            output: Arc::new(output),
            worker: Mutex::new(None),
        }
    }

    pub fn submit(&self, pcm: &[u8]) {
        if pcm.is_empty() || self.shared.stop.load(Ordering::SeqCst) {
            return;
        }
        self.enqueue(Clip::Pcm(pcm.to_vec()));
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
        if worker.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let output = Arc::clone(&self.output);
        *worker = std::thread::Builder::new()
            .name("padrelay-feedback".into())
            .spawn(move || run(shared, output))
            .ok();
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.close();
    }
}

fn run(shared: Arc<Shared>, output: AudioOutput) {
    loop {
        let pcm = {
            let mut pending = lock(&shared.pending);
            loop {
                if shared.stop.load(Ordering::SeqCst) && pending.is_none() {
                    return;
                }
                if let Some(pcm) = pending.take() {
                    break pcm;
                }
                pending = shared
                    .wake
                    .wait(pending)
                    .unwrap_or_else(|err| err.into_inner());
            }
        };
        let pcm = pcm.render();
        if lock(&shared.pending).is_some() {
            continue;
        }
        output(&pcm);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

/// Loads `path` (the SDL3 library input already uses), balances its own audio subsystem reference on drop.
pub fn sdl_output(path: &Path) -> Result<AudioOutput, String> {
    let sink = Arc::new(SdlSink::bind(path)?);
    Ok(Arc::new(move |pcm| sink.play(pcm)))
}

#[cfg(windows)]
/// `winmm` `PlaySoundW` in memory. The next cue stops the previous one.
pub fn winmm_output() -> Result<AudioOutput, String> {
    let sink = Arc::new(Winmm::bind()?);
    Ok(Arc::new(move |pcm| sink.play(pcm)))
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
    failed: bool,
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
                    failed: false,
                }),
                _lib: lib,
            })
        }
    }

    fn play(&self, wav: &[u8]) {
        let Some((rate, channels, pcm)) = pcm_of(wav) else {
            return;
        };
        let mut state = lock(&self.state);
        if state.failed {
            return;
        }
        if !state.ready {
            if unsafe { !(self.init)(0x10) } {
                state.failed = true;
                return;
            }
            state.ready = true;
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
            let stream = unsafe {
                (self.open)(
                    0xFFFF_FFFF,
                    &spec,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if stream.is_null() {
                state.stream = std::ptr::null_mut();
                return;
            }
            unsafe { (self.resume)(stream) };
            state.stream = stream;
            state.rate = rate;
            state.channels = channels;
        }
        let len = i32::try_from(pcm.len()).unwrap_or(i32::MAX);
        unsafe {
            (self.clear)(state.stream);
            (self.put)(state.stream, pcm.as_ptr(), len);
            (self.flush)(state.stream);
        }
    }
}

impl Drop for SdlSink {
    fn drop(&mut self) {
        let state = lock(&self.state);
        if !state.stream.is_null() {
            unsafe { (self.destroy)(state.stream) };
        }
        if state.ready {
            // SDL can own audio threads. Stop them before unloading the library.
            unsafe { (self.quit_audio)(0x10) };
        }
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
    fn play(&self, wav: &[u8]) {
        let mut buf = lock(&self.buf);
        unsafe { (self.play)(std::ptr::null(), std::ptr::null_mut(), 0) };
        buf.clear();
        buf.extend_from_slice(wav);
        let ok = unsafe { (self.play)(buf.as_ptr() as *const u16, std::ptr::null_mut(), 0x0007) };
        if ok == 0 {
            buf.clear();
        }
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
