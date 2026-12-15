//! Per-controller stick, trigger, and gyro calibration.
//!
//! [`Calibration`] is plain data. Its default value is an identity transform:
//! full stick deflection still reaches both endpoints after a resting center is
//! removed, triggers are remapped from their measured travel, and gyro bias is
//! subtracted in [`crate::input::Frame::gyro`] order (pitch, yaw, roll).
//!
//! [`Sampler`] measures those values from frames. [`DiagTracker`] turns ordered
//! timestamps into a rate and gap reading. Sample paths use fixed buffers only.
//!
//! This module stores no player, profile, or device identity.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Largest stored stick center, in normalized stick units.
pub const MAX_STICK_CENTER: f64 = 0.35;
/// Resting stick samples past this radius are treated as movement.
pub const MAX_STICK_JITTER: f64 = 0.25;
/// Centers smaller than this are left at zero.
pub const STICK_CENTER_EPSILON: f64 = 0.01;
/// Largest stored gyro bias, radians per second, on one axis.
pub const MAX_GYRO_BIAS: f64 = 2.0;
/// Gyro capture is rejected when any axis spans more than this, in radians per second.
pub const MAX_GYRO_SPREAD: f64 = 0.35;
/// Gyro capture is rejected when the mean rate exceeds this, in radians per second.
pub const MAX_GYRO_REST: f64 = 1.0;
/// Highest accepted trigger rest floor, in percent.
pub const MAX_TRIGGER_REST: i32 = 50;
/// Lowest accepted explicit trigger ceiling, in percent. Zero means full scale.
pub const MIN_TRIGGER_FULL: i32 = 20;
/// Highest trigger ceiling, in percent.
pub const MAX_TRIGGER_FULL: i32 = 100;
/// Capture length used when a caller passes a zero window.
pub const DEFAULT_CAPTURE_NS: u64 = 1_500_000_000;
/// Gyro bias is not reported from fewer than this many finite samples.
pub const GYRO_MIN_SAMPLES: u32 = 8;

const MIN_CENTERED_DEADZONE: u8 = 3;
const MAX_STICK_DEADZONE: u8 = 40;
const MAX_GYRO_DEADZONE: u8 = 20;
const GYRO_FULL_SCALE: f64 = 3.5;
const TRIGGER_REST_LIMIT: i32 = 20;
const TRIGGER_PULL_AT: i32 = 30;
const TRIGGER_MIN_TRAVEL: i32 = 20;
const TRIGGER_REST_PAD: i32 = 1;
const TRIGGER_FULL_MARGIN: i32 = 1;
const TRIGGER_MIN_SPAN: i32 = 15;
const TRIGGER_STORED_REST_MAX: i32 = 40;
const NEARLY_FULL_TRIGGER: i32 = 99;
const STICK_POINT_CAP: usize = 256;
const STAMP_CAP: usize = 256;
const INTERVAL_CAP: usize = 64;
const RECENT_CAP: usize = 32;
const MEDIAN_CAP: usize = 16;
const DIAG_IDLE_NS: u64 = 500_000_000;
const DIAG_MIN_GAP_NS: u64 = 25_000_000;
const DIAG_MAX_GAP_NS: u64 = 60_000_000;
const DIAG_WINDOW_NS: u64 = 2_000_000_000;
const SDL_AXIS_MAX: f64 = 32767.0;
const SDL_AXIS_MIN_DIV: f64 = 32768.0;

/// Which calibration group a reset or capture refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Sticks,
    Triggers,
    Gyro,
}

/// Resting stick center in normalized `[-1, 1]` units.
#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StickCenter {
    pub x: f64,
    pub y: f64,
}

impl StickCenter {
    #[must_use]
    pub fn is_zero(self) -> bool {
        self.x == 0.0 && self.y == 0.0
    }

    #[must_use]
    pub fn valid(self) -> bool {
        in_stick_limit(self.x) && in_stick_limit(self.y)
    }

    /// Center as percents of full deflection, with non-finite components as zero.
    #[must_use]
    pub fn percent(self) -> (f64, f64) {
        (
            finite_or_zero(self.x) * 100.0,
            finite_or_zero(self.y) * 100.0,
        )
    }

    #[must_use]
    pub fn magnitude(self) -> f64 {
        finite_or_zero(self.x).hypot(finite_or_zero(self.y))
    }
}

/// Trigger travel window in percent of electrical full scale.
///
/// `max == 0` means the ceiling is 100. Both `(0, 0)` and `(0, 100)` are identity.
#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TriggerRange {
    pub min: i32,
    pub max: i32,
}

impl TriggerRange {
    #[must_use]
    pub fn effective_max(self) -> i32 {
        if self.max == 0 { 100 } else { self.max }
    }

    #[must_use]
    pub fn is_identity(self) -> bool {
        self.min == 0 && (self.max == 0 || self.max == 100)
    }

    #[must_use]
    pub fn valid(self) -> bool {
        (0..=MAX_TRIGGER_REST).contains(&self.min)
            && (self.max == 0 || (MIN_TRIGGER_FULL..=MAX_TRIGGER_FULL).contains(&self.max))
            && self.min < self.effective_max()
    }

    /// `(rest floor, full ceiling)` after applying the zero-max rule.
    #[must_use]
    pub fn span(self) -> (i32, i32) {
        (self.min, self.effective_max())
    }
}

/// Stationary gyro bias in radians per second.
///
/// Axis order matches [`crate::input::Frame::gyro`]: pitch, yaw, roll.
#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GyroBias {
    pub pitch: f64,
    pub yaw: f64,
    pub roll: f64,
}

impl GyroBias {
    #[must_use]
    pub fn is_zero(self) -> bool {
        self.pitch == 0.0 && self.yaw == 0.0 && self.roll == 0.0
    }

    #[must_use]
    pub fn valid(self) -> bool {
        in_gyro_limit(self.pitch) && in_gyro_limit(self.yaw) && in_gyro_limit(self.roll)
    }

    #[must_use]
    pub fn radians(self) -> [f64; 3] {
        [self.pitch, self.yaw, self.roll]
    }

    /// Bias in degrees per second. Non-finite components are reported as zero.
    #[must_use]
    pub fn degrees(self) -> [f64; 3] {
        let scale = 180.0 / std::f64::consts::PI;
        self.radians().map(|v| finite_or_zero(v) * scale)
    }

    #[must_use]
    pub fn magnitude(self) -> f64 {
        let [p, y, r] = self.radians().map(finite_or_zero);
        p.hypot(y).hypot(r)
    }
}

/// Hardware calibration for one controller. The default value does not change frames.
#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Calibration {
    /// Left stick at `[0]`, right stick at `[1]`.
    pub sticks: [StickCenter; 2],
    /// Left trigger at `[0]`, right trigger at `[1]`.
    pub triggers: [TriggerRange; 2],
    pub gyro: GyroBias,
}

impl Calibration {
    #[must_use]
    pub fn valid(&self) -> bool {
        self.sticks.iter().all(|stick| stick.valid())
            && self.triggers.iter().all(|trigger| trigger.valid())
            && self.gyro.valid()
    }

    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.sticks.iter().all(|stick| stick.is_zero())
            && self.triggers.iter().all(|trigger| trigger.is_identity())
            && self.gyro.is_zero()
    }

    /// Clamps every field into the accepted range. The result is always [`Self::valid`].
    #[must_use]
    pub fn sanitized(self) -> Self {
        Self {
            sticks: self.sticks.map(|stick| StickCenter {
                x: clamp_center(stick.x),
                y: clamp_center(stick.y),
            }),
            triggers: self.triggers.map(sanitize_trigger),
            gyro: GyroBias {
                pitch: clamp_bias(self.gyro.pitch),
                yaw: clamp_bias(self.gyro.yaw),
                roll: clamp_bias(self.gyro.roll),
            },
        }
    }

    pub fn reset(&mut self, category: Category) {
        match category {
            Category::Sticks => self.sticks = [StickCenter::default(); 2],
            Category::Triggers => self.triggers = [TriggerRange::default(); 2],
            Category::Gyro => self.gyro = GyroBias::default(),
        }
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// Applies center removal, trigger travel, and gyro bias.
    ///
    /// A default calibration returns `raw` unchanged. Stick endpoints stay at
    /// full scale: a center offset shifts the zero and each side is stretched
    /// so physical full deflection still maps to `±1`.
    #[must_use]
    pub fn apply(&self, raw: &crate::input::Frame) -> crate::input::Frame {
        if self.is_identity() {
            return *raw;
        }
        let mut out = *raw;
        for side in 0..2 {
            let center = self.sticks[side];
            out.axes[side * 2] = recalibrate_stick(raw.axes[side * 2], center.x);
            out.axes[side * 2 + 1] = recalibrate_stick(raw.axes[side * 2 + 1], center.y);
        }
        out.axes[4] = calibrate_trigger(raw.axes[4], self.triggers[0]);
        out.axes[5] = calibrate_trigger(raw.axes[5], self.triggers[1]);
        if raw.gyro_ns != Some(0) && !self.gyro.is_zero() {
            out.gyro = self.corrected_gyro(raw.gyro);
        }
        out
    }

    /// Only suppress a small return-to-center offset after the player lets
    /// go. A finger on the cap (or a click) preserves the entire aim range,
    /// even with a zero deadzone. Calibration itself still sees raw movement.
    #[must_use]
    pub fn for_mapping(&self, raw: &crate::input::Frame) -> crate::input::Frame {
        const REST_RADIUS: u32 = i16::MAX as u32 / 20; // 5% of full travel
        let mut f = self.apply(raw);
        for side in 0..2 {
            let contact = (1 << (6 + side)) | (1 << (26 + side));
            if f.stick_sensors & (1 << side) == 0 || f.buttons & contact != 0 {
                continue;
            }
            let i = 2 * side;
            let x = u32::from(f.axes[i].unsigned_abs());
            let y = u32::from(f.axes[i + 1].unsigned_abs());
            if x * x + y * y <= REST_RADIUS * REST_RADIUS {
                f.axes[i] = 0;
                f.axes[i + 1] = 0;
            }
        }
        f
    }

    /// Writes stick centers that were measured while the stick stayed at rest.
    pub fn adopt_sticks(&mut self, readings: [StickReading; 2]) {
        for (slot, reading) in self.sticks.iter_mut().zip(readings) {
            if reading.usable() {
                *slot = reading.center;
            }
        }
    }

    /// Writes trigger windows that saw a real pull.
    pub fn adopt_triggers(&mut self, readings: [TriggerReading; 2]) {
        for (slot, reading) in self.triggers.iter_mut().zip(readings) {
            if reading.usable() {
                *slot = reading.range;
            }
        }
    }

    /// Writes a stationary gyro bias.
    pub fn adopt_gyro(&mut self, reading: GyroReading) {
        if reading.usable() {
            self.gyro = reading.bias;
        }
    }

    #[must_use]
    pub fn stick(&self, side: usize) -> Option<StickCenter> {
        self.sticks.get(side).copied()
    }

    #[must_use]
    pub fn trigger(&self, side: usize) -> Option<TriggerRange> {
        self.triggers.get(side).copied()
    }

    /// Continuous stick correction in `[-1, 1]`, before integer quantization.
    #[must_use]
    pub fn corrected_stick(&self, side: usize, raw_x: i16, raw_y: i16) -> Option<(f64, f64)> {
        let center = self.sticks.get(side).copied()?;
        Some((stick_unit(raw_x, center.x), stick_unit(raw_y, center.y)))
    }

    /// Trigger correction in `0.0..=1.0` after travel normalization.
    #[must_use]
    pub fn corrected_trigger(&self, side: usize, raw: i16) -> Option<f64> {
        let range = self.triggers.get(side).copied()?;
        let out = calibrate_trigger(raw, range);
        if out <= 0 {
            Some(0.0)
        } else {
            Some(f64::from(out) / SDL_AXIS_MAX)
        }
    }

    /// Gyro with bias removed. A zero bias returns `raw` unchanged.
    #[must_use]
    pub fn corrected_gyro(&self, raw: [f32; 3]) -> [f32; 3] {
        if self.gyro.is_zero() {
            return raw;
        }
        [
            apply_bias(raw[0], self.gyro.pitch),
            apply_bias(raw[1], self.gyro.yaw),
            apply_bias(raw[2], self.gyro.roll),
        ]
    }
}

/// One stick after a resting capture.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct StickReading {
    pub samples: u32,
    pub center: StickCenter,
    pub peak_drift: f64,
    pub peak_jitter: f64,
    /// Suggested stick deadzone percent after applying [`Self::center`].
    pub recommended_deadzone: u8,
    /// Suggested deadzone percent if the center is left at zero.
    pub deadzone_without_center: u8,
    pub moved: bool,
}

impl StickReading {
    #[must_use]
    pub fn usable(self) -> bool {
        self.samples > 0 && !self.moved && self.center.valid()
    }

    #[must_use]
    pub fn center_percent(self) -> (f64, f64) {
        self.center.percent()
    }
}

/// One trigger after a travel capture.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct TriggerReading {
    pub samples: u32,
    /// Highest percent seen before the trigger was pulled.
    pub rest: i32,
    /// Highest percent seen during the capture.
    pub peak: i32,
    pub calibrated: bool,
    pub range: TriggerRange,
}

impl TriggerReading {
    #[must_use]
    pub fn usable(self) -> bool {
        self.calibrated && self.range.valid()
    }
}

/// Live trigger numbers while a capture is running.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct TriggerLive {
    pub samples: u32,
    pub rest_percent: i32,
    pub peak_percent: i32,
    pub pulled: bool,
}

/// Live stick numbers while a capture is running.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct StickLive {
    pub samples: u32,
    pub center_x: f64,
    pub center_y: f64,
    pub peak_drift: f64,
    pub peak_jitter: f64,
}

/// Stationary gyro capture.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct GyroReading {
    pub samples: u32,
    pub bias: GyroBias,
    pub peak_jitter_rad: f64,
    pub recommended_deadzone: u8,
    pub moved: bool,
    pub insufficient: bool,
}

impl GyroReading {
    #[must_use]
    pub fn usable(self) -> bool {
        !self.insufficient && !self.moved && self.bias.valid() && self.samples >= GYRO_MIN_SAMPLES
    }

    #[must_use]
    pub fn bias_degrees(self) -> [f64; 3] {
        self.bias.degrees()
    }
}

/// Live gyro mean while a capture is running.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct GyroLive {
    pub samples: u32,
    pub pitch: f64,
    pub yaw: f64,
    pub roll: f64,
    pub spread: f64,
}

/// Captures stick center, trigger travel, and gyro bias from [`crate::input::Frame`] samples.
///
/// Each category runs only after its `start_*` call. `push` does not allocate.
#[derive(Clone, Default)]
pub struct Sampler {
    sticks_on: bool,
    stick_started_ns: u64,
    stick_window_ns: u64,
    stick_sides: [StickAccum; 2],
    triggers_on: bool,
    trigger_sides: [TriggerAccum; 2],
    gyro_on: bool,
    gyro_started_ns: u64,
    gyro_window_ns: u64,
    gyro: GyroAccum,
}

impl fmt::Debug for Sampler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sampler")
            .field("sticks", &self.sticks_on)
            .field("triggers", &self.triggers_on)
            .field("gyro", &self.gyro_on)
            .field(
                "stick_samples",
                &[self.stick_sides[0].samples, self.stick_sides[1].samples],
            )
            .field(
                "trigger_samples",
                &[self.trigger_sides[0].samples, self.trigger_sides[1].samples],
            )
            .field("gyro_samples", &self.gyro.samples)
            .finish()
    }
}

impl Sampler {
    /// Starts a stick-center capture. A zero `window_ns` uses [`DEFAULT_CAPTURE_NS`].
    pub fn start_sticks(&mut self, now_ns: u64, window_ns: u64) {
        self.sticks_on = true;
        self.stick_started_ns = now_ns;
        self.stick_window_ns = capture_window(window_ns);
        self.stick_sides = std::array::from_fn(|_| StickAccum::default());
    }

    pub fn start_triggers(&mut self) {
        self.triggers_on = true;
        self.trigger_sides = [TriggerAccum::default(); 2];
    }

    /// Starts a stationary gyro capture. A zero `window_ns` uses [`DEFAULT_CAPTURE_NS`].
    pub fn start_gyro(&mut self, now_ns: u64, window_ns: u64) {
        self.gyro_on = true;
        self.gyro_started_ns = now_ns;
        self.gyro_window_ns = capture_window(window_ns);
        self.gyro = GyroAccum::default();
    }

    #[must_use]
    pub fn sticks_active(&self) -> bool {
        self.sticks_on
    }

    #[must_use]
    pub fn triggers_active(&self) -> bool {
        self.triggers_on
    }

    #[must_use]
    pub fn gyro_active(&self) -> bool {
        self.gyro_on
    }

    #[must_use]
    pub fn stick_progress(&self, now_ns: u64) -> f64 {
        progress(
            self.sticks_on,
            self.stick_started_ns,
            self.stick_window_ns,
            now_ns,
        )
    }

    #[must_use]
    pub fn gyro_progress(&self, now_ns: u64) -> f64 {
        progress(
            self.gyro_on,
            self.gyro_started_ns,
            self.gyro_window_ns,
            now_ns,
        )
    }

    #[must_use]
    pub fn sticks_ready(&self, now_ns: u64) -> bool {
        ready(
            self.sticks_on,
            self.stick_started_ns,
            self.stick_window_ns,
            now_ns,
        )
    }

    #[must_use]
    pub fn gyro_ready(&self, now_ns: u64) -> bool {
        ready(
            self.gyro_on,
            self.gyro_started_ns,
            self.gyro_window_ns,
            now_ns,
        )
    }

    /// Records one frame into every capture that is currently running.
    pub fn push(&mut self, frame: &crate::input::Frame) {
        if self.sticks_on {
            for side in 0..2 {
                push_stick_sample(
                    &mut self.stick_sides[side],
                    normalize_axis(frame.axes[side * 2]),
                    normalize_axis(frame.axes[side * 2 + 1]),
                );
            }
        }
        if self.triggers_on {
            for side in 0..2 {
                push_trigger_sample(&mut self.trigger_sides[side], frame.axes[4 + side]);
            }
        }
        if self.gyro_on {
            push_gyro_sample(&mut self.gyro, frame.gyro);
        }
    }

    #[must_use]
    pub fn stick_live(&self, side: usize) -> Option<StickLive> {
        self.stick_sides.get(side).map(stick_live)
    }

    #[must_use]
    pub fn trigger_live(&self, side: usize) -> Option<TriggerLive> {
        self.trigger_sides.get(side).map(|side| TriggerLive {
            samples: side.samples,
            rest_percent: side.rest_max,
            peak_percent: side.peak,
            pulled: side.pulled,
        })
    }

    #[must_use]
    pub fn gyro_live(&self) -> GyroLive {
        gyro_live(&self.gyro)
    }

    /// Stops the stick capture and returns both sides. Samples stay readable until reset.
    #[must_use]
    pub fn finish_sticks(&mut self) -> [StickReading; 2] {
        self.sticks_on = false;
        [
            finish_stick(&self.stick_sides[0]),
            finish_stick(&self.stick_sides[1]),
        ]
    }

    #[must_use]
    pub fn finish_triggers(&mut self) -> [TriggerReading; 2] {
        self.triggers_on = false;
        [
            finish_trigger(&self.trigger_sides[0]),
            finish_trigger(&self.trigger_sides[1]),
        ]
    }

    #[must_use]
    pub fn finish_gyro(&mut self) -> GyroReading {
        self.gyro_on = false;
        finish_gyro(&self.gyro)
    }

    pub fn reset(&mut self, category: Category) {
        match category {
            Category::Sticks => {
                self.sticks_on = false;
                self.stick_started_ns = 0;
                self.stick_window_ns = 0;
                self.stick_sides = std::array::from_fn(|_| StickAccum::default());
            }
            Category::Triggers => {
                self.triggers_on = false;
                self.trigger_sides = [TriggerAccum::default(); 2];
            }
            Category::Gyro => {
                self.gyro_on = false;
                self.gyro_started_ns = 0;
                self.gyro_window_ns = 0;
                self.gyro = GyroAccum::default();
            }
        }
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }
}

/// Rate and gap totals from ordered monotonic timestamps, in nanoseconds.
///
/// A zero timestamp, or one that does not move forward, is ignored. Gaps at or
/// above 500 ms are treated as an idle break rather than a dropped report.
#[derive(Clone)]
pub struct DiagTracker {
    stamps: [u64; STAMP_CAP],
    head: usize,
    count: usize,
    last_ns: u64,
    intervals: [u64; INTERVAL_CAP],
    interval_head: usize,
    interval_count: usize,
    total_reports: u64,
    total_gaps: u64,
    max_gap_ns: u64,
}

impl fmt::Debug for DiagTracker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiagTracker")
            .field("total_reports", &self.total_reports)
            .field("total_gaps", &self.total_gaps)
            .field("max_gap_ns", &self.max_gap_ns)
            .field("stored", &self.count)
            .finish()
    }
}

impl DiagTracker {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Records one ordered timestamp. This does not allocate.
    pub fn push(&mut self, timestamp_ns: u64) {
        if timestamp_ns == 0 || timestamp_ns <= self.last_ns {
            return;
        }
        if self.last_ns != 0 {
            let dt = timestamp_ns - self.last_ns;
            if dt < DIAG_IDLE_NS {
                let threshold = self.gap_threshold_ns();
                self.intervals[self.interval_head] = dt;
                self.interval_head = (self.interval_head + 1) % INTERVAL_CAP;
                if self.interval_count < INTERVAL_CAP {
                    self.interval_count += 1;
                }
                if dt >= threshold {
                    self.total_gaps = self.total_gaps.saturating_add(1);
                    if dt > self.max_gap_ns {
                        self.max_gap_ns = dt;
                    }
                }
            }
        }
        self.stamps[self.head] = timestamp_ns;
        self.head = (self.head + 1) % STAMP_CAP;
        if self.count < STAMP_CAP {
            self.count += 1;
        }
        self.last_ns = timestamp_ns;
        self.total_reports = self.total_reports.saturating_add(1);
    }

    #[must_use]
    pub fn snapshot(&self, now_ns: u64) -> DiagSnapshot {
        let threshold = self.gap_threshold_ns();
        let mut snap = DiagSnapshot {
            total_reports: self.total_reports,
            total_gaps: self.total_gaps,
            max_gap_ns: self.max_gap_ns,
            gap_threshold_ns: threshold,
            ..DiagSnapshot::default()
        };
        if self.last_ns == 0 {
            return snap;
        }
        let now = now_ns.max(self.last_ns);
        snap.last_age_ns = now - self.last_ns;
        snap.streaming = snap.last_age_ns < DIAG_IDLE_NS;
        snap.idle = !snap.streaming;
        let stats = self.window_stats(now, threshold, snap.streaming);
        snap.window_reports = stats.reports;
        snap.window_gaps = stats.gaps;
        snap.avg_interval_ns = stats.avg_ns;
        snap.peak_interval_ns = stats.peak_ns;
        snap.rate_hz = stats.rate_hz;
        self.fill_recent(&mut snap);
        snap
    }

    fn gap_threshold_ns(&self) -> u64 {
        if self.interval_count < 8 {
            return DIAG_MIN_GAP_NS;
        }
        let n = self.interval_count.min(MEDIAN_CAP);
        let mut sample = [0u64; MEDIAN_CAP];
        for (i, slot) in sample.iter_mut().enumerate().take(n) {
            let idx = (self.interval_head + INTERVAL_CAP - 1 - i) % INTERVAL_CAP;
            *slot = self.intervals[idx];
        }
        sample[..n].sort_unstable();
        let median = sample[n / 2];
        if median == 0 {
            DIAG_MIN_GAP_NS
        } else {
            median
                .saturating_mul(3)
                .clamp(DIAG_MIN_GAP_NS, DIAG_MAX_GAP_NS)
        }
    }

    fn fill_recent(&self, snap: &mut DiagSnapshot) {
        let n = self.interval_count.min(RECENT_CAP);
        for (i, slot) in snap.recent_ns.iter_mut().enumerate().take(n) {
            let idx = (self.interval_head + INTERVAL_CAP - n + i) % INTERVAL_CAP;
            *slot = self.intervals[idx];
        }
        snap.recent_count = u8::try_from(n).unwrap_or(0);
    }

    fn window_stats(&self, now_ns: u64, threshold: u64, streaming: bool) -> WindowStats {
        let mut stats = WindowStats::default();
        if self.count == 0 {
            return stats;
        }
        let cutoff = now_ns.saturating_sub(DIAG_WINDOW_NS);
        let mut oldest = 0u64;
        let mut newest = 0u64;
        let mut prev = 0u64;
        let mut active_sum = 0u64;
        let mut active_pairs = 0u32;
        let start = (self.head + STAMP_CAP - self.count) % STAMP_CAP;
        for i in 0..self.count {
            let ts = self.stamps[(start + i) % STAMP_CAP];
            if ts < cutoff {
                continue;
            }
            if oldest == 0 {
                oldest = ts;
            }
            newest = ts;
            stats.reports = stats.reports.saturating_add(1);
            if prev != 0 {
                let dt = ts.saturating_sub(prev);
                if dt < DIAG_IDLE_NS {
                    active_sum = active_sum.saturating_add(dt);
                    active_pairs = active_pairs.saturating_add(1);
                    if dt > stats.peak_ns {
                        stats.peak_ns = dt;
                    }
                    if dt >= threshold {
                        stats.gaps = stats.gaps.saturating_add(1);
                    }
                }
            }
            prev = ts;
        }
        if stats.reports >= 2 && newest >= oldest {
            let mut span = newest - oldest;
            if !streaming {
                span = span.max(now_ns.saturating_sub(oldest));
            }
            if span > 0 {
                let hz = f64::from(stats.reports - 1) / (span as f64 / 1_000_000_000.0);
                if hz.is_finite() && hz >= 0.0 {
                    stats.rate_hz = hz;
                }
            }
        }
        if active_pairs > 0 {
            stats.avg_ns = active_sum / u64::from(active_pairs);
        }
        stats
    }
}

/// One diagnostic reading. [`Self::recent`] is oldest-to-newest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DiagSnapshot {
    pub total_reports: u64,
    pub window_reports: u32,
    pub rate_hz: f64,
    pub avg_interval_ns: u64,
    pub peak_interval_ns: u64,
    pub gap_threshold_ns: u64,
    pub total_gaps: u64,
    pub window_gaps: u32,
    pub max_gap_ns: u64,
    pub last_age_ns: u64,
    pub streaming: bool,
    pub idle: bool,
    pub recent_ns: [u64; RECENT_CAP],
    pub recent_count: u8,
}

impl DiagSnapshot {
    #[must_use]
    pub fn recent(&self) -> &[u64] {
        let n = usize::from(self.recent_count).min(self.recent_ns.len());
        &self.recent_ns[..n]
    }
}

#[derive(Clone)]
struct StickAccum {
    samples: u32,
    sum_x: f64,
    sum_y: f64,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    peak_raw: f64,
    points: [(f64, f64); STICK_POINT_CAP],
    point_count: usize,
    cursor: usize,
}

#[derive(Clone, Copy, Default)]
struct TriggerAccum {
    samples: u32,
    rest_max: i32,
    peak: i32,
    pulled: bool,
}

#[derive(Clone, Copy, Default)]
struct GyroAccum {
    samples: u32,
    sum_pitch: f64,
    sum_yaw: f64,
    sum_roll: f64,
    min_pitch: f64,
    max_pitch: f64,
    min_yaw: f64,
    max_yaw: f64,
    min_roll: f64,
    max_roll: f64,
}

#[derive(Clone, Copy, Default)]
struct WindowStats {
    reports: u32,
    gaps: u32,
    avg_ns: u64,
    peak_ns: u64,
    rate_hz: f64,
}

impl Default for StickAccum {
    fn default() -> Self {
        Self {
            samples: 0,
            sum_x: 0.0,
            sum_y: 0.0,
            min_x: 0.0,
            max_x: 0.0,
            min_y: 0.0,
            max_y: 0.0,
            peak_raw: 0.0,
            points: [(0.0, 0.0); STICK_POINT_CAP],
            point_count: 0,
            cursor: 0,
        }
    }
}

impl Default for DiagTracker {
    fn default() -> Self {
        Self {
            stamps: [0; STAMP_CAP],
            head: 0,
            count: 0,
            last_ns: 0,
            intervals: [0; INTERVAL_CAP],
            interval_head: 0,
            interval_count: 0,
            total_reports: 0,
            total_gaps: 0,
            max_gap_ns: 0,
        }
    }
}

fn finite_or_zero(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

fn in_stick_limit(v: f64) -> bool {
    v.is_finite() && v.abs() <= MAX_STICK_CENTER
}

fn in_gyro_limit(v: f64) -> bool {
    v.is_finite() && v.abs() <= MAX_GYRO_BIAS
}

fn clamp_center(v: f64) -> f64 {
    if !v.is_finite() || v == 0.0 {
        0.0
    } else {
        v.clamp(-MAX_STICK_CENTER, MAX_STICK_CENTER)
    }
}

fn clamp_bias(v: f64) -> f64 {
    if !v.is_finite() || v == 0.0 {
        0.0
    } else {
        v.clamp(-MAX_GYRO_BIAS, MAX_GYRO_BIAS)
    }
}

fn sanitize_trigger(range: TriggerRange) -> TriggerRange {
    let min = range.min.clamp(0, MAX_TRIGGER_REST);
    let max = if range.max == 0 {
        0
    } else {
        range.max.clamp(MIN_TRIGGER_FULL, MAX_TRIGGER_FULL)
    };
    let cleaned = TriggerRange { min, max };
    if cleaned.valid() {
        cleaned
    } else {
        TriggerRange::default()
    }
}

fn round4(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let rounded = (v * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

fn capture_window(window_ns: u64) -> u64 {
    if window_ns == 0 {
        DEFAULT_CAPTURE_NS
    } else {
        window_ns
    }
}

fn progress(active: bool, started_ns: u64, window_ns: u64, now_ns: u64) -> f64 {
    if !active || window_ns == 0 {
        return 0.0;
    }
    let elapsed = now_ns.saturating_sub(started_ns);
    (elapsed as f64 / window_ns as f64).clamp(0.0, 1.0)
}

fn ready(active: bool, started_ns: u64, window_ns: u64, now_ns: u64) -> bool {
    active && window_ns > 0 && now_ns.saturating_sub(started_ns) >= window_ns
}

#[inline]
fn normalize_axis(raw: i16) -> f64 {
    if raw < 0 {
        f64::from(raw) / SDL_AXIS_MIN_DIV
    } else {
        f64::from(raw) / SDL_AXIS_MAX
    }
}

fn stick_unit(raw: i16, center: f64) -> f64 {
    let center = clamp_center(center);
    let v = normalize_axis(raw);
    if center == 0.0 {
        return v;
    }
    let delta = v - center;
    if delta >= 0.0 {
        (delta / (1.0 - center)).min(1.0)
    } else {
        (delta / (1.0 + center)).max(-1.0)
    }
}

fn quantize_unit(v: f64) -> i16 {
    if !v.is_finite() {
        return 0;
    }
    if v >= 0.0 {
        let n = (v.min(1.0) * SDL_AXIS_MAX).round();
        if n >= SDL_AXIS_MAX {
            32767
        } else if n <= 0.0 {
            0
        } else {
            n as i16
        }
    } else {
        let n = (v.max(-1.0) * SDL_AXIS_MIN_DIV).round();
        if n <= -SDL_AXIS_MIN_DIV {
            i16::MIN
        } else if n >= 0.0 {
            0
        } else {
            n as i16
        }
    }
}

fn recalibrate_stick(raw: i16, center: f64) -> i16 {
    if clamp_center(center) == 0.0 {
        return raw;
    }
    quantize_unit(stick_unit(raw, center))
}

fn trigger_limits(range: TriggerRange) -> Option<(i64, i64)> {
    let min_pct = range.min.clamp(0, MAX_TRIGGER_REST);
    let max_pct = if range.max == 0 {
        MAX_TRIGGER_FULL
    } else {
        range.max.clamp(MIN_TRIGGER_FULL, MAX_TRIGGER_FULL)
    };
    if (min_pct == 0 && max_pct == MAX_TRIGGER_FULL) || max_pct <= min_pct {
        return None;
    }
    let lo = i64::from(min_pct) * 32767 / 100;
    let hi = if max_pct < 100 {
        i64::from(max_pct) * 32767 / 100
    } else {
        32767
    };
    if hi <= lo { None } else { Some((lo, hi)) }
}

fn calibrate_trigger(raw: i16, range: TriggerRange) -> i16 {
    let Some((lo, hi)) = trigger_limits(range) else {
        return raw;
    };
    if raw <= 0 {
        return 0;
    }
    let raw = i64::from(raw);
    if raw <= lo {
        return 0;
    }
    if raw >= hi {
        return 32767;
    }
    let scaled = (raw - lo) * 32767 / (hi - lo);
    i16::try_from(scaled).unwrap_or(0)
}

fn apply_bias(raw: f32, bias: f64) -> f32 {
    if !raw.is_finite() {
        return 0.0;
    }
    let bias = clamp_bias(bias);
    if bias == 0.0 {
        return raw;
    }
    let out = (f64::from(raw) - bias) as f32;
    if out.is_finite() { out } else { 0.0 }
}

fn trigger_percent(raw: i16) -> i32 {
    if raw <= 0 {
        return 0;
    }
    let num = i32::from(raw) * 100 + (32767 / 2);
    (num / 32767).min(100)
}

fn recommended_stick_deadzone(peak: f64) -> u8 {
    if !peak.is_finite() || peak < 0.005 {
        return 0;
    }
    let score = (peak * 100.0).ceil() + 3.0;
    if !score.is_finite() {
        return MAX_STICK_DEADZONE;
    }
    score.clamp(2.0, f64::from(MAX_STICK_DEADZONE)) as u8
}

fn recommended_gyro_deadzone(jitter: f64) -> u8 {
    if !jitter.is_finite() || jitter <= 0.0 {
        return 2;
    }
    let score = ((jitter / GYRO_FULL_SCALE) * 100.0).ceil() + 2.0;
    if !score.is_finite() {
        return MAX_GYRO_DEADZONE;
    }
    score.clamp(2.0, f64::from(MAX_GYRO_DEADZONE)) as u8
}

fn push_stick_sample(side: &mut StickAccum, x: f64, y: f64) {
    if side.samples == u32::MAX || !x.is_finite() || !y.is_finite() {
        return;
    }
    if side.samples == 0 {
        side.min_x = x;
        side.max_x = x;
        side.min_y = y;
        side.max_y = y;
    } else {
        side.min_x = side.min_x.min(x);
        side.max_x = side.max_x.max(x);
        side.min_y = side.min_y.min(y);
        side.max_y = side.max_y.max(y);
    }
    side.sum_x += x;
    side.sum_y += y;
    side.samples += 1;
    let radial = x.hypot(y);
    if radial > side.peak_raw {
        side.peak_raw = radial;
    }
    if side.point_count < STICK_POINT_CAP {
        side.points[side.point_count] = (x, y);
        side.point_count += 1;
    } else {
        side.points[side.cursor] = (x, y);
        side.cursor += 1;
        if side.cursor == STICK_POINT_CAP {
            side.cursor = 0;
        }
    }
}

fn stick_peak_jitter(side: &StickAccum, mean_x: f64, mean_y: f64) -> f64 {
    if side.point_count == 0 {
        return (side.max_x - side.min_x).hypot(side.max_y - side.min_y) / 2.0;
    }
    let mut peak = 0.0f64;
    for &(x, y) in &side.points[..side.point_count] {
        peak = peak.max((x - mean_x).hypot(y - mean_y));
    }
    if peak.is_finite() { peak } else { 0.0 }
}

fn stick_live(side: &StickAccum) -> StickLive {
    if side.samples == 0 {
        return StickLive::default();
    }
    let n = f64::from(side.samples);
    let mean_x = side.sum_x / n;
    let mean_y = side.sum_y / n;
    StickLive {
        samples: side.samples,
        center_x: mean_x,
        center_y: mean_y,
        peak_drift: side.peak_raw,
        peak_jitter: stick_peak_jitter(side, mean_x, mean_y),
    }
}

fn finish_stick(side: &StickAccum) -> StickReading {
    if side.samples == 0 {
        return StickReading::default();
    }
    let n = f64::from(side.samples);
    let mean_x = side.sum_x / n;
    let mean_y = side.sum_y / n;
    if !mean_x.is_finite() || !mean_y.is_finite() {
        return StickReading {
            samples: side.samples,
            moved: true,
            ..StickReading::default()
        };
    }
    let peak_jitter = stick_peak_jitter(side, mean_x, mean_y);
    let center_mag = mean_x.hypot(mean_y);
    let moved = peak_jitter > MAX_STICK_JITTER || center_mag > MAX_STICK_CENTER;
    let center = if !moved && center_mag >= STICK_CENTER_EPSILON {
        StickCenter {
            x: round4(mean_x),
            y: round4(mean_y),
        }
    } else {
        StickCenter::default()
    };
    let from_jitter = recommended_stick_deadzone(peak_jitter);
    let from_raw = recommended_stick_deadzone(side.peak_raw);
    let recommended = if center.is_zero() {
        from_raw
    } else {
        from_jitter.max(MIN_CENTERED_DEADZONE)
    };
    StickReading {
        samples: side.samples,
        center,
        peak_drift: side.peak_raw,
        peak_jitter,
        recommended_deadzone: recommended,
        deadzone_without_center: from_raw,
        moved,
    }
}

fn push_trigger_sample(side: &mut TriggerAccum, raw: i16) {
    if side.samples == u32::MAX {
        return;
    }
    let pct = trigger_percent(raw);
    side.samples += 1;
    if pct <= TRIGGER_REST_LIMIT && !side.pulled {
        side.rest_max = side.rest_max.max(pct);
    }
    if pct >= TRIGGER_PULL_AT {
        side.pulled = true;
    }
    side.peak = side.peak.max(pct);
}

fn finish_trigger(side: &TriggerAccum) -> TriggerReading {
    let mut reading = TriggerReading {
        samples: side.samples,
        rest: side.rest_max,
        peak: side.peak,
        calibrated: false,
        range: TriggerRange::default(),
    };
    if side.samples == 0 || !side.pulled || side.peak < side.rest_max + TRIGGER_MIN_TRAVEL {
        return reading;
    }
    let min_pct = if side.rest_max > 0 {
        (side.rest_max + TRIGGER_REST_PAD).min(TRIGGER_STORED_REST_MAX)
    } else {
        0
    };
    let max_pct = if side.peak < NEARLY_FULL_TRIGGER {
        (min_pct + TRIGGER_MIN_SPAN).max((side.peak - TRIGGER_FULL_MARGIN).min(MAX_TRIGGER_FULL))
    } else {
        MAX_TRIGGER_FULL
    };
    reading.calibrated = true;
    reading.range = TriggerRange {
        min: min_pct,
        max: max_pct,
    };
    reading
}

fn push_gyro_sample(gyro: &mut GyroAccum, raw: [f32; 3]) {
    if gyro.samples == u32::MAX {
        return;
    }
    let pitch = f64::from(raw[0]);
    let yaw = f64::from(raw[1]);
    let roll = f64::from(raw[2]);
    if !pitch.is_finite() || !yaw.is_finite() || !roll.is_finite() {
        return;
    }
    if gyro.samples == 0 {
        gyro.min_pitch = pitch;
        gyro.max_pitch = pitch;
        gyro.min_yaw = yaw;
        gyro.max_yaw = yaw;
        gyro.min_roll = roll;
        gyro.max_roll = roll;
    } else {
        gyro.min_pitch = gyro.min_pitch.min(pitch);
        gyro.max_pitch = gyro.max_pitch.max(pitch);
        gyro.min_yaw = gyro.min_yaw.min(yaw);
        gyro.max_yaw = gyro.max_yaw.max(yaw);
        gyro.min_roll = gyro.min_roll.min(roll);
        gyro.max_roll = gyro.max_roll.max(roll);
    }
    gyro.sum_pitch += pitch;
    gyro.sum_yaw += yaw;
    gyro.sum_roll += roll;
    gyro.samples += 1;
}

fn gyro_live(gyro: &GyroAccum) -> GyroLive {
    if gyro.samples == 0 {
        return GyroLive::default();
    }
    let n = f64::from(gyro.samples);
    GyroLive {
        samples: gyro.samples,
        pitch: gyro.sum_pitch / n,
        yaw: gyro.sum_yaw / n,
        roll: gyro.sum_roll / n,
        spread: gyro_spread(gyro),
    }
}

fn gyro_spread(gyro: &GyroAccum) -> f64 {
    (gyro.max_pitch - gyro.min_pitch)
        .max(gyro.max_yaw - gyro.min_yaw)
        .max(gyro.max_roll - gyro.min_roll)
}

fn finish_gyro(gyro: &GyroAccum) -> GyroReading {
    if gyro.samples < GYRO_MIN_SAMPLES {
        return GyroReading {
            samples: gyro.samples,
            insufficient: true,
            ..GyroReading::default()
        };
    }
    let n = f64::from(gyro.samples);
    let pitch = gyro.sum_pitch / n;
    let yaw = gyro.sum_yaw / n;
    let roll = gyro.sum_roll / n;
    let spread = gyro_spread(gyro);
    if !pitch.is_finite() || !yaw.is_finite() || !roll.is_finite() {
        return GyroReading {
            samples: gyro.samples,
            moved: true,
            ..GyroReading::default()
        };
    }
    let magnitude = pitch.hypot(yaw).hypot(roll);
    if spread > MAX_GYRO_SPREAD || magnitude > MAX_GYRO_REST {
        return GyroReading {
            samples: gyro.samples,
            peak_jitter_rad: spread / 2.0,
            moved: true,
            ..GyroReading::default()
        };
    }
    let pitch_dev = (gyro.max_pitch - pitch)
        .abs()
        .max((gyro.min_pitch - pitch).abs());
    let yaw_dev = (gyro.max_yaw - yaw).abs().max((gyro.min_yaw - yaw).abs());
    let jitter = pitch_dev.hypot(yaw_dev);
    GyroReading {
        samples: gyro.samples,
        bias: GyroBias {
            pitch: round4(pitch),
            yaw: round4(yaw),
            roll: round4(roll),
        },
        peak_jitter_rad: jitter,
        recommended_deadzone: recommended_gyro_deadzone(jitter),
        moved: false,
        insufficient: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(axes: [i16; 6], gyro: [f32; 3]) -> crate::input::Frame {
        crate::input::Frame {
            axes,
            gyro,
            ..crate::input::Frame::default()
        }
    }

    fn raw_for_percent(target: i32) -> i16 {
        (0i32..=32767)
            .find(|&raw| trigger_percent(raw as i16) >= target)
            .unwrap_or(32767) as i16
    }

    #[test]
    fn resting_sticks_are_quiet_only_when_untouched_and_near_the_measured_center() {
        let mut cal = Calibration::default();
        let mut raw = frame([984, -655, 655, -655, 987, 6521], [0.2, -0.4, 0.1]);
        // Virtual controllers, simulated frames and older SDL libraries have
        // no contact information. Zero deadzone must still mean passthrough.
        assert_eq!(cal.for_mapping(&raw), raw);
        raw.stick_sensors = 1;
        assert_eq!(cal.for_mapping(&raw).axes, [0, 0, 655, -655, 987, 6521]);
        raw.stick_sensors = 3;
        let resting = cal.for_mapping(&raw);
        assert_eq!(resting.axes, [0, 0, 0, 0, 987, 6521]);
        assert_eq!(resting.gyro, raw.gyro);
        assert_eq!(cal.apply(&raw), raw, "diagnostics keep the real readings");
        for contact in [1 << 26, 1 << 6] {
            raw.buttons = contact;
            assert_eq!(cal.for_mapping(&raw).axes[..4], [984, -655, 0, 0]);
        }
        raw.buttons = 1 << 27;
        assert_eq!(cal.for_mapping(&raw).axes[..4], [0, 0, 655, -655]);
        raw.buttons = 0;
        raw.axes = [1638, 0, 1639, 0, 0, 0];
        assert_eq!(cal.for_mapping(&raw).axes[..4], [0, 0, 1639, 0]);
        raw.axes = [1200, -1200, i16::MIN, i16::MIN, 0, 0];
        assert_eq!(cal.for_mapping(&raw), raw);
        cal.sticks[0].x = 0.1;
        raw.axes[..4].copy_from_slice(&[3650, 29, 0, 0]);
        assert_eq!(cal.for_mapping(&raw).axes[..4], [0; 4]);
    }

    #[test]
    fn default_calibration_is_identity_and_valid() {
        let cal = Calibration::default();
        assert!(cal.valid());
        assert!(cal.is_identity());
        let mut raw = frame([1, -2, 3, -4, -5, 6], [f32::NAN, 0.25, f32::INFINITY]);
        raw.buttons = (1 << 26) | (1 << 3);
        raw.battery = 42;
        raw.pads = [Some((0.25, 0.75)), None];
        let out = cal.apply(&raw);
        assert_eq!(out.buttons, raw.buttons);
        assert_eq!(out.axes, raw.axes);
        assert_eq!(out.battery, raw.battery);
        assert_eq!(out.pads, raw.pads);
        assert!(out.gyro[0].is_nan());
        assert_eq!(out.gyro[1], 0.25);
        assert!(out.gyro[2].is_infinite());

        let mut explicit = cal;
        explicit.triggers[1].max = 100;
        assert!(explicit.is_identity());
        assert_eq!(explicit.apply(&raw).axes[5], raw.axes[5]);
    }

    #[test]
    fn stick_center_keeps_endpoints_and_zeroes_the_rest_point() {
        let mut cal = Calibration::default();
        let rest = 5000i16;
        cal.sticks[0].x = normalize_axis(rest);
        cal.sticks[0].y = 0.25;
        assert!(cal.valid());

        let (x, _) = cal.corrected_stick(0, rest, 0).unwrap();
        assert_eq!(x, 0.0);
        let y_at_center = stick_unit(quantize_unit(0.25), 0.25);
        assert!(y_at_center.abs() < 1.0 / 32767.0);
        assert_eq!(cal.corrected_stick(0, 32767, 0).unwrap().0, 1.0);
        assert_eq!(cal.corrected_stick(0, -32768, 0).unwrap().0, -1.0);

        let mut raw = frame([rest, 1, 7, -8, 9, 10], [0.0, 0.0, 0.0]);
        raw.buttons = 99;
        raw.battery = 3;
        raw.pads = [None, Some((0.5, 0.5))];
        let out = cal.apply(&raw);
        assert_eq!(out.axes[0], 0);
        assert_eq!(out.axes[2], 7);
        assert_eq!(out.axes[3], -8);
        assert_eq!(out.axes[4], 9);
        assert_eq!(out.buttons, 99);
        assert_eq!(out.pads, raw.pads);
        assert_eq!(out.axes[0], quantize_unit(x));

        let half = 0.5 * (normalize_axis(rest) + 1.0);
        let half_raw = quantize_unit(half);
        let corrected = cal.corrected_stick(0, half_raw, 0).unwrap().0;
        assert!((corrected - 0.5).abs() < 2.0 / 32767.0);

        cal.sticks[0].x = 0.0;
        assert_eq!(
            cal.apply(&frame([1, -32768, 0, 0, 0, 0], [0.0; 3])).axes[0],
            1
        );
        assert_eq!(
            cal.apply(&frame([0, -32768, 32767, 0, 0, 0], [0.0; 3]))
                .axes[1],
            -32768
        );
    }

    #[test]
    fn trigger_travel_normalizes_and_keeps_identity_raw() {
        let mut cal = Calibration::default();
        cal.triggers[0] = TriggerRange { min: 10, max: 90 };
        assert!(cal.valid());
        assert_eq!(calibrate_trigger(3276, cal.triggers[0]), 0);
        assert_eq!(calibrate_trigger(3275, cal.triggers[0]), 0);
        assert_eq!(calibrate_trigger(29490, cal.triggers[0]), 32767);
        assert_eq!(calibrate_trigger(29491, cal.triggers[0]), 32767);
        assert_eq!(calibrate_trigger(16383, cal.triggers[0]), 16383);
        assert_eq!(calibrate_trigger(-1, cal.triggers[0]), 0);
        assert!((cal.corrected_trigger(0, 29490).unwrap() - 1.0).abs() < 1e-12);

        cal.triggers[1] = TriggerRange { min: 0, max: 0 };
        let raw = frame([0, 0, 0, 0, 0, 2222], [0.0; 3]);
        assert_eq!(cal.apply(&raw).axes[5], 2222);
        cal.triggers[1].max = 100;
        assert_eq!(cal.apply(&raw).axes[5], 2222);

        let mut broken = Calibration::default();
        broken.triggers[0] = TriggerRange { min: 40, max: 30 };
        assert!(!broken.valid());
        assert_eq!(
            broken.apply(&frame([0, 0, 0, 0, 1234, 0], [0.0; 3])).axes[4],
            1234
        );
    }

    #[test]
    fn gyro_bias_subtracts_in_frame_order_and_sanitizes_non_finite() {
        let mut cal = Calibration::default();
        cal.gyro.pitch = 0.25;
        let raw = frame([0; 6], [0.5, -0.125, 1.0]);
        let out = cal.corrected_gyro(raw.gyro);
        assert_eq!(out[0], 0.25);
        assert_eq!(out[1], -0.125);
        assert_eq!(out[2], 1.0);
        assert_eq!(cal.apply(&raw).gyro, out);
        assert_eq!(cal.apply(&raw).axes, raw.axes);

        let dirty = cal.corrected_gyro([f32::NAN, 1.0, f32::INFINITY]);
        assert_eq!(dirty[0], 0.0);
        assert_eq!(dirty[1], 1.0);
        assert_eq!(dirty[2], 0.0);

        cal.gyro.pitch = f64::NAN;
        assert!(!cal.valid());
        assert_eq!(cal.corrected_gyro([0.5, 0.0, 0.0])[0], 0.5);
    }

    #[test]
    fn invalid_numbers_sanitize_without_changing_apply() {
        let mut cal = Calibration::default();
        cal.sticks[0].x = 0.9;
        cal.sticks[1].y = f64::NEG_INFINITY;
        cal.triggers[0] = TriggerRange { min: 5, max: 19 };
        cal.triggers[1] = TriggerRange {
            min: i32::MIN,
            max: i32::MAX,
        };
        cal.gyro.roll = 9.0;
        cal.gyro.pitch = f64::NAN;
        assert!(!cal.valid());
        let clean = cal.sanitized();
        assert!(clean.valid());
        assert_eq!(clean.sticks[0].x, MAX_STICK_CENTER);
        assert_eq!(clean.sticks[1].y, 0.0);
        assert_eq!(clean.triggers[0], TriggerRange { min: 5, max: 20 });
        assert!(clean.triggers[1].is_identity());
        assert_eq!(clean.gyro.roll, MAX_GYRO_BIAS);
        assert_eq!(clean.gyro.pitch, 0.0);

        let raw = frame([11468, -32768, 32767, 1, 4000, 50], [0.5, f32::NAN, 1.0]);
        let from_raw = cal.apply(&raw);
        let from_clean = clean.apply(&raw);
        assert_eq!(from_raw.axes, from_clean.axes);
        assert_eq!(from_raw.gyro, from_clean.gyro);
        assert!(from_clean.gyro[0].is_finite());
        assert_eq!(from_clean.gyro[1], 0.0);
    }

    #[test]
    fn serde_defaults_roundtrip_and_reject_unknown_fields() {
        let cal: Calibration = serde_json::from_str("{}").unwrap();
        assert!(cal.is_identity());
        assert!(cal.valid());

        let text = r#"{"gyro":{"yaw":0.25},"sticks":[{"x":0.1,"y":-0.2},{"x":0.0,"y":0.0}]}"#;
        let cal: Calibration = serde_json::from_str(text).unwrap();
        assert_eq!(cal.gyro.yaw, 0.25);
        assert_eq!(cal.gyro.pitch, 0.0);
        assert_eq!(cal.sticks[0].x, 0.1);
        assert!(cal.triggers[0].is_identity());
        assert!(cal.valid());
        let back: Calibration =
            serde_json::from_str(&serde_json::to_string(&cal).unwrap()).unwrap();
        assert_eq!(back, cal);

        assert!(serde_json::from_str::<Calibration>(r#"{"player":1}"#).is_err());
        assert!(
            serde_json::from_str::<Calibration>(
                r#"{"sticks":[{"x":0.0,"y":0.0,"z":1.0},{"x":0.0,"y":0.0}]}"#
            )
            .is_err()
        );
        let mut dirty = Calibration::default();
        dirty.gyro.yaw = f64::INFINITY;
        let dumped = serde_json::to_string(&dirty).unwrap();
        assert!(dumped.contains("null"));
        assert!(serde_json::from_str::<Calibration>(&dumped).is_err());
        let clean = dirty.sanitized();
        assert_eq!(clean.gyro.yaw, 0.0);
        let loaded: Calibration =
            serde_json::from_str(&serde_json::to_string(&clean).unwrap()).unwrap();
        assert_eq!(loaded, clean);
    }

    #[test]
    fn reset_clears_one_category() {
        let mut cal = Calibration::default();
        cal.sticks[0].x = 0.2;
        cal.triggers[1].min = 4;
        cal.gyro.yaw = -0.5;
        cal.reset(Category::Sticks);
        assert!(cal.sticks[0].is_zero());
        assert_eq!(cal.triggers[1].min, 4);
        assert_eq!(cal.gyro.yaw, -0.5);
        cal.reset(Category::Triggers);
        assert!(cal.triggers[1].is_identity());
        assert_eq!(cal.gyro.yaw, -0.5);
        cal.reset_all();
        assert!(cal.is_identity());
        assert_eq!(cal.stick(0).unwrap().percent(), (0.0, 0.0));
        assert!(cal.stick(2).is_none());
        assert_eq!(cal.trigger(1).unwrap().span(), (0, 100));
    }

    #[test]
    fn stick_sampler_reports_center_jitter_and_deadzone() {
        assert_eq!(recommended_stick_deadzone(0.0), 0);
        assert_eq!(recommended_stick_deadzone(0.00390625), 0);
        assert_eq!(recommended_stick_deadzone(0.03125), 7);
        assert_eq!(recommended_stick_deadzone(0.5), MAX_STICK_DEADZONE);

        let mut sampler = Sampler::default();
        let rest = frame([2000, -1500, 0, 0, 0, 0], [0.0; 3]);
        sampler.push(&rest);
        assert_eq!(sampler.finish_sticks()[0].samples, 0);

        sampler.start_sticks(1_000, 1_000);
        assert!(!sampler.sticks_ready(1_999));
        assert!(sampler.sticks_ready(2_000));
        assert!((sampler.stick_progress(1_500) - 0.5).abs() < 1e-9);
        for _ in 0..12 {
            sampler.push(&rest);
        }
        let live = sampler.stick_live(0).unwrap();
        let [left, right] = sampler.finish_sticks();
        assert!(!sampler.sticks_active());
        assert_eq!(left.samples, 12);
        assert!(!left.moved);
        assert!(left.usable());
        assert_eq!(left.center.x, round4(normalize_axis(2000)));
        assert_eq!(left.center.y, round4(normalize_axis(-1500)));
        assert_eq!(left.recommended_deadzone, MIN_CENTERED_DEADZONE);
        assert!(left.deadzone_without_center > left.recommended_deadzone);
        assert!((left.peak_jitter - live.peak_jitter).abs() < 1e-12);
        assert!(right.usable());
        assert!(right.center.is_zero());
        assert_eq!(right.recommended_deadzone, 0);

        sampler.start_sticks(0, 0);
        assert!(sampler.sticks_ready(DEFAULT_CAPTURE_NS));
        sampler.push(&frame([32767, 0, 0, 0, 0, 0], [0.0; 3]));
        let [moved, _] = sampler.finish_sticks();
        assert!(moved.moved);
        assert!(!moved.usable());
        assert!(moved.center.is_zero());

        let mut cal = Calibration::default();
        cal.sticks[0].x = 0.2;
        cal.adopt_sticks([moved, right]);
        assert_eq!(cal.sticks[0].x, 0.2);
        assert!(cal.sticks[1].is_zero());
        cal.adopt_sticks([left, right]);
        assert_eq!(cal.sticks[0].x, left.center.x);
    }

    #[test]
    fn stick_jitter_uses_the_most_recent_bounded_samples() {
        let mut sampler = Sampler::default();
        sampler.start_sticks(0, 10);
        for _ in 0..STICK_POINT_CAP {
            sampler.push(&frame([0; 6], [0.0; 3]));
        }
        sampler.push(&frame([6553, 0, 0, 0, 0, 0], [0.0; 3]));
        let [left, _] = sampler.finish_sticks();
        assert_eq!(left.samples, STICK_POINT_CAP as u32 + 1);
        assert!(left.peak_jitter > 0.15);
        assert!(!left.moved);
        assert!(left.center.is_zero());
    }

    #[test]
    fn trigger_sampler_records_rest_floor_and_full_pull() {
        let mut sampler = Sampler::default();
        sampler.start_triggers();
        let rest = raw_for_percent(5);
        let pull = raw_for_percent(80);
        assert_eq!(trigger_percent(rest), 5);
        assert!(trigger_percent(pull) >= 80);
        sampler.push(&frame([0, 0, 0, 0, rest, 0], [0.0; 3]));
        sampler.push(&frame([0, 0, 0, 0, pull, 0], [0.0; 3]));
        let live = sampler.trigger_live(0).unwrap();
        assert!(live.pulled);
        assert_eq!(live.rest_percent, 5);
        let [left, right] = sampler.finish_triggers();
        assert!(left.calibrated);
        assert_eq!(left.rest, 5);
        assert!(left.peak >= 80);
        assert_eq!(left.range.min, 6);
        assert_eq!(left.range.max, left.peak - 1);
        assert!(left.usable());
        assert!(!right.calibrated);
        assert_eq!(right.rest, 0);

        sampler.start_triggers();
        sampler.push(&frame([0, 0, 0, 0, 0, 32767], [0.0; 3]));
        let right = sampler.finish_triggers()[1];
        assert!(right.calibrated);
        assert_eq!(right.range, TriggerRange { min: 0, max: 100 });
        assert!(right.range.is_identity());

        let mut cal = Calibration::default();
        cal.adopt_triggers([left, TriggerReading::default()]);
        assert_eq!(cal.triggers[0], left.range);
        assert!(cal.triggers[1].is_identity());
    }

    #[test]
    fn gyro_sampler_keeps_stationary_bias_and_rejects_movement() {
        assert_eq!(recommended_gyro_deadzone(0.0), 2);
        assert_eq!(recommended_gyro_deadzone(0.125), 6);
        assert_eq!(recommended_gyro_deadzone(7.0), MAX_GYRO_DEADZONE);

        let mut sampler = Sampler::default();
        sampler.start_gyro(0, 5);
        for _ in 0..3 {
            sampler.push(&frame([0; 6], [f32::NAN, 0.0, 0.0]));
        }
        assert!(sampler.finish_gyro().insufficient);

        sampler.start_gyro(10, 0);
        assert!(sampler.gyro_ready(10 + DEFAULT_CAPTURE_NS));
        for _ in 0..(GYRO_MIN_SAMPLES / 2) {
            sampler.push(&frame([0; 6], [0.0, 0.0, 0.0]));
            sampler.push(&frame([0; 6], [0.125, -0.0625, 0.0625]));
        }
        let live = sampler.gyro_live();
        assert_eq!(live.samples, GYRO_MIN_SAMPLES);
        assert!((live.pitch - 0.0625).abs() < 1e-9);
        let reading = sampler.finish_gyro();
        assert!(reading.usable());
        assert_eq!(reading.bias.pitch, 0.0625);
        assert_eq!(reading.bias.yaw, -313.0 / 10_000.0);
        assert_eq!(reading.bias.roll, 313.0 / 10_000.0);
        assert_eq!(reading.recommended_deadzone, 4);
        assert!(!reading.moved);

        sampler.start_gyro(0, 1);
        for _ in 0..GYRO_MIN_SAMPLES {
            sampler.push(&frame([0; 6], [1.25, 0.0, 0.0]));
        }
        let moved = sampler.finish_gyro();
        assert!(moved.moved);
        assert!(!moved.usable());
        assert!(moved.bias.is_zero());

        sampler.start_gyro(0, 1);
        for i in 0..GYRO_MIN_SAMPLES {
            let pitch = if i % 2 == 0 { 0.0 } else { 0.5 };
            sampler.push(&frame([0; 6], [pitch, 0.0, 0.0]));
        }
        let spread = sampler.finish_gyro();
        assert!(spread.moved);
        assert!((spread.peak_jitter_rad - 0.25).abs() < 1e-9);

        let mut cal = Calibration::default();
        cal.gyro.pitch = 1.0;
        cal.adopt_gyro(spread);
        assert_eq!(cal.gyro.pitch, 1.0);
        cal.adopt_gyro(reading);
        assert_eq!(cal.gyro.yaw, -313.0 / 10_000.0);
        let yaw_deg = cal.gyro.yaw * 180.0 / std::f64::consts::PI;
        assert!((cal.gyro.degrees()[1] - yaw_deg).abs() < 1e-9);
    }

    #[test]
    fn exact_gyro_magnitude_limit_is_accepted() {
        let mut sampler = Sampler::default();
        sampler.start_gyro(0, 1);
        for _ in 0..GYRO_MIN_SAMPLES {
            sampler.push(&frame([0; 6], [1.0, 0.0, 0.0]));
        }
        let reading = sampler.finish_gyro();
        assert!(reading.usable());
        assert_eq!(reading.bias.pitch, 1.0);
        assert!(reading.bias.valid());
    }

    #[test]
    fn diag_tracks_ordered_intervals_gaps_and_idle_breaks() {
        let snap = DiagTracker::default().snapshot(123);
        assert_eq!(snap.total_reports, 0);
        assert!(!snap.streaming);
        assert!(!snap.idle);
        assert_eq!(snap.gap_threshold_ns, DIAG_MIN_GAP_NS);

        let mut diag = DiagTracker::default();
        let mut t = 5_000_000_000u64;
        diag.push(0);
        diag.push(t);
        assert_eq!(diag.snapshot(t).total_reports, 1);

        for _ in 0..20 {
            t += 10_000_000;
            diag.push(t);
        }
        let snap = diag.snapshot(t);
        assert_eq!(snap.total_reports, 21);
        assert_eq!(snap.total_gaps, 0);
        assert_eq!(snap.gap_threshold_ns, 30_000_000);
        assert_eq!(snap.avg_interval_ns, 10_000_000);
        assert_eq!(snap.peak_interval_ns, 10_000_000);
        assert!(snap.streaming);
        assert!(!snap.idle);
        assert!((snap.rate_hz - 100.0).abs() < 0.01);
        assert_eq!(snap.recent().len(), 20);
        assert!(snap.recent().iter().all(|dt| *dt == 10_000_000));

        t += 20_000_000;
        diag.push(t);
        assert_eq!(diag.snapshot(t).total_gaps, 0);

        t += 40_000_000;
        diag.push(t);
        let snap = diag.snapshot(t);
        assert_eq!(snap.total_gaps, 1);
        assert_eq!(snap.max_gap_ns, 40_000_000);
        assert_eq!(snap.window_gaps, 1);
        assert_eq!(snap.recent().last().copied(), Some(40_000_000));

        let reports = snap.total_reports;
        t += DIAG_IDLE_NS;
        diag.push(t);
        diag.push(t - 1);
        diag.push(t);
        let snap = diag.snapshot(t);
        assert_eq!(snap.total_gaps, 1);
        assert_eq!(snap.total_reports, reports + 1);
        assert!(snap.streaming);

        let aged = diag.snapshot(t + DIAG_IDLE_NS);
        assert!(!aged.streaming);
        assert!(aged.idle);
        assert_eq!(aged.last_age_ns, DIAG_IDLE_NS);
        assert!(aged.rate_hz < snap.rate_hz);
    }

    #[test]
    fn diag_ring_wraps_and_clamps_the_gap_threshold() {
        let mut diag = DiagTracker::default();
        let mut t = 1_000_000_000u64;
        diag.push(t);
        for i in 0..300 {
            t += if i + 1 == 300 { 12_000_000 } else { 10_000_000 };
            diag.push(t);
        }
        let snap = diag.snapshot(t);
        assert_eq!(snap.total_reports, 301);
        assert!(snap.window_reports <= STAMP_CAP as u32);
        assert!((90.0..110.0).contains(&snap.rate_hz));
        assert_eq!(snap.recent_count, RECENT_CAP as u8);
        assert_eq!(snap.recent().last().copied(), Some(12_000_000));
        assert!(
            snap.recent()[..RECENT_CAP - 1]
                .iter()
                .all(|dt| *dt == 10_000_000)
        );

        let mut slow = DiagTracker::default();
        let mut t = 1_000_000_000u64;
        slow.push(t);
        for _ in 0..20 {
            t += 20_000_000;
            slow.push(t);
        }
        assert_eq!(slow.snapshot(t).gap_threshold_ns, DIAG_MAX_GAP_NS);
        assert_eq!(slow.snapshot(t).total_gaps, 0);
        t += 50_000_000;
        slow.push(t);
        assert_eq!(slow.snapshot(t).total_gaps, 0);
        t += 60_000_000;
        slow.push(t);
        assert_eq!(slow.snapshot(t).total_gaps, 1);

        slow.reset();
        assert_eq!(slow.snapshot(t).total_reports, 0);
    }

    #[test]
    fn sampler_reset_drops_one_category() {
        let mut sampler = Sampler::default();
        sampler.start_sticks(0, 1);
        sampler.start_triggers();
        sampler.start_gyro(0, 1);
        sampler.push(&frame([100, 0, 0, 0, 32767, 0], [0.25, 0.0, 0.0]));
        sampler.reset(Category::Sticks);
        assert_eq!(sampler.stick_live(0).unwrap().samples, 0);
        assert!(sampler.trigger_live(0).unwrap().samples > 0);
        assert!(sampler.gyro_live().samples > 0);
        sampler.reset_all();
        assert_eq!(sampler.gyro_live().samples, 0);
        assert!(!sampler.triggers_active());
    }
}
