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
    _shutdown: ShutdownFn,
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
            _shutdown: shutdown,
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

/// Handle to one on-demand Windows virtual Xbox 360 controller slot (`0..4`).
pub struct Output {
    #[cfg(windows)]
    bridge: Arc<Bridge>,
    #[cfg(windows)]
    slot: usize,
    #[cfg(windows)]
    handle: u64,
    #[cfg(windows)]
    disconnected: bool,
}

impl Output {
    /// Opens a virtual Xbox 360 controller on `slot` (`0..4`).
    ///
    /// Loads `PadRelayBridge.dll` on demand from the executable directory and
    /// reuses an already-installed `usbip-win2` driver. Never installs or starts
    /// system drivers.
    pub fn new(slot: usize) -> Result<Self, String> {
        if slot >= MAX_SLOTS {
            return Err(format!(
                "Xbox output slot {slot} out of range (expected 0..{MAX_SLOTS})"
            ));
        }

        #[cfg(windows)]
        {
            let bridge = get_or_load_bridge()?;
            Self::open_with_bridge(bridge, slot)
        }

        #[cfg(not(windows))]
        {
            let _ = slot;
            Err("Windows Xbox output bridge is only supported on Windows".to_string())
        }
    }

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

impl Drop for Output {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let handle = self.handle;
            if handle == 0 {
                return;
            }
            self.handle = 0;
            if !self.disconnected {
                let neutral_axes = [0i16; 6];
                let mut err_buf = [0u8; ERR_BUF_LEN];
                let _ = unsafe {
                    (self.bridge.submit)(
                        handle,
                        0,
                        neutral_axes.as_ptr(),
                        err_buf.as_mut_ptr() as *mut c_char,
                        err_buf.len(),
                    )
                };
            }
            let _ = unsafe { (self.bridge.close)(handle) };
        }
    }
}
