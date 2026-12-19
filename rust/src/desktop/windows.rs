mod sender;
use sender::Win32Sender;

use super::{
    DesktopState, MODIFIER_VK_MASK, MOUSE_HELD_MASK, MOUSE_WHEEL_MASK, SUPPORTED_VK_MASK,
    wheel_delta_from_edge,
};

const INPUT_MOUSE: u32 = 0;
const INPUT_KEYBOARD: u32 = 1;

const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
const KEYEVENTF_KEYUP: u32 = 0x0002;

const MOUSEEVENTF_MOVE: u32 = 0x0001;
const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
const MOUSEEVENTF_XDOWN: u32 = 0x0080;
const MOUSEEVENTF_XUP: u32 = 0x0100;
const MOUSEEVENTF_WHEEL: u32 = 0x0800;

const XBUTTON1: u32 = 0x0001;
const XBUTTON2: u32 = 0x0002;
const WHEEL_DELTA: i32 = 120;

const ERROR_ACCESS_DENIED: u32 = 5;

/// Maximum events emitted in a single `submit` call:
/// at most 127 supported keys + 5 mouse buttons + 1 move + 1 wheel = 134.
const MAX_BATCH: usize = 144;
const MAX_SEND_RETRIES: usize = 3;

#[repr(C)]
#[derive(Clone, Copy)]
struct MouseInput {
    dx: i32,
    dy: i32,
    mouse_data: u32,
    dw_flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct KeybdInput {
    w_vk: u16,
    w_scan: u16,
    dw_flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HardwareInput {
    u_msg: u32,
    w_param_l: u16,
    w_param_h: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
union InputUnion {
    mi: MouseInput,
    ki: KeybdInput,
    hi: HardwareInput,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Input {
    type_: u32,
    u: InputUnion,
}

impl Input {
    const fn zeroed() -> Self {
        Self {
            type_: 0,
            u: InputUnion {
                mi: MouseInput {
                    dx: 0,
                    dy: 0,
                    mouse_data: 0,
                    dw_flags: 0,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        }
    }

    const fn key(vk: u8, down: bool) -> Self {
        let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
        if is_extended_vk(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        Self {
            type_: INPUT_KEYBOARD,
            u: InputUnion {
                ki: KeybdInput {
                    w_vk: vk as u16,
                    w_scan: 0,
                    dw_flags: flags,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        }
    }

    const fn mouse_button(bit: u8, down: bool) -> Self {
        let (flags, data) = match (bit, down) {
            (0, true) => (MOUSEEVENTF_LEFTDOWN, 0),
            (0, false) => (MOUSEEVENTF_LEFTUP, 0),
            (1, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
            (1, false) => (MOUSEEVENTF_RIGHTUP, 0),
            (2, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
            (2, false) => (MOUSEEVENTF_MIDDLEUP, 0),
            (3, true) => (MOUSEEVENTF_XDOWN, XBUTTON1),
            (3, false) => (MOUSEEVENTF_XUP, XBUTTON1),
            (4, true) => (MOUSEEVENTF_XDOWN, XBUTTON2),
            (4, false) => (MOUSEEVENTF_XUP, XBUTTON2),
            _ => (0, 0),
        };
        Self {
            type_: INPUT_MOUSE,
            u: InputUnion {
                mi: MouseInput {
                    dx: 0,
                    dy: 0,
                    mouse_data: data,
                    dw_flags: flags,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        }
    }

    const fn mouse_move(dx: i32, dy: i32) -> Self {
        Self {
            type_: INPUT_MOUSE,
            u: InputUnion {
                mi: MouseInput {
                    dx,
                    dy,
                    mouse_data: 0,
                    dw_flags: MOUSEEVENTF_MOVE,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        }
    }

    const fn mouse_wheel(ticks: i32) -> Self {
        let delta = ticks.saturating_mul(WHEEL_DELTA) as u32;
        Self {
            type_: INPUT_MOUSE,
            u: InputUnion {
                mi: MouseInput {
                    dx: 0,
                    dy: 0,
                    mouse_data: delta,
                    dw_flags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        }
    }
}

const fn is_extended_vk(vk: u8) -> bool {
    matches!(
        vk,
        0x21 // VK_PRIOR (Page Up)
        | 0x22 // VK_NEXT (Page Down)
        | 0x23 // VK_END
        | 0x24 // VK_HOME
        | 0x25 // VK_LEFT
        | 0x26 // VK_UP
        | 0x27 // VK_RIGHT
        | 0x28 // VK_DOWN
        | 0x2C // VK_SNAPSHOT (Print Screen)
        | 0x2D // VK_INSERT
        | 0x2E // VK_DELETE
        | 0x5B // VK_LWIN
        | 0x5C // VK_RWIN
        | 0x5D // VK_APPS (Menu)
        | 0x6F // VK_DIVIDE (Numpad /)
        | 0x90 // VK_NUMLOCK
        | 0xA3 // VK_RCONTROL
        | 0xA5 // VK_RMENU
        | 0xAD // VK_VOLUME_MUTE
        | 0xAE // VK_VOLUME_DOWN
        | 0xAF // VK_VOLUME_UP
        | 0xB0 // VK_MEDIA_NEXT_TRACK
        | 0xB1 // VK_MEDIA_PREV_TRACK
        | 0xB2 // VK_MEDIA_STOP
        | 0xB3 // VK_MEDIA_PLAY_PAUSE
    )
}

trait WinSender {
    fn send(&mut self, inputs: &[Input]) -> (u32, u32);
}

#[derive(Clone, Copy)]
enum EventEffect {
    None,
    Key { vk: u8, down: bool },
    MouseButton { bit: u8, down: bool },
}

struct Batch {
    inputs: [Input; MAX_BATCH],
    effects: [EventEffect; MAX_BATCH],
    len: usize,
}

impl Batch {
    const fn new() -> Self {
        Self {
            inputs: [Input::zeroed(); MAX_BATCH],
            effects: [EventEffect::None; MAX_BATCH],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, input: Input, effect: EventEffect) {
        if self.len < MAX_BATCH {
            self.inputs[self.len] = input;
            self.effects[self.len] = effect;
            self.len += 1;
        }
    }

    fn push_key_diffs(&mut self, from: [u64; 4], to: [u64; 4], down: bool, modifiers: bool) {
        for word_idx in 0..4 {
            let mut diff = if down {
                to[word_idx] & !from[word_idx]
            } else {
                from[word_idx] & !to[word_idx]
            };
            let mod_mask = MODIFIER_VK_MASK[word_idx];
            if modifiers {
                diff &= mod_mask;
            } else {
                diff &= !mod_mask;
            }
            while diff != 0 {
                let bit = diff.trailing_zeros() as usize;
                let vk = (word_idx * 64 + bit) as u8;
                self.push(Input::key(vk, down), EventEffect::Key { vk, down });
                diff &= diff - 1;
            }
        }
    }

    fn push_mouse_diffs(&mut self, from: u8, to: u8, down: bool) {
        let mut diff = if down { to & !from } else { from & !to } & MOUSE_HELD_MASK;
        while diff != 0 {
            let bit = diff.trailing_zeros() as u8;
            self.push(
                Input::mouse_button(bit, down),
                EventEffect::MouseButton { bit, down },
            );
            diff &= diff - 1;
        }
    }
}

struct WindowsDesktopCore<S: WinSender> {
    sender: S,
    held_keys: [u64; 4],
    held_mouse: u8,
    last_wheel: u8,
}

impl<S: WinSender> WindowsDesktopCore<S> {
    const fn with_sender(sender: S) -> Self {
        Self {
            sender,
            held_keys: [0; 4],
            held_mouse: 0,
            last_wheel: 0,
        }
    }

    #[inline]
    fn has_held(&self) -> bool {
        (self.held_keys[0] | self.held_keys[1] | self.held_keys[2] | self.held_keys[3]) != 0
            || (self.held_mouse & MOUSE_HELD_MASK) != 0
    }

    #[inline]
    fn apply_effect(&mut self, effect: EventEffect) {
        match effect {
            EventEffect::None => {}
            EventEffect::Key { vk, down } => {
                let word = (vk as usize) / 64;
                let mask = 1u64 << (vk % 64);
                if down {
                    self.held_keys[word] |= mask;
                } else {
                    self.held_keys[word] &= !mask;
                }
            }
            EventEffect::MouseButton { bit, down } => {
                let mask = 1u8 << bit;
                if down {
                    self.held_mouse |= mask;
                } else {
                    self.held_mouse &= !mask;
                }
            }
        }
    }

    fn send_batch(&mut self, batch: &Batch) -> Result<(), String> {
        let len = batch.len;
        if len == 0 {
            return Ok(());
        }

        let mut offset = 0usize;
        let mut last_err = 0u32;

        for _ in 0..MAX_SEND_RETRIES {
            let remaining = &batch.inputs[offset..len];
            let (raw_sent, err) = self.sender.send(remaining);
            let sent = (raw_sent as usize).min(remaining.len());
            for &effect in &batch.effects[offset..(offset + sent)] {
                self.apply_effect(effect);
            }
            offset += sent;
            last_err = err;
            if offset == len {
                return Ok(());
            }
            if sent == 0 || err == ERROR_ACCESS_DENIED {
                break;
            }
        }

        if offset == 0 && (last_err == 0 || last_err == ERROR_ACCESS_DENIED) {
            Err("desktop input blocked by Windows".to_string())
        } else if last_err != 0 {
            Err(format!("desktop input SendInput failed (code {last_err})"))
        } else {
            Err("desktop input SendInput incomplete".to_string())
        }
    }

    fn release_held_only(&mut self) -> Result<(), String> {
        if !self.has_held() {
            return Ok(());
        }
        let mut batch = Batch::new();
        // Release non-modifiers first, then modifiers, then mouse buttons.
        batch.push_key_diffs(self.held_keys, [0; 4], false, false);
        batch.push_key_diffs(self.held_keys, [0; 4], false, true);
        batch.push_mouse_diffs(self.held_mouse, 0, false);
        self.send_batch(&batch)
    }

    fn submit(&mut self, state: DesktopState, dx: i32, dy: i32) -> Result<(), String> {
        let next_keys = [
            state.keys[0] & SUPPORTED_VK_MASK[0],
            state.keys[1] & SUPPORTED_VK_MASK[1],
            state.keys[2] & SUPPORTED_VK_MASK[2],
            state.keys[3] & SUPPORTED_VK_MASK[3],
        ];
        let next_mouse = state.mouse & MOUSE_HELD_MASK;
        let wheel = wheel_delta_from_edge(self.last_wheel, state.mouse);

        let mut batch = Batch::new();

        // 1. Release old outputs: non-modifier keys -> modifier keys -> mouse buttons
        batch.push_key_diffs(self.held_keys, next_keys, false, false);
        batch.push_key_diffs(self.held_keys, next_keys, false, true);
        batch.push_mouse_diffs(self.held_mouse, next_mouse, false);

        // 2. Press new outputs: modifier keys -> non-modifier keys -> mouse buttons
        batch.push_key_diffs(self.held_keys, next_keys, true, true);
        batch.push_key_diffs(self.held_keys, next_keys, true, false);
        batch.push_mouse_diffs(self.held_mouse, next_mouse, true);

        // 3. Relative mouse movement and rising-edge scroll wheel
        if dx != 0 || dy != 0 {
            batch.push(Input::mouse_move(dx, dy), EventEffect::None);
        }
        if wheel != 0 {
            batch.push(Input::mouse_wheel(wheel), EventEffect::None);
        }

        if batch.len == 0 {
            self.last_wheel = state.mouse & MOUSE_WHEEL_MASK;
            return Ok(());
        }

        match self.send_batch(&batch) {
            Ok(()) => {
                self.last_wheel = state.mouse & MOUSE_WHEEL_MASK;
                Ok(())
            }
            Err(err) => {
                // Best-effort release of any held keys/buttons on error so outputs do not stick.
                let _ = self.release_held_only();
                Err(err)
            }
        }
    }

    fn release(&mut self) -> Result<(), String> {
        self.last_wheel = 0;
        self.release_held_only()
    }
}

impl<S: WinSender> Drop for WindowsDesktopCore<S> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

pub(crate) struct WindowsDesktop {
    core: WindowsDesktopCore<Win32Sender>,
}

impl WindowsDesktop {
    pub(crate) const fn new() -> Self {
        Self {
            core: WindowsDesktopCore::with_sender(Win32Sender),
        }
    }

    pub(crate) fn submit(&mut self, state: DesktopState, dx: i32, dy: i32) -> Result<(), String> {
        self.core.submit(state, dx, dy)
    }

    pub(crate) fn release(&mut self) -> Result<(), String> {
        self.core.release()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{MOUSE_WHEEL_DOWN, MOUSE_WHEEL_UP};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum RecordedEvent {
        Key {
            vk: u16,
            flags: u32,
        },
        Mouse {
            dx: i32,
            dy: i32,
            data: u32,
            flags: u32,
        },
    }

    fn decode_input(inp: &Input) -> RecordedEvent {
        match inp.type_ {
            INPUT_KEYBOARD => {
                let ki = unsafe { inp.u.ki };
                RecordedEvent::Key {
                    vk: ki.w_vk,
                    flags: ki.dw_flags,
                }
            }
            INPUT_MOUSE => {
                let mi = unsafe { inp.u.mi };
                RecordedEvent::Mouse {
                    dx: mi.dx,
                    dy: mi.dy,
                    data: mi.mouse_data,
                    flags: mi.dw_flags,
                }
            }
            other => panic!("unexpected INPUT type {other}"),
        }
    }

    struct MockSender {
        calls: usize,
        recorded: Vec<RecordedEvent>,
        scripted: Vec<(Option<u32>, u32)>,
    }

    impl MockSender {
        fn new() -> Self {
            Self {
                calls: 0,
                recorded: Vec::new(),
                scripted: Vec::new(),
            }
        }

        fn push_script(&mut self, sent: Option<u32>, err: u32) {
            self.scripted.push((sent, err));
        }
    }

    impl WinSender for MockSender {
        fn send(&mut self, inputs: &[Input]) -> (u32, u32) {
            self.calls += 1;
            let (sent_opt, err) = if self.scripted.is_empty() {
                (None, 0)
            } else {
                self.scripted.remove(0)
            };
            let count = sent_opt
                .unwrap_or(inputs.len() as u32)
                .min(inputs.len() as u32);
            for inp in &inputs[..count as usize] {
                self.recorded.push(decode_input(inp));
            }
            (count, err)
        }
    }

    fn state_with_vks(vks: &[u8], mouse: u8) -> DesktopState {
        let mut s = DesktopState {
            keys: [0; 4],
            mouse,
        };
        for &vk in vks {
            s.keys[vk as usize / 64] |= 1u64 << (vk % 64);
        }
        s
    }

    #[test]
    fn input_struct_matches_win32_abi_size() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<Input>(), 40);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(size_of::<Input>(), 28);
    }

    #[test]
    fn unused_state_makes_zero_sendinput_calls() {
        let mut dev = WindowsDesktopCore::with_sender(MockSender::new());
        dev.submit(DesktopState::default(), 0, 0).unwrap();
        // Unmapped VK 0 and unused mouse bit 7 do nothing.
        dev.submit(
            DesktopState {
                keys: [1, 0, 0, 0],
                mouse: 0x80,
            },
            0,
            0,
        )
        .unwrap();
        dev.release().unwrap();
        assert_eq!(dev.sender.calls, 0);
        assert!(dev.sender.recorded.is_empty());
    }

    #[test]
    fn modifier_ordering_and_extended_keys() {
        let mut dev = WindowsDesktopCore::with_sender(MockSender::new());

        // Press Left Ctrl (0xA2) + C (0x43) + Up arrow (0x26, extended) + Left mouse
        let combo1 = state_with_vks(&[b'C', 0xA2, 0x26], 0x01);
        dev.submit(combo1, 0, 0).unwrap();

        assert_eq!(
            dev.sender.recorded,
            vec![
                RecordedEvent::Key { vk: 0xA2, flags: 0 },
                RecordedEvent::Key {
                    vk: 0x26,
                    flags: KEYEVENTF_EXTENDEDKEY,
                },
                RecordedEvent::Key {
                    vk: b'C' as u16,
                    flags: 0,
                },
                RecordedEvent::Mouse {
                    dx: 0,
                    dy: 0,
                    data: 0,
                    flags: MOUSEEVENTF_LEFTDOWN,
                },
            ]
        );
        dev.sender.recorded.clear();

        // Switch to Right Alt (0xA5, extended + modifier) + V (0x56), release old combo
        let combo2 = state_with_vks(&[0xA5, b'V'], 0);
        dev.submit(combo2, 0, 0).unwrap();

        // Expected order:
        // 1. release non-modifiers (Up, C)
        // 2. release modifiers (Left Ctrl)
        // 3. release mouse buttons (Left)
        // 4. press modifiers (Right Alt, extended)
        // 5. press non-modifiers (V)
        assert_eq!(
            dev.sender.recorded,
            vec![
                RecordedEvent::Key {
                    vk: 0x26,
                    flags: KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
                },
                RecordedEvent::Key {
                    vk: b'C' as u16,
                    flags: KEYEVENTF_KEYUP,
                },
                RecordedEvent::Key {
                    vk: 0xA2,
                    flags: KEYEVENTF_KEYUP,
                },
                RecordedEvent::Mouse {
                    dx: 0,
                    dy: 0,
                    data: 0,
                    flags: MOUSEEVENTF_LEFTUP,
                },
                RecordedEvent::Key {
                    vk: 0xA5,
                    flags: KEYEVENTF_EXTENDEDKEY,
                },
                RecordedEvent::Key {
                    vk: b'V' as u16,
                    flags: 0,
                },
            ]
        );
        dev.sender.recorded.clear();

        // Explicit release frees non-modifier first, then modifier
        dev.release().unwrap();
        assert_eq!(
            dev.sender.recorded,
            vec![
                RecordedEvent::Key {
                    vk: b'V' as u16,
                    flags: KEYEVENTF_KEYUP,
                },
                RecordedEvent::Key {
                    vk: 0xA5,
                    flags: KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
                },
            ]
        );
        dev.sender.recorded.clear();

        // Volume / Media keys (0xAD..=0xB3) carry KEYEVENTF_EXTENDEDKEY.
        dev.submit(state_with_vks(&[0xAF], 0), 0, 0).unwrap();
        assert_eq!(
            dev.sender.recorded,
            vec![RecordedEvent::Key {
                vk: 0xAF,
                flags: KEYEVENTF_EXTENDEDKEY,
            }]
        );
        dev.sender.recorded.clear();
        dev.release().unwrap();
        assert_eq!(
            dev.sender.recorded,
            vec![RecordedEvent::Key {
                vk: 0xAF,
                flags: KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
            }]
        );
    }

    #[test]
    fn mouse_buttons_xbuttons_motion_and_wheel_edges() {
        let mut dev = WindowsDesktopCore::with_sender(MockSender::new());

        // Press back (bit 3) + forward (bit 4) + wheel up (bit 5) + motion
        let s1 = DesktopState {
            keys: [0; 4],
            mouse: (1 << 3) | (1 << 4) | MOUSE_WHEEL_UP,
        };
        dev.submit(s1, 12, -7).unwrap();
        assert_eq!(
            dev.sender.recorded,
            vec![
                RecordedEvent::Mouse {
                    dx: 0,
                    dy: 0,
                    data: XBUTTON1,
                    flags: MOUSEEVENTF_XDOWN,
                },
                RecordedEvent::Mouse {
                    dx: 0,
                    dy: 0,
                    data: XBUTTON2,
                    flags: MOUSEEVENTF_XDOWN,
                },
                RecordedEvent::Mouse {
                    dx: 12,
                    dy: -7,
                    data: 0,
                    flags: MOUSEEVENTF_MOVE,
                },
                RecordedEvent::Mouse {
                    dx: 0,
                    dy: 0,
                    data: WHEEL_DELTA as u32,
                    flags: MOUSEEVENTF_WHEEL,
                },
            ]
        );
        dev.sender.recorded.clear();

        // Holding wheel-up emits nothing when nothing else changes
        let calls_before = dev.sender.calls;
        dev.submit(s1, 0, 0).unwrap();
        assert_eq!(dev.sender.calls, calls_before);

        // Releasing wheel-up emits nothing, but re-arms the edge
        let s2 = DesktopState {
            keys: [0; 4],
            mouse: (1 << 3) | (1 << 4),
        };
        dev.submit(s2, 0, 0).unwrap();
        assert_eq!(dev.sender.calls, calls_before);

        // Pressing wheel-down emits -WHEEL_DELTA
        let s3 = DesktopState {
            keys: [0; 4],
            mouse: (1 << 3) | (1 << 4) | MOUSE_WHEEL_DOWN,
        };
        dev.submit(s3, 0, 0).unwrap();
        assert_eq!(
            dev.sender.recorded,
            vec![RecordedEvent::Mouse {
                dx: 0,
                dy: 0,
                data: (-WHEEL_DELTA) as u32,
                flags: MOUSEEVENTF_WHEEL,
            }]
        );
    }

    #[test]
    fn partial_send_retries_bounded_and_releases_held_on_failure() {
        let mut dev = WindowsDesktopCore::with_sender(MockSender::new());

        // Attempt 1 accepts 1 of 2 events (Left Shift down), attempt 2 fails with error 5 (UIPI).
        // Error handler then attempts best-effort release of Left Shift (succeeds on attempt 3).
        dev.sender.push_script(Some(1), 0);
        dev.sender.push_script(Some(0), ERROR_ACCESS_DENIED);
        dev.sender.push_script(None, 0);

        let err = dev
            .submit(state_with_vks(&[0xA0, b'A'], 0), 0, 0)
            .unwrap_err();
        assert_eq!(err, "desktop input SendInput failed (code 5)");
        assert!(!dev.has_held());
        assert_eq!(
            dev.sender.recorded,
            vec![
                RecordedEvent::Key { vk: 0xA0, flags: 0 },
                RecordedEvent::Key {
                    vk: 0xA0,
                    flags: KEYEVENTF_KEYUP,
                },
            ]
        );
    }

    #[test]
    fn blocked_send_returns_stable_error_and_rolls_back_state() {
        let mut dev = WindowsDesktopCore::with_sender(MockSender::new());
        dev.sender.push_script(Some(0), ERROR_ACCESS_DENIED);

        let err = dev.submit(state_with_vks(b"A", 0), 0, 0).unwrap_err();
        assert_eq!(err, "desktop input blocked by Windows");
        assert!(!dev.has_held());
        // Only 1 SendInput call (no spin retries on UIPI block, no release call since nothing held)
        assert_eq!(dev.sender.calls, 1);

        // Next submit succeeds and sends A down because state was rolled back.
        dev.submit(state_with_vks(b"A", 0), 0, 0).unwrap();
        assert_eq!(
            dev.sender.recorded,
            vec![RecordedEvent::Key {
                vk: b'A' as u16,
                flags: 0,
            }]
        );
    }

    #[test]
    fn drop_releases_held_keys_and_mouse_buttons() {
        use std::cell::RefCell;
        use std::rc::Rc;

        struct SharedSender(Rc<RefCell<Vec<RecordedEvent>>>);
        impl WinSender for SharedSender {
            fn send(&mut self, inputs: &[Input]) -> (u32, u32) {
                let mut log = self.0.borrow_mut();
                for inp in inputs {
                    log.push(decode_input(inp));
                }
                (inputs.len() as u32, 0)
            }
        }

        let log = Rc::new(RefCell::new(Vec::new()));
        {
            let mut dev = WindowsDesktopCore::with_sender(SharedSender(Rc::clone(&log)));
            dev.submit(state_with_vks(&[0xA0, b'A'], 0x01), 0, 0)
                .unwrap();
        }
        assert_eq!(
            *log.borrow(),
            vec![
                RecordedEvent::Key { vk: 0xA0, flags: 0 },
                RecordedEvent::Key {
                    vk: b'A' as u16,
                    flags: 0,
                },
                RecordedEvent::Mouse {
                    dx: 0,
                    dy: 0,
                    data: 0,
                    flags: MOUSEEVENTF_LEFTDOWN,
                },
                // Drop releases non-modifier -> modifier -> mouse button
                RecordedEvent::Key {
                    vk: b'A' as u16,
                    flags: KEYEVENTF_KEYUP,
                },
                RecordedEvent::Key {
                    vk: 0xA0,
                    flags: KEYEVENTF_KEYUP,
                },
                RecordedEvent::Mouse {
                    dx: 0,
                    dy: 0,
                    data: 0,
                    flags: MOUSEEVENTF_LEFTUP,
                },
            ]
        );
    }
}
