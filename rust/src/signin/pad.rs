//! Pre-login and lock-screen controller state machine for PIN-highlight navigation,
//! Right Trackpad mouse + R2/click, On-Screen Keyboard toggle, and Direct 0-9 PIN entry.
//!
//! Strictly hardcoded controls only: never reads user profiles and can only emit
//! digits `0-9`, `Backspace`, `Enter`, `Escape`, `Win+Ctrl+O` (Windows On-Screen
//! Keyboard), and relative mouse movement + left click.

use crate::{
    axis::{Axis, Target},
    input::{Frame, Sampling},
    layout::Layout,
    relay::{Gate, SLOTS},
    runtime::Mapper,
};

// Hardware button bit indices matching `input.rs` and `layout::INPUTS`.
const BIT_A: u32 = 0;
const BIT_B: u32 = 1;
const BIT_X: u32 = 2;
const BIT_Y: u32 = 3;
const BIT_LB: u32 = 4;
const BIT_RB: u32 = 5;
const BIT_BACK: u32 = 8;
const BIT_START: u32 = 9;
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
const BIT_LT: u32 = 22;
const BIT_RT: u32 = 23;
const BIT_RPAD_TOUCH: u32 = 31;

// PadRelay output button bit positions matching `windows_xbox::xbox360` and `actions::IDS`.
const BIT_XBOX_GUIDE: u64 = 1 << 11;
const BIT_XBOX_UP: u64 = 1 << 12;
const BIT_XBOX_DOWN: u64 = 1 << 13;
const BIT_XBOX_LEFT: u64 = 1 << 14;
const BIT_XBOX_RIGHT: u64 = 1 << 15;
const BIT_XBOX_RT: u64 = 1 << 17;
const XBOX_SUPPRESSED_SIGNIN: u64 =
    BIT_XBOX_GUIDE | BIT_XBOX_UP | BIT_XBOX_DOWN | BIT_XBOX_LEFT | BIT_XBOX_RIGHT | BIT_XBOX_RT;

const TRIGGER_PRESS_THRESHOLD: i16 = 16_384;
const TRIGGER_RELEASE_THRESHOLD: i16 = 12_288;

/// Closed allowlist of keyboard actions permitted at the Windows sign-in and
/// lock screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInKey {
    Digit(u8),
    Backspace,
    Enter,
    Escape,
    ToggleOsk,
}

impl SignInKey {
    /// Builds an 8-byte USB HID Boot Keyboard report (`[mods, 0, key0, 0..]`).
    ///
    /// Never sets any Shift or Alt bit (preventing Sticky Keys / Alt shortcuts on
    /// `Winlogon`) and uses top-row digits (`0x1E..=0x27`) so entry does not
    /// depend on Num Lock state.
    pub const fn to_hid_report(self) -> [u8; 8] {
        match self {
            Self::Digit(0) => [0, 0, 0x27, 0, 0, 0, 0, 0],
            Self::Digit(d @ 1..=9) => [0, 0, 0x1E + (d - 1), 0, 0, 0, 0, 0],
            Self::Digit(_) => [0; 8],
            Self::Enter => [0, 0, 0x28, 0, 0, 0, 0, 0],
            Self::Escape => [0, 0, 0x29, 0, 0, 0, 0, 0],
            Self::Backspace => [0, 0, 0x2A, 0, 0, 0, 0, 0],
            // Left Ctrl (0x01) + Left GUI (0x08) + 'O' (0x12).
            Self::ToggleOsk => [0x09, 0, 0x12, 0, 0, 0, 0, 0],
        }
    }

    /// Emits a key press with modifier bytes ordered before the main key.
    fn push_press(self, out: &mut KeyEvents) {
        let report = self.to_hid_report();
        if report[0] != 0 && report[2] != 0 {
            out.push([report[0], 0, 0, 0, 0, 0, 0, 0]);
        }
        out.push(report);
    }

    /// Emits a key release with the main key released before modifier bytes.
    fn push_release(self, out: &mut KeyEvents) {
        let report = self.to_hid_report();
        if report[0] != 0 && report[2] != 0 {
            out.push([report[0], 0, 0, 0, 0, 0, 0, 0]);
        }
        out.push([0; 8]);
    }
}

/// Inline buffer of up to four 8-byte HID keyboard reports emitted on one tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyEvents {
    reports: [[u8; 8]; 4],
    len: u8,
}

impl KeyEvents {
    pub fn push(&mut self, report: [u8; 8]) {
        if (self.len as usize) < self.reports.len() {
            self.reports[self.len as usize] = report;
            self.len += 1;
        }
    }

    pub fn as_slice(&self) -> &[[u8; 8]] {
        &self.reports[..self.len as usize]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Output produced by one poll tick of a single controller at sign-in/lock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignInStep {
    pub xbox_buttons: u64,
    pub xbox_axes: [i16; 6],
    pub mouse_motion: [i16; 2],
    pub mouse_buttons: u8,
    pub keys: KeyEvents,
    pub rumble: Option<(u16, u16, u32)>,
    pub warm_hid: bool,
}

fn signin_layout() -> Layout {
    let mut layout = Layout::default();
    let mut right_pad = Axis::stock(5);
    right_pad.target = Target::Mouse;
    let _ = layout.set_axis(0, 5, right_pad);
    layout
}

fn next_key_press(rising: u64, pin_mode: bool) -> Option<(u32, SignInKey)> {
    const ALWAYS_KEYS: [(u32, SignInKey); 4] = [
        (BIT_QUICK, SignInKey::ToggleOsk),
        (BIT_L4, SignInKey::Backspace),
        (BIT_R5, SignInKey::Enter),
        (BIT_L5, SignInKey::Escape),
    ];
    for &(bit, key) in &ALWAYS_KEYS {
        if (rising & (1u64 << bit)) != 0 {
            return Some((bit, key));
        }
    }
    if !pin_mode {
        return None;
    }
    const PIN_KEYS: [(u32, SignInKey); 13] = [
        (BIT_UP, SignInKey::Digit(1)),
        (BIT_RIGHT, SignInKey::Digit(2)),
        (BIT_DOWN, SignInKey::Digit(3)),
        (BIT_LEFT, SignInKey::Digit(4)),
        (BIT_Y, SignInKey::Digit(5)),
        (BIT_B, SignInKey::Digit(6)),
        (BIT_A, SignInKey::Digit(7)),
        (BIT_X, SignInKey::Digit(8)),
        (BIT_LB, SignInKey::Digit(9)),
        (BIT_RB, SignInKey::Digit(0)),
        (BIT_LT, SignInKey::Backspace),
        (BIT_RT, SignInKey::Enter),
        (BIT_START, SignInKey::Enter),
    ];
    for &(bit, key) in &PIN_KEYS {
        if (rising & (1u64 << bit)) != 0 {
            return Some((bit, key));
        }
    }
    None
}

/// Per-slot sign-in controller state combining stock Xbox 360 output, Right
/// Trackpad mouse motion/click, `Quick` OSK toggle, and toggleable Direct PIN Mode.
pub struct SignInPad {
    mapper: Mapper,
    gate: Gate,
    pin_mode: bool,
    trigger_down: [bool; 2],
    prev_digital: u64,
    held_key: Option<(u32, SignInKey)>,
}

impl SignInPad {
    pub fn new(initial: &Frame) -> Self {
        Self {
            mapper: Mapper::from_layout(&signin_layout()),
            gate: Gate::at(initial),
            pin_mode: false,
            trigger_down: [false; 2],
            prev_digital: 0,
            held_key: None,
        }
    }

    pub const fn sampling() -> Sampling {
        Sampling {
            sticks: [false, false],
            pads: [false, true],
            gyro: false,
        }
    }

    pub fn is_pin_mode(&self) -> bool {
        self.pin_mode
    }

    pub fn step(&mut self, frame: Frame, ms: u64) -> SignInStep {
        let (filtered, modifiers) = self.gate.filter(&mut self.mapper, frame, ms);
        let sample = self.mapper.update(&filtered, modifiers, ms);

        for side in 0..2 {
            let raw = filtered.axes[4 + side];
            self.trigger_down[side] = if self.trigger_down[side] {
                raw >= TRIGGER_RELEASE_THRESHOLD
            } else {
                raw >= TRIGGER_PRESS_THRESHOLD
            };
        }

        let digital = (filtered.buttons & ((1u64 << 22) - 1))
            | (u64::from(self.trigger_down[0]) << BIT_LT)
            | (u64::from(self.trigger_down[1]) << BIT_RT);
        let rising = digital & !self.prev_digital;
        self.prev_digital = digital;

        let was_pin_mode = self.pin_mode;
        let mut keys = KeyEvents::default();
        let mut rumble = None;

        let mode_toggled = (rising & (1u64 << BIT_LPAD_CLICK)) != 0;
        let exit_by_back = self.pin_mode && (rising & (1u64 << BIT_BACK)) != 0;

        if mode_toggled || exit_by_back {
            self.pin_mode = if exit_by_back { false } else { !self.pin_mode };
            if let Some((_, prev)) = self.held_key.take() {
                prev.push_release(&mut keys);
            }
            if self.pin_mode {
                rumble = Some((0x5000, 0x7000, 90));
            } else {
                self.mapper = Mapper::from_layout(&signin_layout());
                self.gate = Gate::at(&frame);
                self.trigger_down = [false; 2];
                self.prev_digital = 0;
                rumble = Some((0x2800, 0x3000, 45));
            }
        } else {
            if let Some((bit, prev)) = self.held_key
                && (digital & (1u64 << bit)) == 0
            {
                self.held_key = None;
                prev.push_release(&mut keys);
            }
            if let Some((bit, key)) = next_key_press(rising, self.pin_mode) {
                if let Some((_, prev)) = self.held_key.take() {
                    prev.push_release(&mut keys);
                }
                self.held_key = Some((bit, key));
                key.push_press(&mut keys);
                rumble = Some((0x1800, 0x2800, 22));
            }
        }

        let suppress_xbox = was_pin_mode || self.pin_mode;
        let mouse_motion = [
            sample.motion[0].clamp(-32_767, 32_767) as i16,
            sample.motion[1].clamp(-32_767, 32_767) as i16,
        ];
        let mouse_click_mask = (1u64 << BIT_RPAD_CLICK)
            | (1u64 << BIT_R4)
            | if suppress_xbox { 0 } else { 1u64 << BIT_RT };
        let mouse_buttons = u8::from((digital & mouse_click_mask) != 0);

        let (xbox_buttons, xbox_axes) = if suppress_xbox {
            (0, [0; 6])
        } else {
            let mut axes = sample.axes;
            // Drive Xbox Left Stick from D-pad so D-pad moves Windows 11's native
            // PIN selection highlight box instead of typing digits 1/2/3/4 directly.
            let dpad_x = i16::from((digital & (1u64 << BIT_RIGHT)) != 0)
                - i16::from((digital & (1u64 << BIT_LEFT)) != 0);
            let dpad_y = i16::from((digital & (1u64 << BIT_DOWN)) != 0)
                - i16::from((digital & (1u64 << BIT_UP)) != 0);
            if dpad_x != 0 {
                axes[0] = dpad_x * i16::MAX;
            }
            if dpad_y != 0 {
                axes[1] = dpad_y * i16::MAX;
            }
            axes[5] = 0; // R2 left-clicks mouse instead of typing '6' via Xbox RT.
            (sample.buttons & !XBOX_SUPPRESSED_SIGNIN, axes)
        };

        let warm_hid = self.pin_mode
            || mouse_motion != [0, 0]
            || mouse_buttons != 0
            || !keys.is_empty()
            || filtered.pads[1].is_some()
            || (filtered.buttons & (1u64 << BIT_RPAD_TOUCH)) != 0;

        SignInStep {
            xbox_buttons,
            xbox_axes,
            mouse_motion,
            mouse_buttons,
            keys,
            rumble,
            warm_hid,
        }
    }
}

/// Merges mouse button state across all controller slots into a single
/// 5-byte relative HID mouse report `[buttons, dx_lo, dx_hi, dy_lo, dy_hi]`.
#[derive(Default)]
pub struct SignInDesktopMerger {
    slot_buttons: [u8; SLOTS],
    last_sent_buttons: u8,
}

impl SignInDesktopMerger {
    pub fn step_mouse(&mut self, slot: usize, buttons: u8, motion: [i16; 2]) -> Option<[u8; 5]> {
        self.slot_buttons[slot] = buttons;
        let merged = self.slot_buttons.iter().fold(0u8, |acc, &b| acc | b);
        if motion == [0, 0] && merged == self.last_sent_buttons {
            return None;
        }
        self.last_sent_buttons = merged;
        let dx = motion[0].to_le_bytes();
        let dy = motion[1].to_le_bytes();
        Some([merged, dx[0], dx[1], dy[0], dy[1]])
    }

    pub fn disconnect(&mut self, slot: usize) -> Option<[u8; 5]> {
        self.step_mouse(slot, 0, [0, 0])
    }

    pub fn invalidate_sent(&mut self) {
        self.last_sent_buttons = 0;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Shared per-session coordinator owning `SignInPad` slots, mouse button
/// merging, and on-demand loopback Composite HID (`bus 2-1`).
#[cfg(windows)]
#[derive(Default)]
pub(crate) struct SignInHost {
    pads: [Option<SignInPad>; SLOTS],
    merge: SignInDesktopMerger,
    hid: Option<crate::windows_output::SignInHid>,
    hid_backoff_until: u64,
}

#[cfg(windows)]
impl SignInHost {
    pub(crate) fn step(
        &mut self,
        slot: usize,
        frame: Frame,
        ms: u64,
    ) -> (u64, [i16; 6], Option<(u16, u16, u32)>) {
        let pad = self.pads[slot].get_or_insert_with(|| SignInPad::new(&frame));
        let step = pad.step(frame, ms);

        if step.warm_hid && self.hid.is_none() && ms >= self.hid_backoff_until {
            match crate::windows_output::SignInHid::new() {
                Ok(hid) => self.hid = Some(hid),
                Err(_) => self.hid_backoff_until = ms.saturating_add(2000),
            }
        }

        let pending_mouse = self
            .merge
            .step_mouse(slot, step.mouse_buttons, step.mouse_motion);
        if let Some(hid) = self.hid.as_mut() {
            if let Some(mouse_report) = pending_mouse
                && hid.submit_mouse(mouse_report).is_err()
            {
                self.hid = None;
                self.hid_backoff_until = ms.saturating_add(2000);
                self.merge.invalidate_sent();
            }
        } else {
            self.merge.invalidate_sent();
        }

        for &key_report in step.keys.as_slice() {
            if let Some(hid) = self.hid.as_mut() {
                if hid.submit_key(key_report).is_err() {
                    self.hid = None;
                    self.hid_backoff_until = ms.saturating_add(2000);
                    break;
                }
            } else {
                break;
            }
        }

        (step.xbox_buttons, step.xbox_axes, step.rumble)
    }

    pub(crate) fn is_pin_mode(&self, slot: usize) -> bool {
        self.pads[slot].as_ref().is_some_and(SignInPad::is_pin_mode)
    }

    pub(crate) fn disconnect_slot(&mut self, slot: usize, ms: u64) {
        self.pads[slot] = None;
        let release = self.merge.disconnect(slot);
        if let Some(hid) = self.hid.as_mut() {
            if let Some(release) = release
                && hid.submit_mouse(release).is_err()
            {
                self.hid = None;
                self.hid_backoff_until = ms.saturating_add(2000);
                self.merge.invalidate_sent();
            }
        } else {
            self.merge.invalidate_sent();
        }
    }

    pub(crate) fn poll_hid(&mut self, ms: u64) {
        if let Some(hid) = self.hid.as_mut()
            && hid.poll().is_err()
        {
            self.hid = None;
            self.hid_backoff_until = ms.saturating_add(2000);
        }
    }

    pub(crate) fn reset(&mut self) {
        self.pads = Default::default();
        self.merge.reset();
        self.hid = None;
        self.hid_backoff_until = 0;
    }

    pub(crate) fn drop_hid_preserving_backoff(&mut self) {
        self.merge.reset();
        self.hid = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::INPUTS;

    #[test]
    fn button_bits_align_with_layout_inputs() {
        assert_eq!(INPUTS[BIT_A as usize], "a");
        assert_eq!(INPUTS[BIT_B as usize], "b");
        assert_eq!(INPUTS[BIT_X as usize], "x");
        assert_eq!(INPUTS[BIT_Y as usize], "y");
        assert_eq!(INPUTS[BIT_LB as usize], "lb");
        assert_eq!(INPUTS[BIT_RB as usize], "rb");
        assert_eq!(INPUTS[BIT_BACK as usize], "back");
        assert_eq!(INPUTS[BIT_START as usize], "start");
        assert_eq!(INPUTS[BIT_UP as usize], "up");
        assert_eq!(INPUTS[BIT_DOWN as usize], "down");
        assert_eq!(INPUTS[BIT_LEFT as usize], "left");
        assert_eq!(INPUTS[BIT_RIGHT as usize], "right");
        assert_eq!(INPUTS[BIT_R4 as usize], "r4");
        assert_eq!(INPUTS[BIT_L4 as usize], "l4");
        assert_eq!(INPUTS[BIT_R5 as usize], "r5");
        assert_eq!(INPUTS[BIT_L5 as usize], "l5");
        assert_eq!(INPUTS[BIT_QUICK as usize], "quick");
        assert_eq!(INPUTS[BIT_RPAD_CLICK as usize], "rpad-click");
        assert_eq!(INPUTS[BIT_LPAD_CLICK as usize], "lpad-click");
        assert_eq!(INPUTS[BIT_RPAD_TOUCH as usize], "rpad-touch");

        assert_eq!(crate::actions::IDS[11], "guide");
        assert_eq!(crate::actions::IDS[12], "up");
        assert_eq!(crate::actions::IDS[13], "down");
        assert_eq!(crate::actions::IDS[14], "left");
        assert_eq!(crate::actions::IDS[15], "right");
        assert_eq!(crate::actions::IDS[16], "lt");
        assert_eq!(crate::actions::IDS[17], "rt");
    }

    #[test]
    fn dpad_navigates_left_stick_highlight_without_dpad_bits() {
        let mut pad = SignInPad::new(&Frame::default());
        for (button, expected_x, expected_y) in [
            (BIT_UP, 0, -i16::MAX),
            (BIT_DOWN, 0, i16::MAX),
            (BIT_LEFT, -i16::MAX, 0),
            (BIT_RIGHT, i16::MAX, 0),
        ] {
            let step = pad.step(
                Frame {
                    buttons: 1 << button,
                    axes: [1_500, -2_500, 0, 0, 0, 0],
                    ..Frame::default()
                },
                10,
            );
            assert_eq!(step.xbox_buttons, 0);
            assert_eq!(
                step.xbox_axes[0],
                if expected_x != 0 { expected_x } else { 1_500 }
            );
            assert_eq!(
                step.xbox_axes[1],
                if expected_y != 0 { expected_y } else { -2_500 }
            );
            assert!(!step.warm_hid);
            let _ = pad.step(Frame::default(), 20);
        }

        // Opposing D-pad directions cancel out and fall back to physical Left Stick.
        let opposing = pad.step(
            Frame {
                buttons: (1 << BIT_LEFT) | (1 << BIT_RIGHT),
                axes: [6_000, -7_000, 0, 0, 0, 0],
                ..Frame::default()
            },
            30,
        );
        assert_eq!(opposing.xbox_buttons, 0);
        assert_eq!(opposing.xbox_axes[0], 6_000);
        assert_eq!(opposing.xbox_axes[1], -7_000);

        // Neutral D-pad preserves physical Left Stick.
        let stick = pad.step(
            Frame {
                axes: [-9_000, 11_000, 0, 0, 0, 0],
                ..Frame::default()
            },
            40,
        );
        assert_eq!(stick.xbox_axes[0], -9_000);
        assert_eq!(stick.xbox_axes[1], 11_000);
    }

    #[test]
    fn r2_left_clicks_mouse_and_guide_is_suppressed_at_signin() {
        let mut pad = SignInPad::new(&Frame::default());
        let r2_press = pad.step(
            Frame {
                axes: [0, 0, 0, 0, 0, 20_000],
                ..Frame::default()
            },
            10,
        );
        assert_eq!(r2_press.mouse_buttons, 1);
        assert!(r2_press.warm_hid);
        assert_eq!(r2_press.xbox_axes[5], 0);
        assert_eq!(r2_press.xbox_buttons & BIT_XBOX_RT, 0);

        // Hysteresis keeps left click held above release threshold (12_288).
        let r2_hold = pad.step(
            Frame {
                axes: [0, 0, 0, 0, 0, 14_000],
                ..Frame::default()
            },
            20,
        );
        assert_eq!(r2_hold.mouse_buttons, 1);
        assert_eq!(r2_hold.xbox_axes[5], 0);

        // Below release threshold releases left click.
        let r2_rel = pad.step(
            Frame {
                axes: [0, 0, 0, 0, 0, 10_000],
                ..Frame::default()
            },
            30,
        );
        assert_eq!(r2_rel.mouse_buttons, 0);
        assert_eq!(r2_rel.xbox_axes[5], 0);

        // Steam / Guide button (input bit 10) never emits Xbox Guide at sign-in.
        assert_eq!(INPUTS[10], "guide");
        let guide = pad.step(
            Frame {
                buttons: 1 << 10,
                ..Frame::default()
            },
            40,
        );
        assert_eq!(guide.xbox_buttons, 0);
        assert_eq!(guide.mouse_buttons, 0);
    }

    #[test]
    fn stock_xbox_passes_through_until_pin_mode() {
        let mut pad = SignInPad::new(&Frame::default());
        let step = pad.step(
            Frame {
                buttons: 1 << BIT_A,
                axes: [12_000, -4_000, 0, 0, 30_000, 0],
                ..Frame::default()
            },
            10,
        );
        assert_eq!(step.xbox_buttons, 1 << 1);
        assert_eq!(step.xbox_axes[0], 12_000);
        assert_eq!(step.xbox_axes[4], 30_000);
        assert!(!step.warm_hid);
        assert!(step.keys.is_empty());
    }

    #[test]
    fn right_trackpad_swipe_and_click_emit_mouse_without_affecting_xbox() {
        let mut pad = SignInPad::new(&Frame::default());
        let touch1 = pad.step(
            Frame {
                buttons: 1 << BIT_RPAD_TOUCH,
                pads: [None, Some((0.20, 0.50))],
                ..Frame::default()
            },
            10,
        );
        assert!(touch1.warm_hid);
        assert_eq!(touch1.mouse_motion, [0, 0]);
        assert_eq!(touch1.xbox_buttons, 0);

        let swipe = pad.step(
            Frame {
                buttons: (1 << BIT_RPAD_TOUCH) | (1 << BIT_RPAD_CLICK),
                pads: [None, Some((0.55, 0.45))],
                ..Frame::default()
            },
            20,
        );
        assert!(swipe.mouse_motion[0] > 0);
        assert_eq!(swipe.mouse_buttons, 1);
        assert_eq!(swipe.xbox_buttons, 0);

        let r4_click = pad.step(
            Frame {
                buttons: 1 << BIT_R4,
                ..Frame::default()
            },
            30,
        );
        assert_eq!(r4_click.mouse_buttons, 1);
        assert_eq!(r4_click.xbox_buttons, 0);

        let release = pad.step(Frame::default(), 40);
        assert_eq!(release.mouse_buttons, 0);
    }

    #[test]
    fn quick_and_grips_emit_allowed_keys_only() {
        let mut pad = SignInPad::new(&Frame::default());

        let osk_down = pad.step(
            Frame {
                buttons: 1 << BIT_QUICK,
                ..Frame::default()
            },
            10,
        );
        assert_eq!(
            osk_down.keys.as_slice(),
            &[[0x09, 0, 0, 0, 0, 0, 0, 0], [0x09, 0, 0x12, 0, 0, 0, 0, 0]]
        );
        assert!(osk_down.warm_hid);
        assert_eq!(osk_down.xbox_buttons, 0);

        let osk_up = pad.step(Frame::default(), 20);
        assert_eq!(
            osk_up.keys.as_slice(),
            &[[0x09, 0, 0, 0, 0, 0, 0, 0], [0; 8]]
        );

        for (bit, expected) in [
            (BIT_L4, SignInKey::Backspace),
            (BIT_R5, SignInKey::Enter),
            (BIT_L5, SignInKey::Escape),
        ] {
            let down = pad.step(
                Frame {
                    buttons: 1 << bit,
                    ..Frame::default()
                },
                30,
            );
            assert_eq!(down.keys.as_slice(), &[expected.to_hid_report()]);
            let up = pad.step(Frame::default(), 40);
            assert_eq!(up.keys.as_slice(), &[[0; 8]]);
        }
    }

    #[test]
    fn pin_mode_maps_all_digits_edits_and_exits_cleanly() {
        let mut pad = SignInPad::new(&Frame::default());
        let enter_pin = pad.step(
            Frame {
                buttons: 1 << BIT_LPAD_CLICK,
                ..Frame::default()
            },
            10,
        );
        assert!(pad.is_pin_mode());
        assert!(enter_pin.warm_hid);
        assert!(enter_pin.rumble.is_some());
        let _ = pad.step(Frame::default(), 20);

        let digit_buttons = [
            (BIT_UP, b'1', 0x1E),
            (BIT_RIGHT, b'2', 0x1F),
            (BIT_DOWN, b'3', 0x20),
            (BIT_LEFT, b'4', 0x21),
            (BIT_Y, b'5', 0x22),
            (BIT_B, b'6', 0x23),
            (BIT_A, b'7', 0x24),
            (BIT_X, b'8', 0x25),
            (BIT_LB, b'9', 0x26),
            (BIT_RB, b'0', 0x27),
        ];
        let mut ms = 30;
        for &(bit, _digit, usage) in &digit_buttons {
            let press = pad.step(
                Frame {
                    buttons: 1 << bit,
                    axes: [20_000, 0, 0, 0, 0, 0],
                    ..Frame::default()
                },
                ms,
            );
            ms += 10;
            assert_eq!(press.xbox_buttons, 0);
            assert_eq!(press.xbox_axes, [0; 6]);
            assert_eq!(press.keys.as_slice(), &[[0, 0, usage, 0, 0, 0, 0, 0]]);
            assert!(press.rumble.is_some());

            let rel = pad.step(Frame::default(), ms);
            ms += 10;
            assert_eq!(rel.keys.as_slice(), &[[0; 8]]);
        }

        // LT -> Backspace, RT & Start -> Enter with trigger hysteresis.
        let lt_press = pad.step(
            Frame {
                axes: [0, 0, 0, 0, 20_000, 0],
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert_eq!(
            lt_press.keys.as_slice(),
            &[SignInKey::Backspace.to_hid_report()]
        );
        let lt_hold_mid = pad.step(
            Frame {
                axes: [0, 0, 0, 0, 14_000, 0],
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert!(lt_hold_mid.keys.is_empty());
        let lt_rel = pad.step(Frame::default(), ms);
        ms += 10;
        assert_eq!(lt_rel.keys.as_slice(), &[[0; 8]]);

        let rt_press = pad.step(
            Frame {
                axes: [0, 0, 0, 0, 0, 20_000],
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert_eq!(
            rt_press.keys.as_slice(),
            &[SignInKey::Enter.to_hid_report()]
        );
        assert_eq!(rt_press.mouse_buttons, 0);
        let _ = pad.step(Frame::default(), ms);
        ms += 10;

        // Rolling from Digit(1) directly to Start without releasing Digit(1) first
        // emits break followed by Enter in one tick.
        let d1 = pad.step(
            Frame {
                buttons: 1 << BIT_UP,
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert_eq!(d1.keys.as_slice(), &[SignInKey::Digit(1).to_hid_report()]);
        let overlap = pad.step(
            Frame {
                buttons: (1 << BIT_UP) | (1 << BIT_START),
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert_eq!(
            overlap.keys.as_slice(),
            &[[0; 8], SignInKey::Enter.to_hid_report()]
        );

        // Exiting PIN mode via Back releases held key and suppresses Back until released.
        let exit = pad.step(
            Frame {
                buttons: (1 << BIT_START) | (1 << BIT_BACK),
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert!(!pad.is_pin_mode());
        assert_eq!(exit.xbox_buttons, 0);
        assert_eq!(exit.keys.as_slice(), &[[0; 8]]);
        assert!(exit.rumble.is_some());

        let still_held = pad.step(
            Frame {
                buttons: 1 << BIT_BACK,
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert_eq!(still_held.xbox_buttons, 0);

        let _ = pad.step(Frame::default(), ms);
        ms += 10;
        let fresh_back = pad.step(
            Frame {
                buttons: 1 << BIT_BACK,
                ..Frame::default()
            },
            ms,
        );
        assert_eq!(fresh_back.xbox_buttons, 1 << 9);
    }

    #[test]
    fn initial_held_buttons_and_pads_are_gated_at_entry() {
        let initial = Frame {
            buttons: (1 << BIT_LPAD_CLICK)
                | (1 << BIT_QUICK)
                | (1 << BIT_RPAD_TOUCH)
                | (1 << BIT_UP),
            axes: [0, 0, 0, 0, 0, 25_000],
            pads: [None, Some((0.5, 0.5))],
            ..Frame::default()
        };
        let mut pad = SignInPad::new(&initial);
        let first = pad.step(initial, 10);
        assert!(!pad.is_pin_mode());
        assert_eq!(first.xbox_axes, [0; 6]);
        assert_eq!(first.mouse_buttons, 0);
        assert!(first.keys.is_empty());
        assert!(!first.warm_hid);
    }

    #[test]
    fn strict_security_whitelist_never_emits_shift_or_alt() {
        let mut variants: Vec<SignInKey> = (0..=9).map(SignInKey::Digit).collect();
        variants.extend([
            SignInKey::Backspace,
            SignInKey::Enter,
            SignInKey::Escape,
            SignInKey::ToggleOsk,
        ]);

        for key in variants {
            let report = key.to_hid_report();
            let mods = report[0];
            let usage = report[2];
            // Never set Left/Right Shift (0x22) or Left/Right Alt (0x44).
            assert_eq!(mods & 0x66, 0, "forbidden modifier in {key:?}");
            match key {
                SignInKey::ToggleOsk => {
                    assert_eq!(mods, 0x09);
                    assert_eq!(usage, 0x12);
                }
                _ => {
                    assert_eq!(mods, 0x00);
                    assert!(
                        (0x1E..=0x2A).contains(&usage),
                        "unexpected usage 0x{usage:02x} for {key:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn desktop_merger_preserves_multi_slot_buttons_and_disconnect_release() {
        let sampling = SignInPad::sampling();
        assert_eq!(sampling.pads, [false, true]);
        assert!(!sampling.gyro && sampling.sticks == [false, false]);

        let mut merge = SignInDesktopMerger::default();
        assert_eq!(merge.step_mouse(0, 0, [0, 0]), None);
        assert_eq!(merge.step_mouse(0, 1, [4, -2]), Some([1, 4, 0, 0xFE, 0xFF]));
        assert_eq!(merge.step_mouse(1, 1, [0, 0]), None);
        // Slot 0 releases while slot 1 still holds left click -> remains held.
        assert_eq!(merge.step_mouse(0, 0, [0, 0]), None);
        // Slot 1 disconnects -> left click releases.
        assert_eq!(merge.disconnect(1), Some([0, 0, 0, 0, 0]));

        assert_eq!(merge.step_mouse(0, 1, [0, 0]), Some([1, 0, 0, 0, 0]));
        // After a failed HID submit, invalidate_sent re-emits the held button
        // on the next tick without requiring the user to release R2 first.
        merge.invalidate_sent();
        assert_eq!(merge.step_mouse(0, 1, [0, 0]), Some([1, 0, 0, 0, 0]));
        assert_eq!(merge.step_mouse(0, 1, [0, 0]), None);
        merge.reset();
        assert_eq!(merge.step_mouse(0, 1, [0, 0]), Some([1, 0, 0, 0, 0]));
    }
}
