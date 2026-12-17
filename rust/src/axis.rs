//! The seven analog sources use the same names, ranges and response curves on
//! every platform. Source indexes belong to a layout, never to an SDL device.
use crate::layout::INPUTS;
use serde::{Deserialize, Serialize};

pub const N: usize = 7;
/// Rate in rad/s corresponding to full virtual stick travel at 100% sensitivity.
pub const GYRO_REFERENCE: f32 = 3.5;
/// Degrees per second per stored unit when aiming with the mouse.
pub const GYRO_MOUSE_STEP: f32 = 0.25;
pub const NAMES: [&str; N] = [
    "left-stick",
    "right-stick",
    "left-trigger",
    "right-trigger",
    "left-pad",
    "right-pad",
    "gyro",
];
pub const LABELS: [&str; N] = [
    "Left stick",
    "Right stick",
    "Left trigger",
    "Right trigger",
    "Left trackpad",
    "Right trackpad",
    "Gyro",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Target {
    #[default]
    Off,
    LeftStick,
    RightStick,
    LeftTrigger,
    RightTrigger,
    #[serde(rename = "d-pad")]
    DPad,
    #[serde(rename = "click-d-pad")]
    ClickDPad,
    Mouse,
}
impl Target {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::LeftStick => "Xbox left stick",
            Self::RightStick => "Xbox right stick",
            Self::LeftTrigger => "Xbox LT",
            Self::RightTrigger => "Xbox RT",
            Self::DPad => "D-pad",
            Self::ClickDPad => "D-pad while clicked",
            Self::Mouse => "Mouse movement",
        }
    }
    pub fn directional(self) -> bool {
        matches!(self, Self::DPad | Self::ClickDPad)
    }
}

pub fn targets(index: usize) -> &'static [Target] {
    use Target::*;
    match index {
        0 => &[LeftStick, RightStick, DPad, Mouse, Off],
        1 => &[RightStick, LeftStick, DPad, Mouse, Off],
        2 => &[LeftTrigger, RightTrigger, Off],
        3 => &[RightTrigger, LeftTrigger, Off],
        4 | 5 => &[Off, Mouse, LeftStick, RightStick, DPad, ClickDPad],
        6 => &[Off, Mouse, LeftStick, RightStick],
        _ => &[],
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Curve {
    #[default]
    Linear,
    Precision,
    Aggressive,
}
impl Curve {
    pub const ALL: [Self; 3] = [Self::Linear, Self::Precision, Self::Aggressive];
    pub const fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Precision => "Precision",
            Self::Aggressive => "Aggressive",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Axis {
    pub target: Target,
    pub deadzone: u8,
    pub sensitivity: u16,
    pub curve: Curve,
    /// Circular deadzone and angle-preserving response used by Linux profiles.
    /// A trigger uses the corresponding one-dimensional response curve.
    #[serde(default, skip_serializing_if = "is_false")]
    pub radial: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert_x: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert_y: bool,
    #[serde(default, skip_serializing_if = "zero")]
    pub threshold: u8,
    #[serde(default, skip_serializing_if = "zero")]
    pub soft: u8,
    #[serde(default, with = "activation", skip_serializing_if = "Option::is_none")]
    pub activation: Option<u8>,
}

fn zero(i: &u8) -> bool {
    *i == 0
}
fn is_false(i: &bool) -> bool {
    !*i
}

mod activation {
    use super::*;
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<u8>, D::Error> {
        let value = String::deserialize(de)?;
        if value.is_empty() {
            return Ok(None);
        }
        INPUTS
            .iter()
            .position(|s| *s == value)
            .map(|n| Some(n as u8))
            .ok_or_else(|| serde::de::Error::custom("unknown gyro activation button"))
    }
    pub fn serialize<S: serde::Serializer>(id: &Option<u8>, ser: S) -> Result<S::Ok, S::Error> {
        match id {
            Some(i) => ser.serialize_str(
                INPUTS
                    .get(*i as usize)
                    .ok_or_else(|| serde::ser::Error::custom("invalid gyro button"))?,
            ),
            None => ser.serialize_str(""),
        }
    }
}

impl Axis {
    pub fn stock(index: usize) -> Self {
        Self {
            target: targets(index).first().copied().unwrap_or_default(),
            deadzone: match index {
                4 | 5 => 18,
                6 => 4,
                _ => 0,
            },
            sensitivity: 100,
            curve: Curve::Linear,
            radial: false,
            invert_x: false,
            invert_y: false,
            threshold: if matches!(index, 2 | 3) { 70 } else { 0 },
            soft: 0,
            activation: None,
        }
    }

    pub fn soft_threshold(self) -> u8 {
        if self.soft == 0 {
            15.min(self.threshold.saturating_sub(1))
        } else {
            self.soft
        }
    }

    pub fn checked(mut self, index: usize) -> Result<Self, String> {
        let name = LABELS.get(index).ok_or("Unknown axis")?;
        if !targets(index).contains(&self.target) {
            return Err(format!("{} cannot send {}.", name, self.target.label()));
        }
        if self.deadzone > 95 || !(1..=300).contains(&self.sensitivity) {
            let setting = match (index, self.target) {
                (6, Target::Mouse) => "a stillness threshold of 0–95 steps (0.25°/s each)",
                (4 | 5, Target::Mouse) => "a touch noise filter of 0–95%",
                _ => "a deadzone of 0–95%",
            };
            return Err(format!("{name} needs {setting} and sensitivity of 1–300%."));
        }
        if matches!(index, 2 | 3) {
            if !(1..=100).contains(&self.threshold) || self.soft >= self.threshold {
                return Err(format!(
                    "{name} needs a full pull of 1–100% above its soft pull."
                ));
            }
        } else if matches!(index, 4 | 5) && self.radial {
            if self.threshold > 100 {
                return Err(format!(
                    "{name} needs a direction threshold of at most 100%."
                ));
            }
            self.soft = 0;
        } else {
            // Older Windows writers set an unused threshold on every axis.
            self.threshold = 0;
            self.soft = 0;
        }
        if let Some(source) = self.activation
            && (index != 6 || source as usize >= INPUTS.len())
        {
            return Err("Choose a controller button to activate the gyro.".into());
        }
        Ok(self)
    }

    /// Search and layout review must use the same units as the controls.
    pub fn deadzone_text(self, index: usize) -> String {
        match (index, self.target) {
            (6, Target::Mouse) => format!(
                "Stillness threshold {}°/s",
                f32::from(self.deadzone) * GYRO_MOUSE_STEP
            ),
            (4 | 5, Target::Mouse) => format!("Touch noise filter {}%", self.deadzone),
            _ => format!("Deadzone {}%", self.deadzone),
        }
    }

    /// A pointer needs fine adjustments around stillness. Each step of the
    /// existing slider is 0.25°/s for gyro mouse, or 1% of stick travel.
    pub fn gyro_deadzone_rad(self) -> f32 {
        if self.target == Target::Mouse {
            (f32::from(self.deadzone) * GYRO_MOUSE_STEP).to_radians()
        } else {
            f32::from(self.deadzone) * 0.01 * GYRO_REFERENCE
        }
    }

    #[inline]
    pub(crate) fn response(self, v: f32) -> f32 {
        match self.curve {
            Curve::Linear => v,
            Curve::Precision if self.radial => v.powf(1.8),
            Curve::Aggressive if self.radial => v.powf(0.65),
            Curve::Precision => v * v,
            Curve::Aggressive => v.sqrt(),
        }
    }

    #[inline]
    pub(crate) fn shape(self, value: f32) -> f32 {
        if !value.is_finite() {
            return 0.0;
        }
        let dead = f32::from(self.deadzone) * 0.01;
        let v = ((value.abs() - dead) / (1.0 - dead)).clamp(0.0, 1.0);
        (self.response(v) * (f32::from(self.sensitivity) * 0.01))
            .min(1.0)
            .copysign(value)
    }

    #[inline]
    pub(crate) fn vector(self, x: f32, y: f32) -> [f32; 2] {
        let x = if self.invert_x { -x } else { x };
        let y = if self.invert_y { -y } else { y };
        if !self.radial {
            return [self.shape(x), self.shape(y)];
        }
        let magnitude = (x * x + y * y).sqrt();
        if !magnitude.is_finite() || magnitude < 1e-9 {
            return [0.0; 2];
        }
        if self.target.directional() && self.threshold != 0 {
            // Trackpad direction selection uses the raw angle and includes
            // the boundary at the configured minimum radius.
            let minimum = f32::from(self.deadzone.max(self.threshold)) * 0.01;
            return if magnitude >= minimum {
                [x, y]
            } else {
                [0.0; 2]
            };
        }
        let scale = self.shape(magnitude) / magnitude;
        [x * scale, y * scale]
    }
}

/// Digital controls belonging to each family, in display order.
pub fn directions(index: usize) -> Option<usize> {
    match index {
        0 => Some(40),
        1 => Some(44),
        4 => Some(32),
        5 => Some(36),
        _ => None,
    }
}
pub fn source_axis(source: usize) -> Option<usize> {
    match source {
        6 | 26 | 40..=43 => Some(0),
        7 | 27 | 44..=47 => Some(1),
        22 | 24 => Some(2),
        23 | 25 => Some(3),
        21 | 30 | 32..=35 => Some(4),
        20 | 31 | 36..=39 => Some(5),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn targets_serialization_and_bounds() {
        for i in 0..N {
            for &target in targets(i) {
                let mut axis = Axis::stock(i);
                axis.target = target;
                if i == 6 {
                    axis.activation = Some(28);
                }
                let json = serde_json::to_string(&axis).unwrap();
                if i == 6 {
                    assert!(json.contains("lg-touch"));
                }
                if target == Target::ClickDPad {
                    assert!(json.contains("click-d-pad"));
                }
                assert_eq!(
                    serde_json::from_str::<Axis>(&json).unwrap().checked(i),
                    Ok(axis)
                );
            }
        }
        assert!(Axis::stock(0).checked(3).is_err());
        assert!(
            Axis {
                threshold: 50,
                soft: 50,
                ..Axis::stock(3)
            }
            .checked(3)
            .is_err()
        );
        assert!(
            Axis {
                sensitivity: 301,
                ..Axis::stock(0)
            }
            .checked(0)
            .is_err()
        );
        assert!(
            Axis {
                activation: Some(48),
                ..Axis::stock(6)
            }
            .checked(6)
            .is_err()
        );
    }
    #[test]
    fn curves_are_per_axis_and_bounded() {
        let mut a = Axis {
            invert_y: true,
            ..Axis::stock(0)
        };
        assert_eq!(a.vector(-1.0, 0.5), [-1.0, -0.5]);
        a.curve = Curve::Precision;
        assert_eq!(a.vector(-0.5, 0.5), [-0.25, -0.25]);
        a.curve = Curve::Aggressive;
        assert_eq!(a.vector(-0.25, 0.25), [-0.5, -0.5]);
        a.sensitivity = 300;
        assert_eq!(a.vector(f32::NAN, 1.0), [0.0, -1.0]);
        a.deadzone = 10;
        assert_eq!(a.vector(0.05, 0.07), [0.0, 0.0]);
    }
}
