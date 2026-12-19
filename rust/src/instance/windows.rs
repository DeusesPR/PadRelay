use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    ptr,
};

// The stable Windows application and its installer also use this lock. The
// event belongs to Next alone, so we never tell players that a legacy editor
// received a request it cannot understand.
const LIVE: &str = r"Local\PadRelay.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C";
const OFFLINE: &str = r"Local\PadRelay.Next.Offline";
const ERROR_ALREADY_EXISTS: u32 = 183;
const EVENT_MODIFY_STATE: u32 = 2;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attrs: *const std::ffi::c_void, owned: i32, name: *const u16) -> RawHandle;
    fn CreateEventW(
        attrs: *const std::ffi::c_void,
        manual: i32,
        set: i32,
        name: *const u16,
    ) -> RawHandle;
    fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> RawHandle;
    fn SetEvent(handle: RawHandle) -> i32;
    fn WaitForSingleObject(handle: RawHandle, ms: u32) -> u32;
    fn GetLastError() -> u32;
}

pub struct Instance {
    event: OwnedHandle,
    // Setup signals this before replacing files so a running editor (or its
    // background sign-in/tray session) can stop the relay and exit cleanly.
    quit: OwnedHandle,
    _lock: OwnedHandle,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn acquire(offline: bool, activate: bool) -> io::Result<Option<Instance>> {
    if !offline {
        return claim(LIVE, activate);
    }
    // Previews never open hardware. A sandbox with its own profile directory
    // should neither block nor raise an offline editor on another desktop.
    use sha2::{Digest, Sha256};
    let root = crate::profiles::root().map_err(io::Error::other)?;
    let hash = Sha256::digest(root.as_os_str().as_encoded_bytes());
    claim(&format!("{OFFLINE}.{hash:x}"), activate)
}

fn claim(key: &str, activate: bool) -> io::Result<Option<Instance>> {
    let name = wide(key);
    let event = wide(&format!("{key}.ShowEditor"));
    // SAFETY: names are terminated and valid for each call. The handles are
    // non-inheritable. The mutex is an existence lock, never thread-owned.
    let h = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
    let code = unsafe { GetLastError() };
    if h.is_null() {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // SAFETY: CreateMutexW returned an owned, non-null handle.
    let lock = unsafe { OwnedHandle::from_raw_handle(h) };
    if code == ERROR_ALREADY_EXISTS {
        // Sign-in should never interrupt a game started manually.
        if !activate {
            return Ok(None);
        }
        super::while_starting(|| {
            // SAFETY: this call cannot create the event, wait or run commands.
            let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, event.as_ptr()) };
            if h.is_null() {
                return false;
            }
            // SAFETY: OpenEventW returned an owned event handle.
            let ready = unsafe { OwnedHandle::from_raw_handle(h) };
            unsafe { SetEvent(ready.as_raw_handle()) != 0 }
        })?;
        return Ok(None);
    }

    // SAFETY: an auto-reset event collapses multiple launch requests into one.
    let h = unsafe { CreateEventW(ptr::null(), 0, 0, event.as_ptr()) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateEventW succeeded.
    let event = unsafe { OwnedHandle::from_raw_handle(h) };
    let quit = wide(&format!("{key}.Quit"));
    // SAFETY: the name is terminated. Setup treats a missing quit event as an
    // older PadRelay it may close directly, so an owner without one must not run.
    let q = unsafe { CreateEventW(ptr::null(), 0, 0, quit.as_ptr()) };
    if q.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(Instance {
        event,
        // SAFETY: CreateEventW returned an owned, non-null handle.
        quit: unsafe { OwnedHandle::from_raw_handle(q) },
        _lock: lock,
    }))
}

impl Instance {
    pub fn requested(&self) -> bool {
        // SAFETY: the event lives for the duration of this zero-timeout wait.
        unsafe { WaitForSingleObject(self.event.as_raw_handle(), 0) == 0 }
    }

    /// Setup asked this editor to quit so it can replace PadRelay's files.
    pub fn quit_requested(&self) -> bool {
        // SAFETY: the event lives for the duration of this zero-timeout wait.
        unsafe { WaitForSingleObject(self.quit.as_raw_handle(), 0) == 0 }
    }
}

#[test]
fn setup_can_ask_the_editor_to_quit() {
    let key = format!(r"Local\PadRelay.Next.QuitTest.{}", std::process::id());
    let first = claim(&key, true).unwrap().unwrap();
    assert!(!first.quit_requested());
    let name = wide(&format!("{key}.Quit"));
    // SAFETY: the name is terminated; the handle is checked and owned below.
    let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    assert!(!h.is_null());
    let setup = unsafe { OwnedHandle::from_raw_handle(h) };
    assert!(unsafe { SetEvent(setup.as_raw_handle()) } != 0);
    assert!(first.quit_requested());
    assert!(!first.quit_requested());
    assert!(!first.requested());
}

#[test]
fn only_explicit_launches_wake_the_editor() {
    let key = format!(r"Local\PadRelay.Next.Test.{}", std::process::id());
    let first = claim(&key, true).unwrap().unwrap();
    assert!(!first.requested());
    assert!(claim(&key, false).unwrap().is_none());
    assert!(!first.requested());
    for _ in 0..3 {
        assert!(claim(&key, true).unwrap().is_none());
    }
    assert!(first.requested());
    assert!(!first.requested());
    drop(first);
    assert!(claim(&key, true).unwrap().is_some());
}
