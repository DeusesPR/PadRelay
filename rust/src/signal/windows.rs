//! Overlapped read of one Windows HID status collection.
//!
//! The worker blocks in `WaitForMultipleObjects`. Drop signals the stop event
//! and cancels the pending read, then joins. The caller never blocks in
//! `ReadFile`.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use super::{REPORT_BUFFER, ReportWait, STATUS_WAIT, State};

const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const ERROR_IO_PENDING: u32 = 997;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: *mut core::ffi::c_void,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Overlapped>() == 32);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(std::mem::size_of::<Overlapped>() == 20);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const core::ffi::c_void,
        disposition: u32,
        flags: u32,
        template: *mut core::ffi::c_void,
    ) -> *mut core::ffi::c_void;
    fn CreateEventW(
        security: *const core::ffi::c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> *mut core::ffi::c_void;
    fn SetEvent(event: *mut core::ffi::c_void) -> i32;
    fn ResetEvent(event: *mut core::ffi::c_void) -> i32;
    fn ReadFile(
        handle: *mut core::ffi::c_void,
        buffer: *mut u8,
        length: u32,
        read: *mut u32,
        overlapped: *mut Overlapped,
    ) -> i32;
    fn GetOverlappedResult(
        handle: *mut core::ffi::c_void,
        overlapped: *mut Overlapped,
        transferred: *mut u32,
        wait: i32,
    ) -> i32;
    fn CancelIoEx(handle: *mut core::ffi::c_void, overlapped: *const core::ffi::c_void) -> i32;
    fn WaitForMultipleObjects(
        count: u32,
        handles: *const *mut core::ffi::c_void,
        wait_all: i32,
        millis: u32,
    ) -> u32;
    fn GetLastError() -> u32;
}

pub(crate) fn spawn(path: &str, product: u16) -> Option<super::Monitor> {
    if !super::windows_status_path(path, product) {
        return None;
    }
    let state = Arc::new(State::default());
    let stop = create_event()?;
    let stop_bits = stop.as_raw_handle() as usize;
    let path = path.to_owned();
    let worker_state = Arc::clone(&state);
    let thread = thread::Builder::new()
        .name("sisr-puck-rssi".to_owned())
        .spawn(move || {
            let Some(device) = open_read(&path) else {
                return;
            };
            run_device(device, stop_bits, worker_state, STATUS_WAIT);
        })
        .ok()?;
    Some(super::Monitor {
        state,
        thread: Mutex::new(Some(thread)),
        stop_event: stop,
    })
}

pub(crate) fn wake_reader(stop: &OwnedHandle, state: &State) {
    // SAFETY: `stop` is an event handle owned by the monitor and still open
    // because the worker is joined before that handle is dropped.
    let _ = unsafe { SetEvent(stop.as_raw_handle()) };
    cancel_device(state);
}

fn cancel_device(state: &State) {
    let slot = lock_device(state);
    let Some(handle) = slot.as_ref() else {
        return;
    };
    // SAFETY: the worker closes this handle only while holding the same mutex,
    // and only after its wait returns. Cancel does not close the handle.
    unsafe {
        CancelIoEx(handle.as_raw_handle(), ptr::null());
    }
}

fn run_device(device: OwnedHandle, stop_bits: usize, state: Arc<State>, budget: Duration) {
    let device_bits = device.as_raw_handle() as usize;
    *lock_device(&state) = Some(device);
    let Some(ready) = create_event() else {
        *lock_device(&state) = None;
        return;
    };
    let ready_bits = ready.as_raw_handle() as usize;
    super::reader_loop(&state, || {
        wait_status(stop_bits, ready_bits, device_bits, &state, budget)
    });
    drop(ready);
    *lock_device(&state) = None;
}

fn wait_status(
    stop_bits: usize,
    ready_bits: usize,
    device_bits: usize,
    state: &State,
    budget: Duration,
) -> ReportWait {
    let deadline = Instant::now() + budget;
    let stop = stop_bits as RawHandle;
    let ready = ready_bits as RawHandle;
    let device = device_bits as RawHandle;
    loop {
        if state.stop.load(std::sync::atomic::Ordering::Acquire) {
            return ReportWait::Stop;
        }
        let Some(millis) = super::remaining_ms(deadline) else {
            return ReportWait::Timeout;
        };
        let mut buf = [0u8; REPORT_BUFFER];
        match read_one(device, stop, ready, millis, &mut buf) {
            Io::Stop => return ReportWait::Stop,
            Io::Timeout => return ReportWait::Timeout,
            Io::Data(len) => {
                if let Some(frame) = super::status_frame(&buf[..len]) {
                    return ReportWait::Status(frame);
                }
            }
        }
    }
}

enum Io {
    Data(usize),
    Timeout,
    Stop,
}

fn read_one(
    device: RawHandle,
    stop: RawHandle,
    ready: RawHandle,
    millis: u32,
    buf: &mut [u8],
) -> Io {
    // SAFETY: `ready` is the manual-reset event owned by this worker.
    if unsafe { ResetEvent(ready) } == 0 {
        return Io::Stop;
    }
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        event: ready,
    };
    let mut count = 0u32;
    // SAFETY: `device` is the read-only handle stored in the worker slot.
    // `buf` and `overlapped` live until any pending read is reaped below.
    let started = unsafe {
        ReadFile(
            device,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut count,
            &mut overlapped,
        )
    };
    if started == 0 {
        // SAFETY: ReadFile just failed, so this is its error code.
        let err = unsafe { GetLastError() };
        if err != ERROR_IO_PENDING {
            return Io::Stop;
        }
        let handles = [stop, ready];
        // SAFETY: both handles stay open for this wait. Index 0 is the stop
        // event so cancellation wins when both are signaled.
        let result = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, millis) };
        if result != WAIT_OBJECT_0 + 1 {
            cancel_and_reap(device, &mut overlapped);
            return if result == WAIT_TIMEOUT {
                Io::Timeout
            } else {
                Io::Stop
            };
        }
        // SAFETY: the ready event completed this overlapped read.
        let ok = unsafe { GetOverlappedResult(device, &mut overlapped, &mut count, 0) };
        if ok == 0 {
            return Io::Stop;
        }
    }
    if count == 0 {
        return Io::Stop;
    }
    Io::Data(usize::try_from(count).unwrap_or(0).min(buf.len()))
}

fn cancel_and_reap(device: RawHandle, overlapped: &mut Overlapped) {
    let mut count = 0u32;
    // SAFETY: `overlapped` is the operation started on `device`. Waiting for
    // the result lets this stack value die only after the kernel finishes.
    unsafe {
        CancelIoEx(device, std::ptr::from_ref(overlapped).cast());
        GetOverlappedResult(device, overlapped, &mut count, 1);
    }
}

fn open_read(path: &str) -> Option<OwnedHandle> {
    if path.as_bytes().contains(&0) {
        return None;
    }
    let wide: Vec<u16> = OsStr::new(path).encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated. Read-only share mode does not write.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            ptr::null_mut(),
        )
    };
    if handle.is_null() || handle as isize == -1 {
        return None;
    }
    // SAFETY: CreateFileW returned an owned handle.
    Some(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn create_event() -> Option<OwnedHandle> {
    // SAFETY: manual-reset, initially nonsignaled, unnamed event.
    let handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: CreateEventW returned an owned handle.
    Some(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn lock_device(state: &State) -> MutexGuard<'_, Option<OwnedHandle>> {
    state
        .device
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

#[cfg(test)]
pub(crate) fn attach_handle(device: OwnedHandle, budget: Duration) -> Option<super::Monitor> {
    let state = Arc::new(State::default());
    let stop = create_event()?;
    let stop_bits = stop.as_raw_handle() as usize;
    let worker_state = Arc::clone(&state);
    let thread = thread::Builder::new()
        .name("sisr-puck-rssi".to_owned())
        .spawn(move || run_device(device, stop_bits, worker_state, budget))
        .ok()?;
    Some(super::Monitor {
        state,
        thread: Mutex::new(Some(thread)),
        stop_event: stop,
    })
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::super::Reading;
    use super::{FILE_FLAG_OVERLAPPED, OPEN_EXISTING, STATUS_WAIT, attach_handle};

    const PIPE_ACCESS_INBOUND: u32 = 0x0000_0001;
    const PIPE_TYPE_MESSAGE: u32 = 0x0000_0004;
    const PIPE_READMODE_MESSAGE: u32 = 0x0000_0002;
    const ERROR_PIPE_CONNECTED: u32 = 535;
    const GENERIC_WRITE: u32 = 0x4000_0000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buffer: u32,
            in_buffer: u32,
            default_timeout: u32,
            security: *const core::ffi::c_void,
        ) -> *mut core::ffi::c_void;
        fn ConnectNamedPipe(
            handle: *mut core::ffi::c_void,
            overlapped: *mut core::ffi::c_void,
        ) -> i32;
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const core::ffi::c_void,
            disposition: u32,
            flags: u32,
            template: *mut core::ffi::c_void,
        ) -> *mut core::ffi::c_void;
        fn WriteFile(
            handle: *mut core::ffi::c_void,
            buffer: *const u8,
            length: u32,
            written: *mut u32,
            overlapped: *mut core::ffi::c_void,
        ) -> i32;
        fn GetLastError() -> u32;
    }

    fn pipe_pair() -> (OwnedHandle, OwnedHandle) {
        static SEQ: AtomicU32 = AtomicU32::new(1);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!(r"\\.\pipe\sisr-puck-rssi-{}-{}", std::process::id(), seq);
        let wide: Vec<u16> = OsStr::new(&name).encode_wide().chain(Some(0)).collect();
        // SAFETY: unnamed security, message-mode inbound pipe for this test.
        let server = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE,
                1,
                4096,
                4096,
                0,
                ptr::null(),
            )
        };
        assert!(
            !server.is_null() && server as isize != -1,
            "pipe create {}",
            unsafe { GetLastError() }
        );
        // SAFETY: the pipe name is the one just created.
        let client = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        assert!(
            !client.is_null() && client as isize != -1,
            "pipe client {}",
            unsafe { GetLastError() }
        );
        // SAFETY: the client is already connected. A null overlapped is valid
        // when the result is ERROR_PIPE_CONNECTED.
        let connected = unsafe { ConnectNamedPipe(server, ptr::null_mut()) };
        if connected == 0 {
            let err = unsafe { GetLastError() };
            assert_eq!(err, ERROR_PIPE_CONNECTED, "connect {err}");
        }
        // SAFETY: both handles are owned and non-null.
        unsafe {
            (
                OwnedHandle::from_raw_handle(server),
                OwnedHandle::from_raw_handle(client),
            )
        }
    }

    fn write_message(client: &OwnedHandle, bytes: &[u8]) {
        let mut written = 0u32;
        // SAFETY: `client` is the write end and `bytes` outlives the call.
        let ok = unsafe {
            WriteFile(
                client.as_raw_handle(),
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut written,
                ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "write {}", unsafe { GetLastError() });
        assert_eq!(written as usize, bytes.len());
    }

    fn frame(dbm: i8) -> [u8; 13] {
        let mut bytes = [0u8; 13];
        bytes[0] = 0x7b;
        bytes[9] = dbm as u8;
        bytes
    }

    fn wait_until(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
        let started = Instant::now();
        while started.elapsed() < limit {
            if ready() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        ready()
    }

    #[test]
    fn overlapped_read_skips_noise_then_times_out() {
        let (server, client) = pipe_pair();
        write_message(&client, &[0x45; 16]);
        write_message(&client, &frame(-35));
        let monitor = attach_handle(server, Duration::from_millis(150)).expect("reader");
        assert!(
            wait_until(Duration::from_secs(2), || {
                monitor.snapshot()
                    == Reading {
                        dbm: Some(-35),
                        min: Some(-35),
                        max: Some(-35),
                        packets: 1,
                        timeouts: 0,
                    }
            }),
            "snapshot {:?}",
            monitor.snapshot()
        );
        assert!(
            wait_until(Duration::from_secs(2), || {
                let snap = monitor.snapshot();
                snap.dbm.is_none() && snap.timeouts == 1 && snap.packets == 1
            }),
            "timeout {:?}",
            monitor.snapshot()
        );
        let started = Instant::now();
        drop(monitor);
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(client);
    }

    #[test]
    fn drop_wakes_a_blocked_overlapped_read() {
        let (server, client) = pipe_pair();
        let monitor = attach_handle(server, STATUS_WAIT).expect("reader");
        let started = Instant::now();
        drop(monitor);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "drop took {:?}",
            started.elapsed()
        );
        drop(client);
    }
}
