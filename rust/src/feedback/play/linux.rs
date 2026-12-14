//! The package build opts into a real audio test. Use our own ALSA configuration
//! with only a null sink. Never send audio to a system or user playback device.
use super::{AudioDevice, SdlSink, lock, sym};
use std::{
    ffi::{CStr, c_char, c_void},
    fs,
    path::Path,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[test]
fn packaged_linux_audio() {
    let Some(path) = std::env::var_os("PADRELAY_CHECK_SDL3_PATH") else {
        return;
    };
    let lib = Path::new(&path).canonicalize().unwrap();
    if std::env::var_os("PADRELAY_AUDIO_TEST_CHILD").is_some() {
        assert_receive(&lib);
        return;
    }
    // SDL initializes process-global state. Keep this independent of the
    // input tests and any desktop/session settings in the build environment.
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("asound.conf"),
        "pcm.default { type null }\npcm.padrelay_test { type null }\n",
    )
    .unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "feedback::play::linux::packaged_linux_audio",
            "--nocapture",
        ])
        .env_clear()
        .current_dir(temp.path())
        .env("PADRELAY_AUDIO_TEST_CHILD", "1")
        .env("PADRELAY_CHECK_SDL3_PATH", lib)
        .env("ALSA_CONFIG_PATH", temp.path().join("asound.conf"))
        .env("SDL_AUDIO_DRIVER", "alsa")
        .env("SDL_AUDIO_ALSA_DEFAULT_PLAYBACK_DEVICE", "padrelay_test")
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(fs::read(temp.path().join("verified")).unwrap(), b"ok");
}

type Postmix = unsafe extern "C" fn(*mut c_void, *const super::SdlSpec, *mut f32, i32);

static HEARD: AtomicBool = AtomicBool::new(false);
unsafe extern "C" fn observe(_: *mut c_void, _: *const super::SdlSpec, data: *mut f32, len: i32) {
    if data.is_null() || len <= 0 || HEARD.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: SDL supplies a float buffer valid for len bytes during this callback.
    let samples = unsafe { std::slice::from_raw_parts(data, len as usize / size_of::<f32>()) };
    if samples.iter().any(|v| v.abs() > 0.001 && v.is_finite()) {
        HEARD.store(true, Ordering::Release);
    }
}

fn handlers() -> [libc::sighandler_t; 2] {
    [libc::SIGINT, libc::SIGTERM].map(|sig| {
        let mut previous = std::mem::MaybeUninit::<libc::sigaction>::uninit();
        // SAFETY: a null action only queries the installed handler. On
        // success sigaction has initialized the output structure.
        unsafe {
            assert_eq!(
                libc::sigaction(sig, std::ptr::null(), previous.as_mut_ptr()),
                0
            );
            previous.assume_init().sa_sigaction
        }
    })
}

fn assert_receive(path: &Path) {
    let original = handlers();
    assert_eq!(std::env::var("SDL_AUDIO_DRIVER").unwrap(), "alsa");
    assert_eq!(
        fs::read_to_string(std::env::var_os("ALSA_CONFIG_PATH").unwrap()).unwrap(),
        "pcm.default { type null }\npcm.padrelay_test { type null }\n"
    );
    let sink = SdlSink::bind(path).unwrap();
    // SAFETY: These signatures match SDL_audio.h in the pinned SDL tree. The
    // library stays loaded until the device has closed and removed its callback.
    let (device, register) = unsafe {
        let count: unsafe extern "C" fn() -> i32 =
            sym(&sink._lib, b"SDL_GetNumAudioDrivers\0").unwrap();
        let driver: unsafe extern "C" fn(i32) -> *const c_char =
            sym(&sink._lib, b"SDL_GetAudioDriver\0").unwrap();
        let drivers: Vec<_> = (0..count())
            .map(|i| {
                let ptr = driver(i);
                assert!(!ptr.is_null());
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            })
            .collect();
        for backend in ["alsa", "pipewire", "pulseaudio"] {
            assert!(
                drivers.iter().any(|d| d == backend),
                "Missing SDL {backend} backend: {drivers:?}"
            );
        }
        let device: unsafe extern "C" fn(*mut c_void) -> u32 =
            sym(&sink._lib, b"SDL_GetAudioStreamDevice\0").unwrap();
        let register: unsafe extern "C" fn(u32, Option<Postmix>, *mut c_void) -> bool =
            sym(&sink._lib, b"SDL_SetAudioPostmixCallback\0").unwrap();
        (device, register)
    };
    // Open with silence, then require actual signal from a subsequent built-in chime.
    let mut silence = crate::feedback::resolve_pcm("", true, None);
    silence[44..].fill(0);
    assert!(sink.play(&silence));
    assert_eq!(
        handlers(),
        original,
        "SDL audio captured termination signals"
    );
    let stream = lock(&sink.state).stream;
    assert!(!stream.is_null(), "Cannot open the isolated null PCM");
    // SAFETY: This test owns the live stream. Its logical device remains open
    // through playback, since both clips have the same format and sample rate.
    unsafe {
        let id = device(stream);
        assert_ne!(id, 0);
        assert!(register(id, Some(observe), std::ptr::null_mut()));
    }
    assert!(sink.play(&crate::feedback::resolve_pcm("", false, None)));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !HEARD.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "Only silence reached the ALSA mix"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    sink.idle();
    assert!(lock(&sink.state).stream.is_null());
    assert!(!lock(&sink.state).ready);
    let melody = crate::locator::Tone::Beacon.melody().unwrap();
    assert!(sink.play(&crate::feedback::playback_wav(&melody)));
    assert_eq!(handlers(), original);
    drop(sink);
    assert_eq!(handlers(), original);
    fs::write("verified", "ok").unwrap();
}
