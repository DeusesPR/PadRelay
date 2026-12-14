mod local;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::actions::{EDITOR, MOUSE};
use crate::engine::{Binding, Engine, Layer, Mode};

pub const FORMAT: &str = "padrelay-layout-1";

const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_LAYERS: usize = 32;
const MAX_NAME_CHARS: usize = 128;
const MAX_TITLE_CHARS: usize = 128;
const MAX_FILENAME_BYTES: usize = 255;
const MAX_LAYOUT_ROWS: usize = 4096;
const MAX_JSON_CONTAINERS: usize = MAX_LAYOUT_ROWS * 3;
const MAX_JSON_DEPTH: usize = 32;

const DEFAULT_RATE: u8 = 10;
const MIN_RATE: u8 = 1;
const MAX_RATE: u8 = 25;
const MIN_DELAY_MS: u16 = 50;
const MAX_DELAY_MS: u16 = 3000;
const MAX_HOLD_MS: u16 = 3000;
const DEFAULT_TRIGGER_THRESHOLD: i32 = 70;

const PROTECTED_LIVE_FILENAMES: [&str; 5] = [
    "preferences.json",
    "standalone-profiles.json",
    "padrelay.json",
    "games.json",
    "settings.json",
];

pub const INPUTS: [&str; 48] = [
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

pub use crate::actions::IDS as OUTPUTS;

const TRIGGER_GROUPS: [TriggerGroup; 2] = [
    TriggerGroup {
        axis_id: "left-trigger",
        full_idx: 22,
    },
    TriggerGroup {
        axis_id: "right-trigger",
        full_idx: 23,
    },
];

struct TriggerGroup {
    axis_id: &'static str,
    full_idx: usize,
}

struct DirGroup {
    axis_id: &'static str,
    default_target: &'static str,
    default_deadzone: i32,
    indices: [usize; 4],
    windows_dpad_defaults: [u8; 4],
}

const DIR_GROUPS: [DirGroup; 4] = [
    DirGroup {
        axis_id: "left-pad",
        default_target: "off",
        default_deadzone: 18,
        indices: [32, 33, 34, 35],
        windows_dpad_defaults: [12, 13, 14, 15],
    },
    DirGroup {
        axis_id: "right-pad",
        default_target: "off",
        default_deadzone: 18,
        indices: [36, 37, 38, 39],
        windows_dpad_defaults: [12, 13, 14, 15],
    },
    DirGroup {
        axis_id: "left-stick",
        default_target: "left-stick",
        default_deadzone: 0,
        indices: [40, 41, 42, 43],
        windows_dpad_defaults: [0, 0, 0, 0],
    },
    DirGroup {
        axis_id: "right-stick",
        default_target: "right-stick",
        default_deadzone: 0,
        indices: [44, 45, 46, 47],
        windows_dpad_defaults: [0, 0, 0, 0],
    },
];

#[derive(Clone)]
struct LayerSpec {
    name: String,
    source: usize,
    second: Option<usize>,
    toggle: bool,
    hold_ms: u16,
    overrides: [Option<Binding>; INPUTS.len()],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shortcut {
    pub source: usize,
    pub second: Option<usize>,
    pub toggle: bool,
    pub hold_ms: u16,
}

impl Shortcut {
    pub fn mask(&self) -> u64 {
        let bit = |n| if can_activate(n) { 1u64 << n } else { 0 };
        bit(self.source) | self.second.map_or(0, bit)
    }
    fn validate(self) -> Result<Self, String> {
        if !can_activate(self.source) || self.second.is_some_and(|n| !can_activate(n)) {
            return Err("Choose a button, touch or trigger for the switch.".into());
        }
        if self.second == Some(self.source) {
            return Err("Pick two different buttons for a pair.".into());
        }
        if self.hold_ms > MAX_HOLD_MS {
            return Err(format!("The switch delay can be at most {MAX_HOLD_MS} ms."));
        }
        Ok(self)
    }
}
impl LayerSpec {
    fn shortcut(&self) -> Shortcut {
        Shortcut {
            source: self.source,
            second: self.second,
            toggle: self.toggle,
            hold_ms: self.hold_ms,
        }
    }
    fn instant(&self) -> bool {
        self.second.is_none() && self.hold_ms == 0
    }
}

impl PartialEq for LayerSpec {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.source == other.source
            && self.second == other.second
            && self.toggle == other.toggle
            && self.hold_ms == other.hold_ms
            && self
                .overrides
                .iter()
                .zip(other.overrides.iter())
                .all(|(a, b)| opt_binding_eq(*a, *b))
    }
}

impl Eq for LayerSpec {}

impl fmt::Debug for LayerSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LayerSpec")
            .field("name", &self.name)
            .field("source", &self.source)
            .field("second", &self.second)
            .field("toggle", &self.toggle)
            .field("hold_ms", &self.hold_ms)
            .finish()
    }
}

#[derive(Clone)]
pub struct Layout {
    base: [Binding; INPUTS.len()],
    layers: Vec<LayerSpec>,
}

impl Default for Layout {
    fn default() -> Self {
        let mut base = [Binding::default(); INPUTS.len()];
        for (idx, slot) in base.iter_mut().enumerate() {
            *slot = default_binding(idx);
        }
        Self {
            base,
            layers: Vec::new(),
        }
    }
}

impl PartialEq for Layout {
    fn eq(&self, other: &Self) -> bool {
        self.base
            .iter()
            .zip(other.base.iter())
            .all(|(a, b)| binding_eq(*a, *b))
            && self.layers == other.layers
    }
}

impl Eq for Layout {}

impl fmt::Debug for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Layout")
            .field("layers", &self.layers)
            .finish()
    }
}

impl Layout {
    pub fn load(path: &Path) -> Result<Self, String> {
        validate_portable_path(path)?;
        check_protected_path_for_read(path)?;

        let file = platform::open_regular_read(path)?;
        let meta = file
            .metadata()
            .map_err(|e| format!("failed to read layout metadata '{}': {e}", path.display()))?;
        if meta.len() > MAX_FILE_BYTES {
            return Err(format!(
                "layout file exceeds maximum size of {} bytes",
                MAX_FILE_BYTES
            ));
        }

        let mut buf = Vec::with_capacity(meta.len().min(MAX_FILE_BYTES) as usize);
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed to read layout '{}': {e}", path.display()))?;
        if buf.len() as u64 > MAX_FILE_BYTES {
            return Err(format!(
                "layout file exceeds maximum size of {} bytes",
                MAX_FILE_BYTES
            ));
        }

        check_json_complexity(&buf)?;
        let text = std::str::from_utf8(&buf)
            .map_err(|e| format!("layout file is not valid UTF-8: {e}"))?;
        let parsed: LayoutFile = serde_json::from_str(text)
            .map_err(|e| format!("unsupported or invalid layout JSON: {e}"))?;

        Self::from_file(parsed)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        validate_portable_path(path)?;
        check_protected_path_for_write(path)?;

        let title = title_from_path(path);
        let file_repr = self.to_file(title)?;
        let mut json = serde_json::to_string_pretty(&file_repr)
            .map_err(|e| format!("failed to serialize layout: {e}"))?;
        json.push('\n');

        if json.len() as u64 > MAX_FILE_BYTES {
            return Err(format!(
                "serialized layout exceeds maximum size of {} bytes",
                MAX_FILE_BYTES
            ));
        }

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "failed to create parent directory '{}': {e}",
                parent.display()
            )
        })?;

        let mut tmp = NamedTempFile::new_in(parent)
            .map_err(|e| format!("failed to create temporary layout file: {e}"))?;
        tmp.write_all(json.as_bytes())
            .map_err(|e| format!("failed to write temporary layout file: {e}"))?;
        tmp.flush()
            .map_err(|e| format!("failed to flush temporary layout file: {e}"))?;
        tmp.as_file()
            .sync_all()
            .map_err(|e| format!("failed to sync temporary layout file: {e}"))?;

        // Re-check destination immediately before publishing. Never overwrite another file.
        check_protected_path_for_write(path)?;

        tmp.persist_noclobber(path).map_err(|e| {
            format!(
                "failed to atomically save layout '{}': {}",
                path.display(),
                e.error
            )
        })?;
        Ok(())
    }

    pub fn engine(&self) -> Engine {
        let mut base = [Binding::default(); 64];
        base[..INPUTS.len()].copy_from_slice(&self.base);

        let mut layers = Vec::with_capacity(self.layers.len());
        for layer in &self.layers {
            let mut bindings = [Binding::default(); 64];
            for (idx, slot) in bindings.iter_mut().take(INPUTS.len()).enumerate() {
                *slot = layer.overrides[idx].unwrap_or(self.base[idx]);
            }
            layers.push(Layer {
                shortcut: layer.shortcut().mask(),
                hold_ms: layer.hold_ms,
                toggle: layer.toggle,
                bindings,
            });
        }

        // Defense-in-depth: instant switches never carry gameplay bindings.
        for layer in &self.layers {
            if layer.instant() {
                base[layer.source] = Binding::default();
                for compiled in &mut layers {
                    compiled.bindings[layer.source] = Binding::default();
                }
            }
        }

        Engine::new(base, layers)
    }

    pub fn names(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(1 + self.layers.len());
        out.push("Base".to_string());
        for layer in &self.layers {
            out.push(layer.name.clone());
        }
        out
    }

    pub fn binding(&self, layer: usize, source: usize) -> Binding {
        if source >= INPUTS.len() || self.is_instant_switch(source) {
            return Binding::default();
        }
        if layer == 0 {
            return self.base[source];
        }
        match self.layers.get(layer - 1) {
            Some(spec) => spec.overrides[source].unwrap_or(self.base[source]),
            None => Binding::default(),
        }
    }

    pub fn set_binding(&mut self, layer: usize, source: usize, binding: Binding) {
        if source >= INPUTS.len() || self.is_instant_switch(source) {
            return;
        }
        let binding = sanitize_binding(binding);
        if layer == 0 {
            self.base[source] = binding;
        } else if let Some(spec) = self.layers.get_mut(layer - 1) {
            spec.overrides[source] = Some(binding);
        }
    }

    pub fn reset(&mut self, layer: usize, source: usize) {
        if source >= INPUTS.len() {
            return;
        }
        if self.is_instant_switch(source) {
            if layer == 0 {
                self.base[source] = Binding::default();
            } else if let Some(spec) = self.layers.get_mut(layer - 1) {
                spec.overrides[source] = None;
            }
            return;
        }
        if layer == 0 {
            self.base[source] = default_binding(source);
        } else if let Some(spec) = self.layers.get_mut(layer - 1) {
            spec.overrides[source] = None;
        }
    }

    pub fn add_layer(
        &mut self,
        name: &str,
        source: usize,
        toggle: bool,
        hold_ms: u16,
    ) -> Result<usize, String> {
        self.configure_set(
            None,
            name,
            Shortcut {
                source,
                second: None,
                toggle,
                hold_ms,
            },
        )
    }

    /// A new set uses None. Editing the shortcut keeps every existing override.
    pub fn configure_set(
        &mut self,
        layer: Option<usize>,
        name: &str,
        switch: Shortcut,
    ) -> Result<usize, String> {
        let switch = switch.validate()?;
        let clean_name = validate_layer_name(name)?;
        for (i, existing) in self.layers.iter().enumerate() {
            if layer == Some(i + 1) {
                continue;
            }
            if existing.name.eq_ignore_ascii_case(clean_name) {
                return Err(format!("There’s already a set named {clean_name}."));
            }
            if existing.shortcut().mask() == switch.mask() {
                return Err(format!(
                    "That shortcut already switches to {}.",
                    existing.name
                ));
            }
        }
        if let Some(index) = layer {
            let spec = index
                .checked_sub(1)
                .and_then(|i| self.layers.get_mut(i))
                .ok_or("Select a custom set to edit.")?;
            spec.name = clean_name.to_string();
            spec.source = switch.source;
            spec.second = switch.second;
            spec.toggle = switch.toggle;
            spec.hold_ms = switch.hold_ms;
            return Ok(index);
        }
        if self.layers.len() >= MAX_LAYERS {
            return Err(format!("You can save up to {MAX_LAYERS} sets per profile."));
        }
        // Keep dormant bindings so removing a switch restores the previous controls.
        self.layers.push(LayerSpec {
            name: clean_name.to_string(),
            source: switch.source,
            second: switch.second,
            toggle: switch.toggle,
            hold_ms: switch.hold_ms,
            overrides: [None; INPUTS.len()],
        });
        Ok(self.layers.len())
    }

    pub fn switch(&self, layer: usize) -> Option<Shortcut> {
        self.layers
            .get(layer.checked_sub(1)?)
            .map(LayerSpec::shortcut)
    }

    pub fn switch_for(&self, source: usize) -> Option<usize> {
        if !can_activate(source) {
            return None;
        }
        self.layers
            .iter()
            .enumerate()
            .filter(|(_, l)| l.shortcut().mask() & (1 << source) != 0)
            .min_by_key(|(_, l)| (!l.instant(), l.second.is_some()))
            .map(|(i, _)| i + 1)
    }

    pub fn uses_desktop(&self) -> bool {
        (0..=self.layers.len()).any(|n| {
            (0..INPUTS.len()).any(|i| {
                let b = self.binding(n, i);
                b.output >= MOUSE || b.also >= MOUSE
            })
        })
    }

    pub fn editor_buttons(&self) -> u64 {
        (0..=self.layers.len()).fold(0, |mask, n| {
            (0..22)
                .filter(|&i| self.binding(n, i).output == EDITOR)
                .fold(mask, |m, i| m | (1 << i))
        })
    }

    pub fn remove_layer(&mut self, layer: usize) {
        if layer == 0 || layer > self.layers.len() {
            return;
        }
        self.layers.remove(layer - 1);
    }

    pub fn shortcut(&self, layer: usize) -> Option<(usize, bool, u16)> {
        if layer == 0 {
            return None;
        }
        self.layers
            .get(layer - 1)
            .map(|l| (l.source, l.toggle, l.hold_ms))
    }

    pub fn is_instant_switch(&self, source: usize) -> bool {
        self.layers
            .iter()
            .any(|l| l.source == source && l.instant())
    }

    fn to_file(&self, title: String) -> Result<LayoutFile, String> {
        let mut base_bindings: BTreeMap<String, BindingFile> = BTreeMap::new();
        let mut base_axes: BTreeMap<String, AxisOptionsFile> = BTreeMap::new();

        // Standard buttons (0..=21), soft triggers (24..=25), touch sensors (26..=31).
        for idx in 0..INPUTS.len() {
            if is_trigger_full(idx) || is_direction_input(idx) {
                continue;
            }
            let binding = if self.is_instant_switch(idx) {
                Binding::default()
            } else {
                sanitize_binding(self.base[idx])
            };
            if !binding_eq(binding, default_binding(idx)) {
                base_bindings.insert(INPUTS[idx].to_string(), binding_to_file(binding)?);
            }
        }

        // Full triggers (22..=23): 1:1 Held matches Windows analog pass-through;
        // Off or any digital remap turns off the analog trigger axis.
        let mut base_trigger_analog = [true; 2];
        let mut base_trigger_has_digital = [false; 2];
        for (side, tg) in TRIGGER_GROUPS.iter().enumerate() {
            let full = if self.is_instant_switch(tg.full_idx) {
                Binding::default()
            } else {
                sanitize_binding(self.base[tg.full_idx])
            };
            if binding_eq(full, default_binding(tg.full_idx)) {
                base_trigger_analog[side] = true;
            } else {
                base_trigger_analog[side] = false;
                base_axes.insert(tg.axis_id.to_string(), AxisOptionsFile::trigger("off"));
                if full.output != 0 {
                    base_bindings.insert(INPUTS[tg.full_idx].to_string(), binding_to_file(full)?);
                    base_trigger_has_digital[side] = true;
                }
            }
        }

        // Directional groups (32..=47): only enable axis d-pad target when at least
        // one direction in the group is bound; explicitly silence unbound pad directions
        // so Windows/Linux never activate dormant D-pad defaults.
        let mut base_dir_active = [false; 4];
        for (g_idx, group) in DIR_GROUPS.iter().enumerate() {
            let active = group.indices.iter().any(|&idx| {
                !self.is_instant_switch(idx) && sanitize_binding(self.base[idx]).output != 0
            });
            base_dir_active[g_idx] = active;
            if active {
                base_axes.insert(
                    group.axis_id.to_string(),
                    AxisOptionsFile::directional("d-pad", group.default_deadzone),
                );
                for (slot, &idx) in group.indices.iter().enumerate() {
                    let b = sanitize_binding(self.base[idx]);
                    if b.output != 0 {
                        base_bindings.insert(INPUTS[idx].to_string(), binding_to_file(b)?);
                    } else if group.windows_dpad_defaults[slot] != 0 {
                        base_bindings.insert(INPUTS[idx].to_string(), BindingFile::off());
                    }
                }
            }
        }

        // Action sets (layers).
        let mut sets = Vec::with_capacity(self.layers.len());
        let mut seen_names = HashSet::with_capacity(self.layers.len());
        let mut seen_sources = HashSet::with_capacity(self.layers.len());
        for layer in &self.layers {
            let clean_name = validate_layer_name(&layer.name)?;
            if !seen_names.insert(clean_name.to_ascii_lowercase()) {
                return Err(format!("duplicate layer name '{clean_name}'"));
            }
            if layer.source >= INPUTS.len() || !can_activate(layer.source) {
                return Err(format!("invalid shortcut source index {}", layer.source));
            }
            if !seen_sources.insert(layer.shortcut().mask()) {
                return Err(format!("duplicate shortcut '{}'", INPUTS[layer.source]));
            }
            if layer.hold_ms > MAX_HOLD_MS {
                return Err(format!(
                    "hold delay {} ms exceeds maximum of {MAX_HOLD_MS} ms",
                    layer.hold_ms
                ));
            }

            let mut set_bindings: BTreeMap<String, BindingFile> = BTreeMap::new();
            let mut set_axes: BTreeMap<String, AxisOptionsFile> = BTreeMap::new();

            // Non-trigger-full, non-direction overrides.
            for idx in 0..INPUTS.len() {
                if is_trigger_full(idx) || is_direction_input(idx) || self.is_instant_switch(idx) {
                    continue;
                }
                if let Some(binding) = layer.overrides[idx] {
                    set_bindings.insert(
                        INPUTS[idx].to_string(),
                        binding_to_file(sanitize_binding(binding))?,
                    );
                }
            }

            // Trigger overrides.
            for (side, tg) in TRIGGER_GROUPS.iter().enumerate() {
                if self.is_instant_switch(tg.full_idx) {
                    continue;
                }
                let Some(raw) = layer.overrides[tg.full_idx] else {
                    continue;
                };
                let b = sanitize_binding(raw);
                let is_stock_analog = binding_eq(b, default_binding(tg.full_idx));
                if base_trigger_analog[side] {
                    if is_stock_analog {
                        set_bindings.insert(INPUTS[tg.full_idx].to_string(), binding_to_file(b)?);
                    } else {
                        set_axes.insert(tg.axis_id.to_string(), AxisOptionsFile::trigger("off"));
                        if b.output != 0 {
                            set_bindings
                                .insert(INPUTS[tg.full_idx].to_string(), binding_to_file(b)?);
                        }
                    }
                } else if is_stock_analog {
                    set_axes.insert(tg.axis_id.to_string(), AxisOptionsFile::trigger(tg.axis_id));
                    if base_trigger_has_digital[side] {
                        set_bindings.insert(INPUTS[tg.full_idx].to_string(), BindingFile::off());
                    }
                } else if b.output != 0 {
                    set_bindings.insert(INPUTS[tg.full_idx].to_string(), binding_to_file(b)?);
                } else {
                    set_bindings.insert(INPUTS[tg.full_idx].to_string(), BindingFile::off());
                }
            }

            // Directional overrides.
            for (g_idx, group) in DIR_GROUPS.iter().enumerate() {
                let layer_active = group.indices.iter().any(|&idx| {
                    let eff = layer.overrides[idx].unwrap_or(self.base[idx]);
                    sanitize_binding(eff).output != 0
                });
                if layer_active != base_dir_active[g_idx] {
                    let target = if layer_active {
                        "d-pad"
                    } else {
                        group.default_target
                    };
                    set_axes.insert(
                        group.axis_id.to_string(),
                        AxisOptionsFile::directional(target, group.default_deadzone),
                    );
                }
                for (slot, &idx) in group.indices.iter().enumerate() {
                    if let Some(raw) = layer.overrides[idx] {
                        let b = sanitize_binding(raw);
                        if layer_active || base_dir_active[g_idx] {
                            set_bindings.insert(INPUTS[idx].to_string(), binding_to_file(b)?);
                        }
                    } else if layer_active
                        && !base_dir_active[g_idx]
                        && group.windows_dpad_defaults[slot] != 0
                    {
                        set_bindings.insert(INPUTS[idx].to_string(), BindingFile::off());
                    }
                }
            }

            sets.push(ActionSetFile {
                on_sound: None,
                off_sound: None,
                vibration: None,
                pulse_ms: None,
                notice: None,
                second: layer.second.map(|i| INPUTS[i].to_owned()),
                toggle: if layer.toggle { Some(true) } else { None },
                hold_ms: if layer.hold_ms > 0 {
                    Some(i32::from(layer.hold_ms))
                } else {
                    None
                },
                name: clean_name.to_string(),
                hold: INPUTS[layer.source].to_string(),
                bindings: if set_bindings.is_empty() {
                    None
                } else {
                    Some(set_bindings)
                },
                axes: if set_axes.is_empty() {
                    None
                } else {
                    Some(set_axes)
                },
            });
        }

        let profile = ProfileFile {
            title: None,
            game_rumble_reduction: None,
            sets: if sets.is_empty() { None } else { Some(sets) },
            executable: None,
            aliases: None,
            bindings: if base_bindings.is_empty() {
                None
            } else {
                Some(base_bindings)
            },
            axes: if base_axes.is_empty() {
                None
            } else {
                Some(base_axes)
            },
        };

        Ok(LayoutFile {
            format: FORMAT.to_string(),
            title: Some(title),
            profile,
            notes: None,
            steam_vdf: None,
            sounds: None,
        })
    }

    fn from_file(file: LayoutFile) -> Result<Self, String> {
        if file.format != FORMAT {
            return Err(format!(
                "unsupported layout format '{}' (expected '{FORMAT}')",
                file.format
            ));
        }

        if let Some(ref title) = file.title
            && !is_safe_label(title, MAX_TITLE_CHARS)
        {
            return Err("invalid layout title".to_string());
        }
        if let Some(ref notes) = file.notes
            && !notes.is_empty()
        {
            return Err("layout contains unsupported notes".to_string());
        }
        if let Some(ref vdf) = file.steam_vdf
            && !vdf.is_empty()
        {
            return Err("layout contains unsupported embedded SteamVDF data".to_string());
        }
        if let Some(ref sounds) = file.sounds
            && !sounds.is_empty()
        {
            return Err("layout contains unsupported custom sound attachments".to_string());
        }

        let prof = file.profile;
        if prof.title.as_deref().is_some_and(|s| !s.is_empty()) {
            return Err("non-portable profile title is not allowed in a shared layout".to_string());
        }
        if prof.executable.as_deref().is_some_and(|s| !s.is_empty()) {
            return Err(
                "non-portable executable path is not allowed in a shared layout".to_string(),
            );
        }
        if prof.aliases.as_ref().is_some_and(|a| !a.is_empty()) {
            return Err(
                "non-portable executable aliases are not allowed in a shared layout".to_string(),
            );
        }
        if let Some(rumble) = prof.game_rumble_reduction
            && rumble != 0
        {
            return Err(format!(
                "unsupported non-zero gameRumbleReduction ({rumble}) in layout"
            ));
        }

        let raw_base_bindings = prof.bindings.unwrap_or_default();
        if raw_base_bindings.len() > INPUTS.len() {
            return Err(format!(
                "base profile has too many bindings ({} > {})",
                raw_base_bindings.len(),
                INPUTS.len()
            ));
        }

        let raw_base_axes = prof.axes.unwrap_or_default();
        let raw_sets = prof.sets.unwrap_or_default();
        if raw_sets.len() > MAX_LAYERS {
            return Err(format!(
                "layout has too many action sets ({} > {MAX_LAYERS})",
                raw_sets.len()
            ));
        }

        let mut total_rows = 0usize;
        for set in &raw_sets {
            total_rows = total_rows
                .saturating_add(2)
                .saturating_add(set.bindings.as_ref().map_or(0, BTreeMap::len))
                .saturating_add(set.axes.as_ref().map_or(0, BTreeMap::len));
            if total_rows > MAX_LAYOUT_ROWS {
                return Err("layout exceeds maximum supported control count".to_string());
            }
        }

        // Parse & validate base axes.
        let base_axes = parse_axes_map(&raw_base_axes, "base profile")?;
        let base_trigger_analog = [
            base_axes.trigger_analog[0].unwrap_or(true),
            base_axes.trigger_analog[1].unwrap_or(true),
        ];
        let base_dir_dpad = [
            base_axes.dir_dpad[0].unwrap_or(false),
            base_axes.dir_dpad[1].unwrap_or(false),
            base_axes.dir_dpad[2].unwrap_or(false),
            base_axes.dir_dpad[3].unwrap_or(false),
        ];

        // Parse & validate base bindings.
        let mut parsed_base: [Option<Binding>; INPUTS.len()] = [None; INPUTS.len()];
        for (input_name, binding_file) in raw_base_bindings {
            let idx = input_index(&input_name)
                .ok_or_else(|| format!("unsupported input '{input_name}' in base profile"))?;
            parsed_base[idx] = Some(binding_from_file(&input_name, binding_file)?);
        }

        let mut layout = Self::default();

        // Populate non-trigger-full, non-direction base bindings.
        for idx in 0..INPUTS.len() {
            if is_trigger_full(idx) || is_direction_input(idx) {
                continue;
            }
            if let Some(b) = parsed_base[idx] {
                layout.base[idx] = b;
            }
        }

        // Populate base full triggers (reflecting legacy analog pass-through).
        for (side, tg) in TRIGGER_GROUPS.iter().enumerate() {
            match parsed_base[tg.full_idx] {
                Some(b) if b.output != 0 => layout.base[tg.full_idx] = b,
                _ => {
                    layout.base[tg.full_idx] = if base_trigger_analog[side] {
                        default_binding(tg.full_idx)
                    } else {
                        Binding::default()
                    };
                }
            }
        }

        // Populate base directional inputs; track dormant non-empty bindings when inactive.
        let mut dormant_base_dir: [Option<Binding>; INPUTS.len()] = [None; INPUTS.len()];
        let mut dormant_dir_used = [false; INPUTS.len()];
        for (g_idx, group) in DIR_GROUPS.iter().enumerate() {
            for (slot, &idx) in group.indices.iter().enumerate() {
                if base_dir_dpad[g_idx] {
                    layout.base[idx] = match parsed_base[idx] {
                        Some(b) => b,
                        None => dpad_default_binding(group.windows_dpad_defaults[slot]),
                    };
                } else {
                    layout.base[idx] = Binding::default();
                    if let Some(b) = parsed_base[idx]
                        && b.output != 0
                    {
                        dormant_base_dir[idx] = Some(b);
                    }
                }
            }
        }

        // Parse & validate action sets.
        let mut seen_names = HashSet::with_capacity(raw_sets.len());
        let mut seen_sources = HashSet::with_capacity(raw_sets.len());
        for set_file in raw_sets {
            if !is_safe_label(&set_file.name, MAX_NAME_CHARS) {
                return Err("invalid action set name".to_string());
            }
            let clean_name = validate_layer_name(&set_file.name)?;
            if !seen_names.insert(clean_name.to_ascii_lowercase()) {
                return Err(format!("duplicate action set name '{clean_name}'"));
            }

            let source = input_index(&set_file.hold).ok_or_else(|| {
                format!(
                    "unsupported shortcut input '{}' in action set '{clean_name}'",
                    set_file.hold
                )
            })?;
            if !can_activate(source) {
                return Err(format!(
                    "input '{}' cannot activate action set '{clean_name}'",
                    set_file.hold
                ));
            }
            let second = set_file
                .second
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| input_index(s).ok_or("Unknown second button in the set shortcut."))
                .transpose()?;
            let shortcut = Shortcut {
                source,
                second,
                ..Default::default()
            }
            .validate()?;
            if !seen_sources.insert(shortcut.mask()) {
                return Err(format!("Duplicate shortcut for {clean_name}."));
            }

            if set_file.on_sound.as_deref().is_some_and(|s| !s.is_empty())
                || set_file.off_sound.as_deref().is_some_and(|s| !s.is_empty())
            {
                return Err(format!(
                    "unsupported sound feedback in action set '{clean_name}'"
                ));
            }
            if set_file.vibration.unwrap_or(0) != 0 || set_file.pulse_ms.unwrap_or(0) != 0 {
                return Err(format!(
                    "unsupported haptic vibration feedback in action set '{clean_name}'"
                ));
            }
            if set_file.notice.unwrap_or(0) != 0 {
                return Err(format!(
                    "unsupported overlay notice in action set '{clean_name}'"
                ));
            }

            let hold_ms_i32 = set_file.hold_ms.unwrap_or(0);
            if !(0..=i32::from(MAX_HOLD_MS)).contains(&hold_ms_i32) {
                return Err(format!(
                    "holdMs {hold_ms_i32} out of range (0..={MAX_HOLD_MS}) in action set '{clean_name}'"
                ));
            }
            let hold_ms = hold_ms_i32 as u16;
            let toggle = set_file.toggle.unwrap_or(false);

            let raw_set_bindings = set_file.bindings.unwrap_or_default();
            if raw_set_bindings.len() > INPUTS.len() {
                return Err(format!(
                    "action set '{clean_name}' has too many bindings ({} > {})",
                    raw_set_bindings.len(),
                    INPUTS.len()
                ));
            }
            let raw_set_axes = set_file.axes.unwrap_or_default();
            let set_axes = parse_axes_map(&raw_set_axes, clean_name)?;

            let mut parsed_set: [Option<Binding>; INPUTS.len()] = [None; INPUTS.len()];
            for (input_name, binding_file) in raw_set_bindings {
                let idx = input_index(&input_name).ok_or_else(|| {
                    format!("unsupported input '{input_name}' in action set '{clean_name}'")
                })?;
                parsed_set[idx] = Some(binding_from_file(&input_name, binding_file)?);
            }

            let mut overrides = [None; INPUTS.len()];

            // Non-trigger-full, non-direction overrides.
            for idx in 0..INPUTS.len() {
                if is_trigger_full(idx) || is_direction_input(idx) {
                    continue;
                }
                overrides[idx] = parsed_set[idx];
            }

            // Trigger overrides.
            for (side, tg) in TRIGGER_GROUPS.iter().enumerate() {
                let axis_ov = set_axes.trigger_analog[side];
                let eff_analog = axis_ov.unwrap_or(base_trigger_analog[side]);
                overrides[tg.full_idx] = match (axis_ov, parsed_set[tg.full_idx]) {
                    (_, Some(b)) if b.output != 0 => Some(b),
                    (Some(true), None) | (Some(true), Some(_)) => {
                        Some(default_binding(tg.full_idx))
                    }
                    (Some(false), None) | (Some(false), Some(_)) => Some(Binding::default()),
                    (None, Some(_)) => {
                        if eff_analog {
                            Some(default_binding(tg.full_idx))
                        } else {
                            Some(Binding::default())
                        }
                    }
                    (None, None) => None,
                };
            }

            // Directional overrides.
            for (g_idx, group) in DIR_GROUPS.iter().enumerate() {
                let layer_dpad = set_axes.dir_dpad[g_idx].unwrap_or(base_dir_dpad[g_idx]);
                for (slot, &idx) in group.indices.iter().enumerate() {
                    if layer_dpad {
                        match parsed_set[idx] {
                            Some(b) => {
                                if !base_dir_dpad[g_idx]
                                    && b.output == 0
                                    && layout.base[idx].output == 0
                                {
                                    overrides[idx] = None;
                                } else {
                                    overrides[idx] = Some(b);
                                }
                            }
                            None => {
                                if !base_dir_dpad[g_idx] {
                                    if let Some(dormant) = dormant_base_dir[idx] {
                                        dormant_dir_used[idx] = true;
                                        overrides[idx] = Some(dormant);
                                    } else if group.windows_dpad_defaults[slot] != 0 {
                                        overrides[idx] = Some(dpad_default_binding(
                                            group.windows_dpad_defaults[slot],
                                        ));
                                    }
                                }
                            }
                        }
                    } else {
                        match parsed_set[idx] {
                            Some(b) if b.output != 0 => {
                                return Err(format!(
                                    "inactive directional input '{}' has a binding while '{}' is not d-pad in action set '{clean_name}'",
                                    INPUTS[idx], group.axis_id
                                ));
                            }
                            Some(_) if base_dir_dpad[g_idx] => {
                                overrides[idx] = Some(Binding::default());
                            }
                            None if base_dir_dpad[g_idx] && layout.base[idx].output != 0 => {
                                overrides[idx] = Some(Binding::default());
                            }
                            _ => {}
                        }
                    }
                }
            }

            layout.layers.push(LayerSpec {
                name: clean_name.to_string(),
                source,
                second,
                toggle,
                hold_ms,
                overrides,
            });
        }

        // Reject dormant base directional bindings that were never activated by any set,
        // rather than silently dropping them or accidentally firing them.
        for group in &DIR_GROUPS {
            for &idx in &group.indices {
                if dormant_base_dir[idx].is_some() && !dormant_dir_used[idx] {
                    return Err(format!(
                        "inactive directional input '{}' has a binding while '{}' is not d-pad",
                        INPUTS[idx], group.axis_id
                    ));
                }
            }
        }

        // Instant switches carry no gameplay bindings on Base or any layer.
        for i in 0..layout.layers.len() {
            if layout.layers[i].instant() {
                let switch_src = layout.layers[i].source;
                layout.base[switch_src] = Binding::default();
                for layer in &mut layout.layers {
                    layer.overrides[switch_src] = None;
                }
            }
        }

        Ok(layout)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutFile {
    format: String,
    #[serde(rename = "Title", default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(rename = "Profile")]
    profile: ProfileFile,
    #[serde(rename = "Notes", default, skip_serializing_if = "Option::is_none")]
    notes: Option<Vec<String>>,
    #[serde(rename = "SteamVDF", default, skip_serializing_if = "Option::is_none")]
    steam_vdf: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sounds: Option<BTreeMap<String, String>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(
        rename = "gameRumbleReduction",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    game_rumble_reduction: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sets: Option<Vec<ActionSetFile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    executable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aliases: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bindings: Option<BTreeMap<String, BindingFile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    axes: Option<BTreeMap<String, AxisOptionsFile>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionSetFile {
    #[serde(rename = "onSound", default, skip_serializing_if = "Option::is_none")]
    on_sound: Option<String>,
    #[serde(rename = "offSound", default, skip_serializing_if = "Option::is_none")]
    off_sound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vibration: Option<i32>,
    #[serde(rename = "pulseMs", default, skip_serializing_if = "Option::is_none")]
    pulse_ms: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notice: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    second: Option<String>,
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

#[derive(Serialize, Deserialize)]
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
    fn off() -> Self {
        Self {
            also: None,
            delay_ms: None,
            output: String::new(),
            mode: "held".to_string(),
            rate: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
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
    fn trigger(target: &str) -> Self {
        Self {
            soft: None,
            target: target.to_string(),
            deadzone: 0,
            sensitivity: 100,
            curve: "linear".to_string(),
            invert_x: None,
            invert_y: None,
            threshold: Some(DEFAULT_TRIGGER_THRESHOLD),
            activation: None,
        }
    }

    fn directional(target: &str, deadzone: i32) -> Self {
        Self {
            soft: None,
            target: target.to_string(),
            deadzone,
            sensitivity: 100,
            curve: "linear".to_string(),
            invert_x: None,
            invert_y: None,
            threshold: None,
            activation: None,
        }
    }
}

struct ParsedAxes {
    trigger_analog: [Option<bool>; 2],
    dir_dpad: [Option<bool>; 4],
}

fn parse_axes_map(
    axes: &BTreeMap<String, AxisOptionsFile>,
    context: &str,
) -> Result<ParsedAxes, String> {
    let mut parsed = ParsedAxes {
        trigger_analog: [None; 2],
        dir_dpad: [None; 4],
    };

    for (axis_id, ax) in axes {
        if !(0..=95).contains(&ax.deadzone) {
            return Err(format!(
                "invalid deadzone {} for axis '{axis_id}' in {context}",
                ax.deadzone
            ));
        }
        if !(1..=300).contains(&ax.sensitivity) {
            return Err(format!(
                "invalid sensitivity {} for axis '{axis_id}' in {context}",
                ax.sensitivity
            ));
        }
        if !matches!(ax.curve.as_str(), "linear" | "precision" | "aggressive") {
            return Err(format!(
                "invalid response curve '{}' for axis '{axis_id}' in {context}",
                ax.curve
            ));
        }

        let invert_x = ax.invert_x.unwrap_or(false);
        let invert_y = ax.invert_y.unwrap_or(false);
        let soft = ax.soft.unwrap_or(0);
        let activation = ax.activation.as_deref().unwrap_or("");

        match axis_id.as_str() {
            "left-trigger" | "right-trigger" => {
                let side = usize::from(axis_id == "right-trigger");
                let allowed_target =
                    matches!(ax.target.as_str(), "left-trigger" | "right-trigger" | "off");
                if !allowed_target {
                    return Err(format!(
                        "invalid target '{}' for axis '{axis_id}' in {context}",
                        ax.target
                    ));
                }
                let threshold = ax.threshold.unwrap_or(0);
                if !(1..=100).contains(&threshold) || soft < 0 || soft >= threshold {
                    return Err(format!(
                        "invalid trigger thresholds (soft={soft}, threshold={threshold}) for '{axis_id}' in {context}"
                    ));
                }
                let is_default_tuning = ax.deadzone == 0
                    && ax.sensitivity == 100
                    && ax.curve == "linear"
                    && !invert_x
                    && !invert_y
                    && threshold == DEFAULT_TRIGGER_THRESHOLD
                    && soft == 0
                    && activation.is_empty();
                if !is_default_tuning {
                    return Err(format!(
                        "unsupported non-default analog tuning for '{axis_id}' in {context}"
                    ));
                }
                if ax.target == axis_id.as_str() {
                    parsed.trigger_analog[side] = Some(true);
                } else if ax.target == "off" {
                    parsed.trigger_analog[side] = Some(false);
                } else {
                    return Err(format!(
                        "unsupported cross-mapped trigger target '{}' for '{axis_id}' in {context}",
                        ax.target
                    ));
                }
            }
            "left-pad" | "right-pad" => {
                let g_idx = usize::from(axis_id == "right-pad");
                let allowed_target = matches!(
                    ax.target.as_str(),
                    "off" | "mouse" | "left-stick" | "right-stick" | "d-pad" | "click-d-pad"
                );
                if !allowed_target {
                    return Err(format!(
                        "invalid target '{}' for axis '{axis_id}' in {context}",
                        ax.target
                    ));
                }
                let threshold = ax.threshold.unwrap_or(0);
                let is_default_tuning = ax.deadzone == 18
                    && ax.sensitivity == 100
                    && ax.curve == "linear"
                    && !invert_x
                    && !invert_y
                    && (threshold == 0 || threshold == DEFAULT_TRIGGER_THRESHOLD)
                    && soft == 0
                    && activation.is_empty();
                if !is_default_tuning {
                    return Err(format!(
                        "unsupported non-default analog tuning for '{axis_id}' in {context}"
                    ));
                }
                if ax.target == "d-pad" {
                    parsed.dir_dpad[g_idx] = Some(true);
                } else if ax.target == "off" {
                    parsed.dir_dpad[g_idx] = Some(false);
                } else {
                    return Err(format!(
                        "unsupported trackpad target '{}' for '{axis_id}' in {context}",
                        ax.target
                    ));
                }
            }
            "left-stick" | "right-stick" => {
                let g_idx = 2 + usize::from(axis_id == "right-stick");
                let allowed_target = matches!(
                    ax.target.as_str(),
                    "left-stick" | "right-stick" | "off" | "d-pad" | "mouse"
                );
                if !allowed_target {
                    return Err(format!(
                        "invalid target '{}' for axis '{axis_id}' in {context}",
                        ax.target
                    ));
                }
                let threshold = ax.threshold.unwrap_or(0);
                let is_default_tuning = ax.deadzone == 0
                    && ax.sensitivity == 100
                    && ax.curve == "linear"
                    && !invert_x
                    && !invert_y
                    && (threshold == 0 || threshold == DEFAULT_TRIGGER_THRESHOLD)
                    && soft == 0
                    && activation.is_empty();
                if !is_default_tuning {
                    return Err(format!(
                        "unsupported non-default analog tuning for '{axis_id}' in {context}"
                    ));
                }
                if ax.target == "d-pad" {
                    parsed.dir_dpad[g_idx] = Some(true);
                } else if ax.target == axis_id.as_str() {
                    parsed.dir_dpad[g_idx] = Some(false);
                } else {
                    return Err(format!(
                        "unsupported stick target '{}' for '{axis_id}' in {context}",
                        ax.target
                    ));
                }
            }
            "gyro" => {
                let allowed_target = matches!(
                    ax.target.as_str(),
                    "off" | "mouse" | "left-stick" | "right-stick"
                );
                if !allowed_target {
                    return Err(format!(
                        "invalid target '{}' for axis 'gyro' in {context}",
                        ax.target
                    ));
                }
                if !activation.is_empty() && input_index(activation).is_none() {
                    return Err(format!(
                        "invalid gyro activation button '{activation}' in {context}"
                    ));
                }
                let threshold = ax.threshold.unwrap_or(0);
                let is_default_off = ax.target == "off"
                    && ax.deadzone == 4
                    && ax.sensitivity == 100
                    && ax.curve == "linear"
                    && !invert_x
                    && !invert_y
                    && (threshold == 0 || threshold == DEFAULT_TRIGGER_THRESHOLD)
                    && soft == 0
                    && activation.is_empty();
                if !is_default_off {
                    return Err(format!("unsupported gyro axis configuration in {context}"));
                }
            }
            _ => {
                return Err(format!("unsupported axis '{axis_id}' in {context}"));
            }
        }
    }

    Ok(parsed)
}

fn input_index(name: &str) -> Option<usize> {
    INPUTS.iter().position(|&item| item == name)
}

fn output_index(name: &str) -> Option<u8> {
    OUTPUTS
        .iter()
        .position(|&item| item == name)
        .map(|i| i as u8)
}

fn can_activate(source: usize) -> bool {
    source < 32
}

fn is_trigger_full(source: usize) -> bool {
    source == 22 || source == 23
}

fn is_direction_input(source: usize) -> bool {
    source >= 32 && source < INPUTS.len()
}

fn default_binding(source: usize) -> Binding {
    // 1:1 passthrough for standard Xbox buttons (0..=14) and full triggers (22..=23,
    // reflecting legacy analog pass-through). Extra physical buttons, soft pulls,
    // touch sensors, and directional inputs default to Off.
    let output = INPUTS
        .get(source)
        .and_then(|&name| output_index(name))
        .unwrap_or(0);
    Binding {
        output,
        also: 0,
        mode: Mode::Held,
        rate: 0,
        delay_ms: 0,
    }
}

fn dpad_default_binding(output: u8) -> Binding {
    Binding {
        output,
        also: 0,
        mode: Mode::Held,
        rate: 0,
        delay_ms: 0,
    }
}

fn sanitize_binding(mut binding: Binding) -> Binding {
    if binding.output as usize >= OUTPUTS.len() {
        binding.output = 0;
    }
    if binding.output == EDITOR {
        return Binding {
            output: EDITOR,
            ..Binding::default()
        };
    }
    if binding.also as usize >= OUTPUTS.len()
        || binding.also == binding.output
        || binding.also == EDITOR
    {
        binding.also = 0;
    }
    if binding.output == 0 {
        return Binding::default();
    }
    match binding.mode {
        Mode::Rapid | Mode::RapidToggle => {
            binding.rate = if binding.rate == 0 {
                DEFAULT_RATE
            } else {
                binding.rate.clamp(MIN_RATE, MAX_RATE)
            };
            binding.delay_ms = 0;
        }
        Mode::Tap | Mode::Long | Mode::Double => {
            binding.rate = 0;
            if binding.delay_ms != 0 {
                binding.delay_ms = binding.delay_ms.clamp(MIN_DELAY_MS, MAX_DELAY_MS);
            }
        }
        Mode::Held | Mode::Toggle | Mode::Press | Mode::Release | Mode::PressRelease => {
            binding.rate = 0;
            binding.delay_ms = 0;
        }
    }
    binding
}

fn mode_to_str(mode: Mode) -> &'static str {
    match mode {
        Mode::Held => "held",
        Mode::Toggle => "toggle",
        Mode::Rapid => "rapid-held",
        Mode::RapidToggle => "rapid-toggle",
        Mode::Tap => "tap",
        Mode::Long => "long",
        Mode::Double => "double",
        Mode::Press => "press",
        Mode::Release => "release",
        Mode::PressRelease => "press-release",
    }
}

fn str_to_mode(s: &str) -> Option<Mode> {
    match s {
        "held" => Some(Mode::Held),
        "toggle" => Some(Mode::Toggle),
        "rapid-held" => Some(Mode::Rapid),
        "rapid-toggle" => Some(Mode::RapidToggle),
        "tap" => Some(Mode::Tap),
        "long" => Some(Mode::Long),
        "double" => Some(Mode::Double),
        "press" => Some(Mode::Press),
        "release" => Some(Mode::Release),
        "press-release" => Some(Mode::PressRelease),
        _ => None,
    }
}

fn binding_eq(a: Binding, b: Binding) -> bool {
    a.output == b.output
        && a.also == b.also
        && mode_to_str(a.mode) == mode_to_str(b.mode)
        && a.rate == b.rate
        && a.delay_ms == b.delay_ms
}

fn opt_binding_eq(a: Option<Binding>, b: Option<Binding>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => binding_eq(x, y),
        (None, None) => true,
        _ => false,
    }
}

fn binding_to_file(binding: Binding) -> Result<BindingFile, String> {
    let binding = sanitize_binding(binding);
    let output = *OUTPUTS
        .get(binding.output as usize)
        .ok_or_else(|| format!("invalid output index {}", binding.output))?;
    if output.is_empty() {
        return Ok(BindingFile::off());
    }
    let also = if binding.also == 0 {
        None
    } else {
        let name = *OUTPUTS
            .get(binding.also as usize)
            .ok_or_else(|| format!("invalid secondary output index {}", binding.also))?;
        if name.is_empty() {
            None
        } else {
            Some(name.to_string())
        }
    };
    let rate = match binding.mode {
        Mode::Rapid | Mode::RapidToggle => Some(i32::from(binding.rate)),
        _ => None,
    };
    let delay_ms = match binding.mode {
        Mode::Tap | Mode::Long | Mode::Double if binding.delay_ms > 0 => {
            Some(i32::from(binding.delay_ms))
        }
        _ => None,
    };
    Ok(BindingFile {
        also,
        delay_ms,
        output: output.to_string(),
        mode: mode_to_str(binding.mode).to_string(),
        rate,
    })
}

fn binding_from_file(source_name: &str, file: BindingFile) -> Result<Binding, String> {
    let output = output_index(&file.output)
        .ok_or_else(|| format!("unsupported output '{}' for '{source_name}'", file.output))?;
    let also_str = file.also.as_deref().unwrap_or("");
    let also = if also_str.is_empty() {
        0
    } else {
        let idx = output_index(also_str).ok_or_else(|| {
            format!("unsupported secondary output '{also_str}' for '{source_name}'")
        })?;
        if output == 0 || idx == 0 || idx == output {
            return Err(format!(
                "invalid secondary output '{also_str}' for '{source_name}'"
            ));
        }
        idx
    };

    let mode = str_to_mode(&file.mode).ok_or_else(|| {
        format!(
            "unsupported binding mode '{}' for '{source_name}'",
            file.mode
        )
    })?;

    if also == EDITOR || (output == EDITOR && (mode != Mode::Held || also != 0)) {
        return Err("Open PadRelay editor needs a normal press with no other action.".into());
    }
    let rate = match mode {
        Mode::Rapid | Mode::RapidToggle => {
            let r = file.rate.ok_or_else(|| {
                format!("rapid mode requires rate ({MIN_RATE}..={MAX_RATE}) for '{source_name}'")
            })?;
            if !(i32::from(MIN_RATE)..=i32::from(MAX_RATE)).contains(&r) {
                return Err(format!(
                    "rapid rate {r} out of range ({MIN_RATE}..={MAX_RATE}) for '{source_name}'"
                ));
            }
            r as u8
        }
        _ => {
            if let Some(r) = file.rate
                && !(0..=i32::from(MAX_RATE)).contains(&r)
            {
                return Err(format!("invalid rate {r} for '{source_name}'"));
            }
            0
        }
    };

    let delay_ms = match file.delay_ms {
        Some(d) => {
            if d != 0 && !(i32::from(MIN_DELAY_MS)..=i32::from(MAX_DELAY_MS)).contains(&d) {
                return Err(format!(
                    "delayMs {d} out of range ({MIN_DELAY_MS}..={MAX_DELAY_MS}) for '{source_name}'"
                ));
            }
            match mode {
                Mode::Tap | Mode::Long | Mode::Double => d as u16,
                _ => 0,
            }
        }
        None => 0,
    };

    if output == 0 {
        return Ok(Binding::default());
    }

    Ok(Binding {
        output,
        also,
        mode,
        rate,
        delay_ms,
    })
}

fn is_forbidden_label_char(c: char) -> bool {
    c.is_control() || matches!(c as u32, 0x2028..=0x202E | 0x2066..=0x2069)
}

fn is_safe_label(s: &str, max_chars: usize) -> bool {
    s.chars().count() <= max_chars && !s.chars().any(is_forbidden_label_char)
}

fn validate_layer_name(name: &str) -> Result<&str, String> {
    if !is_safe_label(name, MAX_NAME_CHARS) {
        return Err(format!(
            "layer name contains forbidden characters or exceeds {MAX_NAME_CHARS} characters"
        ));
    }
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("layer name cannot be empty".to_string());
    }
    if trimmed.eq_ignore_ascii_case("base") {
        return Err("layer name 'Base' is reserved".to_string());
    }
    Ok(trimmed)
}

fn title_from_path(path: &Path) -> String {
    let raw = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    if !raw.is_empty() && is_safe_label(raw, MAX_TITLE_CHARS) {
        raw.to_string()
    } else {
        "PadRelay layout".to_string()
    }
}

fn check_json_complexity(raw: &[u8]) -> Result<(), String> {
    if raw.contains(&0) {
        return Err("layout file contains NUL bytes".to_string());
    }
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
                if depth > MAX_JSON_DEPTH || containers > MAX_JSON_CONTAINERS {
                    return Err("layout JSON is too complex or deeply nested".to_string());
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    Ok(())
}

fn is_protected_live_filename(name: &str) -> bool {
    PROTECTED_LIVE_FILENAMES
        .iter()
        .any(|&reserved| name.eq_ignore_ascii_case(reserved))
}

fn validate_portable_path(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("layout path cannot be empty".to_string());
    }
    if let Some(raw) = path.to_str()
        && (raw.starts_with(r"\\.\") || raw.starts_with(r"\\?\"))
    {
        return Err("layout path cannot use a Windows device namespace".to_string());
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "layout file name must be valid UTF-8".to_string())?;

    if file_name.is_empty() || file_name.len() > MAX_FILENAME_BYTES {
        return Err(format!(
            "layout file name must be between 1 and {MAX_FILENAME_BYTES} bytes"
        ));
    }
    if file_name.ends_with(' ') || file_name.ends_with('.') {
        return Err("layout file name cannot end with a space or dot".to_string());
    }
    if file_name.chars().any(|c| {
        c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    }) {
        return Err(
            "layout file name contains characters incompatible with Windows or Linux".to_string(),
        );
    }

    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if !ext.eq_ignore_ascii_case("json") {
        return Err("layout file must use the portable .json extension".to_string());
    }

    let full_stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if full_stem.trim().is_empty() {
        return Err("layout file name cannot be empty before .json".to_string());
    }

    let first_part = file_name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ');
    if is_windows_reserved_name(first_part) {
        return Err(format!(
            "layout file name '{file_name}' uses a reserved Windows device name"
        ));
    }

    if is_protected_live_filename(file_name) {
        return Err(format!(
            "refusing to access protected live PadRelay database file '{file_name}'"
        ));
    }

    Ok(())
}

fn is_windows_reserved_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn candidate_live_db_paths(path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = Vec::new();
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(parent.to_path_buf());
    }
    if let Some(appdata) = std::env::var_os("APPDATA")
        && !appdata.is_empty()
    {
        dirs.push(PathBuf::from(appdata).join("PadRelay"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        dirs.push(PathBuf::from(xdg).join("padrelay"));
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        dirs.push(PathBuf::from(home).join(".config").join("padrelay"));
    }
    for dir in dirs {
        for name in PROTECTED_LIVE_FILENAMES {
            out.push(dir.join(name));
        }
    }
    out
}

fn check_canonical_not_protected(path: &Path) -> Result<(), String> {
    if let Ok(canon) = fs::canonicalize(path)
        && let Some(name) = canon.file_name().and_then(|n| n.to_str())
        && is_protected_live_filename(name)
    {
        return Err(format!(
            "refusing to access alias resolving to protected live PadRelay database '{name}'"
        ));
    }
    Ok(())
}

fn check_not_same_as_live_db(path: &Path) -> Result<(), String> {
    let Some(target_id) = platform::file_id(path) else {
        return Ok(());
    };
    for candidate in candidate_live_db_paths(path) {
        if let Some(live_id) = platform::file_id(&candidate)
            && target_id == live_id
        {
            return Err(format!(
                "refusing to access alias of protected live PadRelay database '{}'",
                candidate.display()
            ));
        }
    }
    Ok(())
}

fn check_protected_path_for_read(path: &Path) -> Result<(), String> {
    let lmeta = fs::symlink_metadata(path)
        .map_err(|e| format!("failed to inspect layout '{}': {e}", path.display()))?;
    if lmeta.file_type().is_symlink() {
        return Err(format!(
            "refusing to load layout from symbolic link '{}'",
            path.display()
        ));
    }
    if !lmeta.file_type().is_file() {
        return Err(format!(
            "layout path '{}' is not a regular file",
            path.display()
        ));
    }
    check_canonical_not_protected(path)?;
    check_not_same_as_live_db(path)?;
    Ok(())
}

fn check_protected_path_for_write(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(lmeta) => {
            if lmeta.file_type().is_symlink() {
                return Err(format!(
                    "refusing to overwrite symbolic link '{}'",
                    path.display()
                ));
            }
            if !lmeta.file_type().is_file() {
                return Err(format!(
                    "layout path '{}' is not a regular file",
                    path.display()
                ));
            }
            platform::verify_regular_save_target(path)?;
            check_canonical_not_protected(path)?;
            check_not_same_as_live_db(path)?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "failed to inspect layout destination '{}': {e}",
                path.display()
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) mod platform {
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    const FILE_TYPE_DISK: u32 = 0x0001;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const REJECT_ATTRIBUTES: u32 = FILE_ATTRIBUTE_DIRECTORY
        | FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;

    #[repr(C)]
    struct FileTime {
        low_date_time: u32,
        high_date_time: u32,
    }

    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileType(file: *mut core::ffi::c_void) -> u32;
        fn GetFileInformationByHandle(
            file: *mut core::ffi::c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
    }

    fn inspect_handle(file: &File, path: &Path) -> Result<ByHandleFileInformation, String> {
        let handle = file.as_raw_handle();
        let file_type = unsafe { GetFileType(handle) };
        if file_type != FILE_TYPE_DISK {
            return Err(format!(
                "layout path '{}' is not a regular local disk file",
                path.display()
            ));
        }
        let mut info = ByHandleFileInformation {
            file_attributes: 0,
            creation_time: FileTime {
                low_date_time: 0,
                high_date_time: 0,
            },
            last_access_time: FileTime {
                low_date_time: 0,
                high_date_time: 0,
            },
            last_write_time: FileTime {
                low_date_time: 0,
                high_date_time: 0,
            },
            volume_serial_number: 0,
            file_size_high: 0,
            file_size_low: 0,
            number_of_links: 0,
            file_index_high: 0,
            file_index_low: 0,
        };
        let ok = unsafe { GetFileInformationByHandle(handle, &mut info) };
        if ok == 0 {
            return Err(format!(
                "failed to inspect layout file handle '{}'",
                path.display()
            ));
        }
        Ok(info)
    }

    pub fn open_regular_read(path: &Path) -> Result<File, String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(path)
            .map_err(|e| format!("failed to open layout '{}': {e}", path.display()))?;
        let info = inspect_handle(&file, path)?;
        if (info.file_attributes & REJECT_ATTRIBUTES) != 0 {
            return Err(format!(
                "layout path '{}' is a non-regular, reparse, or offline file",
                path.display()
            ));
        }
        if info.number_of_links != 1 {
            return Err(format!(
                "refusing to read hard-linked layout alias '{}'",
                path.display()
            ));
        }
        Ok(file)
    }

    pub fn verify_regular_save_target(path: &Path) -> Result<(), String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(path)
            .map_err(|e| {
                format!(
                    "failed to inspect layout destination '{}': {e}",
                    path.display()
                )
            })?;
        let info = inspect_handle(&file, path)?;
        if (info.file_attributes & REJECT_ATTRIBUTES) != 0 {
            return Err(format!(
                "refusing to overwrite non-regular or reparse file '{}'",
                path.display()
            ));
        }
        if info.number_of_links != 1 {
            return Err(format!(
                "refusing to overwrite hard-linked file alias '{}'",
                path.display()
            ));
        }
        Ok(())
    }

    pub fn file_id(path: &Path) -> Option<(u32, u32, u32)> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(path)
            .ok()?;
        let info = inspect_handle(&file, path).ok()?;
        Some((
            info.volume_serial_number,
            info.file_index_high,
            info.file_index_low,
        ))
    }
}

#[cfg(unix)]
pub(crate) mod platform {
    use std::fs::{self, File, OpenOptions};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;

    pub fn open_regular_read(path: &Path) -> Result<File, String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)
            .map_err(|e| format!("failed to open layout '{}': {e}", path.display()))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("failed to stat layout '{}': {e}", path.display()))?;
        if !meta.file_type().is_file() {
            return Err(format!(
                "layout path '{}' is not a regular file",
                path.display()
            ));
        }
        if meta.nlink() != 1 {
            return Err(format!(
                "refusing to read hard-linked layout alias '{}'",
                path.display()
            ));
        }
        Ok(file)
    }

    pub fn verify_regular_save_target(path: &Path) -> Result<(), String> {
        let meta = fs::symlink_metadata(path).map_err(|e| {
            format!(
                "failed to stat layout destination '{}': {e}",
                path.display()
            )
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(format!(
                "layout destination '{}' is not a regular file",
                path.display()
            ));
        }
        if meta.nlink() != 1 {
            return Err(format!(
                "refusing to overwrite hard-linked file alias '{}'",
                path.display()
            ));
        }
        Ok(())
    }

    pub fn file_id(path: &Path) -> Option<(u64, u64)> {
        let meta = fs::symlink_metadata(path).ok()?;
        Some((meta.dev(), meta.ino()))
    }
}

#[cfg(not(any(windows, unix)))]
pub(crate) mod platform {
    use std::fs;
    use std::path::Path;

    pub fn open_regular_read(path: &Path) -> Result<File, String> {
        File::open(path).map_err(|e| format!("failed to open layout '{}': {e}", path.display()))
    }

    pub fn verify_regular_save_target(path: &Path) -> Result<(), String> {
        let meta = fs::symlink_metadata(path)
            .map_err(|e| format!("failed to inspect '{}': {e}", path.display()))?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(format!(
                "layout destination '{}' is not a regular file",
                path.display()
            ));
        }
        Ok(())
    }

    pub fn file_id(_path: &Path) -> Option<()> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_have_exact_lengths_and_order() {
        assert_eq!(INPUTS.len(), 48);
        assert_eq!(INPUTS[0], "a");
        assert_eq!(INPUTS[14], "right");
        assert_eq!(INPUTS[15], "r4");
        assert_eq!(INPUTS[20], "rpad-click");
        assert_eq!(INPUTS[21], "lpad-click");
        assert_eq!(INPUTS[22], "lt");
        assert_eq!(INPUTS[23], "rt");
        assert_eq!(INPUTS[24], "lt-soft");
        assert_eq!(INPUTS[25], "rt-soft");
        assert_eq!(INPUTS[32], "lpad-up");
        assert_eq!(INPUTS[40], "ls-up");
        assert_eq!(INPUTS[47], "rs-right");

        assert_eq!(OUTPUTS.len(), 139);
        assert_eq!(OUTPUTS[0], "");
        assert_eq!(OUTPUTS[1], "a");
        assert_eq!(OUTPUTS[15], "right");
        assert_eq!(OUTPUTS[16], "lt");
        assert_eq!(OUTPUTS[17], "rt");
    }

    #[test]
    fn default_layout_has_base_passthrough_triggers_and_off_directions() {
        let layout = Layout::default();
        assert_eq!(layout.names(), vec!["Base".to_string()]);
        assert_eq!(layout.shortcut(0), None);
        assert_eq!(layout.shortcut(1), None);

        // Standard buttons pass through 1:1.
        for idx in 0..=14 {
            assert_eq!(layout.binding(0, idx).output, (idx + 1) as u8);
            assert_eq!(layout.binding(0, idx).mode, Mode::Held);
        }

        // Full triggers default to 1:1 pass-through (legacy analog pass-through).
        assert_eq!(layout.binding(0, 22).output, 16); // lt -> lt
        assert_eq!(layout.binding(0, 23).output, 17); // rt -> rt
        assert_eq!(layout.binding(0, 24).output, 0); // lt-soft -> off
        assert_eq!(layout.binding(0, 25).output, 0); // rt-soft -> off

        // Extra physical buttons, touch sensors, and all 16 directional inputs default to off.
        for idx in (15..=21).chain(26..=47) {
            assert_eq!(
                layout.binding(0, idx).output,
                0,
                "expected '{}' to default to off",
                INPUTS[idx]
            );
        }

        // Verify engine never fires inactive directional keys on default layout.
        let mut eng = layout.engine();
        let all_dirs: u64 = (32..48).fold(0u64, |acc, i| acc | (1u64 << i));
        assert_eq!(eng.update(all_dirs, 0), 0);
    }

    #[test]
    fn layers_inherit_base_override_and_reset() {
        let mut layout = Layout::default();
        let hold_layer = layout.add_layer("Shift", 15, false, 0).unwrap();
        assert_eq!(hold_layer, 1);
        let toggle_layer = layout.add_layer("Aim", 16, true, 250).unwrap();
        assert_eq!(toggle_layer, 2);

        assert_eq!(
            layout.names(),
            vec!["Base".to_string(), "Shift".to_string(), "Aim".to_string()]
        );
        assert_eq!(layout.shortcut(1), Some((15, false, 0)));
        assert_eq!(layout.shortcut(2), Some((16, true, 250)));

        // Inherits Base initially.
        assert_eq!(layout.binding(1, 0).output, 1);

        // Changing Base propagates to inheriting layers.
        let b_custom = Binding {
            output: 2,
            also: 5,
            mode: Mode::Rapid,
            rate: 12,
            delay_ms: 0,
        };
        layout.set_binding(0, 0, b_custom);
        assert!(binding_eq(layout.binding(1, 0), b_custom));

        // Overriding in layer decouples from Base.
        let layer_override = Binding {
            output: 3,
            also: 0,
            mode: Mode::Toggle,
            rate: 0,
            delay_ms: 0,
        };
        layout.set_binding(1, 0, layer_override);
        assert!(binding_eq(layout.binding(1, 0), layer_override));
        assert!(binding_eq(layout.binding(0, 0), b_custom));

        // Resetting layer restores inheritance from Base.
        layout.reset(1, 0);
        assert!(binding_eq(layout.binding(1, 0), b_custom));

        // Resetting Base restores fresh default.
        layout.reset(0, 0);
        assert_eq!(layout.binding(0, 0).output, 1);
        assert_eq!(layout.binding(1, 0).output, 1);

        // Removing Base is a no-op; removing layer 1 shifts layer 2 down.
        layout.remove_layer(0);
        assert_eq!(layout.names().len(), 3);
        layout.remove_layer(1);
        assert_eq!(layout.names(), vec!["Base".to_string(), "Aim".to_string()]);
        assert_eq!(layout.shortcut(1), Some((16, true, 250)));
    }

    #[test]
    fn instant_switch_forbids_gameplay_bindings_but_delayed_allows_tap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("switch-test.json");

        let mut layout = Layout::default();
        // 'a' (index 0) starts as 1:1 passthrough. Making it an instant switch clears it.
        let l1 = layout.add_layer("InstantA", 0, false, 0).unwrap();
        assert_eq!(layout.binding(0, 0).output, 0);
        assert_eq!(layout.binding(l1, 0).output, 0);

        // Attempts to assign or reset gameplay bindings on an instant switch are ignored.
        layout.set_binding(
            0,
            0,
            Binding {
                output: 2,
                also: 0,
                mode: Mode::Held,
                rate: 0,
                delay_ms: 0,
            },
        );
        layout.set_binding(
            l1,
            0,
            Binding {
                output: 3,
                also: 0,
                mode: Mode::Held,
                rate: 0,
                delay_ms: 0,
            },
        );
        layout.reset(0, 0);
        assert_eq!(layout.binding(0, 0).output, 0);
        assert_eq!(layout.binding(l1, 0).output, 0);

        // Delayed switch on 'b' (index 1, 250ms) preserves its gameplay binding for short taps.
        let l2 = layout.add_layer("DelayedB", 1, true, 250).unwrap();
        assert_eq!(layout.binding(0, 1).output, 2);
        layout.set_binding(
            0,
            1,
            Binding {
                output: 4,
                also: 0,
                mode: Mode::Held,
                rate: 0,
                delay_ms: 0,
            },
        );
        assert_eq!(layout.binding(0, 1).output, 4);
        assert_eq!(layout.binding(l2, 1).output, 4);

        // Verify with real engine: pressing instant switch 'a' activates layer 1 with zero gameplay output.
        let mut eng = layout.engine();
        assert_eq!(eng.update(1u64 << 0, 0), 0);
        assert_eq!(eng.active_layer(), 1);
        assert_eq!(eng.update(0, 50), 0);
        assert_eq!(eng.active_layer(), 0);

        // Verify delayed switch 'b': short tap (<250ms) sends remapped output 'y' (bit 4).
        assert_eq!(eng.update(1u64 << 1, 100), 0);
        assert_eq!(eng.update(0, 200), 1u64 << 4);
        assert_eq!(eng.active_layer(), 0);

        // Exported JSON has explicit empty binding on 'a' (suppressing default 'a') and no gameplay binding on instant switch.
        layout.save(&path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(val["Profile"]["bindings"]["a"]["output"], "");
        assert_eq!(val["Profile"]["bindings"]["b"]["output"], "y");

        let loaded = Layout::load(&path).unwrap();
        assert_eq!(loaded, layout);

        // Directional inputs cannot be used as layer shortcuts.
        assert!(layout.add_layer("BadDir", 32, false, 0).is_err());
        // Duplicate shortcut cannot be added.
        assert!(layout.add_layer("DupA", 0, true, 250).is_err());
        // Hold delay > 3000ms rejected.
        assert!(layout.add_layer("TooSlow", 17, false, 3500).is_err());
    }

    #[test]
    fn roundtrip_save_and_load_exact_windows_wire_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("portable-profile.json");

        let mut layout = Layout::default();
        // Unbind base 'a'
        layout.set_binding(0, 0, Binding::default());

        // Test all 10 modes on extra inputs (15..=21, 24..=26)
        let mode_specs = [
            (15, Mode::Held, 1, 16, 0, 0),
            (16, Mode::Toggle, 2, 0, 0, 0),
            (17, Mode::Rapid, 3, 16, 12, 0),
            (18, Mode::RapidToggle, 4, 0, 18, 0),
            (19, Mode::Tap, 5, 16, 0, 180),
            (20, Mode::Long, 6, 0, 0, 400),
            (21, Mode::Double, 7, 16, 0, 120),
            (24, Mode::Press, 8, 0, 0, 0),
            (25, Mode::Release, 9, 16, 0, 0),
            (26, Mode::PressRelease, 10, 0, 0, 0),
        ];
        for (src, mode, output, also, rate, delay_ms) in mode_specs {
            layout.set_binding(
                0,
                src,
                Binding {
                    output,
                    also,
                    mode,
                    rate,
                    delay_ms,
                },
            );
        }

        let l1 = layout.add_layer("Turbo", 15, true, 120).unwrap();
        layout.set_binding(
            l1,
            1,
            Binding {
                output: 4,
                also: 6,
                mode: Mode::PressRelease,
                rate: 0,
                delay_ms: 0,
            },
        );
        // Explicit off override on layer.
        layout.set_binding(l1, 2, Binding::default());

        layout.save(&path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains('\r'));

        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(val["format"], "padrelay-layout-1");
        assert_eq!(val["Title"], "portable-profile");
        assert!(val.get("base").is_none());
        assert!(val.get("layers").is_none());
        assert_eq!(val["Profile"]["bindings"]["a"]["output"], "");
        assert_eq!(val["Profile"]["bindings"]["a"]["mode"], "held");
        assert_eq!(val["Profile"]["bindings"]["r5"]["mode"], "rapid-held");
        assert_eq!(val["Profile"]["bindings"]["r5"]["rate"], 12);
        assert_eq!(val["Profile"]["bindings"]["l5"]["mode"], "rapid-toggle");
        assert_eq!(val["Profile"]["bindings"]["l5"]["rate"], 18);
        assert_eq!(val["Profile"]["bindings"]["quick"]["mode"], "tap");
        assert_eq!(val["Profile"]["bindings"]["quick"]["delayMs"], 180);
        assert_eq!(val["Profile"]["bindings"]["rpad-click"]["delayMs"], 400);
        assert_eq!(val["Profile"]["bindings"]["lpad-click"]["delayMs"], 120);
        assert_eq!(val["Profile"]["sets"][0]["name"], "Turbo");
        assert_eq!(val["Profile"]["sets"][0]["hold"], "r4");
        assert_eq!(val["Profile"]["sets"][0]["toggle"], true);
        assert_eq!(val["Profile"]["sets"][0]["holdMs"], 120);

        let loaded = Layout::load(&path).unwrap();
        assert_eq!(loaded, layout);

        let _engine = loaded.engine();
    }

    #[test]
    fn trigger_passthrough_digital_remap_and_layer_transitions_roundtrip() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Default layout exports cleanly with empty Profile (1:1 analog trigger pass-through).
        let def_path = dir.path().join("default.json");
        let def = Layout::default();
        def.save(&def_path).unwrap();
        let val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&def_path).unwrap()).unwrap();
        assert_eq!(val["Profile"], serde_json::json!({}));
        assert_eq!(Layout::load(&def_path).unwrap(), def);

        // 2. Unbinding LT and digitally remapping RT emits trigger axes target="off" and roundtrips.
        let mut custom = Layout::default();
        custom.set_binding(0, 22, Binding::default()); // lt -> off
        custom.set_binding(
            0,
            23,
            Binding {
                output: 17,
                also: 0,
                mode: Mode::Rapid,
                rate: 15,
                delay_ms: 0,
            },
        ); // rt -> rapid rt
        let l1 = custom.add_layer("RestoreLT", 15, false, 0).unwrap();
        custom.set_binding(l1, 22, default_binding(22)); // restore 1:1 LT pass-through in layer 1
        custom.set_binding(l1, 23, Binding::default()); // turn off RT in layer 1

        let custom_path = dir.path().join("triggers.json");
        custom.save(&custom_path).unwrap();
        let cval: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&custom_path).unwrap()).unwrap();
        assert_eq!(cval["Profile"]["axes"]["left-trigger"]["target"], "off");
        assert_eq!(cval["Profile"]["axes"]["left-trigger"]["threshold"], 70);
        assert_eq!(cval["Profile"]["axes"]["right-trigger"]["target"], "off");
        assert_eq!(cval["Profile"]["bindings"]["rt"]["mode"], "rapid-held");
        assert_eq!(
            cval["Profile"]["sets"][0]["axes"]["left-trigger"]["target"],
            "left-trigger"
        );
        assert_eq!(cval["Profile"]["sets"][0]["bindings"]["rt"]["output"], "");

        let loaded = Layout::load(&custom_path).unwrap();
        assert_eq!(loaded, custom);
    }

    #[test]
    fn directional_bindings_roundtrip_without_activating_unbound_directions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("directions.json");

        let mut layout = Layout::default();
        // Bind only lpad-up -> x on Base; lpad-down/left/right must stay Off.
        layout.set_binding(
            0,
            32,
            Binding {
                output: 3,
                also: 0,
                mode: Mode::Held,
                rate: 0,
                delay_ms: 0,
            },
        );
        // Bind only rpad-right -> y in Layer 1.
        let l1 = layout.add_layer("PadLayer", 16, false, 0).unwrap();
        layout.set_binding(
            l1,
            39,
            Binding {
                output: 4,
                also: 0,
                mode: Mode::Held,
                rate: 0,
                delay_ms: 0,
            },
        );

        layout.save(&path).unwrap();
        let val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(val["Profile"]["axes"]["left-pad"]["target"], "d-pad");
        assert_eq!(val["Profile"]["axes"]["left-pad"]["deadzone"], 18);
        assert_eq!(val["Profile"]["bindings"]["lpad-up"]["output"], "x");
        assert_eq!(val["Profile"]["bindings"]["lpad-down"]["output"], "");
        assert_eq!(val["Profile"]["bindings"]["lpad-left"]["output"], "");
        assert_eq!(val["Profile"]["bindings"]["lpad-right"]["output"], "");
        assert_eq!(
            val["Profile"]["sets"][0]["axes"]["right-pad"]["target"],
            "d-pad"
        );
        assert_eq!(
            val["Profile"]["sets"][0]["bindings"]["rpad-right"]["output"],
            "y"
        );
        assert_eq!(
            val["Profile"]["sets"][0]["bindings"]["rpad-up"]["output"],
            ""
        );

        let loaded = Layout::load(&path).unwrap();
        assert_eq!(loaded, layout);

        // Verify engine only sends lpad-up on Base, never lpad-down/left/right or rpad-*.
        let mut eng = loaded.engine();
        assert_eq!(eng.update(1u64 << 32, 0), 1u64 << 3);
        assert_eq!(
            eng.update(
                (1u64 << 33) | (1u64 << 34) | (1u64 << 35) | (1u64 << 39),
                10
            ),
            0
        );
        // Hold PadLayer (l4, bit 16) + rpad-right (bit 39) -> sends y (bit 4).
        assert_eq!(eng.update((1u64 << 16) | (1u64 << 39), 20), 1u64 << 4);
        assert_eq!(eng.update((1u64 << 16) | (1u64 << 36), 30), 0);
    }

    #[test]
    fn tolerates_empty_and_default_windows_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows-default.json");
        let raw = r#"{
            "format": "padrelay-layout-1",
            "Title": "Windows Export",
            "Notes": null,
            "SteamVDF": "",
            "sounds": {},
            "Profile": {
                "title": "",
                "executable": "",
                "aliases": [],
                "gameRumbleReduction": 0,
                "axes": {
                    "left-stick": {"target": "left-stick", "deadzone": 0, "sensitivity": 100, "curve": "linear"},
                    "right-stick": {"target": "right-stick", "deadzone": 0, "sensitivity": 100, "curve": "linear"},
                    "left-trigger": {"target": "left-trigger", "deadzone": 0, "sensitivity": 100, "curve": "linear", "threshold": 70},
                    "right-trigger": {"target": "right-trigger", "deadzone": 0, "sensitivity": 100, "curve": "linear", "threshold": 70},
                    "left-pad": {"target": "off", "deadzone": 18, "sensitivity": 100, "curve": "linear"},
                    "right-pad": {"target": "off", "deadzone": 18, "sensitivity": 100, "curve": "linear"},
                    "gyro": {"target": "off", "deadzone": 4, "sensitivity": 100, "curve": "linear"}
                },
                "bindings": {
                    "l4": {"output": "a", "mode": "held", "rate": 10}
                },
                "sets": [
                    {
                        "name": "Driving",
                        "hold": "guide",
                        "second": "",
                        "onSound": "",
                        "offSound": "",
                        "vibration": 0,
                        "pulseMs": 0,
                        "notice": 0,
                        "toggle": false,
                        "holdMs": 0,
                        "bindings": {
                            "b": {"output": "rt", "mode": "held"}
                        },
                        "axes": {}
                    }
                ]
            }
        }"#;
        fs::write(&path, raw).unwrap();
        let loaded = Layout::load(&path).unwrap();
        assert_eq!(loaded.binding(0, 16).output, 1); // l4 -> a
        assert_eq!(loaded.binding(0, 22).output, 16); // lt -> lt passthrough
        assert_eq!(loaded.binding(0, 23).output, 17); // rt -> rt passthrough
        assert_eq!(loaded.binding(0, 10).output, 0); // guide is instant switch -> no gameplay binding
        assert_eq!(loaded.binding(1, 1).output, 17); // Driving: b -> rt
        assert_eq!(loaded.binding(0, 32).output, 0); // inactive lpad-up stays off
    }

    #[test]
    fn windows_active_dpad_defaults_and_instant_switch_cleanup_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dpad-and-instant.json");
        let raw = r#"{
            "format": "padrelay-layout-1",
            "Title": "DPad Defaults",
            "Profile": {
                "axes": {
                    "left-pad": {"target": "d-pad", "deadzone": 18, "sensitivity": 100, "curve": "linear"},
                    "left-stick": {"target": "d-pad", "deadzone": 0, "sensitivity": 100, "curve": "linear"}
                },
                "bindings": {
                    "r4": {"output": "x", "mode": "held"},
                    "ls-up": {"output": "a", "mode": "held"}
                },
                "sets": [
                    {
                        "name": "InstantR4",
                        "hold": "r4",
                        "bindings": {
                            "r4": {"output": "y", "mode": "held"}
                        }
                    }
                ]
            }
        }"#;
        fs::write(&path, raw).unwrap();
        let loaded = Layout::load(&path).unwrap();

        // Active left-pad d-pad populates Windows default D-pad directions.
        assert_eq!(loaded.binding(0, 32).output, 12); // lpad-up -> up
        assert_eq!(loaded.binding(0, 33).output, 13); // lpad-down -> down
        assert_eq!(loaded.binding(0, 34).output, 14); // lpad-left -> left
        assert_eq!(loaded.binding(0, 35).output, 15); // lpad-right -> right
        // Inactive right-pad directions remain Off.
        assert_eq!(loaded.binding(0, 36).output, 0);
        // Active left-stick d-pad keeps explicit ls-up -> a and leaves omitted ls-down/left/right Off.
        assert_eq!(loaded.binding(0, 40).output, 1); // ls-up -> a
        assert_eq!(loaded.binding(0, 41).output, 0); // ls-down -> off
        assert_eq!(loaded.binding(0, 42).output, 0); // ls-left -> off
        assert_eq!(loaded.binding(0, 43).output, 0); // ls-right -> off
        // Instant switch r4 has no gameplay binding on Base or set 1.
        assert_eq!(loaded.binding(0, 15).output, 0);
        assert_eq!(loaded.binding(1, 15).output, 0);
    }

    #[test]
    fn protects_live_db_filenames_aliases_and_nonregular_files() {
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout::default();

        // Direct protected live DB filenames (including case variations) and invalid names.
        for bad in [
            "standalone-profiles.json",
            "STANDALONE-PROFILES.JSON",
            "padrelay.json",
            "PadRelay.json",
            "games.json",
            "Games.JSON",
            "settings.json",
            "SETTINGS.json",
            "live.db",
            "state.sqlite",
            "profile.vdf",
            ".json",
            "CON.json",
            "CON .json",
            "nul.json",
            "bad:name.json",
            "bad?name.json",
            "trailing.json ",
            "trailing.json.",
        ] {
            let p = dir.path().join(bad);
            assert!(layout.save(&p).is_err(), "expected save error for {bad}");
            assert!(Layout::load(&p).is_err(), "expected load error for {bad}");
        }

        // Directory disguised with .json extension.
        let dir_json = dir.path().join("folder.json");
        fs::create_dir(&dir_json).unwrap();
        assert!(layout.save(&dir_json).is_err());
        assert!(Layout::load(&dir_json).is_err());

        // Hard-link alias pointing to a live DB file.
        let live_db = dir.path().join("standalone-profiles.json");
        fs::write(&live_db, br#"{"default":{}}"#).unwrap();
        let hard_alias = dir.path().join("alias-live.json");
        if fs::hard_link(&live_db, &hard_alias).is_ok() {
            assert!(layout.save(&hard_alias).is_err());
            assert!(Layout::load(&hard_alias).is_err());
            assert_eq!(fs::read_to_string(&live_db).unwrap(), r#"{"default":{}}"#);
        }

        // Symlink alias and FIFO non-regular file (Unix).
        #[cfg(unix)]
        {
            let sym_alias = dir.path().join("sym-live.json");
            std::os::unix::fs::symlink(&live_db, &sym_alias).unwrap();
            assert!(layout.save(&sym_alias).is_err());
            assert!(Layout::load(&sym_alias).is_err());

            let fifo = dir.path().join("pipe.json");
            let c_fifo = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
            let rc = unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) };
            assert_eq!(rc, 0);
            assert!(layout.save(&fifo).is_err());
            assert!(Layout::load(&fifo).is_err());
        }
        #[cfg(windows)]
        {
            let sym_alias = dir.path().join("sym-live.json");
            if std::os::windows::fs::symlink_file(&live_db, &sym_alias).is_ok() {
                assert!(layout.save(&sym_alias).is_err());
                assert!(Layout::load(&sym_alias).is_err());
            }
        }
    }

    #[test]
    fn rejects_unsupported_nonempty_data_and_adversarial_json() {
        let dir = tempfile::tempdir().unwrap();

        let bad_cases = [
            // Missing or wrong format / missing Profile / null Profile
            ("empty-obj.json", r#"{}"#),
            ("live-db-shape.json", r#"{"default":{}}"#),
            ("missing-profile.json", r#"{"format":"padrelay-layout-1"}"#),
            (
                "null-profile.json",
                r#"{"format":"padrelay-layout-1","Profile":null}"#,
            ),
            (
                "bad-format.json",
                r#"{"format":"padrelay-layout-2","Profile":{}}"#,
            ),
            // Legacy incompatible base/layers schema must be rejected
            (
                "legacy-schema.json",
                r#"{"format":"padrelay-layout-1","base":{},"layers":[]}"#,
            ),
            // Unknown fields & unsafe titles
            (
                "unknown-top.json",
                r#"{"format":"padrelay-layout-1","Profile":{},"extra":1}"#,
            ),
            (
                "bad-title-nl.json",
                r#"{"format":"padrelay-layout-1","Title":"Spoof\nLine","Profile":{}}"#,
            ),
            (
                "bad-title-bidi.json",
                "{\"format\":\"padrelay-layout-1\",\"Title\":\"\u{202e}Spoof\",\"Profile\":{}}",
            ),
            // Unsupported non-empty attachments & notes
            (
                "nonempty-notes.json",
                r#"{"format":"padrelay-layout-1","Notes":["Check me"],"Profile":{}}"#,
            ),
            (
                "nonempty-vdf.json",
                r#"{"format":"padrelay-layout-1","SteamVDF":"U3ludGhldGlj","Profile":{}}"#,
            ),
            (
                "nonempty-sounds.json",
                r#"{"format":"padrelay-layout-1","sounds":{"abc":"UklGRg=="},"Profile":{}}"#,
            ),
            // Private non-portable profile fields & rumble reduction
            (
                "prof-exe.json",
                r#"{"format":"padrelay-layout-1","Profile":{"executable":"C:\\game.exe"}}"#,
            ),
            (
                "prof-aliases.json",
                r#"{"format":"padrelay-layout-1","Profile":{"aliases":["C:\\alt.exe"]}}"#,
            ),
            (
                "prof-title.json",
                r#"{"format":"padrelay-layout-1","Profile":{"title":"Private"}}"#,
            ),
            (
                "rumble.json",
                r#"{"format":"padrelay-layout-1","Profile":{"gameRumbleReduction":25}}"#,
            ),
            (
                "rumble-bool.json",
                r#"{"format":"padrelay-layout-1","Profile":{"gameRumbleReduction":true}}"#,
            ),
            // Unsupported desktop actions & invalid bindings
            (
                "invalid-mouse-out.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"a":{"output":"mouse-left-other","mode":"held"}}}}"#,
            ),
            (
                "key-out.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"a":{"output":"key-256","mode":"held"}}}}"#,
            ),
            (
                "open-editor.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"quick":{"output":"open-editor","mode":"toggle"}}}}"#,
            ),
            (
                "bad-mode-rapid.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"a":{"output":"x","mode":"rapid","rate":10}}}}"#,
            ),
            (
                "rapid-no-rate.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"a":{"output":"x","mode":"rapid-held"}}}}"#,
            ),
            (
                "rapid-zero-rate.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"a":{"output":"x","mode":"rapid-held","rate":0}}}}"#,
            ),
            (
                "dup-also.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"a":{"output":"x","also":"x","mode":"held"}}}}"#,
            ),
            (
                "bad-delay.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"a":{"output":"x","mode":"long","delayMs":10}}}}"#,
            ),
            // Unsupported non-default axes
            (
                "stick-dz.json",
                r#"{"format":"padrelay-layout-1","Profile":{"axes":{"left-stick":{"target":"left-stick","deadzone":15,"sensitivity":100,"curve":"linear"}}}}"#,
            ),
            (
                "pad-mouse.json",
                r#"{"format":"padrelay-layout-1","Profile":{"axes":{"right-pad":{"target":"mouse","deadzone":18,"sensitivity":100,"curve":"linear"}}}}"#,
            ),
            (
                "pad-click-dpad.json",
                r#"{"format":"padrelay-layout-1","Profile":{"axes":{"left-pad":{"target":"click-d-pad","deadzone":18,"sensitivity":100,"curve":"linear"}}}}"#,
            ),
            (
                "trig-soft.json",
                r#"{"format":"padrelay-layout-1","Profile":{"axes":{"left-trigger":{"target":"left-trigger","deadzone":0,"sensitivity":100,"curve":"linear","threshold":70,"soft":20}}}}"#,
            ),
            (
                "trig-bad-soft.json",
                r#"{"format":"padrelay-layout-1","Profile":{"axes":{"left-trigger":{"target":"left-trigger","deadzone":0,"sensitivity":100,"curve":"linear","threshold":50,"soft":50}}}}"#,
            ),
            (
                "gyro-on.json",
                r#"{"format":"padrelay-layout-1","Profile":{"axes":{"gyro":{"target":"mouse","deadzone":4,"sensitivity":100,"curve":"linear"}}}}"#,
            ),
            // Dormant binding on inactive directional key
            (
                "dormant-dir.json",
                r#"{"format":"padrelay-layout-1","Profile":{"bindings":{"lpad-up":{"output":"x","mode":"held"}}}}"#,
            ),
            // Unsupported set features (chord, feedback, reserved name, directional trigger)
            (
                "set-chord.json",
                r#"{"format":"padrelay-layout-1","Profile":{"sets":[{"name":"Aim","hold":"l5","second":"l5"}]}}"#,
            ),
            (
                "set-sound.json",
                r#"{"format":"padrelay-layout-1","Profile":{"sets":[{"name":"Aim","hold":"l5","onSound":"chime"}]}}"#,
            ),
            (
                "set-vib.json",
                r#"{"format":"padrelay-layout-1","Profile":{"sets":[{"name":"Aim","hold":"l5","vibration":2}]}}"#,
            ),
            (
                "set-notice.json",
                r#"{"format":"padrelay-layout-1","Profile":{"sets":[{"name":"Aim","hold":"l5","notice":1}]}}"#,
            ),
            (
                "set-base.json",
                r#"{"format":"padrelay-layout-1","Profile":{"sets":[{"name":"Base","hold":"l5"}]}}"#,
            ),
            (
                "set-bad-nl.json",
                r#"{"format":"padrelay-layout-1","Profile":{"sets":[{"name":"Bad\nSet","hold":"l5"}]}}"#,
            ),
            (
                "set-dir-hold.json",
                r#"{"format":"padrelay-layout-1","Profile":{"sets":[{"name":"Dir","hold":"lpad-up"}]}}"#,
            ),
        ];

        for (name, content) in bad_cases {
            let p = dir.path().join(name);
            fs::write(&p, content).unwrap();
            assert!(
                Layout::load(&p).is_err(),
                "expected rejection for {name}: {content}"
            );
        }

        // Oversized file
        let p_big = dir.path().join("big.json");
        fs::write(&p_big, vec![b' '; (MAX_FILE_BYTES as usize) + 16]).unwrap();
        assert!(Layout::load(&p_big).is_err());

        // Complexity DoS JSON (many empty objects)
        let p_complex = dir.path().join("complex.json");
        let mut complex = String::from("[");
        for _ in 0..15_000 {
            complex.push_str("{},");
        }
        complex.push_str("null]");
        fs::write(&p_complex, complex).unwrap();
        assert!(Layout::load(&p_complex).is_err());
    }
}
