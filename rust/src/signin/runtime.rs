//! Hardened Session 0 service runtime for pre-login and lock-screen Xbox 360
//! passthrough using strictly stock `Layout::default()`.
use super::pad::{SignInHost, SignInPad};
use super::session::query_console_state;
use super::sync::{self, ServiceSync};
use super::{ConsoleState, SERVICE_NAME, should_relay_at_signin};
use crate::{
    input::{Frame, Input, Source},
    relay::SLOTS,
    windows_output::{Output, RelaySession},
};
use std::{
    ffi::c_void,
    fs, io,
    os::windows::{
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    path::{Path, PathBuf},
    ptr,
    sync::OnceLock,
    time::{Duration, Instant},
};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

const SERVICE_WIN32_OWN_PROCESS: u32 = 0x0000_0010;
const SERVICE_STOPPED: u32 = 0x0000_0001;
const SERVICE_START_PENDING: u32 = 0x0000_0002;
const SERVICE_STOP_PENDING: u32 = 0x0000_0003;
const SERVICE_RUNNING: u32 = 0x0000_0004;

const SERVICE_CONTROL_STOP: u32 = 0x0000_0001;
const SERVICE_CONTROL_INTERROGATE: u32 = 0x0000_0004;
const SERVICE_CONTROL_SHUTDOWN: u32 = 0x0000_0005;
const SERVICE_CONTROL_SESSIONCHANGE: u32 = 0x0000_000E;

const SERVICE_ACCEPT_STOP: u32 = 0x0000_0001;
const SERVICE_ACCEPT_SHUTDOWN: u32 = 0x0000_0004;
const SERVICE_ACCEPT_SESSIONCHANGE: u32 = 0x0000_0080;

const NO_ERROR: u32 = 0;
const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;
const INFINITE: u32 = 0xFFFF_FFFF;

type ServiceMainFn = unsafe extern "system" fn(u32, *mut *mut u16);
type HandlerExFn = unsafe extern "system" fn(u32, u32, *mut c_void, *mut c_void) -> u32;

#[repr(C)]
struct ServiceTableEntryW {
    service_name: *mut u16,
    service_proc: Option<ServiceMainFn>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ServiceStatus {
    service_type: u32,
    current_state: u32,
    controls_accepted: u32,
    win32_exit_code: u32,
    service_specific_exit_code: u32,
    check_point: u32,
    wait_hint: u32,
}

#[repr(C)]
pub(crate) struct Guid {
    pub(crate) data1: u32,
    pub(crate) data2: u16,
    pub(crate) data3: u16,
    pub(crate) data4: [u8; 8],
}

// {905e63b6-c1bf-494e-b29c-65b732d3d21a}
pub(crate) const FOLDERID_PROGRAM_FILES: Guid = Guid {
    data1: 0x905e63b6,
    data2: 0xc1bf,
    data3: 0x494e,
    data4: [0xb2, 0x9c, 0x65, 0xb7, 0x32, 0xd3, 0xd2, 0x1a],
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetDefaultDllDirectories(flags: u32) -> i32;
    fn CreateEventW(attrs: *const c_void, manual: i32, initial: i32, name: *const u16)
    -> RawHandle;
    fn SetEvent(handle: RawHandle) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const RawHandle, wait_all: i32, ms: u32)
    -> u32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn StartServiceCtrlDispatcherW(table: *const ServiceTableEntryW) -> i32;
    fn RegisterServiceCtrlHandlerExW(
        service_name: *const u16,
        handler_proc: HandlerExFn,
        context: *mut c_void,
    ) -> *mut c_void;
    fn SetServiceStatus(handle: *mut c_void, status: *const ServiceStatus) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetKnownFolderPath(
        rfid: *const Guid,
        flags: u32,
        token: *mut c_void,
        path: *mut *mut u16,
    ) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(pv: *mut c_void);
}

pub(crate) fn trusted_service_dir() -> Result<PathBuf, String> {
    let mut raw: *mut u16 = ptr::null_mut();
    // SAFETY: out pointer allocated by Shell and released immediately with CoTaskMemFree.
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_PROGRAM_FILES, 0, ptr::null_mut(), &mut raw) };
    if hr < 0 || raw.is_null() {
        return Err("Could not locate Program Files folder.".into());
    }
    let path_str = unsafe {
        let mut len = 0usize;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(raw, len));
        CoTaskMemFree(raw.cast());
        s
    };
    Ok(PathBuf::from(path_str)
        .join("PadRelay-Next")
        .join("service"))
}

pub(crate) fn has_reparse_point(path: &Path) -> io::Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    Ok(meta.file_type().is_symlink()
        || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
}

pub(crate) fn verify_regular_non_reparse_file(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| format!("Required file is missing: {}", path.display()))?;
    if meta.file_type().is_symlink()
        || !meta.file_type().is_file()
        || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return Err(format!("Untrusted file or link at {}", path.display()));
    }
    Ok(())
}

pub(crate) fn verify_trusted_location(exe: &Path, service_dir: &Path) -> Result<PathBuf, String> {
    let parent = exe
        .parent()
        .ok_or_else(|| "Could not determine service directory.".to_string())?;
    let expected_name = "PadRelay-Next-CLI.exe";
    if !exe
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(expected_name))
    {
        return Err("Sign-in service must run from PadRelay-Next-CLI.exe.".into());
    }
    let root_dir = service_dir
        .parent()
        .ok_or_else(|| "Invalid trusted service path.".to_string())?;
    for dir in [root_dir, service_dir] {
        if has_reparse_point(dir).unwrap_or(true) {
            return Err("Refusing to run from a symbolic link or junction.".into());
        }
    }
    let canon_parent = fs::canonicalize(parent).map_err(|e| e.to_string())?;
    let canon_trusted = fs::canonicalize(service_dir).map_err(|e| e.to_string())?;
    if canon_parent != canon_trusted {
        return Err("Sign-in service must run from Program Files.".into());
    }
    verify_regular_non_reparse_file(exe)?;
    let sdl = canon_trusted.join("SDL3.dll");
    verify_regular_non_reparse_file(&sdl)?;
    Ok(sdl)
}

fn sanitize_environment() {
    let remove: Vec<_> = std::env::vars_os()
        .filter_map(|(k, _)| {
            let name = k.to_string_lossy().to_ascii_uppercase();
            if name == "PADRELAY_NEXT_ROOT" || name == "SDL_DYNAMIC_API" || name.starts_with("SDL_")
            {
                Some(k)
            } else {
                None
            }
        })
        .collect();
    for key in remove {
        // SAFETY: invoked at process startup on single thread before SCM/SDL init.
        unsafe { std::env::remove_var(&key) };
    }
}

struct ActiveRelay {
    pads: [Option<Output>; SLOTS],
    host: SignInHost,
    backoff_until: [u64; SLOTS],
    ids: [Option<u32>; SLOTS],
    latest_ms: [u64; SLOTS],
    input: Input,
    _relay_session: RelaySession,
}

impl ActiveRelay {
    fn open(sdl_dll: &Path) -> Result<Self, String> {
        let input = Input::open_idle(sdl_dll, Source::Direct, SLOTS)?;
        Ok(Self {
            pads: Default::default(),
            host: SignInHost::default(),
            backoff_until: [0; SLOTS],
            ids: [None; SLOTS],
            latest_ms: [0; SLOTS],
            input,
            _relay_session: RelaySession,
        })
    }

    fn poll_once(&mut self) -> Result<bool, String> {
        let ms = self.input.ticks_ns() / 1_000_000;
        let mut latest = self.latest_ms;
        let mut edges: Vec<(usize, Frame, u64)> = Vec::with_capacity(16);
        let frames =
            self.input
                .poll_timed_edges([SignInPad::sampling(); SLOTS], |slot, frame, stamp_ns| {
                    latest[slot] = crate::relay::edge_ms(stamp_ns, latest[slot], ms);
                    edges.push((slot, frame, latest[slot]));
                });
        let ids: [Option<u32>; SLOTS] = std::array::from_fn(|i| self.input.slot_id(i));
        for slot in 0..SLOTS {
            if ids[slot] != self.ids[slot] || frames[slot].is_none() {
                self.pads[slot] = None;
                self.host.disconnect_slot(slot, ms);
                self.backoff_until[slot] = 0;
                self.latest_ms[slot] = ms;
            }
        }
        self.ids = ids;
        if ids.iter().all(Option::is_none) {
            self.host.drop_hid_preserving_backoff();
        }

        for (slot, edge, edge_ms) in edges {
            if ids[slot].is_some() {
                self.step_slot(slot, edge, edge_ms, true);
            }
        }
        for (slot, frame) in frames.into_iter().enumerate() {
            let Some(f) = frame else {
                continue;
            };
            self.latest_ms[slot] = ms;
            self.step_slot(slot, f, ms, false);
            if let Some((low, high)) = self.pads[slot].as_mut().and_then(Output::feedback)
                && !self.host.is_pin_mode(slot)
            {
                self.input.rumble(slot, low, high, 250);
            }
        }
        self.host.poll_hid(ms);
        Ok(ids.iter().any(Option::is_some))
    }

    fn step_slot(&mut self, slot: usize, frame: Frame, ms: u64, edge_only: bool) {
        let (buttons, axes, rumble) = self.host.step(slot, frame, ms);
        if let Some((low, high, dur)) = rumble {
            self.input.rumble(slot, low, high, dur);
        }
        if self.pads[slot].is_none() {
            if edge_only || ms < self.backoff_until[slot] {
                return;
            }
            match Output::new(slot) {
                Ok(pad) => self.pads[slot] = Some(pad),
                Err(_) => {
                    self.backoff_until[slot] = ms.saturating_add(2000);
                    return;
                }
            }
        }
        if let Some(pad) = self.pads[slot].as_mut()
            && pad.submit(buttons, axes).is_err()
        {
            self.pads[slot] = None;
            self.backoff_until[slot] = ms.saturating_add(2000);
        }
    }
}

impl Drop for ActiveRelay {
    fn drop(&mut self) {
        self.host.reset();
        for slot in 0..SLOTS {
            if let Some(mut pad) = self.pads[slot].take() {
                let _ = pad.submit(0, [0; 6]);
            }
            self.input.rumble(slot, 0, 0, 0);
        }
    }
}

fn wait_events(stop: RawHandle, session: RawHandle, yield_ev: RawHandle, ms: u32) -> (bool, bool) {
    let handles = [stop, session, yield_ev];
    // SAFETY: all 3 handles are valid OS event objects for the duration of the call.
    let rc = unsafe { WaitForMultipleObjects(3, handles.as_ptr(), 0, ms) };
    if rc == WAIT_OBJECT_0 {
        (true, false)
    } else if rc == WAIT_OBJECT_0 + 2 {
        (false, true)
    } else if rc == WAIT_OBJECT_0 + 1 {
        (false, false)
    } else {
        // WAIT_TIMEOUT or transient error
        let _ = WAIT_TIMEOUT;
        (false, false)
    }
}

pub(crate) fn run_service_loop(
    sync: &ServiceSync,
    stop_event: &OwnedHandle,
    session_event: &OwnedHandle,
    mut console_fn: impl FnMut() -> ConsoleState,
    sdl_dll: &Path,
) -> Result<(), String> {
    let mut active: Option<ActiveRelay> = None;
    let mut yield_until: Option<Instant> = None;
    let mut was_unlocked = false;

    loop {
        if sync.take_yield_requested() {
            yield_until = Some(Instant::now() + Duration::from_millis(2500));
        }
        let console = console_fn();
        if console == ConsoleState::Unlocked {
            was_unlocked = true;
        } else if console == ConsoleState::SignInOrLocked && was_unlocked {
            // A fresh Win+L or logoff cancels an old unlock yield window.
            was_unlocked = false;
            yield_until = None;
        }

        if let Some(until) = yield_until
            && Instant::now() >= until
        {
            yield_until = None;
        }

        let user_playing = sync.probe_user_playing();
        let locked = console == ConsoleState::SignInOrLocked;
        sync.set_console_locked(locked);

        let should_relay = should_relay_at_signin(console, user_playing, yield_until.is_some());
        if !should_relay {
            active = None;
            sync.set_idle(true);
            let wait_ms = yield_until
                .and_then(|u| u.checked_duration_since(Instant::now()))
                .map_or(INFINITE, |d| (d.as_millis() as u32).clamp(10, 2500));
            let (stop, yielded) = wait_events(
                stop_event.as_raw_handle(),
                session_event.as_raw_handle(),
                sync.yield_handle(),
                wait_ms,
            );
            if stop {
                return Ok(());
            }
            if yielded {
                yield_until = Some(Instant::now() + Duration::from_millis(2500));
            }
            continue;
        }

        sync.set_idle(false);
        if active.is_none() {
            match ActiveRelay::open(sdl_dll) {
                Ok(relay) => active = Some(relay),
                Err(_) => {
                    let (stop, yielded) = wait_events(
                        stop_event.as_raw_handle(),
                        session_event.as_raw_handle(),
                        sync.yield_handle(),
                        1000,
                    );
                    if stop {
                        return Ok(());
                    }
                    if yielded {
                        yield_until = Some(Instant::now() + Duration::from_millis(2500));
                    }
                    continue;
                }
            }
        }

        let has_pad = match active.as_mut().unwrap().poll_once() {
            Ok(connected) => connected,
            Err(_) => {
                active = None;
                false
            }
        };

        let wait_ms = if has_pad { 1 } else { 40 };
        let (stop, yielded) = wait_events(
            stop_event.as_raw_handle(),
            session_event.as_raw_handle(),
            sync.yield_handle(),
            wait_ms,
        );
        if stop {
            return Ok(());
        }
        if yielded {
            yield_until = Some(Instant::now() + Duration::from_millis(2500));
        }
    }
}

struct ScmState {
    status_handle: usize,
    stop_event: OwnedHandle,
    session_event: OwnedHandle,
}

static SCM: OnceLock<ScmState> = OnceLock::new();

fn report_status(state: u32, exit_code: u32, wait_hint: u32) {
    let Some(scm) = SCM.get() else {
        return;
    };
    let accepted = if matches!(state, SERVICE_START_PENDING | SERVICE_STOP_PENDING) {
        0
    } else {
        SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
    };
    let status = ServiceStatus {
        service_type: SERVICE_WIN32_OWN_PROCESS,
        current_state: state,
        controls_accepted: accepted,
        win32_exit_code: exit_code,
        service_specific_exit_code: 0,
        check_point: u32::from(matches!(
            state,
            SERVICE_START_PENDING | SERVICE_STOP_PENDING
        )),
        wait_hint,
    };
    // SAFETY: registered service status handle valid for SCM lifetime.
    unsafe {
        SetServiceStatus(scm.status_handle as *mut c_void, &status);
    }
}

unsafe extern "system" fn service_ctrl_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            report_status(SERVICE_STOP_PENDING, NO_ERROR, 3000);
            if let Some(scm) = SCM.get() {
                unsafe {
                    SetEvent(scm.stop_event.as_raw_handle());
                }
            }
            NO_ERROR
        }
        SERVICE_CONTROL_SESSIONCHANGE => {
            if let Some(scm) = SCM.get() {
                unsafe {
                    SetEvent(scm.session_event.as_raw_handle());
                }
            }
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let wide_name: Vec<u16> = SERVICE_NAME.encode_utf16().chain([0]).collect();
    // SAFETY: callback matches LPHANDLER_FUNCTION_EX signature.
    let status_handle = unsafe {
        RegisterServiceCtrlHandlerExW(wide_name.as_ptr(), service_ctrl_handler, ptr::null_mut())
    };
    if status_handle.is_null() {
        return;
    }

    let Ok(stop_raw) = create_anon_event(true) else {
        return;
    };
    let Ok(session_raw) = create_anon_event(false) else {
        return;
    };
    let _ = SCM.set(ScmState {
        status_handle: status_handle as usize,
        stop_event: stop_raw,
        session_event: session_raw,
    });

    report_status(SERVICE_START_PENDING, NO_ERROR, 3000);

    let exit_code = match (|| -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let trusted = trusted_service_dir()?;
        let sdl_dll = verify_trusted_location(&exe, &trusted)?;
        let sync = ServiceSync::create(sync::prefix(), true).map_err(|e| e.to_string())?;
        report_status(SERVICE_RUNNING, NO_ERROR, 0);
        let scm = SCM.get().ok_or_else(|| "Missing SCM state.".to_string())?;
        run_service_loop(
            &sync,
            &scm.stop_event,
            &scm.session_event,
            query_console_state,
            &sdl_dll,
        )
    })() {
        Ok(()) => 0,
        Err(_) => 1,
    };

    report_status(SERVICE_STOPPED, exit_code, 0);
}

fn create_anon_event(manual: bool) -> io::Result<OwnedHandle> {
    // SAFETY: anonymous auto/manual event.
    let h = unsafe { CreateEventW(ptr::null(), i32::from(manual), 0, ptr::null()) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

pub(crate) fn serve_scm() -> i32 {
    // Lock down DLL search path and clear external hooks before any DLL loads.
    // SAFETY: Win32 process-wide hardening before threads exist.
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    sanitize_environment();

    let Ok(exe) = std::env::current_exe() else {
        return 1;
    };
    let Ok(trusted) = trusted_service_dir() else {
        return 1;
    };
    if verify_trusted_location(&exe, &trusted).is_err() {
        eprintln!("PadRelay sign-in service must run from its trusted Program Files install.");
        return 1;
    }

    let mut name: Vec<u16> = SERVICE_NAME.encode_utf16().chain([0]).collect();
    let table = [
        ServiceTableEntryW {
            service_name: name.as_mut_ptr(),
            service_proc: Some(service_main),
        },
        ServiceTableEntryW {
            service_name: ptr::null_mut(),
            service_proc: None,
        },
    ];
    // SAFETY: table ends with NULL entry per Win32 StartServiceCtrlDispatcherW contract.
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        eprintln!("PadRelay sign-in service is started automatically by Windows.");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_verification_rejects_user_writable_and_wrong_executable_paths() {
        let temp = tempfile::tempdir().unwrap();
        let trusted = temp.path().join("PadRelay-Next").join("service");
        let untrusted = temp.path().join("LocalAppData");
        fs::create_dir_all(&trusted).unwrap();
        fs::create_dir_all(&untrusted).unwrap();

        let cli = trusted.join("PadRelay-Next-CLI.exe");
        let sdl = trusted.join("SDL3.dll");
        fs::write(&cli, b"MZfake").unwrap();
        fs::write(&sdl, b"MZfake").unwrap();
        assert_eq!(
            verify_trusted_location(&cli, &trusted).unwrap(),
            fs::canonicalize(&sdl).unwrap()
        );

        let wrong_name = trusted.join("other.exe");
        fs::write(&wrong_name, b"MZfake").unwrap();
        assert!(verify_trusted_location(&wrong_name, &trusted).is_err());

        let local_cli = untrusted.join("PadRelay-Next-CLI.exe");
        fs::write(&local_cli, b"MZfake").unwrap();
        assert!(verify_trusted_location(&local_cli, &trusted).is_err());

        fs::remove_file(&sdl).unwrap();
        assert!(verify_trusted_location(&cli, &trusted).is_err());
    }
}
