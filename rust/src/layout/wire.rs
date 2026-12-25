//! Translation to and from shared layouts. Keep private game locations,
//! local calibration and audio filenames outside this representation.
use super::*;

pub struct Exchange {
    pub title: String,
    pub layout: Layout,
    /// Preview only. Never written to the profile or shared with the next recipient.
    pub warnings: Vec<String>,
    /// Sanitized PCM with content-derived IDs. No file I/O occurs while decoding.
    pub sounds: BTreeMap<String, Vec<u8>>,
}

type Entries = BTreeMap<String, BindingFile>;
type Axes = BTreeMap<String, Axis>;
type Overrides = [Option<Binding>; INPUTS.len()];

fn portable_binding(b: Binding) -> Result<BindingFile, String> {
    if b.output == actions::OPEN_APP {
        Ok(BindingFile::off())
    } else {
        binding_to_file(b)
    }
}

fn bindings(entries: Option<Entries>) -> Result<Overrides, String> {
    let mut result = [None; INPUTS.len()];
    for (name, entry) in entries.unwrap_or_default() {
        let i = input_index(&name).ok_or_else(|| format!("Unknown input {name}."))?;
        let binding = binding_from_file(&name, entry)?;
        if binding.output == actions::OPEN_APP {
            return Err(
                "Apps must be chosen on this PC. Shared layouts can’t start local apps.".into(),
            );
        }
        result[i] = Some(binding);
    }
    Ok(result)
}

pub(super) fn read_axes(entries: Axes) -> Result<[Option<Axis>; axis::N], String> {
    let mut options = [None; axis::N];
    for (name, entry) in entries {
        let i = axis::NAMES
            .iter()
            .position(|&x| x == name)
            .ok_or_else(|| format!("Unknown axis {name}."))?;
        options[i] = Some(entry.checked(i)?);
    }
    Ok(options)
}

pub(super) fn write_axes(options: [Option<Axis>; axis::N]) -> Axes {
    axis::NAMES
        .iter()
        .zip(options)
        .filter_map(|(k, a)| a.map(|a| ((*k).to_owned(), a)))
        .collect()
}

// Keep inactive choices in the player's private profile. A disabled gyro
// should not impose an advanced shortcut requirement on a shared layout.
fn shared_axes(mut options: [Option<Axis>; axis::N]) -> Axes {
    if let Some(gyro) = &mut options[6]
        && gyro.target == Target::Off
        && gyro.activation.needs_v2()
    {
        gyro.activation = Default::default();
    }
    write_axes(options)
}

fn as_u8(v: Option<i32>) -> Result<u8, String> {
    u8::try_from(v.unwrap_or(0)).map_err(|_| "Invalid feedback setting.".into())
}

// Older Windows exports can include the original Steam file. Only the
// converted controls are authoritative. Bound and validate the attachment
// without parsing it or saving a private source file on the receiving PC.
fn import_notes(notes: Vec<String>, source: Option<String>) -> Result<Vec<String>, String> {
    const MAX_VDF: usize = 4 * 1024 * 1024;
    if notes.len() > 128
        || notes
            .iter()
            .any(|n| n.chars().count() > 512 || n.contains('\0'))
    {
        return Err("Invalid layout notes.".into());
    }
    let mut warnings = Vec::new();
    if let Some(encoded) = source.filter(|s| !s.is_empty()) {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        if encoded.len() > MAX_VDF.div_ceil(3) * 4
            || !STANDARD
                .decode(encoded)
                .is_ok_and(|bytes| bytes.len() <= MAX_VDF)
        {
            return Err("Invalid or oversized embedded Steam layout.".into());
        }
        warnings.push(
            "Using the converted controls. The attached Steam source stays in the original file."
                .into(),
        );
    }
    for note in notes {
        let cleaned = note.replace(is_forbidden_label_char, " ");
        if !cleaned.trim().is_empty() {
            warnings.push(format!("Layout note · {}", cleaned.trim()));
        }
    }
    Ok(warnings)
}

impl Exchange {
    pub fn without_audio(mut self) -> Layout {
        for layer in &mut self.layout.layers {
            feedback::use_builtin_sounds(std::slice::from_mut(&mut layer.cue));
        }
        self.layout
    }

    pub(super) fn from_file(file: LayoutFile) -> Result<Self, String> {
        if file.format != FORMAT && file.format != EXTENDED_FORMAT {
            return Err("Expected a PadRelay layout.".into());
        }
        let title = file.title.unwrap_or_default();
        if !title.is_empty() && !is_safe_label(&title, MAX_TITLE_CHARS) {
            return Err("Invalid layout title.".into());
        }
        let warnings = import_notes(file.notes.unwrap_or_default(), file.steam_vdf)?;
        let p = file.profile;
        if p.title.is_some_and(|s| !s.is_empty())
            || p.executable.is_some_and(|s| !s.is_empty())
            || p.aliases.is_some_and(|a| !a.is_empty())
        {
            return Err(
                "This file includes private game details. Use Export in the original app.".into(),
            );
        }
        let mut layout = Layout::default();
        layout.set_reduction(as_u8(p.game_rumble_reduction)?)?;
        let axes = read_axes(p.axes.unwrap_or_default())?;
        let base = bindings(p.bindings)?;
        for (i, a) in axes.into_iter().enumerate() {
            if let Some(a) = a {
                layout.axes[i] = a;
            }
        }
        for (i, entry) in base.iter().enumerate() {
            if let Some(binding) = entry {
                layout.base[i] = *binding;
            } else if default_pad_direction(&layout, 0, i) {
                layout.base[i] = pad_direction(i);
            }
        }
        let sets = p.sets.unwrap_or_default();
        if sets.len() > MAX_LAYERS {
            return Err(format!("A layout can have at most {MAX_LAYERS} sets."));
        }
        for set in sets {
            let key = |name: &str| input_index(name).ok_or("Unknown set shortcut.");
            let source = key(&set.hold)?;
            let second = set
                .second
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(key)
                .transpose()?;
            let hold_ms = u16::try_from(set.hold_ms.unwrap_or_default())
                .map_err(|_| "Invalid hold delay.")?;
            let n = layout.configure_set(
                None,
                &set.name,
                Shortcut {
                    source,
                    second,
                    hold_ms,
                    toggle: set.toggle.unwrap_or_default(),
                },
            )?;
            let cue = Cue {
                on_sound: set.on_sound.unwrap_or_default(),
                off_sound: set.off_sound.unwrap_or_default(),
                notice: as_u8(set.notice)?,
                pulse_ms: u16::try_from(set.pulse_ms.unwrap_or_default())
                    .map_err(|_| "Invalid vibration length.")?,
                vibration: as_u8(set.vibration)?,
            };
            layout.set_cue(n, cue)?;
            layout.layers[n - 1].axes = read_axes(set.axes.unwrap_or_default())?;
            let mut overrides = bindings(set.bindings)?;
            // The original Windows reader assigns D-pad actions to *absent*
            // pad directions, but never to a stored empty action or to sticks.
            for i in 32..40 {
                if overrides[i].is_none()
                    && base[i].is_none()
                    && default_pad_direction(&layout, n, i)
                    && !default_pad_direction(&layout, 0, i)
                {
                    overrides[i] = Some(pad_direction(i));
                }
            }
            layout.layers[n - 1].overrides = overrides;
        }
        // A direction was already a legal single input in v1. New writers
        // flag its use on an analog source, but still accept old files.
        if file.format == FORMAT
            && (layout.has_radial()
                || layout.has_v2_actions()
                || !layout.reduction.is_multiple_of(25)
                || (0..layout.layer_count())
                    .any(|layer| layout.axis(layer, 6).activation.needs_v2()))
        {
            return Err("This layout needs the newer format for gyro shortcuts, system/media keys, PadRelay actions, circular response or fine vibration levels.".into());
        }
        let sounds = feedback::decode_sounds(file.sounds)?;
        feedback::validate_sounds(&layout.cues(), &sounds)?;
        Ok(Self {
            title,
            layout,
            warnings,
            sounds,
        })
    }
}

fn default_pad_direction(layout: &Layout, layer: usize, source: usize) -> bool {
    (32..40).contains(&source)
        && layout
            .axis(layer, 4 + (source - 32) / 4)
            .target
            .directional()
}
fn pad_direction(i: usize) -> Binding {
    Binding {
        output: 12 + (i % 4) as u8,
        ..Binding::default()
    }
}

impl Layout {
    /// Both legacy readers use a strict schema. Keep writing v1 until the
    /// player actually selects a control that needs the newer format.
    pub fn needs_v2(&self) -> bool {
        self.has_radial()
            || self.has_v2_actions()
            || !self.reduction.is_multiple_of(25)
            || (0..self.layer_count()).any(|layer| self.advanced_gyro(layer))
    }

    pub fn has_v2_actions(&self) -> bool {
        // Local launchers become Off before sharing, even in the current format.
        let is_v2 = |b: Binding| {
            b.output != actions::OPEN_APP
                && (actions::is_v2_only(b.output) || actions::is_v2_only(b.also))
        };
        self.base.iter().copied().any(is_v2)
            || self
                .layers
                .iter()
                .any(|l| l.overrides.iter().flatten().copied().any(is_v2))
    }

    pub(crate) fn advanced_gyro(&self, layer: usize) -> bool {
        let gyro = self.axis(layer, 6);
        if gyro.target == Target::Off {
            return false;
        }
        let shortcut = gyro.activation;
        if shortcut.needs_v2() {
            return true;
        }
        // A single held direction is available on Legacy only if this
        // particular set sends that stick or trackpad to a D-pad.
        let input = shortcut.controller().trailing_zeros() as usize;
        input >= 32
            && axis::source_axis(input).is_some_and(|i| !self.axis(layer, i).target.directional())
    }

    pub fn earlier_changes(&self) -> Vec<String> {
        let mut changes = Vec::new();
        let any = |condition: fn(&Self, usize) -> bool| {
            (0..self.layer_count()).any(|layer| condition(self, layer))
        };
        if any(Self::advanced_gyro) {
            changes.push("Gyro will be off in sets with unsupported shortcuts. Legacy supports one held controller input. Stick and trackpad directions require D-pad output.".to_owned());
        }
        if any(|l, n| l.axis(n, 6).target == Target::Mouse && !l.advanced_gyro(n)) {
            changes.push("Legacy reads the gyro stillness threshold as a percentage. Small movements may need a lower deadzone.".to_owned());
        }
        if any(|l, n| [4, 5].iter().any(|&i| l.axis(n, i).target == Target::Mouse)) {
            changes.push("Legacy uses a center deadzone for trackpad mouse movement. Swipes near the center may feel different.".to_owned());
        }
        if any(|l, n| {
            let gyro = l.axis(n, 6);
            gyro.target != Target::Off
                && !l.advanced_gyro(n)
                && (gyro.activation.includes(24) || gyro.activation.includes(25))
        }) {
            changes.push(
                "In Legacy, squeezing a trigger all the way can cancel soft-pull gyro aiming."
                    .to_owned(),
            );
        }
        if self.has_radial() {
            changes.push("PadRelay Legacy uses separate X and Y deadzones. Diagonals and response curves may feel different.".to_owned());
        }
        if self.has_v2_actions() {
            changes.push("System/media keys, On-Screen Keyboard and Open Steam Big Picture will be cleared. PadRelay Legacy does not support those actions.".to_owned());
        }
        if !self.reduction.is_multiple_of(25) {
            changes.push(format!(
                "Game vibration will change from {}% to {}%. PadRelay Legacy uses 25% steps.",
                100 - self.reduction,
                100 - self.rounded_reduction()
            ));
        }
        changes
    }

    fn rounded_reduction(&self) -> u8 {
        ((self.reduction + 12) / 25) * 25
    }

    pub fn has_radial(&self) -> bool {
        self.axes.iter().any(|a| a.radial)
            || self
                .layers
                .iter()
                .any(|l| l.axes.iter().flatten().any(|a| a.radial))
    }

    pub fn for_earlier_versions(&self) -> Self {
        let mut copy = self.clone();
        copy.reduction = self.rounded_reduction();
        // Resolve the original targets first. An inherited gyro can be
        // compatible in Base and incompatible in a set, or vice versa.
        for n in 0..self.layer_count() {
            let mut gyro = self.axis(n, 6);
            if self.advanced_gyro(n) {
                gyro = Axis::stock(6);
            } else if gyro.target == Target::Off && gyro.activation.needs_v2() {
                gyro.activation = Default::default();
            }
            if n == 0 {
                copy.axes[6] = gyro;
            } else if copy.layers[n - 1].axes[6].is_some() || gyro != copy.axes[6] {
                copy.layers[n - 1].axes[6] = Some(gyro);
            }
        }
        let base = copy.axes.iter_mut().enumerate();
        let overrides = copy.layers.iter_mut().flat_map(|l| {
            l.axes
                .iter_mut()
                .enumerate()
                .filter_map(|(i, axis)| Some((i, axis.as_mut()?)))
        });
        for (index, axis) in base.chain(overrides) {
            if axis.radial && matches!(index, 4 | 5) {
                if axis.target.directional() {
                    axis.deadzone = axis.deadzone.max(axis.threshold.min(95));
                }
                axis.threshold = 0;
            }
            axis.radial = false;
        }
        copy.apps.clear();
        for binding in &mut copy.base {
            if actions::is_v2_only(binding.output) {
                *binding = Binding::default();
            } else if actions::is_v2_only(binding.also) {
                binding.also = 0;
            }
        }
        for layer in &mut copy.layers {
            layer.apps.clear();
            for slot in layer.overrides.iter_mut().flatten() {
                if actions::is_v2_only(slot.output) {
                    *slot = Binding::default();
                } else if actions::is_v2_only(slot.also) {
                    slot.also = 0;
                }
            }
        }
        copy
    }
}

impl Layout {
    pub(super) fn to_file(
        &self,
        title: String,
        sounds: BTreeMap<String, Vec<u8>>,
    ) -> Result<LayoutFile, String> {
        let mut cues = self.cues();
        if sounds.is_empty() {
            feedback::use_builtin_sounds(&mut cues);
        }
        feedback::validate_sounds(&cues, &sounds)?;
        let mut base = Entries::new();
        for (i, name) in INPUTS.iter().enumerate() {
            // Preserve the usual action that returns if the shortcut is removed.
            let b = self.base[i];
            if b != default_digital(i) || default_pad_direction(self, 0, i) {
                base.insert(name.to_string(), portable_binding(b)?);
            }
        }
        let axes = shared_axes(std::array::from_fn(|i| {
            (self.axes[i] != Axis::stock(i)).then_some(self.axes[i])
        }));
        let mut sets = Vec::new();
        for (n, (layer, cue)) in self.layers.iter().zip(cues).enumerate() {
            let mut entries = Entries::new();
            for (i, name) in INPUTS.iter().enumerate() {
                if let Some(b) = layer.overrides[i] {
                    entries.insert(name.to_string(), portable_binding(b)?);
                } else if default_pad_direction(self, n + 1, i) && !base.contains_key(*name) {
                    entries.insert(name.to_string(), BindingFile::off());
                }
            }
            let axes = shared_axes(layer.axes);
            sets.push(ActionSetFile {
                name: layer.name.clone(),
                hold: INPUTS[layer.source].to_owned(),
                second: layer.second.map(|i| INPUTS[i].to_owned()),
                hold_ms: (layer.hold_ms != 0).then_some(i32::from(layer.hold_ms)),
                toggle: layer.toggle.then_some(true),
                bindings: (!entries.is_empty()).then_some(entries),
                axes: (!axes.is_empty()).then_some(axes),
                vibration: (cue.vibration != 0).then_some(i32::from(cue.vibration)),
                notice: (cue.notice != 0).then_some(i32::from(cue.notice)),
                pulse_ms: (cue.pulse_ms != 0).then_some(i32::from(cue.pulse_ms)),
                on_sound: (!cue.on_sound.is_empty()).then_some(cue.on_sound),
                off_sound: (!cue.off_sound.is_empty()).then_some(cue.off_sound),
            });
        }
        Ok(LayoutFile {
            format: if self.needs_v2() {
                EXTENDED_FORMAT
            } else {
                FORMAT
            }
            .to_owned(),
            title: Some(title),
            profile: ProfileFile {
                title: None,
                executable: None,
                aliases: None,
                bindings: (!base.is_empty()).then_some(base),
                axes: (!axes.is_empty()).then_some(axes),
                sets: (!sets.is_empty()).then_some(sets),
                game_rumble_reduction: (self.reduction != 0).then_some(i32::from(self.reduction)),
            },
            notes: None,
            steam_vdf: None,
            sounds: feedback::encode_sounds(&sounds),
        })
    }
}
