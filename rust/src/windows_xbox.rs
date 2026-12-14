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
mod usbip;
mod xbox360;

#[cfg(test)]
mod tests;
#[cfg(all(test, windows))]
pub(crate) use tests::measurement_pair;
#[cfg(all(test, windows))]
pub(crate) use usbip::queue_pair;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    }
}

enum Connection {
    Retiring,
    Attaching {
        rx: Receiver<Result<LocalEndpoint, String>>,
        cancel: Arc<CancelToken>,
    },
    Live(LocalEndpoint),
    Backoff(Instant, String),
}

struct OutputCore {
    backend: Arc<dyn AttachBackend>,
    registry: Arc<SessionRegistry>,
    slot: usize,
    state: Connection,
    stop_motors: bool,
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

    fn submit(&mut self, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        match &self.state {
            Connection::Attaching { rx, .. } => match rx.try_recv() {
                Ok(Ok(ep)) => self.state = Connection::Live(ep),
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err("Xbox attach worker stopped".into()),
                Ok(Err(err)) => {
                    self.state =
                        Connection::Backoff(Instant::now() + self.backend.backoff_duration(), err);
                    return Ok(());
                }
            },
            Connection::Backoff(at, _) => {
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
        self.state = Self::open(
            Arc::clone(&self.backend),
            Arc::clone(&self.registry),
            self.slot,
            Some(stale),
        )?;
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
            Connection::Backoff(_, _) | Connection::Retiring => {}
        }
    }
}

impl Drop for OutputCore {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn attach_slot(
    backend: Arc<dyn AttachBackend>,
    slot: usize,
    cancel: &Arc<CancelToken>,
) -> Result<LocalEndpoint, String> {
    if cancel.is_cancelled() {
        return Err(format!("attach slot {slot} cancelled"));
    }

    let timeout = backend.attach_timeout();
    let deadline = Instant::now() + timeout;
    let mut endpoint = LocalEndpoint::start(slot, timeout, Arc::clone(cancel))?;
    let port = endpoint.port();
    let bus_id = endpoint.bus_id_str().to_owned();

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
            "virtual Xbox controller on slot {slot} disconnected during attach"
        ));
    }

    Ok(endpoint)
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
