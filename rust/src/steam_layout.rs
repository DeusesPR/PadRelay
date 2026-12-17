//! Cross-platform, safe Steam Input `controller_mappings` `.vdf` converter.
//!
//! Converts raw Steam controller layout bytes into a portable `padrelay-layout-1`
//! JSON document compatible with PadRelay's layout schema, reporting all skipped
//! or approximated Steam features explicitly in [`Import::warnings`].
//!
//! Safety & privacy invariants:
//! - Reads only the provided byte slice; performs no filesystem or OS access.
//! - Enforces strict byte size, token count, nesting depth, preset, and input bounds.
//! - Sanitizes untrusted display labels and warning strings.
//! - Never embeds raw Steam VDF blobs, executable paths, aliases, or custom sounds.

mod kv;
mod tables;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use self::kv::{KvNode, MAX_VDF_BYTES, parse_kv};
use self::tables::{
    AXIS_SOURCES, BUTTON_SOURCES, DEFAULT_TRIGGER_THRESHOLD, find_axis_source, find_button_source,
    is_forbidden_label_char, is_safe_label, steam_axis_group, steam_button_input, steam_label,
    steam_output,
};

const LAYOUT_FORMAT: &str = "padrelay-layout-1";
const MAX_JSON_BYTES: usize = 2 * MAX_VDF_BYTES;
const MAX_STEAM_PRESETS: usize = 64;
const MAX_STEAM_PRESET_ID: i32 = 100_000;
const MAX_STEAM_INPUT_USES: usize = 5_000;
const MAX_ACTION_SETS: usize = 32;
const MAX_LAYOUT_ROWS: usize = 4_096;
const MAX_WARNINGS: usize = 80;
const MAX_WARNING_CHARS: usize = 220;
const WARNING_TRUNCATE_CHARS: usize = 210;

const DEFAULT_RAPID_RATE: i32 = 10;
const MIN_RAPID_RATE: i32 = 1;
const MAX_RAPID_RATE: i32 = 25;
const MIN_DELAY_MS: i32 = 50;
const MAX_DELAY_MS: i32 = 3_000;
const DEFAULT_DOUBLE_DELAY_MS: i32 = 250;
const STEAM_LONG_PRESS_MS: i32 = 500;
const MAX_HOLD_MS: i32 = 3_000;

/// Converted portable `padrelay-layout-1` JSON and explicit conversion warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub json: Vec<u8>,
    pub warnings: Vec<String>,
}

/// Convert raw Steam `controller_mappings` `.vdf` bytes into portable
/// `padrelay-layout-1` JSON and a list of explicit approximation/skip warnings.
pub fn convert(bytes: &[u8]) -> Result<Import, String> {
    let root = parse_kv(bytes)?;
    if root.key != "controller_mappings" {
        return Err("choose a Steam controller_mappings VDF".to_string());
    }

    let mut raw_title = root.get("title");
    if raw_title.is_empty() || raw_title.starts_with('#') {
        raw_title = root.child("localization").child("english").get("title");
    }
    let title = steam_label(raw_title, "Steam controller layout");

    let mut groups: HashMap<&str, &KvNode> = HashMap::new();
    for child in &root.children {
        if child.key == "group" {
            groups.insert(child.get("id"), child);
        }
    }

    let mut warnings = WarningCollector::default();
    let mut presets: HashMap<String, SteamPreset> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut uses: usize = 0;

    for child in &root.children {
        if child.key != "preset" {
            continue;
        }
        let id = parse_preset_id(child.get("id"))?;
        if order.len() >= MAX_STEAM_PRESETS {
            return Err("invalid Steam preset index".to_string());
        }
        let num = (id + 1).to_string();
        if presets.contains_key(&num) {
            return Err("duplicate Steam preset".to_string());
        }

        let mut raw_name = child.get("name");
        let action_title = root.child("actions").child(raw_name).get("title");
        if !action_title.is_empty() {
            raw_name = action_title;
        }
        let mut name = steam_label(raw_name, &format!("Set {num}"));
        if name.eq_ignore_ascii_case("base") {
            name = format!("Set {num}");
        }

        let mut preset = SteamPreset::new_silent(name);
        let mut seen_sources: HashSet<String> = HashSet::new();

        for entry in &child.child("group_source_bindings").children {
            let lower = entry.value.to_lowercase();
            let fields: Vec<&str> = lower.split_whitespace().collect();
            if fields.len() < 2 || fields[1] == "inactive" {
                continue;
            }
            let group = groups.get(entry.key.as_str()).copied();
            if group.is_none()
                || fields.len() != 2
                || fields[1] != "active"
                || seen_sources.contains(fields[0])
            {
                warnings.push(&format!(
                    "Skipped missing or shifted group: {}",
                    entry.value
                ));
                continue;
            }
            let group = group.unwrap();
            seen_sources.insert(fields[0].to_owned());
            uses = uses.saturating_add(group.child("inputs").children.len() + 1);
            if uses > MAX_STEAM_INPUT_USES {
                return Err("too many Steam inputs".to_string());
            }
            convert_group(&mut preset, fields[0], group, &mut warnings);
        }

        presets.insert(num.clone(), preset);
        order.push(num);
    }

    let base = presets
        .get("1")
        .ok_or_else(|| "no default Steam preset".to_string())?;

    let mut sets: Vec<ActionSetFile> = Vec::new();
    let mut used_set_names: HashSet<String> = HashSet::new();
    let mut used_shortcuts: HashSet<String> = HashSet::new();
    let mut total_rows: usize = 0;
    let mut paired_sets: usize = 0;
    let mut dropped_extra_sets: usize = 0;

    for num in &order {
        if num == "1" {
            continue;
        }
        let preset = &presets[num];
        let mut added = false;

        for sw in &base.changes {
            if sw.target != *num {
                continue;
            }
            let return_switch = SteamSwitch {
                key: sw.key.clone(),
                target: "1".to_string(),
                delay: sw.delay,
            };
            if !preset.changes.contains(&return_switch) {
                continue;
            }

            let Some(src) = find_button_source(&sw.key) else {
                continue;
            };
            if !src.can_activate || sw.delay < 0 || sw.delay > MAX_HOLD_MS {
                continue;
            }
            let name_key = preset.name.to_ascii_lowercase();
            if preset.name.trim().is_empty()
                || name_key == "base"
                || !is_safe_label(&preset.name)
                || used_set_names.contains(&name_key)
                || used_shortcuts.contains(&sw.key)
            {
                continue;
            }

            let mut diff_bindings = BTreeMap::new();
            for (k, b) in &preset.bindings {
                if base.bindings.get(k) != Some(b) {
                    diff_bindings.insert(k.clone(), b.clone());
                }
            }
            let mut diff_axes = BTreeMap::new();
            for (k, a) in &preset.axes {
                if base.axes.get(k) != Some(a) {
                    diff_axes.insert(k.clone(), a.clone());
                }
            }

            let set_rows = 2 + diff_bindings.len() + diff_axes.len();
            if total_rows + set_rows > MAX_LAYOUT_ROWS {
                continue;
            }

            paired_sets += 1;
            if sets.len() >= MAX_ACTION_SETS {
                dropped_extra_sets += 1;
                added = true;
                break;
            }

            used_set_names.insert(name_key);
            used_shortcuts.insert(sw.key.clone());
            total_rows += set_rows;

            sets.push(ActionSetFile {
                toggle: Some(true),
                hold_ms: if sw.delay != 0 { Some(sw.delay) } else { None },
                name: preset.name.clone(),
                hold: sw.key.clone(),
                bindings: if diff_bindings.is_empty() {
                    None
                } else {
                    Some(diff_bindings)
                },
                axes: if diff_axes.is_empty() {
                    None
                } else {
                    Some(diff_axes)
                },
            });
            added = true;

            if sw.delay != 0 {
                warnings.push(
                    "A short tap keeps its normal action. You can change the hold time under Shortcut.",
                );
            }
            if preset.changes.len() > 1 {
                warnings.push(&format!(
                    "Additional switches in {} were skipped.",
                    preset.name
                ));
            }
            break;
        }

        if !added {
            warnings.push(&format!(
                "Skipped set {} — no matching two-way button switch.",
                preset.name
            ));
        }
    }

    if base.changes.len() != paired_sets {
        warnings.push("Some Steam set changes could not be paired.");
    }
    if dropped_extra_sets > 0 {
        warnings.push(&format!(
            "PadRelay supports up to {MAX_ACTION_SETS} action sets; {dropped_extra_sets} extra set(s) were omitted."
        ));
    }
    warnings.push("PadRelay uses its own timing and movement settings. Steam haptics are skipped.");

    let layout = LayoutFile {
        format: LAYOUT_FORMAT.to_string(),
        title,
        profile: ProfileFile {
            sets: if sets.is_empty() { None } else { Some(sets) },
            bindings: Some(base.bindings.clone()),
            axes: Some(base.axes.clone()),
        },
    };

    validate_layout(&layout)?;

    let mut json = serde_json::to_vec_pretty(&layout)
        .map_err(|e| format!("failed to serialize layout JSON: {e}"))?;
    json.push(b'\n');

    if json.len() > MAX_JSON_BYTES {
        return Err(format!(
            "converted layout exceeds maximum size of {MAX_JSON_BYTES} bytes"
        ));
    }

    Ok(Import {
        json,
        warnings: warnings.into_vec(),
    })
}

fn parse_preset_id(raw: &str) -> Result<i32, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 6 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid Steam preset index".to_string());
    }
    let id = trimmed
        .parse::<i32>()
        .map_err(|_| "invalid Steam preset index".to_string())?;
    if !(0..=MAX_STEAM_PRESET_ID).contains(&id) {
        return Err("invalid Steam preset index".to_string());
    }
    Ok(id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SteamSwitch {
    key: String,
    target: String,
    delay: i32,
}

struct SteamPreset {
    name: String,
    bindings: BTreeMap<String, BindingFile>,
    axes: BTreeMap<String, AxisOptionsFile>,
    changes: Vec<SteamSwitch>,
}

impl SteamPreset {
    fn new_silent(name: String) -> Self {
        // Steam leaves unassigned controls silent. PadRelay normally passes them through.
        let mut bindings = BTreeMap::new();
        for src in &BUTTON_SOURCES {
            bindings.insert(src.id.to_owned(), BindingFile::silent());
        }
        let mut axes = BTreeMap::new();
        for ax in &AXIS_SOURCES {
            axes.insert(ax.id.to_owned(), AxisOptionsFile::silent_for(ax));
        }
        Self {
            name,
            bindings,
            axes,
            changes: Vec::new(),
        }
    }
}

fn convert_group(
    preset: &mut SteamPreset,
    src: &str,
    group: &KvNode,
    warnings: &mut WarningCollector,
) {
    let mode = group.get("mode").trim().to_ascii_lowercase();
    let settings = group.child("settings");
    let axis_group = steam_axis_group(src);
    let mut analog: Option<&'static str> = None;

    if let Some((ax_id, _prefix)) = axis_group {
        let mut a = preset.axes[ax_id].clone();
        match mode.as_str() {
            "joystick_move" | "mouse_joystick" => {
                a.target = "left-stick".to_string();
                let out_joy = settings.get("output_joystick").trim();
                if ax_id == "right-stick" || ax_id == "right-pad" || out_joy == "2" {
                    a.target = "right-stick".to_string();
                }
                if out_joy == "1" {
                    a.target = "left-stick".to_string();
                }
                if mode == "mouse_joystick" {
                    warnings.push(&format!(
                        "{src} uses stick movement without Steam trackball physics."
                    ));
                }
            }
            "trigger" => {
                a.threshold = Some(85);
                a.soft = Some(15);
                match settings.get("output_trigger").trim() {
                    "1" => {
                        a.target = "left-trigger".to_string();
                        analog = Some("lt");
                    }
                    "2" => {
                        a.target = "right-trigger".to_string();
                        analog = Some("rt");
                    }
                    _ => {}
                }
            }
            "joystick_mouse" => {
                a.target = "mouse".to_string();
                if matches!(ax_id, "left-stick" | "right-stick") {
                    a.deadzone = 18;
                }
                warnings.push(&format!("{src} uses PadRelay mouse speed."));
            }
            "absolute_mouse" => {
                a.target = "mouse".to_string();
                warnings.push(&format!(
                    "{src} uses relative mouse movement with PadRelay sensitivity."
                ));
            }
            "dpad" => {
                a.target = "d-pad".to_string();
                if ax_id == "left-stick" || ax_id == "right-stick" {
                    a.deadzone = 24;
                } else if settings.get("requires_click").trim() != "0" {
                    a.target = "click-d-pad".to_string();
                }
            }
            "single_button" => {}
            _ => {
                warnings.push(&format!("Movement skipped: {src} / {mode}"));
            }
        }

        let allowed = find_axis_source(ax_id)
            .is_some_and(|spec| spec.allowed_targets.contains(&a.target.as_str()));
        if !allowed {
            a.target = "off".to_string();
            warnings.push(&format!("Unsupported movement: {src} / {mode}"));
        }
        preset.axes.insert(ax_id.to_owned(), a);
    } else if !matches!(src, "switch" | "button_diamond" | "dpad") {
        warnings.push(&format!("Source skipped: {src}"));
        return;
    }

    let inputs_node = group.child("inputs");
    for inp in &inputs_node.children {
        let sid: String = if let Some((ax_id, prefix)) = axis_group {
            match inp.key.as_str() {
                "click" => {
                    if ax_id == "left-pad" || ax_id == "right-pad" {
                        format!("{prefix}-click")
                    } else {
                        prefix.to_owned()
                    }
                }
                "edge" => {
                    if mode == "trigger" && !prefix.is_empty() {
                        format!("{prefix}-soft")
                    } else {
                        String::new()
                    }
                }
                "touch" => {
                    if prefix.is_empty() {
                        String::new()
                    } else {
                        format!("{prefix}-touch")
                    }
                }
                other => {
                    if mode == "dpad"
                        && !prefix.is_empty()
                        && let Some(dir) = steam_button_input(other)
                    {
                        format!("{prefix}-{dir}")
                    } else {
                        String::new()
                    }
                }
            }
        } else {
            steam_button_input(&inp.key).unwrap_or("").to_owned()
        };

        if find_button_source(&sid).is_none() {
            warnings.push(&format!("Input skipped: {src} / {}", inp.key));
            continue;
        }

        let b = convert_activators(preset, &sid, inp.child("activators"), warnings);
        if !b.output.is_empty() {
            if let Some(an) = analog {
                if b.output == an && b.mode == "held" && b.also.is_none() {
                    continue;
                }
                if b.output == an || b.also.as_deref() == Some(an) {
                    warnings.push(&format!("{src} analog travel may mask digital presses."));
                }
            }
            preset.bindings.insert(sid, b);
        }
    }

    if let Some((_ax_id, prefix)) = axis_group
        && mode == "trigger"
        && !prefix.is_empty()
        && inputs_node.child("click").key.is_empty()
    {
        let soft_id = format!("{prefix}-soft");
        if let Some(soft_binding) = preset.bindings.get(&soft_id).cloned()
            && !soft_binding.output.is_empty()
        {
            preset.bindings.insert(prefix.to_owned(), soft_binding);
        }
    }
}

fn convert_activators(
    preset: &mut SteamPreset,
    source_id: &str,
    acts: &KvNode,
    warnings: &mut WarningCollector,
) -> BindingFile {
    let mut result = BindingFile::silent();
    let source_label = find_button_source(source_id)
        .map(|s| s.label)
        .unwrap_or(source_id);

    for act in &acts.children {
        let settings = act.child("settings");
        let mut b = BindingFile::silent();

        match act.key.as_str() {
            "soft_press" => {
                warnings.push(&format!(
                    "{source_id} uses a physical press instead of a Steam pressure threshold."
                ));
            }
            "full_press" => {}
            "start_press" => {
                b.mode = "press".to_string();
            }
            "release" | "release_press" => {
                b.mode = "release".to_string();
            }
            "long_press" => {
                if settings.get("long_press_time").trim() != "0" {
                    b.mode = "long".to_string();
                    b.delay_ms = Some(STEAM_LONG_PRESS_MS);
                }
            }
            "double_press" => {
                if settings.get("double_press_time").trim() != "0" {
                    b.mode = "double".to_string();
                    b.delay_ms = Some(DEFAULT_DOUBLE_DELAY_MS);
                }
            }
            other => {
                warnings.push(&format!("{source_id} skipped {other}"));
                continue;
            }
        }

        let is_toggle = settings.get("toggle").trim() == "1";
        if is_toggle {
            b.mode = "toggle".to_string();
            b.delay_ms = None;
        }
        if settings.get("hold_repeats").trim() == "1" {
            b.mode = if is_toggle {
                "rapid-toggle".to_string()
            } else {
                "rapid-held".to_string()
            };
            b.rate = Some(DEFAULT_RAPID_RATE);
            b.delay_ms = None;
            warnings.push(&format!(
                "{source_label} repeats {DEFAULT_RAPID_RATE} times per second. Adjust it if Steam’s speed ({}) feels different.",
                settings.get("repeat_rate").trim()
            ));
        }

        for cmd in &act.child("bindings").children {
            if cmd.key != "binding" {
                warnings.push(&format!("Unsupported binding: {}", cmd.key));
                continue;
            }
            let raw = cmd.value.split(',').next().unwrap_or("");
            let lower = raw.to_lowercase();
            let words: Vec<&str> = lower.split_whitespace().collect();
            if words.len() < 2 {
                warnings.push(&format!("Skipped: {raw}"));
                continue;
            }
            if words[0] == "controller_action" && words[1] == "change_preset" && words.len() >= 3 {
                let delay = match act.key.as_str() {
                    "long_press" => STEAM_LONG_PRESS_MS,
                    "full_press" => 0,
                    other => {
                        warnings.push(&format!("Skipped set change on {other}"));
                        continue;
                    }
                };
                preset.changes.push(SteamSwitch {
                    key: source_id.to_owned(),
                    target: words[2].to_owned(),
                    delay,
                });
                continue;
            }

            let Some(out) = steam_output(words[0], words[1]) else {
                warnings.push(&format!("{source_id} skipped: {raw}"));
                continue;
            };
            if b.output.is_empty() {
                b.output = out;
            } else if out != b.output && b.also.is_none() {
                b.also = Some(out);
            } else {
                warnings.push(&format!("{source_id} skipped extra output: {raw}"));
            }
        }

        if b.output.is_empty() {
            continue;
        }
        if result.output.is_empty() {
            result = b;
            continue;
        }
        if result.output == b.output
            && result.also == b.also
            && ((result.mode == "press" && b.mode == "release")
                || (result.mode == "release" && b.mode == "press"))
        {
            result.mode = "press-release".to_string();
            result.delay_ms = None;
            result.rate = None;
            continue;
        }
        warnings.push(&format!(
            "{source_id} skipped additional activator: {}",
            act.key
        ));
    }

    result
}

#[derive(Default)]
struct WarningCollector {
    items: Vec<String>,
    overflowed: bool,
}

impl WarningCollector {
    fn push(&mut self, raw: &str) {
        if self.items.len() >= MAX_WARNINGS {
            if !self.overflowed {
                self.items
                    .push("Additional unsupported settings omitted.".to_string());
                self.overflowed = true;
            }
            return;
        }
        let clean = sanitize_warning(raw);
        if clean.is_empty() || self.items.contains(&clean) {
            return;
        }
        self.items.push(clean);
    }

    fn into_vec(self) -> Vec<String> {
        self.items
    }
}

fn sanitize_warning(raw: &str) -> String {
    let mut normalized = String::with_capacity(raw.len().min(MAX_WARNING_CHARS));
    let mut prev_space = true;
    for ch in raw.chars() {
        if is_forbidden_label_char(ch) || ch.is_whitespace() {
            if !prev_space {
                normalized.push(' ');
                prev_space = true;
            }
        } else {
            normalized.push(ch);
            prev_space = false;
        }
    }
    let trimmed = normalized.trim();
    if trimmed.chars().count() > MAX_WARNING_CHARS {
        let mut truncated: String = trimmed.chars().take(WARNING_TRUNCATE_CHARS).collect();
        truncated.push('…');
        truncated
    } else {
        trimmed.to_owned()
    }
}

// ---------------------------------------------------------------------------
// `padrelay-layout-1` JSON wire format (portable subset, no private fields)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutFile {
    format: String,
    #[serde(rename = "Title")]
    title: String,
    #[serde(rename = "Profile")]
    profile: ProfileFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sets: Option<Vec<ActionSetFile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bindings: Option<BTreeMap<String, BindingFile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    axes: Option<BTreeMap<String, AxisOptionsFile>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionSetFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    toggle: Option<bool>,
    #[serde(rename = "holdMs", default, skip_serializing_if = "Option::is_none")]
    hold_ms: Option<i32>,
    name: String,
    hold: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bindings: Option<BTreeMap<String, BindingFile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    axes: Option<BTreeMap<String, AxisOptionsFile>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    also: Option<String>,
    #[serde(rename = "delayMs", default, skip_serializing_if = "Option::is_none")]
    delay_ms: Option<i32>,
    output: String,
    mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rate: Option<i32>,
}

impl BindingFile {
    fn silent() -> Self {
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
#[serde(deny_unknown_fields)]
struct AxisOptionsFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    soft: Option<i32>,
    target: String,
    deadzone: i32,
    sensitivity: i32,
    curve: String,
    #[serde(rename = "invertX", default, skip_serializing_if = "Option::is_none")]
    invert_x: Option<bool>,
    #[serde(rename = "invertY", default, skip_serializing_if = "Option::is_none")]
    invert_y: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    threshold: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    activation: Option<String>,
}

impl AxisOptionsFile {
    fn silent_for(spec: &tables::AxisSource) -> Self {
        Self {
            soft: None,
            target: "off".to_string(),
            deadzone: spec.default_deadzone,
            sensitivity: 100,
            curve: "linear".to_string(),
            invert_x: None,
            invert_y: None,
            threshold: Some(DEFAULT_TRIGGER_THRESHOLD),
            activation: None,
        }
    }
}

fn validate_layout(layout: &LayoutFile) -> Result<(), String> {
    if layout.format != LAYOUT_FORMAT {
        return Err("expected a portable PadRelay layout".to_string());
    }
    if !is_safe_label(&layout.title) {
        return Err("invalid layout title".to_string());
    }
    if let Some(bindings) = &layout.profile.bindings {
        validate_bindings(bindings)?;
    }
    if let Some(axes) = &layout.profile.axes {
        validate_axes(axes)?;
    }
    if let Some(sets) = &layout.profile.sets {
        let mut seen_names = HashSet::with_capacity(sets.len());
        let mut seen_holds = HashSet::with_capacity(sets.len());
        let mut rows = 0usize;
        for set in sets {
            if !is_safe_label(&set.name)
                || set.name.trim().is_empty()
                || set.name.eq_ignore_ascii_case("base")
            {
                return Err("invalid action set name".to_string());
            }
            if !seen_names.insert(set.name.to_ascii_lowercase()) {
                return Err("duplicate action set name".to_string());
            }
            let Some(src) = find_button_source(&set.hold) else {
                return Err(format!("invalid shortcut button '{}'", set.hold));
            };
            if !src.can_activate {
                return Err(format!("button '{}' cannot activate a set", set.hold));
            }
            if !seen_holds.insert(set.hold.as_str()) {
                return Err("duplicate action set shortcut".to_string());
            }
            if let Some(ms) = set.hold_ms
                && !(0..=MAX_HOLD_MS).contains(&ms)
            {
                return Err("action set hold time out of range".to_string());
            }
            rows = rows
                .saturating_add(2)
                .saturating_add(set.bindings.as_ref().map_or(0, BTreeMap::len))
                .saturating_add(set.axes.as_ref().map_or(0, BTreeMap::len));
            if rows > MAX_LAYOUT_ROWS {
                return Err("too many controls in converted layout".to_string());
            }
            if let Some(bindings) = &set.bindings {
                validate_bindings(bindings)?;
            }
            if let Some(axes) = &set.axes {
                validate_axes(axes)?;
            }
        }
    }
    Ok(())
}

fn validate_bindings(bindings: &BTreeMap<String, BindingFile>) -> Result<(), String> {
    for (id, b) in bindings {
        if find_button_source(id).is_none() {
            return Err(format!("invalid button source '{id}'"));
        }
        if !matches!(
            b.mode.as_str(),
            "held"
                | "toggle"
                | "rapid-held"
                | "rapid-toggle"
                | "tap"
                | "long"
                | "double"
                | "press"
                | "release"
                | "press-release"
        ) {
            return Err(format!("invalid mode '{}' for '{id}'", b.mode));
        }
        if let Some(also) = &b.also
            && (b.output.is_empty() || also.is_empty() || also == &b.output)
        {
            return Err(format!("invalid secondary output for '{id}'"));
        }
        if matches!(b.mode.as_str(), "rapid-held" | "rapid-toggle") {
            let rate = b.rate.unwrap_or(0);
            if !(MIN_RAPID_RATE..=MAX_RAPID_RATE).contains(&rate) {
                return Err(format!("invalid rapid rate {rate} for '{id}'"));
            }
        }
        if matches!(b.mode.as_str(), "tap" | "long" | "double")
            && let Some(delay) = b.delay_ms
            && delay != 0
            && !(MIN_DELAY_MS..=MAX_DELAY_MS).contains(&delay)
        {
            return Err(format!("invalid delay {delay} ms for '{id}'"));
        }
    }
    Ok(())
}

fn validate_axes(axes: &BTreeMap<String, AxisOptionsFile>) -> Result<(), String> {
    for (id, a) in axes {
        let Some(spec) = find_axis_source(id) else {
            return Err(format!("invalid axis '{id}'"));
        };
        if !spec.allowed_targets.contains(&a.target.as_str()) {
            return Err(format!("invalid target '{}' for axis '{id}'", a.target));
        }
        if !matches!(a.curve.as_str(), "linear" | "precision" | "aggressive") {
            return Err(format!("invalid curve '{}' for axis '{id}'", a.curve));
        }
        if !(0..=95).contains(&a.deadzone) || !(1..=300).contains(&a.sensitivity) {
            return Err(format!("invalid deadzone or sensitivity for axis '{id}'"));
        }
        if matches!(id.as_str(), "left-trigger" | "right-trigger") {
            let threshold = a.threshold.unwrap_or(0);
            let soft = a.soft.unwrap_or(0);
            if !(1..=100).contains(&threshold) || soft < 0 || soft >= threshold {
                return Err(format!("invalid trigger thresholds for axis '{id}'"));
            }
        }
        if id == "gyro"
            && let Some(act) = &a.activation
            && !act.is_empty()
            && find_button_source(act).is_none()
        {
            return Err("invalid gyro activation button".to_string());
        }
    }
    Ok(())
}
