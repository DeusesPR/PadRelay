//! Read-only Steam Controller puck signal monitor.
//!
//! [`Monitor`] watches one supplied SDL gamepad path and publishes RSSI samples
//! from that device's status collection. It does not write, send a feature
//! report, scan for another node, or synthesize a reading.
//!
//! Windows accepts only `\\?\HID#VID_28DE&PID_1304&MI_0x&Col03#…` or the same
//! path for product `0x1305`, where `x` is `2`, `3`, `4`, or `5`. Linux accepts
//! only `/dev/hidrawN` after sysfs shows vendor `0x28de`, the requested product,
//! and USB interface 2 through 5. The Linux kernel exposes one hidraw node per
//! interface, so Windows collection `Col03` is not a separate node there; the
//! same observed status report (`0x7B`, signed dBm at byte 9) is required.
//! Other platforms return `None`.
//!
//! The status wait is 6500 ms, matching the standalone Windows monitor. A
//! timeout clears the current sample and, after at least one valid sample,
//! increments [`Reading::timeouts`]. Min and max stay until [`Monitor::reset`].

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle;

#[cfg(target_os = "linux")]
#[path = "signal/linux.rs"]
mod linux;
#[cfg(windows)]
#[path = "signal/windows.rs"]
mod windows;

/// How long one status wait runs before the current sample is cleared.
pub(crate) const STATUS_WAIT: Duration = Duration::from_millis(6_500);

/// Input reports are larger than the 13-byte status prefix Windows copies out.
pub(crate) const REPORT_BUFFER: usize = 256;

const VALVE_VENDOR: u32 = 0x28de;

/// One published view of the puck signal.
///
/// `dbm`, `min`, and `max` are `None` when no valid sample is held. Valid
/// samples are signed dBm in `-127..=-1`. `min` is the weakest sample and
/// `max` is the strongest.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    pub dbm: Option<i32>,
    pub min: Option<i32>,
    pub max: Option<i32>,
    pub packets: u64,
    pub timeouts: u64,
}

/// Background reader for one verified puck status path.
pub struct Monitor {
    state: Arc<State>,
    thread: Mutex<Option<JoinHandle<()>>>,
    #[cfg(windows)]
    stop_event: OwnedHandle,
    #[cfg(target_os = "linux")]
    wake: OwnedFd,
}

/// Latest sample, or an empty reading when the worker has not seen one.
impl Monitor {
    /// Start a reader for `path` when it is the status collection of `product`.
    ///
    /// `product` is `0x1304` or `0x1305` and must be the product encoded by the
    /// path. Returns `None` when the path is a different device, a different
    /// collection, or this platform cannot monitor it.
    pub fn start(path: &str, product: u16) -> Option<Self> {
        if !applicable(path, product) {
            return None;
        }
        spawn_reader(path, product)
    }

    pub fn snapshot(&self) -> Reading {
        self.state.snapshot()
    }

    /// Keep the current sample and set min and max to it. Counters return to zero.
    ///
    /// When the current sample is empty, min and max become empty too.
    pub fn reset(&self) {
        self.state.reset();
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        #[cfg(windows)]
        windows::wake_reader(&self.stop_event, &self.state);
        #[cfg(target_os = "linux")]
        linux::wake_reader(&self.wake);
        let thread = {
            let mut slot = self
                .thread
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            slot.take()
        };
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReportWait {
    Status([u8; 13]),
    Timeout,
    Stop,
}

#[derive(Default)]
pub(crate) struct State {
    dbm: AtomicI32,
    min: AtomicI32,
    max: AtomicI32,
    packets: AtomicU64,
    timeouts: AtomicU64,
    stop: AtomicBool,
    #[cfg(windows)]
    device: Mutex<Option<OwnedHandle>>,
}

impl State {
    pub(crate) fn snapshot(&self) -> Reading {
        Reading {
            dbm: observed(self.dbm.load(Ordering::Acquire)),
            min: observed(self.min.load(Ordering::Acquire)),
            max: observed(self.max.load(Ordering::Acquire)),
            packets: self.packets.load(Ordering::Acquire),
            timeouts: self.timeouts.load(Ordering::Acquire),
        }
    }

    pub(crate) fn reset(&self) {
        let current = self.dbm.load(Ordering::Acquire);
        if valid_dbm(current) {
            self.min.store(current, Ordering::Release);
            self.max.store(current, Ordering::Release);
        } else {
            self.min.store(0, Ordering::Release);
            self.max.store(0, Ordering::Release);
        }
        self.packets.store(0, Ordering::Release);
        self.timeouts.store(0, Ordering::Release);
    }

    /// Apply one completed status wait. `false` means the worker should exit.
    pub(crate) fn apply(&self, report: ReportWait) -> bool {
        match report {
            ReportWait::Stop => false,
            ReportWait::Timeout => {
                self.record(0, true);
                self.dbm.store(0, Ordering::Release);
                true
            }
            ReportWait::Status(frame) => {
                let dbm = match puck_rssi(&frame) {
                    Some(value) => {
                        self.record(value, false);
                        value
                    }
                    None => {
                        self.record(0, false);
                        0
                    }
                };
                self.dbm.store(dbm, Ordering::Release);
                true
            }
        }
    }

    fn record(&self, dbm: i32, timed_out: bool) {
        if timed_out {
            if self.packets.load(Ordering::Acquire) > 0 {
                self.timeouts.fetch_add(1, Ordering::AcqRel);
            }
            return;
        }
        if !valid_dbm(dbm) {
            return;
        }
        self.packets.fetch_add(1, Ordering::AcqRel);
        loop {
            let lo = self.min.load(Ordering::Acquire);
            if lo < 0 && dbm >= lo {
                break;
            }
            if self
                .min
                .compare_exchange(lo, dbm, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }
        loop {
            let hi = self.max.load(Ordering::Acquire);
            if hi < 0 && dbm <= hi {
                break;
            }
            if self
                .max
                .compare_exchange(hi, dbm, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }
    }
}

pub(crate) fn reader_loop(state: &State, mut next: impl FnMut() -> ReportWait) {
    struct Clear<'a>(&'a State);
    impl Drop for Clear<'_> {
        fn drop(&mut self) {
            self.0.dbm.store(0, Ordering::Release);
        }
    }
    let _clear = Clear(state);
    loop {
        if state.stop.load(Ordering::Acquire) {
            break;
        }
        if !state.apply(next()) {
            break;
        }
    }
}

pub(crate) fn remaining_ms(deadline: Instant) -> Option<u32> {
    let millis = deadline
        .saturating_duration_since(Instant::now())
        .as_millis();
    if millis == 0 {
        return None;
    }
    Some(u32::try_from(millis).unwrap_or(u32::MAX))
}

pub(crate) fn status_frame(buf: &[u8]) -> Option<[u8; 13]> {
    if buf.len() < 13 || buf[0] != 0x7b {
        return None;
    }
    let mut frame = [0u8; 13];
    frame.copy_from_slice(&buf[..13]);
    Some(frame)
}

fn applicable(path: &str, product: u16) -> bool {
    if path.is_empty() || path.as_bytes().contains(&0) {
        return false;
    }
    path_is_status_collection(path, product)
}

#[cfg(windows)]
fn spawn_reader(path: &str, product: u16) -> Option<Monitor> {
    windows::spawn(path, product)
}

#[cfg(target_os = "linux")]
fn spawn_reader(path: &str, product: u16) -> Option<Monitor> {
    linux::spawn(path, product)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn spawn_reader(path: &str, product: u16) -> Option<Monitor> {
    let _ = (path, product);
    None
}

#[cfg(windows)]
fn path_is_status_collection(path: &str, product: u16) -> bool {
    windows_status_path(path, product)
}

#[cfg(target_os = "linux")]
fn path_is_status_collection(path: &str, product: u16) -> bool {
    linux_node_ok(path, product, Path::new("/sys/class/hidraw"))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn path_is_status_collection(path: &str, product: u16) -> bool {
    let _ = (path, product);
    false
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_status_path(path: &str, product: u16) -> bool {
    let pid = match product {
        0x1304 => "1304",
        0x1305 => "1305",
        _ => return false,
    };
    if path.as_bytes().contains(&0) {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    let prefix = format!(r"\\?\hid#vid_28de&pid_{pid}&mi_");
    let Some(suffix) = lower.strip_prefix(&prefix) else {
        return false;
    };
    let bytes = suffix.as_bytes();
    bytes.len() > 9
        && bytes[0] == b'0'
        && matches!(bytes[1], b'2'..=b'5')
        && suffix[2..].starts_with("&col03#")
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn linux_hidraw_index(path: &str) -> Option<u32> {
    let rest = path.strip_prefix("/dev/hidraw")?;
    if rest.is_empty() || rest.len() > 10 || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if rest.len() > 1 && rest.as_bytes()[0] == b'0' {
        return None;
    }
    rest.parse().ok()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn linux_node_ok(path: &str, product: u16, sysfs_root: &Path) -> bool {
    if !matches!(product, 0x1304 | 0x1305) {
        return false;
    }
    let Some(index) = linux_hidraw_index(path) else {
        return false;
    };
    let device = sysfs_root.join(format!("hidraw{index}")).join("device");
    let Some(uevent) = read_capped(&device.join("uevent"), 8_192) else {
        return false;
    };
    if !hid_id_matches(&uevent, product) {
        return false;
    }
    let Some(iface) = read_capped(&device.join("..").join("bInterfaceNumber"), 64) else {
        return false;
    };
    interface_ok(&iface)
}

fn puck_rssi(report: &[u8]) -> Option<i32> {
    if report.len() < 13 || report[0] != 0x7b {
        return None;
    }
    let dbm = i32::from(report[9] as i8);
    if valid_dbm(dbm) { Some(dbm) } else { None }
}

fn valid_dbm(dbm: i32) -> bool {
    dbm < 0 && dbm > -128
}

fn observed(value: i32) -> Option<i32> {
    if valid_dbm(value) { Some(value) } else { None }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn hid_id_matches(text: &str, product: u16) -> bool {
    let mut matched = false;
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("HID_ID") {
            continue;
        }
        if !hid_id_value_matches(value.trim(), product) {
            return false;
        }
        matched = true;
    }
    matched
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn hid_id_value_matches(value: &str, product: u16) -> bool {
    let mut parts = value.split(':');
    if parts.next().is_none() {
        return false;
    }
    let (Some(vendor), Some(product_text), None) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Ok(vendor) = u32::from_str_radix(vendor.trim(), 16) else {
        return false;
    };
    let Ok(found) = u32::from_str_radix(product_text.trim(), 16) else {
        return false;
    };
    vendor == VALVE_VENDOR && found == u32::from(product)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn interface_ok(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    let Ok(number) = u32::from_str_radix(text, 16) else {
        return false;
    };
    (2..=5).contains(&number)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn read_capped(path: &Path, max: usize) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        let read = file.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        if buf.len().saturating_add(read) > max {
            return None;
        }
        buf.extend_from_slice(&chunk[..read]);
    }
    String::from_utf8(buf).ok()
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use super::*;

    fn frame(dbm: i8) -> [u8; 13] {
        let mut bytes = [0u8; 13];
        bytes[0] = 0x7b;
        bytes[9] = dbm as u8;
        bytes
    }

    fn padded(dbm: i8) -> Vec<u8> {
        let mut bytes = vec![0u8; 64];
        bytes[..13].copy_from_slice(&frame(dbm));
        bytes
    }

    #[test]
    fn status_wait_matches_standalone_deadline() {
        assert_eq!(STATUS_WAIT, Duration::from_millis(6_500));
    }

    #[test]
    fn rssi_accepts_only_signed_status_byte() {
        for bytes in [frame(-35).to_vec(), padded(-35)] {
            assert_eq!(puck_rssi(&bytes), Some(-35));
            assert!(status_frame(&bytes).is_some());
        }
        assert_eq!(puck_rssi(&frame(-1)), Some(-1));
        assert_eq!(puck_rssi(&frame(-127)), Some(-127));

        let mut wrong = frame(-35);
        wrong[0] = 0x45;
        assert_eq!(puck_rssi(&wrong), None);
        assert!(status_frame(&wrong).is_none());
        assert!(status_frame(&[0x7b; 12]).is_none());
        assert_eq!(puck_rssi(&[0x7b; 9]), None);

        let mut status = frame(-35);
        for value in [0i8, 1, 127, -128] {
            status[9] = value as u8;
            assert_eq!(puck_rssi(&status), None, "{value}");
        }
    }

    #[test]
    fn samples_timeout_and_reset_follow_the_reader() {
        let state = State::default();
        assert!(state.apply(ReportWait::Timeout));
        assert_eq!(state.snapshot(), Reading::default());

        assert!(state.apply(ReportWait::Status(frame(-48))));
        assert!(state.apply(ReportWait::Status(frame(-54))));
        assert!(state.apply(ReportWait::Status(frame(-44))));
        assert!(state.apply(ReportWait::Timeout));
        assert_eq!(
            state.snapshot(),
            Reading {
                dbm: None,
                min: Some(-54),
                max: Some(-44),
                packets: 3,
                timeouts: 1,
            }
        );

        assert!(state.apply(ReportWait::Status(frame(-40))));
        assert!(state.apply(ReportWait::Status(frame(0))));
        let cleared = state.snapshot();
        assert_eq!(cleared.dbm, None);
        assert_eq!(cleared.packets, 4);
        assert_eq!(cleared.timeouts, 1);
        assert_eq!(cleared.min, Some(-54));
        assert_eq!(cleared.max, Some(-40));

        state.apply(ReportWait::Status(frame(-48)));
        state.reset();
        assert_eq!(
            state.snapshot(),
            Reading {
                dbm: Some(-48),
                min: Some(-48),
                max: Some(-48),
                packets: 0,
                timeouts: 0,
            }
        );

        state.apply(ReportWait::Timeout);
        state.reset();
        assert_eq!(state.snapshot().min, None);
        assert_eq!(state.snapshot().max, None);
        assert_eq!(state.snapshot().timeouts, 0);
    }

    #[test]
    fn stop_clears_the_current_sample_and_keeps_range() {
        let state = State::default();
        let mut steps = VecDeque::from([
            ReportWait::Status(frame(-40)),
            ReportWait::Stop,
            ReportWait::Status(frame(-20)),
        ]);
        reader_loop(&state, || steps.pop_front().expect("step"));
        let snap = state.snapshot();
        assert_eq!(snap.dbm, None);
        assert_eq!(snap.min, Some(-40));
        assert_eq!(snap.max, Some(-40));
        assert_eq!(snap.packets, 1);
        assert_eq!(snap.timeouts, 0);
    }

    #[test]
    fn reading_roundtrips_through_serde() {
        let reading = Reading {
            dbm: Some(-48),
            min: Some(-54),
            max: Some(-44),
            packets: 3,
            timeouts: 1,
        };
        let text = serde_json::to_string(&reading).expect("serialize");
        let back: Reading = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(back, reading);
        let empty = serde_json::to_string(&Reading::default()).expect("empty");
        assert!(empty.contains("\"dbm\":null"));
        assert_eq!(
            serde_json::from_str::<Reading>(&empty).expect("empty back"),
            Reading::default()
        );
    }

    #[test]
    fn windows_path_is_exact_status_collection() {
        let ok = r"\\?\HID#VID_28DE&PID_1304&MI_03&Col03#test";
        assert!(windows_status_path(ok, 0x1304));
        assert!(windows_status_path(
            r"\\?\hid#vid_28de&pid_1305&mi_02&col03#slot",
            0x1305
        ));
        for iface in ["02", "03", "04", "05"] {
            let path = format!(r"\\?\HID#VID_28DE&PID_1304&MI_{iface}&Col03#x");
            assert!(windows_status_path(&path, 0x1304), "{iface}");
        }
        let rejected = [
            "",
            r"\\?\HID#VID_28DE&PID_1303&MI_03&Col03#test",
            r"\\?\HID#VID_28DE&PID_1304&MI_03&Col01#test",
            r"\\?\HID#VID_28DE&PID_1304&MI_03&Col02#test",
            r"\\?\HID#VID_28DE&PID_1304&MI_06&Col03#test",
            r"\\?\HID#VID_28DE&PID_1304&MI_01&Col03#test",
            r"\\?\HID#VID_28DE&PID_1304&MI_03&Col03#",
            r"\\.\HID#VID_28DE&PID_1304&MI_03&Col03#test",
            r"\\?\HID#VID_28DF&PID_1304&MI_03&Col03#test",
            r"\\?\HID#VID_28DE&PID_13041&MI_03&Col03#test",
            "/dev/hidraw0",
        ];
        for path in rejected {
            assert!(!windows_status_path(path, 0x1304), "{path}");
        }
        assert!(!windows_status_path(ok, 0x1305));
        assert!(!windows_status_path(ok, 0x1302));
        let mut embedded = String::from(ok);
        embedded.push('\0');
        assert!(!windows_status_path(&embedded, 0x1304));
    }

    #[test]
    fn linux_identity_uses_only_the_supplied_node() {
        static SEQ: AtomicU32 = AtomicU32::new(1);
        let dir = std::env::temp_dir().join(format!(
            "sisr-signal-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _guard = DirGuard(&dir);
        let write = |index: u32, product: &str, iface: &str| {
            let device = dir.join(format!("hidraw{index}")).join("device");
            fs::create_dir_all(&device).expect("device");
            fs::write(
                device.join("uevent"),
                format!("HID_ID=0003:000028DE:{product}\nHID_NAME=test\n"),
            )
            .expect("uevent");
            fs::write(
                dir.join(format!("hidraw{index}")).join("bInterfaceNumber"),
                iface,
            )
            .expect("iface");
        };
        write(3, "00001304", "03\n");
        write(4, "00001302", "03\n");
        write(8, "00001305", "05\n");
        write(9, "00001304", "01\n");
        write(10, "00001304", "06\n");

        assert!(linux_node_ok("/dev/hidraw3", 0x1304, &dir));
        assert!(linux_node_ok("/dev/hidraw8", 0x1305, &dir));
        assert!(!linux_node_ok("/dev/hidraw3", 0x1305, &dir));
        assert!(!linux_node_ok("/dev/hidraw4", 0x1304, &dir));
        assert!(!linux_node_ok("/dev/hidraw9", 0x1304, &dir));
        assert!(!linux_node_ok("/dev/hidraw10", 0x1304, &dir));
        assert!(!linux_node_ok("/dev/hidraw3", 0x1302, &dir));
        assert!(!linux_node_ok("/dev/hidraw03", 0x1304, &dir));
        assert!(!linux_node_ok("/dev/hidraw3/extra", 0x1304, &dir));
        assert!(!linux_node_ok("/dev/hidraw", 0x1304, &dir));
        assert!(!linux_node_ok(
            r"\\?\HID#VID_28DE&PID_1304&MI_03&Col03#test",
            0x1304,
            &dir
        ));

        fs::write(
            dir.join("hidraw3").join("device").join("uevent"),
            "HID_ID=0003:000028DF:00001304\n",
        )
        .expect("vendor");
        assert!(!linux_node_ok("/dev/hidraw3", 0x1304, &dir));
    }

    #[test]
    fn invalid_paths_do_not_start() {
        assert!(Monitor::start("", 0x1304).is_none());
        assert!(Monitor::start("nope", 0x1304).is_none());
        assert!(Monitor::start(r"\\?\HID#VID_28DE&PID_1303&MI_03&Col03#test", 0x1304).is_none());
        assert!(Monitor::start(r"\\?\HID#VID_28DE&PID_1304&MI_03&Col01#test", 0x1304).is_none());
        assert!(Monitor::start(r"\\?\HID#VID_28DE&PID_1304&MI_03&Col03#test", 0x1305).is_none());
        assert!(Monitor::start("/dev/hidraw0/nope", 0x1304).is_none());
        assert!(Monitor::start("/dev/hidraw", 0x1304).is_none());
        let mut nul = String::from(r"\\?\HID#VID_28DE&PID_1304&MI_03&Col03#test");
        nul.push('\0');
        assert!(Monitor::start(&nul, 0x1304).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn missing_device_stays_dormant_and_drop_returns() {
        let path = r"\\?\HID#VID_28DE&PID_1304&MI_03&Col03#sisr-signal-offline";
        let monitor = Monitor::start(path, 0x1304).expect("applicable path");
        assert_eq!(monitor.snapshot(), Reading::default());
        let started = Instant::now();
        drop(monitor);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn absent_linux_node_does_not_start() {
        assert!(Monitor::start("/dev/hidraw4294967294", 0x1304).is_none());
    }

    #[test]
    fn remaining_wait_is_at_least_one_millisecond() {
        assert!(remaining_ms(Instant::now()).is_none());
        let left = remaining_ms(Instant::now() + Duration::from_millis(40)).expect("wait");
        assert!((1..=40).contains(&left));
    }

    struct DirGuard<'a>(&'a std::path::Path);
    impl Drop for DirGuard<'_> {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0);
        }
    }
}
