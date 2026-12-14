//! Isolated decoder for legacy Windows `standalone-profiles.json`.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use super::Controls;
use super::schema::{
    FORMAT, MAX_DELAY_MS, MAX_EXECUTABLES_PER_GAME, MAX_GAMES, MAX_HOLD_MS, MAX_LAYERS,
    MAX_NAME_CHARS, MAX_PATH_BYTES, MAX_RATE, MAX_WINDOWS_BYTES, MAX_WINDOWS_JSON_CONTAINERS,
    MIN_DELAY_MS, MIN_RATE, WireActionSet, WireAxis, WireBinding, WireLayout, WireProfile,
    axis_index, axis_target_allowed, can_activate, check_json_bounds, input_index, is_rapid_mode,
    is_safe_label, is_timed_mode, is_valid_curve, is_valid_custom_sound_id, is_valid_output,
    is_valid_pulse_ms, is_valid_sound_ref, is_valid_vibration, is_valid_wire_mode, push_warning,
    shortcut_mask, stage_layout_json, validate_layer_name,
};

#[derive(Deserialize)]
struct RawProfileSet {
    #[serde(rename = "batteryAlert", default)]
    battery_alert: Option<i32>,
    #[serde(default)]
    calibration: Option<Value>,
    #[serde(default)]
    default: Option<RawProfile>,
    #[serde(default)]
    games: Vec<RawProfile>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    #[serde(default)]
    title: Option<String>,
    #[serde(rename = "gameRumbleReduction", default)]
    game_rumble_reduction: Option<i32>,
    #[serde(default)]
    sets: Vec<RawActionSet>,
    #[serde(default)]
    executable: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    bindings: BTreeMap<String, RawBinding>,
    #[serde(default)]
    axes: BTreeMap<String, RawAxis>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawActionSet {
    #[serde(rename = "onSound", default)]
    on_sound: Option<String>,
    #[serde(rename = "offSound", default)]
    off_sound: Option<String>,
    #[serde(default)]
    vibration: Option<i32>,
    #[serde(rename = "pulseMs", default)]
    pulse_ms: Option<i32>,
    #[serde(default)]
    notice: Option<i32>,
    #[serde(default)]
    second: Option<String>,
    #[serde(default)]
    toggle: Option<bool>,
    #[serde(rename = "holdMs", default)]
    hold_ms: Option<i32>,
    name: String,
    hold: String,
    #[serde(default)]
    bindings: BTreeMap<String, RawBinding>,
    #[serde(default)]
    axes: BTreeMap<String, RawAxis>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBinding {
    #[serde(default)]
    also: Option<String>,
    #[serde(rename = "delayMs", default)]
    delay_ms: Option<i32>,
    #[serde(default)]
    output: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    rate: Option<i32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawAxis {
    #[serde(default)]
    soft: Option<i32>,
    target: String,
    deadzone: i32,
    sensitivity: i32,
    curve: String,
    #[serde(default)]
    invert_x: bool,
    #[serde(default)]
    invert_y: bool,
    #[serde(default)]
    threshold: Option<i32>,
    #[serde(default)]
    activation: Option<String>,
}

pub(crate) fn decode_windows(bytes: &[u8]) -> Result<Vec<Controls>, String> {
    let text = check_json_bounds(bytes, MAX_WINDOWS_BYTES, MAX_WINDOWS_JSON_CONTAINERS)?;
    let parsed: RawProfileSet =
        serde_json::from_str(text).map_err(|e| format!("invalid standalone-profiles.json: {e}"))?;

    let default_raw = parsed
        .default
        .ok_or_else(|| "standalone-profiles.json is missing the default profile".to_string())?;

    if parsed.games.len() > MAX_GAMES {
        return Err(format!(
            "standalone-profiles.json contains too many game profiles (max {MAX_GAMES})"
        ));
    }

    let mut top_warnings = Vec::new();

    if let Some(alert) = parsed.battery_alert {
        if !(0..=50).contains(&alert) || alert % 5 != 0 {
            return Err(
                "invalid batteryAlert value (expected 0 or 5–50 in steps of 5)".to_string(),
            );
        }
        if alert != 0 {
            push_warning(
                &mut top_warnings,
                format!(
                    "Low-battery alert ({alert}%) is a local preference and was not imported into the layout."
                ),
            );
        }
    }

    if let Some(ref cal) = parsed.calibration
        && calibration_has_data(cal)
    {
        push_warning(
            &mut top_warnings,
            "Device calibration from standalone-profiles.json was not imported; recalibrate your controller in PadRelay if needed.",
        );
    }

    for key in parsed.extra.keys() {
        push_warning(
            &mut top_warnings,
            format!("Ignored unsupported top-level setting '{key}' in standalone-profiles.json."),
        );
    }

    // Validate default profile has no game executable association.
    if default_raw
        .executable
        .as_deref()
        .is_some_and(|s| !s.is_empty())
        || !default_raw.aliases.is_empty()
    {
        return Err("the default profile cannot be assigned to a game executable".to_string());
    }

    let mut default_warnings = top_warnings;
    if default_raw
        .title
        .as_deref()
        .is_some_and(|t| !t.trim().is_empty())
    {
        push_warning(
            &mut default_warnings,
            "Default profile title metadata was stripped from the staged layout.",
        );
    }

    let default_profile = convert_profile("default profile", &default_raw, &mut default_warnings)?;
    let default_name = "Default profile".to_string();
    let default_json = stage_layout_json(&WireLayout {
        format: FORMAT.to_string(),
        title: Some(default_name.clone()),
        profile: default_profile,
    })?;

    let mut results = Vec::with_capacity(1 + parsed.games.len());
    results.push(Controls {
        name: default_name,
        executables: Vec::new(),
        json: default_json,
        warnings: default_warnings,
    });

    let mut assigned_paths: HashSet<String> = HashSet::new();

    for (idx, game_raw) in parsed.games.iter().enumerate() {
        let label = format!("game profile {}", idx + 1);
        let primary = game_raw
            .executable
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("{label} is missing an executable path"))?;

        if 1 + game_raw.aliases.len() > MAX_EXECUTABLES_PER_GAME {
            return Err(format!(
                "{label} exceeds maximum of {MAX_EXECUTABLES_PER_GAME} linked executables"
            ));
        }

        let mut executables = Vec::with_capacity(1 + game_raw.aliases.len());
        for path_str in std::iter::once(primary).chain(game_raw.aliases.iter().map(String::as_str))
        {
            let (clean_path, key) =
                validate_windows_executable(path_str).map_err(|e| format!("{label}: {e}"))?;
            if !assigned_paths.insert(key) {
                return Err(format!(
                    "{label}: executable '{}' is assigned more than once",
                    windows_basename(&clean_path)
                ));
            }
            executables.push(PathBuf::from(clean_path));
        }

        let name = resolve_game_name(game_raw.title.as_deref(), primary, &label)?;
        let mut warnings = Vec::new();
        let wire_profile = convert_profile(&name, game_raw, &mut warnings)?;
        let json = stage_layout_json(&WireLayout {
            format: FORMAT.to_string(),
            title: Some(name.clone()),
            profile: wire_profile,
        })?;

        results.push(Controls {
            name,
            executables,
            json,
            warnings,
        });
    }

    Ok(results)
}

fn calibration_has_data(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(items) => items.iter().any(calibration_has_data),
        Value::Object(map) => map.iter().any(|(k, v)| {
            if k.eq_ignore_ascii_case("max") && v.as_i64() == Some(100) {
                return false;
            }
            calibration_has_data(v)
        }),
    }
}

fn resolve_game_name(
    raw_title: Option<&str>,
    executable: &str,
    context: &str,
) -> Result<String, String> {
    if let Some(title) = raw_title {
        let trimmed = title.trim();
        if !trimmed.is_empty() {
            if !is_safe_label(trimmed, MAX_NAME_CHARS) {
                return Err(format!(
                    "{context}: title contains forbidden characters or exceeds {MAX_NAME_CHARS} characters"
                ));
            }
            return Ok(trimmed.to_string());
        }
    }
    let base = windows_basename(executable);
    if base.is_empty() || !is_safe_label(base, MAX_NAME_CHARS) {
        return Err(format!(
            "{context}: executable filename is not a safe label"
        ));
    }
    Ok(base.to_string())
}

fn windows_basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or("")
}

/// Validate a Windows executable path strictly:
/// - absolute drive path (`C:\...` or `C:/...`),
/// - `.exe` extension (case-insensitive) with non-empty stem,
/// - no device namespaces (`\\?\`, `\\.\`), no UNC, no NTFS ADS,
/// - no path traversal (`..`), no wildcards or control chars.
///
/// Returns `(cleaned_original_path, case_folded_dedup_key)`.
fn validate_windows_executable(raw: &str) -> Result<(String, String), String> {
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES {
        return Err("executable path is empty or too long".to_string());
    }
    if raw.starts_with(r"\\?\") || raw.starts_with(r"\\.\") || raw.starts_with(r"\\") {
        return Err("Windows device namespace and UNC paths are not allowed".to_string());
    }
    if raw
        .chars()
        .any(|c| c.is_control() || matches!(c, '*' | '?' | '<' | '>' | '|' | '"'))
    {
        return Err("executable path contains forbidden characters".to_string());
    }

    let bytes = raw.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || (bytes[2] != b'\\' && bytes[2] != b'/')
    {
        return Err("executable path must be an absolute Windows drive path".to_string());
    }
    if raw[2..].contains(':') {
        return Err("executable path cannot contain alternate data streams".to_string());
    }

    let mut clean_segments: Vec<&str> = Vec::new();
    for seg in raw[3..].split(['\\', '/']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("executable path cannot contain path traversal ('..')".to_string());
        }
        clean_segments.push(seg);
    }

    let filename = clean_segments
        .last()
        .copied()
        .ok_or_else(|| "executable path is missing a filename".to_string())?;
    if filename.len() <= 4 || !filename[filename.len() - 4..].eq_ignore_ascii_case(".exe") {
        return Err("executable path must end with .exe".to_string());
    }
    if filename.ends_with(' ') || filename.ends_with('.') {
        return Err("executable filename cannot end with a space or dot".to_string());
    }

    let drive = (bytes[0] as char).to_ascii_uppercase();
    let mut normalized = String::with_capacity(raw.len());
    normalized.push(drive);
    normalized.push(':');
    for seg in &clean_segments {
        normalized.push('\\');
        normalized.push_str(seg);
    }
    let key = normalized.to_lowercase();
    Ok((normalized, key))
}

fn convert_profile(
    context: &str,
    raw: &RawProfile,
    warnings: &mut Vec<String>,
) -> Result<WireProfile, String> {
    let reduction = raw.game_rumble_reduction.unwrap_or(0);
    if !(0..=100).contains(&reduction) || reduction % 25 != 0 {
        return Err(format!(
            "{context}: invalid gameRumbleReduction {reduction} (expected 0–100 in steps of 25)"
        ));
    }

    let bindings = convert_bindings(context, &raw.bindings)?;
    let axes = convert_axes(context, &raw.axes)?;

    if raw.sets.len() > MAX_LAYERS {
        return Err(format!(
            "{context}: too many action sets (max {MAX_LAYERS})"
        ));
    }

    let mut sets = Vec::with_capacity(raw.sets.len());
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut seen_masks: HashSet<u64> = HashSet::new();

    for (idx, raw_set) in raw.sets.iter().enumerate() {
        let set_name = validate_layer_name(&raw_set.name)
            .map_err(|e| format!("{context}: set {}: {e}", idx + 1))?;
        let set_ctx = format!("{context}: set '{set_name}'");

        if !seen_names.insert(set_name.to_ascii_lowercase()) {
            return Err(format!("{set_ctx}: duplicate action set name"));
        }

        let source = input_index(&raw_set.hold)
            .filter(|&i| can_activate(i))
            .ok_or_else(|| format!("{set_ctx}: invalid hold button '{}'", raw_set.hold))?;

        let second = match raw_set.second.as_deref().filter(|s| !s.is_empty()) {
            Some(sec_name) => {
                let sec_idx = input_index(sec_name)
                    .filter(|&i| can_activate(i))
                    .ok_or_else(|| format!("{set_ctx}: invalid second button '{sec_name}'"))?;
                if sec_idx == source {
                    return Err(format!(
                        "{set_ctx}: second button must differ from hold button"
                    ));
                }
                Some((sec_idx, sec_name.to_string()))
            }
            None => None,
        };

        let mask = shortcut_mask(source, second.as_ref().map(|(i, _)| *i));
        if !seen_masks.insert(mask) {
            return Err(format!(
                "{set_ctx}: shortcut duplicates an earlier action set"
            ));
        }

        let hold_ms = raw_set.hold_ms.unwrap_or(0);
        if !(0..=MAX_HOLD_MS).contains(&hold_ms) {
            return Err(format!(
                "{set_ctx}: holdMs {hold_ms} out of range (0–{MAX_HOLD_MS})"
            ));
        }

        let vibration = raw_set.vibration.unwrap_or(0);
        if !is_valid_vibration(vibration) {
            return Err(format!("{set_ctx}: invalid vibration value {vibration}"));
        }

        let pulse_ms = raw_set.pulse_ms.unwrap_or(0);
        if !is_valid_pulse_ms(pulse_ms) {
            return Err(format!("{set_ctx}: invalid pulseMs value {pulse_ms}"));
        }

        let notice = raw_set.notice.unwrap_or(0);
        if !(0..=4).contains(&notice) {
            return Err(format!("{set_ctx}: invalid notice position {notice}"));
        }

        let on_sound = raw_set.on_sound.as_deref().unwrap_or("");
        let off_sound = raw_set.off_sound.as_deref().unwrap_or("");
        if !is_valid_sound_ref(on_sound) || !is_valid_sound_ref(off_sound) {
            return Err(format!("{set_ctx}: invalid feedback sound reference"));
        }
        if is_valid_custom_sound_id(on_sound) || is_valid_custom_sound_id(off_sound) {
            push_warning(
                warnings,
                format!(
                    "Action set '{set_name}' references a custom sound cue; custom audio files are not imported automatically."
                ),
            );
        }

        let set_bindings = convert_bindings(&set_ctx, &raw_set.bindings)?;
        let set_axes = convert_axes(&set_ctx, &raw_set.axes)?;

        sets.push(WireActionSet {
            on_sound: (!on_sound.is_empty()).then(|| on_sound.to_string()),
            off_sound: (!off_sound.is_empty()).then(|| off_sound.to_string()),
            vibration: (vibration != 0).then_some(vibration),
            pulse_ms: (pulse_ms != 0).then_some(pulse_ms),
            notice: (notice != 0).then_some(notice),
            second: second.map(|(_, s)| s),
            toggle: raw_set.toggle.filter(|&t| t),
            hold_ms: (hold_ms != 0).then_some(hold_ms),
            name: set_name,
            hold: raw_set.hold.clone(),
            bindings: (!set_bindings.is_empty()).then_some(set_bindings),
            axes: (!set_axes.is_empty()).then_some(set_axes),
        });
    }

    Ok(WireProfile {
        game_rumble_reduction: (reduction != 0).then_some(reduction),
        sets: (!sets.is_empty()).then_some(sets),
        bindings: (!bindings.is_empty()).then_some(bindings),
        axes: (!axes.is_empty()).then_some(axes),
    })
}

fn convert_bindings(
    context: &str,
    raw: &BTreeMap<String, RawBinding>,
) -> Result<BTreeMap<String, WireBinding>, String> {
    let mut out = BTreeMap::new();
    for (src, b) in raw {
        if input_index(src).is_none() {
            return Err(format!("{context}: unknown input '{src}'"));
        }
        if !is_valid_output(&b.output) {
            return Err(format!(
                "{context}: unsupported output '{}' for '{src}'",
                b.output
            ));
        }
        let also = b.also.as_deref().unwrap_or("");
        if !also.is_empty() && (!is_valid_output(also) || b.output.is_empty() || also == b.output) {
            return Err(format!(
                "{context}: invalid secondary output '{also}' for '{src}'"
            ));
        }
        if !is_valid_wire_mode(&b.mode) {
            return Err(format!(
                "{context}: unsupported binding mode '{}' for '{src}'",
                b.mode
            ));
        }
        if also == "open-editor"
            || (b.output == "open-editor" && (b.mode != "held" || !also.is_empty()))
        {
            return Err(format!(
                "{context}: open-editor must be used alone with held mode for '{src}'"
            ));
        }

        let rate = if is_rapid_mode(&b.mode) {
            let r = b.rate.ok_or_else(|| {
                format!("{context}: rapid mode requires rate ({MIN_RATE}–{MAX_RATE}) for '{src}'")
            })?;
            if !(MIN_RATE..=MAX_RATE).contains(&r) {
                return Err(format!(
                    "{context}: rapid rate {r} out of range ({MIN_RATE}–{MAX_RATE}) for '{src}'"
                ));
            }
            Some(r)
        } else {
            if let Some(r) = b.rate
                && !(0..=MAX_RATE).contains(&r)
            {
                return Err(format!("{context}: invalid rate {r} for '{src}'"));
            }
            None
        };

        let delay_ms = match b.delay_ms {
            Some(d) => {
                if d != 0 && !(MIN_DELAY_MS..=MAX_DELAY_MS).contains(&d) {
                    return Err(format!(
                        "{context}: delayMs {d} out of range ({MIN_DELAY_MS}–{MAX_DELAY_MS}) for '{src}'"
                    ));
                }
                if is_timed_mode(&b.mode) && d > 0 {
                    Some(d)
                } else {
                    None
                }
            }
            None => None,
        };

        if b.output.is_empty() {
            out.insert(src.clone(), WireBinding::off());
        } else {
            out.insert(
                src.clone(),
                WireBinding {
                    also: (!also.is_empty()).then(|| also.to_string()),
                    delay_ms,
                    output: b.output.clone(),
                    mode: b.mode.clone(),
                    rate,
                },
            );
        }
    }
    Ok(out)
}

fn convert_axes(
    context: &str,
    raw: &BTreeMap<String, RawAxis>,
) -> Result<BTreeMap<String, WireAxis>, String> {
    let mut out = BTreeMap::new();
    for (axis_name, a) in raw {
        let idx = axis_index(axis_name)
            .ok_or_else(|| format!("{context}: unknown axis '{axis_name}'"))?;
        if !axis_target_allowed(idx, &a.target) {
            return Err(format!(
                "{context}: unsupported target '{}' for axis '{axis_name}'",
                a.target
            ));
        }
        if !is_valid_curve(&a.curve) {
            return Err(format!(
                "{context}: invalid curve '{}' for axis '{axis_name}'",
                a.curve
            ));
        }
        if !(0..=95).contains(&a.deadzone) || !(1..=300).contains(&a.sensitivity) {
            return Err(format!(
                "{context}: axis '{axis_name}' needs deadzone 0–95% and sensitivity 1–300%"
            ));
        }

        let (threshold, soft) = if matches!(idx, 2 | 3) {
            let t = a.threshold.unwrap_or(0);
            let s = a.soft.unwrap_or(0);
            if !(1..=100).contains(&t) || s < 0 || s >= t {
                return Err(format!(
                    "{context}: trigger '{axis_name}' needs threshold 1–100% above soft pull"
                ));
            }
            (t as u8, s as u8)
        } else {
            // Older Windows writers saved an unused threshold on every axis; drop cleanly.
            (0, 0)
        };

        let activation = match a.activation.as_deref().filter(|s| !s.is_empty()) {
            Some(act) => {
                if idx != 6 {
                    return Err(format!(
                        "{context}: activation is only valid on gyro, not '{axis_name}'"
                    ));
                }
                if input_index(act).is_none() {
                    return Err(format!("{context}: unknown gyro activation button '{act}'"));
                }
                Some(act.to_string())
            }
            None => None,
        };

        out.insert(
            axis_name.clone(),
            WireAxis {
                target: a.target.clone(),
                deadzone: a.deadzone as u8,
                sensitivity: a.sensitivity as u16,
                curve: a.curve.clone(),
                radial: false,
                invert_x: a.invert_x,
                invert_y: a.invert_y,
                threshold,
                soft,
                activation,
            },
        );
    }
    Ok(out)
}
