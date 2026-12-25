//! Terminal controls share validation and assignment behavior with the editor.
use super::{document::Document, options::Args};
use crate::{
    actions,
    axis::{self, Target},
    engine::{Binding, Mode},
    layout::{self, INPUTS, Shortcut},
};

fn alias(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    match lower.as_str() {
        "steam" => "guide".into(),
        "view" => "back".into(),
        "menu" => "start".into(),
        "qam" => "quick".into(),
        _ => lower,
    }
}

fn shortcut_names(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    for part in s.split_inclusive([':', '+', '|']) {
        let name = part.trim_end_matches([':', '+', '|']);
        result.push_str(&alias(name));
        result.push_str(&part[name.len()..]);
    }
    result
}
pub(super) fn source(name: &str) -> Result<usize, String> {
    let canonical = alias(name);
    INPUTS
        .iter()
        .position(|&n| n == canonical)
        .ok_or_else(|| format!("Unknown controller input '{name}'. Use controls to list names."))
}
pub(super) fn output(name: &str) -> Result<u8, String> {
    let canonical = alias(name);
    match canonical.as_str() {
        "off" | "none" | "unassigned" => Ok(0),
        _ => actions::index(&canonical)
            .ok_or_else(|| format!("Unknown action '{name}'. Use controls to list names.")),
    }
}

fn binding(a: &Args) -> Result<Binding, String> {
    let output_id = output(&a.words[1])?;
    let also = a.get("also").map(output).transpose()?.unwrap_or(0);
    let mode = match a
        .get("mode")
        .unwrap_or("held")
        .to_ascii_lowercase()
        .as_str()
    {
        "normal" | "hold" => Mode::Held,
        "rapid" | "turbo" => Mode::Rapid,
        name => layout::str_to_mode(name)
            .ok_or("Unknown press behavior. Use help to list the modes.")?,
    };
    if output_id == actions::OPEN_APP {
        return Err(
            "Choose a local app from the button’s Apps tab in PadRelay for Windows.".into(),
        );
    }
    if output_id == 0 || actions::is_padrelay(output_id) {
        if also != 0 || mode != Mode::Held {
            return Err("Off and PadRelay actions use a single normal press.".into());
        }
    } else if also == output_id || actions::is_padrelay(also) {
        return Err(
            "Choose a different second output. PadRelay actions are primary actions only.".into(),
        );
    }
    let mut result = Binding {
        output: output_id,
        also,
        mode,
        ..Binding::default()
    };
    if matches!(mode, Mode::Rapid | Mode::RapidToggle) {
        result.rate = a.number("rate", 10u8)?;
        if !(1..=25).contains(&result.rate) {
            return Err("Choose a rapid rate between 1 and 25 presses per second.".into());
        }
    } else if a.has("rate") {
        return Err("--rate needs rapid or rapid-toggle mode.".into());
    }
    if matches!(mode, Mode::Tap | Mode::Long | Mode::Double) {
        result.delay_ms = a.number("delay", 250u16)?;
        if !(50..=3000).contains(&result.delay_ms) {
            return Err("Press timing must be 50 to 3000 ms.".into());
        }
    } else if a.has("delay") {
        return Err("--delay needs tap, long or double mode.".into());
    }
    Ok(result)
}

fn conf_binding(b: Binding) -> String {
    if b.output == 0 {
        return "none".into();
    }
    let mut value = actions::IDS[b.output as usize].to_owned();
    if b.also != 0 {
        value.push('+');
        value.push_str(actions::IDS[b.also as usize]);
    }
    if b.mode != Mode::Held {
        value.push(',');
        value.push_str(if b.mode == Mode::Rapid {
            "rapid"
        } else {
            layout::mode_to_str(b.mode)
        });
        let param = b.delay_ms.max(u16::from(b.rate));
        if param != 0 {
            value.push_str(&format!(",{param}"))
        }
    }
    value
}

fn axis_value<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, String> {
    serde_json::from_value(serde_json::Value::String(value.to_ascii_lowercase()))
        .map_err(|_| format!("Unknown axis setting '{value}'."))
}

fn axis(doc: &mut Document, a: &Args, n: usize, section: &str) -> Result<(), String> {
    if !a.has_axis_edits() {
        return Err("Choose an axis setting such as --deadzone 10.".into());
    }
    let idx = axis::NAMES
        .iter()
        .position(|name| a.words[0].eq_ignore_ascii_case(name))
        .ok_or("Unknown axis. Use controls to list axes.")?;
    let mut axis = doc.layout.axis(n, idx);
    if let Some(name) = a.get("target") {
        axis.target = match name {
            "dpad" => Target::DPad,
            "none" => Target::Off,
            _ => axis_value(name)?,
        };
    }
    if let Some(curve) = a.get("curve") {
        axis.curve = axis_value(curve)?;
    }
    if let Some(shape) = a.get("response") {
        axis.radial = match shape {
            "radial" => true,
            "axial" if !doc.is_conf() => false,
            _ => {
                return Err(
                    "Use axial or radial response. Linux .conf only supports radial.".into(),
                );
            }
        };
        if !axis.radial && matches!(idx, 4 | 5) {
            axis.threshold = 0;
        }
    }
    axis.deadzone = a.number("deadzone", axis.deadzone)?;
    axis.sensitivity = a.number("sensitivity", axis.sensitivity)?;
    axis.invert_x = a.boolean("invert-x", axis.invert_x)?;
    axis.invert_y = a.boolean("invert-y", axis.invert_y)?;
    if a.has("soft") && !matches!(idx, 2 | 3) {
        return Err("Only triggers have a soft pull.".into());
    }
    if a.has("threshold") && !matches!(idx, 2 | 3) && !(matches!(idx, 4 | 5) && axis.radial) {
        return Err("Use --threshold on triggers or circular trackpads.".into());
    }
    axis.threshold = a.number("threshold", axis.threshold)?;
    axis.soft = a.number("soft", axis.soft)?;
    if let Some(input) = a.get("activation") {
        if idx != 6 {
            return Err("Only the gyro has an activation input.".into());
        }
        let name = shortcut_names(input);
        if name.is_empty() {
            return Err("Choose a gyro input or always.".into());
        }
        axis.activation = if name == "none" {
            Default::default()
        } else {
            name.parse()?
        };
        if doc.is_conf() && axis.activation.needs_v2() {
            return Err("Use a PadRelay JSON layout for gyro shortcuts. Legacy .conf supports holding one controller input.".into());
        }
    }
    doc.layout.change_axis(n, idx, axis)?;
    if doc.is_conf() {
        if (0..doc.layout.layer_count()).any(|layer| doc.layout.advanced_gyro(layer)) {
            return Err("Use a PadRelay JSON layout to activate gyro with directions on a stick or trackpad that does not send D-pad input.".into());
        }
        let kind = format!("{section}axis.{}", axis::NAMES[idx]);
        let mut fields = vec![
            (
                "target",
                serde_json::to_value(axis.target)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .into(),
            ),
            ("curve", axis.curve.label().to_ascii_lowercase()),
            ("deadzone", axis.deadzone.to_string()),
            ("sensitivity", axis.sensitivity.to_string()),
            ("invert_x", axis.invert_x.to_string()),
            ("invert_y", axis.invert_y.to_string()),
        ];
        if matches!(idx, 2..=5) && axis.threshold != 0 {
            fields.push(("threshold", axis.threshold.to_string()));
        }
        if matches!(idx, 2 | 3) {
            fields.push((
                "soft_threshold",
                if axis.soft == 0 {
                    String::new()
                } else {
                    axis.soft.to_string()
                },
            ));
        }
        if idx == 6 {
            fields.push(("activation", axis.activation.to_string()));
        }
        doc.patch(&kind, &fields)?;
    }
    Ok(())
}

pub(super) fn apply(doc: &mut Document, a: &Args) -> Result<(), String> {
    let names = doc.layout.names();
    let layer = if let Some(name) = a.get("set") {
        names
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
            .ok_or("No such action set in this layout.")?
    } else {
        0
    };
    let section = if layer == 0 {
        String::new()
    } else {
        format!("set.{}.", names[layer])
    };
    match a.verb.as_str() {
        "reset" => doc.reset(),
        "rumble" => {
            let strength = a.words[0]
                .parse::<u8>()
                .ok()
                .filter(|n| *n <= 100)
                .ok_or("Choose a game vibration strength from 0% to 100%.")?;
            doc.layout.set_reduction(100 - strength)?;
            doc.patch("general", &[("rumble_scale", strength.to_string())])
        }
        "map" => {
            let src = source(&a.words[0])?;
            if doc.layout.reserves_button(src) {
                return Err("This button already switches sets immediately. Add a hold delay before assigning its tap.".into());
            }
            let binding = binding(a)?;
            let disabled = doc.layout.assign_action(layer, src, binding);
            if disabled && doc.is_conf() {
                doc.patch(
                    &format!("{section}axis.{}", axis::NAMES[2 + src % 2]),
                    &[("target", "off".into())],
                )?;
            }
            if src >= 32 && binding.output != 0 {
                let id = axis::source_axis(src).ok_or("Missing axis for this direction.")?;
                if !doc.layout.axis(layer, id).target.directional() {
                    eprintln!(
                        "This direction is inactive until {} targets d-pad.",
                        axis::NAMES[id]
                    );
                }
            }
            let kind = if layer == 0 {
                "buttons"
            } else {
                section.trim_end_matches('.')
            };
            doc.patch(kind, &[(INPUTS[src], conf_binding(binding))])
        }
        "axis" => axis(doc, a, layer, &section),
        "switch" => {
            let name = a.words[0].trim();
            let existing = names.iter().position(|s| s.eq_ignore_ascii_case(name));
            if existing == Some(0) {
                return Err("Choose a name other than Base controls.".into());
            }
            let switch = Shortcut {
                source: source(&a.words[1])?,
                second: a.get("second").map(source).transpose()?,
                toggle: a.has("toggle"),
                hold_ms: a.number("hold-ms", 0)?,
            };
            doc.layout.configure_set(existing, name, switch)?;
            if doc.is_conf() && name.to_ascii_lowercase().contains(".axis.") {
                return Err("Linux set names cannot include .axis.".into());
            }
            doc.patch(
                &format!("set.{name}"),
                &[
                    ("trigger", INPUTS[switch.source].into()),
                    ("second", switch.second.map_or("", |i| INPUTS[i]).into()),
                    ("toggle", switch.toggle.to_string()),
                    ("hold_ms", switch.hold_ms.to_string()),
                ],
            )
        }
        _ => Err("Choose map, switch, axis, rumble or reset.".into()),
    }
}
