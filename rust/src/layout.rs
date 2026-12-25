mod local;
mod wire;
use crate::axis::{self, Axis, Target};
use crate::feedback::{self, Cue};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
pub use wire::Exchange;

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::actions::{self, EDITOR};
use crate::engine::{Binding, Engine, Layer, Mode};

pub const FORMAT: &str = "padrelay-layout-1";
pub const EXTENDED_FORMAT: &str = "padrelay-layout-2";

const MAX_FILE_BYTES: u64 = feedback::MAX_LAYOUT_BYTES as u64;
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

const PROTECTED_LIVE_FILENAMES: [&str; 9] = [
    crate::profiles::DISPLAY_FILE,
    crate::sounds::SETTINGS_FILE,
    crate::profiles::Store::LOCATOR_FILE,
    "padrelay-next-updates.json",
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct LayerSpec {
    name: String,
    source: usize,
    second: Option<usize>,
    toggle: bool,
    hold_ms: u16,
    overrides: [Option<Binding>; INPUTS.len()],
    apps: Apps,
    axes: [Option<Axis>; axis::N],
    cue: Cue,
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

/// Only the private library stores a local target. Never store shortcut arguments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppTarget {
    pub(crate) source: PathBuf,
    pub(crate) fingerprint: [u8; 32],
}

impl AppTarget {
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }
    pub fn label(&self) -> String {
        self.source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .take(48)
            .collect()
    }
}

type Apps = BTreeMap<usize, AppTarget>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    apps: Apps,
    reduction: u8,
    axes: [Axis; axis::N],
    base: [Binding; INPUTS.len()],
    layers: Vec<LayerSpec>,
}

impl Default for Layout {
    fn default() -> Self {
        let mut base = [Binding::default(); INPUTS.len()];
        for (idx, slot) in base.iter_mut().enumerate() {
            *slot = default_digital(idx);
        }
        Self {
            base,
            apps: Apps::new(),
            reduction: 0,
            axes: std::array::from_fn(Axis::stock),
            layers: Vec::new(),
        }
    }
}

impl Layout {
    pub fn load(path: &Path) -> Result<Self, String> {
        Ok(Self::open_exchange(path)?.without_audio())
    }
    pub fn open_exchange(path: &Path) -> Result<Exchange, String> {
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

        Self::decode_exchange(&buf)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, String> {
        Ok(Self::decode_exchange(buf)?.without_audio())
    }
    pub fn decode_exchange(buf: &[u8]) -> Result<Exchange, String> {
        if buf.len() as u64 > MAX_FILE_BYTES {
            return Err("Layout is too large.".into());
        }
        check_json_complexity(buf)?;
        let text =
            std::str::from_utf8(buf).map_err(|e| format!("layout file is not valid UTF-8: {e}"))?;
        let parsed: LayoutFile = serde_json::from_str(text)
            .map_err(|e| format!("unsupported or invalid layout JSON: {e}"))?;

        Exchange::from_file(parsed)
    }

    /// The same portable encoding is used for GUI exports, terminal output
    /// and reviewed edits to a supplied layout file.
    pub fn portable_json(
        &self,
        title: String,
        sounds: BTreeMap<String, Vec<u8>>,
    ) -> Result<String, String> {
        let file_repr = self.to_file(title, sounds)?;
        let mut json = serde_json::to_string_pretty(&file_repr)
            .map_err(|e| format!("failed to serialize layout: {e}"))?;
        json.push('\n');

        if json.len() as u64 > MAX_FILE_BYTES {
            return Err(format!(
                "serialized layout exceeds maximum size of {} bytes",
                MAX_FILE_BYTES
            ));
        }

        Ok(json)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.save_with_sounds(path, BTreeMap::new())
    }
    pub fn save_with_sounds(
        &self,
        path: &Path,
        sounds: BTreeMap<String, Vec<u8>>,
    ) -> Result<(), String> {
        validate_portable_path(path)?;
        check_protected_path_for_write(path)?;

        let json = self.portable_json(title_from_path(path), sounds)?;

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

        // Preserve the short tap if a delayed pair can take priority.
        for layer in &self.layers {
            if layer.instant() && self.reserves_button(layer.source) {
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

    pub fn cue(&self, layer: usize) -> Option<&Cue> {
        self.layers.get(layer.checked_sub(1)?).map(|l| &l.cue)
    }
    pub fn set_cue(&mut self, layer: usize, cue: Cue) -> Result<(), String> {
        if !cue.valid() {
            return Err("Invalid action set feedback.".into());
        }
        let spec = layer
            .checked_sub(1)
            .and_then(|i| self.layers.get_mut(i))
            .ok_or("Select a set to edit.")?;
        spec.cue = cue;
        Ok(())
    }
    pub fn cues(&self) -> Vec<Cue> {
        self.layers.iter().map(|l| l.cue.clone()).collect()
    }
    pub fn reduction(&self) -> u8 {
        self.reduction
    }
    pub fn set_reduction(&mut self, value: u8) -> Result<(), String> {
        if !feedback::valid_reduction(value) {
            return Err("Choose a game vibration strength from 0% to 100%.".into());
        }
        self.reduction = value;
        Ok(())
    }
    pub fn layer_count(&self) -> usize {
        self.layers.len() + 1
    }
    pub fn axes(&self, layer: usize) -> [Axis; axis::N] {
        if let Some(set) = layer.checked_sub(1).and_then(|n| self.layers.get(n)) {
            std::array::from_fn(|i| set.axes[i].unwrap_or(self.axes[i]))
        } else {
            self.axes
        }
    }
    pub fn axis(&self, layer: usize, index: usize) -> Axis {
        layer
            .checked_sub(1)
            .and_then(|n| self.layers.get(n))
            .and_then(|l| l.axes.get(index).copied().flatten())
            .or_else(|| self.axes.get(index).copied())
            .unwrap_or_else(|| Axis::stock(index))
    }
    pub fn set_axis(&mut self, layer: usize, index: usize, axis: Axis) -> Result<(), String> {
        let axis = axis.checked(index)?;
        if layer == 0 {
            self.axes[index] = axis;
        } else {
            let spec = self
                .layers
                .get_mut(layer - 1)
                .ok_or("Select a set to edit.")?;
            spec.axes[index] = Some(axis);
        }
        Ok(())
    }
    /// A new D-pad starts with all four directions assigned. Returning to
    /// an existing one keeps its custom directions.
    pub fn change_axis(&mut self, layer: usize, index: usize, a: Axis) -> Result<(), String> {
        let prev = self.axis(layer, index);
        self.set_axis(layer, index, a)?;
        if !prev.target.directional()
            && a.target.directional()
            && let Some(first) = axis::directions(index)
            && (first..first + 4).all(|id| self.digital(layer, id).output == 0)
        {
            for i in 0..4 {
                self.set_digital(
                    layer,
                    first + i,
                    Binding {
                        output: 12 + i as u8,
                        ..Default::default()
                    },
                );
            }
        }
        Ok(())
    }

    /// Explicit assignments start digital trigger actions without also
    /// sending stock analog travel. An explicit analog mix is preserved.
    pub fn assign_action(&mut self, layer: usize, source: usize, b: Binding) -> bool {
        if source >= INPUTS.len() || layer >= self.layer_count() || self.reserves_button(source) {
            return false;
        }
        let mut disabled = false;
        if (22..26).contains(&source) && b.output != 0 {
            let side = source % 2;
            let a = self.axis(layer, 2 + side);
            if a.target == Axis::stock(2 + side).target
                && self.digital(layer, 22 + side).output == 0
                && self.digital(layer, 24 + side).output == 0
            {
                let _ = self.set_axis(
                    layer,
                    2 + side,
                    Axis {
                        target: Target::Off,
                        ..a
                    },
                );
                disabled = true;
            }
        }
        self.set_digital(layer, source, b);
        disabled
    }

    pub fn reset_axis(&mut self, layer: usize, index: usize) {
        if index >= axis::N {
            return;
        }
        if layer == 0 {
            self.axes[index] = Axis::stock(index);
        } else if let Some(spec) = self.layers.get_mut(layer - 1) {
            spec.axes[index] = None;
        }
    }

    /// Present stock continuous travel as LT/RT to callers displaying a single
    /// binding per control. The stage editor and the engine use digital() instead.
    pub fn binding(&self, layer: usize, source: usize) -> Binding {
        let actual = self.digital(layer, source);
        if is_trigger_full(source)
            && actual.output == 0
            && !self.reserves_button(source)
            && layer < self.layer_count()
            && self.axis(layer, source - 20).target == Axis::stock(source - 20).target
        {
            default_binding(source)
        } else {
            actual
        }
    }

    pub fn digital(&self, layer: usize, source: usize) -> Binding {
        if source >= INPUTS.len() || self.reserves_button(source) {
            return Binding::default();
        }
        if layer == 0 {
            return self.base[source];
        }
        self.layers
            .get(layer - 1)
            .map_or_else(Binding::default, |l| {
                l.overrides[source].unwrap_or(self.base[source])
            })
    }

    pub fn app(&self, layer: usize, source: usize) -> Option<&AppTarget> {
        if self.digital(layer, source).output != actions::OPEN_APP {
            return None;
        }
        if layer > 0 && self.layers[layer - 1].overrides[source].is_some() {
            self.layers[layer - 1].apps.get(&source)
        } else {
            self.apps.get(&source)
        }
    }

    pub fn has_apps(&self) -> bool {
        !self.apps.is_empty() || self.layers.iter().any(|l| !l.apps.is_empty())
    }

    pub fn assign_app(&mut self, layer: usize, source: usize, app: AppTarget) {
        if source >= INPUTS.len() || layer >= self.layer_count() || self.reserves_button(source) {
            return;
        }
        self.assign_action(
            layer,
            source,
            Binding {
                output: actions::OPEN_APP,
                ..Default::default()
            },
        );
        let apps = if layer == 0 {
            &mut self.apps
        } else {
            &mut self.layers[layer - 1].apps
        };
        apps.insert(source, app);
    }

    pub fn set_digital(&mut self, layer: usize, source: usize, binding: Binding) {
        if source >= INPUTS.len() || self.reserves_button(source) {
            return;
        }
        let binding = sanitize_binding(binding);
        if layer == 0 {
            self.apps.remove(&source);
            self.base[source] = binding;
        } else if let Some(spec) = self.layers.get_mut(layer - 1) {
            spec.apps.remove(&source);
            spec.overrides[source] = Some(binding);
        }
    }

    /// Simple remaps replace the axis function. Advanced edits can opt in to
    /// separate analog travel and stage actions with set_axis and set_digital.
    pub fn set_binding(&mut self, layer: usize, source: usize, mut binding: Binding) {
        if layer >= self.layer_count() || source >= INPUTS.len() || self.reserves_button(source) {
            return;
        }
        if is_trigger_full(source) {
            let index = source - 20;
            let mut axis = self.axis(layer, index);
            let stock = binding == default_binding(source);
            axis.target = if stock {
                Axis::stock(index).target
            } else {
                Target::Off
            };
            let _ = self.set_axis(layer, index, axis);
            if stock {
                binding = Binding::default();
            }
        } else if source >= 32
            && binding.output != 0
            && let Some(index) = axis::source_axis(source)
        {
            let mut axis = self.axis(layer, index);
            if !axis.target.directional() {
                axis.target = Target::DPad;
                let _ = self.set_axis(layer, index, axis);
                // Windows defaults missing pad directions to the four D-pad
                // buttons. Keep unassigned directions silent in a new set.
                if layer != 0
                    && index >= 4
                    && let Some(start) = axis::directions(index)
                {
                    for key in start..start + 4 {
                        if self.digital(layer, key).output == 0 {
                            self.set_digital(layer, key, Binding::default());
                        }
                    }
                }
            }
        }
        self.set_digital(layer, source, binding);
    }
    pub fn reset_digital(&mut self, layer: usize, source: usize) {
        if source >= INPUTS.len() {
            return;
        }
        if layer == 0 {
            self.apps.remove(&source);
            self.base[source] = if self.reserves_button(source) {
                Binding::default()
            } else {
                default_digital(source)
            };
        } else if let Some(spec) = self.layers.get_mut(layer - 1) {
            spec.apps.remove(&source);
            spec.overrides[source] = None;
        }
    }
    pub fn reset(&mut self, layer: usize, source: usize) {
        self.reset_digital(layer, source);
        if is_trigger_full(source) {
            self.reset_axis(layer, source - 20);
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
            return Err(format!("One game can have up to {MAX_LAYERS} button sets."));
        }
        // Keep dormant bindings so removing a switch restores the previous controls.
        self.layers.push(LayerSpec {
            name: clean_name.to_string(),
            source: switch.source,
            second: switch.second,
            toggle: switch.toggle,
            hold_ms: switch.hold_ms,
            overrides: [None; INPUTS.len()],
            apps: Apps::new(),
            axes: [None; axis::N],
            cue: Cue::default(),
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

    /// A goodbye sound only observes an otherwise ordinary Steam hold. Never
    /// compete with a timed action, a chord, a set switch or gyro activation.
    /// The editor shortcut is a single press and keeps working as usual.
    pub fn steam_hold_in_use(&self) -> bool {
        const GUIDE: usize = 10;
        self.switch_for(GUIDE).is_some()
            || (0..self.layer_count()).any(|layer| {
                let b = self.digital(layer, GUIDE);
                let gyro = self.axis(layer, 6);
                (gyro.target != Target::Off && gyro.activation.includes(GUIDE))
                    || b.also != 0
                    || b.mode != Mode::Held
                    || (b.output != default_binding(GUIDE).output
                        && !matches!(b.output, 0 | EDITOR))
            })
    }

    pub fn uses_desktop(&self) -> bool {
        (0..=self.layers.len()).any(|n| {
            self.axes(n).iter().any(|a| a.target == Target::Mouse)
                || (0..INPUTS.len()).any(|i| {
                    let b = n
                        .checked_sub(1)
                        .and_then(|layer| self.layers[layer].overrides[i])
                        .unwrap_or(self.base[i]);
                    actions::is_desktop(b.output) || actions::is_desktop(b.also)
                })
        })
    }

    pub fn uses_big_picture(&self) -> bool {
        (0..=self.layers.len()).any(|n| {
            (0..INPUTS.len()).any(|i| {
                let b = n
                    .checked_sub(1)
                    .and_then(|layer| self.layers[layer].overrides[i])
                    .unwrap_or(self.base[i]);
                b.output == actions::OPEN_BIG_PICTURE
            })
        })
    }

    /// Only physical clicks from the actual play layer can dismiss the editor.
    /// Touch, motion and trigger pulls must never close a window.
    pub fn return_buttons(&self, layer: usize) -> u64 {
        (0..22)
            .filter(|&i| !self.reserves_button(i) && self.digital(layer, i).output == EDITOR)
            .fold(0, |mask, i| mask | (1 << i))
    }

    pub fn editor_buttons(&self) -> u64 {
        (0..self.layer_count()).fold(0, |mask, n| mask | self.return_buttons(n))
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

    /// Pressing a button on its own may switch sets immediately while a
    /// delayed two-button shortcut can still leave its short tap available.
    /// The second button must already be held when the first one is tapped.
    pub fn reserves_button(&self, source: usize) -> bool {
        self.is_instant_switch(source)
            && !self.layers.iter().any(|l| {
                l.hold_ms > 0
                    && l.second.is_some()
                    && (l.source == source || l.second == Some(source))
            })
    }

    pub fn is_instant_switch(&self, source: usize) -> bool {
        self.layers
            .iter()
            .any(|l| l.source == source && l.instant())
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sounds: BTreeMap<String, String>,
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
    axes: Option<BTreeMap<String, Axis>>,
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
    axes: Option<BTreeMap<String, Axis>>,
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

fn default_digital(source: usize) -> Binding {
    if source <= 14 {
        default_binding(source)
    } else {
        Binding::default()
    }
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

fn sanitize_binding(mut binding: Binding) -> Binding {
    if binding.output as usize >= OUTPUTS.len() {
        binding.output = 0;
    }
    if actions::is_padrelay(binding.output) {
        return Binding {
            output: binding.output,
            ..Binding::default()
        };
    }
    if binding.also as usize >= OUTPUTS.len()
        || binding.also == binding.output
        || actions::is_padrelay(binding.also)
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

pub(crate) fn mode_to_str(mode: Mode) -> &'static str {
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

pub(crate) fn str_to_mode(s: &str) -> Option<Mode> {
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

    if actions::is_padrelay(also)
        || (actions::is_padrelay(output) && (mode != Mode::Held || also != 0))
    {
        return Err("PadRelay actions need a normal press with no other action.".into());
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
    let mut separators = 0usize;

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
            b',' => {
                // Bound flat arrays (e.g. notes) before allocating their strings.
                separators += 1;
                if separators > MAX_LAYOUT_ROWS * 16 {
                    return Err("The layout contains too many entries.".into());
                }
            }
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

pub(crate) fn validate_portable_path(path: &Path) -> Result<(), String> {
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

pub(crate) fn check_protected_path_for_write(path: &Path) -> Result<(), String> {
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
    fn app_buttons_follow_sets_and_never_leave_private_preferences() {
        let target = |n| AppTarget {
            source: PathBuf::from(format!(r"C:\Local\Private {n}.lnk")),
            fingerprint: [n; 32],
        };
        let mut profile = crate::profiles::Profile::default();
        let l = &mut profile.layout;
        l.assign_app(0, 10, target(1));
        assert!(!l.needs_v2());
        assert!(l.earlier_changes().is_empty());
        let layer = l.add_layer("Shift", 15, false, 0).unwrap();
        assert_eq!(l.app(layer, 10), Some(&target(1)));
        l.assign_app(layer, 10, target(2));
        let json = serde_json::to_vec(&profile).unwrap();
        let mut restored: crate::profiles::Profile = serde_json::from_slice(&json).unwrap();
        assert_eq!(profile, restored);
        let l = &mut restored.layout;
        let shared = l
            .portable_json("For friends".into(), BTreeMap::new())
            .unwrap();
        assert!(
            !shared.contains("Private")
                && !shared.contains("open-app")
                && !shared.contains("fingerprint")
        );
        let read = Layout::decode(shared.as_bytes()).unwrap();
        assert_eq!(read.digital(0, 10).output, 0);
        assert_eq!(read.digital(layer, 10).output, 0);
        assert!(!read.has_apps());
        assert!(shared.contains(FORMAT));
        assert!(!l.for_earlier_versions().has_apps());
        assert!(Layout::decode(br#"{"format":"padrelay-layout-2","Profile":{"bindings":{"guide":{"output":"open-app","mode":"held"}}}}"#).is_err());
        l.reset_digital(layer, 10);
        assert_eq!(l.app(layer, 10), Some(&target(1)));
        l.assign_app(layer, 10, target(3));
        l.remove_layer(layer);
        l.set_digital(0, 10, Binding::default());
        assert!(!l.has_apps());
        let mut damaged: serde_json::Value = serde_json::from_slice(&json).unwrap();
        damaged["apps"]["10"] = serde_json::json!("missing");
        let recovered: crate::profiles::Profile = serde_json::from_value(damaged).unwrap();
        assert!(recovered.layout.app(0, 10).is_none());
        assert_eq!(recovered.layout.app(layer, 10), Some(&target(2)));
    }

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

        assert_eq!(OUTPUTS.len(), 151);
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
        assert_eq!(layout.binding(1, 0), b_custom);

        // Overriding in layer decouples from Base.
        let layer_override = Binding {
            output: 3,
            also: 0,
            mode: Mode::Toggle,
            rate: 0,
            delay_ms: 0,
        };
        layout.set_binding(1, 0, layer_override);
        assert_eq!(layout.binding(1, 0), layer_override);
        assert_eq!(layout.binding(0, 0), b_custom);

        // Resetting layer restores inheritance from Base.
        layout.reset(1, 0);
        assert_eq!(layout.binding(1, 0), b_custom);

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
    fn a_delayed_pair_can_release_the_tap_of_an_instant_shortcut() {
        for (first, second) in [(15, 16), (16, 15)] {
            for delay in [0, 200] {
                let mut layout = Layout::default();
                layout.set_digital(
                    0,
                    16,
                    Binding {
                        output: 3,
                        ..Binding::default()
                    },
                );
                layout.add_layer("Left", 16, false, 0).unwrap();
                assert!(layout.reserves_button(16));
                let pair = layout
                    .configure_set(
                        None,
                        "Both",
                        Shortcut {
                            source: first,
                            second: Some(second),
                            hold_ms: delay,
                            toggle: false,
                        },
                    )
                    .unwrap();
                assert!(layout.is_instant_switch(16));
                assert_eq!(layout.reserves_button(16), delay == 0);
                let mut engine = layout.engine();
                let left = 1 << 16;
                let right = 1 << 15;
                assert_eq!(engine.update(left, 0), 0);
                assert_eq!(engine.active_layer(), 1);
                assert_eq!(engine.update(0, 70), 0);
                engine.update(right, 100);
                engine.update(left | right, 120);
                let tap = if delay == 0 { 0 } else { 1 << 3 };
                assert_eq!(engine.update(right, 160), tap);
                assert_eq!(engine.update(right, 204), tap);
                assert_eq!(engine.update(right, 205), 0);
                engine.update(0, 240);
                engine.update(right, 300);
                engine.update(left | right, 320);
                engine.update(left | right, 520);
                assert_eq!(engine.active_layer(), pair);
                assert_eq!(engine.update(right, 530), 0);
                assert_eq!(engine.update(0, 550), 0);
                layout.remove_layer(pair);
                assert!(layout.reserves_button(16));
                assert_eq!(layout.digital(0, 16).output, 0);
                layout.remove_layer(1);
                assert_eq!(layout.digital(0, 16).output, 3);
            }
        }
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
                r#"{"format":"padrelay-layout-999","Profile":{}}"#,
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
            // Invalid attachments and notes
            (
                "malformed-notes.json",
                r#"{"format":"padrelay-layout-1","Notes":[42],"Profile":{}}"#,
            ),
            (
                "malformed-vdf.json",
                r#"{"format":"padrelay-layout-1","SteamVDF":"bad!","Profile":{}}"#,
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
            // Invalid trigger thresholds
            (
                "trig-bad-soft.json",
                r#"{"format":"padrelay-layout-1","Profile":{"axes":{"left-trigger":{"target":"left-trigger","deadzone":0,"sensitivity":100,"curve":"linear","threshold":50,"soft":50}}}}"#,
            ),
            // Invalid shortcut combinations and unsafe names
            (
                "set-chord.json",
                r#"{"format":"padrelay-layout-1","Profile":{"sets":[{"name":"Aim","hold":"l5","second":"l5"}]}}"#,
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
