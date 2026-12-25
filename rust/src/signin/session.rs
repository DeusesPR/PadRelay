//! Console session and lock-state inspection via Win32 WTS APIs.
use super::ConsoleState;
use std::{ffi::c_void, mem, ptr};

const WTS_CURRENT_SERVER_HANDLE: *mut c_void = ptr::null_mut();
const WTS_SESSION_INFO_EX: u32 = 25;
const WTS_ACTIVE: i32 = 0;
const WTS_SESSIONSTATE_LOCK: i32 = 0;
#[cfg(any(feature = "editor", test))]
const WTS_SESSIONSTATE_UNLOCK: i32 = 1;
const NO_SESSION: u32 = 0xFFFF_FFFF;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn WTSGetActiveConsoleSessionId() -> u32;
    fn GetCurrentProcessId() -> u32;
    fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> i32;
}

#[link(name = "wtsapi32")]
unsafe extern "system" {
    fn WTSQuerySessionInformationW(
        server: *mut c_void,
        session_id: u32,
        info_class: u32,
        buffer: *mut *mut c_void,
        bytes_returned: *mut u32,
    ) -> i32;
    fn WTSFreeMemory(memory: *mut c_void);
}

#[repr(C)]
struct WtsInfoExLevel1W {
    session_id: u32,
    session_state: i32,
    session_flags: i32,
    win_station_name: [u16; 33],
    user_name: [u16; 21],
    domain_name: [u16; 18],
    logon_time: i64,
    connect_time: i64,
    disconnect_time: i64,
    last_input_time: i64,
    current_time: i64,
    incoming_bytes: u32,
    outgoing_bytes: u32,
    incoming_frames: u32,
    outgoing_frames: u32,
    incoming_compressed_bytes: u32,
    outgoing_compressed_bytes: u32,
}

#[repr(C)]
struct WtsInfoExW {
    level: u32,
    data: WtsInfoExLevel1W,
}

const _: () = assert!(mem::offset_of!(WtsInfoExW, data) == 8);

struct WtsMemory(*mut c_void);
impl Drop for WtsMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: pointer was returned by WTSQuerySessionInformationW.
            unsafe { WTSFreeMemory(self.0) };
        }
    }
}

/// Pure classification of raw `WTSINFOEX_LEVEL1_W` fields into console state.
pub fn classify_wts_session(
    session_state: i32,
    session_flags: i32,
    has_user: bool,
) -> ConsoleState {
    if !has_user || session_flags == WTS_SESSIONSTATE_LOCK || session_state != WTS_ACTIVE {
        ConsoleState::SignInOrLocked
    } else {
        ConsoleState::Unlocked
    }
}

fn query_session_ex(session_id: u32) -> Option<(ConsoleState, i32)> {
    let mut ptr_buf: *mut c_void = ptr::null_mut();
    let mut bytes: u32 = 0;
    // SAFETY: out parameters are valid and freed by WtsMemory guard.
    let ok = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            session_id,
            WTS_SESSION_INFO_EX,
            &mut ptr_buf,
            &mut bytes,
        )
    };
    let _guard = WtsMemory(ptr_buf);
    if ok == 0 || ptr_buf.is_null() || (bytes as usize) < mem::size_of::<WtsInfoExW>() {
        return None;
    }
    // SAFETY: buffer length and alignment verified; Level 1 checked before reading fields.
    let info = unsafe { &*(ptr_buf.cast::<WtsInfoExW>()) };
    if info.level != 1 {
        return None;
    }
    let has_user = info.data.user_name[0] != 0;
    let flags = info.data.session_flags;
    Some((
        classify_wts_session(info.data.session_state, flags, has_user),
        flags,
    ))
}

/// Inspect the current physical console session without mutating any state.
pub fn query_console_state() -> ConsoleState {
    // SAFETY: takes no pointers.
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    if session == NO_SESSION {
        return ConsoleState::NoConsole;
    }
    query_session_ex(session).map_or(ConsoleState::SignInOrLocked, |(state, _)| state)
}

pub fn current_session_id() -> Option<u32> {
    process_session_id(unsafe { GetCurrentProcessId() })
}

pub(crate) fn process_session_id(pid: u32) -> Option<u32> {
    let mut id: u32 = 0;
    // SAFETY: writes a single DWORD for the supplied PID.
    let ok = unsafe { ProcessIdToSessionId(pid, &mut id) };
    (ok != 0).then_some(id)
}

#[cfg(feature = "editor")]
pub(crate) fn owns_unlocked_console() -> bool {
    let Some(session) = current_session_id() else {
        return false;
    };
    session != 0
        && session == unsafe { WTSGetActiveConsoleSessionId() }
        // Unknown flags must neither start an app nor change the service's input routing.
        && query_session_ex(session) == Some((ConsoleState::Unlocked, WTS_SESSIONSTATE_UNLOCK))
}

/// True only when another active Windows user owns the physical console.
/// `NO_SESSION` during display/HDMI sleep is not treated as a user switch.
pub fn switched_to_other_console_session() -> bool {
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    console != NO_SESSION && current_session_id().is_some_and(|me| me != console)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_classification_handles_prelogin_lock_and_unlock() {
        assert_eq!(
            classify_wts_session(WTS_ACTIVE, -1, true),
            ConsoleState::Unlocked
        );
        assert_eq!(
            classify_wts_session(WTS_ACTIVE, WTS_SESSIONSTATE_UNLOCK, false),
            ConsoleState::SignInOrLocked
        );
        assert_eq!(
            classify_wts_session(WTS_ACTIVE, WTS_SESSIONSTATE_LOCK, true),
            ConsoleState::SignInOrLocked
        );
        assert_eq!(
            classify_wts_session(1, WTS_SESSIONSTATE_UNLOCK, true),
            ConsoleState::SignInOrLocked
        );
        assert_eq!(
            classify_wts_session(WTS_ACTIVE, WTS_SESSIONSTATE_UNLOCK, true),
            ConsoleState::Unlocked
        );
    }

    #[test]
    fn current_session_query_matches_win32_abi() {
        let sid = current_session_id().expect("current PID session ID");
        assert!(query_session_ex(sid).is_some());
    }
}
