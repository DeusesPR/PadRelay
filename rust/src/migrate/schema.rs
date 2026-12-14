//! Shared canonical tables, safety bounds, and portable layout wire types
//! for isolated legacy profile migration.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub(crate) const FORMAT: &str = "padrelay-layout-1";

pub(crate) const MAX_WINDOWS_BYTES: usize = 12 * 1024 * 1024;
pub(crate) const MAX_CONF_BYTES: usize = 512 * 1024;
pub(crate) const MAX_LINUX_GAMES_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_STAGED_JSON_BYTES: usize = 8 * 1024 * 1024;

pub(crate) const MAX_JSON_DEPTH: usize = 32;
pub(crate) const MAX_WINDOWS_JSON_CONTAINERS: usize = 65_536;
pub(crate) const MAX_GAMES_JSON_CONTAINERS: usize = 16_384;
pub(crate) const MAX_CONF_LINES: usize = 16_384;

pub(crate) const MAX_GAMES: usize = 256;
pub(crate) const MAX_EXECUTABLES_PER_GAME: usize = 16;
pub(crate) const MAX_LAYERS: usize = 32;
pub(crate) const MAX_NAME_CHARS: usize = 128;
pub(crate) const MAX_PATH_BYTES: usize = 4096;
pub(crate) const MAX_WARNINGS: usize = 64;

pub(crate) const DEFAULT_RATE: i32 = 10;
pub(crate) const MIN_RATE: i32 = 1;
pub(crate) const MAX_RATE: i32 = 25;
pub(crate) const MIN_DELAY_MS: i32 = 50;
pub(crate) const MAX_DELAY_MS: i32 = 3000;
pub(crate) const MAX_HOLD_MS: i32 = 3000;

pub(crate) const BUILTIN_SOUND: &str = "chime";

pub(crate) const INPUTS: [&str; 48] = [
    "a",
    "b",
    "x",
    "y",
    "lb",
    "rb",
    "ls",
    "rs",
    "back",
    "start",
    "guide",
    "up",
    "down",
    "left",
    "right",
    "r4",
    "l4",
    "r5",
    "l5",
    "quick",
    "rpad-click",
    "lpad-click",
    "lt",
    "rt",
    "lt-soft",
    "rt-soft",
    "ls-touch",
    "rs-touch",
    "lg-touch",
    "rg-touch",
    "lpad-touch",
    "rpad-touch",
    "lpad-up",
    "lpad-down",
    "lpad-left",
    "lpad-right",
    "rpad-up",
    "rpad-down",
    "rpad-left",
    "rpad-right",
    "ls-up",
    "ls-down",
    "ls-left",
    "ls-right",
    "rs-up",
    "rs-down",
    "rs-left",
    "rs-right",
];

pub(crate) const OUTPUTS: [&str; 139] = [
    "",
    "a",
    "b",
    "x",
    "y",
    "lb",
    "rb",
    "ls",
    "rs",
    "back",
    "start",
    "guide",
    "up",
    "down",
    "left",
    "right",
    "lt",
    "rt",
    "open-editor",
    "mouse-left",
    "mouse-right",
    "mouse-middle",
    "mouse-back",
    "mouse-forward",
    "wheel-up",
    "wheel-down",
    "key-32",
    "key-13",
    "key-27",
    "key-9",
    "key-8",
    "key-160",
    "key-161",
    "key-162",
    "key-163",
    "key-164",
    "key-165",
    "key-38",
    "key-40",
    "key-37",
    "key-39",
    "key-45",
    "key-46",
    "key-36",
    "key-35",
    "key-33",
    "key-34",
    "key-65",
    "key-66",
    "key-67",
    "key-68",
    "key-69",
    "key-70",
    "key-71",
    "key-72",
    "key-73",
    "key-74",
    "key-75",
    "key-76",
    "key-77",
    "key-78",
    "key-79",
    "key-80",
    "key-81",
    "key-82",
    "key-83",
    "key-84",
    "key-85",
    "key-86",
    "key-87",
    "key-88",
    "key-89",
    "key-90",
    "key-48",
    "key-49",
    "key-50",
    "key-51",
    "key-52",
    "key-53",
    "key-54",
    "key-55",
    "key-56",
    "key-57",
    "key-112",
    "key-113",
    "key-114",
    "key-115",
    "key-116",
    "key-117",
    "key-118",
    "key-119",
    "key-120",
    "key-121",
    "key-122",
    "key-123",
    "key-124",
    "key-125",
    "key-126",
    "key-127",
    "key-128",
    "key-129",
    "key-130",
    "key-131",
    "key-132",
    "key-133",
    "key-134",
    "key-135",
    "key-96",
    "key-97",
    "key-98",
    "key-99",
    "key-100",
    "key-101",
    "key-102",
    "key-103",
    "key-104",
    "key-105",
    "key-106",
    "key-107",
    "key-108",
    "key-109",
    "key-110",
    "key-111",
    "key-20",
    "key-19",
    "key-144",
    "key-145",
    "key-93",
    "key-186",
    "key-187",
    "key-188",
    "key-189",
    "key-190",
    "key-191",
    "key-192",
    "key-219",
    "key-220",
    "key-221",
    "key-222",
];

pub(crate) const AXIS_NAMES: [&str; 7] = [
    "left-stick",
    "right-stick",
    "left-trigger",
    "right-trigger",
    "left-pad",
    "right-pad",
    "gyro",
];

pub(crate) const CURVES: [&str; 3] = ["linear", "precision", "aggressive"];

pub(crate) const WIRE_MODES: [&str; 10] = [
    "held",
    "toggle",
    "rapid-held",
    "rapid-toggle",
    "tap",
    "long",
    "double",
    "press",
    "release",
    "press-release",
];

/// Canonical `padrelay-layout-1` envelope staged in [`crate::migrate::Controls::json`].
/// Field names match `layout::LayoutFile` (which uses `#[serde(deny_unknown_fields)]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireLayout {
    pub(crate) format: String,
    #[serde(rename = "Title", default, skip_serializing_if = "Option::is_none")]
    pub(crate) title: Option<String>,
    #[serde(rename = "Profile")]
    pub(crate) profile: WireProfile,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireProfile {
    #[serde(
        rename = "gameRumbleReduction",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) game_rumble_reduction: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sets: Option<Vec<WireActionSet>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) bindings: Option<BTreeMap<String, WireBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) axes: Option<BTreeMap<String, WireAxis>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireActionSet {
    #[serde(rename = "onSound", default, skip_serializing_if = "Option::is_none")]
    pub(crate) on_sound: Option<String>,
    #[serde(rename = "offSound", default, skip_serializing_if = "Option::is_none")]
    pub(crate) off_sound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) vibration: Option<i32>,
    #[serde(rename = "pulseMs", default, skip_serializing_if = "Option::is_none")]
    pub(crate) pulse_ms: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) notice: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) second: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) toggle: Option<bool>,
    #[serde(rename = "holdMs", default, skip_serializing_if = "Option::is_none")]
    pub(crate) hold_ms: Option<i32>,
    pub(crate) name: String,
    pub(crate) hold: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) bindings: Option<BTreeMap<String, WireBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) axes: Option<BTreeMap<String, WireAxis>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) also: Option<String>,
    #[serde(rename = "delayMs", default, skip_serializing_if = "Option::is_none")]
    pub(crate) delay_ms: Option<i32>,
    pub(crate) output: String,
    pub(crate) mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) rate: Option<i32>,
}

impl WireBinding {
    pub(crate) fn off() -> Self {
        Self {
            also: None,
            delay_ms: None,
            output: String::new(),
            mode: "held".to_string(),
            rate: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct WireAxis {
    pub(crate) target: String,
    pub(crate) deadzone: u8,
    pub(crate) sensitivity: u16,
    pub(crate) curve: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) radial: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) invert_x: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) invert_y: bool,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub(crate) threshold: u8,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub(crate) soft: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) activation: Option<String>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

pub(crate) fn input_index(name: &str) -> Option<usize> {
    INPUTS.iter().position(|&s| s == name)
}

pub(crate) fn can_activate(index: usize) -> bool {
    index < 32
}

pub(crate) fn is_valid_output(name: &str) -> bool {
    OUTPUTS.contains(&name)
}

pub(crate) fn axis_index(name: &str) -> Option<usize> {
    AXIS_NAMES.iter().position(|&s| s == name)
}

pub(crate) fn axis_target_allowed(axis_idx: usize, target: &str) -> bool {
    match axis_idx {
        0 | 1 => matches!(
            target,
            "left-stick" | "right-stick" | "d-pad" | "mouse" | "off"
        ),
        2 | 3 => matches!(target, "left-trigger" | "right-trigger" | "off"),
        4 | 5 => matches!(
            target,
            "off" | "mouse" | "left-stick" | "right-stick" | "d-pad" | "click-d-pad"
        ),
        6 => matches!(target, "off" | "mouse" | "left-stick" | "right-stick"),
        _ => false,
    }
}

pub(crate) fn is_valid_curve(curve: &str) -> bool {
    CURVES.contains(&curve)
}

pub(crate) fn is_valid_wire_mode(mode: &str) -> bool {
    WIRE_MODES.contains(&mode)
}

pub(crate) fn is_rapid_mode(mode: &str) -> bool {
    matches!(mode, "rapid-held" | "rapid-toggle")
}

pub(crate) fn is_timed_mode(mode: &str) -> bool {
    matches!(mode, "tap" | "long" | "double")
}

pub(crate) fn is_valid_vibration(v: i32) -> bool {
    if v == 0 {
        return true;
    }
    if !(0..=255).contains(&v) {
        return false;
    }
    let strength = v % 10;
    let balance = v / 10;
    (1..=3).contains(&strength) && balance < 6
}

pub(crate) fn is_valid_pulse_ms(v: i32) -> bool {
    matches!(v, 0 | 60 | 220)
}

pub(crate) fn is_valid_custom_sound_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn is_valid_sound_ref(id: &str) -> bool {
    id.is_empty() || id == BUILTIN_SOUND || is_valid_custom_sound_id(id)
}

pub(crate) fn is_forbidden_label_char(c: char) -> bool {
    c.is_control() || matches!(c as u32, 0x2028..=0x202E | 0x2066..=0x2069)
}

pub(crate) fn is_safe_label(s: &str, max_chars: usize) -> bool {
    s.chars().count() <= max_chars && !s.chars().any(is_forbidden_label_char)
}

pub(crate) fn validate_layer_name(name: &str) -> Result<String, String> {
    if !is_safe_label(name, MAX_NAME_CHARS) {
        return Err(format!(
            "action set name contains forbidden characters or exceeds {MAX_NAME_CHARS} characters"
        ));
    }
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("action set name cannot be empty".to_string());
    }
    if trimmed.eq_ignore_ascii_case("base") {
        return Err("action set name 'Base' is reserved".to_string());
    }
    Ok(trimmed.to_string())
}

pub(crate) fn shortcut_mask(source: usize, second: Option<usize>) -> u64 {
    let bit = |n: usize| if can_activate(n) { 1u64 << n } else { 0 };
    bit(source) | second.map_or(0, bit)
}

pub(crate) fn check_json_bounds(
    raw: &[u8],
    max_bytes: usize,
    max_containers: usize,
) -> Result<&str, String> {
    if raw.len() > max_bytes {
        return Err(format!("input exceeds maximum size of {max_bytes} bytes"));
    }
    if raw.contains(&0) {
        return Err("input contains NUL bytes".to_string());
    }
    let text = std::str::from_utf8(raw).map_err(|e| format!("input is not valid UTF-8: {e}"))?;

    let mut in_str = false;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut containers = 0usize;

    for &byte in raw {
        if in_str {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_str = false;
            }
            continue;
        }
        match byte {
            b'"' => in_str = true,
            b'{' | b'[' => {
                depth += 1;
                containers += 1;
                if depth > MAX_JSON_DEPTH || containers > max_containers {
                    return Err("JSON input is too complex or deeply nested".to_string());
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }

    Ok(text)
}

pub(crate) fn stage_layout_json(layout: &WireLayout) -> Result<Vec<u8>, String> {
    let mut json = serde_json::to_vec_pretty(layout)
        .map_err(|e| format!("failed to stage layout JSON: {e}"))?;
    json.push(b'\n');
    if json.len() > MAX_STAGED_JSON_BYTES {
        return Err(format!(
            "staged layout exceeds maximum size of {MAX_STAGED_JSON_BYTES} bytes"
        ));
    }
    Ok(json)
}

pub(crate) fn push_warning(warnings: &mut Vec<String>, message: impl Into<String>) {
    let msg = message.into();
    if msg.is_empty() || warnings.iter().any(|w| w == &msg) {
        return;
    }
    if warnings.len() < MAX_WARNINGS {
        warnings.push(msg);
    } else if warnings.len() == MAX_WARNINGS {
        warnings.push("Additional migration warnings were omitted.".to_string());
    }
}
