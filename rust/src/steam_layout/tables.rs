//! Static protocol tables and label sanitization for Steam VDF -> `padrelay-layout-1`.
//!
//! Aligned with `standalone/controls.go`, `standalone/profiles.go`,
//! `standalone/steam_layout.go`, and `linux/gui/sharing.py`.

pub(super) const MAX_LABEL_CHARS: usize = 128;
pub(super) const DEFAULT_TRIGGER_THRESHOLD: i32 = 70;

pub(super) struct ButtonSource {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    pub(super) can_activate: bool,
}

/// All 48 canonical PadRelay button sources.
pub(super) const BUTTON_SOURCES: [ButtonSource; 48] = [
    ButtonSource {
        id: "a",
        label: "A",
        can_activate: true,
    },
    ButtonSource {
        id: "b",
        label: "B",
        can_activate: true,
    },
    ButtonSource {
        id: "x",
        label: "X",
        can_activate: true,
    },
    ButtonSource {
        id: "y",
        label: "Y",
        can_activate: true,
    },
    ButtonSource {
        id: "lb",
        label: "Left bumper",
        can_activate: true,
    },
    ButtonSource {
        id: "rb",
        label: "Right bumper",
        can_activate: true,
    },
    ButtonSource {
        id: "ls",
        label: "Left stick click",
        can_activate: true,
    },
    ButtonSource {
        id: "rs",
        label: "Right stick click",
        can_activate: true,
    },
    ButtonSource {
        id: "back",
        label: "View",
        can_activate: true,
    },
    ButtonSource {
        id: "start",
        label: "Menu",
        can_activate: true,
    },
    ButtonSource {
        id: "guide",
        label: "Steam button",
        can_activate: true,
    },
    ButtonSource {
        id: "up",
        label: "D-pad up",
        can_activate: true,
    },
    ButtonSource {
        id: "down",
        label: "D-pad down",
        can_activate: true,
    },
    ButtonSource {
        id: "left",
        label: "D-pad left",
        can_activate: true,
    },
    ButtonSource {
        id: "right",
        label: "D-pad right",
        can_activate: true,
    },
    ButtonSource {
        id: "r4",
        label: "R4",
        can_activate: true,
    },
    ButtonSource {
        id: "l4",
        label: "L4",
        can_activate: true,
    },
    ButtonSource {
        id: "r5",
        label: "R5",
        can_activate: true,
    },
    ButtonSource {
        id: "l5",
        label: "L5",
        can_activate: true,
    },
    ButtonSource {
        id: "quick",
        label: "Quick access button",
        can_activate: true,
    },
    ButtonSource {
        id: "rpad-click",
        label: "Right pad click",
        can_activate: true,
    },
    ButtonSource {
        id: "lpad-click",
        label: "Left pad click",
        can_activate: true,
    },
    ButtonSource {
        id: "lt",
        label: "L2 full pull",
        can_activate: true,
    },
    ButtonSource {
        id: "rt",
        label: "R2 full pull",
        can_activate: true,
    },
    ButtonSource {
        id: "lt-soft",
        label: "L2 soft pull",
        can_activate: true,
    },
    ButtonSource {
        id: "rt-soft",
        label: "R2 soft pull",
        can_activate: true,
    },
    ButtonSource {
        id: "lpad-touch",
        label: "Left pad touch",
        can_activate: true,
    },
    ButtonSource {
        id: "rpad-touch",
        label: "Right pad touch",
        can_activate: true,
    },
    ButtonSource {
        id: "ls-touch",
        label: "Left stick touch",
        can_activate: true,
    },
    ButtonSource {
        id: "rs-touch",
        label: "Right stick touch",
        can_activate: true,
    },
    ButtonSource {
        id: "lg-touch",
        label: "Left grip touch",
        can_activate: true,
    },
    ButtonSource {
        id: "rg-touch",
        label: "Right grip touch",
        can_activate: true,
    },
    ButtonSource {
        id: "lpad-up",
        label: "Left pad D-pad up",
        can_activate: false,
    },
    ButtonSource {
        id: "lpad-down",
        label: "Left pad D-pad down",
        can_activate: false,
    },
    ButtonSource {
        id: "lpad-left",
        label: "Left pad D-pad left",
        can_activate: false,
    },
    ButtonSource {
        id: "lpad-right",
        label: "Left pad D-pad right",
        can_activate: false,
    },
    ButtonSource {
        id: "rpad-up",
        label: "Right pad D-pad up",
        can_activate: false,
    },
    ButtonSource {
        id: "rpad-down",
        label: "Right pad D-pad down",
        can_activate: false,
    },
    ButtonSource {
        id: "rpad-left",
        label: "Right pad D-pad left",
        can_activate: false,
    },
    ButtonSource {
        id: "rpad-right",
        label: "Right pad D-pad right",
        can_activate: false,
    },
    ButtonSource {
        id: "ls-up",
        label: "Left stick up",
        can_activate: false,
    },
    ButtonSource {
        id: "ls-down",
        label: "Left stick down",
        can_activate: false,
    },
    ButtonSource {
        id: "ls-left",
        label: "Left stick left",
        can_activate: false,
    },
    ButtonSource {
        id: "ls-right",
        label: "Left stick right",
        can_activate: false,
    },
    ButtonSource {
        id: "rs-up",
        label: "Right stick up",
        can_activate: false,
    },
    ButtonSource {
        id: "rs-down",
        label: "Right stick down",
        can_activate: false,
    },
    ButtonSource {
        id: "rs-left",
        label: "Right stick left",
        can_activate: false,
    },
    ButtonSource {
        id: "rs-right",
        label: "Right stick right",
        can_activate: false,
    },
];

pub(super) fn find_button_source(id: &str) -> Option<&'static ButtonSource> {
    BUTTON_SOURCES.iter().find(|s| s.id == id)
}

pub(super) struct AxisSource {
    pub(super) id: &'static str,
    pub(super) default_deadzone: i32,
    pub(super) allowed_targets: &'static [&'static str],
}

pub(super) const AXIS_SOURCES: [AxisSource; 7] = [
    AxisSource {
        id: "left-stick",
        default_deadzone: 0,
        allowed_targets: &["left-stick", "right-stick", "off", "d-pad", "mouse"],
    },
    AxisSource {
        id: "right-stick",
        default_deadzone: 0,
        allowed_targets: &["right-stick", "left-stick", "off", "d-pad", "mouse"],
    },
    AxisSource {
        id: "left-trigger",
        default_deadzone: 0,
        allowed_targets: &["left-trigger", "right-trigger", "off"],
    },
    AxisSource {
        id: "right-trigger",
        default_deadzone: 0,
        allowed_targets: &["right-trigger", "left-trigger", "off"],
    },
    AxisSource {
        id: "left-pad",
        default_deadzone: 18,
        allowed_targets: &[
            "off",
            "mouse",
            "left-stick",
            "right-stick",
            "d-pad",
            "click-d-pad",
        ],
    },
    AxisSource {
        id: "right-pad",
        default_deadzone: 18,
        allowed_targets: &[
            "off",
            "mouse",
            "left-stick",
            "right-stick",
            "d-pad",
            "click-d-pad",
        ],
    },
    AxisSource {
        id: "gyro",
        default_deadzone: 4,
        allowed_targets: &["off", "mouse", "left-stick", "right-stick"],
    },
];

pub(super) fn find_axis_source(id: &str) -> Option<&'static AxisSource> {
    AXIS_SOURCES.iter().find(|a| a.id == id)
}

/// Map a Steam `group_source_bindings` source token to `(padrelay_axis_id, input_prefix)`.
pub(super) fn steam_axis_group(src: &str) -> Option<(&'static str, &'static str)> {
    match src {
        "joystick" => Some(("left-stick", "ls")),
        "right_joystick" => Some(("right-stick", "rs")),
        "left_trigger" => Some(("left-trigger", "lt")),
        "right_trigger" => Some(("right-trigger", "rt")),
        "left_trackpad" => Some(("left-pad", "lpad")),
        "right_trackpad" => Some(("right-pad", "rpad")),
        "gyro" => Some(("gyro", "")),
        _ => None,
    }
}

/// Map a Steam digital button input key to a PadRelay button source ID.
pub(super) fn steam_button_input(key: &str) -> Option<&'static str> {
    match key {
        "button_a" => Some("a"),
        "button_b" => Some("b"),
        "button_x" => Some("x"),
        "button_y" => Some("y"),
        "button_back_left" | "button_back_left_upper" => Some("l4"),
        "button_back_right" | "button_back_right_upper" => Some("r4"),
        "button_back_left_lower" => Some("l5"),
        "button_back_right_lower" => Some("r5"),
        "button_menu" => Some("back"),
        "button_escape" => Some("start"),
        "left_bumper" => Some("lb"),
        "right_bumper" => Some("rb"),
        "dpad_north" => Some("up"),
        "dpad_south" => Some("down"),
        "dpad_east" => Some("right"),
        "dpad_west" => Some("left"),
        _ => None,
    }
}

/// Convert a Steam binding `(kind, name)` pair (both lowercased) into a canonical
/// PadRelay `padrelay-layout-1` output ID (`a`..`rt`, `mouse-*`, `wheel-*`, `key-<vk>`).
pub(super) fn steam_output(kind: &str, name: &str) -> Option<String> {
    match kind {
        "xinput_button" => {
            let mapped = match name {
                "select" => "back",
                "shoulder_left" => "lb",
                "shoulder_right" => "rb",
                "joystick_left" => "ls",
                "joystick_right" => "rs",
                "trigger_left" => "lt",
                "trigger_right" => "rt",
                other => other.strip_prefix("dpad_").unwrap_or(other),
            };
            if is_xbox_output(mapped) {
                Some(mapped.to_owned())
            } else {
                None
            }
        }
        "mouse_button" => match name {
            "left" => Some("mouse-left".to_owned()),
            "right" => Some("mouse-right".to_owned()),
            "middle" => Some("mouse-middle".to_owned()),
            "back" => Some("mouse-back".to_owned()),
            "forward" => Some("mouse-forward".to_owned()),
            _ => None,
        },
        "mouse_wheel" => match name {
            "scroll_up" => Some("wheel-up".to_owned()),
            "scroll_down" => Some("wheel-down".to_owned()),
            _ => None,
        },
        "key_press" => {
            let aliased = match name {
                "return" => "enter",
                "capslock" => "caps_lock",
                "forward_slash" => "/",
                "single_quote" => "'",
                "backslash" => "\\",
                "comma" => ",",
                "period" => ".",
                "semicolon" => ";",
                "minus" => "-",
                "equal" => "=",
                other => other,
            };
            let stripped = aliased.strip_suffix("_arrow").unwrap_or(aliased);
            let normalized = stripped.replace("control", "ctrl").replace('_', " ");
            key_name_to_vk(&normalized).map(|vk| format!("key-{vk}"))
        }
        _ => None,
    }
}

fn is_xbox_output(id: &str) -> bool {
    matches!(
        id,
        "a" | "b"
            | "x"
            | "y"
            | "lb"
            | "rb"
            | "ls"
            | "rs"
            | "back"
            | "start"
            | "guide"
            | "up"
            | "down"
            | "left"
            | "right"
            | "lt"
            | "rt"
    )
}

/// Match a lowercased keyboard name (without `"Keyboard "` prefix) to its Windows VK code.
/// Matches `standalone/controls.go` and `rust/src/actions.rs` (113 supported keys).
fn key_name_to_vk(name: &str) -> Option<u8> {
    if name.len() == 1 {
        let b = name.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some(b.to_ascii_uppercase());
        }
        if b.is_ascii_digit() {
            return Some(b);
        }
    }
    if let Some(num) = name.strip_prefix('f')
        && let Ok(n) = num.parse::<u8>()
        && (1..=24).contains(&n)
    {
        return Some(0x6F + n);
    }
    match name {
        "space" => Some(0x20),
        "enter" => Some(0x0D),
        "escape" => Some(0x1B),
        "tab" => Some(0x09),
        "backspace" => Some(0x08),
        "left shift" => Some(0xA0),
        "right shift" => Some(0xA1),
        "left ctrl" => Some(0xA2),
        "right ctrl" => Some(0xA3),
        "left alt" => Some(0xA4),
        "right alt" => Some(0xA5),
        "up" => Some(0x26),
        "down" => Some(0x28),
        "left" => Some(0x25),
        "right" => Some(0x27),
        "insert" => Some(0x2D),
        "delete" => Some(0x2E),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "page up" => Some(0x21),
        "page down" => Some(0x22),
        "caps lock" => Some(20),
        "pause" => Some(19),
        "num lock" => Some(144),
        "scroll lock" => Some(145),
        "menu" => Some(93),
        ";" => Some(186),
        "=" => Some(187),
        "," => Some(188),
        "-" => Some(189),
        "." => Some(190),
        "/" => Some(191),
        "grave" => Some(192),
        "[" => Some(219),
        "\\" => Some(220),
        "]" => Some(221),
        "'" => Some(222),
        "numpad 0" => Some(96),
        "numpad 1" => Some(97),
        "numpad 2" => Some(98),
        "numpad 3" => Some(99),
        "numpad 4" => Some(100),
        "numpad 5" => Some(101),
        "numpad 6" => Some(102),
        "numpad 7" => Some(103),
        "numpad 8" => Some(104),
        "numpad 9" => Some(105),
        "numpad *" => Some(106),
        "numpad +" => Some(107),
        "numpad separator" => Some(108),
        "numpad -" => Some(109),
        "numpad ." => Some(110),
        "numpad /" => Some(111),
        "left win" => Some(91),
        "right win" => Some(92),
        "volume mute" => Some(173),
        "volume down" => Some(174),
        "volume up" => Some(175),
        "media next" => Some(176),
        "media previous" => Some(177),
        "media stop" => Some(178),
        "media play/pause" => Some(179),
        _ => None,
    }
}

pub(super) fn is_forbidden_label_char(c: char) -> bool {
    c.is_control() || matches!(c as u32, 0x2028..=0x202E | 0x2066..=0x2069)
}

pub(super) fn is_safe_label(s: &str) -> bool {
    s.chars().count() <= MAX_LABEL_CHARS && !s.chars().any(is_forbidden_label_char)
}

/// Sanitize an untrusted Steam display name to at most 128 safe Unicode scalar values.
/// Matches `standalone/steam_layout.go` `steamLabel`.
pub(super) fn steam_label(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars().take(MAX_LABEL_CHARS) {
        if is_forbidden_label_char(ch) {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    let clean = out.trim();
    if clean.is_empty() {
        fallback.to_owned()
    } else {
        clean.to_owned()
    }
}
