//! Independent analog input processing for sticks, triggers, touchpads, and gyro.
//!
//! Transforms raw SDL [`crate::input::Frame`] samples into normalized SDL axes
//! (`[LX, LY, RX, RY, LT, RT]`) and a 64-bit input button mask augmented with
//! synthetic trigger thresholds, pad touches, and directional bits.
//! Zero heap allocations per sample.

use serde::{Deserialize, Serialize};

// --- Input bit indices (0..=47) ---
// 0..=21: physical buttons (a, b, x, y, lb, rb, ls, rs, back, start, guide,
//         up, down, left, right, r4, l4, r5, l5, quick, rpad-click, lpad-click)
const BIT_UP: u64 = 1 << 11;
const BIT_DOWN: u64 = 1 << 12;
const BIT_LEFT: u64 = 1 << 13;
const BIT_RIGHT: u64 = 1 << 14;

const BIT_LT: u64 = 1 << 22;
const BIT_RT: u64 = 1 << 23;
const BIT_LT_SOFT: u64 = 1 << 24;
const BIT_RT_SOFT: u64 = 1 << 25;

// 26..=29: ls-touch, rs-touch, lg-touch, rg-touch (pass-through from Frame.buttons)
const BIT_LPAD_TOUCH: u64 = 1 << 30;
const BIT_RPAD_TOUCH: u64 = 1 << 31;

const BIT_LPAD_UP: u64 = 1 << 32;
const BIT_LPAD_DOWN: u64 = 1 << 33;
const BIT_LPAD_LEFT: u64 = 1 << 34;
const BIT_LPAD_RIGHT: u64 = 1 << 35;

const BIT_RPAD_UP: u64 = 1 << 36;
const BIT_RPAD_DOWN: u64 = 1 << 37;
const BIT_RPAD_LEFT: u64 = 1 << 38;
const BIT_RPAD_RIGHT: u64 = 1 << 39;

const BIT_LS_UP: u64 = 1 << 40;
const BIT_LS_DOWN: u64 = 1 << 41;
const BIT_LS_LEFT: u64 = 1 << 42;
const BIT_LS_RIGHT: u64 = 1 << 43;

const BIT_RS_UP: u64 = 1 << 44;
const BIT_RS_DOWN: u64 = 1 << 45;
const BIT_RS_LEFT: u64 = 1 << 46;
const BIT_RS_RIGHT: u64 = 1 << 47;

const DPAD_BITS: [u64; 4] = [BIT_UP, BIT_DOWN, BIT_LEFT, BIT_RIGHT];
const LPAD_DIR_BITS: [u64; 4] = [BIT_LPAD_UP, BIT_LPAD_DOWN, BIT_LPAD_LEFT, BIT_LPAD_RIGHT];
const RPAD_DIR_BITS: [u64; 4] = [BIT_RPAD_UP, BIT_RPAD_DOWN, BIT_RPAD_LEFT, BIT_RPAD_RIGHT];
const LS_DIR_BITS: [u64; 4] = [BIT_LS_UP, BIT_LS_DOWN, BIT_LS_LEFT, BIT_LS_RIGHT];
const RS_DIR_BITS: [u64; 4] = [BIT_RS_UP, BIT_RS_DOWN, BIT_RS_LEFT, BIT_RS_RIGHT];

const TRIGGER_BITS: [(u64, u64); 2] = [(BIT_LT_SOFT, BIT_LT), (BIT_RT_SOFT, BIT_RT)];

/// Synthetic bits owned and recomputed by [`Analog::apply`] on every sample.
const SYNTHETIC_MASK: u64 = BIT_LT
    | BIT_RT
    | BIT_LT_SOFT
    | BIT_RT_SOFT
    | BIT_LPAD_TOUCH
    | BIT_RPAD_TOUCH
    | BIT_LPAD_UP
    | BIT_LPAD_DOWN
    | BIT_LPAD_LEFT
    | BIT_LPAD_RIGHT
    | BIT_RPAD_UP
    | BIT_RPAD_DOWN
    | BIT_RPAD_LEFT
    | BIT_RPAD_RIGHT
    | BIT_LS_UP
    | BIT_LS_DOWN
    | BIT_LS_LEFT
    | BIT_LS_RIGHT
    | BIT_RS_UP
    | BIT_RS_DOWN
    | BIT_RS_LEFT
    | BIT_RS_RIGHT;

// --- Analog processing constants ---
const MAX_DEADZONE_PCT: u8 = 95;
const MIN_SENSITIVITY_PCT: u16 = 1;
const MAX_SENSITIVITY_PCT: u16 = 300;
const MAX_GYRO_PCT: u16 = 300;
const TRIGGER_HYSTERESIS_PCT: u8 = 3;

/// Resting center deadzone for touchpads (matches 18% pad deadzone).
const PAD_DEADZONE: f32 = 0.18;

/// Angular rate (rad/s) corresponding to 100% stick deflection at 100% gyro sensitivity.
const GYRO_FULL_SCALE_RAD_S: f32 = 3.5;

/// Resting noise deadzone for gyro as a fraction of [`GYRO_FULL_SCALE_RAD_S`] (4% ≈ 0.14 rad/s).
const GYRO_DEADZONE: f32 = 0.04;

/// Analog tuning parameters for sticks, triggers, gyro, and touchpads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    /// Stick radial deadzone percentage (`0..=95`).
    pub deadzone: u8,
    /// Stick sensitivity percentage (`1..=300`).
    pub sensitivity: u16,
    /// Trigger soft-pull threshold percentage (`0` disables soft pull, otherwise `1..full`).
    pub soft: u8,
    /// Trigger full-pull threshold percentage (`1..=100`).
    pub full: u8,
    /// Gyro-to-right-stick sensitivity percentage (`0` = off, `1..=300`).
    pub gyro: u16,
    /// Invert vertical (Y) axis of right-stick output (including gyro and right pad).
    pub invert_y: bool,
    /// When `true`, map left pad directions to D-pad bits and right pad to right stick.
    pub pads: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            deadzone: 0,
            sensitivity: 100,
            soft: 15,
            full: 70,
            gyro: 0,
            invert_y: false,
            pads: false,
        }
    }
}

impl Tuning {
    /// Returns `true` when all tuning fields are within valid bounds.
    pub fn valid(&self) -> bool {
        self.deadzone <= MAX_DEADZONE_PCT
            && (MIN_SENSITIVITY_PCT..=MAX_SENSITIVITY_PCT).contains(&self.sensitivity)
            && (1..=100).contains(&self.full)
            && self.soft < self.full
            && self.gyro <= MAX_GYRO_PCT
    }
}

/// Stateful per-controller analog processor.
///
/// Tracks trigger hysteresis and deep-pull soft-suppression state across samples
/// without heap allocation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Analog {
    full_down: [bool; 2],
    soft_down: [bool; 2],
    deep: [bool; 2],
}

impl Analog {
    /// Applies analog tuning to a raw SDL [`crate::input::Frame`].
    ///
    /// Returns `(buttons, axes)` where:
    /// - `buttons` preserves physical and capacitive bits from `frame.buttons`
    ///   and populates synthetic trigger, pad-touch, and directional bits
    ///   (plus D-pad bits from left pad when `t.pads` is `true`).
    /// - `axes` are normalized SDL axes `[LX, LY, RX, RY, LT, RT]`.
    pub fn apply(&mut self, t: &Tuning, frame: &crate::input::Frame) -> (u64, [i16; 6]) {
        let mut buttons = frame.buttons & !SYNTHETIC_MASK;

        let stick_dz = f32::from(t.deadzone.min(MAX_DEADZONE_PCT)) / 100.0;
        let stick_sens = f32::from(t.sensitivity.min(MAX_SENSITIVITY_PCT)) / 100.0;

        // 1. Sticks (SDL: X+ right, Y+ down)
        let (lx, ly) = shape_radial(
            normalize_stick(frame.axes[0]),
            normalize_stick(frame.axes[1]),
            stick_dz,
            stick_sens,
        );
        let (rs_x, rs_y) = shape_radial(
            normalize_stick(frame.axes[2]),
            normalize_stick(frame.axes[3]),
            stick_dz,
            stick_sens,
        );

        // 2. Touchpads (SDL normalized [0.0, 1.0] -> centered [-1.0, 1.0])
        let mut rpad_x = 0.0f32;
        let mut rpad_y = 0.0f32;

        if let Some((px, py)) = frame.pads[0] {
            buttons |= BIT_LPAD_TOUCH;
            let (dx, dy) = shape_pad(px, py);
            let dirs = directions(dx, dy);
            buttons |= dir_mask(dirs, &LPAD_DIR_BITS);
            if t.pads {
                buttons |= dir_mask(dirs, &DPAD_BITS);
            }
        }

        if let Some((px, py)) = frame.pads[1] {
            buttons |= BIT_RPAD_TOUCH;
            let (dx, dy) = shape_pad(px, py);
            buttons |= dir_mask(directions(dx, dy), &RPAD_DIR_BITS);
            if t.pads {
                rpad_x = dx;
                rpad_y = dy;
            }
        }

        // 3. Gyro -> right stick (SDL gyro rad/s: [pitch, yaw, roll])
        // Yaw (-gyro[1]) -> stick X; Pitch (-gyro[0]) -> stick Y.
        let (gyro_x, gyro_y) = if t.gyro > 0 {
            let gyro_sens = f32::from(t.gyro.min(MAX_GYRO_PCT)) / 100.0;
            let yaw = sanitize_f32(-frame.gyro[1]) / GYRO_FULL_SCALE_RAD_S;
            let pitch = sanitize_f32(-frame.gyro[0]) / GYRO_FULL_SCALE_RAD_S;
            shape_radial(yaw, pitch, GYRO_DEADZONE, gyro_sens)
        } else {
            (0.0, 0.0)
        };

        // Combine right stick + right pad + gyro additively so resting/noisy
        // secondary sources (shaped to 0.0) never override an active source.
        let rx = (rs_x + rpad_x + gyro_x).clamp(-1.0, 1.0);
        let mut ry = (rs_y + rpad_y + gyro_y).clamp(-1.0, 1.0);
        if t.invert_y {
            ry = -ry;
        }

        // Synthetic stick direction bits
        buttons |= dir_mask(directions(lx, ly), &LS_DIR_BITS);
        buttons |= dir_mask(directions(rx, ry), &RS_DIR_BITS);

        // 4. Triggers (SDL [0, 32767]) with hysteresis and deep-pull soft suppression
        let full_pct = t.full.min(100);
        let soft_pct = if t.soft < full_pct { t.soft } else { 0 };
        let mut trig_out = [0i16; 2];

        for side in 0..2 {
            let raw = frame.axes[4 + side].max(0);
            trig_out[side] = raw;

            let high = trigger_crossed(raw, full_pct, self.full_down[side]);
            let low = trigger_crossed(raw, soft_pct, self.soft_down[side] || self.deep[side]);

            if high {
                self.deep[side] = true;
            } else if !low {
                self.deep[side] = false;
            }

            let soft_active = low && !self.deep[side];
            self.full_down[side] = high;
            self.soft_down[side] = soft_active;

            let (soft_bit, full_bit) = TRIGGER_BITS[side];
            if soft_active {
                buttons |= soft_bit;
            }
            if high {
                buttons |= full_bit;
            }
        }

        let axes = [
            to_stick_i16(lx),
            to_stick_i16(ly),
            to_stick_i16(rx),
            to_stick_i16(ry),
            trig_out[0],
            trig_out[1],
        ];

        (buttons, axes)
    }
}

#[inline]
fn sanitize_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
fn normalize_stick(v: i16) -> f32 {
    if v < 0 {
        f32::from(v) / 32768.0
    } else {
        f32::from(v) / 32767.0
    }
}

#[inline]
fn to_stick_i16(v: f32) -> i16 {
    if !v.is_finite() {
        return 0;
    }
    let v = v.clamp(-1.0, 1.0);
    if v < 0.0 {
        (v * 32768.0).round() as i16
    } else {
        (v * 32767.0).round() as i16
    }
}

/// Applies radial deadzone and linear sensitivity scaling, preserving full `[-1.0, 1.0]` range.
#[inline]
fn shape_radial(x: f32, y: f32, deadzone: f32, sensitivity: f32) -> (f32, f32) {
    let x = sanitize_f32(x);
    let y = sanitize_f32(y);
    if sensitivity <= 0.0 {
        return (0.0, 0.0);
    }
    if deadzone <= 0.0 {
        return (
            (x * sensitivity).clamp(-1.0, 1.0),
            (y * sensitivity).clamp(-1.0, 1.0),
        );
    }
    let r = x.hypot(y);
    if r <= deadzone {
        return (0.0, 0.0);
    }
    let span = (1.0 - deadzone).max(f32::EPSILON);
    let scaled_r = ((r - deadzone) / span) * sensitivity;
    let factor = scaled_r / r;
    ((x * factor).clamp(-1.0, 1.0), (y * factor).clamp(-1.0, 1.0))
}

/// Converts SDL normalized touchpad `[0.0, 1.0]` coordinates to centered `[-1.0, 1.0]`
/// with resting center deadzone.
#[inline]
fn shape_pad(px: f32, py: f32) -> (f32, f32) {
    let x = if px.is_finite() {
        px.clamp(0.0, 1.0) * 2.0 - 1.0
    } else {
        0.0
    };
    let y = if py.is_finite() {
        py.clamp(0.0, 1.0) * 2.0 - 1.0
    } else {
        0.0
    };
    shape_radial(x, y, PAD_DEADZONE, 1.0)
}

/// Computes 8-way cardinal/diagonal direction flags `[up, down, left, right]`
/// in SDL coordinates (`y < 0` is up, `y > 0` is down).
#[inline]
fn directions(x: f32, y: f32) -> [bool; 4] {
    [
        y < 0.0 && -y >= x.abs() * 0.5,
        y > 0.0 && y >= x.abs() * 0.5,
        x < 0.0 && -x >= y.abs() * 0.5,
        x > 0.0 && x >= y.abs() * 0.5,
    ]
}

#[inline]
fn dir_mask(dirs: [bool; 4], bits: &[u64; 4]) -> u64 {
    let mut mask = 0u64;
    if dirs[0] {
        mask |= bits[0];
    }
    if dirs[1] {
        mask |= bits[1];
    }
    if dirs[2] {
        mask |= bits[2];
    }
    if dirs[3] {
        mask |= bits[3];
    }
    mask
}

/// Evaluates a trigger threshold with 3% release hysteresis.
#[inline]
fn trigger_crossed(raw: i16, percent: u8, was_down: bool) -> bool {
    if percent == 0 || raw <= 0 {
        return false;
    }
    let eff = if was_down {
        percent.saturating_sub(TRIGGER_HYSTERESIS_PCT).max(1)
    } else {
        percent
    };
    u32::from(raw as u16) * 100 >= u32::from(eff) * (i16::MAX as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Frame;

    fn zero_frame() -> Frame {
        Frame {
            buttons: 0,
            stick_sensors: 0,
            axes: [0; 6],
            battery: 100,
            gyro: [0.0; 3],
            gyro_ns: None,
            pads: [None, None],
        }
    }

    fn pct_trigger(pct: u8) -> i16 {
        (u32::from(pct) * (i16::MAX as u32))
            .div_ceil(100)
            .min(i16::MAX as u32) as i16
    }

    #[test]
    fn tuning_default_and_validation() {
        let t = Tuning::default();
        assert!(t.valid());
        assert_eq!(t.deadzone, 0);
        assert_eq!(t.sensitivity, 100);
        assert_eq!(t.soft, 15);
        assert_eq!(t.full, 70);
        assert_eq!(t.gyro, 0);
        assert!(!t.invert_y);
        assert!(!t.pads);

        // Boundary valid values
        assert!(
            Tuning {
                deadzone: 95,
                sensitivity: 300,
                soft: 99,
                full: 100,
                gyro: 300,
                invert_y: true,
                pads: true,
            }
            .valid()
        );
        assert!(
            Tuning {
                deadzone: 0,
                sensitivity: 1,
                soft: 0,
                full: 1,
                gyro: 0,
                invert_y: false,
                pads: false,
            }
            .valid()
        );

        // Invalid deadzone
        assert!(
            !Tuning {
                deadzone: 96,
                ..t.clone()
            }
            .valid()
        );
        // Invalid sensitivity
        assert!(
            !Tuning {
                sensitivity: 0,
                ..t.clone()
            }
            .valid()
        );
        assert!(
            !Tuning {
                sensitivity: 301,
                ..t.clone()
            }
            .valid()
        );
        // Invalid trigger thresholds
        assert!(
            !Tuning {
                full: 0,
                soft: 0,
                ..t.clone()
            }
            .valid()
        );
        assert!(
            !Tuning {
                full: 101,
                ..t.clone()
            }
            .valid()
        );
        assert!(
            !Tuning {
                soft: 70,
                full: 70,
                ..t.clone()
            }
            .valid()
        );
        assert!(
            !Tuning {
                soft: 80,
                full: 70,
                ..t.clone()
            }
            .valid()
        );
        // Invalid gyro
        assert!(!Tuning { gyro: 301, ..t }.valid());
    }

    #[test]
    fn tuning_serde_roundtrip_and_defaults() {
        let t = Tuning {
            deadzone: 12,
            sensitivity: 140,
            soft: 20,
            full: 85,
            gyro: 150,
            invert_y: true,
            pads: true,
        };
        let json = serde_json::to_string(&t).expect("serialize");
        let back: Tuning = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, t);

        // Empty object deserializes to Default
        let empty: Tuning = serde_json::from_str("{}").expect("deserialize default");
        assert_eq!(empty, Tuning::default());
    }

    #[test]
    fn stick_full_range_deadzone_sensitivity_and_invert_y() {
        let mut a = Analog::default();
        let t = Tuning {
            deadzone: 10,
            sensitivity: 100,
            ..Tuning::default()
        };

        // Inside deadzone -> zeroed, no direction bits
        let mut f = zero_frame();
        f.axes = [2000, -2000, -1500, 1500, 0, 0];
        let (btns, axes) = a.apply(&t, &f);
        assert_eq!(axes, [0, 0, 0, 0, 0, 0]);
        assert_eq!(btns, 0);

        // Full negative & positive range preserved
        f.axes = [i16::MIN, i16::MAX, i16::MAX, i16::MIN, i16::MAX, -100];
        let (btns, axes) = a.apply(&t, &f);
        assert_eq!(axes[0], i16::MIN);
        assert_eq!(axes[1], i16::MAX);
        assert_eq!(axes[2], i16::MAX);
        assert_eq!(axes[3], i16::MIN);
        assert_eq!(axes[4], i16::MAX);
        assert_eq!(axes[5], 0); // negative trigger clamped to 0
        assert_ne!(btns & BIT_LS_LEFT, 0);
        assert_ne!(btns & BIT_LS_DOWN, 0);
        assert_ne!(btns & BIT_RS_RIGHT, 0);
        assert_ne!(btns & BIT_RS_UP, 0);

        // Invert Y flips right stick Y (and rs-up/rs-down), leaving left stick Y unchanged
        let inv = Tuning {
            invert_y: true,
            ..t.clone()
        };
        f.axes = [0, i16::MIN, 0, i16::MIN, 0, 0];
        let (btns, axes) = a.apply(&inv, &f);
        assert_eq!(axes[1], i16::MIN);
        assert_eq!(axes[3], i16::MAX);
        assert_ne!(btns & BIT_LS_UP, 0);
        assert_ne!(btns & BIT_RS_DOWN, 0);
        assert_eq!(btns & BIT_RS_UP, 0);

        // High sensitivity clamps cleanly to full range
        let high = Tuning {
            deadzone: 0,
            sensitivity: 200,
            ..Tuning::default()
        };
        f.axes = [20000, -20000, 0, 0, 0, 0];
        let (_, axes) = a.apply(&high, &f);
        assert_eq!(axes[0], i16::MAX);
        assert_eq!(axes[1], i16::MIN);
    }

    #[test]
    fn resting_pad_and_no_jitter_override() {
        let mut a = Analog::default();
        let t = Tuning {
            deadzone: 5,
            sensitivity: 100,
            gyro: 100,
            pads: true,
            ..Tuning::default()
        };

        // Untouched pads + active right stick + sub-deadzone gyro noise
        let mut f = zero_frame();
        f.axes[2] = 20000;
        f.axes[3] = -10000;
        f.gyro = [0.05, -0.05, 1.0]; // below 0.14 rad/s deadzone; roll ignored
        let (btns, axes_no_pad) = a.apply(&t, &f);
        assert_eq!(btns & (BIT_LPAD_TOUCH | BIT_RPAD_TOUCH), 0);
        assert!(axes_no_pad[2] > 18000);
        assert!(axes_no_pad[3] < -8000);

        // Resting fingers near pad centers (0.5, 0.5) must NOT fire directions or override RS
        f.pads = [Some((0.52, 0.48)), Some((0.49, 0.53))];
        let (btns, axes_with_resting_pad) = a.apply(&t, &f);
        assert_ne!(btns & BIT_LPAD_TOUCH, 0);
        assert_ne!(btns & BIT_RPAD_TOUCH, 0);
        assert_eq!(btns & (BIT_UP | BIT_DOWN | BIT_LEFT | BIT_RIGHT), 0);
        assert_eq!(
            btns & (BIT_LPAD_UP | BIT_LPAD_DOWN | BIT_LPAD_LEFT | BIT_LPAD_RIGHT),
            0
        );
        assert_eq!(
            btns & (BIT_RPAD_UP | BIT_RPAD_DOWN | BIT_RPAD_LEFT | BIT_RPAD_RIGHT),
            0
        );
        assert_eq!(axes_with_resting_pad, axes_no_pad);
    }

    #[test]
    fn pads_option_maps_left_to_dpad_and_right_to_rs() {
        let mut a = Analog::default();
        let mut f = zero_frame();
        // Left pad top-left (up + left), right pad full right
        f.pads = [Some((0.05, 0.05)), Some((1.0, 0.5))];

        // pads = false: synthetic pad directions only, no D-pad, no RS
        let t_off = Tuning {
            pads: false,
            ..Tuning::default()
        };
        let (btns, axes) = a.apply(&t_off, &f);
        assert_ne!(btns & BIT_LPAD_TOUCH, 0);
        assert_ne!(btns & BIT_LPAD_UP, 0);
        assert_ne!(btns & BIT_LPAD_LEFT, 0);
        assert_eq!(btns & (BIT_UP | BIT_DOWN | BIT_LEFT | BIT_RIGHT), 0);
        assert_ne!(btns & BIT_RPAD_TOUCH, 0);
        assert_ne!(btns & BIT_RPAD_RIGHT, 0);
        assert_eq!(axes[2], 0);
        assert_eq!(axes[3], 0);

        // pads = true: left pad ORs into D-pad bits; right pad drives RS full range
        let t_on = Tuning {
            pads: true,
            ..Tuning::default()
        };
        let (btns, axes) = a.apply(&t_on, &f);
        assert_ne!(btns & BIT_UP, 0);
        assert_ne!(btns & BIT_LEFT, 0);
        assert_eq!(btns & (BIT_DOWN | BIT_RIGHT), 0);
        assert_ne!(btns & BIT_LPAD_UP, 0);
        assert_ne!(btns & BIT_LPAD_LEFT, 0);
        assert_eq!(axes[2], i16::MAX);
        assert_eq!(axes[3], 0);
        assert_ne!(btns & BIT_RS_RIGHT, 0);

        // Physical D-pad bits are preserved alongside left pad D-pad
        f.buttons = BIT_DOWN;
        let (btns, _) = a.apply(&t_on, &f);
        assert_ne!(btns & BIT_DOWN, 0);
        assert_ne!(btns & BIT_UP, 0);
    }

    #[test]
    fn gyro_maps_to_right_stick_with_sensitivity_and_invert_y() {
        let mut a = Analog::default();
        let mut f = zero_frame();
        // SDL gyro: pitch = +3.5 rad/s (up -> -Y), yaw = -3.5 rad/s (right -> +X)
        f.gyro = [3.5, -3.5, 0.0];

        // gyro = 0 -> disabled
        let (_, axes) = a.apply(&Tuning::default(), &f);
        assert_eq!(axes[2], 0);
        assert_eq!(axes[3], 0);

        // gyro = 100% -> full range
        let t = Tuning {
            gyro: 100,
            ..Tuning::default()
        };
        let (btns, axes) = a.apply(&t, &f);
        assert_eq!(axes[2], i16::MAX);
        assert_eq!(axes[3], i16::MIN);
        assert_ne!(btns & BIT_RS_RIGHT, 0);
        assert_ne!(btns & BIT_RS_UP, 0);

        // invert_y also inverts gyro pitch on right stick Y
        let t_inv = Tuning {
            gyro: 100,
            invert_y: true,
            ..Tuning::default()
        };
        let (_, axes) = a.apply(&t_inv, &f);
        assert_eq!(axes[2], i16::MAX);
        assert_eq!(axes[3], i16::MAX);

        // Non-finite gyro/pad inputs never produce NaN or panic
        f.gyro = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        f.pads = [
            Some((f32::NAN, 0.5)),
            Some((f32::INFINITY, f32::NEG_INFINITY)),
        ];
        let (_, axes) = a.apply(&Tuning { pads: true, ..t }, &f);
        assert_eq!(axes[2], 0);
        assert_eq!(axes[3], 0);
    }

    #[test]
    fn trigger_deep_pull_suppresses_soft_until_release() {
        let mut a = Analog::default();
        let t = Tuning {
            soft: 15,
            full: 70,
            ..Tuning::default()
        };
        let mut f = zero_frame();

        // 1. Rest
        let (btns, axes) = a.apply(&t, &f);
        assert_eq!(btns & (BIT_LT | BIT_LT_SOFT), 0);
        assert_eq!(axes[4], 0);

        // 2. Soft pull (20%)
        f.axes[4] = pct_trigger(20);
        let (btns, axes) = a.apply(&t, &f);
        assert_eq!(btns & BIT_LT_SOFT, BIT_LT_SOFT);
        assert_eq!(btns & BIT_LT, 0);
        assert_eq!(axes[4], f.axes[4]);

        // 3. Hysteresis holds soft at 13% (above 15 - 3 = 12%)
        f.axes[4] = pct_trigger(13);
        let (btns, _) = a.apply(&t, &f);
        assert_eq!(btns & BIT_LT_SOFT, BIT_LT_SOFT);

        // 4. Deep pull (75%) activates full and suppresses soft
        f.axes[4] = pct_trigger(75);
        let (btns, _) = a.apply(&t, &f);
        assert_eq!(btns & BIT_LT, BIT_LT);
        assert_eq!(btns & BIT_LT_SOFT, 0);

        // 5. Return to 50% (below full-3=67%, still above soft-3=12%):
        // full releases, soft MUST remain suppressed!
        f.axes[4] = pct_trigger(50);
        let (btns, _) = a.apply(&t, &f);
        assert_eq!(btns & BIT_LT, 0);
        assert_eq!(btns & BIT_LT_SOFT, 0);

        // 6. Still suppressed at 20%
        f.axes[4] = pct_trigger(20);
        let (btns, _) = a.apply(&t, &f);
        assert_eq!(btns & BIT_LT, 0);
        assert_eq!(btns & BIT_LT_SOFT, 0);

        // 7. Release below soft hysteresis (10% < 12%) clears deep state
        f.axes[4] = pct_trigger(10);
        let (btns, _) = a.apply(&t, &f);
        assert_eq!(btns & (BIT_LT | BIT_LT_SOFT), 0);

        // 8. Fresh soft pull at 20% now works again
        f.axes[4] = pct_trigger(20);
        let (btns, _) = a.apply(&t, &f);
        assert_eq!(btns & BIT_LT_SOFT, BIT_LT_SOFT);
        assert_eq!(btns & BIT_LT, 0);

        // Right trigger is independent of left trigger state
        f.axes[5] = pct_trigger(80);
        let (btns, _) = a.apply(&t, &f);
        assert_eq!(btns & BIT_LT_SOFT, BIT_LT_SOFT);
        assert_eq!(btns & BIT_RT, BIT_RT);
        assert_eq!(btns & BIT_RT_SOFT, 0);
    }

    #[test]
    fn preserves_physical_and_capsense_bits() {
        let mut a = Analog::default();
        let mut f = zero_frame();
        let physical_and_capsense = (1u64 << 0) // a
            | (1u64 << 21) // lpad-click
            | (1u64 << 26) // ls-touch
            | (1u64 << 27) // rs-touch
            | (1u64 << 28) // lg-touch
            | (1u64 << 29); // rg-touch
        f.buttons = physical_and_capsense | BIT_LT | BIT_LPAD_UP; // stale synthetic bits
        let (btns, _) = a.apply(&Tuning::default(), &f);
        assert_eq!(btns, physical_and_capsense);
    }
}
