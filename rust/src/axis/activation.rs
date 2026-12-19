//! Gyro shortcuts observe controls. They never reserve the inputs or emit
//! actions. Only portable names are persisted, including for desktop buttons.
use crate::{actions, labels, layout::INPUTS};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

pub const MOUSE_START: usize = INPUTS.len();
pub const KEY_START: usize = MOUSE_START + 5;
pub const COUNT: usize = KEY_START + (actions::KEYBOARD_END - actions::KEYBOARD) as usize;
const _: () = assert!(COUNT - MOUSE_START <= 128);

// The wheel is an impulse, not a button that can be held down.
pub fn desktop_action(index: usize) -> Option<usize> {
    match index {
        MOUSE_START..KEY_START => Some(actions::MOUSE as usize + index - MOUSE_START),
        KEY_START..COUNT => Some(actions::KEYBOARD as usize + index - KEY_START),
        _ => None,
    }
}

fn name(index: usize) -> &'static str {
    desktop_action(index).map_or_else(|| INPUTS[index], |a| actions::IDS[a])
}

pub fn label(index: usize) -> &'static str {
    match index {
        6 => "LS click",
        7 => "RS click",
        20 => "R pad click",
        21 => "L pad click",
        22 => "L2 full pull",
        23 => "R2 full pull",
        24 => "L2 soft pull",
        25 => "R2 soft pull",
        28 => "Left grip touch",
        29 => "Right grip touch",
        _ => desktop_action(index).map_or_else(|| labels::NAMES[index], |a| actions::LABELS[a]),
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Behavior {
    #[default]
    Hold,
    Toggle,
    Pause,
}

/// Only the keyboard and mouse buttons explicitly selected for gyro use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DesktopButtons([u64; 2]);

impl DesktopButtons {
    pub(crate) fn iter(self) -> impl Iterator<Item = usize> {
        self.0.into_iter().enumerate().flat_map(|(base, mut word)| {
            std::iter::from_fn(move || {
                if word == 0 {
                    return None;
                }
                let bit = word.trailing_zeros() as usize;
                word &= word - 1;
                Some(MOUSE_START + base * 64 + bit)
            })
        })
    }

    /// Mapped keyboard and mouse outputs are available on the same report,
    /// even in Test, and on desktops where physical key state is private.
    pub(crate) fn with_actions(mut self, selected: Self, outputs: actions::Outputs) -> Self {
        for index in selected.iter() {
            if outputs.contains(desktop_action(index).unwrap() as u8) {
                self.set(index, true);
            }
        }
        self
    }

    pub fn is_empty(self) -> bool {
        self.0 == [0; 2]
    }
    pub fn contains(self, index: usize) -> bool {
        (MOUSE_START..COUNT).contains(&index) && {
            let n = index - MOUSE_START;
            self.0[n / 64] & (1 << (n % 64)) != 0
        }
    }
    pub fn set(&mut self, index: usize, down: bool) {
        if (MOUSE_START..COUNT).contains(&index) {
            let n = index - MOUSE_START;
            let word = &mut self.0[n / 64];
            let bit = 1 << (n % 64);
            *word = (*word & !bit) | if down { bit } else { 0 };
        }
    }
    pub fn union(self, other: Self) -> Self {
        Self([self.0[0] | other.0[0], self.0[1] | other.0[1]])
    }
    pub fn intersection(self, other: Self) -> Self {
        Self([self.0[0] & other.0[0], self.0[1] & other.0[1]])
    }
    pub(crate) fn without(self, other: Self) -> Self {
        Self([self.0[0] & !other.0[0], self.0[1] & !other.0[1]])
    }

    /// Convert the desktop state we emitted, excluding wheel impulses. This
    /// runs only on keyboard or mouse button transitions, never on motion.
    pub(crate) fn emitted(state: crate::desktop::DesktopState) -> Self {
        const KEY_INDEX: [usize; 256] = {
            let mut map = [0; 256];
            let mut i = actions::KEYBOARD as usize;
            while i < actions::KEYBOARD_END as usize {
                map[actions::VKS[i] as usize] = KEY_START + i - actions::KEYBOARD as usize;
                i += 1;
            }
            map
        };
        let mut result = Self([u64::from(state.mouse & 31), 0]);
        for (word, mut bits) in state.keys.into_iter().enumerate() {
            while bits != 0 {
                let vk = word * 64 + bits.trailing_zeros() as usize;
                result.set(KEY_INDEX[vk], true);
                bits &= bits - 1;
            }
        }
        result
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activation {
    controller: u64,
    desktop: DesktopButtons,
    behavior: Behavior,
    any: bool,
}

impl Activation {
    pub fn is_always(&self) -> bool {
        self.controller == 0 && self.desktop.is_empty()
    }
    pub fn needs_v2(self) -> bool {
        !self.desktop.is_empty()
            || self.controller.count_ones() > 1
            || self.behavior != Behavior::Hold
    }
    pub fn behavior(self) -> Behavior {
        self.behavior
    }
    pub fn any(self) -> bool {
        self.any
    }
    pub fn controller(self) -> u64 {
        self.controller
    }
    pub fn desktop(self) -> DesktopButtons {
        self.desktop
    }
    pub fn includes(self, i: usize) -> bool {
        if i < INPUTS.len() {
            self.controller & (1 << i) != 0
        } else {
            self.desktop.contains(i)
        }
    }
    pub fn members(self) -> impl Iterator<Item = usize> {
        (0..COUNT).filter(move |&i| self.includes(i))
    }
    pub fn set_behavior(&mut self, behavior: Behavior) {
        if !self.is_always() {
            self.behavior = behavior;
        }
    }
    pub fn set_any(&mut self, any: bool) {
        self.any = any && self.members().nth(1).is_some();
    }
    pub fn set(&mut self, i: usize, pressed: bool) -> Result<(), String> {
        if i >= COUNT {
            return Err("Choose a button, touch, trigger or direction.".into());
        }
        if i < INPUTS.len() {
            let bit = 1 << i;
            self.controller = (self.controller & !bit) | if pressed { bit } else { 0 };
        } else {
            self.desktop.set(i, pressed);
        }
        if !pressed {
            self.set_any(self.any);
            if self.is_always() {
                *self = Self::default();
            }
        }
        Ok(())
    }
    pub fn matched(self, buttons: u64, desktop: DesktopButtons) -> bool {
        let down = buttons & self.controller;
        let keys = self.desktop.intersection(desktop);
        if self.any {
            down != 0 || !keys.is_empty()
        } else {
            down == self.controller && keys == self.desktop
        }
    }
    pub fn summary(self) -> String {
        if self.is_always() {
            return "Always on".into();
        }
        let verb = match self.behavior {
            Behavior::Hold => "Hold",
            Behavior::Toggle => "Toggle with",
            Behavior::Pause => "Pause with",
        };
        let join = if self.any { " or " } else { " + " };
        format!(
            "{verb} {}",
            self.members().map(label).collect::<Vec<_>>().join(join)
        )
    }
}

impl FromStr for Activation {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        if s == "always" || s.is_empty() {
            return Ok(Self::default());
        }
        if s.len() > 2048 {
            return Err("Gyro shortcut is too long.".into());
        }
        let (behavior, names) = match s.split_once(':') {
            None => (Behavior::Hold, s),
            Some(("hold", s)) => (Behavior::Hold, s),
            Some(("toggle", s)) => (Behavior::Toggle, s),
            Some(("pause", s)) => (Behavior::Pause, s),
            _ => return Err("Choose hold, toggle or pause for gyro activation.".into()),
        };
        let mut result = Self {
            behavior,
            any: names.contains('|'),
            ..Self::default()
        };
        if result.any && names.contains('+') {
            return Err("Choose either all or any of the gyro controls.".into());
        }
        for input in names.split(['+', '|']) {
            let i = (0..COUNT).find(|&i| name(i) == input).ok_or_else(|| {
                if (1..=40).contains(&input.len())
                    && input
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    format!("Unknown gyro activation input '{input}'.")
                } else {
                    "Choose a valid input for each part of the gyro shortcut.".to_string()
                }
            })?;
            if result.includes(i) {
                return Err("Choose each gyro input only once.".into());
            }
            result.set(i, true)?;
        }
        Ok(result)
    }
}

impl fmt::Display for Activation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_always() {
            return f.write_str("always");
        }
        match self.behavior {
            Behavior::Hold => (),
            Behavior::Toggle => f.write_str("toggle:")?,
            Behavior::Pause => f.write_str("pause:")?,
        }
        for (n, i) in self.members().enumerate() {
            if n > 0 {
                f.write_str(if self.any { "|" } else { "+" })?;
            }
            f.write_str(name(i))?;
        }
        Ok(())
    }
}

impl Serialize for Activation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Activation {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        String::deserialize(de)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
