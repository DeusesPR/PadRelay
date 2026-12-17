//! A stick commands pointer velocity, a trackpad reports finger position,
//! and the gyro reports angular velocity. Only the stick has a travel limit.
use crate::axis::{Axis, Curve, GYRO_REFERENCE};

const COUNTS_PER_PAD: f64 = 800.0;
const COUNTS_PER_RADIAN: f64 = 200.0;

#[derive(Default)]
pub(super) struct Mouse {
    delta: [f64; 2],
    sticks: [[f32; 2]; 2],
    touches: [Option<Touch>; 2],
}

struct Touch {
    position: [f32; 2],
    filtered: [f32; 2],
    ms: u64,
}

impl Mouse {
    fn add(&mut self, v: [f32; 2], gain: f64) {
        self.delta[0] += f64::from(v[0]) * gain;
        self.delta[1] += f64::from(v[1]) * gain;
    }

    pub(super) fn drain(&mut self) -> [i32; 2] {
        let counts = self.delta.map(|v| v as i32);
        for (v, n) in self.delta.iter_mut().zip(counts) {
            *v -= f64::from(n);
        }
        counts
    }

    pub(super) fn stick(&mut self, side: usize, axis: Axis, x: f32, y: f32, dt_ms: u64) {
        // Shape the physical range first. Applying gain inside vector() would
        // clip the last half of travel at 200% sensitivity.
        let v = Axis {
            sensitivity: 100,
            ..axis
        }
        .vector(x, y);
        // The event at the end of an interval describes the *next* velocity.
        // Use the old one up to that point, including on release. Never
        // replay a backlog after a long pause or a mapping change.
        let held = std::mem::replace(&mut self.sticks[side], v);
        if (1..=40).contains(&dt_ms) && held != [0.0; 2] {
            self.add(held, dt_ms as f64 * gain(axis));
        }
    }

    pub(super) fn pad(&mut self, side: usize, axis: Axis, point: Option<(f32, f32)>, ms: u64) {
        let Some((x, y)) = point.filter(|(x, y)| x.is_finite() && y.is_finite()) else {
            self.touches[side] = None;
            return;
        };
        let position = [x.clamp(0., 1.), y.clamp(0., 1.)];
        let contact = self.touches[side].get_or_insert(Touch {
            position,
            filtered: position,
            ms,
        });
        if contact.position == position {
            return;
        }
        let dt = ms.saturating_sub(contact.ms);
        contact.ms = ms;
        contact.position = position;

        // The noise band follows the finger. Even the highest setting covers
        // less than 1% of the pad from side to side. Slow movement accumulates
        // against the last filtered point instead of being lost each report.
        let radius = f32::from(axis.deadzone) / 20_000.0;
        let mut d = [
            position[0] - contact.filtered[0],
            position[1] - contact.filtered[1],
        ];
        if radius > 0.0 {
            let length = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if length <= radius {
                return;
            }
            // Use the actual change in the stored position, so rounding
            // cannot accumulate into motion as the finger settles.
            let fraction = radius / length;
            for i in 0..2 {
                let next = position[i] - d[i] * fraction;
                d[i] = next - contact.filtered[i];
                contact.filtered[i] = next;
            }
        } else {
            contact.filtered = position;
        }
        // Nonlinear response depends on swipe speed, never on where a swipe
        // started. Reference speed is one pad width in a quarter second.
        let interval = if (1..=50).contains(&dt) { dt } else { 4 };
        self.add(
            relative(axis, d, interval as f32 / 250.0),
            COUNTS_PER_PAD * gain(axis),
        );
    }

    pub(super) fn gyro(&mut self, axis: Axis, rate: [f32; 3], elapsed_ms: f32) -> bool {
        let [x, y] = [-rate[1], -rate[0]];
        let speed_sq = x * x + y * y;
        let still = axis.gyro_deadzone_rad();
        // The Triton sensor reports at most 2000 degrees/s on each axis.
        // Discard impossible readings before they can poison the remainder.
        if !speed_sq.is_finite() || x.abs() > 35.0 || y.abs() > 35.0 || speed_sq <= still * still {
            return false;
        }
        if elapsed_ms > 0.0 {
            // Fade out near rest without subtracting a fixed amount of speed
            // from every turn. Above twice the threshold, linear motion is
            // proportional to the angle turned, even during a fast flick.
            let weight = if speed_sq < 4.0 * still * still {
                let t = speed_sq.sqrt() / still - 1.0;
                t * t * (3.0 - 2.0 * t)
            } else {
                1.0
            };
            let v = relative(axis, [x, y], GYRO_REFERENCE);
            self.add(
                v,
                f64::from(elapsed_ms) * COUNTS_PER_RADIAN / 1000.0 * gain(axis) * f64::from(weight),
            );
        }
        true
    }
}

fn gain(axis: Axis) -> f64 {
    f64::from(axis.sensitivity) / 100.0
}

/// At and above the reference speed all curves continue at direct gain.
/// Extrapolating a square curve would amplify flicks without bound.
fn relative(axis: Axis, [x, y]: [f32; 2], reference: f32) -> [f32; 2] {
    let x = if axis.invert_x { -x } else { x };
    let y = if axis.invert_y { -y } else { y };
    if axis.curve == Curve::Linear {
        return [x, y];
    }
    let scale = |speed: f32| {
        let v = speed / reference;
        if v <= 0.0 || v >= 1.0 {
            1.0
        } else {
            axis.response(v) / v
        }
    };
    if axis.radial {
        let s = scale((x * x + y * y).sqrt());
        [x * s, y * s]
    } else {
        [x * scale(x.abs()), y * scale(y.abs())]
    }
}
