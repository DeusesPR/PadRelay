//! Windows Xbox 360 virtual controller output adapter.
//!
//! Dynamically loads the optional GPL-3.0-or-later `PadRelayBridge.dll` from the
//! absolute trusted directory containing the current executable via `libloading`.
//! The bridge wraps PadRelay's embedded VIIPER host (`internal/viiperembed`) and
//! local Xbox 360 endpoint (`input/viiperdevice.NewLocalXbox`), reusing an
//! already-installed `usbip-win2` driver without ever installing or starting
//! system drivers.
//!
//! Upstream credits:
//! - SISR v0.6.2 and VIIPER v0.9.0: copyright 2025-2026 Peter Repukat (Alia5), GPL-3.0-or-later.
//! - PadRelay modifications: copyright 2026 PadRelay contributors, GPL-3.0-or-later.
//! - usbip-win2 (external prerequisite): copyright 2021-2026 Vadym Hrynchyshyn, BSD-2-Clause.
//!
//! Input contract:
//! - `buttons`: bit 0 unused; bits 1..=17 in order:
//!   `a, b, x, y, lb, rb, ls, rs, back, start, guide, up, down, left, right, lt, rt`.
//! - `axes`: SDL order `[LX, LY, RX, RY, LT, RT]` with Y positive down.
//! - `feedback`: returns `Option<(low, high)>` scaled `0..=65535`.
//! - Supports up to 4 on-demand slots (`0..4`). Dropping `Output` submits a neutral
//!   report and releases the virtual controller.

#[cfg(windows)]
use std::ffi::c_char;
#[cfg(windows)]
use std::fs;
#[cfg(windows)]
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::{Arc, Mutex};

const MAX_SLOTS: usize = 4;

#[cfg(windows)]
const BRIDGE_DLL_NAME: &str = "PadRelayBridge.dll";
#[cfg(windows)]
const EXPECTED_ABI_VERSION: u32 = 1;
#[cfg(windows)]
const ERR_BUF_LEN: usize = 512;

#[cfg(windows)]
const RC_OK: i32 = 0;
#[cfg(windows)]
const RC_DISCONNECTED: i32 = -4;
#[cfg(windows)]
const FB_READY: i32 = 1;

#[cfg(windows)]
const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
#[cfg(windows)]
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

#[cfg(windows)]
type AbiVersionFn = unsafe extern "C" fn() -> u32;
#[cfg(windows)]
type OpenFn = unsafe extern "C" fn(u32, *mut u64, *mut c_char, usize) -> i32;
#[cfg(windows)]
type SubmitFn = unsafe extern "C" fn(u64, u64, *const i16, *mut c_char, usize) -> i32;
#[cfg(windows)]
type FeedbackFn = unsafe extern "C" fn(u64, *mut u16, *mut u16) -> i32;
#[cfg(windows)]
type CloseFn = unsafe extern "C" fn(u64) -> i32;
#[cfg(windows)]
type ShutdownFn = unsafe extern "C" fn();

#[cfg(windows)]
struct Bridge {
    _library: libloading::Library,
    open: OpenFn,
    submit: SubmitFn,
    feedback: FeedbackFn,
    close: CloseFn,
    shutdown: ShutdownFn,
}

#[cfg(windows)]
impl Bridge {
    fn load_from_path(path: &Path) -> Result<Self, String> {
        validate_trusted_dll_path(path)?;

        // Restrict dependency resolution strictly to the DLL's own directory
        // (next to the executable) and System32 to prevent search-order hijacking.
        let win_lib = unsafe {
            libloading::os::windows::Library::load_with_flags(
                path,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|e| format!("failed to load {BRIDGE_DLL_NAME}: {e}"))?;
        let library = libloading::Library::from(win_lib);

        let abi_version: AbiVersionFn = unsafe {
            *library
                .get::<AbiVersionFn>(b"padrelay_bridge_abi_version\0")
                .map_err(|e| format!("missing symbol padrelay_bridge_abi_version: {e}"))?
        };
        let actual_abi = unsafe { abi_version() };
        if actual_abi != EXPECTED_ABI_VERSION {
            return Err(format!(
                "incompatible {BRIDGE_DLL_NAME} ABI version {actual_abi} (expected {EXPECTED_ABI_VERSION})"
            ));
        }

        let open: OpenFn = unsafe {
            *library
                .get::<OpenFn>(b"padrelay_bridge_open\0")
                .map_err(|e| format!("missing symbol padrelay_bridge_open: {e}"))?
        };
        let submit: SubmitFn = unsafe {
            *library
                .get::<SubmitFn>(b"padrelay_bridge_submit\0")
                .map_err(|e| format!("missing symbol padrelay_bridge_submit: {e}"))?
        };
        let feedback: FeedbackFn = unsafe {
            *library
                .get::<FeedbackFn>(b"padrelay_bridge_feedback\0")
                .map_err(|e| format!("missing symbol padrelay_bridge_feedback: {e}"))?
        };
        let close: CloseFn = unsafe {
            *library
                .get::<CloseFn>(b"padrelay_bridge_close\0")
                .map_err(|e| format!("missing symbol padrelay_bridge_close: {e}"))?
        };
        let shutdown: ShutdownFn = unsafe {
            *library
                .get::<ShutdownFn>(b"padrelay_bridge_shutdown\0")
                .map_err(|e| format!("missing symbol padrelay_bridge_shutdown: {e}"))?
        };

        Ok(Self {
            _library: library,
            open,
            submit,
            feedback,
            close,
            shutdown,
        })
    }
}

// Keep the Go c-shared DLL loaded for the lifetime of the process once loaded:
// Go runtime background threads cannot be safely terminated by FreeLibrary.
#[cfg(windows)]
static SHARED_BRIDGE: Mutex<Option<Arc<Bridge>>> = Mutex::new(None);

#[cfg(windows)]
fn trusted_bridge_path() -> Result<PathBuf, String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("failed to locate current executable: {e}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "current executable has no parent directory".to_string())?;
    if !dir.is_absolute() {
        return Err("current executable directory is not absolute".to_string());
    }
    Ok(dir.join(BRIDGE_DLL_NAME))
}

#[cfg(windows)]
fn validate_trusted_dll_path(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!("{BRIDGE_DLL_NAME} path must be absolute"));
    }
    let meta = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("optional Windows Xbox bridge {BRIDGE_DLL_NAME} not found next to executable")
        } else {
            format!("cannot inspect {BRIDGE_DLL_NAME}: {e}")
        }
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(format!("{BRIDGE_DLL_NAME} must be a regular file"));
    }
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(format!("{BRIDGE_DLL_NAME} must not be a reparse point"));
    }
    Ok(())
}

#[cfg(windows)]
fn get_or_load_bridge() -> Result<Arc<Bridge>, String> {
    let mut guard = SHARED_BRIDGE
        .lock()
        .map_err(|_| "Windows Xbox bridge lock poisoned".to_string())?;
    if let Some(existing) = guard.as_ref() {
        return Ok(Arc::clone(existing));
    }
    let path = trusted_bridge_path()?;
    let loaded = Arc::new(Bridge::load_from_path(&path)?);
    *guard = Some(Arc::clone(&loaded));
    Ok(loaded)
}

#[cfg(windows)]
fn decode_c_error(buf: &[u8], code: i32, fallback: &str) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let msg = String::from_utf8_lossy(&buf[..end]).trim().to_string();
    if msg.is_empty() {
        format!("{fallback} (code {code})")
    } else {
        msg
    }
}

struct Handle {
    bridge: Arc<Bridge>,
    slot: usize,
    handle: u64,
    disconnected: bool,
}

impl Handle {
    #[cfg(windows)]
    fn open_with_bridge(bridge: Arc<Bridge>, slot: usize) -> Result<Self, String> {
        let mut handle = 0u64;
        let mut err_buf = [0u8; ERR_BUF_LEN];
        let rc = unsafe {
            (bridge.open)(
                slot as u32,
                &mut handle,
                err_buf.as_mut_ptr() as *mut c_char,
                err_buf.len(),
            )
        };
        if rc != RC_OK || handle == 0 {
            return Err(decode_c_error(
                &err_buf,
                rc,
                "failed to open virtual Xbox controller",
            ));
        }
        Ok(Self {
            bridge,
            slot,
            handle,
            disconnected: false,
        })
    }

    /// Submits Xbox output button bits (`1..=17`, bit `0` unused) and SDL-ordered
    /// axes `[LX, LY, RX, RY, LT, RT]` (Y positive down).
    pub fn submit(&mut self, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        #[cfg(windows)]
        {
            if self.handle == 0 || self.disconnected {
                return Err(format!(
                    "Xbox output slot {} is closed or disconnected",
                    self.slot
                ));
            }
            let mut err_buf = [0u8; ERR_BUF_LEN];
            let rc = unsafe {
                (self.bridge.submit)(
                    self.handle,
                    buttons,
                    axes.as_ptr(),
                    err_buf.as_mut_ptr() as *mut c_char,
                    err_buf.len(),
                )
            };
            if rc == RC_OK {
                return Ok(());
            }
            if rc == RC_DISCONNECTED {
                self.disconnected = true;
            }
            Err(decode_c_error(
                &err_buf,
                rc,
                "failed to submit Xbox output state",
            ))
        }

        #[cfg(not(windows))]
        {
            let _ = (buttons, axes);
            Err("Windows Xbox output bridge is only supported on Windows".to_string())
        }
    }

    /// Non-blocking poll for the latest `(low, high)` rumble motor magnitudes (`0..=65535`).
    pub fn feedback(&mut self) -> Option<(u16, u16)> {
        #[cfg(windows)]
        {
            if self.handle == 0 || self.disconnected {
                return None;
            }
            let mut low = 0u16;
            let mut high = 0u16;
            let rc = unsafe { (self.bridge.feedback)(self.handle, &mut low, &mut high) };
            if rc == FB_READY {
                Some((low, high))
            } else {
                if rc < 0 {
                    self.disconnected = true;
                }
                None
            }
        }

        #[cfg(not(windows))]
        {
            None
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // The bridge serializes a final neutral write with any outstanding USB reads.
        unsafe { (self.bridge.close)(self.handle) };
    }
}

// Dropped after the relay slots. Also cancels pending native opens on editor exit.
pub struct RelaySession;
impl Drop for RelaySession {
    fn drop(&mut self) {
        if let Ok(shared) = SHARED_BRIDGE.lock()
            && let Some(bridge) = shared.as_ref()
        {
            unsafe { (bridge.shutdown)() }
        }
    }
}

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

enum Connection {
    Retiring,
    Attaching(Receiver<Result<Handle, String>>),
    Live(Handle),
    Backoff(Instant, String),
}

pub struct Output {
    bridge: Arc<Bridge>,
    slot: usize,
    state: Connection,
    stop_motors: bool,
}

impl Output {
    pub fn new(slot: usize) -> Result<Self, String> {
        if slot >= MAX_SLOTS {
            return Err(format!("Xbox slot {slot} out of range"));
        }
        Self::start(get_or_load_bridge()?, slot)
    }

    fn start(bridge: Arc<Bridge>, slot: usize) -> Result<Self, String> {
        let state = Self::open(bridge.clone(), slot, None)?;
        Ok(Self {
            bridge,
            slot,
            state,
            stop_motors: false,
        })
    }

    fn open(bridge: Arc<Bridge>, slot: usize, stale: Option<Handle>) -> Result<Connection, String> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name(format!("Xbox attach {slot}"))
            .spawn(move || {
                drop(stale);
                // A removed controller drops the receiver. A late success then closes
                // its handle here instead of handing it to a replacement controller.
                let _ = tx.send(Handle::open_with_bridge(bridge, slot));
            })
            .map_err(|e| e.to_string())?;
        Ok(Connection::Attaching(rx))
    }

    pub fn ready(&self) -> bool {
        matches!(self.state, Connection::Live(_))
    }
    pub fn failure(&self) -> Option<&str> {
        match &self.state {
            Connection::Backoff(_, e) => Some(e),
            _ => None,
        }
    }

    pub fn submit(&mut self, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        match &self.state {
            Connection::Attaching(rx) => match rx.try_recv() {
                Ok(Ok(h)) => self.state = Connection::Live(h),
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err("Xbox attach worker stopped".into()),
                Ok(Err(e)) => {
                    self.state = Connection::Backoff(Instant::now() + Duration::from_secs(2), e);
                    return Ok(());
                }
            },
            Connection::Backoff(at, _) => {
                if Instant::now() >= *at {
                    self.state = Self::open(self.bridge.clone(), self.slot, None)?;
                }
                return Ok(());
            }
            Connection::Retiring => return Err("Xbox worker stopped".into()),
            Connection::Live(_) => {}
        }
        // The mapper supplies the absolute current state on every tick. Replay
        // held controls immediately on recovery, never old taps from an outage.
        let Connection::Live(handle) = &mut self.state else {
            unreachable!()
        };
        if !handle.disconnected {
            let result = handle.submit(buttons, axes);
            if !handle.disconnected {
                return result;
            }
        }
        self.stop_motors = true;
        // Open retires a dead slot by identity. The old handle is harmless
        // after replacement, but close it first to release its host promptly.
        let Connection::Live(stale) = std::mem::replace(&mut self.state, Connection::Retiring)
        else {
            unreachable!()
        };
        self.state = Self::open(self.bridge.clone(), self.slot, Some(stale))?;
        Ok(())
    }

    pub fn feedback(&mut self) -> Option<(u16, u16)> {
        if std::mem::take(&mut self.stop_motors) {
            return Some((0, 0));
        }
        if let Connection::Live(h) = &mut self.state {
            h.feedback()
        } else {
            None
        }
    }
}

/// Placeholder for optional legacy-bridge comparison builds; pre-login HID input
/// uses the native Rust USB/IP backend.
#[cfg(windows)]
pub struct SignInHid;

#[cfg(windows)]
impl SignInHid {
    pub fn new() -> Result<Self, String> {
        Err("Sign-in HID input requires native USB/IP output.".into())
    }

    pub fn poll(&mut self) -> Result<(), String> {
        Ok(())
    }

    pub fn submit_keys(&mut self, _tap: &[[u8; 8]]) -> Result<(), String> {
        Ok(())
    }

    pub fn submit_mouse(&mut self, _report: [u8; 5]) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};

    static OPENS: AtomicU64 = AtomicU64::new(0);
    static CLOSED: AtomicU64 = AtomicU64::new(0);
    static BUTTONS: AtomicU64 = AtomicU64::new(0);
    static DROP_CLIENT: AtomicBool = AtomicBool::new(false);
    static LOST_FEEDBACK: AtomicBool = AtomicBool::new(false);
    static WAIT: AtomicBool = AtomicBool::new(false);

    unsafe extern "C" fn open(_: u32, out: *mut u64, _: *mut c_char, _: usize) -> i32 {
        let id = OPENS.fetch_add(1, SeqCst) + 1;
        let deadline = Instant::now() + Duration::from_secs(3);
        while WAIT.load(SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        unsafe {
            *out = id;
        }
        RC_OK
    }
    unsafe extern "C" fn submit(
        _: u64,
        buttons: u64,
        _: *const i16,
        _: *mut c_char,
        _: usize,
    ) -> i32 {
        if DROP_CLIENT.swap(false, SeqCst) {
            return RC_DISCONNECTED;
        }
        BUTTONS.store(buttons, SeqCst);
        RC_OK
    }
    unsafe extern "C" fn feedback(_: u64, _: *mut u16, _: *mut u16) -> i32 {
        if LOST_FEEDBACK.swap(false, SeqCst) {
            -1
        } else {
            0
        }
    }
    unsafe extern "C" fn close(id: u64) -> i32 {
        CLOSED.fetch_or(1 << id, SeqCst);
        RC_OK
    }
    unsafe extern "C" fn shutdown() {}

    fn until(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !done() {
            assert!(Instant::now() < deadline, "worker did not complete");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn lost_usb_client_replays_live_state_and_retires_late_handles() {
        let bridge = Arc::new(Bridge {
            _library: libloading::os::windows::Library::this().unwrap().into(),
            open,
            submit,
            feedback,
            close,
            shutdown,
        });
        let mut out = Output::start(bridge.clone(), 0).unwrap();
        until(|| {
            out.submit(2, [0; 6]).unwrap();
            BUTTONS.load(SeqCst) == 2
        });
        WAIT.store(true, SeqCst);
        DROP_CLIENT.store(true, SeqCst);
        out.submit(4, [0; 6]).unwrap();
        assert_eq!(out.feedback(), Some((0, 0)));
        until(|| OPENS.load(SeqCst) == 2);
        assert_eq!(CLOSED.load(SeqCst), 1 << 1);
        out.submit(8, [0; 6]).unwrap();
        assert_eq!(BUTTONS.load(SeqCst), 2);
        WAIT.store(false, SeqCst);
        until(|| {
            out.submit(8, [0; 6]).unwrap();
            BUTTONS.load(SeqCst) == 8
        });
        LOST_FEEDBACK.store(true, SeqCst);
        assert_eq!(out.feedback(), None);
        until(|| {
            out.submit(16, [0; 6]).unwrap();
            BUTTONS.load(SeqCst) == 16
        });
        drop(out);
        assert_eq!(CLOSED.load(SeqCst), 0b1110);
        WAIT.store(true, SeqCst);
        let pending = Output::start(bridge, 0).unwrap();
        until(|| OPENS.load(SeqCst) == 4);
        drop(pending);
        WAIT.store(false, SeqCst);
        until(|| CLOSED.load(SeqCst) == 0b11110);
    }
}
