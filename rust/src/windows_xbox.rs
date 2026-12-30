//! Native Rust Windows Xbox 360 virtual controller output adapter.
//!
//! Direct Rust replacement for the optional Go `PadRelayBridge.dll` bridge.
//! Runs a private per-slot IPv4 loopback (`127.0.0.1:0`) USB/IP v0x0111 endpoint
//! implementing the wired Xbox 360 controller protocol and attaches it to an
//! already-installed `usbip-win2` driver via direct Win32 FFI (`setupapi.dll`
//! and `kernel32.dll`). Never installs or starts drivers, never writes the
//! registry, never exposes discovery (`OP_REQ_DEVLIST`), and never spawns
//! external executables.
//!
//! Upstream credits:
//! - SISR v0.6.2 and VIIPER v0.9.0: copyright 2025-2026 Peter Repukat (Alia5), GPL-3.0-or-later.
//! - PadRelay modifications: copyright 2026 PadRelay contributors, GPL-3.0-or-later.
//! - usbip-win2 driver (external prerequisite): copyright 2021-2026 Vadym Hrynchyshyn, BSD-2-Clause.
//!
//! Input contract (compatible with `windows_output.rs`):
//! - `buttons`: bit 0 unused; bits 1..=17 in order:
//!   `a, b, x, y, lb, rb, ls, rs, back, start, guide, up, down, left, right, lt, rt`.
//! - `axes`: SDL order `[LX, LY, RX, RY, LT, RT]` with Y positive down.
//! - `feedback`: returns `Option<(low, high)>` scaled `0..=65535`.
//! - Supports up to 4 on-demand slots (`0..4`). Dropping `Output` drains a final
//!   neutral report and releases the virtual controller.

#[cfg(windows)]
mod driver;
mod queue;
pub(crate) mod signin_hid;
mod usbip;
mod xbox360;

#[cfg(test)]
mod tests;
#[cfg(all(test, windows))]
pub(crate) use tests::measurement_pair;
#[cfg(all(test, windows))]
pub(crate) use usbip::queue_pair;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use signin_hid::{HID_QUEUE_CAP, HidEndpoint, KBD_REPORT_LEN, MOUSE_REPORT_LEN, push_mouse_report};
use usbip::{CancelToken, LocalEndpoint};

pub const MAX_SLOTS: usize = 4;

const DEFAULT_ATTACH_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_BACKOFF: Duration = Duration::from_secs(2);

trait AttachBackend: Send + Sync + 'static {
    fn attach(
        &self,
        slot: usize,
        port: u16,
        bus_id: &str,
        cancel: &Arc<CancelToken>,
    ) -> Result<(), String>;
    fn attach_timeout(&self) -> Duration {
        DEFAULT_ATTACH_TIMEOUT
    }
    fn backoff_duration(&self) -> Duration {
        DEFAULT_BACKOFF
    }
}

/// Tracks in-flight attach cancellation tokens so `RelaySession::drop` can cancel
/// pending native opens cleanly on shutdown.
#[derive(Default)]
struct SessionRegistry {
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, Arc<CancelToken>>>,
    // Only this slot's next attach and the final shutdown wait for its last
    // neutral transfer. Other controllers keep polling.
    closing: [Mutex<Option<std::thread::JoinHandle<()>>>; MAX_SLOTS],
    signin_closing: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl SessionRegistry {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn register(&self, token: Arc<CancelToken>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(id, token);
        id
    }

    fn unregister(&self, id: u64) {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(&id);
    }

    fn retire(&self, slot: usize, endpoint: LocalEndpoint) {
        let mut closing = self.closing[slot].lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prior) = closing.take() {
            let _ = prior.join();
        }
        // If creation fails, dropping the closure releases the endpoint here.
        *closing = std::thread::Builder::new()
            .name(format!("Xbox release {slot}"))
            .spawn(move || drop(endpoint))
            .ok();
    }

    fn finish_release(&self, slot: usize) {
        let mut closing = self.closing[slot].lock().unwrap_or_else(|e| e.into_inner());
        if let Some(worker) = closing.take() {
            let _ = worker.join();
        }
    }

    fn retire_signin(&self, endpoint: HidEndpoint) {
        let mut closing = self
            .signin_closing
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(prior) = closing.take() {
            let _ = prior.join();
        }
        *closing = std::thread::Builder::new()
            .name("SignIn HID release".to_string())
            .spawn(move || drop(endpoint))
            .ok();
    }

    fn finish_signin_release(&self) {
        let mut closing = self
            .signin_closing
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(worker) = closing.take() {
            let _ = worker.join();
        }
    }

    fn cancel_all(&self) {
        let tokens: Vec<Arc<CancelToken>> = {
            let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            guard.drain().map(|(_, token)| token).collect()
        };
        for token in tokens {
            token.cancel();
        }
        for slot in 0..MAX_SLOTS {
            self.finish_release(slot);
        }
        self.finish_signin_release();
    }
}

enum Connection {
    Retiring,
    Attaching {
        rx: Receiver<Result<LocalEndpoint, String>>,
        cancel: Arc<CancelToken>,
    },
    Live(LocalEndpoint),
    Reconnecting(Instant),
    Backoff(Instant, String),
}

struct OutputCore {
    backend: Arc<dyn AttachBackend>,
    registry: Arc<SessionRegistry>,
    slot: usize,
    state: Connection,
    stop_motors: bool,
    live_since: Instant,
    retry_delay: Duration,
}

impl OutputCore {
    fn new(
        backend: Arc<dyn AttachBackend>,
        registry: Arc<SessionRegistry>,
        slot: usize,
    ) -> Result<Self, String> {
        if slot >= MAX_SLOTS {
            return Err(format!("Xbox slot {slot} out of range"));
        }
        let state = Self::open(Arc::clone(&backend), Arc::clone(&registry), slot, None)?;
        Ok(Self {
            backend,
            registry,
            slot,
            state,
            stop_motors: false,
            live_since: Instant::now(),
            retry_delay: Duration::ZERO,
        })
    }

    fn open(
        backend: Arc<dyn AttachBackend>,
        registry: Arc<SessionRegistry>,
        slot: usize,
        stale: Option<LocalEndpoint>,
    ) -> Result<Connection, String> {
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        let cancel_worker = Arc::clone(&cancel);
        let reg_id = registry.register(Arc::clone(&cancel));
        let registry_worker = Arc::clone(&registry);

        std::thread::Builder::new()
            .name(format!("Xbox attach {slot}"))
            .spawn(move || {
                registry_worker.finish_release(slot);
                drop(stale);
                let result = attach_slot(backend, slot, &cancel_worker);
                registry_worker.unregister(reg_id);
                // If Output was dropped while attaching, dropping the sent Ok(endpoint)
                // here immediately closes it cleanly.
                let _ = tx.send(result);
            })
            .map_err(|e| {
                registry.unregister(reg_id);
                e.to_string()
            })?;

        Ok(Connection::Attaching { rx, cancel })
    }

    fn ready(&self) -> bool {
        matches!(self.state, Connection::Live(_))
    }

    fn failure(&self) -> Option<&str> {
        match &self.state {
            Connection::Backoff(_, err) => Some(err),
            _ => None,
        }
    }

    fn retry_now(&mut self) {
        if let Connection::Reconnecting(at) = &mut self.state {
            *at = Instant::now();
        }
    }

    fn submit(&mut self, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        match &self.state {
            Connection::Attaching { rx, .. } => match rx.try_recv() {
                Ok(Ok(ep)) => {
                    self.live_since = Instant::now();
                    self.state = Connection::Live(ep);
                }
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err("Xbox attach worker stopped".into()),
                Ok(Err(err)) => {
                    self.state =
                        Connection::Backoff(Instant::now() + self.backend.backoff_duration(), err);
                    return Ok(());
                }
            },
            Connection::Reconnecting(at) | Connection::Backoff(at, _) => {
                if Instant::now() >= *at {
                    self.state = Self::open(
                        Arc::clone(&self.backend),
                        Arc::clone(&self.registry),
                        self.slot,
                        None,
                    )?;
                }
                return Ok(());
            }
            Connection::Retiring => return Err("Xbox worker stopped".into()),
            Connection::Live(_) => {}
        }

        let Connection::Live(ep) = &mut self.state else {
            unreachable!()
        };
        if !ep.is_disconnected() && ep.submit(buttons, axes).is_ok() {
            return Ok(());
        }

        // Endpoint disconnected: stop physical rumble motors and re-attach asynchronously.
        self.stop_motors = true;
        let Connection::Live(stale) = std::mem::replace(&mut self.state, Connection::Retiring)
        else {
            unreachable!()
        };
        // Recover a single drop immediately. Repeated imports while Windows
        // is still tearing down the device cause a loop of USB chimes.
        if self.live_since.elapsed() >= DEFAULT_ATTACH_TIMEOUT {
            self.retry_delay = Duration::ZERO;
        }
        if self.retry_delay.is_zero() {
            self.retry_delay = self.backend.backoff_duration();
            self.state = Self::open(
                Arc::clone(&self.backend),
                Arc::clone(&self.registry),
                self.slot,
                Some(stale),
            )?;
        } else {
            self.registry.retire(self.slot, stale);
            self.state = Connection::Reconnecting(Instant::now() + self.retry_delay);
            self.retry_delay = (self.retry_delay * 2).min(Duration::from_secs(30));
        }
        Ok(())
    }

    fn feedback(&mut self) -> Option<(u16, u16)> {
        if std::mem::take(&mut self.stop_motors) {
            return Some((0, 0));
        }
        if let Connection::Live(ep) = &mut self.state {
            ep.feedback()
        } else {
            None
        }
    }

    fn shutdown(&mut self) {
        match std::mem::replace(&mut self.state, Connection::Retiring) {
            Connection::Attaching { cancel, .. } => {
                cancel.cancel();
            }
            Connection::Live(ep) => self.registry.retire(self.slot, ep),
            Connection::Backoff(_, _) | Connection::Reconnecting(_) | Connection::Retiring => {}
        }
    }
}

impl Drop for OutputCore {
    fn drop(&mut self) {
        self.shutdown();
    }
}

trait LoopbackEndpoint: Sized + Send + 'static {
    fn start_at(slot: usize, timeout: Duration, cancel: Arc<CancelToken>) -> Result<Self, String>;
    fn port(&self) -> u16;
    fn bus_id(&self) -> &str;
    fn wait_imported(&self, timeout: Duration) -> Result<(), String>;
    fn is_disconnected(&self) -> bool;
    fn close(&mut self);
}

impl LoopbackEndpoint for LocalEndpoint {
    fn start_at(slot: usize, timeout: Duration, cancel: Arc<CancelToken>) -> Result<Self, String> {
        Self::start(slot, timeout, cancel)
    }
    fn port(&self) -> u16 {
        Self::port(self)
    }
    fn bus_id(&self) -> &str {
        self.bus_id_str()
    }
    fn wait_imported(&self, timeout: Duration) -> Result<(), String> {
        Self::wait_imported(self, timeout)
    }
    fn is_disconnected(&self) -> bool {
        Self::is_disconnected(self)
    }
    fn close(&mut self) {
        Self::close(self);
    }
}

impl LoopbackEndpoint for HidEndpoint {
    fn start_at(_slot: usize, timeout: Duration, cancel: Arc<CancelToken>) -> Result<Self, String> {
        Self::start(timeout, cancel)
    }
    fn port(&self) -> u16 {
        Self::port(self)
    }
    fn bus_id(&self) -> &str {
        self.bus_id_str()
    }
    fn wait_imported(&self, timeout: Duration) -> Result<(), String> {
        Self::wait_imported(self, timeout)
    }
    fn is_disconnected(&self) -> bool {
        Self::is_disconnected(self)
    }
    fn close(&mut self) {
        Self::close(self);
    }
}

fn attach_slot(
    backend: Arc<dyn AttachBackend>,
    slot: usize,
    cancel: &Arc<CancelToken>,
) -> Result<LocalEndpoint, String> {
    attach_loopback_endpoint(backend, slot, cancel)
}

fn attach_loopback_endpoint<E: LoopbackEndpoint>(
    backend: Arc<dyn AttachBackend>,
    slot: usize,
    cancel: &Arc<CancelToken>,
) -> Result<E, String> {
    if cancel.is_cancelled() {
        return Err(format!("attach slot {slot} cancelled"));
    }

    let timeout = backend.attach_timeout();
    let deadline = Instant::now() + timeout;
    let mut endpoint = E::start_at(slot, timeout, Arc::clone(cancel))?;
    let port = endpoint.port();
    let bus_id = endpoint.bus_id().to_owned();

    // Run backend.attach on a separate thread so timeout/cancellation returns
    // promptly even if a driver IOCTL is slow to unwind.
    let (attach_tx, attach_rx) = mpsc::channel();
    let cancel_attach = Arc::clone(cancel);

    std::thread::Builder::new()
        .name(format!("Xbox ioctl {slot}"))
        .spawn(move || {
            let res = backend.attach(slot, port, &bus_id, &cancel_attach);
            let _ = attach_tx.send(res);
        })
        .map_err(|e| {
            cancel.cancel();
            endpoint.close();
            format!("failed to spawn attach thread for slot {slot}: {e}")
        })?;

    let attach_res = loop {
        if cancel.is_cancelled() {
            break Err(format!("attach slot {slot} cancelled"));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            cancel.cancel();
            break Err(format!("attach slot {slot} timed out"));
        }
        let step = remaining.min(Duration::from_millis(20));
        match attach_rx.recv_timeout(step) {
            Ok(res) => break res,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                break Err(format!("attach slot {slot} worker stopped"));
            }
        }
    };

    if let Err(err) = attach_res {
        cancel.cancel();
        endpoint.close();
        return Err(err);
    }

    let remaining = deadline.saturating_duration_since(Instant::now());
    if let Err(err) = endpoint.wait_imported(remaining) {
        cancel.cancel();
        endpoint.close();
        return Err(err);
    }

    if cancel.is_cancelled() || endpoint.is_disconnected() {
        cancel.cancel();
        endpoint.close();
        return Err(format!(
            "virtual USB device on slot {slot} disconnected during attach"
        ));
    }

    Ok(endpoint)
}

enum HidConnection {
    Retiring,
    Attaching {
        rx: Receiver<Result<HidEndpoint, String>>,
        cancel: Arc<CancelToken>,
    },
    Live(HidEndpoint),
    Backoff(Instant),
}

const ATTACH_INPUT_LIMIT: Duration = Duration::from_millis(250);

struct SignInHidCore {
    backend: Arc<dyn AttachBackend>,
    registry: Arc<SessionRegistry>,
    state: HidConnection,
    pending_keys: Vec<[u8; KBD_REPORT_LEN]>,
    pending_since: Option<Instant>,
    pending_mouse: VecDeque<[u8; MOUSE_REPORT_LEN]>,
}

impl SignInHidCore {
    fn new(
        backend: Arc<dyn AttachBackend>,
        registry: Arc<SessionRegistry>,
    ) -> Result<Self, String> {
        let state = Self::open(Arc::clone(&backend), Arc::clone(&registry), None)?;
        Ok(Self {
            backend,
            registry,
            state,
            pending_keys: Vec::new(),
            pending_since: None,
            pending_mouse: VecDeque::new(),
        })
    }

    fn open(
        backend: Arc<dyn AttachBackend>,
        registry: Arc<SessionRegistry>,
        stale: Option<HidEndpoint>,
    ) -> Result<HidConnection, String> {
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        let cancel_worker = Arc::clone(&cancel);
        let reg_id = registry.register(Arc::clone(&cancel));
        let registry_worker = Arc::clone(&registry);

        std::thread::Builder::new()
            .name("SignIn HID attach".to_string())
            .spawn(move || {
                registry_worker.finish_signin_release();
                drop(stale);
                let result = attach_loopback_endpoint::<HidEndpoint>(backend, 0, &cancel_worker);
                registry_worker.unregister(reg_id);
                let _ = tx.send(result);
            })
            .map_err(|e| {
                registry.unregister(reg_id);
                e.to_string()
            })?;

        Ok(HidConnection::Attaching { rx, cancel })
    }

    fn poll(&mut self) -> Result<(), String> {
        match &self.state {
            HidConnection::Attaching { rx, .. } => match rx.try_recv() {
                Ok(Ok(ep)) => {
                    // Queue the click before the keyboard shortcut. Don't
                    // replay stale input after a slow device connection.
                    let fresh = self
                        .pending_since
                        .is_some_and(|start| start.elapsed() <= ATTACH_INPUT_LIMIT);
                    let failed = fresh
                        && (self
                            .pending_mouse
                            .iter()
                            .any(|&report| ep.submit_mouse(report).is_err())
                            || (!self.pending_keys.is_empty()
                                && ep.submit_keys(&self.pending_keys).is_err()));
                    self.clear_pending();
                    if failed || ep.is_disconnected() {
                        self.registry.retire_signin(ep);
                        self.state = HidConnection::Backoff(
                            Instant::now() + self.backend.backoff_duration(),
                        );
                    } else {
                        self.state = HidConnection::Live(ep);
                    }
                }
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => {
                    return Err("sign-in HID attach worker stopped".into());
                }
                Ok(Err(_err)) => {
                    self.clear_pending();
                    self.state =
                        HidConnection::Backoff(Instant::now() + self.backend.backoff_duration());
                }
            },
            HidConnection::Backoff(at) => {
                if Instant::now() >= *at {
                    self.state =
                        Self::open(Arc::clone(&self.backend), Arc::clone(&self.registry), None)?;
                }
            }
            HidConnection::Retiring => return Err("sign-in HID worker stopped".into()),
            HidConnection::Live(ep) => {
                if ep.is_disconnected() {
                    let HidConnection::Live(stale) =
                        std::mem::replace(&mut self.state, HidConnection::Retiring)
                    else {
                        unreachable!()
                    };
                    self.state = Self::open(
                        Arc::clone(&self.backend),
                        Arc::clone(&self.registry),
                        Some(stale),
                    )?;
                }
            }
        }
        Ok(())
    }

    fn clear_pending(&mut self) {
        self.pending_since = None;
        self.pending_keys.clear();
        self.pending_mouse.clear();
    }

    fn begin_pending(&mut self) {
        let now = Instant::now();
        if self
            .pending_since
            .is_some_and(|start| now.duration_since(start) > ATTACH_INPUT_LIMIT)
        {
            self.clear_pending();
        }
        self.pending_since.get_or_insert(now);
    }

    fn submit_keys(&mut self, tap: &[[u8; KBD_REPORT_LEN]]) -> Result<(), String> {
        self.poll()?;
        match &self.state {
            HidConnection::Attaching { .. } => {
                self.begin_pending();
                if self.pending_keys.len() + tap.len() > HID_QUEUE_CAP {
                    self.clear_pending();
                    return Err("sign-in keyboard queue full".into());
                }
                self.pending_keys.extend_from_slice(tap);
                Ok(())
            }
            HidConnection::Backoff(_) | HidConnection::Retiring => {
                Err("sign-in HID endpoint is unavailable".into())
            }
            HidConnection::Live(ep) => ep.submit_keys(tap),
        }
    }

    fn submit_mouse(&mut self, report: [u8; MOUSE_REPORT_LEN]) -> Result<(), String> {
        self.poll()?;
        match &self.state {
            HidConnection::Attaching { .. } => {
                self.begin_pending();
                push_mouse_report(&mut self.pending_mouse, report);
                Ok(())
            }
            HidConnection::Backoff(_) | HidConnection::Retiring => {
                Err("sign-in HID endpoint is unavailable".into())
            }
            HidConnection::Live(ep) => ep.submit_mouse(report),
        }
    }

    #[cfg(test)]
    fn ready(&self) -> bool {
        matches!(self.state, HidConnection::Live(_))
    }
}

impl Drop for SignInHidCore {
    fn drop(&mut self) {
        self.clear_pending();
        match std::mem::replace(&mut self.state, HidConnection::Retiring) {
            HidConnection::Attaching { cancel, .. } => cancel.cancel(),
            HidConnection::Live(ep) => self.registry.retire_signin(ep),
            HidConnection::Backoff(_) | HidConnection::Retiring => {}
        }
    }
}

/// SetupAPI enumerates the interface without opening or attaching a device.
#[cfg(windows)]
pub(crate) fn driver_available() -> bool {
    driver::query_vhci_interface_path().is_ok()
}

#[cfg(windows)]
struct WindowsBackend;

#[cfg(windows)]
impl AttachBackend for WindowsBackend {
    fn attach(
        &self,
        _slot: usize,
        port: u16,
        bus_id: &str,
        cancel: &Arc<CancelToken>,
    ) -> Result<(), String> {
        driver::attach_vhci(port, bus_id, cancel).map(|_| ())
    }
}

#[cfg(windows)]
static GLOBAL_REGISTRY: std::sync::OnceLock<Arc<SessionRegistry>> = std::sync::OnceLock::new();

#[cfg(windows)]
fn global_registry() -> Arc<SessionRegistry> {
    Arc::clone(GLOBAL_REGISTRY.get_or_init(SessionRegistry::new))
}

/// Native Rust Windows Xbox 360 virtual controller output slot (`0..4`).
///
/// Drop-in compatible with `windows_output::Output`.
#[cfg(windows)]
pub struct Output {
    inner: OutputCore,
}

#[cfg(windows)]
impl Output {
    /// Opens an on-demand virtual Xbox 360 controller on `slot` (`0..4`).
    /// Driver discovery and USB/IP attachment both run off the input thread.
    pub fn new(slot: usize) -> Result<Self, String> {
        let inner = OutputCore::new(Arc::new(WindowsBackend), global_registry(), slot)?;
        Ok(Self { inner })
    }

    #[cfg(test)]
    fn new_with_backend(
        backend: Arc<dyn AttachBackend>,
        registry: Arc<SessionRegistry>,
        slot: usize,
    ) -> Result<Self, String> {
        let inner = OutputCore::new(backend, registry, slot)?;
        Ok(Self { inner })
    }

    pub fn ready(&self) -> bool {
        self.inner.ready()
    }

    pub fn failure(&self) -> Option<&str> {
        self.inner.failure()
    }

    pub fn retry_now(&mut self) {
        self.inner.retry_now();
    }

    pub fn reconnecting(&self) -> bool {
        matches!(self.inner.state, Connection::Reconnecting(_))
    }

    /// Submits Xbox output button bits (`1..=17`, bit `0` unused) and SDL-ordered
    /// axes `[LX, LY, RX, RY, LT, RT]` (Y positive down).
    pub fn submit(&mut self, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        self.inner.submit(buttons, axes)
    }

    /// Non-blocking poll for the latest `(low, high)` rumble motor magnitudes (`0..=65535`).
    pub fn feedback(&mut self) -> Option<(u16, u16)> {
        self.inner.feedback()
    }
}

#[cfg(windows)]
pub struct SignInHid {
    inner: SignInHidCore,
}

#[cfg(windows)]
impl SignInHid {
    pub fn new() -> Result<Self, String> {
        let inner = SignInHidCore::new(Arc::new(WindowsBackend), global_registry())?;
        Ok(Self { inner })
    }

    pub fn poll(&mut self) -> Result<(), String> {
        self.inner.poll()
    }

    pub fn submit_keys(&mut self, tap: &[[u8; KBD_REPORT_LEN]]) -> Result<(), String> {
        self.inner.submit_keys(tap)
    }

    pub fn submit_mouse(&mut self, report: [u8; MOUSE_REPORT_LEN]) -> Result<(), String> {
        self.inner.submit_mouse(report)
    }
}

/// Session guard dropped after relay slots to cancel any pending native opens.
#[cfg(windows)]
pub struct RelaySession;

#[cfg(windows)]
impl Drop for RelaySession {
    fn drop(&mut self) {
        if let Some(reg) = GLOBAL_REGISTRY.get() {
            reg.cancel_all();
        }
    }
}
