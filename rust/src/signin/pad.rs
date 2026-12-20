//! Fixed mouse and keyboard controls for Windows sign-in. Never load user
//! profiles or send gamepad reports on the secure desktop. Windows interprets
//! those reports as requests for its controller-specific PIN keypad.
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
#[cfg(test)]
const BIT_RPAD_TOUCH: u32 = 31;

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
    pub mouse_motion: [i16; 2],
    pub mouse_buttons: u8,
    pub keys: KeyEvents,
    pub rumble: Option<(u16, u16, u32)>,
    pub pin_mode: bool,
}

fn signin_layout() -> Layout {
    let mut layout = Layout::default();
    for (index, deadzone) in [(0, 18), (5, 4)] {
        let axis = Axis {
            target: Target::Mouse,
            deadzone,
            ..Axis::stock(index)
        };
        layout.set_axis(0, index, axis).expect("valid pointer axis");
    }
    layout
}

fn next_key_press(rising: u64, pin_mode: bool) -> Option<SignInKey> {
    const ALWAYS_KEYS: [(u32, SignInKey); 4] = [
        (BIT_QUICK, SignInKey::ToggleOsk),
        (BIT_L4, SignInKey::Backspace),
        (BIT_R5, SignInKey::Enter),
        (BIT_L5, SignInKey::Escape),
    ];
    for &(bit, key) in &ALWAYS_KEYS {
        if (rising & (1u64 << bit)) != 0 {
            return Some(key);
        }
    }
    if !pin_mode {
        return if rising & (1 << BIT_B | 1 << BIT_BACK) != 0 {
            Some(SignInKey::Escape)
        } else if rising & (1 << BIT_START) != 0 {
            Some(SignInKey::Enter)
        } else {
            None
        };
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
            return Some(key);
        }
    }
    None
}

/// Held inputs are gated on entry and when leaving Direct PIN mode.
pub struct SignInPad {
    mapper: Mapper,
    gate: Gate,
    pin_mode: bool,
    trigger_down: [bool; 2],
    prev_digital: u64,
}

impl SignInPad {
    pub fn new(initial: &Frame) -> Self {
        Self {
            mapper: Mapper::from_layout(&signin_layout()),
            gate: Gate::at(initial),
            pin_mode: false,
            trigger_down: [false; 2],
            prev_digital: 0,
        }
    }

    pub const fn sampling() -> Sampling {
        Sampling {
            sticks: [true, false],
            pads: [false, true],
            gyro: false,
        }
    }

    #[cfg(test)]
    pub fn is_pin_mode(&self) -> bool {
        self.pin_mode
    }

    pub fn step(&mut self, frame: Frame, ms: u64) -> SignInStep {
        let (mut filtered, modifiers) = self.gate.filter(&mut self.mapper, frame, ms);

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
            if self.pin_mode {
                rumble = Some((0x5000, 0x7000, 90));
            } else {
                self.mapper = Mapper::from_layout(&signin_layout());
                self.gate = Gate::at(&frame);
                self.trigger_down = [false; 2];
                self.prev_digital = 0;
                rumble = Some((0x2800, 0x3000, 45));
            }
        } else if let Some(key) = next_key_press(rising, self.pin_mode) {
            // A single complete tap prevents a held button from repeating a PIN
            // digit or leaving Ctrl/Win down during a disconnect or unlock.
            key.push_press(&mut keys);
            key.push_release(&mut keys);
            rumble = Some((0x1800, 0x2800, 22));
        }

        let direct = was_pin_mode || self.pin_mode;
        if !direct {
            // Feed the D-pad through the stick's time-based pointer path.
            // Partial deflection gives finer movement than a full stick tilt.
            for (axis, minus, plus) in [(0, BIT_LEFT, BIT_RIGHT), (1, BIT_UP, BIT_DOWN)] {
                let direction =
                    i16::from(digital & (1 << plus) != 0) - i16::from(digital & (1 << minus) != 0);
                if direction != 0 {
                    filtered.axes[axis] = direction * 18_000;
                }
            }
        }
        let sample = self.mapper.update(&filtered, modifiers, ms);
        let mouse_motion = [
            sample.motion[0].clamp(-32_767, 32_767) as i16,
            sample.motion[1].clamp(-32_767, 32_767) as i16,
        ];
        let mouse_click_mask = (1u64 << BIT_RPAD_CLICK)
            | (1u64 << BIT_R4)
            | if direct {
                0
            } else {
                (1 << BIT_RT) | (1 << BIT_A)
            };
        let mouse_buttons = u8::from((digital & mouse_click_mask) != 0);

        SignInStep {
            mouse_motion,
            mouse_buttons,
            keys,
            rumble,
            pin_mode: direct,
        }
    }
}

/// Merges mouse button state across all controller slots into a single
/// 5-byte relative HID mouse report `[buttons, dx_lo, dx_hi, dy_lo, dy_hi]`.
#[derive(Default)]
pub struct SignInDesktopMerger {
    slot_buttons: [u8; SLOTS],
    last_sent_buttons: u8,
    keyboard_requested: bool,
}

impl SignInDesktopMerger {
    /// Windows exposes a toggle, not an "open" command. Ask for the standard
    /// keyboard once per lock, after the first completed click. Never inspect
    /// the focused field or repeat the toggle on subsequent keyboard clicks.
    pub fn merge(&mut self, slot: usize, step: &mut SignInStep) -> Option<[u8; 5]> {
        let was_down = self.last_sent_buttons != 0;
        let report = self.step_mouse(slot, step.mouse_buttons, step.mouse_motion);
        if step
            .keys
            .as_slice()
            .contains(&SignInKey::ToggleOsk.to_hid_report())
        {
            self.keyboard_requested = true;
        } else if !self.keyboard_requested
            && was_down
            && self.last_sent_buttons == 0
            && !step.pin_mode
            && step.keys.is_empty()
        {
            SignInKey::ToggleOsk.push_press(&mut step.keys);
            SignInKey::ToggleOsk.push_release(&mut step.keys);
            self.keyboard_requested = true;
        }
        report
    }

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
/// merging, and one pre-connected loopback composite HID (`bus 2-1`).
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
    pub(crate) fn step(&mut self, slot: usize, frame: Frame, ms: u64) -> Option<(u16, u16, u32)> {
        let pad = self.pads[slot].get_or_insert_with(|| SignInPad::new(&frame));
        let mut step = pad.step(frame, ms);

        if self.hid.is_none() && ms >= self.hid_backoff_until {
            match crate::windows_output::SignInHid::new() {
                Ok(hid) => self.hid = Some(hid),
                Err(_) => self.hid_backoff_until = ms.saturating_add(2000),
            }
        }

        if let Some(hid) = self.hid.as_mut() {
            let mouse = self.merge.merge(slot, &mut step);
            if mouse.is_some_and(|report| hid.submit_mouse(report).is_err())
                || (!step.keys.is_empty() && hid.submit_keys(step.keys.as_slice()).is_err())
            {
                self.hid = None;
                self.hid_backoff_until = ms.saturating_add(2000);
                // A reconnect doesn't mean the keyboard was closed.
                self.merge.invalidate_sent();
            }
        }

        step.rumble
    }

    pub(crate) fn disconnect_slot(&mut self, slot: usize, ms: u64) {
        if self.pads[slot].take().is_none() {
            return;
        }
        if self.pads.iter().all(Option::is_none) {
            self.hid = None;
            self.merge.invalidate_sent();
        }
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
    }

    #[test]
    fn stick_and_dpad_move_pointer_without_typing() {
        for (bit, axis, sign) in [
            (BIT_UP, 1, -1),
            (BIT_DOWN, 1, 1),
            (BIT_LEFT, 0, -1),
            (BIT_RIGHT, 0, 1),
        ] {
            let mut pad = SignInPad::new(&Frame::default());
            pad.step(Frame::default(), 1);
            let held = Frame {
                buttons: 1 << bit,
                ..Default::default()
            };
            pad.step(held, 10);
            let step = pad.step(held, 30);
            assert_eq!(step.mouse_motion[axis].signum(), sign);
            assert!(step.keys.is_empty());
            let stick = Frame {
                axes: [24_000, 0, 0, 0, 0, 0],
                ..Default::default()
            };
            pad.step(stick, 40);
            assert!(pad.step(stick, 60).mouse_motion[0] > 0);
        }
    }

    fn expect_osk(keys: KeyEvents) {
        let mods = [0x09, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            keys.as_slice(),
            &[mods, SignInKey::ToggleOsk.to_hid_report(), mods, [0; 8]]
        );
    }

    #[test]
    fn first_click_requests_keyboard_once_per_session_on_release() {
        for click in [BIT_A, BIT_RPAD_CLICK, BIT_R4, BIT_RT] {
            let mut merge = SignInDesktopMerger::default();
            let mut pad = SignInPad::new(&Frame::default());
            let mut held = Frame::default();
            if click == BIT_RT {
                held.axes[5] = 24_000;
            } else {
                held.buttons = 1 << click;
            }
            let mut down = pad.step(held, 1);
            assert_eq!(merge.merge(0, &mut down).unwrap()[0], 1);
            assert!(down.keys.is_empty());
            let mut up = pad.step(Frame::default(), 2);
            assert_eq!(merge.merge(0, &mut up).unwrap()[0], 0);
            expect_osk(up.keys);
            // Selecting keys on the keyboard, even from another pad, must
            // never close it. A new lock can request the keyboard again.
            merge.merge(1, &mut pad.step(held, 3));
            let mut other = pad.step(Frame::default(), 4);
            merge.merge(1, &mut other);
            assert!(other.keys.is_empty());
            merge.reset();
            merge.merge(0, &mut pad.step(held, 5));
            let mut again = pad.step(Frame::default(), 6);
            merge.merge(0, &mut again);
            expect_osk(again.keys);
        }
    }

    #[test]
    fn quick_preempts_automatic_keyboard_and_disconnect_is_not_a_click() {
        let mut merge = SignInDesktopMerger::default();
        let mut pad = SignInPad::new(&Frame::default());
        let held = Frame {
            buttons: 1 << BIT_A,
            ..Default::default()
        };
        merge.merge(0, &mut pad.step(held, 1));
        assert_eq!(merge.disconnect(0), Some([0; 5]));
        assert!(!merge.keyboard_requested);
        let quick = Frame {
            buttons: 1 << BIT_QUICK,
            ..Default::default()
        };
        let mut request = pad.step(quick, 2);
        merge.merge(0, &mut request);
        expect_osk(request.keys);
        assert!(pad.step(quick, 700).keys.is_empty());
        merge.merge(0, &mut pad.step(held, 710));
        let mut up = pad.step(Frame::default(), 720);
        merge.merge(0, &mut up);
        assert!(up.keys.is_empty());
    }

    #[test]
    fn right_trackpad_swipe_and_click_emit_mouse() {
        let mut pad = SignInPad::new(&Frame::default());
        let touch1 = pad.step(
            Frame {
                buttons: 1 << BIT_RPAD_TOUCH,
                pads: [None, Some((0.20, 0.50))],
                ..Frame::default()
            },
            10,
        );
        assert_eq!(touch1.mouse_motion, [0, 0]);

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

        let r4_click = pad.step(
            Frame {
                buttons: 1 << BIT_R4,
                ..Frame::default()
            },
            30,
        );
        assert_eq!(r4_click.mouse_buttons, 1);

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
        expect_osk(osk_down.keys);
        assert!(pad.step(Frame::default(), 20).keys.is_empty());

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
            assert_eq!(down.keys.as_slice(), &[expected.to_hid_report(), [0; 8]]);
            let up = pad.step(Frame::default(), 40);
            assert!(up.keys.is_empty());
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
            assert_eq!(
                press.keys.as_slice(),
                &[[0, 0, usage, 0, 0, 0, 0, 0], [0; 8]]
            );
            assert!(press.rumble.is_some());

            let rel = pad.step(Frame::default(), ms);
            ms += 10;
            assert!(rel.keys.is_empty());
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
            &[SignInKey::Backspace.to_hid_report(), [0; 8]]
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
        assert!(lt_rel.keys.is_empty());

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
            &[SignInKey::Enter.to_hid_report(), [0; 8]]
        );
        assert_eq!(rt_press.mouse_buttons, 0);
        let _ = pad.step(Frame::default(), ms);
        ms += 10;

        // Rolling from Digit(1) directly to Start without releasing Digit(1) first
        // emits just the fresh Enter tap.
        let d1 = pad.step(
            Frame {
                buttons: 1 << BIT_UP,
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert_eq!(
            d1.keys.as_slice(),
            &[SignInKey::Digit(1).to_hid_report(), [0; 8]]
        );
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
            &[SignInKey::Enter.to_hid_report(), [0; 8]]
        );

        // Exiting PIN mode suppresses Back until released.
        let exit = pad.step(
            Frame {
                buttons: (1 << BIT_START) | (1 << BIT_BACK),
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert!(!pad.is_pin_mode());
        assert!(exit.keys.is_empty());
        assert!(exit.rumble.is_some());

        let still_held = pad.step(
            Frame {
                buttons: 1 << BIT_BACK,
                ..Frame::default()
            },
            ms,
        );
        ms += 10;
        assert!(still_held.keys.is_empty());

        let _ = pad.step(Frame::default(), ms);
        ms += 10;
        let fresh_back = pad.step(
            Frame {
                buttons: 1 << BIT_BACK,
                ..Frame::default()
            },
            ms,
        );
        assert_eq!(
            fresh_back.keys.as_slice(),
            &[SignInKey::Escape.to_hid_report(), [0; 8]]
        );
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
        assert_eq!(first.mouse_buttons, 0);
        assert!(first.keys.is_empty());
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
        assert!(!sampling.gyro && sampling.sticks == [true, false]);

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
