//! Cross-platform desktop keyboard and mouse output backend.
//!
//! Translates caller-merged Windows Virtual-Key bitmaps, mouse button masks,
//! edge-triggered wheel flags, and relative pointer deltas into native OS
//! desktop input (Win32 `SendInput` on Windows, `/dev/uinput` on Linux, and
//! a graceful no-op/error backend on unsupported platforms).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// Held keyboard and mouse state submitted to [`Desktop::submit`].
///
/// - `keys`: 256-bit bitmap indexed by Windows Virtual-Key code `vk`
///   (`keys[vk / 64] & (1 << (vk % 64))`). Supports all 113 keys from the
///   PadRelay control catalog plus the extended desktop keys supported by
///   the Linux uinput backend.
/// - `mouse`: bitmask of mouse buttons and scroll triggers:
///   - bit 0 (`0x01`): left button
///   - bit 1 (`0x02`): right button
///   - bit 2 (`0x04`): middle button
///   - bit 3 (`0x08`): back button (X1 / side)
///   - bit 4 (`0x10`): forward button (X2 / extra)
///   - bit 5 (`0x20`): wheel up (edge-triggered on 0 -> 1)
///   - bit 6 (`0x40`): wheel down (edge-triggered on 0 -> 1)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DesktopState {
    pub keys: [u64; 4],
    pub mouse: u8,
}

impl DesktopState {
    /// Sets a Windows Virtual-Key bit in this snapshot without allocating.
    #[inline]
    pub const fn with_vk(mut self, vk: u8) -> Self {
        let idx = vk as usize;
        self.keys[idx / 64] |= 1u64 << (idx % 64);
        self
    }
}

/// Windows Virtual-Key chord that toggles the built-in On-Screen Keyboard
/// (`Win + Ctrl + O`).
#[cfg(any(windows, test))]
pub const OSK_CHORD_KEYS: [u8; 3] = [0x5B, 0xA2, b'O'];

pub(crate) const MOUSE_HELD_MASK: u8 = 0x1F;
pub(crate) const MOUSE_WHEEL_UP: u8 = 1 << 5;
pub(crate) const MOUSE_WHEEL_DOWN: u8 = 1 << 6;
pub(crate) const MOUSE_WHEEL_MASK: u8 = MOUSE_WHEEL_UP | MOUSE_WHEEL_DOWN;

/// Portable Linux evdev `KEY_*` code table indexed by Windows Virtual-Key (`0..256`).
/// `0` (`KEY_RESERVED`) indicates an unmapped or invalid Virtual-Key.
///
/// Every mapped value is strictly `< 256` (`KEY_F24 == 194` is the highest).
pub(crate) const VK_TO_EVDEV: [u16; 256] = build_vk_to_evdev();

/// 256-bit mask of all supported Windows Virtual-Key codes.
#[cfg(any(not(target_os = "linux"), test))]
pub(crate) const SUPPORTED_VK_MASK: [u64; 4] = build_supported_vk_mask();

/// 256-bit mask of Windows Virtual-Key codes treated as keyboard modifiers
/// (pressed before non-modifiers and released after non-modifiers).
#[cfg(windows)]
pub(crate) const MODIFIER_VK_MASK: [u64; 4] = build_modifier_vk_mask();

const fn build_vk_to_evdev() -> [u16; 256] {
    let mut table = [0u16; 256];

    // Core navigation, editing, and system keys
    table[0x08] = 14; // VK_BACK -> KEY_BACKSPACE
    table[0x09] = 15; // VK_TAB -> KEY_TAB
    table[0x0D] = 28; // VK_RETURN -> KEY_ENTER
    table[0x10] = 42; // VK_SHIFT -> KEY_LEFTSHIFT
    table[0x11] = 29; // VK_CONTROL -> KEY_LEFTCTRL
    table[0x12] = 56; // VK_MENU -> KEY_LEFTALT
    table[0x13] = 119; // VK_PAUSE -> KEY_PAUSE
    table[0x14] = 58; // VK_CAPITAL -> KEY_CAPSLOCK
    table[0x1B] = 1; // VK_ESCAPE -> KEY_ESC
    table[0x20] = 57; // VK_SPACE -> KEY_SPACE
    table[0x21] = 104; // VK_PRIOR -> KEY_PAGEUP
    table[0x22] = 109; // VK_NEXT -> KEY_PAGEDOWN
    table[0x23] = 107; // VK_END -> KEY_END
    table[0x24] = 102; // VK_HOME -> KEY_HOME
    table[0x25] = 105; // VK_LEFT -> KEY_LEFT
    table[0x26] = 103; // VK_UP -> KEY_UP
    table[0x27] = 106; // VK_RIGHT -> KEY_RIGHT
    table[0x28] = 108; // VK_DOWN -> KEY_DOWN
    table[0x2C] = 99; // VK_SNAPSHOT -> KEY_SYSRQ
    table[0x2D] = 110; // VK_INSERT -> KEY_INSERT
    table[0x2E] = 111; // VK_DELETE -> KEY_DELETE

    // Digits '0'..='9'
    table[b'0' as usize] = 11; // KEY_0
    table[b'1' as usize] = 2; // KEY_1
    table[b'2' as usize] = 3; // KEY_2
    table[b'3' as usize] = 4; // KEY_3
    table[b'4' as usize] = 5; // KEY_4
    table[b'5' as usize] = 6; // KEY_5
    table[b'6' as usize] = 7; // KEY_6
    table[b'7' as usize] = 8; // KEY_7
    table[b'8' as usize] = 9; // KEY_8
    table[b'9' as usize] = 10; // KEY_9

    // Letters 'A'..='Z'
    table[b'A' as usize] = 30; // KEY_A
    table[b'B' as usize] = 48; // KEY_B
    table[b'C' as usize] = 46; // KEY_C
    table[b'D' as usize] = 32; // KEY_D
    table[b'E' as usize] = 18; // KEY_E
    table[b'F' as usize] = 33; // KEY_F
    table[b'G' as usize] = 34; // KEY_G
    table[b'H' as usize] = 35; // KEY_H
    table[b'I' as usize] = 23; // KEY_I
    table[b'J' as usize] = 36; // KEY_J
    table[b'K' as usize] = 37; // KEY_K
    table[b'L' as usize] = 38; // KEY_L
    table[b'M' as usize] = 50; // KEY_M
    table[b'N' as usize] = 49; // KEY_N
    table[b'O' as usize] = 24; // KEY_O
    table[b'P' as usize] = 25; // KEY_P
    table[b'Q' as usize] = 16; // KEY_Q
    table[b'R' as usize] = 19; // KEY_R
    table[b'S' as usize] = 31; // KEY_S
    table[b'T' as usize] = 20; // KEY_T
    table[b'U' as usize] = 22; // KEY_U
    table[b'V' as usize] = 47; // KEY_V
    table[b'W' as usize] = 17; // KEY_W
    table[b'X' as usize] = 45; // KEY_X
    table[b'Y' as usize] = 21; // KEY_Y
    table[b'Z' as usize] = 44; // KEY_Z

    // Meta / Menu
    table[0x5B] = 125; // VK_LWIN -> KEY_LEFTMETA
    table[0x5C] = 126; // VK_RWIN -> KEY_RIGHTMETA
    table[0x5D] = 127; // VK_APPS -> KEY_COMPOSE

    // Numpad (96..=111)
    table[96] = 82; // KEY_KP0
    table[97] = 79; // KEY_KP1
    table[98] = 80; // KEY_KP2
    table[99] = 81; // KEY_KP3
    table[100] = 75; // KEY_KP4
    table[101] = 76; // KEY_KP5
    table[102] = 77; // KEY_KP6
    table[103] = 71; // KEY_KP7
    table[104] = 72; // KEY_KP8
    table[105] = 73; // KEY_KP9
    table[106] = 55; // KEY_KPASTERISK
    table[107] = 78; // KEY_KPPLUS
    table[108] = 121; // KEY_KPCOMMA
    table[109] = 74; // KEY_KPMINUS
    table[110] = 83; // KEY_KPDOT
    table[111] = 98; // KEY_KPSLASH

    // Function keys F1..=F24 (0x70..=0x87)
    table[0x70] = 59; // KEY_F1
    table[0x71] = 60; // KEY_F2
    table[0x72] = 61; // KEY_F3
    table[0x73] = 62; // KEY_F4
    table[0x74] = 63; // KEY_F5
    table[0x75] = 64; // KEY_F6
    table[0x76] = 65; // KEY_F7
    table[0x77] = 66; // KEY_F8
    table[0x78] = 67; // KEY_F9
    table[0x79] = 68; // KEY_F10
    table[0x7A] = 87; // KEY_F11
    table[0x7B] = 88; // KEY_F12
    table[0x7C] = 183; // KEY_F13
    table[0x7D] = 184; // KEY_F14
    table[0x7E] = 185; // KEY_F15
    table[0x7F] = 186; // KEY_F16
    table[0x80] = 187; // KEY_F17
    table[0x81] = 188; // KEY_F18
    table[0x82] = 189; // KEY_F19
    table[0x83] = 190; // KEY_F20
    table[0x84] = 191; // KEY_F21
    table[0x85] = 192; // KEY_F22
    table[0x86] = 193; // KEY_F23
    table[0x87] = 194; // KEY_F24

    // Lock keys
    table[144] = 69; // VK_NUMLOCK -> KEY_NUMLOCK
    table[145] = 70; // VK_SCROLL -> KEY_SCROLLLOCK

    // Left / right modifiers
    table[0xA0] = 42; // VK_LSHIFT -> KEY_LEFTSHIFT
    table[0xA1] = 54; // VK_RSHIFT -> KEY_RIGHTSHIFT
    table[0xA2] = 29; // VK_LCONTROL -> KEY_LEFTCTRL
    table[0xA3] = 97; // VK_RCONTROL -> KEY_RIGHTCTRL
    table[0xA4] = 56; // VK_LMENU -> KEY_LEFTALT
    table[0xA5] = 100; // VK_RMENU -> KEY_RIGHTALT

    // Media keys
    table[0xAD] = 113; // VK_VOLUME_MUTE -> KEY_MUTE
    table[0xAE] = 114; // VK_VOLUME_DOWN -> KEY_VOLUMEDOWN
    table[0xAF] = 115; // VK_VOLUME_UP -> KEY_VOLUMEUP
    table[0xB0] = 163; // VK_MEDIA_NEXT_TRACK -> KEY_NEXTSONG
    table[0xB1] = 165; // VK_MEDIA_PREV_TRACK -> KEY_PREVIOUSSONG
    table[0xB2] = 166; // VK_MEDIA_STOP -> KEY_STOPCD
    table[0xB3] = 164; // VK_MEDIA_PLAY_PAUSE -> KEY_PLAYPAUSE

    // OEM punctuation
    table[186] = 39; // VK_OEM_1 (;) -> KEY_SEMICOLON
    table[187] = 13; // VK_OEM_PLUS (=) -> KEY_EQUAL
    table[188] = 51; // VK_OEM_COMMA (,) -> KEY_COMMA
    table[189] = 12; // VK_OEM_MINUS (-) -> KEY_MINUS
    table[190] = 52; // VK_OEM_PERIOD (.) -> KEY_DOT
    table[191] = 53; // VK_OEM_2 (/) -> KEY_SLASH
    table[192] = 41; // VK_OEM_3 (`) -> KEY_GRAVE
    table[219] = 26; // VK_OEM_4 ([) -> KEY_LEFTBRACE
    table[220] = 43; // VK_OEM_5 (\) -> KEY_BACKSLASH
    table[221] = 27; // VK_OEM_6 (]) -> KEY_RIGHTBRACE
    table[222] = 40; // VK_OEM_7 (') -> KEY_APOSTROPHE
    table[226] = 86; // VK_OEM_102 -> KEY_102ND

    table
}

#[cfg(any(not(target_os = "linux"), test))]
const fn build_supported_vk_mask() -> [u64; 4] {
    let mut mask = [0u64; 4];
    let mut vk = 1usize;
    while vk < 256 {
        if VK_TO_EVDEV[vk] != 0 {
            mask[vk / 64] |= 1u64 << (vk % 64);
        }
        vk += 1;
    }
    mask
}

#[cfg(windows)]
const fn build_modifier_vk_mask() -> [u64; 4] {
    let mut mask = [0u64; 4];
    let modifiers = [
        0x10usize, // VK_SHIFT
        0x11,      // VK_CONTROL
        0x12,      // VK_MENU
        0x5B,      // VK_LWIN
        0x5C,      // VK_RWIN
        0xA0,      // VK_LSHIFT
        0xA1,      // VK_RSHIFT
        0xA2,      // VK_LCONTROL
        0xA3,      // VK_RCONTROL
        0xA4,      // VK_LMENU
        0xA5,      // VK_RMENU
    ];
    let mut i = 0;
    while i < modifiers.len() {
        let vk = modifiers[i];
        mask[vk / 64] |= 1u64 << (vk % 64);
        i += 1;
    }
    mask
}

/// Computes the net vertical wheel tick delta (`-1`, `0`, or `+1`) from the
/// rising edge (0 -> 1) of bits 5 (wheel up) and 6 (wheel down).
#[inline]
pub(crate) const fn wheel_delta_from_edge(prev_mouse: u8, next_mouse: u8) -> i32 {
    let rising_up = (next_mouse & MOUSE_WHEEL_UP) != 0 && (prev_mouse & MOUSE_WHEEL_UP) == 0;
    let rising_down = (next_mouse & MOUSE_WHEEL_DOWN) != 0 && (prev_mouse & MOUSE_WHEEL_DOWN) == 0;
    (rising_up as i32) - (rising_down as i32)
}

#[cfg(any(not(any(windows, target_os = "linux")), test))]
mod unsupported {
    use super::{DesktopState, MOUSE_HELD_MASK, SUPPORTED_VK_MASK, wheel_delta_from_edge};

    pub(crate) const UNSUPPORTED_MSG: &str =
        "desktop keyboard/mouse output is not supported on this platform";

    pub(crate) struct UnsupportedDesktop {
        last_mouse: u8,
    }

    impl UnsupportedDesktop {
        pub(crate) const fn new() -> Self {
            Self { last_mouse: 0 }
        }

        pub(crate) fn submit(
            &mut self,
            state: DesktopState,
            dx: i32,
            dy: i32,
        ) -> Result<(), String> {
            let has_keys = (state.keys[0] & SUPPORTED_VK_MASK[0])
                | (state.keys[1] & SUPPORTED_VK_MASK[1])
                | (state.keys[2] & SUPPORTED_VK_MASK[2])
                | (state.keys[3] & SUPPORTED_VK_MASK[3])
                != 0;
            let has_buttons = (state.mouse & MOUSE_HELD_MASK) != 0;
            let wheel = wheel_delta_from_edge(self.last_mouse, state.mouse);
            self.last_mouse = state.mouse & super::MOUSE_WHEEL_MASK;

            if !has_keys && !has_buttons && wheel == 0 && dx == 0 && dy == 0 {
                return Ok(());
            }
            Err(UNSUPPORTED_MSG.to_string())
        }

        pub(crate) fn release(&mut self) -> Result<(), String> {
            self.last_mouse = 0;
            Ok(())
        }
    }
}

/// Cross-platform desktop keyboard and mouse output device.
///
/// Opens OS resources lazily only when non-empty output is actually emitted,
/// diffs state transitions with accurate modifier ordering, and releases any
/// held keys/buttons on [`Desktop::release`], error, and [`Drop`].
pub struct Desktop {
    #[cfg(windows)]
    inner: windows::WindowsDesktop,
    #[cfg(target_os = "linux")]
    inner: linux::LinuxDesktop,
    #[cfg(not(any(windows, target_os = "linux")))]
    inner: unsupported::UnsupportedDesktop,
}

impl Default for Desktop {
    fn default() -> Self {
        Self::new()
    }
}

impl Desktop {
    /// Creates an idle desktop output backend without opening any OS devices.
    #[must_use]
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            inner: windows::WindowsDesktop::new(),
            #[cfg(target_os = "linux")]
            inner: linux::LinuxDesktop::new(),
            #[cfg(not(any(windows, target_os = "linux")))]
            inner: unsupported::UnsupportedDesktop::new(),
        }
    }

    /// Submits the merged desktop keyboard/mouse state and relative pointer
    /// deltas (`dx`, `dy`) for the current tick.
    pub fn submit(&mut self, state: DesktopState, dx: i32, dy: i32) -> Result<(), String> {
        self.inner.submit(state, dx, dy)
    }

    /// Releases all currently held desktop keys and mouse buttons.
    pub fn release(&mut self) -> Result<(), String> {
        self.inner.release()
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = self.inner.release();
    }
}

/// Opens Steam Big Picture Mode via the hardcoded `steam://open/bigpicture` URI.
/// Never accepts user-supplied paths or arguments.
pub fn open_steam_big_picture() -> bool {
    const STEAM_BIG_PICTURE: &str = "steam://open/bigpicture";
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: isize,
                action: *const u16,
                path: *const u16,
                args: *const u16,
                dir: *const u16,
                show: i32,
            ) -> isize;
        }
        use std::os::windows::ffi::OsStrExt;
        let uri: Vec<u16> = std::ffi::OsStr::new(STEAM_BIG_PICTURE)
            .encode_wide()
            .chain([0])
            .collect();
        let open = [111u16, 112, 101, 110, 0];
        let status = unsafe {
            ShellExecuteW(
                0,
                open.as_ptr(),
                uri.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        status > 32
    }
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};
        if let Ok(mut child) = Command::new("/usr/bin/xdg-open")
            .arg(STEAM_BIG_PICTURE)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let _ = std::thread::Builder::new()
                .name("padrelay-bigpic".into())
                .spawn(move || {
                    let _ = child.wait();
                });
            true
        } else {
            false
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exact 113 Virtual-Key codes from `standalone/controls.go` and `linux/src/controls.cpp`.
    fn catalog_113_vks() -> Vec<u8> {
        let mut vks = Vec::with_capacity(113);
        // Primary 21
        vks.extend_from_slice(&[
            0x20, 0x0D, 0x1B, 0x09, 0x08, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x26, 0x28, 0x25,
            0x27, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22,
        ]);
        // Letters A..=Z (26)
        vks.extend(b'A'..=b'Z');
        // Digits 0..=9 (10)
        vks.extend(b'0'..=b'9');
        // Function keys F1..=F24 (24)
        vks.extend(0x70..=0x87);
        // Numpad 96..=111 (16)
        vks.extend(96u8..=111u8);
        // Extra 16
        vks.extend_from_slice(&[
            20, 19, 144, 145, 93, 186, 187, 188, 189, 190, 191, 192, 219, 220, 221, 222,
        ]);
        vks
    }

    #[test]
    fn all_113_catalog_keys_are_mapped_and_distinct() {
        let vks = catalog_113_vks();
        assert_eq!(vks.len(), 113);

        let mut seen_vk = [false; 256];
        let mut seen_evdev = [false; 256];
        for vk in vks {
            assert!(!seen_vk[vk as usize], "duplicate vk {vk}");
            seen_vk[vk as usize] = true;

            let evdev = VK_TO_EVDEV[vk as usize];
            assert_ne!(evdev, 0, "unmapped catalog vk {vk}");
            assert!(evdev < 256, "evdev code {evdev} exceeds 255 for vk {vk}");
            assert!(
                !seen_evdev[evdev as usize],
                "duplicate evdev {evdev} for catalog vk {vk}"
            );
            seen_evdev[evdev as usize] = true;

            let mask_bit = SUPPORTED_VK_MASK[vk as usize / 64] & (1u64 << (vk % 64));
            assert_ne!(mask_bit, 0, "vk {vk} missing from SUPPORTED_VK_MASK");
        }
        assert_eq!(VK_TO_EVDEV[0], 0);
        assert_eq!(SUPPORTED_VK_MASK[0] & 1, 0);
    }

    #[test]
    fn wheel_edge_triggers_only_on_rising_edge() {
        assert_eq!(wheel_delta_from_edge(0, MOUSE_WHEEL_UP), 1);
        assert_eq!(wheel_delta_from_edge(MOUSE_WHEEL_UP, MOUSE_WHEEL_UP), 0);
        assert_eq!(wheel_delta_from_edge(MOUSE_WHEEL_UP, 0), 0);
        assert_eq!(wheel_delta_from_edge(0, MOUSE_WHEEL_DOWN), -1);
        assert_eq!(wheel_delta_from_edge(MOUSE_WHEEL_DOWN, MOUSE_WHEEL_DOWN), 0);
        assert_eq!(wheel_delta_from_edge(MOUSE_WHEEL_DOWN, 0), 0);
        assert_eq!(
            wheel_delta_from_edge(0, MOUSE_WHEEL_UP | MOUSE_WHEEL_DOWN),
            0
        );
    }

    #[test]
    fn idle_desktop_does_not_fail_or_inject() {
        let mut desktop = Desktop::new();
        assert!(desktop.submit(DesktopState::default(), 0, 0).is_ok());
        assert!(desktop.release().is_ok());
    }

    #[test]
    fn unsupported_backend_is_noop_when_idle_and_errors_when_active() {
        let mut u = unsupported::UnsupportedDesktop::new();
        assert!(u.submit(DesktopState::default(), 0, 0).is_ok());
        assert!(u.release().is_ok());

        // Unmapped bit 0 and unused mouse bit 7 stay no-op
        let noise = DesktopState {
            keys: [1, 0, 0, 0],
            mouse: 0x80,
        };
        assert!(u.submit(noise, 0, 0).is_ok());

        // Active key returns stable error
        let mut key_a = DesktopState::default();
        key_a.keys[b'A' as usize / 64] |= 1u64 << (b'A' % 64);
        assert_eq!(
            u.submit(key_a, 0, 0).unwrap_err(),
            unsupported::UNSUPPORTED_MSG
        );

        // Motion returns stable error
        assert_eq!(
            u.submit(DesktopState::default(), 5, 0).unwrap_err(),
            unsupported::UNSUPPORTED_MSG
        );

        // Wheel rising edge errors once, held does not re-trigger
        let wheel_up = DesktopState {
            keys: [0; 4],
            mouse: MOUSE_WHEEL_UP,
        };
        assert_eq!(
            u.submit(wheel_up, 0, 0).unwrap_err(),
            unsupported::UNSUPPORTED_MSG
        );
        assert!(u.submit(wheel_up, 0, 0).is_ok());
        assert!(u.release().is_ok());
    }
}
