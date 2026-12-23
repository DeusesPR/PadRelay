//! Loopback USB/IP Composite USB HID Boot Keyboard + 16-bit Relative Mouse
//! for Windows sign-in and lock screens (`VID 0x1209`, `PID 0x5052`, bus `2-1`).
//!
//! Uses Windows inbox `usbccgp.sys` + `hidusb.sys` + `kbdhid.sys` / `mouhid.sys`
//! with independent interrupt IN endpoints (`0x81` keyboard, `0x82` mouse).

use std::collections::{HashSet, VecDeque};
use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::usbip::{
    CMD_SUBMIT, CMD_UNLINK, CancelToken, DIR_IN, DIR_OUT, DRAIN_NEUTRAL_TIMEOUT, ERR_CONNRESET,
    ImportDeviceMeta, LoopbackLink, MAX_OUT_PAYLOAD, MAX_PENDING_IN, PendingInUrb, SessionIdentity,
    URB_HEADER_LEN, read_message, write_ret_submit_raw, write_ret_unlink,
};
use super::xbox360::encode_string_descriptor;

pub const HID_VID: u16 = 0x1209;
pub const HID_PID: u16 = 0x5052;
pub const HID_BCD_DEVICE: u16 = 0x0200;
pub const HID_SPEED_FULL: u32 = 2;
pub const HID_NUM_INTERFACES: u8 = 2;
pub const SIGNIN_BUS_STR: &str = "2-1";
pub const SIGNIN_SERIAL: &str = "PRSIGNIN1";
pub const KBD_REPORT_LEN: usize = 8;
pub const MOUSE_REPORT_LEN: usize = 5;
pub const HID_QUEUE_CAP: usize = 64;

const HID_IMPORT_META: ImportDeviceMeta = ImportDeviceMeta {
    vid: HID_VID,
    pid: HID_PID,
    bcd_device: HID_BCD_DEVICE,
    speed: HID_SPEED_FULL,
    class: 0x00,
    subclass: 0x00,
    protocol: 0x00,
    num_interfaces: HID_NUM_INTERFACES,
};

/// Standard USB device descriptor (18 bytes) for a bus-level Composite HID device.
pub const DEVICE_DESCRIPTOR: [u8; 18] = [
    18,   // bLength
    0x01, // bDescriptorType (DEVICE)
    0x00, 0x02, // bcdUSB 2.00
    0x00, // bDeviceClass (defined at interface level -> usbccgp.sys)
    0x00, // bDeviceSubClass
    0x00, // bDeviceProtocol
    0x40, // bMaxPacketSize0 (64)
    0x09, 0x12, // idVendor 0x1209
    0x52, 0x50, // idProduct 0x5052
    0x00, 0x02, // bcdDevice 0x0200
    0x01, // iManufacturer
    0x02, // iProduct
    0x03, // iSerialNumber
    0x01, // bNumConfigurations
];

/// Standard 63-byte USB HID Boot Keyboard report descriptor (USB HID 1.11 Appendix B.1).
pub const KBD_REPORT_DESC: [u8; 63] = [
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x06, // Usage (Keyboard)
    0xA1, 0x01, // Collection (Application)
    0x05, 0x07, //   Usage Page (Keyboard/Keypad)
    0x19, 0xE0, //   Usage Minimum (Left Control)
    0x29, 0xE7, //   Usage Maximum (Right GUI)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x01, //   Logical Maximum (1)
    0x75, 0x01, //   Report Size (1)
    0x95, 0x08, //   Report Count (8)
    0x81, 0x02, //   Input (Data, Variable, Absolute)
    0x95, 0x01, //   Report Count (1)
    0x75, 0x08, //   Report Size (8)
    0x81, 0x01, //   Input (Constant)
    0x95, 0x05, //   Report Count (5)
    0x75, 0x01, //   Report Size (1)
    0x05, 0x08, //   Usage Page (LEDs)
    0x19, 0x01, //   Usage Minimum (Num Lock)
    0x29, 0x05, //   Usage Maximum (Kana)
    0x91, 0x02, //   Output (Data, Variable, Absolute)
    0x95, 0x01, //   Report Count (1)
    0x75, 0x03, //   Report Size (3)
    0x91, 0x01, //   Output (Constant)
    0x95, 0x06, //   Report Count (6)
    0x75, 0x08, //   Report Size (8)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x65, //   Logical Maximum (101)
    0x05, 0x07, //   Usage Page (Keyboard/Keypad)
    0x19, 0x00, //   Usage Minimum (0)
    0x29, 0x65, //   Usage Maximum (101)
    0x81, 0x00, //   Input (Data, Array)
    0xC0, // End Collection
];

/// 52-byte USB HID 16-bit relative mouse report descriptor (`[buttons, dx: i16, dy: i16]`).
pub const MOUSE_REPORT_DESC: [u8; 52] = [
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x02, // Usage (Mouse)
    0xA1, 0x01, // Collection (Application)
    0x09, 0x01, //   Usage (Pointer)
    0xA1, 0x00, //   Collection (Physical)
    0x05, 0x09, //     Usage Page (Button)
    0x19, 0x01, //     Usage Minimum (Button 1)
    0x29, 0x03, //     Usage Maximum (Button 3)
    0x15, 0x00, //     Logical Minimum (0)
    0x25, 0x01, //     Logical Maximum (1)
    0x95, 0x03, //     Report Count (3)
    0x75, 0x01, //     Report Size (1)
    0x81, 0x02, //     Input (Data, Variable, Absolute)
    0x95, 0x01, //     Report Count (1)
    0x75, 0x05, //     Report Size (5)
    0x81, 0x01, //     Input (Constant)
    0x05, 0x01, //     Usage Page (Generic Desktop)
    0x09, 0x30, //     Usage (X)
    0x09, 0x31, //     Usage (Y)
    0x16, 0x01, 0x80, // Logical Minimum (-32767)
    0x26, 0xFF, 0x7F, // Logical Maximum (32767)
    0x75, 0x10, //     Report Size (16)
    0x95, 0x02, //     Report Count (2)
    0x81, 0x06, //     Input (Data, Variable, Relative)
    0xC0, //   End Collection
    0xC0, // End Collection
];

const IFACE0_HID_DESC: [u8; 9] = [
    9,
    0x21,
    0x11,
    0x01,
    0x00,
    0x01,
    0x22,
    KBD_REPORT_DESC.len() as u8,
    0x00,
];

const IFACE1_HID_DESC: [u8; 9] = [
    9,
    0x21,
    0x11,
    0x01,
    0x00,
    0x01,
    0x22,
    MOUSE_REPORT_DESC.len() as u8,
    0x00,
];

pub fn build_config_descriptor() -> Vec<u8> {
    let mut buf = Vec::with_capacity(59);
    buf.extend_from_slice(&[
        9,
        0x02,
        0x00,
        0x00,
        HID_NUM_INTERFACES,
        0x01, // bConfigurationValue
        0x00, // iConfiguration
        0x80, // bmAttributes (bus-powered)
        50,   // bMaxPower (100mA)
    ]);
    // Interface 0: Boot Keyboard, EP1 IN (0x81)
    buf.extend_from_slice(&[9, 0x04, 0x00, 0x00, 0x01, 0x03, 0x01, 0x01, 0x00]);
    buf.extend_from_slice(&IFACE0_HID_DESC);
    buf.extend_from_slice(&[7, 0x05, 0x81, 0x03, 0x08, 0x00, 0x04]);

    // Interface 1: 16-bit Relative Mouse, EP2 IN (0x82)
    buf.extend_from_slice(&[9, 0x04, 0x01, 0x00, 0x01, 0x03, 0x00, 0x00, 0x00]);
    buf.extend_from_slice(&IFACE1_HID_DESC);
    buf.extend_from_slice(&[7, 0x05, 0x82, 0x03, 0x08, 0x00, 0x02]);

    let total_len = buf.len() as u16;
    buf[2..4].copy_from_slice(&total_len.to_le_bytes());
    buf
}

pub fn string_descriptor(index: u8) -> Option<Vec<u8>> {
    match index {
        0 => Some(vec![0x04, 0x03, 0x09, 0x04]),
        1 => Some(encode_string_descriptor("PadRelay")),
        2 => Some(encode_string_descriptor("PadRelay Sign-in Input")),
        3 => Some(encode_string_descriptor(SIGNIN_SERIAL)),
        _ => None,
    }
}

pub fn handle_control_transfer(setup: [u8; 8]) -> Vec<u8> {
    let bm_request_type = setup[0];
    let b_request = setup[1];
    let w_value = u16::from_le_bytes([setup[2], setup[3]]);
    let w_index = u16::from_le_bytes([setup[4], setup[5]]);
    let w_length = usize::from(u16::from_le_bytes([setup[6], setup[7]]));

    let mut data: Vec<u8> = match (bm_request_type, b_request) {
        (_, 0x00) => vec![0x00, 0x00],
        (0x00, 0x05 | 0x09) => return Vec::new(),
        (0x80, 0x08) => vec![0x01],
        (0x80, 0x06) => {
            let desc_type = (w_value >> 8) as u8;
            let desc_index = (w_value & 0xff) as u8;
            match desc_type {
                0x01 => DEVICE_DESCRIPTOR.to_vec(),
                0x02 => build_config_descriptor(),
                0x03 => string_descriptor(desc_index).unwrap_or_default(),
                _ => Vec::new(),
            }
        }
        (0x81, 0x06) => {
            let desc_type = (w_value >> 8) as u8;
            let iface = (w_index & 0xff) as u8;
            match (iface, desc_type) {
                (0, 0x21) => IFACE0_HID_DESC.to_vec(),
                (0, 0x22) => KBD_REPORT_DESC.to_vec(),
                (1, 0x21) => IFACE1_HID_DESC.to_vec(),
                (1, 0x22) => MOUSE_REPORT_DESC.to_vec(),
                _ => Vec::new(),
            }
        }
        // HID Class IN requests (GET_REPORT, GET_IDLE, GET_PROTOCOL)
        (0xA1, 0x01) => match w_index & 0xff {
            0 => vec![0u8; KBD_REPORT_LEN],
            1 => vec![0u8; MOUSE_REPORT_LEN],
            _ => Vec::new(),
        },
        (0xA1, 0x02) => vec![0x00],
        (0xA1, 0x03) => vec![0x01],
        _ => Vec::new(),
    };

    if data.len() > w_length {
        data.truncate(w_length);
    }
    data
}

// Keep a complete tap (including the final release) together. Never trim
// half a shortcut from a stalled endpoint and deliver its remaining keys.
fn push_key_tap(queue: &mut VecDeque<[u8; KBD_REPORT_LEN]>, tap: &[[u8; KBD_REPORT_LEN]]) {
    if queue.len() + tap.len() > HID_QUEUE_CAP {
        queue.clear();
        queue.push_back([0; KBD_REPORT_LEN]);
        return;
    }
    queue.extend(tap.iter().copied());
}

pub(super) fn push_mouse_report(queue: &mut VecDeque<[u8; MOUSE_REPORT_LEN]>, next: [u8; 5]) {
    if let Some(back) = queue.back_mut()
        && back[0] == next[0]
    {
        let dx = i16::from_le_bytes([back[1], back[2]])
            .saturating_add(i16::from_le_bytes([next[1], next[2]]))
            .clamp(-32_767, 32_767);
        let dy = i16::from_le_bytes([back[3], back[4]])
            .saturating_add(i16::from_le_bytes([next[3], next[4]]))
            .clamp(-32_767, 32_767);
        let x = dx.to_le_bytes();
        let y = dy.to_le_bytes();
        back[1..3].copy_from_slice(&x);
        back[3..5].copy_from_slice(&y);
        return;
    }
    if queue.len() >= HID_QUEUE_CAP {
        queue.clear();
        queue.push_back([0; MOUSE_REPORT_LEN]);
        return;
    }
    queue.push_back(next);
}

struct ReportQueue<const N: usize> {
    reports: VecDeque<[u8; N]>,
    pending_urbs: VecDeque<PendingInUrb>,
    last_sent: [u8; N],
    /// With the writer now, so it may not have arrived yet.
    writing: Option<[u8; N]>,
    draining_neutral: bool,
    drain_done: bool,
    closed: bool,
}

impl<const N: usize> ReportQueue<N> {
    fn new() -> Self {
        Self {
            reports: VecDeque::new(),
            pending_urbs: VecDeque::new(),
            last_sent: [0u8; N],
            writing: None,
            draining_neutral: false,
            drain_done: false,
            closed: false,
        }
    }
}

struct ReportEndpoint<const N: usize> {
    mu: Mutex<ReportQueue<N>>,
    cv: Condvar,
}

impl<const N: usize> ReportEndpoint<N> {
    fn new() -> Self {
        Self {
            mu: Mutex::new(ReportQueue::new()),
            cv: Condvar::new(),
        }
    }

    fn enqueue_with(&self, push_fn: impl FnOnce(&mut VecDeque<[u8; N]>)) -> bool {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard.closed || guard.draining_neutral {
            return false;
        }
        push_fn(&mut guard.reports);
        self.cv.notify_all();
        true
    }

    fn enqueue_urb(&self, urb: PendingInUrb) -> io::Result<()> {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard.pending_urbs.len() >= MAX_PENDING_IN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "too many pending HID IN URBs",
            ));
        }
        guard.pending_urbs.push_back(urb);
        self.cv.notify_all();
        Ok(())
    }

    fn unlink(&self, seq: u32) -> bool {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard.pending_urbs.iter().position(|u| u.seq == seq) {
            guard.pending_urbs.remove(pos);
            true
        } else {
            false
        }
    }

    fn drain_neutral(&self, release_needed: fn(&[u8; N]) -> bool, timeout: Duration) {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        let needs = !guard.closed
            && [&guard.last_sent]
                .into_iter()
                .chain(&guard.writing)
                .chain(&guard.reports)
                .any(release_needed);
        if !needs {
            return;
        }
        guard.draining_neutral = true;
        guard.drain_done = false;
        guard.reports.clear();
        guard.reports.push_back([0u8; N]);
        self.cv.notify_all();

        let deadline = Instant::now() + timeout;
        while !guard.closed && !guard.drain_done {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let (next, _) = self
                .cv
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|e| e.into_inner());
            guard = next;
        }
        guard.draining_neutral = false;
    }

    fn close(&self) {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        guard.closed = true;
        self.cv.notify_all();
    }

    fn run_worker(&self, writer: &Mutex<TcpStream>, cancel: &CancelToken) {
        loop {
            let (urb, report) = {
                let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if guard.closed || cancel.is_cancelled() {
                        return;
                    }
                    if !guard.pending_urbs.is_empty() && !guard.reports.is_empty() {
                        let urb = guard.pending_urbs.pop_front().unwrap();
                        let report = guard.reports.pop_front().unwrap();
                        guard.writing = Some(report);
                        break (urb, report);
                    }
                    guard = self.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
            };

            let len = report.len().min(urb.max_len);
            if write_ret_submit_raw(writer, urb.seq, len as u32, &report[..len]).is_err() {
                cancel.cancel();
                return;
            }

            let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
            guard.last_sent = report;
            guard.writing = None;
            if guard.draining_neutral && guard.reports.is_empty() {
                guard.drain_done = true;
                self.cv.notify_all();
            }
        }
    }
}

pub(crate) fn signin_identity() -> SessionIdentity {
    SessionIdentity {
        bus_id: 2,
        dev_id: 1,
        bus_str: SIGNIN_BUS_STR.to_string(),
        serial: SIGNIN_SERIAL.to_string(),
    }
}

struct HidEndpointState {
    kbd: ReportEndpoint<KBD_REPORT_LEN>,
    mouse: ReportEndpoint<MOUSE_REPORT_LEN>,
    link: LoopbackLink,
}

impl HidEndpointState {
    fn new() -> Self {
        Self {
            kbd: ReportEndpoint::new(),
            mouse: ReportEndpoint::new(),
            link: LoopbackLink::new(),
        }
    }

    fn mark_disconnected(&self) {
        self.link.mark_disconnected();
        self.kbd.close();
        self.mouse.close();
    }
}

/// Live local USB/IP endpoint exposing the Composite Sign-in HID device (`2-1`).
pub(crate) struct HidEndpoint {
    identity: SessionIdentity,
    port: u16,
    state: Arc<HidEndpointState>,
    cancel: Arc<CancelToken>,
    worker: Option<JoinHandle<()>>,
}

impl HidEndpoint {
    pub fn start(accept_timeout: Duration, cancel: Arc<CancelToken>) -> Result<Self, String> {
        let (listener, port) = LoopbackLink::bind_listener()?;
        let identity = signin_identity();
        let state = Arc::new(HidEndpointState::new());

        let stopping = Arc::clone(&state);
        cancel.on_cancel(move || {
            stopping.link.shutdown_stream();
            stopping.mark_disconnected();
            if !stopping.link.imported.load(Ordering::Acquire) {
                stopping
                    .link
                    .mark_import_failed("Sign-in HID endpoint attach cancelled".into());
            }
        });

        let state_bg = Arc::clone(&state);
        let cancel_bg = Arc::clone(&cancel);
        let worker = thread::Builder::new()
            .name("signin-hid-usbip".to_string())
            .spawn(move || {
                run_hid_endpoint_server(listener, &state_bg, &cancel_bg, accept_timeout);
            })
            .map_err(|e| format!("failed to spawn sign-in HID USB/IP thread: {e}"))?;

        Ok(Self {
            identity,
            port,
            state,
            cancel,
            worker: Some(worker),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn bus_id_str(&self) -> &str {
        &self.identity.bus_str
    }

    pub fn wait_imported(&self, timeout: Duration) -> Result<(), String> {
        self.state
            .link
            .wait_imported(timeout, &self.cancel, "Sign-in HID attach cancelled")
    }

    pub fn is_disconnected(&self) -> bool {
        self.state.link.is_disconnected()
    }

    pub fn submit_keys(&self, tap: &[[u8; KBD_REPORT_LEN]]) -> Result<(), String> {
        if self.is_disconnected() {
            return Err("virtual sign-in HID disconnected".to_string());
        }
        if !self.state.kbd.enqueue_with(|q| push_key_tap(q, tap)) {
            return Err("virtual sign-in HID disconnected".to_string());
        }
        Ok(())
    }

    pub fn submit_mouse(&self, report: [u8; MOUSE_REPORT_LEN]) -> Result<(), String> {
        if self.is_disconnected() {
            return Err("virtual sign-in HID disconnected".to_string());
        }
        if !self
            .state
            .mouse
            .enqueue_with(|q| push_mouse_report(q, report))
        {
            return Err("virtual sign-in HID disconnected".to_string());
        }
        Ok(())
    }

    pub fn close(&mut self) {
        if self.state.link.closing.swap(true, Ordering::AcqRel) {
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            return;
        }

        if self.state.link.imported.load(Ordering::Acquire) && !self.is_disconnected() {
            self.state
                .kbd
                .drain_neutral(|r| *r != [0; KBD_REPORT_LEN], DRAIN_NEUTRAL_TIMEOUT);
            self.state
                .mouse
                .drain_neutral(|r| r[0] != 0, DRAIN_NEUTRAL_TIMEOUT);
        }

        self.cancel.cancel();

        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for HidEndpoint {
    fn drop(&mut self) {
        self.close();
    }
}

fn run_hid_endpoint_server(
    listener: TcpListener,
    state: &Arc<HidEndpointState>,
    cancel: &Arc<CancelToken>,
    accept_timeout: Duration,
) {
    let identity = signin_identity();
    let Some(stream) =
        state
            .link
            .accept_client(listener, &identity, HID_IMPORT_META, cancel, accept_timeout)
    else {
        return;
    };

    let _ = run_hid_urb_stream(stream, state, cancel);

    state.mark_disconnected();
    state.link.shutdown_stream();
    state.link.set_stream(None);
}

fn run_hid_urb_stream(
    mut reader: TcpStream,
    state: &Arc<HidEndpointState>,
    cancel: &Arc<CancelToken>,
) -> io::Result<()> {
    let writer = Arc::new(Mutex::new(reader.try_clone()?));
    let kbd_worker = {
        let state_kbd = Arc::clone(state);
        let writer_kbd = Arc::clone(&writer);
        let cancel_kbd = Arc::clone(cancel);
        thread::Builder::new()
            .name("hid-kbd-in".to_string())
            .spawn(move || state_kbd.kbd.run_worker(&writer_kbd, &cancel_kbd))?
    };
    let mouse_worker = {
        let state_mouse = Arc::clone(state);
        let writer_mouse = Arc::clone(&writer);
        let cancel_mouse = Arc::clone(cancel);
        thread::Builder::new()
            .name("hid-mouse-in".to_string())
            .spawn(move || state_mouse.mouse.run_worker(&writer_mouse, &cancel_mouse))?
    };

    let read_result = run_hid_urb_reader(&mut reader, state, &writer, cancel);

    state.kbd.close();
    state.mouse.close();
    state.link.shutdown_stream();
    let _ = kbd_worker.join();
    let _ = mouse_worker.join();

    read_result
}

fn run_hid_urb_reader(
    reader: &mut TcpStream,
    state: &Arc<HidEndpointState>,
    writer: &Arc<Mutex<TcpStream>>,
    cancel: &Arc<CancelToken>,
) -> io::Result<()> {
    let mut hdr = [0u8; URB_HEADER_LEN];
    let mut out_scratch = Vec::new();
    let mut other_in: HashSet<u32> = HashSet::new();

    while !cancel.is_cancelled() {
        read_message(reader, &mut hdr, cancel, None)?;

        let cmd = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let seq = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
        let dir = u32::from_be_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let ep = u32::from_be_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);

        if cmd == CMD_UNLINK {
            let unlink_seq = u32::from_be_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
            let found = state.kbd.unlink(unlink_seq)
                || state.mouse.unlink(unlink_seq)
                || other_in.remove(&unlink_seq);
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
            write_ret_submit_raw(writer, seq, xfer_len as u32, &[])?;
            continue;
        }

        // DIR_IN
        match ep {
            0 => {
                let mut resp = handle_control_transfer(setup);
                if resp.len() > xfer_len {
                    resp.truncate(xfer_len);
                }
                write_ret_submit_raw(writer, seq, resp.len() as u32, &resp)?;
            }
            1 => {
                state.kbd.enqueue_urb(PendingInUrb {
                    seq,
                    max_len: xfer_len,
                })?;
            }
            2 => {
                state.mouse.enqueue_urb(PendingInUrb {
                    seq,
                    max_len: xfer_len,
                })?;
            }
            _ => {
                if other_in.len() >= MAX_PENDING_IN {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "too many pending auxiliary IN URBs",
                    ));
                }
                other_in.insert(seq);
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpStream};

    use super::super::usbip::{
        BUSID_FIELD_LEN, EXPORT_IMPORT_BODY_LEN, OP_REP_IMPORT, OP_REQ_DEVLIST, OP_REQ_IMPORT,
        RET_SUBMIT, RET_UNLINK, USBIP_VERSION,
    };

    fn connect_and_import(port: u16, bus_id: &str) -> Result<(TcpStream, Vec<u8>), String> {
        let mut stream =
            TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let mut req = [0u8; 8 + BUSID_FIELD_LEN];
        req[0..2].copy_from_slice(&USBIP_VERSION.to_be_bytes());
        req[2..4].copy_from_slice(&OP_REQ_IMPORT.to_be_bytes());
        let bytes = bus_id.as_bytes();
        req[8..8 + bytes.len()].copy_from_slice(bytes);
        stream.write_all(&req).map_err(|e| e.to_string())?;

        let mut hdr = [0u8; 8];
        stream.read_exact(&mut hdr).map_err(|e| e.to_string())?;
        let status = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
        if status != 0 {
            return Err(format!("rejected status {status}"));
        }
        let mut body = vec![0u8; EXPORT_IMPORT_BODY_LEN];
        stream.read_exact(&mut body).map_err(|e| e.to_string())?;
        Ok((stream, body))
    }

    fn send_submit(
        stream: &mut TcpStream,
        seq: u32,
        ep: u32,
        dir: u32,
        setup: [u8; 8],
        out: &[u8],
        xfer_len: u32,
    ) {
        let mut hdr = [0u8; URB_HEADER_LEN];
        hdr[0..4].copy_from_slice(&CMD_SUBMIT.to_be_bytes());
        hdr[4..8].copy_from_slice(&seq.to_be_bytes());
        hdr[12..16].copy_from_slice(&dir.to_be_bytes());
        hdr[16..20].copy_from_slice(&ep.to_be_bytes());
        hdr[24..28].copy_from_slice(&xfer_len.to_be_bytes());
        hdr[40..48].copy_from_slice(&setup);
        stream.write_all(&hdr).unwrap();
        if dir == DIR_OUT && !out.is_empty() {
            stream.write_all(out).unwrap();
        }
        stream.flush().unwrap();
    }

    fn read_ret_submit(stream: &mut TcpStream) -> (u32, Vec<u8>) {
        let mut ret = [0u8; URB_HEADER_LEN];
        stream.read_exact(&mut ret).unwrap();
        assert_eq!(
            u32::from_be_bytes([ret[0], ret[1], ret[2], ret[3]]),
            RET_SUBMIT
        );
        let seq = u32::from_be_bytes([ret[4], ret[5], ret[6], ret[7]]);
        let len = u32::from_be_bytes([ret[24], ret[25], ret[26], ret[27]]) as usize;
        let mut payload = vec![0u8; len];
        if len > 0 {
            stream.read_exact(&mut payload).unwrap();
        }
        (seq, payload)
    }

    #[test]
    fn descriptors_and_control_requests_are_valid() {
        let cfg = build_config_descriptor();
        assert_eq!(cfg.len(), 59);
        assert_eq!(u16::from_le_bytes([cfg[2], cfg[3]]), 59);
        assert_eq!(
            IFACE0_HID_DESC[7..9],
            (KBD_REPORT_DESC.len() as u16).to_le_bytes()
        );
        assert_eq!(
            IFACE1_HID_DESC[7..9],
            (MOUSE_REPORT_DESC.len() as u16).to_le_bytes()
        );

        let dev = handle_control_transfer([0x80, 0x06, 0x00, 0x01, 0, 0, 18, 0]);
        assert_eq!(dev, DEVICE_DESCRIPTOR);
        assert_eq!(
            handle_control_transfer([0x81, 0x06, 0x00, 0x22, 0, 0, 64, 0]),
            KBD_REPORT_DESC
        );
        assert_eq!(
            handle_control_transfer([0x81, 0x06, 0x00, 0x22, 1, 0, 64, 0]),
            MOUSE_REPORT_DESC
        );
        assert_eq!(
            handle_control_transfer([0xA1, 0x01, 0x00, 0x01, 0, 0, 8, 0]),
            vec![0; 8]
        );
        assert_eq!(
            handle_control_transfer([0xA1, 0x01, 0x00, 0x01, 1, 0, 8, 0]),
            vec![0; 5]
        );
    }

    #[test]
    fn loopback_hid_endpoint_delivers_keys_coalesced_mouse_unlink_and_drain() {
        let cancel = CancelToken::new();
        let mut ep = HidEndpoint::start(Duration::from_secs(3), Arc::clone(&cancel)).unwrap();
        assert_eq!(ep.bus_id_str(), SIGNIN_BUS_STR);

        // OP_REQ_DEVLIST must be rejected without consuming the listener.
        {
            let mut probe = TcpStream::connect((Ipv4Addr::LOCALHOST, ep.port())).unwrap();
            let mut devlist = [0u8; 8];
            devlist[0..2].copy_from_slice(&USBIP_VERSION.to_be_bytes());
            devlist[2..4].copy_from_slice(&OP_REQ_DEVLIST.to_be_bytes());
            probe.write_all(&devlist).unwrap();
            let mut dummy = [0u8; 8];
            assert!(probe.read(&mut dummy).unwrap_or(0) == 0);
        }

        // Wrong busid must be rejected cleanly.
        assert!(connect_and_import(ep.port(), "1-1").is_err());

        // Real import on "2-1".
        let (mut stream, body) = connect_and_import(ep.port(), "2-1").unwrap();
        ep.wait_imported(Duration::from_secs(2)).unwrap();
        assert_eq!(u16::from_be_bytes([body[300], body[301]]), HID_VID);
        assert_eq!(u16::from_be_bytes([body[302], body[303]]), HID_PID);
        assert_eq!(body[311], HID_NUM_INTERFACES);
        let _ = OP_REP_IMPORT;

        // Control EP0 OUT (SET_IDLE) succeeds with 0-byte ack.
        send_submit(
            &mut stream,
            1,
            0,
            DIR_OUT,
            [0x21, 0x0A, 0, 0, 0, 0, 0, 0],
            &[],
            0,
        );
        assert_eq!(read_ret_submit(&mut stream), (1, vec![]));

        // Control EP0 IN report descriptor check.
        send_submit(
            &mut stream,
            2,
            0,
            DIR_IN,
            [0x81, 0x06, 0x00, 0x22, 0, 0, 63, 0],
            &[],
            63,
        );
        assert_eq!(read_ret_submit(&mut stream), (2, KBD_REPORT_DESC.to_vec()));

        // Queue mouse deltas with equal buttons -> coalesces into one report;
        // button change -> preserves separate report edge.
        ep.submit_mouse([0, 10, 0, 20, 0]).unwrap();
        ep.submit_mouse([0, 5, 0, 0xFE, 0xFF]).unwrap(); // +5, -2 -> net 15, 18
        ep.submit_mouse([1, 0, 0, 0, 0]).unwrap(); // left click edge preserved

        send_submit(&mut stream, 3, 2, DIR_IN, [0; 8], &[], 8);
        assert_eq!(read_ret_submit(&mut stream), (3, vec![0, 15, 0, 18, 0]));
        send_submit(&mut stream, 4, 2, DIR_IN, [0; 8], &[], 8);
        assert_eq!(read_ret_submit(&mut stream), (4, vec![1, 0, 0, 0, 0]));

        // Keyboard queue preserves make/break cleanly.
        ep.submit_keys(&[[0, 0, 0x1E, 0, 0, 0, 0, 0]]).unwrap();
        send_submit(&mut stream, 5, 1, DIR_IN, [0; 8], &[], 8);
        assert_eq!(
            read_ret_submit(&mut stream),
            (5, vec![0, 0, 0x1E, 0, 0, 0, 0, 0])
        );

        // CMD_UNLINK removes a waiting EP2 IN URB cleanly.
        send_submit(&mut stream, 6, 2, DIR_IN, [0; 8], &[], 8);
        std::thread::sleep(Duration::from_millis(20));
        let mut unlink = [0u8; URB_HEADER_LEN];
        unlink[0..4].copy_from_slice(&CMD_UNLINK.to_be_bytes());
        unlink[4..8].copy_from_slice(&7u32.to_be_bytes());
        unlink[20..24].copy_from_slice(&6u32.to_be_bytes());
        stream.write_all(&unlink).unwrap();
        stream.flush().unwrap();
        let mut ret = [0u8; URB_HEADER_LEN];
        stream.read_exact(&mut ret).unwrap();
        assert_eq!(
            u32::from_be_bytes([ret[0], ret[1], ret[2], ret[3]]),
            RET_UNLINK
        );
        assert_eq!(
            i32::from_be_bytes([ret[20], ret[21], ret[22], ret[23]]),
            ERR_CONNRESET
        );

        // Closing while key (0x1E) and mouse button (1) are held drains neutral
        // release reports when pending IN URBs are posted.
        send_submit(&mut stream, 8, 1, DIR_IN, [0; 8], &[], 8);
        send_submit(&mut stream, 9, 2, DIR_IN, [0; 8], &[], 8);
        let closer = thread::spawn(move || ep.close());
        let mut seen = [read_ret_submit(&mut stream), read_ret_submit(&mut stream)];
        seen.sort_by_key(|r| r.0);
        assert_eq!(seen[0], (8, vec![0; 8]));
        assert_eq!(seen[1], (9, vec![0; 5]));
        closer.join().unwrap();
    }

    #[test]
    fn shutdown_releases_whatever_the_unfinished_write_leaves_held() {
        const DOWN: [u8; KBD_REPORT_LEN] = [0, 0, 0x1E, 0, 0, 0, 0, 0];
        const UP: [u8; KBD_REPORT_LEN] = [0; KBD_REPORT_LEN];
        for (last_sent, writing, release) in [(DOWN, UP, true), (UP, DOWN, true), (UP, UP, false)] {
            let endpoint = ReportEndpoint::new();
            {
                let mut queue = endpoint.mu.lock().unwrap();
                queue.last_sent = last_sent;
                queue.writing = Some(writing);
            }
            endpoint.drain_neutral(|r| *r != UP, Duration::ZERO);
            let queued = &endpoint.mu.lock().unwrap().reports;
            assert_eq!(queued.iter().eq([&UP]), release);
        }
    }

    #[test]
    fn stalled_keyboard_resets_instead_of_splitting_shortcuts() {
        let mut queue = VecDeque::from([[1; 8]; HID_QUEUE_CAP - 2]);
        push_key_tap(&mut queue, &[[9; 8], [1; 8], [9; 8], [0; 8]]);
        assert_eq!(queue, [[0; 8]]);
    }

    #[test]
    fn core_buffers_events_while_attaching_and_flushes_when_live() {
        use super::super::{AttachBackend, SessionRegistry, SignInHidCore};

        struct MockAttach(Mutex<Option<thread::JoinHandle<TcpStream>>>);
        impl AttachBackend for MockAttach {
            fn attach(
                &self,
                _slot: usize,
                port: u16,
                bus_id: &str,
                _cancel: &Arc<CancelToken>,
            ) -> Result<(), String> {
                let bus = bus_id.to_string();
                let handle = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(30));
                    let (stream, _) = connect_and_import(port, &bus).unwrap();
                    stream
                });
                *self.0.lock().unwrap() = Some(handle);
                Ok(())
            }
        }

        let backend = Arc::new(MockAttach(Mutex::new(None)));
        let registry = SessionRegistry::new();
        let mut hid = SignInHidCore::new(backend.clone(), registry.clone()).unwrap();
        assert!(!hid.ready());

        // Discard an old tap and movement as a unit if an attach stalls.
        hid.submit_keys(&[[0, 0, 0x28, 0, 0, 0, 0, 0], [0; 8]])
            .unwrap();
        hid.submit_mouse([1, 90, 0, 0, 0]).unwrap();
        hid.pending_since = Some(Instant::now() - Duration::from_secs(1));
        // Fresh input during Attaching must still be delivered in order.
        hid.submit_keys(&[[0, 0, 0x1E, 0, 0, 0, 0, 0], [0; 8]])
            .unwrap();
        hid.submit_mouse([0, 12, 0, 0, 0]).unwrap();
        hid.submit_mouse([0, 8, 0, -4i16 as u8, 0xFF]).unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        while !hid.ready() {
            assert!(
                Instant::now() < deadline,
                "SignInHidCore did not become Live"
            );
            hid.poll().unwrap();
            thread::sleep(Duration::from_millis(5));
        }

        let mut stream = backend.0.lock().unwrap().take().unwrap().join().unwrap();
        send_submit(&mut stream, 1, 1, DIR_IN, [0; 8], &[], 8);
        send_submit(&mut stream, 2, 1, DIR_IN, [0; 8], &[], 8);
        send_submit(&mut stream, 3, 2, DIR_IN, [0; 8], &[], 8);

        let mut got = [
            read_ret_submit(&mut stream),
            read_ret_submit(&mut stream),
            read_ret_submit(&mut stream),
        ];
        got.sort_by_key(|r| r.0);
        assert_eq!(got[0], (1, vec![0, 0, 0x1E, 0, 0, 0, 0, 0]));
        assert_eq!(got[1], (2, vec![0; 8]));
        assert_eq!(got[2], (3, vec![0, 20, 0, 0xFC, 0xFF]));

        drop(hid);
        registry.cancel_all();
    }

    #[test]
    fn core_reports_error_in_backoff_after_failed_attach() {
        use super::super::{AttachBackend, SessionRegistry, SignInHidCore};

        struct FailingAttach;
        impl AttachBackend for FailingAttach {
            fn attach(
                &self,
                _slot: usize,
                _port: u16,
                _bus_id: &str,
                _cancel: &Arc<CancelToken>,
            ) -> Result<(), String> {
                Err("vhci attach failed".into())
            }
        }

        let registry = SessionRegistry::new();
        let mut hid = SignInHidCore::new(Arc::new(FailingAttach), registry.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut saw_key_err = false;
        let mut saw_mouse_err = false;
        while Instant::now() < deadline && !(saw_key_err && saw_mouse_err) {
            if hid
                .submit_keys(&[[0, 0, 0x1E, 0, 0, 0, 0, 0], [0; 8]])
                .is_err()
            {
                saw_key_err = true;
            }
            if hid.submit_mouse([1, 0, 0, 0, 0]).is_err() {
                saw_mouse_err = true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(saw_key_err, "submit_key silently succeeded in Backoff");
        assert!(saw_mouse_err, "submit_mouse silently succeeded in Backoff");
        drop(hid);
        registry.cancel_all();
    }
}
