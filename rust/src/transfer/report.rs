mod changes;
use super::Proposal;
use crate::{
    axis::{self, Axis, Curve, Target},
    labels::{NAMES, binding_text, switch_text},
    layout::Layout,
};
pub use changes::changes;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Control,
    Heading,
    Note,
}

pub struct ReviewLine {
    pub title: String,
    pub detail: String,
    pub before: Option<String>,
    pub kind: LineKind,
}

fn item(title: &str, detail: &str, kind: LineKind) -> ReviewLine {
    ReviewLine {
        title: title.into(),
        detail: detail.into(),
        before: None,
        kind,
    }
}

fn analog(a: Axis, index: usize) -> String {
    let mut parts = vec![a.target.label().to_string()];
    if matches!(index, 2 | 3) {
        parts.push(format!(
            "Soft pull at {}%, full pull at {}%",
            a.soft_threshold(),
            a.threshold
        ));
    }
    if a.target != Target::Off {
        if a.deadzone != 0 {
            parts.push(a.deadzone_text(index));
        }
        if a.sensitivity != 100 {
            parts.push(format!("Speed {}%", a.sensitivity));
        }
        match a.curve {
            Curve::Linear => {}
            Curve::Precision => parts.push("Precise response".into()),
            Curve::Aggressive => parts.push("Fast response".into()),
        }
        let relative_mouse = a.target == Target::Mouse && matches!(index, 4..=6);
        if a.radial && (!relative_mouse || a.curve != Curve::Linear) {
            parts.push(
                if matches!(index, 2 | 3) {
                    "Gentler"
                } else {
                    "Same speed in every direction"
                }
                .into(),
            );
            if a.threshold != 0 && a.target.directional() {
                parts.push(format!(
                    "Directions start at {}%",
                    a.threshold.max(a.deadzone)
                ));
            }
        }
        if a.invert_x {
            parts.push("Left and right swapped".into());
        }
        if a.invert_y {
            parts.push("Up and down swapped".into());
        }
        if !a.activation.is_always() {
            parts.push(a.activation.summary());
        }
    }
    parts.join("  ·  ")
}

fn visible(layout: &Layout, layer: usize, id: usize) -> bool {
    !layout.reserves_button(id)
        && (id < 32
            || axis::source_axis(id).is_some_and(|a| layout.axis(layer, a).target.directional()))
}

fn action(layout: &Layout, layer: usize, id: usize) -> String {
    let mut text = binding_text(layout.digital(layer, id));
    if layout.switch_for(id).is_some() && layout.digital(layer, id).output != 0 {
        text.push_str("  ·  Quick tap only");
    }
    text
}

fn preface(p: &Proposal) -> Vec<ReviewLine> {
    use LineKind::*;
    let l = &p.layout;
    let mut rows = Vec::new();
    if l.uses_desktop() {
        rows.push(item(
            "Keyboard and mouse",
            "Can press keys and move the mouse while you play.",
            Note,
        ));
    }
    if l.has_apps() {
        rows.push(item("Local apps", "App buttons are unassigned in saved copies and shared files. Their paths stay on this PC.", Note));
    }
    if l.uses_big_picture() {
        rows.push(item(
            "Steam Big Picture",
            "Can open Steam Big Picture while you play.",
            Note,
        ));
    }
    for note in &p.warnings {
        rows.push(item("Check this", note, Note));
    }
    if p.has_audio() {
        let detail = if p.attachments() > 0 {
            format!(
                "{} attached. Without them you hear the built-in chime.",
                p.attachments()
            )
        } else if p.earlier_sounds.is_some() {
            "They can be copied from the earlier app. Without them you hear the built-in chime."
                .into()
        } else {
            "Uses the sound files on this PC if they are there, or the built-in chime.".into()
        };
        rows.push(item("Custom sounds", &detail, Control));
    }
    rows
}

/// What each set changes, followed by everything in the main one.
pub fn lines(p: &Proposal) -> Vec<ReviewLine> {
    use LineKind::*;
    let mut rows = preface(p);
    let l = &p.layout;
    if l.reduction() != 0 {
        rows.push(item(
            "Game vibration",
            &format!("{}%", 100 - l.reduction()),
            Control,
        ));
    }
    let names = l.names();
    for layer in (1..l.layer_count()).chain([0]) {
        if let Some(shortcut) = l.switch(layer) {
            rows.push(item(&switch_text(shortcut, &names[layer]), "", Heading));
            if let Some(cue) = l.cue(layer) {
                rows.push(item("When it turns on", &cue.summary(), Control));
            }
        } else {
            rows.push(item("Main buttons", "", Heading));
        }
        let start = rows.len();
        for (i, axis) in l.axes(layer).into_iter().enumerate() {
            if layer > 0 && axis == l.axis(0, i) {
                continue;
            }
            if layer == 0 && i > 3 && axis.target == Target::Off {
                continue;
            }
            rows.push(item(axis::LABELS[i], &analog(axis, i), Control));
        }
        for (id, name) in NAMES.into_iter().enumerate() {
            let b = l.digital(layer, id);
            if !visible(l, layer, id) {
                continue;
            }
            if layer > 0 && visible(l, 0, id) && l.digital(0, id) == b {
                continue;
            }
            if b.output == 0 && id >= 15 && (layer == 0 || l.digital(0, id).output == 0) {
                continue;
            }
            rows.push(item(name, &action(l, layer, id), Control));
        }
        if start == rows.len() {
            rows.push(item("Buttons", "Same as Main", Control));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        actions::EDITOR,
        engine::{Binding, Mode},
    };

    #[test]
    fn review_shows_the_actual_mouse_filter_and_units() {
        let gyro = Axis {
            target: Target::Mouse,
            deadzone: 5,
            radial: true,
            ..Axis::stock(6)
        };
        let detail = analog(gyro, 6);
        assert!(detail.contains("slower than 1.25°/s"));
        assert!(!detail.contains("every direction"));
        assert!(analog(gyro, 5).contains("resting finger 5%"));
        assert!(analog(gyro, 1).contains("Deadzone 5%"));
        let stick = Axis {
            target: Target::RightStick,
            ..gyro
        };
        assert!(analog(stick, 6).contains("Deadzone 5%"));
    }

    #[test]
    fn preview_distinguishes_rapid_toggle_and_does_not_count_dormant_controls() {
        let mut l = Layout::default();
        let layer = l.add_layer("Driving", 8, false, 250).unwrap();
        let rapid = Binding {
            output: 3,
            mode: Mode::RapidToggle,
            rate: 19,
            ..Default::default()
        };
        l.set_digital(layer, 24, rapid);
        l.set_digital(0, 46, rapid);
        l.set_digital(
            0,
            10,
            Binding {
                output: EDITOR,
                ..Default::default()
            },
        );
        let report = lines(&Proposal::copy("Shared", &l));
        assert!(
            report
                .iter()
                .any(|r| r.title.contains("Driving") && r.title.contains("250 ms"))
        );
        assert!(report.iter().any(|r| r.detail.contains("Quick tap only")));
        assert_eq!(
            report
                .iter()
                .filter(|r| r.detail.contains("turbo toggle 19/s"))
                .count(),
            1
        );
        assert!(
            report
                .iter()
                .any(|r| r.title == "Steam" && r.detail.contains("Open PadRelay"))
        );
        assert!(
            report
                .iter()
                .all(|r| !r.title.starts_with("Right stick left"))
        );
    }
}
