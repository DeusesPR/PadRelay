use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    ptr,
    time::{Duration, Instant},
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

// Setup reopens PadRelay (`--after-update`) right after it asked the old
// editor to quit, and after a canceled update. That editor may still hold the
// lock while it shuts down and never answer the show request, so the reopened
// copy keeps checking this long to take over. It must outlast the slowest
// shutdown: the relay client alone waits up to 5 s before killing its child.
// Ordinary second launches ask once and exit as before.
const AFTER_UPDATE: Duration = Duration::from_secs(20);
// The other process may have taken the lock but not yet opened its event.
const STARTING: Duration = Duration::from_millis(180);

pub fn acquire(offline: bool, activate: bool, after_update: bool) -> io::Result<Option<Instance>> {
    let settle = if after_update {
        AFTER_UPDATE
    } else {
        Duration::ZERO
    };
    if !offline {
        return claim_within(LIVE, activate, settle);
    }
    // Previews never open hardware. A sandbox with its own profile directory
    // should neither block nor raise an offline editor on another desktop.
    use sha2::{Digest, Sha256};
    let root = crate::profiles::root().map_err(io::Error::other)?;
    let hash = Sha256::digest(root.as_os_str().as_encoded_bytes());
    claim_within(&format!("{OFFLINE}.{hash:x}"), activate, settle)
}

#[cfg(test)]
fn claim(key: &str, activate: bool) -> io::Result<Option<Instance>> {
    claim_within(key, activate, Duration::ZERO)
}

/// Becomes the owner, or asks the current owner (once) to show its editor.
/// After a successful request this keeps checking for `settle` whether that
/// owner exits without answering, and then takes its place.
fn claim_within(key: &str, activate: bool, settle: Duration) -> io::Result<Option<Instance>> {
    let start = Instant::now();
    let mut asked = false;
    loop {
        // Measured before the lock check, so the last check always comes
        // after the deadline: an owner leaving at the last moment is not missed.
        let waited = start.elapsed();
        let (lock, existed) = open_lock(key)?;
        if !existed {
            return own(key, lock).map(Some);
        }
        drop(lock);
        // Sign-in should never interrupt a game started manually.
        if !activate {
            return Ok(None);
        }
        if !asked {
            asked = ask_to_show(key);
        }
        if asked && waited >= settle {
            return Ok(None);
        }
        if !asked && waited >= settle.max(STARTING) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn open_lock(key: &str) -> io::Result<(OwnedHandle, bool)> {
    let name = wide(key);
    // SAFETY: the name is terminated and valid for the call. The handle is
    // non-inheritable. The mutex is an existence lock, never thread-owned.
    let h = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
    let code = unsafe { GetLastError() };
    if h.is_null() {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // SAFETY: CreateMutexW returned an owned, non-null handle.
    let lock = unsafe { OwnedHandle::from_raw_handle(h) };
    Ok((lock, code == ERROR_ALREADY_EXISTS))
}

fn ask_to_show(key: &str) -> bool {
    let event = wide(&format!("{key}.ShowEditor"));
    // SAFETY: this call cannot create the event, wait or run commands.
    let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, event.as_ptr()) };
    if h.is_null() {
        return false;
    }
    // SAFETY: OpenEventW returned an owned event handle.
    let ready = unsafe { OwnedHandle::from_raw_handle(h) };
    unsafe { SetEvent(ready.as_raw_handle()) != 0 }
}

fn own(key: &str, lock: OwnedHandle) -> io::Result<Instance> {
    let event = wide(&format!("{key}.ShowEditor"));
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
    Ok(Instance {
        event,
        // SAFETY: CreateEventW returned an owned, non-null handle.
        quit: unsafe { OwnedHandle::from_raw_handle(q) },
        _lock: lock,
    })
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

#[test]
fn a_relaunch_takes_over_from_an_owner_that_is_exiting() {
    let key = format!(r"Local\PadRelay.Next.SettleTest.{}", std::process::id());
    let first = claim(&key, true).unwrap().unwrap();
    // Setup reopens PadRelay while the old editor is still shutting down: it
    // never answers the show request, then releases the lock.
    let exiting = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(first);
    });
    let started = Instant::now();
    let second = claim_within(&key, true, Duration::from_secs(3)).unwrap();
    exiting.join().unwrap();
    assert!(second.is_some(), "the relaunch must become the new owner");
    assert!(started.elapsed() < Duration::from_secs(2));
    // A healthy owner keeps the lock: the relaunch only asks it to show.
    let started = Instant::now();
    assert!(
        claim_within(&key, true, Duration::from_millis(200))
            .unwrap()
            .is_none()
    );
    assert!(started.elapsed() >= Duration::from_millis(200));
    assert!(second.unwrap().requested());
}
