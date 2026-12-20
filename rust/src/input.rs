//! Dynamic SDL3 real input backend for 2026 Steam Controllers (Triton).
//!
//! Loads a patched SDL3 shared library at runtime via `libloading` and exposes
//! up to four stable controller slots with hotplug, button/capsense/touchpad/axis/gyro/battery
//! polling, and rumble output.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use libloading::Library;

mod chimes;
mod playback;
pub(crate) mod protection;
pub(crate) use chimes::Buffer;
pub(crate) use playback::Outcome as AudioOutcome;
pub use protection::Protection;
mod source;
#[cfg(test)]
pub(crate) mod virtual_pad;
pub use source::Source;

const MAX_SLOTS: usize = 4;
pub(crate) const STEAM_VIRTUAL_PRODUCT: u16 = 0x11ff;

// Valve 2026 Steam Controller (Triton) USB/BLE/dongle IDs from pinned SDL3 controller_list.h.
const VALVE_VENDOR_ID: u16 = 0x28de;
const TRITON_PRODUCT_WIRED: u16 = 0x1302;
const TRITON_PRODUCT_BLE: u16 = 0x1303;
const TRITON_PRODUCT_PROTEUS_DONGLE: u16 = 0x1304;
const TRITON_PRODUCT_NEREID_DONGLE: u16 = 0x1305;

pub(crate) const TRITON_DEVICE_LIST: &CStr =
    c"0x28de/0x1302,0x28de/0x1303,0x28de/0x1304,0x28de/0x1305";

// Pinned SDL3 constants (deps/SDL/include/SDL3).
const SDL_INIT_GAMEPAD: u32 = 0x0000_2000;

const SDL_HINT_OVERRIDE: c_int = 2;

const SDL_EVENT_JOYSTICK_BATTERY_UPDATED: u32 = 0x607;
const SDL_EVENT_GAMEPAD_REMAPPED: u32 = 0x655;
const SDL_EVENT_GAMEPAD_AXIS_MOTION: u32 = 0x650;
const SDL_EVENT_GAMEPAD_BUTTON_DOWN: u32 = 0x651;
const SDL_EVENT_GAMEPAD_BUTTON_UP: u32 = 0x652;
const SDL_EVENT_GAMEPAD_ADDED: u32 = 0x653;
const SDL_EVENT_GAMEPAD_REMOVED: u32 = 0x654;
const SDL_EVENT_GAMEPAD_TOUCHPAD_DOWN: u32 = 0x656;
const SDL_EVENT_GAMEPAD_TOUCHPAD_MOTION: u32 = 0x657;
const SDL_EVENT_GAMEPAD_TOUCHPAD_UP: u32 = 0x658;
const SDL_EVENT_GAMEPAD_SENSOR_UPDATE: u32 = 0x659;
const SDL_EVENT_GAMEPAD_STEAM_HANDLE_UPDATED: u32 = 0x65B;
const SDL_EVENT_GAMEPAD_CAPSENSE_TOUCH: u32 = 0x65C;
const SDL_EVENT_GAMEPAD_CAPSENSE_RELEASE: u32 = 0x65D;

const SDL_SENSOR_GYRO: c_int = 2;

const SDL_POWERSTATE_ON_BATTERY: c_int = 1;
const SDL_POWERSTATE_CHARGING: c_int = 3;
const SDL_POWERSTATE_CHARGED: c_int = 4;

// SDL_GamepadButton enum values from SDL_gamepad.h.
const SDL_GAMEPAD_BUTTON_SOUTH: c_int = 0;
const SDL_GAMEPAD_BUTTON_EAST: c_int = 1;
const SDL_GAMEPAD_BUTTON_WEST: c_int = 2;
const SDL_GAMEPAD_BUTTON_NORTH: c_int = 3;
const SDL_GAMEPAD_BUTTON_BACK: c_int = 4;
const SDL_GAMEPAD_BUTTON_GUIDE: c_int = 5;
const SDL_GAMEPAD_BUTTON_START: c_int = 6;
const SDL_GAMEPAD_BUTTON_LEFT_STICK: c_int = 7;
const SDL_GAMEPAD_BUTTON_RIGHT_STICK: c_int = 8;
const SDL_GAMEPAD_BUTTON_LEFT_SHOULDER: c_int = 9;
const SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER: c_int = 10;
const SDL_GAMEPAD_BUTTON_DPAD_UP: c_int = 11;
const SDL_GAMEPAD_BUTTON_DPAD_DOWN: c_int = 12;
const SDL_GAMEPAD_BUTTON_DPAD_LEFT: c_int = 13;
const SDL_GAMEPAD_BUTTON_DPAD_RIGHT: c_int = 14;
const SDL_GAMEPAD_BUTTON_MISC1: c_int = 15;
const SDL_GAMEPAD_BUTTON_RIGHT_PADDLE1: c_int = 16;
const SDL_GAMEPAD_BUTTON_LEFT_PADDLE1: c_int = 17;
const SDL_GAMEPAD_BUTTON_RIGHT_PADDLE2: c_int = 18;
const SDL_GAMEPAD_BUTTON_LEFT_PADDLE2: c_int = 19;
const SDL_GAMEPAD_BUTTON_TOUCHPAD: c_int = 20;
const SDL_GAMEPAD_BUTTON_MISC2: c_int = 21;

// SDL_GamepadAxis enum values from SDL_gamepad.h.
const SDL_GAMEPAD_AXIS_LEFTX: c_int = 0;
const SDL_GAMEPAD_AXIS_LEFTY: c_int = 1;
const SDL_GAMEPAD_AXIS_RIGHTX: c_int = 2;
const SDL_GAMEPAD_AXIS_RIGHTY: c_int = 3;
const SDL_GAMEPAD_AXIS_LEFT_TRIGGER: c_int = 4;
const SDL_GAMEPAD_AXIS_RIGHT_TRIGGER: c_int = 5;

const SDL_AXES: [c_int; 6] = [
    SDL_GAMEPAD_AXIS_LEFTX,
    SDL_GAMEPAD_AXIS_LEFTY,
    SDL_GAMEPAD_AXIS_RIGHTX,
    SDL_GAMEPAD_AXIS_RIGHTY,
    SDL_GAMEPAD_AXIS_LEFT_TRIGGER,
    SDL_GAMEPAD_AXIS_RIGHT_TRIGGER,
];

// SDL_GamepadCapSenseType enum values from SDL_gamepad.h (SDL 3.6.0 / pinned SDL3).
const SDL_GAMEPAD_CAPSENSE_LEFT_STICK: c_int = 0;
const SDL_GAMEPAD_CAPSENSE_RIGHT_STICK: c_int = 1;
const SDL_GAMEPAD_CAPSENSE_LEFT_GRIP: c_int = 2;
const SDL_GAMEPAD_CAPSENSE_RIGHT_GRIP: c_int = 3;

// Button bit indices 0..48.
// Bits 22..25 (lt, rt, lt-soft, rt-soft) and 32..47 (pad/stick directions)
// are reserved for the separate mapping module and left unset here.
const BIT_A: u32 = 0;
const BIT_B: u32 = 1;
const BIT_X: u32 = 2;
const BIT_Y: u32 = 3;
const BIT_LB: u32 = 4;
const BIT_RB: u32 = 5;
const BIT_LS: u32 = 6;
const BIT_RS: u32 = 7;
const BIT_BACK: u32 = 8;
const BIT_START: u32 = 9;
const BIT_GUIDE: u32 = 10;
const BIT_UP: u32 = 11;
const BIT_DOWN: u32 = 12;
const BIT_LEFT: u32 = 13;
const BIT_RIGHT: u32 = 14;
const BIT_R4: u32 = 15;
const BIT_L4: u32 = 16;
const BIT_R5: u32 = 17;
const BIT_L5: u32 = 18;
const BIT_QUICK: u32 = 19;
const BIT_RPAD_CLICK: u32 = 20;
const BIT_LPAD_CLICK: u32 = 21;
// 22: lt, 23: rt, 24: lt-soft, 25: rt-soft (mapping module)
const BIT_LS_TOUCH: u32 = 26;
const BIT_RS_TOUCH: u32 = 27;
const BIT_LG_TOUCH: u32 = 28;
const BIT_RG_TOUCH: u32 = 29;
const BIT_LPAD_TOUCH: u32 = 30;
const BIT_RPAD_TOUCH: u32 = 31;
// 32..35: lpad-{up,down,left,right} (mapping module)
// 36..39: rpad-{up,down,left,right} (mapping module)
// 40..43: ls-{up,down,left,right} (mapping module)
// 44..47: rs-{up,down,left,right} (mapping module)

const HARDWARE_BUTTONS: [(u32, c_int); 22] = [
    (BIT_A, SDL_GAMEPAD_BUTTON_SOUTH),
    (BIT_B, SDL_GAMEPAD_BUTTON_EAST),
    (BIT_X, SDL_GAMEPAD_BUTTON_WEST),
    (BIT_Y, SDL_GAMEPAD_BUTTON_NORTH),
    (BIT_LB, SDL_GAMEPAD_BUTTON_LEFT_SHOULDER),
    (BIT_RB, SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER),
    (BIT_LS, SDL_GAMEPAD_BUTTON_LEFT_STICK),
    (BIT_RS, SDL_GAMEPAD_BUTTON_RIGHT_STICK),
    (BIT_BACK, SDL_GAMEPAD_BUTTON_BACK),
    (BIT_START, SDL_GAMEPAD_BUTTON_START),
    (BIT_GUIDE, SDL_GAMEPAD_BUTTON_GUIDE),
    (BIT_UP, SDL_GAMEPAD_BUTTON_DPAD_UP),
    (BIT_DOWN, SDL_GAMEPAD_BUTTON_DPAD_DOWN),
    (BIT_LEFT, SDL_GAMEPAD_BUTTON_DPAD_LEFT),
    (BIT_RIGHT, SDL_GAMEPAD_BUTTON_DPAD_RIGHT),
    (BIT_R4, SDL_GAMEPAD_BUTTON_RIGHT_PADDLE1),
    (BIT_L4, SDL_GAMEPAD_BUTTON_LEFT_PADDLE1),
    (BIT_R5, SDL_GAMEPAD_BUTTON_RIGHT_PADDLE2),
    (BIT_L5, SDL_GAMEPAD_BUTTON_LEFT_PADDLE2),
    (BIT_QUICK, SDL_GAMEPAD_BUTTON_MISC1),
    // Triton button 16 (right pad click) maps to misc2; button 17 (left pad click) maps to touchpad.
    (BIT_RPAD_CLICK, SDL_GAMEPAD_BUTTON_MISC2),
    (BIT_LPAD_CLICK, SDL_GAMEPAD_BUTTON_TOUCHPAD),
];

const CAPSENSE_BUTTONS: [(u32, c_int); 4] = [
    (BIT_LS_TOUCH, SDL_GAMEPAD_CAPSENSE_LEFT_STICK),
    (BIT_RS_TOUCH, SDL_GAMEPAD_CAPSENSE_RIGHT_STICK),
    (BIT_LG_TOUCH, SDL_GAMEPAD_CAPSENSE_LEFT_GRIP),
    (BIT_RG_TOUCH, SDL_GAMEPAD_CAPSENSE_RIGHT_GRIP),
];

const TOUCHPAD_TOUCH_BITS: [u32; 2] = [BIT_LPAD_TOUCH, BIT_RPAD_TOUCH];

const fn sdl_button_to_bit(button: c_int) -> Option<u32> {
    match button {
        SDL_GAMEPAD_BUTTON_SOUTH => Some(BIT_A),
        SDL_GAMEPAD_BUTTON_EAST => Some(BIT_B),
        SDL_GAMEPAD_BUTTON_WEST => Some(BIT_X),
        SDL_GAMEPAD_BUTTON_NORTH => Some(BIT_Y),
        SDL_GAMEPAD_BUTTON_LEFT_SHOULDER => Some(BIT_LB),
        SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER => Some(BIT_RB),
        SDL_GAMEPAD_BUTTON_LEFT_STICK => Some(BIT_LS),
        SDL_GAMEPAD_BUTTON_RIGHT_STICK => Some(BIT_RS),
        SDL_GAMEPAD_BUTTON_BACK => Some(BIT_BACK),
        SDL_GAMEPAD_BUTTON_START => Some(BIT_START),
        SDL_GAMEPAD_BUTTON_GUIDE => Some(BIT_GUIDE),
        SDL_GAMEPAD_BUTTON_DPAD_UP => Some(BIT_UP),
        SDL_GAMEPAD_BUTTON_DPAD_DOWN => Some(BIT_DOWN),
        SDL_GAMEPAD_BUTTON_DPAD_LEFT => Some(BIT_LEFT),
        SDL_GAMEPAD_BUTTON_DPAD_RIGHT => Some(BIT_RIGHT),
        SDL_GAMEPAD_BUTTON_RIGHT_PADDLE1 => Some(BIT_R4),
        SDL_GAMEPAD_BUTTON_LEFT_PADDLE1 => Some(BIT_L4),
        SDL_GAMEPAD_BUTTON_RIGHT_PADDLE2 => Some(BIT_R5),
        SDL_GAMEPAD_BUTTON_LEFT_PADDLE2 => Some(BIT_L5),
        SDL_GAMEPAD_BUTTON_MISC1 => Some(BIT_QUICK),
        SDL_GAMEPAD_BUTTON_MISC2 => Some(BIT_RPAD_CLICK),
        SDL_GAMEPAD_BUTTON_TOUCHPAD => Some(BIT_LPAD_CLICK),
        _ => None,
    }
}

const fn sdl_capsense_to_bit(sensor: c_int) -> Option<u32> {
    match sensor {
        SDL_GAMEPAD_CAPSENSE_LEFT_STICK => Some(BIT_LS_TOUCH),
        SDL_GAMEPAD_CAPSENSE_RIGHT_STICK => Some(BIT_RS_TOUCH),
        SDL_GAMEPAD_CAPSENSE_LEFT_GRIP => Some(BIT_LG_TOUCH),
        SDL_GAMEPAD_CAPSENSE_RIGHT_GRIP => Some(BIT_RG_TOUCH),
        _ => None,
    }
}

const fn sdl_axis_to_index(axis: c_int) -> Option<usize> {
    match axis {
        SDL_GAMEPAD_AXIS_LEFTX => Some(0),
        SDL_GAMEPAD_AXIS_LEFTY => Some(1),
        SDL_GAMEPAD_AXIS_RIGHTX => Some(2),
        SDL_GAMEPAD_AXIS_RIGHTY => Some(3),
        SDL_GAMEPAD_AXIS_LEFT_TRIGGER => Some(4),
        SDL_GAMEPAD_AXIS_RIGHT_TRIGGER => Some(5),
        _ => None,
    }
}

/// Sources whose intermediate positions influence a gesture or a button.
/// Ordinary stick passthrough only needs the final state for each poll.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sampling {
    pub sticks: [bool; 2],
    pub pads: [bool; 2],
    pub gyro: bool,
}

/// Snapshot of a single Steam Controller slot for one poll cycle.
#[derive(Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Frame {
    /// Hardware button, capsense, and touchpad-touch bitmask.
    /// Trigger stages (bits 22..25) and directional bits (32..47) are left unset.
    pub buttons: u64,
    /// Bit 0/1 means SDL can actually sense a finger on the left/right
    /// stick. An absent sensor must never be interpreted as an idle stick.
    #[serde(default)]
    pub stick_sensors: u8,
    /// `[left_x, left_y, right_x, right_y, left_trigger, right_trigger]`.
    pub axes: [i16; 6],
    /// Battery charge percentage `0..=100`, or `-1` when unknown or unavailable.
    pub battery: i32,
    /// Gyroscope angular velocity `[pitch, yaw, roll]` in rad/s.
    pub gyro: [f32; 3],
    /// SDL sensor clock in nanoseconds. Some(0) means hardware has no fresh
    /// report. Synthetic Test controls use None and advance on the mapper clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gyro_ns: Option<u64>,
    /// Left (`[0]`) and right (`[1]`) trackpad finger 0 coordinates normalized to `0.0..=1.0`.
    pub pads: [Option<(f32, f32)>; 2],
}

/// Metadata used for connection and power indicators. Avoids sending hardware IDs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceInfo {
    pub product: u16,
    pub power: i32,
    pub gyro: bool,
}

impl DeviceInfo {
    pub fn puck(self) -> bool {
        matches!(
            self.product,
            TRITON_PRODUCT_PROTEUS_DONGLE | TRITON_PRODUCT_NEREID_DONGLE
        )
    }
    pub fn connection(self) -> &'static str {
        match self.product {
            STEAM_VIRTUAL_PRODUCT => "Steam Input",
            TRITON_PRODUCT_WIRED => "USB-C",
            TRITON_PRODUCT_BLE => "Bluetooth",
            TRITON_PRODUCT_PROTEUS_DONGLE | TRITON_PRODUCT_NEREID_DONGLE => "Puck",
            _ => "Connected",
        }
    }
}

/// Track SDL report timestamps only while a panel is displaying measurements.
/// Use the SDL clock for intervals and monotonic elapsed time for idle detection.
struct Monitor {
    slot: usize,
    reports: crate::calibration::DiagTracker,
    last: Option<(u64, std::time::Instant)>,
}
impl Monitor {
    fn new(slot: usize) -> Self {
        Self {
            slot,
            reports: Default::default(),
            last: None,
        }
    }
    fn push(&mut self, timestamp: u64) {
        if timestamp > 0 && self.last.is_none_or(|(stamp, _)| timestamp > stamp) {
            self.last = Some((timestamp, std::time::Instant::now()));
            self.reports.push(timestamp);
        }
    }
    fn reading(&self) -> crate::calibration::DiagSnapshot {
        let now = self.last.map_or(0, |(stamp, at)| {
            stamp.saturating_add(at.elapsed().as_nanos() as u64)
        });
        self.reports.snapshot(now)
    }
}

// Target a 1 ms wait even if the OS rounds every deadline up. Bound the
// correction to half a period so a stall cannot trigger a catch-up loop.
#[cfg(any(windows, test))]
fn next_wait_ns(previous: u64, elapsed: u64) -> u64 {
    (previous + 1_000_000)
        .saturating_sub(elapsed)
        .clamp(500_000, 1_000_000)
}

#[test]
fn play_wait_compensates_rounding_without_spinning() {
    assert_eq!(next_wait_ns(1_000_000, 1_000_000), 1_000_000);
    assert_eq!(next_wait_ns(1_000_000, 1_500_000), 500_000);
    assert_eq!(next_wait_ns(500_000, 1_000_000), 500_000);
    assert_eq!(next_wait_ns(500_000, 500_000), 1_000_000);
    assert_eq!(next_wait_ns(750_000, u64::MAX), 500_000);
    assert_eq!(next_wait_ns(750_000, 0), 1_000_000);
}

/// Real Steam Controller input session backed by a dynamically loaded SDL3 library.
pub struct Input {
    // The audio jobs own only a copied path and SDL HID functions. Join all
    // of them before closing SDL or unloading those functions.
    jobs: [Option<playback::Job>; 4],
    // Drop the on-demand haptic port before SDL_Quit and library unload.
    chime_port: Option<chimes::Port>,
    // Controller access ends before the backend and its SDL library go away.
    guards: [protection::Guard; MAX_SLOTS],
    core: InputCore<SdlBackend>,
}

impl Input {
    /// Dynamically loads SDL3 from `path`, configures Steam Controller HIDAPI hints,
    /// initializes the SDL gamepad subsystem, and attaches any already-connected controllers.
    pub fn open(path: &Path) -> Result<Input, String> {
        let backend = SdlBackend::open(path, Source::Direct)?;
        Ok(Input {
            jobs: Default::default(),
            chime_port: None,
            guards: Default::default(),
            core: InputCore::new(backend),
        })
    }

    /// Normal play enables only the gyros used by the chosen profiles.
    /// Avoid briefly switching every controller into sensor mode at launch.
    pub(crate) fn open_idle(path: &Path, source: Source, limit: usize) -> Result<Input, String> {
        Ok(Input {
            jobs: Default::default(),
            chime_port: None,
            guards: Default::default(),
            core: InputCore::with_limit(SdlBackend::open(path, source)?, 0, source, limit),
        })
    }

    pub(crate) fn source(&self) -> Source {
        self.core.source
    }

    /// Pumps SDL events, updates hotplug slots, and samples all four stable controller slots.
    pub fn poll(&mut self) -> [Option<Frame>; 4] {
        self.core.poll()
    }

    /// Pumps SDL events, delivers button, trigger, capacitive and pad contact edges in order from per-slot state
    /// before sampling, updates hotplug slots, and returns the final snapshot for all four slots.
    pub fn poll_with_edges(&mut self, on_edge: impl FnMut(usize, Frame)) -> [Option<Frame>; 4] {
        self.core.poll_with_edges(on_edge)
    }

    pub fn slot_id(&self, index: usize) -> Option<u32> {
        self.core.slots.get(index)?.as_ref().map(|slot| slot.id)
    }

    pub fn info(&self, index: usize) -> DeviceInfo {
        self.core
            .slots
            .get(index)
            .and_then(Option::as_ref)
            .map_or_else(DeviceInfo::default, |s| s.info)
    }

    /// Open exactly the SDL-selected puck's read-only status stream. Keep
    /// the native device path inside the controller service.
    pub(crate) fn watch_signal(&self, index: usize, id: u32) -> Option<crate::signal::Monitor> {
        let slot = self.core.slots.get(index)?.as_ref()?;
        if id != slot.id || !slot.info.puck() {
            return None;
        }
        // SAFETY: this slot owns a live SDL_Gamepad until the next mutable
        // poll. SDL owns the returned NUL-terminated path.
        let path = unsafe { (self.core.backend.fns.get_gamepad_path)(slot.handle) };
        if path.is_null() {
            return None;
        }
        let name = unsafe { CStr::from_ptr(path) }.to_str().ok()?;
        crate::signal::Monitor::start(name, slot.info.product)
    }

    pub fn monitor(&mut self, slot: Option<usize>) {
        self.core.monitor = slot
            .filter(|i| *i < MAX_SLOTS)
            .map(|i| Box::new(Monitor::new(i)));
    }

    /// Time base for both SDL event timestamps and mapped deadlines.
    pub(crate) fn ticks_ns(&self) -> u64 {
        self.core.backend.clock_ns()
    }
    /// Sleep without spinning between active polls. The pinned Windows
    /// backend caches a high-resolution timer on the calling thread.
    pub(crate) fn play_wait(&mut self) {
        #[cfg(windows)]
        if let Some(delay) = self.core.backend.fns.delay_ns {
            let requested = self.core.backend.poll_wait_ns;
            let start = std::time::Instant::now();
            // SAFETY: SDL_DelayNS takes a Uint64. The owning Input keeps
            // its library loaded and the timer is local to this thread.
            unsafe { delay(requested) };
            let elapsed = start.elapsed();
            if elapsed.as_micros() >= 400 {
                self.core.backend.poll_wait_ns = next_wait_ns(requested, elapsed.as_nanos() as u64);
                return;
            }
            // On a fallback SDL timer, fractional milliseconds may truncate
            // to zero. Disable it permanently for this relay session.
            self.core.backend.fns.delay_ns = None;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    pub(crate) fn latest_report(&self) -> Option<(usize, u64)> {
        let meter = self.core.monitor.as_ref()?;
        Some((meter.slot, meter.last?.0))
    }
    pub(crate) fn poll_timed_edges(
        &mut self,
        mut sampling: [Sampling; MAX_SLOTS],
        on_edge: impl FnMut(usize, Frame, u64),
    ) -> [Option<Frame>; MAX_SLOTS] {
        // The editor tests an unsaved layout. Its selected controller may
        // map any direction, regardless of the layout used for gameplay.
        let mut gyro_mask = 0;
        for (slot, sample) in sampling.iter_mut().enumerate() {
            if self.core.monitor.as_ref().is_some_and(|m| m.slot == slot) {
                sample.sticks = [true; 2];
                sample.pads = [true; 2];
                gyro_mask |= 1 << slot;
            } else if sample.gyro {
                gyro_mask |= 1 << slot;
            }
        }
        self.core.request_gyros(gyro_mask);
        self.core.poll_timed_edges(sampling, on_edge)
    }

    pub fn monitoring(&self) -> bool {
        self.core.monitor.is_some()
    }
    pub fn reading(&self) -> Option<(usize, crate::calibration::DiagSnapshot)> {
        self.core.monitor.as_ref().map(|m| (m.slot, m.reading()))
    }

    /// Sends a rumble command to the controller in `slot` (`0..4`), no-oping if out of range or empty.
    pub fn rumble(&mut self, slot: usize, low: u16, high: u16, ms: u32) {
        self.core.rumble(slot, low, high, ms);
    }
}

pub(crate) fn is_steam_controller(vendor: u16, product: u16) -> bool {
    vendor == VALVE_VENDOR_ID
        && matches!(
            product,
            TRITON_PRODUCT_WIRED
                | TRITON_PRODUCT_BLE
                | TRITON_PRODUCT_PROTEUS_DONGLE
                | TRITON_PRODUCT_NEREID_DONGLE
        )
}

fn normalize_battery(power_state: c_int, percent: c_int) -> i32 {
    match power_state {
        SDL_POWERSTATE_ON_BATTERY | SDL_POWERSTATE_CHARGING => {
            if percent >= 0 {
                percent.clamp(0, 100)
            } else {
                -1
            }
        }
        SDL_POWERSTATE_CHARGED => {
            if percent >= 0 {
                percent.clamp(0, 100)
            } else {
                100
            }
        }
        _ => -1,
    }
}

// ---------------------------------------------------------------------------
// SDL3 C ABI definitions (verified against deps/SDL/include/SDL3/*.h)
// ---------------------------------------------------------------------------

#[repr(C)]
struct SdlGamepad {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadAxisEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    axis: u8,
    padding1: u8,
    padding2: u8,
    padding3: u8,
    value: i16,
    padding4: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadButtonEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    button: u8,
    down: bool,
    padding1: u8,
    padding2: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadDeviceEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadTouchpadEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    touchpad: i32,
    finger: i32,
    x: f32,
    y: f32,
    pressure: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadSensorEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    sensor: i32,
    data: [f32; 3],
    sensor_timestamp: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadCapSenseEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    capsense: u8,
    down: bool,
    padding1: u8,
    padding2: u8,
}

#[repr(C, align(8))]
#[derive(Clone, Copy)]
union SdlEvent {
    type_: u32,
    gaxis: SdlGamepadAxisEvent,
    gbutton: SdlGamepadButtonEvent,
    gdevice: SdlGamepadDeviceEvent,
    gtouchpad: SdlGamepadTouchpadEvent,
    gsensor: SdlGamepadSensorEvent,
    gcapsense: SdlGamepadCapSenseEvent,
    padding: [u8; 128],
}

impl SdlEvent {
    fn zeroed() -> Self {
        Self {
            padding: [0u8; 128],
        }
    }
}

// Process-global guard preventing overlapping SDL_Init/SDL_Quit sessions in one process.
static ACTIVE_SESSION: AtomicBool = AtomicBool::new(false);

struct SessionGuard;

impl SessionGuard {
    fn try_acquire() -> Result<Self, String> {
        ACTIVE_SESSION
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| "SDL3 input session is already open in this process".to_string())
    }
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        ACTIVE_SESSION.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
struct SdlFns {
    init: unsafe extern "C" fn(u32) -> bool,
    quit: unsafe extern "C" fn(),
    get_error: unsafe extern "C" fn() -> *const c_char,
    free: unsafe extern "C" fn(*mut c_void),
    set_hint: unsafe extern "C" fn(*const c_char, *const c_char) -> bool,
    set_hint_with_priority: unsafe extern "C" fn(*const c_char, *const c_char, c_int) -> bool,
    poll_event: unsafe extern "C" fn(*mut SdlEvent) -> bool,
    update_gamepads: unsafe extern "C" fn(),
    get_gamepads: unsafe extern "C" fn(*mut c_int) -> *mut u32,
    get_gamepad_vendor_for_id: unsafe extern "C" fn(u32) -> u16,
    get_gamepad_product_for_id: unsafe extern "C" fn(u32) -> u16,
    open_gamepad: unsafe extern "C" fn(u32) -> *mut SdlGamepad,
    steam_handle: unsafe extern "C" fn(*mut SdlGamepad) -> u64,
    close_gamepad: unsafe extern "C" fn(*mut SdlGamepad),
    gamepad_connected: unsafe extern "C" fn(*mut SdlGamepad) -> bool,
    get_gamepad_button: unsafe extern "C" fn(*mut SdlGamepad, c_int) -> bool,
    get_gamepad_axis: unsafe extern "C" fn(*mut SdlGamepad, c_int) -> i16,
    get_ticks_ns: unsafe extern "C" fn() -> u64,
    #[cfg(windows)]
    delay_ns: Option<unsafe extern "C" fn(u64)>,
    get_gamepad_path: unsafe extern "C" fn(*mut SdlGamepad) -> *const c_char,
    get_gamepad_power_info: unsafe extern "C" fn(*mut SdlGamepad, *mut c_int) -> c_int,
    get_num_gamepad_touchpads: unsafe extern "C" fn(*mut SdlGamepad) -> c_int,
    get_gamepad_touchpad_finger: unsafe extern "C" fn(
        *mut SdlGamepad,
        c_int,
        c_int,
        *mut bool,
        *mut f32,
        *mut f32,
        *mut f32,
    ) -> bool,
    gamepad_has_sensor: unsafe extern "C" fn(*mut SdlGamepad, c_int) -> bool,
    set_gamepad_sensor_enabled: unsafe extern "C" fn(*mut SdlGamepad, c_int, bool) -> bool,
    get_gamepad_capsense: Option<unsafe extern "C" fn(*mut SdlGamepad, c_int) -> bool>,
    gamepad_has_capsense: Option<unsafe extern "C" fn(*mut SdlGamepad, c_int) -> bool>,
    rumble_gamepad: unsafe extern "C" fn(*mut SdlGamepad, u16, u16, u32) -> bool,
}

unsafe fn load_symbol<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
    // SAFETY: Caller guarantees the symbol signature matches the loaded SDL3 binary.
    unsafe { lib.get::<T>(name) }
        .map(|sym| *sym)
        .map_err(|err| {
            let label = CStr::from_bytes_with_nul(name)
                .map(|c| c.to_string_lossy().into_owned())
                .unwrap_or_else(|_| String::from_utf8_lossy(name).into_owned());
            format!("failed to resolve SDL3 symbol '{label}': {err}")
        })
}

impl SdlFns {
    unsafe fn load(lib: &Library) -> Result<Self, String> {
        // SAFETY: All signatures match deps/SDL/include/SDL3/*.h (SDLCALL = extern "C").
        unsafe {
            let get_gamepad_capsense = lib
                .get::<unsafe extern "C" fn(*mut SdlGamepad, c_int) -> bool>(
                    b"SDL_GetGamepadCapSense\0",
                )
                .ok()
                .map(|sym| *sym);

            Ok(Self {
                init: load_symbol(lib, b"SDL_Init\0")?,
                quit: load_symbol(lib, b"SDL_Quit\0")?,
                get_error: load_symbol(lib, b"SDL_GetError\0")?,
                free: load_symbol(lib, b"SDL_free\0")?,
                set_hint: load_symbol(lib, b"SDL_SetHint\0")?,
                set_hint_with_priority: load_symbol(lib, b"SDL_SetHintWithPriority\0")?,
                poll_event: load_symbol(lib, b"SDL_PollEvent\0")?,
                update_gamepads: load_symbol(lib, b"SDL_UpdateGamepads\0")?,
                get_gamepads: load_symbol(lib, b"SDL_GetGamepads\0")?,
                get_gamepad_vendor_for_id: load_symbol(lib, b"SDL_GetGamepadVendorForID\0")?,
                get_gamepad_product_for_id: load_symbol(lib, b"SDL_GetGamepadProductForID\0")?,
                open_gamepad: load_symbol(lib, b"SDL_OpenGamepad\0")?,
                steam_handle: load_symbol(lib, b"SDL_GetGamepadSteamHandle\0")?,
                close_gamepad: load_symbol(lib, b"SDL_CloseGamepad\0")?,
                gamepad_connected: load_symbol(lib, b"SDL_GamepadConnected\0")?,
                get_gamepad_button: load_symbol(lib, b"SDL_GetGamepadButton\0")?,
                get_gamepad_axis: load_symbol(lib, b"SDL_GetGamepadAxis\0")?,
                get_ticks_ns: load_symbol(lib, b"SDL_GetTicksNS\0")?,
                #[cfg(windows)]
                delay_ns: load_symbol(lib, b"SDL_DelayNS\0").ok(),
                get_gamepad_path: load_symbol(lib, b"SDL_GetGamepadPath\0")?,
                get_gamepad_power_info: load_symbol(lib, b"SDL_GetGamepadPowerInfo\0")?,
                get_num_gamepad_touchpads: load_symbol(lib, b"SDL_GetNumGamepadTouchpads\0")?,
                get_gamepad_touchpad_finger: load_symbol(lib, b"SDL_GetGamepadTouchpadFinger\0")?,
                gamepad_has_sensor: load_symbol(lib, b"SDL_GamepadHasSensor\0")?,
                set_gamepad_sensor_enabled: load_symbol(lib, b"SDL_SetGamepadSensorEnabled\0")?,
                get_gamepad_capsense,
                gamepad_has_capsense: load_symbol(lib, b"SDL_GamepadHasCapSense\0").ok(),
                rumble_gamepad: load_symbol(lib, b"SDL_RumbleGamepad\0")?,
            })
        }
    }

    fn last_error(&self) -> String {
        // SAFETY: SDL_GetError returns a valid thread-local NUL-terminated string (or NULL).
        let ptr = unsafe { (self.get_error)() };
        if ptr.is_null() {
            return "unknown SDL3 error".to_string();
        }
        // SAFETY: ptr is non-null and NUL-terminated for the duration of this read.
        let msg = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
        if msg.is_empty() {
            "unknown SDL3 error".to_string()
        } else {
            msg.into_owned()
        }
    }
}

// ---------------------------------------------------------------------------
// Backend abstraction (monomorphized for SdlBackend, mocked in inline tests)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum BackendEvent {
    Refresh(u32),
    GamepadAdded(u32),
    GamepadRemoved(u32),
    SteamHandleChanged(u32),
    Button {
        id: u32,
        button: c_int,
        down: bool,
    },
    Axis {
        id: u32,
        axis: c_int,
        value: i16,
    },
    Touchpad {
        id: u32,
        touchpad: c_int,
        finger: c_int,
        down: bool,
        x: f32,
        y: f32,
    },
    CapSense {
        id: u32,
        sensor: c_int,
        down: bool,
    },
    GyroUpdate {
        id: u32,
        sensor_ns: u64,
        data: [f32; 3],
    },
    Other,
}

trait Backend {
    type Handle: Copy;

    fn update_gamepads(&mut self);
    fn poll_event(&mut self) -> Option<BackendEvent>;
    fn last_event_ns(&self) -> u64 {
        0
    }
    fn clock_ns(&self) -> u64 {
        self.last_event_ns()
    }
    fn list_gamepad_ids(&mut self) -> Vec<u32>;
    fn vendor_product(&mut self, id: u32) -> (u16, u16);
    fn open_gamepad(&mut self, id: u32) -> Option<Self::Handle>;
    fn steam_handle(&self, handle: Self::Handle) -> u64;
    fn close_gamepad(&mut self, handle: Self::Handle);
    fn gamepad_connected(&mut self, handle: Self::Handle) -> bool;
    fn button(&mut self, handle: Self::Handle, button: c_int) -> bool;
    fn capsense(&mut self, handle: Self::Handle, sensor: c_int) -> bool;
    fn stick_sensors(&self, _handle: Self::Handle) -> u8 {
        0
    }
    fn axis(&mut self, handle: Self::Handle, axis: c_int) -> i16;
    fn battery(&mut self, handle: Self::Handle) -> (i32, i32);
    fn num_touchpads(&mut self, handle: Self::Handle) -> c_int;
    fn touchpad_finger(&mut self, handle: Self::Handle, touchpad: c_int) -> Option<(f32, f32)>;
    fn has_gyro(&mut self, handle: Self::Handle) -> bool;
    fn set_gyro_enabled(&mut self, handle: Self::Handle, enabled: bool) -> bool;
    fn rumble(&mut self, handle: Self::Handle, low: u16, high: u16, ms: u32);
    fn quit(&mut self);
}

struct SdlBackend {
    #[cfg(windows)]
    poll_wait_ns: u64,
    timestamp: u64,
    fns: SdlFns,
    // Field drop order is significant:
    // InputCore::drop runs first (closing gamepads and calling SDL_Quit while `_lib` is loaded),
    // then `_lib` unloads the shared library, and finally `_session` releases ACTIVE_SESSION.
    _lib: Library,
    _session: SessionGuard,
}

impl SdlBackend {
    fn open(path: &Path, source: Source) -> Result<Self, String> {
        // SAFETY: Loading a dynamic library executes OS loader hooks in the target SDL3 binary.
        let lib = unsafe { Library::new(path) }
            .map_err(|err| format!("failed to load SDL3 library '{}': {err}", path.display()))?;

        // SAFETY: Symbols are resolved against the pinned SDL3 ABI and held only while `lib` lives.
        let fns = unsafe { SdlFns::load(&lib) }?;
        let session = SessionGuard::try_acquire()?;

        // Pack into SdlBackend before calling into SDL so even early error drops unload `_lib`
        // before releasing `_session`.
        let backend = Self {
            #[cfg(windows)]
            poll_wait_ns: 1_000_000,
            timestamp: 0,
            fns,
            _lib: lib,
            _session: session,
        };

        // SDL filters the bus VID/PID first. Its ForID getters then translate Steam
        // slots to the underlying controller, which we check separately at attach.
        let (allowed, hid) = match source {
            Source::Direct => (TRITON_DEVICE_LIST, c"1"),
            Source::Steam => (c"0x28de/0x11ff", c"0"),
        };
        // SAFETY: Hint names and values are static NUL-terminated C strings.
        unsafe {
            (backend.fns.set_hint_with_priority)(
                c"SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT".as_ptr(),
                allowed.as_ptr(),
                SDL_HINT_OVERRIDE,
            );
            // Slint owns the event loop. SDL would otherwise swallow SIGTERM
            // and turn it into a quit event that this input-only backend discards.
            #[cfg(unix)]
            (backend.fns.set_hint)(c"SDL_NO_SIGNAL_HANDLERS".as_ptr(), c"1".as_ptr());
            (backend.fns.set_hint)(c"SDL_JOYSTICK_HIDAPI".as_ptr(), c"1".as_ptr());
            // Watch hidraw creation and permission changes directly. This
            // lets the mapper finish setup while udev is still processing
            // an add event, before other desktop clients race to open it.
            #[cfg(target_os = "linux")]
            if source == Source::Direct {
                (backend.fns.set_hint_with_priority)(
                    c"SDL_HIDAPI_UDEV".as_ptr(),
                    c"0".as_ptr(),
                    SDL_HINT_OVERRIDE,
                );
            }
            (backend.fns.set_hint_with_priority)(
                c"SDL_JOYSTICK_HIDAPI_STEAM".as_ptr(),
                hid.as_ptr(),
                SDL_HINT_OVERRIDE,
            );
            (backend.fns.set_hint)(
                c"SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS".as_ptr(),
                c"1".as_ptr(),
            );
        }

        // SAFETY: SDL_Init is called once while holding SessionGuard.
        let ok = unsafe { (backend.fns.init)(SDL_INIT_GAMEPAD) };
        if !ok {
            let err = backend.fns.last_error();
            return Err(format!("SDL_Init(SDL_INIT_GAMEPAD) failed: {err}"));
        }

        Ok(backend)
    }
}

impl Backend for SdlBackend {
    type Handle = *mut SdlGamepad;
    fn last_event_ns(&self) -> u64 {
        self.timestamp
    }
    fn clock_ns(&self) -> u64 {
        // SAFETY: the SDL library stays loaded throughout the session.
        unsafe { (self.fns.get_ticks_ns)() }
    }

    fn update_gamepads(&mut self) {
        // SAFETY: SDL gamepad subsystem is initialized.
        unsafe { (self.fns.update_gamepads)() };
    }

    fn poll_event(&mut self) -> Option<BackendEvent> {
        let mut ev = SdlEvent::zeroed();
        // SAFETY: `ev` is valid, properly aligned, and 128 bytes matching `SDL_Event`.
        let got = unsafe { (self.fns.poll_event)(&mut ev) };
        if !got {
            return None;
        }
        // SAFETY: `type_` is the leading field of every `SDL_Event` union member.
        let ev_type = unsafe { ev.type_ };
        // SAFETY: SDL_CommonEvent has the same initialized leading fields in every SDL event.
        self.timestamp = unsafe { ev.gdevice.timestamp };
        let parsed = match ev_type {
            SDL_EVENT_GAMEPAD_REMAPPED | SDL_EVENT_JOYSTICK_BATTERY_UPDATED => {
                // SAFETY: both event types begin with SDL_CommonEvent followed
                // by the joystick ID, as in SDL_GamepadDeviceEvent.
                BackendEvent::Refresh(unsafe { ev.gdevice.which })
            }
            SDL_EVENT_GAMEPAD_ADDED => {
                // SAFETY: `SDL_EVENT_GAMEPAD_ADDED` populates `gdevice`.
                BackendEvent::GamepadAdded(unsafe { ev.gdevice.which })
            }
            SDL_EVENT_GAMEPAD_REMOVED => {
                // SAFETY: `SDL_EVENT_GAMEPAD_REMOVED` populates `gdevice`.
                BackendEvent::GamepadRemoved(unsafe { ev.gdevice.which })
            }
            SDL_EVENT_GAMEPAD_STEAM_HANDLE_UPDATED => {
                // SAFETY: This device event populates gdevice in the pinned ABI.
                BackendEvent::SteamHandleChanged(unsafe { ev.gdevice.which })
            }
            SDL_EVENT_GAMEPAD_BUTTON_DOWN | SDL_EVENT_GAMEPAD_BUTTON_UP => {
                // SAFETY: `SDL_EVENT_GAMEPAD_BUTTON_DOWN/UP` populates `gbutton`.
                let btn_ev = unsafe { ev.gbutton };
                BackendEvent::Button {
                    id: btn_ev.which,
                    button: c_int::from(btn_ev.button),
                    down: ev_type == SDL_EVENT_GAMEPAD_BUTTON_DOWN,
                }
            }
            SDL_EVENT_GAMEPAD_AXIS_MOTION => {
                // SAFETY: `SDL_EVENT_GAMEPAD_AXIS_MOTION` populates `gaxis`.
                let axis_ev = unsafe { ev.gaxis };
                BackendEvent::Axis {
                    id: axis_ev.which,
                    axis: c_int::from(axis_ev.axis),
                    value: axis_ev.value,
                }
            }
            SDL_EVENT_GAMEPAD_TOUCHPAD_DOWN
            | SDL_EVENT_GAMEPAD_TOUCHPAD_MOTION
            | SDL_EVENT_GAMEPAD_TOUCHPAD_UP => {
                // SAFETY: `SDL_EVENT_GAMEPAD_TOUCHPAD_*` populates `gtouchpad`.
                let tp_ev = unsafe { ev.gtouchpad };
                BackendEvent::Touchpad {
                    id: tp_ev.which,
                    touchpad: tp_ev.touchpad,
                    finger: tp_ev.finger,
                    down: ev_type != SDL_EVENT_GAMEPAD_TOUCHPAD_UP,
                    x: tp_ev.x,
                    y: tp_ev.y,
                }
            }
            SDL_EVENT_GAMEPAD_CAPSENSE_TOUCH | SDL_EVENT_GAMEPAD_CAPSENSE_RELEASE => {
                // SAFETY: `SDL_EVENT_GAMEPAD_CAPSENSE_*` populates `gcapsense`.
                let cs_ev = unsafe { ev.gcapsense };
                BackendEvent::CapSense {
                    id: cs_ev.which,
                    sensor: c_int::from(cs_ev.capsense),
                    down: ev_type == SDL_EVENT_GAMEPAD_CAPSENSE_TOUCH,
                }
            }
            SDL_EVENT_GAMEPAD_SENSOR_UPDATE => {
                // SAFETY: `SDL_EVENT_GAMEPAD_SENSOR_UPDATE` populates `gsensor`.
                let sensor_ev = unsafe { ev.gsensor };
                if sensor_ev.sensor == SDL_SENSOR_GYRO {
                    BackendEvent::GyroUpdate {
                        id: sensor_ev.which,
                        sensor_ns: sensor_ev.sensor_timestamp,
                        data: sensor_ev.data,
                    }
                } else {
                    BackendEvent::Other
                }
            }
            _ => BackendEvent::Other,
        };
        Some(parsed)
    }

    fn list_gamepad_ids(&mut self) -> Vec<u32> {
        let mut count: c_int = 0;
        // SAFETY: `SDL_GetGamepads` writes `count` and returns an SDL-allocated buffer or NULL.
        let ids_ptr = unsafe { (self.fns.get_gamepads)(&mut count) };
        if ids_ptr.is_null() {
            return Vec::new();
        }
        let ids = if count > 0 {
            // SAFETY: `ids_ptr` points to `count` valid `SDL_JoystickID` (`u32`) entries.
            unsafe { std::slice::from_raw_parts(ids_ptr, count as usize) }.to_vec()
        } else {
            Vec::new()
        };
        // SAFETY: Every non-null return from `SDL_GetGamepads` must be freed via `SDL_free`.
        unsafe { (self.fns.free)(ids_ptr.cast()) };
        ids
    }

    fn vendor_product(&mut self, id: u32) -> (u16, u16) {
        // SAFETY: Safe to call for any joystick instance ID.
        unsafe {
            (
                (self.fns.get_gamepad_vendor_for_id)(id),
                (self.fns.get_gamepad_product_for_id)(id),
            )
        }
    }

    fn open_gamepad(&mut self, id: u32) -> Option<Self::Handle> {
        // SAFETY: Opens a gamepad handle owned by this slot until `close_gamepad`.
        let handle = unsafe { (self.fns.open_gamepad)(id) };
        if handle.is_null() { None } else { Some(handle) }
    }

    fn steam_handle(&self, handle: Self::Handle) -> u64 {
        // SAFETY: We own this open gamepad on the SDL thread.
        unsafe { (self.fns.steam_handle)(handle) }
    }

    fn close_gamepad(&mut self, handle: Self::Handle) {
        if !handle.is_null() {
            // SAFETY: `handle` was returned by `SDL_OpenGamepad` and is closed once.
            unsafe { (self.fns.close_gamepad)(handle) };
        }
    }

    fn gamepad_connected(&mut self, handle: Self::Handle) -> bool {
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`.
        unsafe { (self.fns.gamepad_connected)(handle) }
    }

    fn button(&mut self, handle: Self::Handle, button: c_int) -> bool {
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`.
        unsafe { (self.fns.get_gamepad_button)(handle, button) }
    }

    fn capsense(&mut self, handle: Self::Handle, sensor: c_int) -> bool {
        match self.fns.get_gamepad_capsense {
            // SAFETY: `handle` is a live opened `SDL_Gamepad*`.
            Some(func) => unsafe { func(handle, sensor) },
            None => false,
        }
    }

    fn stick_sensors(&self, handle: Self::Handle) -> u8 {
        let (Some(has), Some(_)) = (self.fns.gamepad_has_capsense, self.fns.get_gamepad_capsense)
        else {
            return 0;
        };
        // SAFETY: the pad is open. Check both capabilities once on attach.
        unsafe {
            u8::from(has(handle, SDL_GAMEPAD_CAPSENSE_LEFT_STICK))
                | (u8::from(has(handle, SDL_GAMEPAD_CAPSENSE_RIGHT_STICK)) << 1)
        }
    }

    fn axis(&mut self, handle: Self::Handle, axis: c_int) -> i16 {
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`.
        unsafe { (self.fns.get_gamepad_axis)(handle, axis) }
    }

    fn battery(&mut self, handle: Self::Handle) -> (i32, i32) {
        let mut percent: c_int = -1;
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`; `percent` is writable.
        let state = unsafe { (self.fns.get_gamepad_power_info)(handle, &mut percent) };
        (state, normalize_battery(state, percent))
    }

    fn num_touchpads(&mut self, handle: Self::Handle) -> c_int {
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`.
        unsafe { (self.fns.get_num_gamepad_touchpads)(handle) }
    }

    fn touchpad_finger(&mut self, handle: Self::Handle, touchpad: c_int) -> Option<(f32, f32)> {
        let mut down = false;
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`; pressure pointer may be NULL.
        let ok = unsafe {
            (self.fns.get_gamepad_touchpad_finger)(
                handle,
                touchpad,
                0,
                &mut down,
                &mut x,
                &mut y,
                ptr::null_mut(),
            )
        };
        if ok && down { Some((x, y)) } else { None }
    }

    fn has_gyro(&mut self, handle: Self::Handle) -> bool {
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`.
        unsafe { (self.fns.gamepad_has_sensor)(handle, SDL_SENSOR_GYRO) }
    }

    fn set_gyro_enabled(&mut self, handle: Self::Handle, enabled: bool) -> bool {
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`.
        unsafe { (self.fns.set_gamepad_sensor_enabled)(handle, SDL_SENSOR_GYRO, enabled) }
    }

    fn rumble(&mut self, handle: Self::Handle, low: u16, high: u16, ms: u32) {
        // SAFETY: `handle` is a live opened `SDL_Gamepad*`.
        let _ = unsafe { (self.fns.rumble_gamepad)(handle, low, high, ms) };
    }

    fn quit(&mut self) {
        // SAFETY: Called once during `InputCore::drop` after closing all gamepads.
        unsafe { (self.fns.quit)() };
    }
}

// ---------------------------------------------------------------------------
// Stable four-slot controller state machine
// ---------------------------------------------------------------------------

struct Slot<H: Copy> {
    info: DeviceInfo,
    id: u32,
    handle: H,
    has_gyro: bool,
    gyro_enabled: bool,
    gyro_received_ns: u64,
    scanned_ns: u64,
    state: Frame,
}

pub(crate) const GYRO_EXPIRY_MS: u64 = 60;

impl<H: Copy> Slot<H> {
    // Report time and sensor time have different origins. Use the former
    // for freshness and the latter to integrate exactly one sample.
    fn snapshot(&self, event_ns: u64) -> Frame {
        let mut frame = self.state;
        if event_ns.saturating_sub(self.gyro_received_ns) >= GYRO_EXPIRY_MS * 1_000_000 {
            frame.gyro_ns = Some(0);
            frame.gyro = [0.0; 3];
        }
        frame
    }
}

/// SDL emits X and Y separately. Do not invent an intermediate direction
/// between coordinates from one physical report. A repeated axis, a new
/// timestamp or a different input ends the batch.
struct StickSample {
    slot: usize,
    id: u32,
    stamp: u64,
    axes: u8,
}

impl StickSample {
    fn continues(&self, next: BackendEvent, stamp: u64) -> bool {
        match next {
            // Raw joystick events can be interleaved with gamepad events.
            BackendEvent::Other => true,
            BackendEvent::Axis { id, axis, .. } => {
                id == self.id
                    && stamp == self.stamp
                    && sdl_axis_to_index(axis).is_some_and(|i| i < 4 && self.axes & (1 << i) == 0)
            }
            _ => false,
        }
    }

    fn publish<B: Backend>(
        &self,
        core: &mut InputCore<B>,
        on_edge: &mut impl FnMut(usize, Frame, u64),
    ) {
        if let Some(slot) = core.slots[self.slot].as_ref()
            && slot.id == self.id
            && core.backend.gamepad_connected(slot.handle)
        {
            on_edge(self.slot, slot.snapshot(self.stamp), self.stamp);
        }
    }
}

struct InputCore<B: Backend> {
    limit: usize,
    source: Source,
    steam_scan_ns: u64,
    scan_slot: usize,
    gyro_mask: u8,
    monitor: Option<Box<Monitor>>,
    slots: [Option<Slot<B::Handle>>; MAX_SLOTS],
    backend: B,
}

impl<B: Backend> InputCore<B> {
    fn new(backend: B) -> Self {
        Self::with_gyro(backend, (1 << MAX_SLOTS) - 1)
    }

    fn with_gyro(backend: B, gyro_mask: u8) -> Self {
        Self::from_source(backend, gyro_mask, Source::Direct)
    }

    fn from_source(backend: B, gyro_mask: u8, source: Source) -> Self {
        Self::with_limit(backend, gyro_mask, source, MAX_SLOTS)
    }

    fn with_limit(mut backend: B, gyro_mask: u8, source: Source, limit: usize) -> Self {
        backend.update_gamepads();
        let mut core = Self {
            limit: limit.clamp(1, MAX_SLOTS),
            source,
            scan_slot: 0,
            steam_scan_ns: backend.clock_ns().saturating_add(1_000_000_000),
            gyro_mask,
            monitor: None,
            slots: [None, None, None, None],
            backend,
        };
        core.scan_existing(&[]);
        core
    }

    fn request_gyros(&mut self, mask: u8) {
        let changed = self.gyro_mask ^ mask;
        if changed == 0 {
            return;
        }
        self.gyro_mask = mask;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let Some(slot) = slot else { continue };
            if changed & (1 << i) == 0 || !slot.has_gyro {
                continue;
            }
            let enable = mask & (1 << i) != 0;
            // Clear cached sensor values on BOTH transitions. An old turn
            // must never become the first mouse motion on resume.
            slot.state.gyro = [0.; 3];
            slot.state.gyro_ns = Some(0);
            slot.gyro_received_ns = 0;
            let available = self.backend.set_gyro_enabled(slot.handle, enable);
            slot.gyro_enabled = enable && available;
            slot.info.gyro = !enable || available;
        }
    }

    fn find_slot_by_id(&self, id: u32) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|s| s.id == id))
    }

    fn first_free_slot(&self) -> Option<usize> {
        self.slots[..self.limit].iter().position(Option::is_none)
    }

    fn attach(&mut self, id: u32) {
        if id == 0 || self.find_slot_by_id(id).is_some() {
            return;
        }
        let (vendor, product) = self.backend.vendor_product(id);
        if !is_steam_controller(vendor, product) {
            return;
        }
        let Some(slot_idx) = self.first_free_slot() else {
            return;
        };
        let Some(handle) = self.backend.open_gamepad(id) else {
            return;
        };
        // In Steam mode a bare Xbox pad (including our own virtual output),
        // a raw Triton and an unmapped Steam slot must all stay out of the relay.
        let steam = self.backend.steam_handle(handle) != 0;
        if steam != (self.source == Source::Steam) {
            self.backend.close_gamepad(handle);
            return;
        }
        let product = if steam {
            STEAM_VIRTUAL_PRODUCT
        } else {
            product
        };
        let has_gyro = self.backend.has_gyro(handle);
        let requested = self.gyro_mask & (1 << slot_idx) != 0;
        let gyro_enabled = requested && has_gyro && self.backend.set_gyro_enabled(handle, true);
        let mut slot = Slot {
            info: DeviceInfo {
                product,
                power: 0,
                gyro: has_gyro && (!requested || gyro_enabled),
            },
            id,
            handle,
            has_gyro,
            gyro_enabled,
            gyro_received_ns: 0,
            scanned_ns: 0,
            state: Frame {
                gyro_ns: Some(0),
                stick_sensors: if steam {
                    0
                } else {
                    self.backend.stick_sensors(handle)
                },
                ..Frame::default()
            },
        };
        Self::sample_handle(&mut self.backend, &mut slot, true);
        self.slots[slot_idx] = Some(slot);
    }

    fn close_slot(&mut self, slot_idx: usize) -> Option<u32> {
        let slot = self.slots[slot_idx].take()?;
        if let Some(m) = self.monitor.as_mut()
            && m.slot == slot_idx
        {
            m.reports.reset();
            m.last = None;
        }
        if slot.gyro_enabled {
            let _ = self.backend.set_gyro_enabled(slot.handle, false);
        }
        self.backend.close_gamepad(slot.handle);
        Some(slot.id)
    }

    fn detach(&mut self, id: u32) -> bool {
        let Some(slot_idx) = self.find_slot_by_id(id) else {
            return false;
        };
        self.close_slot(slot_idx).is_some()
    }

    fn scan_existing(&mut self, excluded_ids: &[u32]) {
        if self.first_free_slot().is_none() {
            return;
        }
        let ids = self.backend.list_gamepad_ids();
        for id in ids {
            if self.first_free_slot().is_none() {
                break;
            }
            if !excluded_ids.contains(&id) {
                self.attach(id);
            }
        }
    }

    // SDL getters take the joystick lock and resolve bindings individually.
    // Every changed input is already in state from the ordered gamepad events.
    // Recheck active inputs on every pass so a missed release cannot keep a
    // key held, trigger a delayed hold, or carry motion into the next poll.
    fn sample_handle(backend: &mut B, slot: &mut Slot<B::Handle>, full: bool) {
        let handle = slot.handle;
        let state = &mut slot.state;
        let check = if full { u64::MAX } else { state.buttons };
        let mut buttons = 0;
        if check != 0 {
            for &(bit, sdl) in &HARDWARE_BUTTONS {
                if check & (1 << bit) != 0 && backend.button(handle, sdl) {
                    buttons |= 1 << bit;
                }
            }
            for &(bit, sensor) in &CAPSENSE_BUTTONS {
                if check & (1 << bit) != 0 && backend.capsense(handle, sensor) {
                    buttons |= 1 << bit;
                }
            }
        }
        for (value, axis) in state.axes.iter_mut().zip(SDL_AXES) {
            if full || *value != 0 {
                *value = backend.axis(handle, axis);
            }
        }
        if full || state.pads.iter().any(Option::is_some) {
            let count = backend.num_touchpads(handle);
            for (index, pad) in state.pads.iter_mut().enumerate() {
                if (index as c_int) < count && (full || pad.is_some()) {
                    *pad = backend.touchpad_finger(handle, index as c_int);
                    if pad.is_some() {
                        buttons |= 1 << TOUCHPAD_TOUCH_BITS[index];
                    }
                } else {
                    *pad = None;
                }
            }
        }
        state.buttons = buttons;
        if full {
            (slot.info.power, state.battery) = backend.battery(handle);
        }
    }

    fn poll(&mut self) -> [Option<Frame>; MAX_SLOTS] {
        self.poll_with_edges(|_, _| {})
    }

    fn poll_with_edges(
        &mut self,
        mut on_edge: impl FnMut(usize, Frame),
    ) -> [Option<Frame>; MAX_SLOTS] {
        // The public snapshot API always asks SDL for the complete state.
        self.collect(true, Default::default(), |slot, frame, _| {
            on_edge(slot, frame)
        })
    }

    fn poll_timed_edges(
        &mut self,
        sampling: [Sampling; MAX_SLOTS],
        on_edge: impl FnMut(usize, Frame, u64),
    ) -> [Option<Frame>; MAX_SLOTS] {
        // Steam can change the interpretation of its virtual pad on the fly.
        // Monitoring also wants a fully reconciled calibration sample.
        let full = self.source == Source::Steam || self.monitor.is_some();
        self.collect(full, sampling, on_edge)
    }

    fn collect(
        &mut self,
        full: bool,
        sampling: [Sampling; MAX_SLOTS],
        mut on_edge: impl FnMut(usize, Frame, u64),
    ) -> [Option<Frame>; MAX_SLOTS] {
        let mut detached_ids = [0u32; 16];
        let mut detached_len = 0usize;

        let mut movement: Option<StickSample> = None;
        while let Some(ev) = self.backend.poll_event() {
            if let Some(sample) = movement.take() {
                if sample.continues(ev, self.backend.last_event_ns()) {
                    movement = Some(sample);
                } else {
                    sample.publish(self, &mut on_edge);
                }
            }
            if let Some(m) = self.monitor.as_mut()
                && let BackendEvent::Button { id, .. }
                | BackendEvent::Axis { id, .. }
                | BackendEvent::Touchpad { id, .. }
                | BackendEvent::CapSense { id, .. }
                | BackendEvent::GyroUpdate { id, .. } = ev
                && self.slots[m.slot].as_ref().is_some_and(|s| s.id == id)
            {
                m.push(self.backend.last_event_ns());
            }
            match ev {
                BackendEvent::Refresh(id) => {
                    if let Some(i) = self.find_slot_by_id(id) {
                        self.slots[i].as_mut().unwrap().scanned_ns = 0;
                    }
                }
                BackendEvent::GamepadAdded(id) => {
                    if !detached_ids[..detached_len].contains(&id) {
                        self.attach(id);
                    }
                }
                BackendEvent::SteamHandleChanged(id) => {
                    // An unchanged SDL instance can now refer to a different player.
                    // Publish the empty slot once so old toggles, keys and rumble
                    // are released before rechecking the new physical identity.
                    if self.detach(id) && detached_len < detached_ids.len() {
                        detached_ids[detached_len] = id;
                        detached_len += 1;
                    }
                    self.steam_scan_ns = 0;
                }
                BackendEvent::GamepadRemoved(id) => {
                    if self.detach(id) && detached_len < detached_ids.len() {
                        detached_ids[detached_len] = id;
                        detached_len += 1;
                    }
                }
                BackendEvent::Button { id, button, down } => {
                    if let Some(bit) = sdl_button_to_bit(button)
                        && let Some(slot_idx) = self.find_slot_by_id(id)
                    {
                        let handle = self.slots[slot_idx].as_ref().unwrap().handle;
                        if !self.backend.gamepad_connected(handle) {
                            if let Some(detached_id) = self.close_slot(slot_idx)
                                && detached_len < detached_ids.len()
                            {
                                detached_ids[detached_len] = detached_id;
                                detached_len += 1;
                            }
                            continue;
                        }
                        let slot = self.slots[slot_idx].as_mut().unwrap();
                        let mask = 1u64 << bit;
                        let prev = slot.state.buttons;
                        if down {
                            slot.state.buttons |= mask;
                        } else {
                            slot.state.buttons &= !mask;
                        }
                        if slot.state.buttons != prev {
                            let event_ns = self.backend.last_event_ns();
                            on_edge(slot_idx, slot.snapshot(event_ns), event_ns);
                        }
                    }
                }
                BackendEvent::Axis { id, axis, value } => {
                    if let Some(axis_idx) = sdl_axis_to_index(axis)
                        && let Some(slot_idx) = self.find_slot_by_id(id)
                        && let Some(slot) = self.slots[slot_idx].as_mut()
                    {
                        let old = std::mem::replace(&mut slot.state.axes[axis_idx], value);
                        if axis_idx < 4 && old != value && sampling[slot_idx].sticks[axis_idx / 2] {
                            movement
                                .get_or_insert_with(|| StickSample {
                                    id,
                                    slot: slot_idx,
                                    stamp: self.backend.last_event_ns(),
                                    axes: 0,
                                })
                                .axes |= 1 << axis_idx;
                        }
                        // Stage thresholds are layout-dependent. Pass travel to the mapper
                        // in order, even if the whole squeeze fits between two polls.
                        if axis_idx >= 4
                            && old != value
                            && self.backend.gamepad_connected(slot.handle)
                        {
                            let event_ns = self.backend.last_event_ns();
                            on_edge(slot_idx, slot.snapshot(event_ns), event_ns);
                        }
                    }
                }
                BackendEvent::Touchpad {
                    id,
                    touchpad,
                    finger,
                    down,
                    x,
                    y,
                } => {
                    if finger == 0
                        && (0..2).contains(&touchpad)
                        && let Some(slot_idx) = self.find_slot_by_id(id)
                        && let Some(slot) = self.slots[slot_idx].as_mut()
                    {
                        let tp = touchpad as usize;
                        let mask = 1u64 << TOUCHPAD_TOUCH_BITS[tp];
                        let was_down = slot.state.buttons & mask != 0;
                        let moved = down
                            && sampling[slot_idx].pads[tp]
                            && slot.state.pads[tp] != Some((x, y));
                        if down {
                            slot.state.pads[tp] = Some((x, y));
                            slot.state.buttons |= mask;
                        } else {
                            slot.state.pads[tp] = None;
                            slot.state.buttons &= !mask;
                        }
                        if (was_down != down || moved)
                            && self.backend.gamepad_connected(slot.handle)
                        {
                            let event_ns = self.backend.last_event_ns();
                            on_edge(slot_idx, slot.snapshot(event_ns), event_ns);
                        }
                    }
                }
                BackendEvent::CapSense { id, sensor, down } => {
                    if let Some(bit) = sdl_capsense_to_bit(sensor)
                        && let Some(slot_idx) = self.find_slot_by_id(id)
                        && let Some(slot) = self.slots[slot_idx].as_mut()
                    {
                        let mask = 1u64 << bit;
                        let was_down = slot.state.buttons & mask != 0;
                        if down {
                            slot.state.buttons |= mask;
                        } else {
                            slot.state.buttons &= !mask;
                        }
                        if was_down != down && self.backend.gamepad_connected(slot.handle) {
                            let event_ns = self.backend.last_event_ns();
                            on_edge(slot_idx, slot.snapshot(event_ns), event_ns);
                        }
                    }
                }
                BackendEvent::GyroUpdate {
                    id,
                    data,
                    sensor_ns,
                } => {
                    if let Some(slot_idx) = self.find_slot_by_id(id)
                        && let Some(slot) = self.slots[slot_idx].as_mut()
                        && slot.gyro_enabled
                    {
                        let event_ns = self.backend.last_event_ns();
                        let stamp = if sensor_ns == 0 { event_ns } else { sensor_ns };
                        // SDL_GetGamepadSensorData is a cache, not a new sensor
                        // report. Never refresh a sample because a button changed.
                        if stamp != 0
                            && slot.state.gyro_ns != Some(stamp)
                            && data.iter().all(|v| v.is_finite())
                        {
                            slot.state.gyro = data;
                            slot.state.gyro_ns = Some(stamp);
                            slot.gyro_received_ns = event_ns;
                            if sampling[slot_idx].gyro {
                                on_edge(slot_idx, slot.state, event_ns);
                            }
                        }
                    }
                }
                BackendEvent::Other => {}
            }
        }

        if let Some(sample) = movement {
            sample.publish(self, &mut on_edge);
        }

        // Catch silent disconnects where a gamepad went offline without an event.
        for idx in 0..MAX_SLOTS {
            let disconnected = self.slots[idx]
                .as_ref()
                .is_some_and(|slot| !self.backend.gamepad_connected(slot.handle));
            if disconnected
                && let Some(id) = self.close_slot(idx)
                && detached_len < detached_ids.len()
            {
                detached_ids[detached_len] = id;
                detached_len += 1;
            }
        }

        // If a slot opened up, promote any already-connected waiting controller.
        if detached_len > 0 {
            self.scan_existing(&detached_ids[..detached_len]);
        }

        let now = self.backend.clock_ns();
        // Steam can publish the slot file after SDL added the virtual pad.
        // SDL only emits handle-change events for already open gamepads.
        if self.source == Source::Steam && detached_len == 0 && now >= self.steam_scan_ns {
            self.steam_scan_ns = now.saturating_add(1_000_000_000);
            self.scan_existing(&[]);
        }
        let mut frames = [None; MAX_SLOTS];
        for (idx, frame_out) in frames.iter_mut().enumerate() {
            let Some(slot) = self.slots[idx].as_mut() else {
                continue;
            };
            // Rotate full snapshots across players, with an independent 4 ms
            // deadline. Always reconcile at attach, after a stall or clock reset.
            let scan = full
                || self.scan_slot == idx
                || slot.scanned_ns == 0
                || now <= slot.scanned_ns
                || now - slot.scanned_ns >= 4_000_000;
            Self::sample_handle(&mut self.backend, slot, scan);
            if scan {
                slot.scanned_ns = now;
            }
            *frame_out = Some(slot.snapshot(now));
        }
        self.scan_slot = (self.scan_slot + 1) % MAX_SLOTS;
        frames
    }

    fn rumble(&mut self, slot: usize, low: u16, high: u16, ms: u32) {
        if let Some(Some(entry)) = self.slots.get(slot) {
            self.backend.rumble(entry.handle, low, high, ms);
        }
    }
}

impl<B: Backend> Drop for InputCore<B> {
    fn drop(&mut self) {
        for idx in 0..MAX_SLOTS {
            let _ = self.close_slot(idx);
        }
        self.backend.quit();
    }
}

// ---------------------------------------------------------------------------
// Inline unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::mem::{align_of, offset_of, size_of};
    use std::rc::Rc;
    use std::sync::Mutex;

    static TEST_SDL_LOCK: Mutex<()> = Mutex::new(());

    #[derive(Clone, Debug)]
    struct FakeDevice {
        steam_handle: u64,
        vendor: u16,
        product: u16,
        connected: bool,
        buttons: HashMap<c_int, bool>,
        capsense: HashMap<c_int, bool>,
        axes: [i16; 6],
        power_state: c_int,
        battery_percent: c_int,
        num_touchpads: c_int,
        pads: [Option<(f32, f32)>; 2],
        has_gyro: bool,
        gyro_enabled: bool,
        open_count: usize,
        close_count: usize,
        rumbles: Vec<(u16, u16, u32)>,
    }

    impl FakeDevice {
        fn triton(product: u16) -> Self {
            Self {
                vendor: VALVE_VENDOR_ID,
                steam_handle: 0,
                product,
                connected: true,
                buttons: HashMap::new(),
                capsense: HashMap::new(),
                axes: [0; 6],
                power_state: SDL_POWERSTATE_ON_BATTERY,
                battery_percent: 80,
                num_touchpads: 2,
                pads: [None, None],
                has_gyro: true,
                gyro_enabled: false,
                open_count: 0,
                close_count: 0,
                rumbles: Vec::new(),
            }
        }
    }

    #[derive(Default)]
    struct MockState {
        event_stamps: VecDeque<u64>,
        current_stamp: u64,
        clock: u64,
        samples: usize,
        devices: HashMap<u32, FakeDevice>,
        enumerated_ids: Vec<u32>,
        events: VecDeque<BackendEvent>,
        next_handle: usize,
        handles: HashMap<usize, u32>,
        lifecycle_log: Vec<String>,
        quit_count: usize,
        update_count: usize,
    }

    #[derive(Clone)]
    struct MockBackend {
        state: Rc<RefCell<MockState>>,
    }

    impl MockBackend {
        fn new() -> (Self, Rc<RefCell<MockState>>) {
            let state = Rc::new(RefCell::new(MockState::default()));
            (
                Self {
                    state: Rc::clone(&state),
                },
                state,
            )
        }
    }

    impl Backend for MockBackend {
        type Handle = usize;

        fn update_gamepads(&mut self) {
            self.state.borrow_mut().update_count += 1;
        }

        fn poll_event(&mut self) -> Option<BackendEvent> {
            let mut st = self.state.borrow_mut();
            st.current_stamp = st.event_stamps.pop_front().unwrap_or_default();
            st.events.pop_front()
        }
        fn last_event_ns(&self) -> u64 {
            self.state.borrow().current_stamp
        }

        fn clock_ns(&self) -> u64 {
            let st = self.state.borrow();
            st.clock.max(st.current_stamp)
        }
        fn list_gamepad_ids(&mut self) -> Vec<u32> {
            self.state.borrow().enumerated_ids.clone()
        }

        fn vendor_product(&mut self, id: u32) -> (u16, u16) {
            self.state
                .borrow()
                .devices
                .get(&id)
                .map(|d| (d.vendor, d.product))
                .unwrap_or((0, 0))
        }

        fn open_gamepad(&mut self, id: u32) -> Option<Self::Handle> {
            let mut st = self.state.borrow_mut();
            let dev = st.devices.get_mut(&id)?;
            dev.open_count += 1;
            st.next_handle += 1;
            let handle = st.next_handle;
            st.handles.insert(handle, id);
            st.lifecycle_log.push(format!("open:{id}"));
            Some(handle)
        }

        fn steam_handle(&self, handle: Self::Handle) -> u64 {
            let st = self.state.borrow();
            st.devices[&st.handles[&handle]].steam_handle
        }

        fn close_gamepad(&mut self, handle: Self::Handle) {
            let mut st = self.state.borrow_mut();
            if let Some(id) = st.handles.remove(&handle) {
                if let Some(dev) = st.devices.get_mut(&id) {
                    dev.close_count += 1;
                }
                st.lifecycle_log.push(format!("close:{id}"));
            }
        }

        fn gamepad_connected(&mut self, handle: Self::Handle) -> bool {
            let st = self.state.borrow();
            st.handles
                .get(&handle)
                .and_then(|id| st.devices.get(id))
                .is_some_and(|d| d.connected)
        }

        fn button(&mut self, handle: Self::Handle, button: c_int) -> bool {
            let st = self.state.borrow();
            st.handles
                .get(&handle)
                .and_then(|id| st.devices.get(id))
                .and_then(|d| d.buttons.get(&button).copied())
                .unwrap_or(false)
        }

        fn capsense(&mut self, handle: Self::Handle, sensor: c_int) -> bool {
            let st = self.state.borrow();
            st.handles
                .get(&handle)
                .and_then(|id| st.devices.get(id))
                .and_then(|d| d.capsense.get(&sensor).copied())
                .unwrap_or(false)
        }

        fn axis(&mut self, handle: Self::Handle, axis: c_int) -> i16 {
            let st = self.state.borrow();
            st.handles
                .get(&handle)
                .and_then(|id| st.devices.get(id))
                .and_then(|d| d.axes.get(axis as usize).copied())
                .unwrap_or(0)
        }

        fn battery(&mut self, handle: Self::Handle) -> (i32, i32) {
            let mut st = self.state.borrow_mut();
            st.samples += 1;
            st.handles
                .get(&handle)
                .and_then(|id| st.devices.get(id))
                .map(|d| {
                    (
                        d.power_state,
                        normalize_battery(d.power_state, d.battery_percent),
                    )
                })
                .unwrap_or((0, -1))
        }

        fn num_touchpads(&mut self, handle: Self::Handle) -> c_int {
            let st = self.state.borrow();
            st.handles
                .get(&handle)
                .and_then(|id| st.devices.get(id))
                .map(|d| d.num_touchpads)
                .unwrap_or(0)
        }

        fn touchpad_finger(&mut self, handle: Self::Handle, touchpad: c_int) -> Option<(f32, f32)> {
            let st = self.state.borrow();
            st.handles
                .get(&handle)
                .and_then(|id| st.devices.get(id))
                .and_then(|d| d.pads.get(touchpad as usize).copied().flatten())
        }

        fn has_gyro(&mut self, handle: Self::Handle) -> bool {
            let st = self.state.borrow();
            st.handles
                .get(&handle)
                .and_then(|id| st.devices.get(id))
                .is_some_and(|d| d.has_gyro)
        }

        fn set_gyro_enabled(&mut self, handle: Self::Handle, enabled: bool) -> bool {
            let mut st = self.state.borrow_mut();
            let Some(&id) = st.handles.get(&handle) else {
                return false;
            };
            if let Some(dev) = st.devices.get_mut(&id) {
                dev.gyro_enabled = enabled;
                st.lifecycle_log.push(format!("gyro:{id}:{enabled}"));
                true
            } else {
                false
            }
        }

        fn rumble(&mut self, handle: Self::Handle, low: u16, high: u16, ms: u32) {
            let mut st = self.state.borrow_mut();
            if let Some(&id) = st.handles.get(&handle)
                && let Some(dev) = st.devices.get_mut(&id)
            {
                dev.rumbles.push((low, high, ms));
            }
        }

        fn quit(&mut self) {
            let mut st = self.state.borrow_mut();
            st.quit_count += 1;
            st.lifecycle_log.push("quit".to_string());
        }
    }

    #[test]
    fn sdl_event_abi_layout_matches_headers() {
        assert_eq!(size_of::<SdlEvent>(), 128);
        assert!(align_of::<SdlEvent>() >= 8);
        assert_eq!(offset_of!(SdlGamepadAxisEvent, type_), 0);
        assert_eq!(offset_of!(SdlGamepadAxisEvent, timestamp), 8);
        assert_eq!(offset_of!(SdlGamepadAxisEvent, which), 16);
        assert_eq!(offset_of!(SdlGamepadAxisEvent, axis), 20);
        assert_eq!(offset_of!(SdlGamepadAxisEvent, value), 24);
        assert_eq!(offset_of!(SdlGamepadButtonEvent, type_), 0);
        assert_eq!(offset_of!(SdlGamepadButtonEvent, timestamp), 8);
        assert_eq!(offset_of!(SdlGamepadButtonEvent, which), 16);
        assert_eq!(offset_of!(SdlGamepadButtonEvent, button), 20);
        assert_eq!(offset_of!(SdlGamepadButtonEvent, down), 21);
        assert_eq!(offset_of!(SdlGamepadDeviceEvent, type_), 0);
        assert_eq!(offset_of!(SdlGamepadDeviceEvent, timestamp), 8);
        assert_eq!(offset_of!(SdlGamepadDeviceEvent, which), 16);
        assert_eq!(offset_of!(SdlGamepadTouchpadEvent, which), 16);
        assert_eq!(offset_of!(SdlGamepadTouchpadEvent, touchpad), 20);
        assert_eq!(offset_of!(SdlGamepadTouchpadEvent, finger), 24);
        assert_eq!(offset_of!(SdlGamepadTouchpadEvent, x), 28);
        assert_eq!(offset_of!(SdlGamepadTouchpadEvent, y), 32);
        assert_eq!(offset_of!(SdlGamepadTouchpadEvent, pressure), 36);
        assert_eq!(offset_of!(SdlGamepadSensorEvent, which), 16);
        assert_eq!(offset_of!(SdlGamepadSensorEvent, sensor), 20);
        assert_eq!(offset_of!(SdlGamepadSensorEvent, data), 24);
        assert_eq!(offset_of!(SdlGamepadSensorEvent, sensor_timestamp), 40);
        assert_eq!(offset_of!(SdlGamepadCapSenseEvent, which), 16);
        assert_eq!(offset_of!(SdlGamepadCapSenseEvent, capsense), 20);
        assert_eq!(offset_of!(SdlGamepadCapSenseEvent, down), 21);
    }

    #[test]
    fn steam_requires_a_real_triton_and_rechecks_on_reassignment() {
        for source in [Source::Direct, Source::Steam] {
            let (backend, state) = MockBackend::new();
            {
                let mut st = state.borrow_mut();
                st.enumerated_ids = vec![1, 2, 3, 4, 5];
                st.devices.insert(1, FakeDevice::triton(0x1304));
                st.devices.insert(2, FakeDevice::triton(0x1302));
                st.devices.get_mut(&2).unwrap().steam_handle = 41;
                st.devices
                    .insert(3, FakeDevice::triton(STEAM_VIRTUAL_PRODUCT));
                let mut xbox = FakeDevice::triton(0x028e);
                xbox.vendor = 0x045e;
                st.devices.insert(4, xbox.clone());
                xbox.steam_handle = 42;
                st.devices.insert(5, xbox);
            }
            let mut reader = InputCore::from_source(backend, 0, source);
            assert_eq!(reader.slots.iter().flatten().count(), 1);
            let slot = reader.slots[0].as_ref().unwrap();
            if source == Source::Direct {
                assert_eq!(slot.id, 1);
                assert_eq!(slot.info.connection(), "Puck");
                continue;
            }
            assert_eq!(slot.id, 2);
            assert!(!slot.info.puck());
            assert_eq!(slot.info.connection(), "Steam Input");
            {
                let mut st = state.borrow_mut();
                st.devices.get_mut(&2).unwrap().steam_handle = 43;
                st.events.push_back(BackendEvent::SteamHandleChanged(2));
            }
            assert!(reader.poll().iter().all(Option::is_none));
            assert!(reader.poll()[0].is_some());
            {
                let mut st = state.borrow_mut();
                st.devices.get_mut(&2).unwrap().vendor = 0x045e;
                st.events.push_back(BackendEvent::SteamHandleChanged(2));
            }
            assert!(reader.poll().iter().all(Option::is_none));
            assert!(reader.poll().iter().all(Option::is_none));
            {
                let mut st = state.borrow_mut();
                st.devices.get_mut(&2).unwrap().vendor = VALVE_VENDOR_ID;
                st.event_stamps.push_back(1_000_000_000);
            }
            assert!(reader.poll()[0].is_some(), "late Steam slot metadata");
        }
    }

    #[test]
    fn steam_controller_vid_pid_filter() {
        assert!(is_steam_controller(0x28de, 0x1302));
        assert!(is_steam_controller(0x28de, 0x1303));
        assert!(is_steam_controller(0x28de, 0x1304));
        assert!(is_steam_controller(0x28de, 0x1305));

        assert!(!is_steam_controller(0x28de, 0x11ff)); // Steam Virtual Gamepad
        assert!(!is_steam_controller(0x045e, 0x028e)); // Xbox 360 virtual output
        assert!(!is_steam_controller(0x0000, 0x1302));
    }

    #[test]
    fn button_bit_ordering_matches_specification() {
        let expected_hardware: [(u32, c_int); 22] = [
            (0, SDL_GAMEPAD_BUTTON_SOUTH),          // a
            (1, SDL_GAMEPAD_BUTTON_EAST),           // b
            (2, SDL_GAMEPAD_BUTTON_WEST),           // x
            (3, SDL_GAMEPAD_BUTTON_NORTH),          // y
            (4, SDL_GAMEPAD_BUTTON_LEFT_SHOULDER),  // lb
            (5, SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER), // rb
            (6, SDL_GAMEPAD_BUTTON_LEFT_STICK),     // ls
            (7, SDL_GAMEPAD_BUTTON_RIGHT_STICK),    // rs
            (8, SDL_GAMEPAD_BUTTON_BACK),           // back
            (9, SDL_GAMEPAD_BUTTON_START),          // start
            (10, SDL_GAMEPAD_BUTTON_GUIDE),         // guide
            (11, SDL_GAMEPAD_BUTTON_DPAD_UP),       // up
            (12, SDL_GAMEPAD_BUTTON_DPAD_DOWN),     // down
            (13, SDL_GAMEPAD_BUTTON_DPAD_LEFT),     // left
            (14, SDL_GAMEPAD_BUTTON_DPAD_RIGHT),    // right
            (15, SDL_GAMEPAD_BUTTON_RIGHT_PADDLE1), // r4
            (16, SDL_GAMEPAD_BUTTON_LEFT_PADDLE1),  // l4
            (17, SDL_GAMEPAD_BUTTON_RIGHT_PADDLE2), // r5
            (18, SDL_GAMEPAD_BUTTON_LEFT_PADDLE2),  // l5
            (19, SDL_GAMEPAD_BUTTON_MISC1),         // quick
            (20, SDL_GAMEPAD_BUTTON_MISC2),         // rpad-click
            (21, SDL_GAMEPAD_BUTTON_TOUCHPAD),      // lpad-click
        ];

        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            st.devices
                .insert(1, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            st.enumerated_ids.push(1);
        }
        let mut core = InputCore::new(backend);

        // Verify each hardware button sets exactly its assigned bit.
        for &(bit, sdl_btn) in &expected_hardware {
            {
                let mut st = state.borrow_mut();
                let dev = st.devices.get_mut(&1).unwrap();
                dev.buttons.clear();
                dev.buttons.insert(sdl_btn, true);
            }
            let frame = core.poll()[0].expect("slot 0 active");
            assert_eq!(frame.buttons, 1u64 << bit, "hardware button bit {bit}");
        }

        // Clear hardware buttons, then verify capsense bits 26..=29.
        let expected_capsense: [(u32, c_int); 4] = [
            (26, SDL_GAMEPAD_CAPSENSE_LEFT_STICK),  // ls-touch
            (27, SDL_GAMEPAD_CAPSENSE_RIGHT_STICK), // rs-touch
            (28, SDL_GAMEPAD_CAPSENSE_LEFT_GRIP),   // lg-touch
            (29, SDL_GAMEPAD_CAPSENSE_RIGHT_GRIP),  // rg-touch
        ];
        {
            let mut st = state.borrow_mut();
            st.devices.get_mut(&1).unwrap().buttons.clear();
        }
        for &(bit, cs) in &expected_capsense {
            {
                let mut st = state.borrow_mut();
                let dev = st.devices.get_mut(&1).unwrap();
                dev.capsense.clear();
                dev.capsense.insert(cs, true);
            }
            let frame = core.poll()[0].expect("slot 0 active");
            assert_eq!(frame.buttons, 1u64 << bit, "capsense bit {bit}");
        }

        // Verify touchpad touch bits 30 (lpad-touch) and 31 (rpad-touch) and that
        // trigger stages (22..=25) and directional bits (32..=47) stay unset even at extreme axes.
        {
            let mut st = state.borrow_mut();
            let dev = st.devices.get_mut(&1).unwrap();
            dev.capsense.clear();
            dev.axes = [-32768, 32767, 32767, -32768, 32767, 32767];
            dev.pads = [Some((0.1, 0.9)), Some((0.8, 0.2))];
        }
        let frame = core.poll()[0].expect("slot 0 active");
        assert_eq!(frame.buttons, (1u64 << 30) | (1u64 << 31));
        assert_eq!(frame.axes, [-32768, 32767, 32767, -32768, 32767, 32767]);
        assert_eq!(frame.pads, [Some((0.1, 0.9)), Some((0.8, 0.2))]);
        // Explicitly assert trigger-stage bits 22..=25 and directional bits 32..=47 are 0.
        let mapping_reserved_mask: u64 = (0b1111u64 << 22) | (0xFFFFu64 << 32);
        assert_eq!(frame.buttons & mapping_reserved_mask, 0);
    }

    #[test]
    fn relay_enables_selected_gyros_only_and_discards_old_turns() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            for id in 1..=4 {
                let mut dev = FakeDevice::triton(TRITON_PRODUCT_BLE);
                dev.has_gyro = id != 3;
                st.devices.insert(id, dev);
                st.enumerated_ids.push(id);
            }
        }
        let mut core = InputCore::with_gyro(backend, 0);
        let calls = || {
            state
                .borrow()
                .lifecycle_log
                .iter()
                .filter(|e| e.starts_with("gyro:"))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert!(calls().is_empty());
        assert!(core.slots[0].as_ref().unwrap().info.gyro);
        core.request_gyros(0b1101);
        for _ in 0..4 {
            core.request_gyros(0b1101);
        }
        assert_eq!(calls(), ["gyro:1:true", "gyro:4:true"]);
        let event = || BackendEvent::GyroUpdate {
            id: 1,
            data: [1., 2., 3.],
            sensor_ns: 42,
        };
        state.borrow_mut().events.push_back(event());
        assert_eq!(core.poll()[0].unwrap().gyro_ns, Some(42));
        core.request_gyros(0b1010);
        state.borrow_mut().events.push_back(event());
        assert_eq!(core.poll()[0].unwrap().gyro, [0.; 3]);
        core.request_gyros(0b1011);
        assert_eq!(core.poll()[0].unwrap().gyro_ns, Some(0));
        assert_eq!(
            calls(),
            [
                "gyro:1:true",
                "gyro:4:true",
                "gyro:1:false",
                "gyro:2:true",
                "gyro:1:true"
            ]
        );
        core.request_gyros(0);
        assert!(state.borrow().devices.values().all(|d| !d.gyro_enabled));
        assert!(core.slots[0].as_ref().unwrap().info.gyro);
        assert!(!core.slots[2].as_ref().unwrap().info.gyro);
    }

    #[test]
    fn reconnect_obeys_the_active_sensor_mask() {
        let (backend, state) = MockBackend::new();
        let mut core = InputCore::with_gyro(backend, 0b10);
        for id in 1..=3 {
            state
                .borrow_mut()
                .devices
                .insert(id, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            core.attach(id);
        }
        assert!(state.borrow().devices[&2].gyro_enabled);
        assert!(!state.borrow().devices[&1].gyro_enabled);
        core.detach(2);
        state
            .borrow_mut()
            .devices
            .insert(7, FakeDevice::triton(TRITON_PRODUCT_WIRED));
        core.attach(7);
        assert!(state.borrow().devices[&7].gyro_enabled);
        assert!(!state.borrow().devices[&2].gyro_enabled);
        assert!(!state.borrow().devices[&3].gyro_enabled);
    }

    #[test]
    fn battery_and_gyro_sampling() {
        assert_eq!(normalize_battery(SDL_POWERSTATE_ON_BATTERY, 42), 42);
        assert_eq!(normalize_battery(SDL_POWERSTATE_ON_BATTERY, 150), 100);
        assert_eq!(normalize_battery(SDL_POWERSTATE_CHARGING, 75), 75);
        assert_eq!(normalize_battery(SDL_POWERSTATE_CHARGED, -1), 100);
        assert_eq!(normalize_battery(SDL_POWERSTATE_CHARGED, 98), 98);
        assert_eq!(normalize_battery(0, 50), -1); // UNKNOWN
        assert_eq!(normalize_battery(2, 50), -1); // NO_BATTERY
        assert_eq!(normalize_battery(-1, 50), -1); // ERROR

        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            let mut dev = FakeDevice::triton(TRITON_PRODUCT_BLE);
            dev.power_state = SDL_POWERSTATE_CHARGING;
            dev.battery_percent = 63;
            st.devices.insert(10, dev);
            st.enumerated_ids.push(10);
        }
        let mut core = InputCore::new(backend);
        assert!(state.borrow().devices[&10].gyro_enabled);

        state
            .borrow_mut()
            .events
            .push_back(BackendEvent::GyroUpdate {
                sensor_ns: 50_000_000,
                id: 10,
                data: [1.25, -0.5, 0.75],
            });
        let f1 = core.poll()[0].expect("slot 0 active");
        assert_eq!(f1.battery, 63);
        assert_eq!(f1.gyro, [1.25, -0.5, 0.75]);

        assert_eq!(f1.gyro_ns, Some(50_000_000));
        let gyro = |sensor_ns| BackendEvent::GyroUpdate {
            id: 10,
            data: [-2.0, 0.25, 3.5],
            sensor_ns,
        };
        {
            let mut st = state.borrow_mut();
            st.events
                .extend([gyro(50_000_000), gyro(55_000_000), gyro(60_000_000)]);
            st.event_stamps
                .extend([5_000_000, 10_000_000, 15_000_000, 16_000_000]);
        }
        let mut stamps = vec![];
        let f = core.poll_timed_edges(
            [Sampling {
                gyro: true,
                ..Default::default()
            }; MAX_SLOTS],
            |_, frame, _| stamps.push(frame.gyro_ns),
        );
        assert_eq!(stamps, [Some(55_000_000), Some(60_000_000)]);
        assert_eq!(f[0].unwrap().gyro, [-2.0, 0.25, 3.5]);
        state.borrow_mut().event_stamps.push_back(75_000_000);
        let expired = core.poll()[0].unwrap();
        assert_eq!(expired.gyro, [0.; 3]);
        assert_eq!(expired.gyro_ns, Some(0));
        {
            let mut st = state.borrow_mut();
            st.events.push_back(gyro(0));
            st.event_stamps.extend([80_000_000, 81_000_000]);
        }
        assert_eq!(core.poll()[0].unwrap().gyro_ns, Some(80_000_000));
    }

    #[test]
    fn player_limit_is_applied_before_opening_devices_and_during_hotplug() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            for id in 1..=4 {
                st.devices
                    .insert(id, FakeDevice::triton(TRITON_PRODUCT_WIRED));
                st.enumerated_ids.push(id);
            }
        }
        let mut core = InputCore::with_limit(backend, 0, Source::Direct, 2);
        state
            .borrow_mut()
            .events
            .push_back(BackendEvent::GamepadAdded(3));
        assert_eq!(core.poll().iter().flatten().count(), 2);
        assert_eq!(state.borrow().devices[&3].open_count, 0);
        {
            let mut st = state.borrow_mut();
            st.enumerated_ids.remove(0);
            st.events.push_back(BackendEvent::GamepadRemoved(1));
        }
        let _ = core.poll();
        assert_eq!(
            core.slots.each_ref().map(|s| s.as_ref().map(|s| s.id)),
            [Some(3), Some(2), None, None]
        );
        assert_eq!(state.borrow().devices[&4].open_count, 0);
    }

    #[test]
    fn stable_four_slots_hotplug_and_waiting_fifth_controller() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            // Non-Triton device must be ignored during initial scan.
            let mut xbox = FakeDevice::triton(TRITON_PRODUCT_WIRED);
            xbox.vendor = 0x045e;
            xbox.product = 0x028e;
            st.devices.insert(99, xbox);

            st.devices
                .insert(1, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            st.devices.insert(2, FakeDevice::triton(TRITON_PRODUCT_BLE));
            st.devices
                .insert(3, FakeDevice::triton(TRITON_PRODUCT_PROTEUS_DONGLE));
            st.devices
                .insert(4, FakeDevice::triton(TRITON_PRODUCT_NEREID_DONGLE));
            st.devices
                .insert(5, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            st.devices.get_mut(&1).unwrap().battery_percent = 11;
            st.devices.get_mut(&2).unwrap().battery_percent = 22;
            st.devices.get_mut(&3).unwrap().battery_percent = 33;
            st.devices.get_mut(&4).unwrap().battery_percent = 44;
            st.devices.get_mut(&5).unwrap().battery_percent = 55;

            st.enumerated_ids = vec![99, 1, 2];
        }

        let mut core = InputCore::new(backend);
        assert_eq!(state.borrow().devices[&99].open_count, 0);

        // Duplicate GamepadAdded for ID 1 must not reopen or move slots.
        {
            let mut st = state.borrow_mut();
            st.events.push_back(BackendEvent::GamepadAdded(1));
            st.events.push_back(BackendEvent::GamepadAdded(3));
            st.events.push_back(BackendEvent::GamepadAdded(4));
            // 5th controller arrives while all 4 slots are full -> ignored for now.
            st.events.push_back(BackendEvent::GamepadAdded(5));
            st.enumerated_ids = vec![1, 2, 3, 4, 5];
        }
        let frames = core.poll();
        assert_eq!(
            frames.map(|f| f.map(|v| v.battery)),
            [Some(11), Some(22), Some(33), Some(44)]
        );
        assert_eq!(state.borrow().devices[&1].open_count, 1);
        assert_eq!(state.borrow().devices[&5].open_count, 0);

        // Remove slot 1 (id=2): slots 0, 2, 3 keep their exact positions and waiting id=5 takes slot 1!
        {
            let mut st = state.borrow_mut();
            st.enumerated_ids = vec![1, 3, 4, 5];
            st.events.push_back(BackendEvent::GamepadRemoved(2));
        }
        let frames = core.poll();
        assert_eq!(
            frames.map(|f| f.map(|v| v.battery)),
            [Some(11), Some(55), Some(33), Some(44)]
        );
        assert_eq!(state.borrow().devices[&2].close_count, 1);

        // Silent disconnect on slot 0 (id=1) with no waiting devices leaves slot 0 empty and slots 1..3 intact.
        {
            let mut st = state.borrow_mut();
            st.devices.get_mut(&1).unwrap().connected = false;
            st.enumerated_ids = vec![3, 4, 5];
        }
        let frames = core.poll();
        assert_eq!(
            frames.map(|f| f.map(|v| v.battery)),
            [None, Some(55), Some(33), Some(44)]
        );
        assert_eq!(state.borrow().devices[&1].close_count, 1);

        // Reconnecting id=2 takes the lowest free slot (slot 0) without shifting slots 1..3.
        {
            let mut st = state.borrow_mut();
            st.enumerated_ids = vec![2, 3, 4, 5];
            st.events.push_back(BackendEvent::GamepadAdded(2));
        }
        let frames = core.poll();
        assert_eq!(
            frames.map(|f| f.map(|v| v.battery)),
            [Some(22), Some(55), Some(33), Some(44)]
        );
    }

    #[test]
    fn timestamps_make_it_through_one_queued_press_and_release() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            st.devices
                .insert(1, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            st.enumerated_ids = vec![1];
        }
        let mut core = InputCore::new(backend);
        core.monitor = Some(Box::new(Monitor::new(0)));
        {
            let mut st = state.borrow_mut();
            st.event_stamps.extend([12_000_100, 322_000_400]);
            for down in [true, false] {
                st.events.push_back(BackendEvent::Button {
                    id: 1,
                    button: SDL_GAMEPAD_BUTTON_SOUTH,
                    down,
                });
            }
        }
        let mut edges = Vec::new();
        core.poll_timed_edges(Default::default(), |slot, frame, ts| {
            edges.push((slot, frame.buttons, ts))
        });
        assert_eq!(edges, [(0, 1 << BIT_A, 12_000_100), (0, 0, 322_000_400)]);
        assert_eq!(core.monitor.as_ref().unwrap().last.unwrap().0, 322_000_400);
    }

    #[test]
    fn a_missed_release_is_reconciled_on_the_first_poll() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            let mut dev = FakeDevice::triton(TRITON_PRODUCT_BLE);
            dev.buttons.insert(SDL_GAMEPAD_BUTTON_SOUTH, true);
            dev.capsense.insert(SDL_GAMEPAD_CAPSENSE_LEFT_GRIP, true);
            dev.pads[1] = Some((0.3, 0.9));
            dev.axes[5] = 31_000;
            st.devices.insert(1, dev);
            st.enumerated_ids.push(1);
            st.clock = 1_000_000;
        }
        let mut core = InputCore::new(backend);
        let read = |core: &mut InputCore<MockBackend>| {
            core.poll_timed_edges(Default::default(), |_, _, _| {})[0].unwrap()
        };
        let before = read(&mut core);
        assert_eq!(
            before.buttons,
            (1 << BIT_A) | (1 << BIT_LG_TOUCH) | (1 << BIT_RPAD_TOUCH)
        );
        assert_eq!(before.axes[5], 31_000);
        assert!(before.pads[1].is_some());
        {
            let mut st = state.borrow_mut();
            st.samples = 0;
            st.clock += 1_000_000;
            let device = st.devices.get_mut(&1).unwrap();
            device.buttons.clear();
            device.capsense.clear();
            device.pads[1] = None;
            device.axes[5] = 0;
        }
        let after = read(&mut core);
        assert_eq!(state.borrow().samples, 0);
        assert_eq!(after.buttons, 0);
        assert_eq!(after.axes[5], 0);
        assert!(after.pads[1].is_none());
        // A clock reset or a stalled poll also recovers a silent press.
        for now in [1, 10_000_000] {
            state.borrow_mut().clock = now;
            state.borrow_mut().devices.get_mut(&1).unwrap().axes[1] = now as i16;
            assert_eq!(read(&mut core).axes[1], now as i16);
        }
    }

    #[test]
    fn direct_reader_rotates_snapshots_without_deferring_events() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            for id in 1..=4 {
                st.devices
                    .insert(id, FakeDevice::triton(TRITON_PRODUCT_WIRED));
                st.enumerated_ids.push(id);
            }
            st.clock = 1_000_000;
        }
        let mut core = InputCore::new(backend);
        let read = |core: &mut InputCore<MockBackend>, ms| {
            state.borrow_mut().clock = ms * 1_000_000u64;
            core.poll_timed_edges(Default::default(), |_, _, _| {})
        };
        read(&mut core, 1);
        state.borrow_mut().samples = 0;
        for ms in 2..=9 {
            let pressed = ms % 2 == 0;
            let value = ms as i16 * 1000;
            {
                let mut st = state.borrow_mut();
                for id in 1..=4 {
                    let dev = st.devices.get_mut(&id).unwrap();
                    dev.buttons.insert(SDL_GAMEPAD_BUTTON_SOUTH, pressed);
                    dev.axes[0] = value;
                    st.events.push_back(BackendEvent::Button {
                        id,
                        button: SDL_GAMEPAD_BUTTON_SOUTH,
                        down: pressed,
                    });
                    st.events.push_back(BackendEvent::Axis {
                        id,
                        axis: SDL_GAMEPAD_AXIS_LEFTX,
                        value,
                    });
                }
            }
            let frames = read(&mut core, ms);
            for f in frames.into_iter().map(Option::unwrap) {
                assert_eq!(f.buttons & 1 != 0, pressed);
                assert_eq!(f.axes[0], value);
            }
        }
        // One four-controller sweep for every four polls, not one per pad per poll.
        assert_eq!(state.borrow().samples, 8);
        // No SDL events. A silent release is immediate. A silent new axis
        // motion is recovered by the full scan even when the queue is empty.
        for dev in state.borrow_mut().devices.values_mut() {
            dev.axes[0] = 0;
            dev.axes[2] = 4000;
        }
        for ms in 10..=13 {
            let frames = read(&mut core, ms);
            assert!(frames.iter().flatten().all(|f| f.axes[0] == 0));
            assert_eq!(
                frames
                    .into_iter()
                    .flatten()
                    .filter(|f| f.axes[2] == 4000)
                    .count(),
                ms as usize - 9
            );
        }
        // A power or mapping update, a stall and a snapshot request all bypass the rotation.
        {
            let mut st = state.borrow_mut();
            st.devices.get_mut(&1).unwrap().battery_percent = 55;
            st.events.push_back(BackendEvent::Refresh(1));
        }
        assert_eq!(read(&mut core, 14)[0].unwrap().battery, 55);
        state.borrow_mut().samples = 0;
        read(&mut core, 23);
        assert_eq!(state.borrow().samples, 4);
        state.borrow_mut().clock += 1;
        core.poll();
        assert_eq!(state.borrow().samples, 8);
        // A disconnect is checked on every pass including non-scanned slots.
        state.borrow_mut().devices.get_mut(&1).unwrap().connected = false;
        assert!(read(&mut core, 24)[0].is_none());
    }

    #[test]
    fn poll_with_edges_preserves_press_release_and_order() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            st.devices
                .insert(1, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            st.devices.insert(2, FakeDevice::triton(TRITON_PRODUCT_BLE));
            st.enumerated_ids = vec![1, 2];
        }
        let mut core = InputCore::new(backend);

        // Press+release of A on slot 0 interleaved with B on slot 1 during one poll cycle.
        // Live button state at snapshot time is already released (false).
        {
            let mut st = state.borrow_mut();
            st.events.push_back(BackendEvent::Button {
                id: 1,
                button: SDL_GAMEPAD_BUTTON_SOUTH,
                down: true,
            });
            st.events.push_back(BackendEvent::Button {
                id: 2,
                button: SDL_GAMEPAD_BUTTON_EAST,
                down: true,
            });
            st.events.push_back(BackendEvent::Button {
                id: 1,
                button: SDL_GAMEPAD_BUTTON_SOUTH,
                down: false,
            });
            st.events.push_back(BackendEvent::Button {
                id: 2,
                button: SDL_GAMEPAD_BUTTON_EAST,
                down: false,
            });
        }

        let mut edges = Vec::new();
        let final_frames = core.poll_with_edges(|slot, frame| edges.push((slot, frame)));

        assert_eq!(edges.len(), 4);
        assert_eq!(edges[0].0, 0);
        assert_eq!(edges[0].1.buttons, 1u64 << BIT_A);
        assert_eq!(edges[1].0, 1);
        assert_eq!(edges[1].1.buttons, 1u64 << BIT_B);
        assert_eq!(edges[2].0, 0);
        assert_eq!(edges[2].1.buttons, 0);
        assert_eq!(edges[3].0, 1);
        assert_eq!(edges[3].1.buttons, 0);

        assert_eq!(final_frames[0].unwrap().buttons, 0);
        assert_eq!(final_frames[1].unwrap().buttons, 0);

        // Hold A on poll 2, then release+press A within poll 3.
        {
            let mut st = state.borrow_mut();
            st.devices
                .get_mut(&1)
                .unwrap()
                .buttons
                .insert(SDL_GAMEPAD_BUTTON_SOUTH, true);
        }
        let held = core.poll();
        assert_eq!(held[0].unwrap().buttons, 1u64 << BIT_A);

        {
            let mut st = state.borrow_mut();
            st.events.push_back(BackendEvent::Button {
                id: 1,
                button: SDL_GAMEPAD_BUTTON_SOUTH,
                down: false,
            });
            st.events.push_back(BackendEvent::Button {
                id: 1,
                button: SDL_GAMEPAD_BUTTON_SOUTH,
                down: true,
            });
        }
        edges.clear();
        let final_held = core.poll_with_edges(|slot, frame| edges.push((slot, frame)));
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[0].1.buttons, 0);
        assert_eq!(edges[1].1.buttons, 1u64 << BIT_A);
        assert_eq!(final_held[0].unwrap().buttons, 1u64 << BIT_A);
    }

    #[test]
    fn poll_with_edges_preserves_axes_and_other_controls() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            let mut dev = FakeDevice::triton(TRITON_PRODUCT_WIRED);
            dev.battery_percent = 77;
            dev.axes = [100, -200, 300, -400, 500, 600];
            dev.buttons.insert(SDL_GAMEPAD_BUTTON_LEFT_SHOULDER, true);
            st.devices.insert(1, dev);
            st.enumerated_ids = vec![1];
        }
        let mut core = InputCore::new(backend);
        let _ = core.poll();

        {
            let mut st = state.borrow_mut();
            st.events.push_back(BackendEvent::Axis {
                id: 1,
                axis: SDL_GAMEPAD_AXIS_LEFT_TRIGGER,
                value: 25000,
            });
            st.events.push_back(BackendEvent::CapSense {
                id: 1,
                sensor: SDL_GAMEPAD_CAPSENSE_LEFT_STICK,
                down: true,
            });
            st.events.push_back(BackendEvent::Touchpad {
                id: 1,
                touchpad: 0,
                finger: 0,
                down: true,
                x: 0.25,
                y: 0.75,
            });
            st.events.push_back(BackendEvent::GyroUpdate {
                sensor_ns: 50_000_000,
                id: 1,
                data: [0.5, -1.0, 2.0],
            });
            st.events.push_back(BackendEvent::Button {
                id: 1,
                button: SDL_GAMEPAD_BUTTON_SOUTH,
                down: true,
            });
            st.events.push_back(BackendEvent::Axis {
                id: 1,
                axis: SDL_GAMEPAD_AXIS_LEFTX,
                value: 16000,
            });
            st.events.push_back(BackendEvent::Touchpad {
                id: 1,
                touchpad: 0,
                finger: 0,
                down: false,
                x: 0.25,
                y: 0.75,
            });
            st.events.push_back(BackendEvent::Button {
                id: 1,
                button: SDL_GAMEPAD_BUTTON_SOUTH,
                down: false,
            });
        }

        let mut edges = Vec::new();
        let _ = core.poll_with_edges(|slot, frame| edges.push((slot, frame)));
        assert_eq!(edges.len(), 6);
        assert_eq!(edges[0].1.axes[4], 25000);
        assert_ne!(edges[1].1.buttons & (1 << BIT_LS_TOUCH), 0);
        assert_eq!(edges[2].1.pads[0], Some((0.25, 0.75)));
        assert_eq!(edges[4].1.pads[0], None);

        let down_frame = edges[3].1;
        assert_eq!(
            down_frame.buttons,
            (1u64 << BIT_LB) | (1u64 << BIT_A) | (1u64 << BIT_LS_TOUCH) | (1u64 << BIT_LPAD_TOUCH)
        );
        assert_eq!(down_frame.axes, [100, -200, 300, -400, 25000, 600]);
        assert_eq!(down_frame.pads, [Some((0.25, 0.75)), None]);
        assert_eq!(down_frame.gyro, [0.5, -1.0, 2.0]);
        assert_eq!(down_frame.battery, 77);

        let up_frame = edges[5].1;
        assert_eq!(up_frame.buttons, (1u64 << BIT_LB) | (1u64 << BIT_LS_TOUCH));
        assert_eq!(up_frame.axes, [16000, -200, 300, -400, 25000, 600]);
        assert_eq!(up_frame.pads, [None, None]);
        assert_eq!(up_frame.gyro, [0.5, -1.0, 2.0]);
        assert_eq!(up_frame.battery, 77);
    }

    #[test]
    fn quick_trigger_and_touch_release_before_sampling() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            st.devices
                .insert(1, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            st.enumerated_ids = vec![1];
        }
        let mut core = InputCore::new(backend);
        core.poll();
        for down in [true, false] {
            let mut st = state.borrow_mut();
            st.events.push_back(BackendEvent::Axis {
                id: 1,
                axis: SDL_GAMEPAD_AXIS_LEFT_TRIGGER,
                value: if down { 32000 } else { 0 },
            });
            st.events.push_back(BackendEvent::CapSense {
                id: 1,
                sensor: SDL_GAMEPAD_CAPSENSE_LEFT_STICK,
                down,
            });
        }
        let mut edges = Vec::new();
        let final_state = core
            .poll_with_edges(|_, f| edges.push((f.axes[4], f.buttons & (1 << BIT_LS_TOUCH) != 0)));
        assert_eq!(
            edges,
            [(32000, false), (32000, true), (0, true), (0, false)]
        );
        assert_eq!(final_state[0].unwrap().axes[4], 0);
    }

    #[test]
    fn direction_gestures_retain_complete_vectors_and_release_within_the_same_poll() {
        use crate::{axis::Target, layout::Layout, runtime::Mapper};
        let mut layout = Layout::default();
        assert_eq!(Mapper::from_layout(&layout).sampling, Sampling::default());
        let set = layout.add_layer("Look", 8, false, 0).unwrap();
        for (layer, index, target) in [
            (set, 1, Target::DPad),
            (set, 5, Target::Mouse),
            (0, 4, Target::ClickDPad),
        ] {
            let mut axis = layout.axis(layer, index);
            axis.target = target;
            layout.set_axis(layer, index, axis).unwrap();
        }
        let mut sampling = [Sampling::default(); MAX_SLOTS];
        sampling[0] = Mapper::from_layout(&layout).sampling;
        assert_eq!(sampling[0].sticks, [false, true]);
        assert_eq!(sampling[0].pads, [true, true]);

        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            st.devices
                .insert(1, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            st.enumerated_ids = vec![1];
        }
        let mut core = InputCore::new(backend);
        let axis = |axis, value| BackendEvent::Axis { id: 1, axis, value };
        let pad = |x, down| BackendEvent::Touchpad {
            id: 1,
            touchpad: 1,
            finger: 0,
            down,
            x,
            y: 0.5,
        };
        {
            let mut st = state.borrow_mut();
            for (stamp, event) in [
                (1, axis(SDL_GAMEPAD_AXIS_LEFTX, 43)), // ordinary analog input
                (2, axis(SDL_GAMEPAD_AXIS_RIGHTX, 888)),
                (2, BackendEvent::Other),
                (2, axis(SDL_GAMEPAD_AXIS_RIGHTY, 29000)), // one diagonal
                (3, axis(SDL_GAMEPAD_AXIS_RIGHTX, 0)),
                (3, axis(SDL_GAMEPAD_AXIS_RIGHTY, 0)),
                (4, axis(SDL_GAMEPAD_AXIS_RIGHTX, 32767)),
                (4, axis(SDL_GAMEPAD_AXIS_RIGHTX, 0)), // duplicate stamp, distinct edge
                (5, pad(0.5, true)),
                (6, pad(0.8, true)),
                (7, pad(0.8, true)), // identical position
                (8, pad(0.8, false)),
            ] {
                st.events.push_back(event);
                st.event_stamps.push_back(stamp);
            }
        }
        let mut edges = Vec::new();
        core.poll_timed_edges(sampling, |slot, f, ns| {
            assert_eq!(slot, 0);
            edges.push((ns, f.axes[2], f.axes[3], f.pads[1].map(|p| p.0)));
        });
        assert_eq!(
            edges,
            [
                (2, 888, 29000, None),
                (3, 0, 0, None),
                (4, 32767, 0, None),
                (4, 0, 0, None),
                (5, 0, 0, Some(0.5)),
                (6, 0, 0, Some(0.8)),
                (8, 0, 0, None)
            ]
        );
    }

    #[test]
    fn poll_with_edges_no_late_events_after_unplug_or_replacement() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            let mut dev1 = FakeDevice::triton(TRITON_PRODUCT_WIRED);
            dev1.battery_percent = 11;
            dev1.axes = [999, 888, 0, 0, 0, 0];
            let mut dev2 = FakeDevice::triton(TRITON_PRODUCT_BLE);
            dev2.battery_percent = 22;
            let mut dev3 = FakeDevice::triton(TRITON_PRODUCT_PROTEUS_DONGLE);
            dev3.battery_percent = 33;
            st.devices.insert(1, dev1);
            st.devices.insert(2, dev2);
            st.devices.insert(3, dev3);
            st.enumerated_ids = vec![1, 3];
        }
        let mut core = InputCore::new(backend);
        let _ = core.poll();

        // Unplug id=1, replace slot 0 with id=2, then deliver a late event for id=1
        // followed by a valid press+release for id=2.
        {
            let mut st = state.borrow_mut();
            st.enumerated_ids = vec![2, 3];
            st.events.push_back(BackendEvent::GamepadRemoved(1));
            st.events.push_back(BackendEvent::Button {
                id: 1,
                button: SDL_GAMEPAD_BUTTON_SOUTH,
                down: true,
            });
            st.events.push_back(BackendEvent::GamepadAdded(2));
            st.events.push_back(BackendEvent::Button {
                id: 1,
                button: SDL_GAMEPAD_BUTTON_WEST,
                down: true,
            });
            st.events.push_back(BackendEvent::Button {
                id: 2,
                button: SDL_GAMEPAD_BUTTON_EAST,
                down: true,
            });
            st.events.push_back(BackendEvent::Button {
                id: 2,
                button: SDL_GAMEPAD_BUTTON_EAST,
                down: false,
            });
        }

        let mut edges = Vec::new();
        let frames = core.poll_with_edges(|slot, frame| edges.push((slot, frame)));
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[0].0, 0);
        assert_eq!(edges[0].1.buttons, 1u64 << BIT_B);
        assert_eq!(edges[0].1.axes, [0; 6]); // Fresh state from id=2, not id=1's axes.
        assert_eq!(edges[0].1.battery, 22);
        assert_eq!(edges[1].0, 0);
        assert_eq!(edges[1].1.buttons, 0);
        assert_eq!(frames[0].unwrap().battery, 22);

        // Silent disconnect on slot 1 (id=3) must suppress late button events for id=3.
        {
            let mut st = state.borrow_mut();
            st.devices.get_mut(&3).unwrap().connected = false;
            st.enumerated_ids = vec![2];
            st.events.push_back(BackendEvent::Button {
                id: 3,
                button: SDL_GAMEPAD_BUTTON_NORTH,
                down: true,
            });
        }
        edges.clear();
        let frames = core.poll_with_edges(|slot, frame| edges.push((slot, frame)));
        assert!(edges.is_empty());
        assert!(frames[1].is_none());
    }

    #[test]
    fn rumble_and_drop_cleanup_order() {
        let (backend, state) = MockBackend::new();
        {
            let mut st = state.borrow_mut();
            st.devices
                .insert(7, FakeDevice::triton(TRITON_PRODUCT_WIRED));
            st.devices.insert(8, FakeDevice::triton(TRITON_PRODUCT_BLE));
            st.enumerated_ids = vec![7, 8];
        }
        {
            let mut core = InputCore::new(backend);
            core.rumble(0, 1000, 2000, 150);
            core.rumble(1, 3000, 4000, 250);
            core.rumble(2, 5000, 6000, 350); // empty slot -> no-op
            core.rumble(99, 7000, 8000, 450); // out-of-bounds -> no-op

            assert_eq!(state.borrow().devices[&7].rumbles, vec![(1000, 2000, 150)]);
            assert_eq!(state.borrow().devices[&8].rumbles, vec![(3000, 4000, 250)]);
        }

        // Verify Drop disabled gyro, closed all gamepads, and called SDL_Quit last.
        let st = state.borrow();
        assert_eq!(st.quit_count, 1);
        assert_eq!(st.devices[&7].close_count, 1);
        assert_eq!(st.devices[&8].close_count, 1);
        assert!(!st.devices[&7].gyro_enabled);
        assert!(!st.devices[&8].gyro_enabled);
        assert_eq!(st.lifecycle_log.last().map(String::as_str), Some("quit"));
        let quit_pos = st.lifecycle_log.iter().position(|e| e == "quit").unwrap();
        let close7 = st
            .lifecycle_log
            .iter()
            .position(|e| e == "close:7")
            .unwrap();
        let close8 = st
            .lifecycle_log
            .iter()
            .position(|e| e == "close:8")
            .unwrap();
        assert!(close7 < quit_pos && close8 < quit_pos);
    }

    #[test]
    fn open_nonexistent_library_returns_error_without_poisoning_session() {
        let _guard = TEST_SDL_LOCK.lock().unwrap();
        let err = Input::open(Path::new("nonexistent_sdl3_library_for_test.invalid"))
            .err()
            .expect("loading invalid path must fail");
        assert!(err.contains("failed to load SDL3 library"));
        assert!(!ACTIVE_SESSION.load(Ordering::Acquire));
    }

    #[test]
    fn packaged_sdl_symbols_without_touching_devices() {
        let _guard = TEST_SDL_LOCK.lock().unwrap();
        let Some(path) = std::env::var_os("PADRELAY_CHECK_SDL3_PATH") else {
            return;
        };
        // SAFETY: the build script points to our freshly built, pinned SDL.
        // No SDL init, physical devices, sensors or rumble are needed here.
        let lib = unsafe { Library::new(path) }.expect("load bundled SDL3");
        let api = unsafe { SdlFns::load(&lib) }.expect("bundled SDL3 symbols");
        assert!(api.get_gamepad_capsense.is_some());
        #[cfg(windows)]
        for name in [c"PadRelay_SetReadLock", c"PadRelay_OpenHaptics"] {
            // SAFETY: check only that the private Windows entry points exist.
            unsafe { lib.get::<*mut std::ffi::c_void>(name.to_bytes_with_nul()) }
                .expect("bundled SDL controller access extension");
        }
    }

    #[test]
    fn optional_real_sdl3_library_smoke_test() {
        let _guard = TEST_SDL_LOCK.lock().unwrap();
        let Some(path) = std::env::var_os("SISR_TEST_SDL3_PATH") else {
            return;
        };
        let path = Path::new(&path);
        let mut input = Input::open(path).expect("failed to open real SDL3 library");

        // Patched repo SDL3 must export capsense support.
        assert!(input.core.backend.fns.get_gamepad_capsense.is_some());

        // Second concurrent open must be rejected cleanly.
        assert!(Input::open(path).is_err());

        let _frames = input.poll();
        input.rumble(0, 0, 0, 0);
        input.rumble(4, 0, 0, 0);
        drop(input);

        // Re-opening after drop verifies clean SDL_Quit + unload + SessionGuard release.
        let mut reopened = Input::open(path).expect("failed to reopen real SDL3 library");
        let _frames2 = reopened.poll();
    }
}
