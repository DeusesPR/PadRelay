//! Isolated decoders for legacy Linux `*.conf` profiles and `games.json`.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use serde::Deserialize;

use super::Controls;
use super::schema::{
    AXIS_NAMES, DEFAULT_RATE, INPUTS, MAX_CONF_BYTES, MAX_CONF_LINES, MAX_DELAY_MS, MAX_GAMES,
    MAX_GAMES_JSON_CONTAINERS, MAX_HOLD_MS, MAX_LAYERS, MAX_LINUX_GAMES_BYTES, MAX_NAME_CHARS,
    MAX_PATH_BYTES, MAX_RATE, MIN_DELAY_MS, MIN_RATE, WireActionSet, WireAxis, WireBinding,
    WireLayout, WireProfile, axis_index, axis_target_allowed, can_activate, check_json_bounds,
    input_index, is_rapid_mode, is_safe_label, is_timed_mode, is_valid_curve, is_valid_output,
    push_warning, shortcut_mask, stage_layout_json,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct LinuxAxis {
    target: String,
    deadzone: i32,
    sensitivity: i32,
    curve: String,
    invert_x: bool,
    invert_y: bool,
    threshold: i32,
    soft_threshold: i32,
    activation: String,
}

impl LinuxAxis {
    fn linux_default(idx: usize) -> Self {
        match idx {
            0 => Self::new("left-stick", 10, 60, ""),
            1 => Self::new("right-stick", 10, 60, ""),
            2 => Self::new("left-trigger", 5, 65, ""),
            3 => Self::new("right-trigger", 5, 65, ""),
            4 | 5 => Self::new("off", 20, 35, ""),
            6 => Self::new("off", 0, 60, "lt"),
            _ => Self::new("off", 10, 60, ""),
        }
    }

    fn new(target: &str, deadzone: i32, threshold: i32, activation: &str) -> Self {
        Self {
            target: target.to_string(),
            deadzone,
            sensitivity: 100,
            curve: "linear".to_string(),
            invert_x: false,
            invert_y: false,
            threshold,
            soft_threshold: 0,
            activation: activation.to_string(),
        }
    }

    fn to_wire(&self, idx: usize, warnings: &mut Vec<String>) -> Result<WireAxis, String> {
        let axis_name = AXIS_NAMES[idx];
        if !axis_target_allowed(idx, &self.target) {
            return Err(format!(
                "unsupported target '{}' for axis '{axis_name}'",
                self.target
            ));
        }
        if !(0..=95).contains(&self.deadzone) || !(1..=300).contains(&self.sensitivity) {
            return Err(format!(
                "axis '{axis_name}' needs deadzone 0–95% and sensitivity 1–300%"
            ));
        }
        if !is_valid_curve(&self.curve) {
            return Err(format!(
                "invalid curve '{}' for axis '{axis_name}'",
                self.curve
            ));
        }

        let (threshold, soft) = if matches!(idx, 2 | 3) {
            if !(1..=100).contains(&self.threshold)
                || self.soft_threshold < 0
                || self.soft_threshold >= self.threshold
            {
                return Err(format!(
                    "trigger '{axis_name}' needs threshold 1–100% above soft_threshold"
                ));
            }
            (self.threshold as u8, self.soft_threshold as u8)
        } else {
            if self.soft_threshold > 0 {
                push_warning(
                    warnings,
                    format!(
                        "Axis '{axis_name}': soft_threshold ({}) only applies to triggers and was ignored.",
                        self.soft_threshold
                    ),
                );
            }
            if matches!(idx, 0 | 1)
                && matches!(self.target.as_str(), "d-pad" | "click-d-pad")
                && self.threshold != Self::linux_default(idx).threshold
            {
                push_warning(
                    warnings,
                    format!(
                        "Axis '{axis_name}': directional threshold ({}%) is Linux-specific; PadRelay uses deadzone for D-pad activation.",
                        self.threshold
                    ),
                );
            }
            if matches!(idx, 4 | 5) {
                if !(1..=100).contains(&self.threshold) {
                    return Err(format!("Invalid {axis_name} direction threshold."));
                }
                (self.threshold as u8, 0)
            } else {
                (0, 0)
            }
        };

        let activation = if idx == 6 {
            match self.activation.as_str() {
                "" | "always" => None,
                other => {
                    if input_index(other).is_none() {
                        return Err(format!("unknown gyro activation source '{other}'"));
                    }
                    Some(other.to_string())
                }
            }
        } else {
            if !self.activation.is_empty() && self.activation != "always" {
                push_warning(
                    warnings,
                    format!(
                        "Axis '{axis_name}': activation ('{}') only applies to gyro and was ignored.",
                        self.activation
                    ),
                );
            }
            None
        };

        Ok(WireAxis {
            target: self.target.clone(),
            deadzone: self.deadzone as u8,
            sensitivity: self.sensitivity as u16,
            curve: self.curve.clone(),
            radial: !matches!(idx, 2 | 3) || self.curve != "linear",
            invert_x: self.invert_x,
            invert_y: self.invert_y,
            threshold,
            soft,
            activation,
        })
    }
}

fn rust_stock_axis(idx: usize) -> WireAxis {
    let target = match idx {
        0 => "left-stick",
        1 => "right-stick",
        2 => "left-trigger",
        3 => "right-trigger",
        _ => "off",
    };
    let deadzone = match idx {
        4 | 5 => 18,
        6 => 4,
        _ => 0,
    };
    let threshold = if matches!(idx, 2 | 3) { 70 } else { 0 };
    WireAxis {
        target: target.to_string(),
        deadzone,
        sensitivity: 100,
        curve: "linear".to_string(),
        radial: false,
        invert_x: false,
        invert_y: false,
        threshold,
        soft: 0,
        activation: None,
    }
}

#[derive(Clone, Debug)]
struct LinuxSet {
    name: String,
    trigger: String,
    second: String,
    toggle: bool,
    hold_ms: i32,
    buttons: BTreeMap<usize, WireBinding>,
    axes: BTreeMap<usize, LinuxAxis>,
}

enum Section {
    None,
    General,
    Buttons,
    Axis(usize),
    Set(usize),
    SetAxis(usize, usize),
}

pub(crate) fn decode_linux(bytes: &[u8]) -> Result<Controls, String> {
    if bytes.len() > MAX_CONF_BYTES {
        return Err(format!(
            "Linux profile exceeds maximum size of {MAX_CONF_BYTES} bytes"
        ));
    }
    if bytes.contains(&0) {
        return Err("Linux profile contains NUL bytes".to_string());
    }
    let text =
        std::str::from_utf8(bytes).map_err(|e| format!("Linux profile is not valid UTF-8: {e}"))?;

    let mut name = "default".to_string();
    let mut rumble_scale: i32 = 100;

    let mut base_buttons: [WireBinding; INPUTS.len()] = std::array::from_fn(default_linux_button);
    let mut explicit_base = [false; INPUTS.len()];
    let mut base_axes: [LinuxAxis; AXIS_NAMES.len()] =
        std::array::from_fn(LinuxAxis::linux_default);
    let mut sets: Vec<LinuxSet> = Vec::new();

    let mut section = Section::None;
    let mut saw_section = false;
    let mut line_count = 0usize;

    for (idx, raw_line) in text.lines().enumerate() {
        line_count += 1;
        if line_count > MAX_CONF_LINES {
            return Err(format!(
                "Linux profile exceeds maximum line count ({MAX_CONF_LINES})"
            ));
        }
        let line_no = idx + 1;
        let stripped_cr = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let without_comment = match stripped_cr.find(['#', ';']) {
            Some(pos) => &stripped_cr[..pos],
            None => stripped_cr,
        };
        let line = without_comment.trim();
        if line.is_empty() {
            continue;
        }

        if line.starts_with('[') && line.ends_with(']') {
            let hdr = line[1..line.len() - 1].trim();
            let hdr_lower = hdr.to_ascii_lowercase();
            saw_section = true;

            if hdr_lower == "general" {
                section = Section::General;
            } else if hdr_lower == "buttons" {
                section = Section::Buttons;
            } else if let Some(ax_name) = hdr_lower.strip_prefix("axis.") {
                let ax_idx = axis_index(ax_name)
                    .ok_or_else(|| format!("line {line_no}: unknown axis section [{hdr}]"))?;
                section = Section::Axis(ax_idx);
            } else if let Some(rest) = hdr_lower.strip_prefix("set.") {
                if let Some((set_name, ax_name)) = rest.split_once(".axis.") {
                    if set_name.is_empty() {
                        return Err(format!("line {line_no}: empty action set name in [{hdr}]"));
                    }
                    let ax_idx = axis_index(ax_name).ok_or_else(|| {
                        format!("line {line_no}: unknown axis '{ax_name}' in [{hdr}]")
                    })?;
                    // Section lookup in the old relay was ASCII case-insensitive.
                    // Keep that behavior without lowercasing the label people see.
                    let spelling = &hdr[4..4 + set_name.len()];
                    let set_idx = find_or_create_set(&mut sets, spelling)
                        .map_err(|e| format!("line {line_no}: {e}"))?;
                    sets[set_idx]
                        .axes
                        .entry(ax_idx)
                        .or_insert_with(|| base_axes[ax_idx].clone());
                    section = Section::SetAxis(set_idx, ax_idx);
                } else {
                    if rest.is_empty() {
                        return Err(format!("line {line_no}: empty action set name"));
                    }
                    let set_idx = find_or_create_set(&mut sets, &hdr[4..])
                        .map_err(|e| format!("line {line_no}: {e}"))?;
                    sets[set_idx].name = hdr[4..].to_owned();
                    section = Section::Set(set_idx);
                }
            } else {
                return Err(format!("line {line_no}: unknown section [{hdr}]"));
            }
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            return Err(format!("line {line_no}: expected key = value"));
        };
        let key = raw_key.trim();
        let val = raw_val.trim();
        let klower = key.to_ascii_lowercase();

        match section {
            Section::None => {
                return Err(format!("line {line_no}: key outside section"));
            }
            Section::General => match klower.as_str() {
                "name" => {
                    if !is_safe_label(val, MAX_NAME_CHARS) {
                        return Err(format!(
                            "line {line_no}: profile name contains forbidden characters or exceeds {MAX_NAME_CHARS} characters"
                        ));
                    }
                    if !val.is_empty() {
                        name = val.to_string();
                    }
                }
                "rumble_scale" | "rumble-scale" => {
                    let v = parse_int_strict(val)
                        .filter(|v| (0..=100).contains(v))
                        .ok_or_else(|| {
                            format!("line {line_no}: invalid rumble_scale '{val}' (expected 0–100)")
                        })?;
                    rumble_scale = v;
                }
                _ => {
                    return Err(format!("line {line_no}: unknown general option '{key}'"));
                }
            },
            Section::Buttons => {
                let src_idx = parse_conf_button_source(key)
                    .ok_or_else(|| format!("line {line_no}: unknown button source '{key}'"))?;
                let binding =
                    parse_conf_binding(val).map_err(|e| format!("line {line_no}: {e}"))?;
                base_buttons[src_idx] = binding;
                explicit_base[src_idx] = true;
            }
            Section::Axis(ax_idx) => {
                apply_conf_axis_kv(ax_idx, &mut base_axes[ax_idx], &klower, val)
                    .map_err(|e| format!("line {line_no}: {e}"))?;
            }
            Section::Set(set_idx) => {
                let aset = &mut sets[set_idx];
                match klower.as_str() {
                    "trigger" | "hold" => {
                        let trig_idx = parse_conf_button_source(val)
                            .filter(|&i| can_activate(i))
                            .ok_or_else(|| {
                            format!("line {line_no}: invalid trigger source '{val}'")
                        })?;
                        aset.trigger = INPUTS[trig_idx].to_string();
                    }
                    "second" => {
                        let vlow = val.to_ascii_lowercase();
                        if matches!(vlow.as_str(), "" | "none" | "off") {
                            aset.second.clear();
                        } else {
                            let sec_idx = parse_conf_button_source(&vlow)
                                .filter(|&i| can_activate(i))
                                .ok_or_else(|| {
                                    format!("line {line_no}: invalid second trigger source '{val}'")
                                })?;
                            aset.second = INPUTS[sec_idx].to_string();
                        }
                    }
                    "toggle" => {
                        let b = parse_bool_strict(val).ok_or_else(|| {
                            format!("line {line_no}: invalid toggle value '{val}'")
                        })?;
                        aset.toggle = b;
                    }
                    "hold_ms" | "hold-ms" => {
                        let v = parse_int_strict(val)
                            .filter(|v| (0..=MAX_HOLD_MS).contains(v))
                            .ok_or_else(|| {
                                format!(
                                    "line {line_no}: invalid hold_ms '{val}' (expected 0–{MAX_HOLD_MS})"
                                )
                            })?;
                        aset.hold_ms = v;
                    }
                    _ => {
                        let src_idx = parse_conf_button_source(key).ok_or_else(|| {
                            format!("line {line_no}: unknown button source '{key}' in set")
                        })?;
                        let binding =
                            parse_conf_binding(val).map_err(|e| format!("line {line_no}: {e}"))?;
                        aset.buttons.insert(src_idx, binding);
                    }
                }
            }
            Section::SetAxis(set_idx, ax_idx) => {
                let ax = sets[set_idx]
                    .axes
                    .entry(ax_idx)
                    .or_insert_with(|| base_axes[ax_idx].clone());
                apply_conf_axis_kv(ax_idx, ax, &klower, val)
                    .map_err(|e| format!("line {line_no}: {e}"))?;
            }
        }
    }

    if !saw_section {
        return Err("Linux profile does not contain any PadRelay sections".to_string());
    }

    let mut warnings = Vec::new();

    let reduction = 100 - rumble_scale;

    // Convert base axes and check which directional sources are active.
    let mut wire_axes = BTreeMap::new();
    for (idx, ax) in base_axes.iter().enumerate() {
        let wire = ax.to_wire(idx, &mut warnings)?;
        if wire != rust_stock_axis(idx) {
            wire_axes.insert(AXIS_NAMES[idx].to_string(), wire);
        }
    }

    let axis_directional_anywhere = |ax_idx: usize| -> bool {
        let is_dir = |t: &str| matches!(t, "d-pad" | "click-d-pad");
        is_dir(&base_axes[ax_idx].target)
            || sets
                .iter()
                .any(|s| s.axes.get(&ax_idx).is_some_and(|a| is_dir(&a.target)))
    };

    let lpad_dir_base = matches!(base_axes[4].target.as_str(), "d-pad" | "click-d-pad");
    let rpad_dir_base = matches!(base_axes[5].target.as_str(), "d-pad" | "click-d-pad");
    let lpad_dir_any = axis_directional_anywhere(4);
    let rpad_dir_any = axis_directional_anywhere(5);
    let ls_dir_any = axis_directional_anywhere(0);
    let rs_dir_any = axis_directional_anywhere(1);

    let mut wire_bindings = BTreeMap::new();
    for (idx, b) in base_buttons.iter().enumerate() {
        let emit = match idx {
            0..=14 => *b != default_linux_button(idx),
            15..=31 => !b.output.is_empty(),
            32..=35 => {
                if lpad_dir_base {
                    *b != default_linux_button(idx)
                } else if lpad_dir_any && b.output.is_empty() {
                    true
                } else {
                    explicit_base[idx] && !b.output.is_empty()
                }
            }
            36..=39 => {
                if rpad_dir_base {
                    *b != default_linux_button(idx)
                } else if rpad_dir_any && b.output.is_empty() {
                    true
                } else {
                    explicit_base[idx] && !b.output.is_empty()
                }
            }
            40..=43 => {
                if ls_dir_any {
                    !b.output.is_empty()
                } else {
                    explicit_base[idx] && !b.output.is_empty()
                }
            }
            44..=47 => {
                if rs_dir_any {
                    !b.output.is_empty()
                } else {
                    explicit_base[idx] && !b.output.is_empty()
                }
            }
            _ => false,
        };
        if emit {
            wire_bindings.insert(INPUTS[idx].to_string(), b.clone());
        }
    }

    // Convert action sets.
    let mut wire_sets = Vec::with_capacity(sets.len());
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut seen_masks: HashSet<u64> = HashSet::new();

    for aset in &sets {
        let mut set_name = aset.name.trim().to_string();
        if !is_safe_label(&set_name, MAX_NAME_CHARS) || set_name.is_empty() {
            return Err(format!("invalid action set name '{}'", aset.name));
        }
        if set_name.eq_ignore_ascii_case("base") {
            set_name = "Base layer".to_string();
            push_warning(
                &mut warnings,
                "Action set 'base' was renamed to 'Base layer' (PadRelay reserves the name 'Base').",
            );
        }
        let base_label = set_name.clone();
        let mut suffix = 2usize;
        while !seen_names.insert(set_name.to_ascii_lowercase()) {
            set_name = format!("{base_label} {suffix}");
            suffix += 1;
        }

        let source = input_index(&aset.trigger)
            .filter(|&i| can_activate(i))
            .ok_or_else(|| {
                format!(
                    "action set '{set_name}': invalid trigger '{}'",
                    aset.trigger
                )
            })?;
        let second = if aset.second.is_empty() {
            None
        } else {
            let sec_idx = input_index(&aset.second)
                .filter(|&i| can_activate(i))
                .ok_or_else(|| {
                    format!(
                        "action set '{set_name}': invalid second trigger '{}'",
                        aset.second
                    )
                })?;
            if sec_idx == source {
                return Err(format!(
                    "action set '{set_name}': trigger and second button must differ"
                ));
            }
            Some((sec_idx, aset.second.clone()))
        };

        let mask = shortcut_mask(source, second.as_ref().map(|(i, _)| *i));
        if !seen_masks.insert(mask) {
            return Err(format!(
                "action set '{set_name}': shortcut duplicates an earlier action set"
            ));
        }

        let mut set_bindings = BTreeMap::new();
        for (&src_idx, b) in &aset.buttons {
            set_bindings.insert(INPUTS[src_idx].to_string(), b.clone());
        }

        let mut set_axes = BTreeMap::new();
        for (&ax_idx, ax) in &aset.axes {
            let wire = ax.to_wire(ax_idx, &mut warnings)?;
            set_axes.insert(AXIS_NAMES[ax_idx].to_string(), wire);
        }

        wire_sets.push(WireActionSet {
            on_sound: None,
            off_sound: None,
            vibration: None,
            pulse_ms: None,
            notice: None,
            second: second.map(|(_, s)| s),
            toggle: aset.toggle.then_some(true),
            hold_ms: (aset.hold_ms != 0).then_some(aset.hold_ms),
            name: set_name,
            hold: aset.trigger.clone(),
            bindings: (!set_bindings.is_empty()).then_some(set_bindings),
            axes: (!set_axes.is_empty()).then_some(set_axes),
        });
    }

    // The original Linux mapper kept an immediate momentary switch armed
    // even when the pair was already down. Next gives the pair priority
    // on both platforms and never invents a press on release.
    if sets.iter().any(|single| {
        single.second.is_empty()
            && single.hold_ms == 0
            && !single.toggle
            && sets.iter().any(|pair| {
                !pair.second.is_empty()
                    && (pair.trigger == single.trigger || pair.second == single.trigger)
            })
    }) {
        push_warning(
            &mut warnings,
            "Two shortcuts share a button. Pressing both buttons together gives the pair priority. Release both before using the single-button shortcut.",
        );
    }

    let wire_profile = WireProfile {
        game_rumble_reduction: (reduction != 0).then_some(reduction),
        sets: (!wire_sets.is_empty()).then_some(wire_sets),
        bindings: (!wire_bindings.is_empty()).then_some(wire_bindings),
        axes: (!wire_axes.is_empty()).then_some(wire_axes),
    };

    let json = stage_layout_json(&WireLayout {
        format: crate::layout::EXTENDED_FORMAT.to_string(),
        title: Some(name.clone()),
        profile: wire_profile,
    })?;

    Ok(Controls {
        name,
        executables: Vec::new(),
        json,
        warnings,
    })
}

fn find_or_create_set(sets: &mut Vec<LinuxSet>, name: &str) -> Result<usize, String> {
    if let Some(pos) = sets.iter().position(|s| s.name.eq_ignore_ascii_case(name)) {
        return Ok(pos);
    }
    if sets.len() >= MAX_LAYERS {
        return Err(format!("too many action sets (max {MAX_LAYERS})"));
    }
    sets.push(LinuxSet {
        name: name.to_string(),
        trigger: "l5".to_string(),
        second: String::new(),
        toggle: false,
        hold_ms: 0,
        buttons: BTreeMap::new(),
        axes: BTreeMap::new(),
    });
    Ok(sets.len() - 1)
}

fn default_linux_button(idx: usize) -> WireBinding {
    if idx <= 14 {
        WireBinding {
            also: None,
            delay_ms: None,
            output: INPUTS[idx].to_string(),
            mode: "held".to_string(),
            rate: None,
        }
    } else if (32..48).contains(&idx) {
        let dir = match idx % 4 {
            0 => "up",
            1 => "down",
            2 => "left",
            _ => "right",
        };
        WireBinding {
            also: None,
            delay_ms: None,
            output: dir.to_string(),
            mode: "held".to_string(),
            rate: None,
        }
    } else {
        WireBinding::off()
    }
}

fn parse_conf_button_source(raw: &str) -> Option<usize> {
    let lower = raw.trim().to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "view" => "back",
        "menu" => "start",
        "steam" => "guide",
        "qam" => "quick",
        other => other,
    };
    input_index(canonical)
}

fn parse_conf_output(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "" | "none" | "off" | "unassigned" => "",
        "view" => "back",
        "menu" => "start",
        other => other,
    };
    is_valid_output(canonical).then(|| canonical.to_string())
}

fn parse_conf_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "held" | "hold" | "normal" => Some("held"),
        "toggle" => Some("toggle"),
        "rapid" | "rapid-held" | "turbo" => Some("rapid-held"),
        "rapid-toggle" => Some("rapid-toggle"),
        "tap" => Some("tap"),
        "long" | "long-press" => Some("long"),
        "double" | "double-press" => Some("double"),
        "press" | "start" => Some("press"),
        "release" => Some("release"),
        "press-release" | "edges" => Some("press-release"),
        _ => None,
    }
}

fn parse_conf_axis_target(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => Some("off"),
        "left-stick" => Some("left-stick"),
        "right-stick" => Some("right-stick"),
        "left-trigger" => Some("left-trigger"),
        "right-trigger" => Some("right-trigger"),
        "mouse" => Some("mouse"),
        "d-pad" | "dpad" => Some("d-pad"),
        "click-d-pad" | "click-dpad" => Some("click-d-pad"),
        _ => None,
    }
}

fn parse_int_strict(raw: &str) -> Option<i32> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 8 {
        return None;
    }
    let val: i32 = s.parse().ok()?;
    if val.abs() > 1_000_000 {
        return None;
    }
    Some(val)
}

fn parse_bool_strict(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" => Some(true),
        "false" | "0" | "off" | "no" => Some(false),
        _ => None,
    }
}

fn parse_conf_binding(value: &str) -> Result<WireBinding, String> {
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    let head = parts.first().copied().unwrap_or("");
    if head.is_empty() {
        return Err("empty button binding".to_string());
    }

    let (output, mut also) = if let Some((prim_raw, sec_raw)) = head.split_once('+') {
        if sec_raw.contains('+') {
            return Err(format!("invalid combined output '{head}'"));
        }
        let prim = parse_conf_output(prim_raw)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("unknown primary output '{}'", prim_raw.trim()))?;
        let sec = parse_conf_output(sec_raw)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("unknown secondary output '{}'", sec_raw.trim()))?;
        if prim == sec {
            return Err(format!("duplicate simultaneous output '{prim}'"));
        }
        if prim == "open-editor" || sec == "open-editor" {
            return Err("open-editor cannot be combined with a secondary output".to_string());
        }
        (prim, sec)
    } else {
        let prim = parse_conf_output(head).ok_or_else(|| format!("unknown output '{head}'"))?;
        (prim, String::new())
    };

    let mut mode: &'static str = "held";
    let mut explicit_rate: Option<i32> = None;
    let mut explicit_delay: Option<i32> = None;
    let mut saw_mode = false;
    let mut saw_positional_param = false;

    for &tok in &parts[1..] {
        if tok.is_empty() {
            continue;
        }
        if let Some((k_raw, v_raw)) = tok.split_once('=') {
            let k = k_raw.trim().to_ascii_lowercase();
            let v = v_raw.trim();
            match k.as_str() {
                "also" => {
                    let sec = parse_conf_output(v)
                        .ok_or_else(|| format!("unknown secondary output '{v}'"))?;
                    if sec.is_empty() {
                        also.clear();
                    } else {
                        if output.is_empty() {
                            return Err("secondary output requires a primary output".to_string());
                        }
                        if output == "open-editor" || sec == "open-editor" {
                            return Err("open-editor cannot be combined with a secondary output"
                                .to_string());
                        }
                        if sec == output {
                            return Err(format!("duplicate simultaneous output '{output}'"));
                        }
                        also = sec;
                    }
                }
                "mode" => {
                    mode =
                        parse_conf_mode(v).ok_or_else(|| format!("unknown button mode '{v}'"))?;
                    saw_mode = true;
                }
                "rate" => {
                    let r = parse_int_strict(v)
                        .filter(|r| (MIN_RATE..=MAX_RATE).contains(r))
                        .ok_or_else(|| {
                            format!("invalid rapid rate '{v}' (expected {MIN_RATE}–{MAX_RATE})")
                        })?;
                    explicit_rate = Some(r);
                }
                "delay" | "delay_ms" => {
                    let d = parse_int_strict(v)
                        .filter(|&d| d == 0 || (MIN_DELAY_MS..=MAX_DELAY_MS).contains(&d))
                        .ok_or_else(|| {
                            format!(
                                "invalid delay '{v}' (expected 0 or {MIN_DELAY_MS}–{MAX_DELAY_MS})"
                            )
                        })?;
                    explicit_delay = Some(d);
                }
                _ => {
                    return Err(format!("unknown binding attribute '{k}'"));
                }
            }
            continue;
        }

        if !saw_mode {
            mode = parse_conf_mode(tok).ok_or_else(|| format!("unknown button mode '{tok}'"))?;
            saw_mode = true;
        } else if !saw_positional_param {
            let num =
                parse_int_strict(tok).ok_or_else(|| format!("invalid mode parameter '{tok}'"))?;
            saw_positional_param = true;
            if is_timed_mode(mode) {
                if num != 0 && !(MIN_DELAY_MS..=MAX_DELAY_MS).contains(&num) {
                    return Err(format!(
                        "invalid delay '{tok}' (expected 0 or {MIN_DELAY_MS}–{MAX_DELAY_MS})"
                    ));
                }
                explicit_delay = Some(num);
            } else if is_rapid_mode(mode) {
                if !(MIN_RATE..=MAX_RATE).contains(&num) {
                    return Err(format!(
                        "invalid rapid rate '{tok}' (expected {MIN_RATE}–{MAX_RATE})"
                    ));
                }
                explicit_rate = Some(num);
            } else {
                return Err(format!(
                    "mode '{mode}' does not accept numeric parameter '{tok}'"
                ));
            }
        } else {
            return Err(format!("too many fields in button binding '{value}'"));
        }
    }

    if output == "open-editor" && (mode != "held" || !also.is_empty()) {
        return Err("open-editor only supports normal held mode".to_string());
    }

    if output.is_empty() {
        return Ok(WireBinding::off());
    }

    let rate = if is_rapid_mode(mode) {
        Some(explicit_rate.unwrap_or(DEFAULT_RATE))
    } else {
        None
    };

    let delay_ms = if is_timed_mode(mode) {
        explicit_delay.filter(|&d| d > 0)
    } else {
        None
    };

    Ok(WireBinding {
        also: (!also.is_empty()).then_some(also),
        delay_ms,
        output,
        mode: mode.to_string(),
        rate,
    })
}

fn apply_conf_axis_kv(
    ax_idx: usize,
    cfg: &mut LinuxAxis,
    klower: &str,
    val: &str,
) -> Result<(), String> {
    let axis_name = AXIS_NAMES[ax_idx];
    match klower {
        "target" => {
            let t = parse_conf_axis_target(val)
                .filter(|t| axis_target_allowed(ax_idx, t))
                .ok_or_else(|| format!("unsupported axis target '{val}' for {axis_name}"))?;
            cfg.target = t.to_string();
        }
        "deadzone" => {
            let v = parse_int_strict(val)
                .filter(|v| (0..=95).contains(v))
                .ok_or_else(|| format!("invalid deadzone '{val}' (expected 0–95)"))?;
            cfg.deadzone = v;
        }
        "sensitivity" => {
            let v = parse_int_strict(val)
                .filter(|v| (1..=300).contains(v))
                .ok_or_else(|| format!("invalid sensitivity '{val}' (expected 1–300)"))?;
            cfg.sensitivity = v;
        }
        "curve" => {
            let c = val.trim().to_ascii_lowercase();
            if !is_valid_curve(&c) {
                return Err(format!("invalid curve '{val}'"));
            }
            cfg.curve = c;
        }
        "invert_x" | "invert-x" => {
            cfg.invert_x =
                parse_bool_strict(val).ok_or_else(|| format!("invalid invert_x '{val}'"))?;
        }
        "invert_y" | "invert-y" => {
            cfg.invert_y =
                parse_bool_strict(val).ok_or_else(|| format!("invalid invert_y '{val}'"))?;
        }
        "threshold" => {
            let v = parse_int_strict(val)
                .filter(|v| (1..=100).contains(v))
                .ok_or_else(|| format!("invalid threshold '{val}' (expected 1–100)"))?;
            cfg.threshold = v;
        }
        "soft_threshold" | "soft-threshold" | "soft" => {
            let v = parse_int_strict(val)
                .filter(|v| (0..=99).contains(v))
                .ok_or_else(|| format!("invalid soft_threshold '{val}' (expected 0–99)"))?;
            cfg.soft_threshold = v;
        }
        "activation" => {
            let lower = val.trim().to_ascii_lowercase();
            if matches!(lower.as_str(), "" | "always") {
                cfg.activation = lower;
            } else {
                let src_idx = parse_conf_button_source(&lower)
                    .ok_or_else(|| format!("unknown activation source '{val}'"))?;
                cfg.activation = INPUTS[src_idx].to_string();
            }
        }
        _ => {
            return Err(format!("unknown axis option '{klower}'"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Legacy Linux games.json decoder
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct RawLinuxGamesFile {
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    games: Option<BTreeMap<String, RawLinuxGameEntry>>,
}

#[derive(Deserialize)]
struct RawLinuxGameEntry {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    exe_path: Option<String>,
    // Intentionally never read paths from install_dir, exe_names, source,
    // steam_appid, or external_id.
}

const IGNORED_PROC_BASENAMES: &[&str] = &[
    "wineserver",
    "services.exe",
    "winedevice.exe",
    "plugplay.exe",
    "svchost.exe",
    "rpcss.exe",
    "explorer.exe",
    "conhost.exe",
    "tabtip.exe",
    "start.exe",
    "rundll32.exe",
    "mscorsvw.exe",
    "dxdiag.exe",
    "steam.exe",
    "steam",
    "steamwebhelper",
    "steamservice.exe",
    "steamerrorreporter",
    "crashhandler.exe",
    "gameoverlayui",
    "fossilize_replay",
];

const WRAPPER_PROC_BASENAMES: &[&str] = &[
    "wine",
    "wine64",
    "wine-preloader",
    "wine64-preloader",
    "proton",
    "reaper",
    "umu-run",
    "gamemoderun",
    "gamescope",
    "mangohud",
    "env",
    "sh",
    "bash",
    "dash",
    "zsh",
    "python",
    "python3",
    "bwrap",
    "srt-bwrap",
    "pressure-vessel-wrap",
    "pressure-vessel-adverb",
    "steam-launch-wrapper",
    "lutris-wrapper",
    "flatpak-spawn",
    "prime-run",
    "optirun",
    "primusrun",
    "nice",
    "ionice",
    "taskset",
    "box64",
    "box86",
    "fexinterpreter",
    "fexbash",
];

const NON_EXECUTABLE_EXTENSIONS: &[&str] = &[
    ".dll", ".so", ".txt", ".md", ".json", ".vdf", ".acf", ".cfg", ".conf", ".ini", ".xml",
    ".yaml", ".yml", ".log", ".zip", ".tar", ".gz", ".7z", ".png", ".jpg", ".jpeg", ".wav", ".mp3",
    ".ogg", ".pak", ".wad", ".iso", ".desktop", ".pdf",
];

pub(crate) fn decode_linux_games(
    bytes: &[u8],
) -> Result<Vec<(String, String, Vec<PathBuf>)>, String> {
    let text = check_json_bounds(bytes, MAX_LINUX_GAMES_BYTES, MAX_GAMES_JSON_CONTAINERS)?;
    let parsed: RawLinuxGamesFile =
        serde_json::from_str(text).map_err(|e| format!("invalid Linux games.json: {e}"))?;

    if let Some(version) = parsed.version
        && version != 1
    {
        return Err(format!("unsupported Linux games.json version {version}"));
    }

    let games = parsed
        .games
        .ok_or_else(|| "Linux games.json is missing the 'games' object".to_string())?;

    if games.len() > MAX_GAMES {
        return Err(format!(
            "Linux games.json contains too many entries (max {MAX_GAMES})"
        ));
    }

    let mut out = Vec::with_capacity(games.len());
    for (game_id, entry) in games {
        if !is_valid_linux_game_id(&game_id) {
            return Err(format!("invalid or unsafe game id '{game_id}'"));
        }
        if let Some(ref inner_id) = entry.id
            && !inner_id.is_empty()
            && inner_id != &game_id
        {
            return Err(format!(
                "mismatched game id '{inner_id}' for entry '{game_id}'"
            ));
        }

        let display_name = match entry.name.as_deref().map(str::trim) {
            Some(s) if !s.is_empty() => {
                if !is_safe_label(s, MAX_NAME_CHARS) {
                    return Err(format!(
                        "game '{game_id}': display name contains forbidden characters or exceeds {MAX_NAME_CHARS} characters"
                    ));
                }
                s.to_string()
            }
            _ => game_id.clone(),
        };

        let executables = match entry.exe_path.as_deref() {
            Some(raw) if !raw.trim().is_empty() => parse_plausible_linux_exe(raw.trim())
                .map_err(|e| format!("game '{game_id}': {e}"))?
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };

        out.push((game_id, display_name, executables));
    }

    Ok(out)
}

fn is_valid_linux_game_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 || id.eq_ignore_ascii_case("default") {
        return false;
    }
    let bytes = id.as_bytes();
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Extract a plausible native Linux or Proton/Wine game executable path from
/// `exe_path` alone.
///
/// - Rejects path traversal (`..`), control chars, or overlong paths with `Err`.
/// - Returns `Ok(None)` when the path cannot be known to be a plausible game
///   executable (e.g. relative path, Wine virtual drive `C:\...`, directory,
///   wrapper/helper binary, or non-executable file).
fn parse_plausible_linux_exe(raw: &str) -> Result<Option<PathBuf>, String> {
    if raw.len() > MAX_PATH_BYTES {
        return Err("exe_path exceeds maximum length".to_string());
    }
    if raw.chars().any(char::is_control) {
        return Err("exe_path contains control characters".to_string());
    }

    // Reject traversal segments before any normalization.
    if raw.split(['/', '\\']).any(|seg| seg == "..") {
        return Err("exe_path cannot contain path traversal ('..')".to_string());
    }

    // Handle Wine host-root Z:\path\to\game.exe -> /path/to/game.exe.
    // Other Windows drive letters (e.g. C:\...) are virtual Wine paths whose
    // host location cannot be known without filesystem resolution.
    let bytes = raw.as_bytes();
    let posix = if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        if bytes[0].eq_ignore_ascii_case(&b'z') {
            raw[2..].replace('\\', "/")
        } else {
            return Ok(None);
        }
    } else if raw.starts_with('/') {
        // Reject raw backslashes in native POSIX paths if they look like traversal/injection;
        // otherwise keep as-is.
        raw.to_string()
    } else {
        // Relative or unknown path format: cannot know.
        return Ok(None);
    };

    if posix.ends_with('/') {
        return Ok(None);
    }

    // Collapse redundant slashes and `.` segments cleanly.
    let mut parts: Vec<&str> = Vec::new();
    for seg in posix.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        parts.push(seg);
    }
    // Require at least two components (e.g. `/opt/game` or `/home/u/game.exe`),
    // never a top-level `/foo` entry.
    if parts.len() < 2 {
        return Ok(None);
    }

    let basename = *parts.last().unwrap();
    let lower_base = basename.to_ascii_lowercase();

    if IGNORED_PROC_BASENAMES.contains(&lower_base.as_str())
        || WRAPPER_PROC_BASENAMES.contains(&lower_base.as_str())
        || lower_base.starts_with("python3.")
    {
        return Ok(None);
    }

    if lower_base.contains(".so.")
        || NON_EXECUTABLE_EXTENSIONS
            .iter()
            .any(|ext| lower_base.ends_with(ext))
    {
        return Ok(None);
    }

    let mut clean = String::with_capacity(posix.len());
    for seg in parts {
        clean.push('/');
        clean.push_str(seg);
    }

    Ok(Some(PathBuf::from(clean)))
}
