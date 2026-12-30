//! Isolated unit and loopback USB/IP tests for native Windows Xbox 360 output.
//!
//! All tests use local `127.0.0.1` mock USB/IP clients and never probe, open,
//! attach, or modify any real Windows driver or controller device.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::queue::{InputQueue, QUEUE_CAPACITY};
use super::usbip::{
    BUSID_FIELD_LEN, CMD_SUBMIT, CMD_UNLINK, CancelToken, DIR_IN, DIR_OUT, ERR_CONNRESET,
    EXPORT_IMPORT_BODY_LEN, LocalEndpoint, MAX_OUT_PAYLOAD, OP_REP_IMPORT, OP_REQ_DEVLIST,
    OP_REQ_IMPORT, RET_SUBMIT, RET_UNLINK, URB_HEADER_LEN, USBIP_VERSION,
};
use super::xbox360::{
    self, BIT_XBOX_A, BIT_XBOX_B, BIT_XBOX_BACK, BIT_XBOX_DOWN, BIT_XBOX_GUIDE, BIT_XBOX_LB,
    BIT_XBOX_LEFT, BIT_XBOX_LS, BIT_XBOX_LT, BIT_XBOX_RB, BIT_XBOX_RIGHT, BIT_XBOX_RS, BIT_XBOX_RT,
    BIT_XBOX_START, BIT_XBOX_UP, BIT_XBOX_X, BIT_XBOX_Y, BTN_A, BTN_B, BTN_BACK, BTN_DPAD_DOWN,
    BTN_DPAD_LEFT, BTN_DPAD_RIGHT, BTN_DPAD_UP, BTN_GUIDE, BTN_L_SHOULDER, BTN_L_THUMB,
    BTN_R_SHOULDER, BTN_R_THUMB, BTN_START, BTN_X, BTN_Y, DEVICE_DESCRIPTOR, InputState,
    XBOX360_PID, XBOX360_REPORT_LEN, XBOX360_VID,
};
use super::{AttachBackend, MAX_SLOTS, OutputCore, SessionRegistry};

/// Mock USB/IP client speaking the v0x0111 wire protocol over IPv4 loopback.
struct MockUsbIpClient {
    stream: TcpStream,
    seq: u32,
}

impl MockUsbIpClient {
    fn connect_and_import(port: u16, bus_id: &str) -> Result<Self, String> {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .map_err(|e| format!("connect loopback port {port}: {e}"))?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

        let mut req = [0u8; 8 + BUSID_FIELD_LEN];
        req[0..2].copy_from_slice(&USBIP_VERSION.to_be_bytes());
        req[2..4].copy_from_slice(&OP_REQ_IMPORT.to_be_bytes());
        let b = bus_id.as_bytes();
        req[8..8 + b.len()].copy_from_slice(b);
        stream
            .write_all(&req)
            .map_err(|e| format!("write OP_REQ_IMPORT: {e}"))?;
        stream.flush().map_err(|e| format!("flush import: {e}"))?;

        let mut hdr = [0u8; 8];
        stream
            .read_exact(&mut hdr)
            .map_err(|e| format!("read OP_REP_IMPORT header: {e}"))?;
        let ver = u16::from_be_bytes([hdr[0], hdr[1]]);
        let cmd = u16::from_be_bytes([hdr[2], hdr[3]]);
        let status = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
        if ver != USBIP_VERSION || cmd != OP_REP_IMPORT || status != 0 {
            return Err(format!(
                "import rejected: ver=0x{ver:04x} cmd=0x{cmd:04x} status={status}"
            ));
        }

        let mut body = [0u8; EXPORT_IMPORT_BODY_LEN];
        stream
            .read_exact(&mut body)
            .map_err(|e| format!("read OP_REP_IMPORT body: {e}"))?;
        let vid = u16::from_be_bytes([body[300], body[301]]);
        let pid = u16::from_be_bytes([body[302], body[303]]);
        if vid != XBOX360_VID || pid != XBOX360_PID {
            return Err(format!("unexpected vid:pid {vid:04x}:{pid:04x}"));
        }

        Ok(Self { stream, seq: 0 })
    }

    fn submit_urb(
        &mut self,
        ep: u32,
        dir: u32,
        setup: [u8; 8],
        out_data: &[u8],
        xfer_len: u32,
    ) -> Result<Vec<u8>, String> {
        self.seq += 1;
        let seq = self.seq;
        let mut hdr = [0u8; URB_HEADER_LEN];
        hdr[0..4].copy_from_slice(&CMD_SUBMIT.to_be_bytes());
        hdr[4..8].copy_from_slice(&seq.to_be_bytes());
        hdr[12..16].copy_from_slice(&dir.to_be_bytes());
        hdr[16..20].copy_from_slice(&ep.to_be_bytes());
        hdr[24..28].copy_from_slice(&xfer_len.to_be_bytes());
        hdr[40..48].copy_from_slice(&setup);

        self.stream
            .write_all(&hdr)
            .map_err(|e| format!("write CMD_SUBMIT: {e}"))?;
        if dir == DIR_OUT && !out_data.is_empty() {
            self.stream
                .write_all(out_data)
                .map_err(|e| format!("write OUT payload: {e}"))?;
        }
        self.stream.flush().map_err(|e| format!("flush URB: {e}"))?;
        self.read_submit(seq, dir)
    }

    fn read_submit(&mut self, seq: u32, dir: u32) -> Result<Vec<u8>, String> {
        let mut ret = [0u8; URB_HEADER_LEN];
        self.stream
            .read_exact(&mut ret)
            .map_err(|e| format!("read RET_SUBMIT: {e}"))?;
        let rcmd = u32::from_be_bytes([ret[0], ret[1], ret[2], ret[3]]);
        let rseq = u32::from_be_bytes([ret[4], ret[5], ret[6], ret[7]]);
        let status = i32::from_be_bytes([ret[20], ret[21], ret[22], ret[23]]);
        let actual_len = u32::from_be_bytes([ret[24], ret[25], ret[26], ret[27]]) as usize;
        if rcmd != RET_SUBMIT || rseq != seq || status != 0 {
            return Err(format!(
                "bad RET_SUBMIT cmd={rcmd} seq={rseq} (want {seq}) status={status}"
            ));
        }

        if dir == DIR_IN {
            let mut payload = vec![0u8; actual_len];
            if actual_len > 0 {
                self.stream
                    .read_exact(&mut payload)
                    .map_err(|e| format!("read IN payload: {e}"))?;
            }
            Ok(payload)
        } else {
            Ok(Vec::new())
        }
    }

    fn poll_ep1_in(&mut self) -> Result<[u8; XBOX360_REPORT_LEN], String> {
        let data = self.submit_urb(1, DIR_IN, [0; 8], &[], XBOX360_REPORT_LEN as u32)?;
        data.try_into()
            .map_err(|v: Vec<u8>| format!("unexpected report len {}", v.len()))
    }

    fn send_rumble(&mut self, left: u8, right: u8) -> Result<(), String> {
        let pkt = [0x00, 0x08, 0x00, left, right, 0x00, 0x00, 0x00];
        let _ = self.submit_urb(1, DIR_OUT, [0; 8], &pkt, 8)?;
        Ok(())
    }

    fn send_raw_submit_async(&mut self, ep: u32, dir: u32, xfer_len: u32) -> Result<u32, String> {
        self.seq += 1;
        let seq = self.seq;
        let mut hdr = [0u8; URB_HEADER_LEN];
        hdr[0..4].copy_from_slice(&CMD_SUBMIT.to_be_bytes());
        hdr[4..8].copy_from_slice(&seq.to_be_bytes());
        hdr[12..16].copy_from_slice(&dir.to_be_bytes());
        hdr[16..20].copy_from_slice(&ep.to_be_bytes());
        hdr[24..28].copy_from_slice(&xfer_len.to_be_bytes());
        self.stream
            .write_all(&hdr)
            .map_err(|e| format!("write async CMD_SUBMIT: {e}"))?;
        self.stream.flush().map_err(|e| e.to_string())?;
        Ok(seq)
    }

    fn send_unlink(&mut self, unlink_seq: u32) -> Result<i32, String> {
        self.seq += 1;
        let seq = self.seq;
        let mut hdr = [0u8; URB_HEADER_LEN];
        hdr[0..4].copy_from_slice(&CMD_UNLINK.to_be_bytes());
        hdr[4..8].copy_from_slice(&seq.to_be_bytes());
        hdr[20..24].copy_from_slice(&unlink_seq.to_be_bytes());
        self.stream
            .write_all(&hdr)
            .map_err(|e| format!("write CMD_UNLINK: {e}"))?;
        self.stream.flush().map_err(|e| e.to_string())?;

        let mut ret = [0u8; URB_HEADER_LEN];
        self.stream
            .read_exact(&mut ret)
            .map_err(|e| format!("read RET_UNLINK: {e}"))?;
        let rcmd = u32::from_be_bytes([ret[0], ret[1], ret[2], ret[3]]);
        let rseq = u32::from_be_bytes([ret[4], ret[5], ret[6], ret[7]]);
        let status = i32::from_be_bytes([ret[20], ret[21], ret[22], ret[23]]);
        if rcmd != RET_UNLINK || rseq != seq {
            return Err(format!("bad RET_UNLINK cmd={rcmd} seq={rseq} (want {seq})"));
        }
        Ok(status)
    }

    fn shutdown(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// Configurable mock attach backend connecting isolated loopback clients.
struct MockLoopbackBackend {
    attach_calls: AtomicUsize,
    block_attach: AtomicBool,
    fail_attach: Mutex<Option<String>>,
    attach_timeout: Duration,
    backoff: Duration,
    clients: Mutex<Vec<Option<MockUsbIpClient>>>,
}

impl MockLoopbackBackend {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            attach_calls: AtomicUsize::new(0),
            block_attach: AtomicBool::new(false),
            fail_attach: Mutex::new(None),
            attach_timeout: Duration::from_secs(3),
            backoff: Duration::from_millis(50),
            clients: Mutex::new((0..MAX_SLOTS).map(|_| None).collect()),
        })
    }

    fn with_timeouts(attach_timeout: Duration, backoff: Duration) -> Arc<Self> {
        Arc::new(Self {
            attach_calls: AtomicUsize::new(0),
            block_attach: AtomicBool::new(false),
            fail_attach: Mutex::new(None),
            attach_timeout,
            backoff,
            clients: Mutex::new((0..MAX_SLOTS).map(|_| None).collect()),
        })
    }

    fn take_client(&self, slot: usize) -> Option<MockUsbIpClient> {
        self.clients.lock().unwrap()[slot].take()
    }
}

impl AttachBackend for MockLoopbackBackend {
    fn attach(
        &self,
        slot: usize,
        port: u16,
        bus_id: &str,
        cancel: &Arc<CancelToken>,
    ) -> Result<(), String> {
        self.attach_calls.fetch_add(1, Ordering::SeqCst);
        while self.block_attach.load(Ordering::SeqCst) {
            if cancel.is_cancelled() {
                return Err("mock attach cancelled".to_string());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if let Some(err) = self.fail_attach.lock().unwrap().clone() {
            return Err(err);
        }
        let client = MockUsbIpClient::connect_and_import(port, bus_id)?;
        self.clients.lock().unwrap()[slot] = Some(client);
        Ok(())
    }

    fn attach_timeout(&self) -> Duration {
        self.attach_timeout
    }

    fn backoff_duration(&self) -> Duration {
        self.backoff
    }
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !pred() {
        assert!(Instant::now() < deadline, "timed out waiting for condition");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn every_stick_y_value_preserves_normalized_travel() {
    for value in i16::MIN..=i16::MAX {
        let normalized = f64::from(value) / if value < 0 { 32768.0 } else { 32767.0 };
        let expected = -normalized * if value < 0 { 32767.0 } else { 32768.0 };
        let state = InputState::from_padrelay(0, [value, value, value, value, 0, 0]);
        assert_eq!(state.lx, value);
        assert_eq!(state.rx, value);
        assert_eq!(state.ly, expected.round() as i16, "left {value}");
        assert_eq!(state.ry, state.ly, "right {value}");
    }
}

#[test]
fn encode_buttons_axes_triggers_and_rumble() {
    // Bit 0 and bits >= 18 are ignored.
    assert_eq!(
        InputState::from_padrelay(1 | (1 << 18) | (1 << 63), [0; 6]),
        InputState::NEUTRAL
    );

    let button_cases: [(u64, u16); 15] = [
        (BIT_XBOX_A, BTN_A),
        (BIT_XBOX_B, BTN_B),
        (BIT_XBOX_X, BTN_X),
        (BIT_XBOX_Y, BTN_Y),
        (BIT_XBOX_LB, BTN_L_SHOULDER),
        (BIT_XBOX_RB, BTN_R_SHOULDER),
        (BIT_XBOX_LS, BTN_L_THUMB),
        (BIT_XBOX_RS, BTN_R_THUMB),
        (BIT_XBOX_BACK, BTN_BACK),
        (BIT_XBOX_START, BTN_START),
        (BIT_XBOX_GUIDE, BTN_GUIDE),
        (BIT_XBOX_UP, BTN_DPAD_UP),
        (BIT_XBOX_DOWN, BTN_DPAD_DOWN),
        (BIT_XBOX_LEFT, BTN_DPAD_LEFT),
        (BIT_XBOX_RIGHT, BTN_DPAD_RIGHT),
    ];
    for (bit, want_mask) in button_cases {
        let st = InputState::from_padrelay(bit, [0; 6]);
        assert_eq!(st.buttons, want_mask);
        assert_eq!(st.lt, 0);
        assert_eq!(st.rt, 0);
    }

    // SDL order [LX, LY, RX, RY, LT, RT], Y inverted (SDL +down -> Xbox +up).
    let st = InputState::from_padrelay(0, [7000, -4000, -11000, 6000, 16384, 32767]);
    assert_eq!(
        st,
        InputState {
            buttons: 0,
            lt: 128,
            rt: 255,
            lx: 7000,
            ly: 4000,
            rx: -11000,
            ry: -6000,
        }
    );

    // Extreme values: i16::MIN Y saturates to i16::MAX, negative triggers clamp to 0.
    let extreme =
        InputState::from_padrelay(0, [i16::MIN, i16::MIN, i16::MAX, i16::MAX, -500, i16::MIN]);
    assert_eq!(extreme.lx, i16::MIN);
    assert_eq!(extreme.ly, i16::MAX);
    assert_eq!(extreme.rx, i16::MAX);
    assert_eq!(extreme.ry, i16::MIN);
    assert_eq!(extreme.lt, 0);
    assert_eq!(extreme.rt, 0);

    // Digital LT/RT bits force 255 even when analog trigger is 0 or partial.
    let digital = InputState::from_padrelay(BIT_XBOX_LT | BIT_XBOX_RT, [0, 0, 0, 0, 100, 0]);
    assert_eq!(digital.lt, 255);
    assert_eq!(digital.rt, 255);

    // Rumble packet parsing and scaling.
    assert_eq!(
        xbox360::parse_rumble_packet(&[0x00, 0x08, 0x00, 0, 255, 0, 0, 0]),
        Some((0, 65535))
    );
    assert_eq!(
        xbox360::parse_rumble_packet(&[0x00, 0x08, 0x00, 1, 128, 0, 0, 0]),
        Some((257, 128 * 257))
    );
    // LED or short packets are ignored.
    assert_eq!(xbox360::parse_rumble_packet(&[0x01, 0x03, 0x06]), None);
    assert_eq!(xbox360::parse_rumble_packet(&[0x00, 0x08, 0x00, 5]), None);
}

#[test]
fn descriptors_and_ep0_control_transfers() {
    let cfg = xbox360::build_config_descriptor();
    let total_len = u16::from_le_bytes([cfg[2], cfg[3]]) as usize;
    assert_eq!(total_len, cfg.len());
    assert_eq!(cfg[4], 4); // 4 interfaces

    // GET_DESCRIPTOR (Device)
    let dev =
        xbox360::handle_control_transfer([0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 18, 0], "296013F");
    assert_eq!(dev, DEVICE_DESCRIPTOR);

    // GET_DESCRIPTOR (String 0 = en-US LangID, String 3 = serial)
    let lang =
        xbox360::handle_control_transfer([0x80, 0x06, 0x00, 0x03, 0x00, 0x00, 64, 0], "296013F");
    assert_eq!(lang, vec![0x04, 0x03, 0x09, 0x04]);

    let ser = xbox360::handle_control_transfer(
        [0x80, 0x06, 0x03, 0x03, 0x09, 0x04, 64, 0],
        "296013F-2-2",
    );
    assert_eq!(ser[0] as usize, ser.len());
    assert_eq!(ser[1], 0x03);

    // Vendor capabilities query (0xC1, 0x01, wValue=0x0100)
    let caps =
        xbox360::handle_control_transfer([0xC1, 0x01, 0x00, 0x01, 0x00, 0x00, 20, 0], "296013F");
    assert_eq!(caps.len(), 20);
    assert_eq!(&caps[0..4], &[0x00, 0x14, 0xFF, 0xFF]);

    // Truncation to wLength
    let short_dev =
        xbox360::handle_control_transfer([0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 8, 0], "296013F");
    assert_eq!(short_dev, &DEVICE_DESCRIPTOR[..8]);
}

#[test]
fn bounded_queue_coalescing_and_overflow() {
    let q = InputQueue::new();
    // Initial neutral report is pre-queued.
    assert_eq!(
        q.pop_wait(Duration::from_millis(10), || false),
        super::queue::PopOutcome::Report(InputState::NEUTRAL)
    );

    // Stick-only moves coalesce into one entry.
    q.push(InputState {
        lx: 100,
        ..InputState::NEUTRAL
    });
    q.push(InputState {
        lx: 200,
        ..InputState::NEUTRAL
    });
    assert_eq!(
        q.pop_wait(Duration::from_millis(10), || false),
        super::queue::PopOutcome::Report(InputState {
            lx: 200,
            ..InputState::NEUTRAL
        })
    );
    assert_eq!(q.overflows(), 0);

    // Monotonic trigger sweep coalesces middle values while preserving start and peak.
    q.push(InputState {
        lt: 10,
        ..InputState::NEUTRAL
    });
    q.push(InputState {
        lt: 50,
        ..InputState::NEUTRAL
    });
    q.push(InputState {
        lt: 120,
        ..InputState::NEUTRAL
    });
    q.push(InputState {
        lt: 40,
        ..InputState::NEUTRAL
    });
    assert_eq!(
        q.pop_wait(Duration::from_millis(10), || false),
        super::queue::PopOutcome::Report(InputState {
            lt: 10,
            ..InputState::NEUTRAL
        })
    );
    assert_eq!(
        q.pop_wait(Duration::from_millis(10), || false),
        super::queue::PopOutcome::Report(InputState {
            lt: 120,
            ..InputState::NEUTRAL
        })
    );
    assert_eq!(
        q.pop_wait(Duration::from_millis(10), || false),
        super::queue::PopOutcome::Report(InputState {
            lt: 40,
            ..InputState::NEUTRAL
        })
    );

    // Distinct button transitions beyond capacity count overflows cleanly.
    for i in 0..(QUEUE_CAPACITY + 5) {
        let btn = if i % 2 == 0 { BTN_A } else { BTN_B };
        q.push(InputState {
            buttons: btn,
            ..InputState::NEUTRAL
        });
    }
    assert_eq!(q.overflows(), 5);
}

/// Use the actual native output, replacing only the driver with a loopback
/// peer. No attach, device lookup or changes to the Windows desktop.
#[cfg(windows)]
pub(crate) fn measurement_pair(slot: usize) -> (super::Output, impl FnMut() -> Option<bool>) {
    let backend = MockLoopbackBackend::new();
    let mut output =
        super::Output::new_with_backend(backend.clone(), SessionRegistry::new(), slot).unwrap();
    wait_until(Duration::from_secs(3), || {
        output.submit(0, [0; 6]).unwrap();
        output.ready()
    });
    let mut reader = backend.take_client(slot).unwrap();
    (output, move || {
        let report = reader.poll_ep1_in().unwrap();
        Some(u16::from_le_bytes([report[2], report[3]]) & BTN_A != 0)
    })
}

#[test]
fn loopback_button_trigger_rumble_and_ep0_and_unlink() {
    let backend = MockLoopbackBackend::new();
    let registry = SessionRegistry::new();
    let mut out = OutputCore::new(backend.clone(), registry, 0).unwrap();

    wait_until(Duration::from_secs(2), || {
        out.submit(0, [0; 6]).unwrap();
        out.ready()
    });
    let mut client = backend.take_client(0).expect("mock client connected");

    // EP0 GET_DESCRIPTOR (Device) over loopback USB/IP.
    let dev_desc = client
        .submit_urb(
            0,
            DIR_IN,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 18, 0],
            &[],
            18,
        )
        .unwrap();
    assert_eq!(dev_desc, DEVICE_DESCRIPTOR);

    // Initial neutral report.
    let neutral = InputState::NEUTRAL.build_report();
    assert_eq!(client.poll_ep1_in().unwrap(), neutral);

    // Submit A + RT digital + axes; skip any cached neutral repeat.
    let axes = [1234, 5678, -9000, -1000, 16384, 0];
    out.submit(BIT_XBOX_A | BIT_XBOX_RT, axes).unwrap();
    let want = InputState::from_padrelay(BIT_XBOX_A | BIT_XBOX_RT, axes).build_report();
    let mut got = client.poll_ep1_in().unwrap();
    if got == neutral {
        got = client.poll_ep1_in().unwrap();
    }
    assert_eq!(got, want);

    // Latest-wins rumble feedback over EP1 OUT.
    client.send_rumble(10, 20).unwrap();
    client.send_rumble(200, 100).unwrap();
    assert_eq!(out.feedback(), Some((200 * 257, 100 * 257)));
    assert_eq!(out.feedback(), None);

    // Auxiliary EP2 IN stays pending and is unlinked cleanly with -ECONNRESET.
    let aux_seq = client.send_raw_submit_async(2, DIR_IN, 32).unwrap();
    assert_eq!(client.send_unlink(aux_seq).unwrap(), ERR_CONNRESET);
    // Unlinking a non-existent/already-completed seq returns 0.
    assert_eq!(client.send_unlink(aux_seq).unwrap(), 0);
}

#[test]
fn disconnect_stops_motors_reconnects_and_replays_live_state() {
    let backend = MockLoopbackBackend::new();
    let registry = SessionRegistry::new();
    let mut out = OutputCore::new(backend.clone(), registry, 0).unwrap();

    wait_until(Duration::from_secs(2), || {
        out.submit(BIT_XBOX_A, [0; 6]).unwrap();
        out.ready()
    });
    let mut client1 = backend.take_client(0).unwrap();
    let neutral = InputState::NEUTRAL.build_report();
    let want_a = InputState::from_padrelay(BIT_XBOX_A, [0; 6]).build_report();
    let mut r = client1.poll_ep1_in().unwrap();
    if r == neutral {
        r = client1.poll_ep1_in().unwrap();
    }
    assert_eq!(r, want_a);

    // Drop the client TCP stream to simulate driver disconnect.
    client1.shutdown();
    drop(client1);

    // Wait until Output notices disconnect on submit, stops motors, and re-attaches.
    wait_until(Duration::from_secs(2), || {
        out.submit(BIT_XBOX_B, [0; 6]).unwrap();
        backend.attach_calls.load(Ordering::SeqCst) >= 2
    });
    assert_eq!(out.feedback(), Some((0, 0)));

    wait_until(Duration::from_secs(2), || {
        out.submit(BIT_XBOX_B, [0; 6]).unwrap();
        out.ready()
    });
    let mut client2 = backend.take_client(0).expect("reconnected client");
    let want_b = InputState::from_padrelay(BIT_XBOX_B, [0; 6]).build_report();
    let mut got = client2.poll_ep1_in().unwrap();
    if got == neutral {
        got = client2.poll_ep1_in().unwrap();
    }
    assert_eq!(got, want_b);
}

#[test]
fn rapid_usb_drops_wait_for_windows_then_resume_current_input() {
    let backend =
        MockLoopbackBackend::with_timeouts(Duration::from_secs(2), Duration::from_secs(2));
    let mut out = OutputCore::new(backend.clone(), SessionRegistry::new(), 0).unwrap();
    for _ in 0..2 {
        wait_until(Duration::from_secs(2), || {
            out.submit(0, [0; 6]).unwrap();
            out.ready()
        });
        backend.take_client(0).unwrap().shutdown();
        wait_until(Duration::from_secs(2), || {
            out.submit(0, [0; 6]).unwrap();
            !out.ready()
        });
        assert_eq!(out.feedback(), Some((0, 0)));
    }
    for _ in 0..100 {
        out.submit(BIT_XBOX_A, [0; 6]).unwrap();
    }
    assert_eq!(backend.attach_calls.load(Ordering::SeqCst), 2);
    assert!(matches!(out.state, super::Connection::Reconnecting(_)));
    out.retry_now();
    wait_until(Duration::from_secs(2), || {
        out.submit(BIT_XBOX_B, [0; 6]).unwrap();
        out.ready()
    });
    let mut recovered = backend.take_client(0).unwrap();
    assert_eq!(
        recovered.poll_ep1_in().unwrap(),
        InputState::NEUTRAL.build_report()
    );
    assert_eq!(
        recovered.poll_ep1_in().unwrap(),
        InputState::from_padrelay(BIT_XBOX_B, [0; 6]).build_report()
    );
}

#[test]
fn drop_drains_neutral_report_before_closing() {
    let backend = MockLoopbackBackend::new();
    let registry = SessionRegistry::new();
    let mut out = OutputCore::new(backend.clone(), registry, 0).unwrap();

    wait_until(Duration::from_secs(2), || {
        out.submit(BIT_XBOX_X, [12000, -12000, 0, 0, 32767, 0])
            .unwrap();
        out.ready()
    });
    let mut client = backend.take_client(0).unwrap();
    let neutral = InputState::NEUTRAL.build_report();
    let pressed =
        InputState::from_padrelay(BIT_XBOX_X, [12000, -12000, 0, 0, 32767, 0]).build_report();

    // Consume initial neutral and pressed report.
    assert_eq!(client.poll_ep1_in().unwrap(), neutral);
    assert_eq!(client.poll_ep1_in().unwrap(), pressed);

    // Drop Output on a background thread while the client polls for the final neutral report.
    let dropper = std::thread::spawn(move || {
        drop(out);
    });

    let mut saw_neutral = false;
    for _ in 0..16 {
        match client.poll_ep1_in() {
            Ok(rep) if rep == neutral => {
                saw_neutral = true;
                break;
            }
            Ok(_) => continue,
            Err(_) => break,
        }
    }
    assert!(saw_neutral, "expected neutral release report before close");
    dropper.join().expect("Output drop completed cleanly");
}

#[test]
fn four_active_slots_independent_endpoints_and_serials() {
    let backend = MockLoopbackBackend::new();
    let registry = SessionRegistry::new();
    let mut outputs: Vec<OutputCore> = (0..MAX_SLOTS)
        .map(|slot| OutputCore::new(backend.clone(), Arc::clone(&registry), slot).unwrap())
        .collect();

    for (slot, out) in outputs.iter_mut().enumerate() {
        let bit = 1u64 << (slot + 1);
        wait_until(Duration::from_secs(2), || {
            out.submit(bit, [0; 6]).unwrap();
            out.ready()
        });
    }

    let neutral = InputState::NEUTRAL.build_report();
    let mut serials = std::collections::HashSet::new();
    for (slot, out) in outputs.iter_mut().enumerate() {
        let mut client = backend.take_client(slot).expect("slot client");
        let ser = client
            .submit_urb(
                0,
                DIR_IN,
                [0x80, 0x06, 0x03, 0x03, 0x09, 0x04, 64, 0],
                &[],
                64,
            )
            .unwrap();
        assert!(serials.insert(ser), "duplicate serial on slot {slot}");

        let bit = 1u64 << (slot + 1);
        let axes = [1000 * (slot as i16 + 1), 0, 0, 0, 0, 32767];
        out.submit(bit, axes).unwrap();
        let want = InputState::from_padrelay(bit, axes).build_report();
        let mut got = [0u8; XBOX360_REPORT_LEN];
        for _ in 0..8 {
            got = client.poll_ep1_in().unwrap();
            if got == want {
                break;
            }
            assert!(got == neutral || got != want);
        }
        assert_eq!(got, want, "slot {slot} mismatch");

        let left = (30 + slot * 20) as u8;
        let right = (40 + slot * 20) as u8;
        client.send_rumble(left, right).unwrap();
        assert_eq!(
            out.feedback(),
            Some((u16::from(left) * 257, u16::from(right) * 257))
        );
    }
}

#[test]
fn rejects_devlist_wrong_busid_second_client_and_malformed_urbs() {
    let cancel = CancelToken::new();
    let mut ep = LocalEndpoint::start(0, Duration::from_secs(3), Arc::clone(&cancel)).unwrap();
    let port = ep.port();
    let bus_id = ep.bus_id_str().to_owned();

    // 1. OP_REQ_DEVLIST must be rejected (no discovery).
    {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let mut req = [0u8; 8];
        req[0..2].copy_from_slice(&USBIP_VERSION.to_be_bytes());
        req[2..4].copy_from_slice(&OP_REQ_DEVLIST.to_be_bytes());
        s.write_all(&req).unwrap();
        let mut buf = [0u8; 8];
        assert!(s.read_exact(&mut buf).is_err(), "DEVLIST must not succeed");
    }

    // 2. OP_REQ_IMPORT with wrong bus ID must be rejected with status=1.
    {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let mut req = [0u8; 8 + BUSID_FIELD_LEN];
        req[0..2].copy_from_slice(&USBIP_VERSION.to_be_bytes());
        req[2..4].copy_from_slice(&OP_REQ_IMPORT.to_be_bytes());
        req[8..13].copy_from_slice(b"99-99");
        s.write_all(&req).unwrap();
        let mut rep = [0u8; 8];
        s.read_exact(&mut rep).unwrap();
        assert_eq!(u16::from_be_bytes([rep[2], rep[3]]), OP_REP_IMPORT);
        assert_ne!(u32::from_be_bytes([rep[4], rep[5], rep[6], rep[7]]), 0);
    }

    // 3. Valid bus ID succeeds, and listener immediately closes to reject a second client.
    let mut client = MockUsbIpClient::connect_and_import(port, &bus_id).unwrap();
    ep.wait_imported(Duration::from_secs(1)).unwrap();
    assert!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err(),
        "second client must not connect after import"
    );

    // 4. Oversized DIR_OUT transfer_buffer_len terminates the connection cleanly.
    let mut bad_hdr = [0u8; URB_HEADER_LEN];
    bad_hdr[0..4].copy_from_slice(&CMD_SUBMIT.to_be_bytes());
    bad_hdr[4..8].copy_from_slice(&99u32.to_be_bytes());
    bad_hdr[12..16].copy_from_slice(&DIR_OUT.to_be_bytes());
    bad_hdr[16..20].copy_from_slice(&1u32.to_be_bytes());
    bad_hdr[24..28].copy_from_slice(&((MAX_OUT_PAYLOAD as u32) + 1).to_be_bytes());
    client.stream.write_all(&bad_hdr).unwrap();
    let _ = client.stream.flush();

    wait_until(Duration::from_secs(2), || ep.is_disconnected());
    assert_eq!(ep.queue_overflows(), 0);
    ep.close();
}

#[test]
fn slot_bounds_probe_failure_timeout_and_cancellation() {
    let backend =
        MockLoopbackBackend::with_timeouts(Duration::from_millis(120), Duration::from_millis(40));
    *backend.fail_attach.lock().unwrap() = Some("simulated missing usbip-win2".to_string());
    let registry = SessionRegistry::new();

    // Out-of-range slot fails before probing driver.
    assert!(OutputCore::new(backend.clone(), Arc::clone(&registry), MAX_SLOTS).is_err());
    assert_eq!(backend.attach_calls.load(Ordering::SeqCst), 0);

    // Even discovery of a missing driver must run off the input thread.
    let mut failed = OutputCore::new(backend.clone(), Arc::clone(&registry), 0).unwrap();
    wait_until(Duration::from_secs(2), || {
        failed.submit(0, [0; 6]).unwrap();
        failed.failure().is_some()
    });
    assert!(
        failed
            .failure()
            .unwrap()
            .contains("simulated missing usbip-win2")
    );
    assert_eq!(backend.attach_calls.load(Ordering::SeqCst), 1);
    drop(failed);

    // Clear probe error; test attach timeout -> backoff -> recovery.
    *backend.fail_attach.lock().unwrap() = None;
    backend.block_attach.store(true, Ordering::SeqCst);
    let mut out = OutputCore::new(backend.clone(), Arc::clone(&registry), 0).unwrap();
    wait_until(Duration::from_secs(2), || {
        out.submit(0, [0; 6]).unwrap();
        out.failure().is_some()
    });
    assert!(out.failure().unwrap().contains("timed out"));

    // Unblock attach and confirm automatic backoff recovery.
    backend.block_attach.store(false, Ordering::SeqCst);
    wait_until(Duration::from_secs(2), || {
        out.submit(BIT_XBOX_Y, [0; 6]).unwrap();
        out.ready()
    });
    drop(out);

    // Test SessionRegistry cancellation unblocks a stuck attach promptly.
    backend.block_attach.store(true, Ordering::SeqCst);
    let mut pending = OutputCore::new(backend.clone(), Arc::clone(&registry), 1).unwrap();
    wait_until(Duration::from_secs(1), || {
        backend.attach_calls.load(Ordering::SeqCst) >= 4
    });
    registry.cancel_all();
    wait_until(Duration::from_secs(1), || {
        pending.submit(0, [0; 6]).unwrap();
        pending.failure().is_some()
    });
    assert!(pending.failure().unwrap().contains("cancelled"));
    backend.block_attach.store(false, Ordering::SeqCst);
}

#[cfg(windows)]
#[test]
fn windows_output_wrapper_and_ioctl_layouts() {
    use super::Output;
    use super::driver::{
        AttachIoctl977, AttachIoctl978, AttachIoctl980, AttachIoctl981, DeviceLocation,
        IOCTL_PLUGIN_HARDWARE,
    };
    use std::mem::size_of;

    // Verify exact usbip-win2 IOCTL code and struct sizes matching VIIPER's autoattach_windows.go.
    assert_eq!(IOCTL_PLUGIN_HARDWARE, 0x0022_E000);
    assert_eq!(size_of::<AttachIoctl977>(), 1100);
    assert_eq!(size_of::<AttachIoctl978>(), 1116);
    assert_eq!(size_of::<AttachIoctl980>(), 1120);
    assert_eq!(size_of::<AttachIoctl981>(), 1124);

    // Verify loopback DeviceLocation validation (no real driver opened).
    assert!(DeviceLocation::loopback(0, "1-1").is_err());
    assert!(DeviceLocation::loopback(12345, "").is_err());
    let loc = DeviceLocation::loopback(43210, "7-1").unwrap();
    assert!(loc.host.starts_with(b"127.0.0.1\0"));
    assert!(loc.service.starts_with(b"43210\0"));
    assert!(loc.bus_id.starts_with(b"7-1\0"));

    // Verify public #[cfg(windows)] Output API with isolated mock loopback backend.
    let backend = MockLoopbackBackend::new();
    let registry = SessionRegistry::new();
    let mut out = Output::new_with_backend(backend.clone(), registry, 0).unwrap();
    wait_until(Duration::from_secs(2), || {
        out.submit(BIT_XBOX_START, [0; 6]).unwrap();
        out.ready()
    });
    let mut client = backend.take_client(0).unwrap();
    let neutral = InputState::NEUTRAL.build_report();
    let want = InputState::from_padrelay(BIT_XBOX_START, [0; 6]).build_report();
    let mut got = client.poll_ep1_in().unwrap();
    if got == neutral {
        got = client.poll_ep1_in().unwrap();
    }
    assert_eq!(got, want);
    client.send_rumble(64, 192).unwrap();
    assert_eq!(out.feedback(), Some((64 * 257, 192 * 257)));
    drop(out);
}

#[test]
fn delayed_read_must_consume_a_full_release_during_shutdown() {
    let mut ep = LocalEndpoint::start(1, Duration::from_secs(2), CancelToken::new()).unwrap();
    let mut client = MockUsbIpClient::connect_and_import(ep.port(), ep.bus_id_str()).unwrap();
    ep.wait_imported(Duration::from_secs(1)).unwrap();
    let neutral = InputState::NEUTRAL.build_report();
    assert_eq!(client.poll_ep1_in().unwrap(), neutral);
    let axes = [7500, 8000, 50, 100, 32767, 0];
    ep.submit(BIT_XBOX_B, axes).unwrap();
    assert_ne!(client.poll_ep1_in().unwrap(), neutral);
    ep.submit(BIT_XBOX_A, axes).unwrap();
    ep.submit(BIT_XBOX_B, axes).unwrap();
    let draining = ep.drain_started();
    let closer = std::thread::spawn(move || ep.close());
    wait_until(Duration::from_secs(1), draining);
    assert_eq!(
        client.submit_urb(1, DIR_IN, [0; 8], &[], 7).unwrap(),
        neutral[..7]
    );
    assert_eq!(client.poll_ep1_in().unwrap(), neutral);
    closer.join().unwrap();
}

#[test]
fn short_read_never_loses_a_queued_button_edge() {
    let mut ep = LocalEndpoint::start(0, Duration::from_secs(2), CancelToken::new()).unwrap();
    let mut client = MockUsbIpClient::connect_and_import(ep.port(), ep.bus_id_str()).unwrap();
    ep.wait_imported(Duration::from_secs(1)).unwrap();
    let neutral = InputState::NEUTRAL.build_report();
    assert_eq!(client.poll_ep1_in().unwrap(), neutral);
    ep.submit(BIT_XBOX_A, [0; 6]).unwrap();
    ep.submit(0, [0; 6]).unwrap();
    let pressed = InputState::from_padrelay(BIT_XBOX_A, [0; 6]).build_report();
    assert_eq!(
        client.submit_urb(1, DIR_IN, [0; 8], &[], 2).unwrap(),
        pressed[..2]
    );
    assert_eq!(client.poll_ep1_in().unwrap(), pressed);
    assert_eq!(client.poll_ep1_in().unwrap(), neutral);
}

#[test]
fn pipelined_reads_preserve_button_order_retries_and_the_idle_report() {
    let mut ep = LocalEndpoint::start(0, Duration::from_secs(2), CancelToken::new()).unwrap();
    let mut client = MockUsbIpClient::connect_and_import(ep.port(), ep.bus_id_str()).unwrap();
    ep.wait_imported(Duration::from_secs(1)).unwrap();
    assert_eq!(
        client.poll_ep1_in().unwrap(),
        InputState::NEUTRAL.build_report()
    );

    // Handfuls of already queued reports followed by a read that must wait.
    // A short read cannot consume the transition needed for a full report.
    for i in 1..=12 {
        let axes = [i * 1100, 40, 0, 0, 810, 0];
        let make = |buttons| InputState::from_padrelay(buttons, axes).build_report();
        let [a, both, b, released] = [BIT_XBOX_A, BIT_XBOX_A | BIT_XBOX_B, BIT_XBOX_B, 0];
        for buttons in [a, both, b, released] {
            ep.submit(buttons, axes).unwrap();
        }

        let reads = [
            (a, 20),
            (both, 3),
            (both, 20),
            (b, 20),
            (released, 20),
            (released, 20),
        ];
        let seq = reads.map(|(_, len)| client.send_raw_submit_async(1, DIR_IN, len).unwrap());
        for (seq, (buttons, len)) in seq.into_iter().zip(reads) {
            assert_eq!(
                client.read_submit(seq, DIR_IN).unwrap(),
                make(buttons)[..len as usize]
            );
        }
    }
    assert_eq!(ep.queue_overflows(), 0);
    client.shutdown();
}

#[test]
fn reconnect_preserves_player_serial_and_bus_identity() {
    for slot in [1, 0, 3, 2, 1, 3, 2, 0] {
        let id = super::usbip::SessionIdentity::allocate(slot);
        assert_eq!(id.bus_id, 1);
        assert_eq!(id.dev_id, slot as u32 + 1);
        assert_eq!(id.bus_str, format!("1-{}", slot + 1));
        assert_eq!(
            id.serial,
            ["296013F", "296013F-1-2", "296013F-1-3", "296013F-1-4"][slot]
        );
    }
}

#[test]
fn abort_interrupted_import_without_waiting_for_a_client() {
    let cancel = CancelToken::new();
    let mut ep = LocalEndpoint::start(0, Duration::from_secs(5), Arc::clone(&cancel)).unwrap();
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, ep.port())).unwrap();
    stream.write_all(&[1]).unwrap();
    // Incomplete management header. A timeout is not a cancellation.
    std::thread::sleep(Duration::from_millis(25));
    let start = Instant::now();
    cancel.cancel();
    ep.close();
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn releasing_one_player_leaves_the_others_running_and_orders_reconnect() {
    let registry = SessionRegistry::new();
    let backend = MockLoopbackBackend::new();
    let mut first = OutputCore::new(backend.clone(), registry.clone(), 0).unwrap();
    let mut second = OutputCore::new(backend.clone(), registry.clone(), 1).unwrap();
    wait_until(Duration::from_secs(2), || {
        first.submit(BIT_XBOX_A, [0; 6]).unwrap();
        second.submit(0, [0; 6]).unwrap();
        first.ready() && second.ready()
    });
    let mut a = backend.take_client(0).unwrap();
    let mut b = backend.take_client(1).unwrap();
    let neutral = InputState::NEUTRAL.build_report();
    assert_eq!(a.poll_ep1_in().unwrap(), neutral);
    assert_ne!(a.poll_ep1_in().unwrap(), neutral);
    assert_eq!(b.poll_ep1_in().unwrap(), neutral);
    let super::Connection::Live(ep) = &first.state else {
        unreachable!()
    };
    let draining = ep.drain_started();
    drop(first);
    wait_until(Duration::from_secs(1), draining);
    let mut replacement = OutputCore::new(backend.clone(), registry.clone(), 0).unwrap();
    second.submit(BIT_XBOX_Y, [0; 6]).unwrap();
    assert_eq!(
        b.poll_ep1_in().unwrap(),
        InputState::from_padrelay(BIT_XBOX_Y, [0; 6]).build_report()
    );
    assert_eq!(backend.attach_calls.load(Ordering::SeqCst), 2);
    assert_eq!(a.poll_ep1_in().unwrap(), neutral);
    wait_until(Duration::from_secs(2), || {
        replacement.submit(BIT_XBOX_B, [0; 6]).unwrap();
        replacement.ready()
    });
    assert_eq!(backend.attach_calls.load(Ordering::SeqCst), 3);
    let mut new_client = backend.take_client(0).unwrap();
    assert_eq!(new_client.poll_ep1_in().unwrap(), neutral);
    assert_eq!(
        new_client.poll_ep1_in().unwrap(),
        InputState::from_padrelay(BIT_XBOX_B, [0; 6]).build_report()
    );
    drop((second, replacement));
    registry.cancel_all();
    assert!(
        registry
            .closing
            .iter()
            .all(|slot| slot.lock().unwrap().is_none())
    );
}
