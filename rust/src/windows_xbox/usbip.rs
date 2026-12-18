//! Single-slot IPv4 loopback USB/IP v0x0111 endpoint server for Xbox 360.
//!
//! Security and lifecycle invariants:
//! - Binds ephemeral `127.0.0.1:0` only; rejects non-loopback peers.
//! - Rejects `OP_REQ_DEVLIST` (no network discovery) and any `OP_REQ_IMPORT`
//!   whose bus ID does not exactly match this session's per-slot bus ID.
//! - Drops the listener immediately after the single valid import completes.
//! - Enforces bounded payload and pending-URB limits; no filesystem I/O.
//! - Serializes a final neutral Xbox report on close before tearing down.
//!
//! Upstream credits:
//! - SISR v0.6.2 and VIIPER v0.9.0: copyright 2025-2026 Peter Repukat (Alia5), GPL-3.0-or-later.
//! - PadRelay modifications: copyright 2026 PadRelay contributors, GPL-3.0-or-later.

use std::collections::{HashSet, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::queue::{InputQueue, PopOutcome};
use super::xbox360::{
    self, InputState, XBOX360_BCD_DEVICE, XBOX360_EP1_IN_INTERVAL_MS, XBOX360_NUM_INTERFACES,
    XBOX360_PID, XBOX360_REPORT_LEN, XBOX360_SPEED_FULL, XBOX360_VID,
};

pub const USBIP_VERSION: u16 = 0x0111;
pub const OP_REQ_DEVLIST: u16 = 0x8005;
pub const OP_REQ_IMPORT: u16 = 0x8003;
pub const OP_REP_IMPORT: u16 = 0x0003;

pub const CMD_SUBMIT: u32 = 0x0000_0001;
pub const CMD_UNLINK: u32 = 0x0000_0002;
pub const RET_SUBMIT: u32 = 0x0000_0003;
pub const RET_UNLINK: u32 = 0x0000_0004;

pub const DIR_OUT: u32 = 0x0000_0000;
pub const DIR_IN: u32 = 0x0000_0001;

pub const ERR_CONNRESET: i32 = -104;
pub const BUSID_FIELD_LEN: usize = 32;
pub const PATH_FIELD_LEN: usize = 256;
pub const URB_HEADER_LEN: usize = 48;
pub const EXPORT_IMPORT_BODY_LEN: usize = 312;

/// Upper bound on outbound URB payloads accepted from the local client.
pub const MAX_OUT_PAYLOAD: usize = 4096;
/// Upper bound on concurrently queued IN URBs per endpoint.
pub const MAX_PENDING_IN: usize = 64;
/// Upper bound on rejected handshake connections before abandoning accept.
const MAX_REJECTED_HANDSHAKES: usize = 16;

pub(super) const HANDSHAKE_IO_TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const DRAIN_NEUTRAL_TIMEOUT: Duration = Duration::from_millis(75);
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(2);
const BASE_SYSFS_PATH: &str = "/sys/devices/pci0000:00/0000:00:08.1/0000:00:04:00.3/usb";

/// Keep identities stable over reconnects and independent of attach order.
/// Each slot already has a separate listener, so all can use bus 1.
#[derive(Debug, Clone)]
pub struct SessionIdentity {
    pub bus_id: u32,
    pub dev_id: u32,
    pub bus_str: String,
    pub serial: String,
}

impl SessionIdentity {
    pub fn allocate(slot: usize) -> Self {
        let bus_id = 1;
        let dev_id = (slot as u32) + 1;
        let bus_str = format!("{bus_id}-{dev_id}");
        // Preserve the primary Xbox serial on slot 0 and give sibling slots distinct serials.
        let serial = if slot == 0 {
            "296013F".to_string()
        } else {
            format!("296013F-{bus_id}-{dev_id}")
        };
        Self {
            bus_id,
            dev_id,
            bus_str,
            serial,
        }
    }

    pub fn sysfs_path(&self) -> String {
        format!("{BASE_SYSFS_PATH}{}/{}", self.bus_id, self.bus_str)
    }
}

/// Cooperative cancellation token shared between attach and endpoint server.
#[derive(Default)]
pub struct CancelToken {
    cancelled: AtomicBool,
    hooks: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl CancelToken {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Registers a one-shot hook invoked immediately if already cancelled,
    /// or when `cancel()` is called.
    pub fn on_cancel(&self, hook: impl FnOnce() + Send + 'static) {
        let mut guard = self.hooks.lock().unwrap_or_else(|e| e.into_inner());
        if self.cancelled.load(Ordering::Acquire) {
            drop(guard);
            hook();
        } else {
            guard.push(Box::new(hook));
        }
    }

    pub fn cancel(&self) {
        if self.cancelled.swap(true, Ordering::AcqRel) {
            return;
        }
        let hooks = {
            let mut guard = self.hooks.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *guard)
        };
        for hook in hooks {
            hook();
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ImportDeviceMeta {
    pub vid: u16,
    pub pid: u16,
    pub bcd_device: u16,
    pub speed: u32,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub num_interfaces: u8,
}

const XBOX360_IMPORT_META: ImportDeviceMeta = ImportDeviceMeta {
    vid: XBOX360_VID,
    pid: XBOX360_PID,
    bcd_device: XBOX360_BCD_DEVICE,
    speed: XBOX360_SPEED_FULL,
    class: 0xff,
    subclass: 0xff,
    protocol: 0xff,
    num_interfaces: XBOX360_NUM_INTERFACES,
};

#[derive(Debug, Clone, Copy)]
pub(super) struct PendingInUrb {
    pub seq: u32,
    pub max_len: usize,
}

struct PendingInState {
    queue: VecDeque<PendingInUrb>,
    active_seq: Option<u32>,
    active_cancelled: bool,
    other_in: HashSet<u32>,
    closed: bool,
}

impl PendingInState {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            active_seq: None,
            active_cancelled: false,
            other_in: HashSet::new(),
            closed: false,
        }
    }
}

pub(super) struct LoopbackLink {
    pub imported: AtomicBool,
    pub disconnected: AtomicBool,
    pub closing: AtomicBool,
    active_stream: Mutex<Option<TcpStream>>,
    import_mu: Mutex<ImportStatus>,
    import_cv: Condvar,
}

impl LoopbackLink {
    pub fn new() -> Self {
        Self {
            imported: AtomicBool::new(false),
            disconnected: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            active_stream: Mutex::new(None),
            import_mu: Mutex::new(ImportStatus::Waiting),
            import_cv: Condvar::new(),
        }
    }

    pub fn bind_listener() -> Result<(TcpListener, u16), String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|e| format!("failed to bind loopback USB/IP listener: {e}"))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| format!("failed to query loopback listener address: {e}"))?;
        let port = local_addr.port();
        if port == 0 {
            return Err("loopback USB/IP listener bound to port 0".to_string());
        }
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("failed to configure non-blocking listener: {e}"))?;
        Ok((listener, port))
    }

    pub fn mark_imported(&self) {
        self.imported.store(true, Ordering::Release);
        let mut guard = self.import_mu.lock().unwrap_or_else(|e| e.into_inner());
        *guard = ImportStatus::Imported;
        self.import_cv.notify_all();
    }

    pub fn mark_import_failed(&self, err: String) {
        self.disconnected.store(true, Ordering::Release);
        let mut guard = self.import_mu.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*guard, ImportStatus::Waiting) {
            *guard = ImportStatus::Failed(err);
        }
        self.import_cv.notify_all();
    }

    pub fn set_stream(&self, stream: Option<TcpStream>) {
        let mut guard = self.active_stream.lock().unwrap_or_else(|e| e.into_inner());
        *guard = stream;
    }

    pub fn shutdown_stream(&self) {
        let guard = self.active_stream.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(stream) = guard.as_ref() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn mark_disconnected(&self) {
        self.disconnected.store(true, Ordering::Release);
    }

    pub fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
    }

    pub fn wait_imported(
        &self,
        timeout: Duration,
        cancel: &CancelToken,
        cancel_msg: &str,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.import_mu.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &*guard {
                ImportStatus::Imported => return Ok(()),
                ImportStatus::Failed(err) => return Err(err.clone()),
                ImportStatus::Waiting => {
                    if cancel.is_cancelled() {
                        return Err(cancel_msg.to_string());
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        return Err("timed out waiting for USB/IP client import".to_string());
                    }
                    let remaining = deadline
                        .saturating_duration_since(now)
                        .min(Duration::from_millis(20));
                    let (g, _) = self
                        .import_cv
                        .wait_timeout(guard, remaining)
                        .unwrap_or_else(|e| e.into_inner());
                    guard = g;
                }
            }
        }
    }

    pub fn accept_client(
        &self,
        listener: TcpListener,
        identity: &SessionIdentity,
        dev: ImportDeviceMeta,
        cancel: &CancelToken,
        accept_timeout: Duration,
    ) -> Option<TcpStream> {
        let deadline = Instant::now() + accept_timeout;
        let mut rejected = 0usize;

        let stream = loop {
            if cancel.is_cancelled() || self.closing.load(Ordering::Acquire) {
                self.mark_import_failed("USB/IP endpoint cancelled before import".to_string());
                return None;
            }
            if Instant::now() >= deadline {
                self.mark_import_failed("timed out waiting for loopback USB/IP client".to_string());
                return None;
            }

            match listener.accept() {
                Ok((stream, peer)) => {
                    if peer.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
                        rejected += 1;
                        let _ = stream.shutdown(Shutdown::Both);
                        if rejected >= MAX_REJECTED_HANDSHAKES {
                            self.mark_import_failed(
                                "too many rejected USB/IP connection attempts".to_string(),
                            );
                            return None;
                        }
                        continue;
                    }
                    match stream.try_clone() {
                        Ok(handle) => self.set_stream(Some(handle)),
                        Err(err) => {
                            self.mark_import_failed(format!(
                                "Cannot track USB/IP connection: {err}"
                            ));
                            return None;
                        }
                    }
                    if cancel.is_cancelled() {
                        self.shutdown_stream();
                        return None;
                    }
                    match handle_import_handshake_for(&stream, identity, dev, deadline, cancel) {
                        Ok(()) => break stream,
                        Err(_) => {
                            self.set_stream(None);
                            rejected += 1;
                            let _ = stream.shutdown(Shutdown::Both);
                            if rejected >= MAX_REJECTED_HANDSHAKES {
                                self.mark_import_failed(
                                    "too many rejected USB/IP handshake attempts".to_string(),
                                );
                                return None;
                            }
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(ACCEPT_POLL_INTERVAL);
                }
                Err(err) => {
                    self.mark_import_failed(format!("loopback USB/IP accept failed: {err}"));
                    return None;
                }
            }
        };

        drop(listener);

        let _ = stream.set_nonblocking(false);
        let _ = stream.set_nodelay(true);
        if cancel.is_cancelled() {
            return None;
        }
        if let Err(err) = stream
            .set_read_timeout(None)
            .and_then(|()| stream.set_write_timeout(Some(HANDSHAKE_IO_TIMEOUT)))
        {
            self.mark_import_failed(format!("Cannot configure USB/IP connection: {err}"));
            self.shutdown_stream();
            return None;
        }
        self.mark_imported();
        Some(stream)
    }
}

struct EndpointState {
    queue: InputQueue,
    rumble: Mutex<Option<(u16, u16)>>,
    link: LoopbackLink,
}

#[derive(Debug, Clone)]
enum ImportStatus {
    Waiting,
    Imported,
    Failed(String),
}

impl EndpointState {
    fn new() -> Self {
        Self {
            queue: InputQueue::new(),
            rumble: Mutex::new(None),
            link: LoopbackLink::new(),
        }
    }

    fn mark_disconnected(&self) {
        self.link.mark_disconnected();
        self.queue.close();
    }
}

/// Live local USB/IP endpoint for a single virtual Xbox 360 slot.
pub struct LocalEndpoint {
    identity: SessionIdentity,
    port: u16,
    state: Arc<EndpointState>,
    cancel: Arc<CancelToken>,
    worker: Option<JoinHandle<()>>,
    last: InputState,
}

/// End the Windows queue measurement just before USB/IP, with the same
/// submit and report encoding as the real endpoint and no listener.
#[cfg(all(test, windows))]
pub(crate) fn queue_pair(slot: usize) -> (LocalEndpoint, impl FnMut() -> Option<bool>) {
    let state = Arc::new(EndpointState::new());
    let output = LocalEndpoint {
        identity: SessionIdentity::allocate(slot),
        port: 0,
        state: state.clone(),
        cancel: CancelToken::new(),
        worker: None,
        last: InputState::NEUTRAL,
    };
    (output, move || {
        let interval = Duration::from_millis(XBOX360_EP1_IN_INTERVAL_MS);
        match state.queue.pop_wait(interval, || false) {
            PopOutcome::Report(frame) => {
                let r = frame.build_report();
                Some(u16::from_le_bytes([r[2], r[3]]) & xbox360::BTN_A != 0)
            }
            PopOutcome::Timeout => None,
            _ => panic!("unexpected end of Xbox report stream"),
        }
    })
}

impl LocalEndpoint {
    /// Binds an ephemeral `127.0.0.1:0` listener and spawns the single-slot
    /// USB/IP server thread ready to accept exactly `identity.bus_str`.
    pub fn start(
        slot: usize,
        accept_timeout: Duration,
        cancel: Arc<CancelToken>,
    ) -> Result<Self, String> {
        let (listener, port) = LoopbackLink::bind_listener()?;

        let identity = SessionIdentity::allocate(slot);
        let state = Arc::new(EndpointState::new());

        // shutdown wakes blocking reads even during the import handshake.
        // Keep the socket alive while a final release report is pending.
        let stopping = Arc::clone(&state);
        cancel.on_cancel(move || {
            stopping.link.shutdown_stream();
            stopping.mark_disconnected();
            if !stopping.link.imported.load(Ordering::Acquire) {
                stopping
                    .link
                    .mark_import_failed("Xbox endpoint attach cancelled".into());
            }
        });
        let state_bg = Arc::clone(&state);
        let cancel_bg = Arc::clone(&cancel);
        let identity_bg = identity.clone();

        let worker = thread::Builder::new()
            .name(format!("xbox-usbip-{slot}"))
            .spawn(move || {
                run_endpoint_server(listener, identity_bg, state_bg, cancel_bg, accept_timeout);
            })
            .map_err(|e| format!("failed to spawn USB/IP endpoint thread: {e}"))?;

        Ok(Self {
            identity,
            port,
            state,
            cancel,
            worker: Some(worker),
            last: InputState::NEUTRAL,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn bus_id_str(&self) -> &str {
        &self.identity.bus_str
    }

    /// Waits until the single valid `OP_REQ_IMPORT` completes or fails/times out.
    pub fn wait_imported(&self, timeout: Duration) -> Result<(), String> {
        self.state
            .link
            .wait_imported(timeout, &self.cancel, "Xbox endpoint attach cancelled")
    }

    pub fn is_disconnected(&self) -> bool {
        self.state.link.is_disconnected()
    }

    pub fn submit(&mut self, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        if self.is_disconnected() {
            return Err("virtual Xbox controller disconnected".to_string());
        }
        let next = InputState::from_padrelay(buttons, axes);
        // Idle reads are fulfilled from the worker's last report at the USB
        // polling interval. Queue changes only, including both edges of a tap.
        if next == self.last {
            return Ok(());
        }
        if !self.state.queue.push(next) {
            return Err("virtual Xbox controller disconnected".to_string());
        }
        self.last = next;
        Ok(())
    }

    pub fn feedback(&self) -> Option<(u16, u16)> {
        if self.is_disconnected() {
            return None;
        }
        let mut guard = self.state.rumble.lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    }

    #[cfg(test)]
    pub(super) fn drain_started(&self) -> impl Fn() -> bool + use<> {
        let state = Arc::clone(&self.state);
        move || state.queue.is_draining_neutral()
    }

    #[cfg(test)]
    pub fn queue_overflows(&self) -> u64 {
        self.state.queue.overflows()
    }

    /// Drains a final neutral report if connected, then tears down the socket
    /// and joins the server thread cleanly.
    pub fn close(&mut self) {
        if self.state.link.closing.swap(true, Ordering::AcqRel) {
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            return;
        }

        if self.state.link.imported.load(Ordering::Acquire) && !self.is_disconnected() {
            let _ = self.state.queue.drain_neutral(DRAIN_NEUTRAL_TIMEOUT);
        }

        self.cancel.cancel();

        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for LocalEndpoint {
    fn drop(&mut self) {
        self.close();
    }
}

fn run_endpoint_server(
    listener: TcpListener,
    identity: SessionIdentity,
    state: Arc<EndpointState>,
    cancel: Arc<CancelToken>,
    accept_timeout: Duration,
) {
    let Some(stream) = state.link.accept_client(
        listener,
        &identity,
        XBOX360_IMPORT_META,
        &cancel,
        accept_timeout,
    ) else {
        return;
    };

    let _ = run_urb_stream(stream, &identity, &state, &cancel);

    state.mark_disconnected();
    state.link.shutdown_stream();
    state.link.set_stream(None);
}

// Winsock shutdown(SD_BOTH) on a cloned handle does not reliably interrupt
// recv on the original. Wait for readability with a finite bound before each
// read, including partial headers, so cancellation cannot strand the worker.
#[cfg(windows)]
fn wait_readable(
    stream: &TcpStream,
    cancel: &CancelToken,
    deadline: Option<Instant>,
) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    #[repr(C)]
    struct PollFd {
        fd: usize,
        events: i16,
        revents: i16,
    }
    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn WSAPoll(fds: *mut PollFd, count: u32, timeout_ms: i32) -> i32;
        fn WSAGetLastError() -> i32;
    }
    const POLLRDNORM: i16 = 0x0100;
    let mut fd = PollFd {
        fd: stream.as_raw_socket() as usize,
        events: POLLRDNORM,
        revents: 0,
    };
    loop {
        if cancel.is_cancelled() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        if deadline.is_some_and(|at| Instant::now() >= at) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // SAFETY: one initialized WSAPOLLFD referencing the borrowed, live socket.
        match unsafe { WSAPoll(&mut fd, 1, 40) } {
            0 => continue,
            -1 => return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() })),
            _ if fd.revents & POLLRDNORM != 0 => return Ok(()),
            _ => return Err(io::ErrorKind::ConnectionAborted.into()),
        }
    }
}

pub(super) fn read_message(
    mut stream: &TcpStream,
    mut buf: &mut [u8],
    cancel: &CancelToken,
    deadline: Option<Instant>,
) -> io::Result<()> {
    while !buf.is_empty() {
        #[cfg(windows)]
        wait_readable(stream, cancel, deadline)?;
        #[cfg(not(windows))]
        if let Some(at) = deadline {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            stream.set_read_timeout(Some(left))?;
        }
        if cancel.is_cancelled() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        match stream.read(buf) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => buf = &mut buf[n..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn handle_import_handshake_for(
    mut stream: &TcpStream,
    identity: &SessionIdentity,
    dev: ImportDeviceMeta,
    accept_deadline: Instant,
    cancel: &CancelToken,
) -> Result<(), String> {
    let remaining = accept_deadline
        .saturating_duration_since(Instant::now())
        .min(HANDSHAKE_IO_TIMEOUT);
    if remaining.is_zero() {
        return Err("handshake deadline exceeded".to_string());
    }
    let _ = stream.set_nonblocking(false);
    let deadline = Some(Instant::now() + remaining);
    let _ = stream.set_write_timeout(Some(remaining));

    let mut hdr = [0u8; 8];
    read_message(stream, &mut hdr, cancel, deadline)
        .map_err(|e| format!("read mgmt header: {e}"))?;

    let version = u16::from_be_bytes([hdr[0], hdr[1]]);
    let command = u16::from_be_bytes([hdr[2], hdr[3]]);

    if version != USBIP_VERSION {
        return Err(format!("unsupported USB/IP version 0x{version:04x}"));
    }
    if command == OP_REQ_DEVLIST {
        // Explicitly reject discovery requests.
        return Err("OP_REQ_DEVLIST is disabled".to_string());
    }
    if command != OP_REQ_IMPORT {
        return Err(format!("unsupported USB/IP command 0x{command:04x}"));
    }

    let mut bus_buf = [0u8; BUSID_FIELD_LEN];
    read_message(stream, &mut bus_buf, cancel, deadline)
        .map_err(|e| format!("read import busid: {e}"))?;
    let nul_pos = bus_buf
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(bus_buf.len());
    let req_bus = &bus_buf[..nul_pos];

    if req_bus != identity.bus_str.as_bytes() {
        let mut reject = [0u8; 8];
        reject[0..2].copy_from_slice(&USBIP_VERSION.to_be_bytes());
        reject[2..4].copy_from_slice(&OP_REP_IMPORT.to_be_bytes());
        reject[4..8].copy_from_slice(&1u32.to_be_bytes());
        let _ = stream.write_all(&reject);
        let _ = stream.flush();
        return Err("busid mismatch".to_string());
    }

    let reply = build_import_reply_for(identity, dev);
    stream
        .write_all(&reply)
        .map_err(|e| format!("write import reply: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("flush import reply: {e}"))?;
    Ok(())
}

pub(super) fn build_import_reply_for(identity: &SessionIdentity, dev: ImportDeviceMeta) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + EXPORT_IMPORT_BODY_LEN);
    // MgmtHeader (8 bytes)
    out.extend_from_slice(&USBIP_VERSION.to_be_bytes());
    out.extend_from_slice(&OP_REP_IMPORT.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());

    // ExportedDevice import body (312 bytes)
    let mut path = [0u8; PATH_FIELD_LEN];
    let path_str = identity.sysfs_path();
    let path_bytes = path_str.as_bytes();
    let path_len = path_bytes.len().min(PATH_FIELD_LEN - 1);
    path[..path_len].copy_from_slice(&path_bytes[..path_len]);
    out.extend_from_slice(&path);

    let mut busid = [0u8; BUSID_FIELD_LEN];
    let bus_bytes = identity.bus_str.as_bytes();
    let bus_len = bus_bytes.len().min(BUSID_FIELD_LEN - 1);
    busid[..bus_len].copy_from_slice(&bus_bytes[..bus_len]);
    out.extend_from_slice(&busid);

    out.extend_from_slice(&identity.bus_id.to_be_bytes());
    out.extend_from_slice(&identity.dev_id.to_be_bytes());
    out.extend_from_slice(&dev.speed.to_be_bytes());
    out.extend_from_slice(&dev.vid.to_be_bytes());
    out.extend_from_slice(&dev.pid.to_be_bytes());
    out.extend_from_slice(&dev.bcd_device.to_be_bytes());
    out.push(dev.class); // bDeviceClass
    out.push(dev.subclass); // bDeviceSubClass
    out.push(dev.protocol); // bDeviceProtocol
    out.push(0x01); // bConfigurationValue
    out.push(0x01); // bNumConfigurations
    out.push(dev.num_interfaces); // bNumInterfaces
    out
}

pub(super) fn write_ret_submit_raw(
    writer: &Mutex<TcpStream>,
    seq: u32,
    actual_len: u32,
    payload: &[u8],
) -> io::Result<()> {
    let mut guard = writer.lock().unwrap_or_else(|e| e.into_inner());
    let mut packet = [0u8; URB_HEADER_LEN + XBOX360_REPORT_LEN];
    packet[0..4].copy_from_slice(&RET_SUBMIT.to_be_bytes());
    packet[4..8].copy_from_slice(&seq.to_be_bytes());
    packet[24..28].copy_from_slice(&actual_len.to_be_bytes());
    if payload.len() <= XBOX360_REPORT_LEN {
        let end = URB_HEADER_LEN + payload.len();
        packet[URB_HEADER_LEN..end].copy_from_slice(payload);
        guard.write_all(&packet[..end])?;
    } else {
        guard.write_all(&packet[..URB_HEADER_LEN])?;
        guard.write_all(payload)?;
    }
    Ok(())
}

fn write_ret_submit(
    writer: &Mutex<TcpStream>,
    seq: u32,
    actual_len: u32,
    payload: &[u8],
    state: Option<&EndpointState>,
    is_ep1_in: bool,
) -> io::Result<()> {
    let mut guard = writer.lock().unwrap_or_else(|e| e.into_inner());
    let neutral_buf: [u8; XBOX360_REPORT_LEN];
    let mut ack_final = false;

    let (final_payload, final_len) = if is_ep1_in
        && let Some(st) = state
        && st.queue.is_draining_neutral()
    {
        neutral_buf = InputState::NEUTRAL.build_report();
        let len = neutral_buf.len().min(payload.len());
        ack_final = len == XBOX360_REPORT_LEN;
        (&neutral_buf[..len], len as u32)
    } else {
        (payload, actual_len)
    };

    // One loopback write for the entire interrupt response. Control
    // descriptors can be larger and are only requested during setup.
    let mut packet = [0u8; URB_HEADER_LEN + XBOX360_REPORT_LEN];
    packet[0..4].copy_from_slice(&RET_SUBMIT.to_be_bytes());
    packet[4..8].copy_from_slice(&seq.to_be_bytes());
    packet[24..28].copy_from_slice(&final_len.to_be_bytes());
    if final_payload.len() <= XBOX360_REPORT_LEN {
        let end = URB_HEADER_LEN + final_payload.len();
        packet[URB_HEADER_LEN..end].copy_from_slice(final_payload);
        guard.write_all(&packet[..end])?;
    } else {
        guard.write_all(&packet[..URB_HEADER_LEN])?;
        guard.write_all(final_payload)?;
    }

    if ack_final && let Some(st) = state {
        st.queue.ack_final_neutral();
    }
    Ok(())
}

pub(super) fn write_ret_unlink(writer: &Mutex<TcpStream>, seq: u32, status: i32) -> io::Result<()> {
    let mut guard = writer.lock().unwrap_or_else(|e| e.into_inner());
    let mut hdr = [0u8; URB_HEADER_LEN];
    hdr[0..4].copy_from_slice(&RET_UNLINK.to_be_bytes());
    hdr[4..8].copy_from_slice(&seq.to_be_bytes());
    hdr[20..24].copy_from_slice(&status.to_be_bytes());
    guard.write_all(&hdr)?;
    guard.flush()
}

fn run_urb_stream(
    mut reader: TcpStream,
    identity: &SessionIdentity,
    state: &Arc<EndpointState>,
    cancel: &Arc<CancelToken>,
) -> io::Result<()> {
    let writer_stream = reader.try_clone()?;
    let writer = Arc::new(Mutex::new(writer_stream));

    let pending = Arc::new((Mutex::new(PendingInState::new()), Condvar::new()));

    // Spawn the single dedicated EP1 IN completion worker for this connection.
    let in_worker = {
        let state_in = Arc::clone(state);
        let writer_in = Arc::clone(&writer);
        let pending_in = Arc::clone(&pending);
        let cancel_in = Arc::clone(cancel);
        thread::Builder::new()
            .name(format!("xbox-in-{}", identity.bus_str))
            .spawn(move || {
                run_ep1_in_worker(state_in, writer_in, pending_in, cancel_in);
            })?
    };

    let read_result = run_urb_reader(&mut reader, identity, state, &writer, &pending, cancel);

    // Signal IN worker to stop and join it cleanly.
    {
        let (mu, cv) = &*pending;
        let mut guard = mu.lock().unwrap_or_else(|e| e.into_inner());
        guard.closed = true;
        cv.notify_all();
    }
    state.queue.close();
    state.link.shutdown_stream();
    let _ = in_worker.join();

    read_result
}

fn run_urb_reader(
    reader: &mut TcpStream,
    identity: &SessionIdentity,
    state: &Arc<EndpointState>,
    writer: &Arc<Mutex<TcpStream>>,
    pending: &Arc<(Mutex<PendingInState>, Condvar)>,
    cancel: &Arc<CancelToken>,
) -> io::Result<()> {
    let mut hdr = [0u8; URB_HEADER_LEN];
    let mut out_scratch = Vec::new();

    // The driver may post the next read after close() starts draining.
    // Interrupt this blocking read through the cancellation hook, never by
    // treating the start of a drain as a disconnect.
    while !cancel.is_cancelled() {
        read_message(reader, &mut hdr, cancel, None)?;

        let cmd = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let seq = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
        let dir = u32::from_be_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let ep = u32::from_be_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);

        if cmd == CMD_UNLINK {
            let unlink_seq = u32::from_be_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
            let found = {
                let (mu, cv) = &**pending;
                let mut guard = mu.lock().unwrap_or_else(|e| e.into_inner());
                let mut matched = false;
                if let Some(pos) = guard.queue.iter().position(|u| u.seq == unlink_seq) {
                    guard.queue.remove(pos);
                    matched = true;
                } else if guard.active_seq == Some(unlink_seq) && !guard.active_cancelled {
                    guard.active_cancelled = true;
                    matched = true;
                    cv.notify_all();
                } else if guard.other_in.remove(&unlink_seq) {
                    matched = true;
                }
                matched
            };
            if found {
                state.queue.wake();
            }
            let status = if found { ERR_CONNRESET } else { 0 };
            write_ret_unlink(writer, seq, status)?;
            continue;
        }

        if cmd != CMD_SUBMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported USB/IP URB command {cmd}"),
            ));
        }

        if dir != DIR_OUT && dir != DIR_IN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid USB/IP direction {dir}"),
            ));
        }

        let xfer_len = u32::from_be_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]) as usize;
        let mut setup = [0u8; 8];
        setup.copy_from_slice(&hdr[40..48]);

        if dir == DIR_OUT {
            if xfer_len > MAX_OUT_PAYLOAD {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("OUT URB payload {xfer_len} exceeds limit {MAX_OUT_PAYLOAD}"),
                ));
            }
            out_scratch.resize(xfer_len, 0);
            read_message(reader, &mut out_scratch, cancel, None)?;

            if ep == 1
                && let Some(rumble) = xbox360::parse_rumble_packet(&out_scratch)
            {
                let mut guard = state.rumble.lock().unwrap_or_else(|e| e.into_inner());
                *guard = Some(rumble);
            }

            write_ret_submit(writer, seq, xfer_len as u32, &[], None, false)?;
            continue;
        }

        // DIR_IN
        if ep == 0 {
            let mut resp = xbox360::handle_control_transfer(setup, &identity.serial);
            if resp.len() > xfer_len {
                resp.truncate(xfer_len);
            }
            write_ret_submit(writer, seq, resp.len() as u32, &resp, None, false)?;
            continue;
        }

        if ep == 1 {
            let (mu, cv) = &**pending;
            let mut guard = mu.lock().unwrap_or_else(|e| e.into_inner());
            if guard.queue.len() >= MAX_PENDING_IN {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "too many pending EP1 IN URBs",
                ));
            }
            guard.queue.push_back(PendingInUrb {
                seq,
                max_len: xfer_len,
            });
            cv.notify_one();
            continue;
        }

        // Non-gamepad IN endpoints (headset/chatpad) remain pending until unlinked.
        let (mu, _) = &**pending;
        let mut guard = mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard.other_in.len() >= MAX_PENDING_IN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "too many pending auxiliary IN URBs",
            ));
        }
        guard.other_in.insert(seq);
    }

    Ok(())
}

fn run_ep1_in_worker(
    state: Arc<EndpointState>,
    writer: Arc<Mutex<TcpStream>>,
    pending: Arc<(Mutex<PendingInState>, Condvar)>,
    cancel: Arc<CancelToken>,
) {
    let interval = Duration::from_millis(XBOX360_EP1_IN_INTERVAL_MS);
    let mut last_report: Option<[u8; XBOX360_REPORT_LEN]> = None;
    let mut unsent = None;

    loop {
        let urb = {
            let (mu, cv) = &*pending;
            let mut guard = mu.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if guard.closed || cancel.is_cancelled() {
                    return;
                }
                if let Some(urb) = guard.queue.pop_front() {
                    guard.active_seq = Some(urb.seq);
                    guard.active_cancelled = false;
                    break urb;
                }
                guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
        };

        let report_opt = loop {
            if let Some(retry) = unsent.take() {
                break Some(retry);
            }
            let outcome = state.queue.pop_wait(interval, || {
                let (mu, _) = &*pending;
                let guard = mu.lock().unwrap_or_else(|e| e.into_inner());
                guard.closed || guard.active_cancelled || cancel.is_cancelled()
            });
            match outcome {
                PopOutcome::Report(st) => break Some(st.build_report()),
                PopOutcome::Timeout => {
                    if let Some(cached) = last_report {
                        break Some(cached);
                    }
                    // No initial report yet; keep waiting until one arrives or cancelled.
                }
                PopOutcome::Cancelled => break None,
                PopOutcome::Closed => return,
            }
        };

        let should_send = {
            let (mu, _) = &*pending;
            let mut guard = mu.lock().unwrap_or_else(|e| e.into_inner());
            let cancelled = guard.active_cancelled || guard.closed;
            guard.active_seq = None;
            guard.active_cancelled = false;
            !cancelled
        };

        if let Some(report) = report_opt {
            if !should_send {
                // An unlink may race a pop. Preserve the edge for the next
                // request even if its matching release has already arrived.
                unsent = Some(report);
                continue;
            }
            let len = report.len().min(urb.max_len);
            if len < report.len() {
                unsent = Some(report);
            }
            if write_ret_submit(
                &writer,
                urb.seq,
                len as u32,
                &report[..len],
                Some(&state),
                true,
            )
            .is_err()
            {
                cancel.cancel();
                return;
            }
            last_report = Some(report);
        }
    }
}
