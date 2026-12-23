//! Kernel object synchronization and session handoff between the Session 0
//! sign-in service and interactive user PadRelay sessions.
use super::ConsoleState;
use super::pad::SignInHost;
use super::session::{query_console_state, switched_to_other_console_session};
use crate::input::Frame;
use std::{
    ffi::c_void,
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    ptr,
};

const ERROR_INVALID_HANDLE: u32 = 6;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_ABANDONED: u32 = 0x0000_0080;
const SYNCHRONIZE: u32 = 0x0010_0000;
const EVENT_MODIFY_STATE: u32 = 0x0002;
const SDDL_REVISION_1: u32 = 1;

// Interactive users (`IU`) may observe `Idle` and `ConsoleLocked` and claim
// `UserPlay`, while only `SYSTEM`/`Administrators` have full control.
const SDDL_IU_WAIT_ONLY: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100000;;;IU)";
// Interactive users (`IU`) may signal `Yield` when user gameplay begins.
const SDDL_IU_YIELD_EVENT: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100002;;;IU)";

#[repr(C)]
struct SecurityAttributes {
    length: u32,
    security_descriptor: *mut c_void,
    inherit_handle: i32,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        string_sd: *const u16,
        revision: u32,
        sd: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(mem: *mut c_void) -> *mut c_void;
    fn CreateEventW(attrs: *const c_void, manual: i32, initial: i32, name: *const u16)
    -> RawHandle;
    fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> RawHandle;
    fn SetEvent(handle: RawHandle) -> i32;
    fn ResetEvent(handle: RawHandle) -> i32;
    fn CreateMutexW(attrs: *const c_void, initial_owner: i32, name: *const u16) -> RawHandle;
    fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> RawHandle;
    fn ReleaseMutex(handle: RawHandle) -> i32;
    fn WaitForSingleObject(handle: RawHandle, ms: u32) -> u32;
}

pub(crate) fn prefix() -> &'static str {
    r"Global\PadRelay.Next.SignIn"
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

struct SecurityDescriptor(*mut c_void);
impl SecurityDescriptor {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let wide = wide(sddl);
        let mut ptr_sd: *mut c_void = ptr::null_mut();
        // SAFETY: wide NUL-terminated SDDL string; LocalFree runs on Drop.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut ptr_sd,
                ptr::null_mut(),
            )
        };
        if ok == 0 || ptr_sd.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(ptr_sd))
    }

    fn attrs(&self) -> SecurityAttributes {
        SecurityAttributes {
            length: size_of::<SecurityAttributes>() as u32,
            security_descriptor: self.0,
            inherit_handle: 0,
        }
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

fn create_event(
    attrs: Option<&SecurityAttributes>,
    manual: bool,
    initial: bool,
    name: &str,
) -> io::Result<OwnedHandle> {
    let w = wide(name);
    let attrs_ptr = attrs.map_or(ptr::null(), |a| {
        (a as *const SecurityAttributes).cast::<c_void>()
    });
    // SAFETY: valid NUL-terminated name and non-inheritable handle semantics.
    let h = unsafe { CreateEventW(attrs_ptr, i32::from(manual), i32::from(initial), w.as_ptr()) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

fn create_mutex(attrs: Option<&SecurityAttributes>, name: &str) -> io::Result<OwnedHandle> {
    let w = wide(name);
    let attrs_ptr = attrs.map_or(ptr::null(), |a| {
        (a as *const SecurityAttributes).cast::<c_void>()
    });
    // SAFETY: valid NUL-terminated name, initially unowned.
    let h = unsafe { CreateMutexW(attrs_ptr, 0, w.as_ptr()) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

fn open_event(access: u32, name: &str) -> Option<OwnedHandle> {
    let w = wide(name);
    // SAFETY: name is NUL-terminated and handle is closed on OwnedHandle drop.
    let h = unsafe { OpenEventW(access, 0, w.as_ptr()) };
    (!h.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
}

fn open_mutex(name: &str) -> Option<OwnedHandle> {
    let w = wide(name);
    // SAFETY: name is NUL-terminated and handle is closed on OwnedHandle drop.
    let h = unsafe { OpenMutexW(SYNCHRONIZE, 0, w.as_ptr()) };
    (!h.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
}

/// Server-side synchronization objects created by the Session 0 service.
pub(crate) struct ServiceSync {
    yield_event: OwnedHandle,
    idle_event: OwnedHandle,
    locked_event: OwnedHandle,
    user_play: OwnedHandle,
}

impl ServiceSync {
    pub(crate) fn create(prefix: &str, use_service_sddl: bool) -> io::Result<Self> {
        let yield_sd = use_service_sddl
            .then(|| SecurityDescriptor::from_sddl(SDDL_IU_YIELD_EVENT))
            .transpose()?;
        let wait_sd = use_service_sddl
            .then(|| SecurityDescriptor::from_sddl(SDDL_IU_WAIT_ONLY))
            .transpose()?;
        let yield_attrs = yield_sd.as_ref().map(SecurityDescriptor::attrs);
        let wait_attrs = wait_sd.as_ref().map(SecurityDescriptor::attrs);

        Ok(Self {
            yield_event: create_event(
                yield_attrs.as_ref(),
                false,
                false,
                &format!("{prefix}.Yield"),
            )?,
            idle_event: create_event(wait_attrs.as_ref(), true, true, &format!("{prefix}.Idle"))?,
            locked_event: create_event(
                wait_attrs.as_ref(),
                true,
                false,
                &format!("{prefix}.ConsoleLocked"),
            )?,
            user_play: create_mutex(wait_attrs.as_ref(), &format!("{prefix}.UserPlay"))?,
        })
    }

    pub(crate) fn set_idle(&self, idle: bool) {
        // SAFETY: valid owned event handle.
        unsafe {
            if idle {
                SetEvent(self.idle_event.as_raw_handle());
            } else {
                ResetEvent(self.idle_event.as_raw_handle());
            }
        }
    }

    pub(crate) fn set_console_locked(&self, locked: bool) {
        // SAFETY: valid owned event handle.
        unsafe {
            if locked {
                SetEvent(self.locked_event.as_raw_handle());
            } else {
                ResetEvent(self.locked_event.as_raw_handle());
            }
        }
    }

    pub(crate) fn take_yield_requested(&self) -> bool {
        // SAFETY: zero-timeout check on owned auto-reset event.
        unsafe { WaitForSingleObject(self.yield_event.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }

    pub(crate) fn probe_user_playing(&self) -> bool {
        // SAFETY: zero-timeout check; immediately releases ownership if acquired.
        let rc = unsafe { WaitForSingleObject(self.user_play.as_raw_handle(), 0) };
        if rc == WAIT_OBJECT_0 || rc == WAIT_ABANDONED {
            unsafe {
                ReleaseMutex(self.user_play.as_raw_handle());
            }
            false
        } else {
            true
        }
    }

    pub(crate) fn yield_handle(&self) -> RawHandle {
        self.yield_event.as_raw_handle()
    }
}

impl Drop for ServiceSync {
    /// A player's open handles keep these events alive after the service
    /// stops. Never leave them saying that Windows is still locked.
    fn drop(&mut self) {
        self.set_console_locked(false);
        self.set_idle(true);
    }
}

/// Action the user-session relay should take on the current poll tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionRoute {
    DisconnectedFromConsole,
    Locked { entered_lock: bool },
    Normal { exited_lock: bool },
}

/// Per-user relay coordination with `PadRelaySignIn` and Win32 lock state.
///
/// Must stay on the single relay thread that calls `prepare_play`, `sync`, and
/// `release_play`, because Win32 mutex ownership is thread-affine.
pub(crate) struct UserHandoff {
    prefix: String,
    mutex: Option<OwnedHandle>,
    owned: bool,
    locked_event: Option<OwnedHandle>,
    on_console: bool,
    was_locked: bool,
    next_check_ms: u64,
    initialized: bool,
    lock_host: SignInHost,
}

impl Default for UserHandoff {
    fn default() -> Self {
        Self::with_prefix(prefix())
    }
}

impl UserHandoff {
    pub(crate) fn with_prefix(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            mutex: None,
            owned: false,
            locked_event: None,
            on_console: true,
            was_locked: false,
            next_check_ms: 0,
            initialized: false,
            lock_host: SignInHost::default(),
        }
    }

    fn request_yield_and_wait_idle(&self, timeout_ms: u32) {
        let Some(yield_ev) = open_event(EVENT_MODIFY_STATE, &format!("{}.Yield", self.prefix))
        else {
            return;
        };
        let idle_ev = open_event(SYNCHRONIZE, &format!("{}.Idle", self.prefix));
        // SAFETY: owned handles opened with required rights.
        unsafe {
            if let Some(idle) = &idle_ev
                && WaitForSingleObject(idle.as_raw_handle(), 0) == WAIT_OBJECT_0
            {
                return;
            }
            SetEvent(yield_ev.as_raw_handle());
            if let Some(idle) = &idle_ev {
                WaitForSingleObject(idle.as_raw_handle(), timeout_ms);
            }
        }
    }

    fn refresh_handles(&mut self) {
        if self.mutex.is_none() {
            self.mutex = open_mutex(&format!("{}.UserPlay", self.prefix));
        }
        if self.locked_event.is_none() {
            self.locked_event = open_event(SYNCHRONIZE, &format!("{}.ConsoleLocked", self.prefix));
        }
    }

    fn claim_user_play(&mut self, timeout_ms: u32) {
        if self.owned {
            return;
        }
        self.refresh_handles();
        self.request_yield_and_wait_idle(timeout_ms);
        let Some(mutex) = &self.mutex else {
            return;
        };
        // SAFETY: claimed on the relay thread; released via `release_user_play` or Exit.
        let rc = unsafe { WaitForSingleObject(mutex.as_raw_handle(), timeout_ms) };
        if rc == WAIT_OBJECT_0 || rc == WAIT_ABANDONED {
            self.owned = true;
        } else if rc == u32::MAX {
            let err = io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or_default() as u32;
            if err == ERROR_INVALID_HANDLE {
                self.mutex = None;
            }
        }
    }

    fn release_user_play(&mut self) {
        if self.owned
            && let Some(mutex) = &self.mutex
        {
            // SAFETY: acquired on this same relay thread.
            unsafe {
                ReleaseMutex(mutex.as_raw_handle());
            }
        }
        self.owned = false;
    }

    /// Ask an active sign-in service to detach before user gameplay opens
    /// `Output` and `PadRelay_SetReadLock`.
    pub(crate) fn prepare_play(&mut self) {
        self.refresh_handles();
        if !self.has_service() {
            self.on_console = true;
            return;
        }
        self.on_console = !switched_to_other_console_session();
        if self.on_console {
            self.claim_user_play(1500);
        }
    }

    pub(crate) fn release_play(&mut self) {
        self.release_user_play();
        // The next Play looks again, so a removed service is noticed.
        self.mutex = None;
        self.locked_event = None;
        self.clear_lock_mappers();
        self.was_locked = false;
    }

    pub(crate) fn clear_lock_mappers(&mut self) {
        self.lock_host.reset();
    }

    pub(crate) fn sync(&mut self, ms: u64, wants_ownership: bool) -> SessionRoute {
        self.sync_with(
            ms,
            wants_ownership,
            || !switched_to_other_console_session(),
            query_console_state,
        )
    }

    fn sync_with(
        &mut self,
        ms: u64,
        wants_ownership: bool,
        console_active: impl FnOnce() -> bool,
        console_state: impl FnOnce() -> ConsoleState,
    ) -> SessionRoute {
        if !wants_ownership {
            self.release_user_play();
            self.clear_lock_mappers();
            let exited_lock = std::mem::replace(&mut self.was_locked, false);
            self.initialized = false;
            return SessionRoute::Normal { exited_lock };
        }

        let due = !self.initialized || ms >= self.next_check_ms;
        let mut locked = self
            .locked_event
            .as_ref()
            .map(|h| unsafe { WaitForSingleObject(h.as_raw_handle(), 0) == WAIT_OBJECT_0 });

        if due {
            self.initialized = true;
            self.refresh_handles();
            let service_present = self.has_service();
            if service_present {
                self.on_console = console_active();
                if self.on_console {
                    locked = self.locked_event.as_ref().map(|h| unsafe {
                        WaitForSingleObject(h.as_raw_handle(), 0) == WAIT_OBJECT_0
                    });
                    if locked.is_none() {
                        locked = Some(console_state() == ConsoleState::SignInOrLocked);
                    }
                }
            } else {
                self.on_console = true;
                locked = Some(false);
            }
            let interval = if service_present && self.was_locked && self.locked_event.is_none() {
                50
            } else {
                200
            };
            self.next_check_ms = ms.saturating_add(interval);
        }

        if !self.has_service() {
            let exited_lock = std::mem::replace(&mut self.was_locked, false);
            self.clear_lock_mappers();
            return SessionRoute::Normal { exited_lock };
        }

        if !self.on_console {
            self.release_user_play();
            self.clear_lock_mappers();
            self.was_locked = false;
            return SessionRoute::DisconnectedFromConsole;
        }

        self.claim_user_play(1500);
        let is_locked = locked.unwrap_or(self.was_locked);
        if is_locked {
            let entered_lock = !self.was_locked;
            self.was_locked = true;
            if entered_lock {
                self.clear_lock_mappers();
            }
            SessionRoute::Locked { entered_lock }
        } else {
            let exited_lock = self.was_locked;
            self.was_locked = false;
            if exited_lock {
                self.clear_lock_mappers();
            }
            SessionRoute::Normal { exited_lock }
        }
    }

    pub(crate) fn has_service(&self) -> bool {
        self.mutex.is_some() || self.locked_event.is_some()
    }

    pub(crate) fn is_locked(&self) -> bool {
        self.was_locked
    }

    pub(crate) fn step_locked(
        &mut self,
        slot: usize,
        frame: Frame,
        ms: u64,
    ) -> Option<(u16, u16, u32)> {
        self.lock_host.step(slot, frame, ms)
    }

    pub(crate) fn disconnect_slot(&mut self, slot: usize, ms: u64) {
        if self.was_locked {
            self.lock_host.disconnect_slot(slot, ms);
        }
    }

    pub(crate) fn poll_locked_hid(&mut self, ms: u64) {
        self.lock_host.poll_hid(ms);
    }
}

impl Drop for UserHandoff {
    fn drop(&mut self) {
        self.release_user_play();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_sync_and_user_handoff_coordinate_yield_lock_and_abandonment() {
        let tag = format!(r"Local\PadRelay.Next.SignIn.Test.{}.1", std::process::id());
        let service = ServiceSync::create(&tag, false).expect("create local sync objects");
        assert!(!service.probe_user_playing());
        assert!(!service.take_yield_requested());

        service.set_idle(false);
        service.set_console_locked(true);

        // Separate thread exercises Yield + UserPlay wait without racing the
        // mutex owner thread check.
        let waiter_tag = tag.clone();
        let t = std::thread::spawn(move || {
            let mut handoff = UserHandoff::with_prefix(&waiter_tag);
            // Initially console locked while service owns lock event.
            let route = handoff.sync_with(10, true, || true, || ConsoleState::Unlocked);
            assert_eq!(route, SessionRoute::Locked { entered_lock: true });
            assert!(handoff.owned);
            // Leaving ownership releases UserPlay cleanly.
            let off = handoff.sync_with(20, false, || true, || ConsoleState::Unlocked);
            assert_eq!(off, SessionRoute::Normal { exited_lock: true });
            assert!(!handoff.owned);
        });
        // Give the child thread time to request Yield; fulfill Idle so Wait completes fast.
        for _ in 0..40 {
            if service.take_yield_requested() {
                service.set_idle(true);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        t.join().unwrap();
        assert!(!service.probe_user_playing());

        // Fast user switch away releases UserPlay; crashing while holding UserPlay recovers cleanly.
        let crash_tag = tag.clone();
        let crashed = std::thread::spawn(move || {
            let mut handoff = UserHandoff::with_prefix(&crash_tag);
            handoff.claim_user_play(500);
            assert!(handoff.owned);
            // Leak without calling Drop to simulate process termination mid-game.
            std::mem::forget(handoff);
        });
        crashed.join().unwrap();
        // Kernel delivers WAIT_ABANDONED to probe_user_playing, which releases and reports false.
        assert!(!service.probe_user_playing());
    }

    #[test]
    fn fast_user_switch_away_and_back_transitions_cleanly() {
        let tag = format!(r"Local\PadRelay.Next.SignIn.Test.{}.2", std::process::id());
        let service = ServiceSync::create(&tag, false).expect("create local sync");
        let probe =
            || std::thread::scope(|s| s.spawn(|| service.probe_user_playing()).join().unwrap());
        let mut handoff = UserHandoff::with_prefix(&tag);

        let r1 = handoff.sync_with(10, true, || true, || ConsoleState::Unlocked);
        assert_eq!(r1, SessionRoute::Normal { exited_lock: false });
        assert!(probe());

        // User switched away from physical console -> release UserPlay immediately.
        let r2 = handoff.sync_with(250, true, || false, || ConsoleState::SignInOrLocked);
        assert_eq!(r2, SessionRoute::DisconnectedFromConsole);
        assert!(!probe());

        // Returning to console while locked claims UserPlay and uses fixed sign-in controls.
        service.set_console_locked(true);
        let r3 = handoff.sync_with(500, true, || true, || ConsoleState::SignInOrLocked);
        assert_eq!(r3, SessionRoute::Locked { entered_lock: true });
        assert!(probe());

        // Unlock resumes normal user mapping after suppressed lock release.
        service.set_console_locked(false);
        let r4 = handoff.sync_with(510, true, || true, || ConsoleState::Unlocked);
        assert_eq!(r4, SessionRoute::Normal { exited_lock: true });
        handoff.release_play();
        assert!(!probe());
        assert!(!handoff.has_service());

        // A service that stops while Windows is locked must not leave the
        // next game on the fixed sign-in controls.
        service.set_console_locked(true);
        let r5 = handoff.sync_with(900, true, || true, || ConsoleState::SignInOrLocked);
        assert_eq!(r5, SessionRoute::Locked { entered_lock: true });
        drop(service);
        let r6 = handoff.sync_with(910, true, || true, || ConsoleState::Unlocked);
        assert_eq!(r6, SessionRoute::Normal { exited_lock: true });
        handoff.release_play();
        assert!(!handoff.has_service());
        handoff.prepare_play();
        assert!(!handoff.has_service());
    }

    #[test]
    fn handoff_without_service_is_a_noop_even_if_console_queries_differ() {
        let tag = format!(r"Local\PadRelay.Next.SignIn.Absent.{}", std::process::id());
        let mut handoff = UserHandoff::with_prefix(tag);
        assert_eq!(
            handoff.sync_with(10, true, || false, || ConsoleState::SignInOrLocked),
            SessionRoute::Normal { exited_lock: false }
        );
    }

    #[test]
    fn sddl_descriptors_grant_interactive_user_expected_access() {
        let tag = format!(r"Local\PadRelay.Next.SignIn.Test.{}.3", std::process::id());
        let service = ServiceSync::create(&tag, true).expect("create service SDDL sync objects");
        let yield_ev = open_event(EVENT_MODIFY_STATE, &format!("{tag}.Yield")).unwrap();
        let idle_ev = open_event(SYNCHRONIZE, &format!("{tag}.Idle")).unwrap();
        // Interactive user must NOT be allowed to mutate Idle or ConsoleLocked.
        assert!(open_event(EVENT_MODIFY_STATE, &format!("{tag}.Idle")).is_none());
        assert!(open_event(EVENT_MODIFY_STATE, &format!("{tag}.ConsoleLocked")).is_none());
        // Interactive user CAN signal Yield and wait on Idle and UserPlay.
        unsafe {
            assert_ne!(SetEvent(yield_ev.as_raw_handle()), 0);
            assert_eq!(
                WaitForSingleObject(idle_ev.as_raw_handle(), 0),
                WAIT_OBJECT_0
            );
        }
        assert!(service.take_yield_requested());
        let (tx, rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker_tag = tag.clone();
        let handle = std::thread::spawn(move || {
            let mut handoff = UserHandoff::with_prefix(&worker_tag);
            handoff.claim_user_play(100);
            assert!(handoff.owned);
            tx.send(()).unwrap();
            done_rx.recv().unwrap();
            handoff.release_play();
        });
        rx.recv().unwrap();
        assert!(service.probe_user_playing());
        done_tx.send(()).unwrap();
        handle.join().unwrap();
        assert!(!service.probe_user_playing());
    }
}
