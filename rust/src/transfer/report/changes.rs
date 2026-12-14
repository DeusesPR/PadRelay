//! Compare the behavior a player would get by applying a proposal. Never
//! inspect paths, load sound attachments, or turn on a game output here.
use super::*;
use crate::feedback::{self, Cue};

// A named set owns its overrides, not another copy of every inherited mapping.
// Compare newly added sets against the incoming Base so a single change to
// Base does not show up again under each inherited set.
#[derive(Clone, Copy)]
struct Set<'a> {
    layout: &'a Layout,
    index: usize,
}

impl<'a> Set<'a> {
    fn base(layout: &'a Layout) -> Self {
        Self { layout, index: 0 }
    }
    fn axis(self, i: usize) -> Axis {
        self.layout.axis(self.index, i)
    }
    fn inherited_axis(self, i: usize) -> bool {
        self.axis(i) == self.layout.axis(0, i)
    }
    fn inherited_button(self, id: usize) -> bool {
        self.layout.digital(self.index, id) == self.layout.digital(0, id)
            && visible(self.layout, self.index, id) == visible(self.layout, 0, id)
    }
    fn button(self, id: usize) -> Option<String> {
        let l = self.layout;
        if !visible(l, self.index, id) || l.digital(self.index, id).output == 0 {
            None
        } else {
            Some(action(l, self.index, id))
        }
    }
}

fn difference(rows: &mut Vec<ReviewLine>, title: &str, before: &str, after: &str) {
    if before != after {
        let mut row = item(title, after, LineKind::Control);
        row.before = Some(before.to_owned());
        rows.push(row);
    }
}

fn inputs(rows: &mut Vec<ReviewLine>, current: Set, next: Set) {
    for (id, label) in axis::LABELS.iter().enumerate() {
        if next.index > 0 && current.inherited_axis(id) && next.inherited_axis(id) {
            continue;
        }
        let (from, to) = (current.axis(id), next.axis(id));
        if from != to {
            difference(rows, label, &analog(from, id), &analog(to, id));
        }
    }
    for id in 0..NAMES.len() {
        if next.index > 0 && current.inherited_button(id) && next.inherited_button(id) {
            continue;
        }
        let (from, to) = (current.button(id), next.button(id));
        if from == to {
            continue;
        }
        let inactive = |layout: &Layout| {
            if layout.is_instant_switch(id) {
                "Switch button"
            } else {
                "Unassigned"
            }
        };
        difference(
            rows,
            button_name(id),
            from.as_deref().unwrap_or_else(|| inactive(current.layout)),
            to.as_deref().unwrap_or_else(|| inactive(next.layout)),
        );
    }
}

fn vibration(cue: &Cue) -> String {
    let Some((strength, balance)) = feedback::decode_vibration(cue.vibration) else {
        return "Off".into();
    };
    let (.., ms) = cue.motors(true);
    if ms == 0 {
        return "Off".into();
    }
    format!(
        "{} · {ms} ms · {}",
        feedback::STRENGTH_LABELS[strength as usize],
        feedback::BALANCES[balance as usize].name
    )
}
fn sound(id: &str) -> &'static str {
    match id {
        "" => "Off",
        feedback::BUILTIN_SOUND => "Built-in chime",
        _ => "Custom sound",
    }
}
fn alerts(rows: &mut Vec<ReviewLine>, from: Option<&Cue>, to: &Cue, custom: bool) {
    let off = Cue {
        notice: feedback::NOTICE_OFF,
        ..Default::default()
    };
    let from = from.unwrap_or(&off);
    difference(
        rows,
        "Pop-up",
        feedback::NOTICE_LABELS[from.notice as usize],
        feedback::NOTICE_LABELS[to.notice as usize],
    );
    difference(rows, "Vibration", &vibration(from), &vibration(to));
    for (label, old, new) in [
        ("Sound on", &from.on_sound, &to.on_sound),
        ("Sound off", &from.off_sound, &to.off_sound),
    ] {
        let detail = if !custom && feedback::valid_custom_id(new) {
            "Built-in chime"
        } else if old != new && feedback::valid_custom_id(old) && feedback::valid_custom_id(new) {
            "Different custom sound"
        } else {
            sound(new)
        };
        difference(rows, label, sound(old), detail);
    }
}

fn group(rows: &mut Vec<ReviewLine>, title: &str, section: Vec<ReviewLine>) {
    if !section.is_empty() {
        rows.push(item(title, "", LineKind::Heading));
        rows.extend(section);
    }
}

/// Paired current and proposed control labels, excluding inactive bindings
/// and preserving all review warnings even when the controls match.
pub fn changes(before: &Layout, proposal: &Proposal, custom: bool) -> Vec<ReviewLine> {
    let after = &proposal.layout;
    let mut rows = preface(proposal);
    let preamble = rows.len();
    let (old, new) = (before.names(), after.names());
    let mut base = Vec::new();
    if before.reduction() != after.reduction() {
        difference(
            &mut base,
            "Game vibration",
            &format!("{}%", 100 - before.reduction()),
            &format!("{}%", 100 - after.reduction()),
        );
    }
    inputs(&mut base, Set::base(before), Set::base(after));
    group(&mut rows, "Base controls", base);
    let previous = |name: &str| {
        old.iter()
            .enumerate()
            .skip(1)
            .find(|(_, n)| n.eq_ignore_ascii_case(name))
            .map(|(i, _)| i)
    };
    let order: Vec<_> = new.iter().skip(1).filter_map(|n| previous(n)).collect();
    let reordered = order.windows(2).any(|w| w[0] > w[1]);
    for (layer, title) in new.iter().enumerate().skip(1) {
        let index = previous(title);
        let mut section = Vec::new();
        let mut current = Set::base(after);
        if let Some(i) = index {
            current = Set {
                layout: before,
                index: i,
            };
            difference(&mut section, "Name", &old[i], title);
            if reordered && i != layer {
                difference(
                    &mut section,
                    "Set order",
                    &i.to_string(),
                    &layer.to_string(),
                );
            }
        }
        let shortcut = |l: &Layout, i: usize| switch_text(l.switch(i).unwrap(), "this set");
        difference(
            &mut section,
            "Switch shortcut",
            &index.map_or_else(|| "No set".to_owned(), |i| shortcut(before, i)),
            &shortcut(after, layer),
        );
        inputs(
            &mut section,
            current,
            Set {
                layout: after,
                index: layer,
            },
        );
        alerts(
            &mut section,
            index.and_then(|i| before.cue(i)),
            after.cue(layer).unwrap(),
            custom,
        );
        group(&mut rows, title, section);
    }
    for (i, title) in old.iter().enumerate().skip(1) {
        if new.iter().skip(1).any(|n| n.eq_ignore_ascii_case(title)) {
            continue;
        }
        let mut removed = Vec::new();
        difference(
            &mut removed,
            "Action set",
            &switch_text(before.switch(i).unwrap(), "this set"),
            "Remove this set",
        );
        group(&mut rows, title, removed);
    }
    if rows.len() == preamble {
        rows.push(item("No changes to active controls", "", LineKind::Heading));
        rows.push(item(
            "Layout",
            "The active controls already match this draft.",
            LineKind::Control,
        ));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Binding;
    fn button(output: u8) -> Binding {
        Binding {
            output,
            ..Default::default()
        }
    }
    fn pairs(rows: &[ReviewLine]) -> Vec<(&str, &str, &str)> {
        rows.iter()
            .filter_map(|r| Some((r.title.as_str(), r.before.as_deref()?, r.detail.as_str())))
            .collect()
    }

    #[test]
    fn base_edits_are_compared_once_against_the_actual_draft() {
        let mut draft = Layout::default();
        draft.add_layer("Precision", 15, false, 250).unwrap();
        draft.add_layer("Drive", 16, true, 0).unwrap();
        draft.set_digital(0, 0, button(2));
        let mut p = Proposal::copy("Example", &draft);
        p.layout.set_digital(0, 0, button(3));
        p.layout.set_digital(0, 46, button(3)); // directional while stick is analog
        p.layout.set_digital(0, 16, button(4)); // consumed switch
        let report = changes(&draft, &p, false);
        assert_eq!(pairs(&report), [("A", "Xbox B", "Xbox X")]);
        p.layout.set_digital(1, 1, button(4));
        let report = changes(&draft, &p, false);
        assert_eq!(
            pairs(&report),
            [("A", "Xbox B", "Xbox X"), ("B", "Xbox B", "Xbox Y")]
        );
        assert_eq!(pairs(&changes(&p.layout, &p, false)).len(), 0);
    }
    #[test]
    fn additions_removals_and_warned_controls_are_never_silent() {
        let mut draft = Layout::default();
        draft.add_layer("Photo", 16, true, 0).unwrap();
        let mut p = Proposal::copy("New", &Layout::default());
        p.warnings.push("Check calibration".into());
        let i = p.layout.add_layer("Aim", 8, false, 250).unwrap();
        p.layout
            .set_digital(i, 15, button(crate::actions::index("mouse-left").unwrap()));
        p.layout.set_reduction(47).unwrap();
        let report = changes(&draft, &p, false);
        assert_eq!(report[0].kind, LineKind::Note);
        assert!(report[0].detail.contains("keyboard"));
        assert_eq!(report[1].detail, "Check calibration");
        assert!(report.iter().any(|r| r.title == "Photo"));
        assert!(report.iter().any(|r| r.title == "Aim"));
        let result = pairs(&report);
        assert!(result.contains(&("Game vibration", "100%", "53%")));
        assert!(result.iter().any(|(t, prev, after)| *t == "Switch shortcut"
            && *prev == "No set"
            && after.contains("250 ms")));
        assert!(
            result
                .iter()
                .any(|(t, _, v)| *t == "Action set" && v.contains("Remove"))
        );
        assert!(result.iter().any(|(t, _, _)| *t == "Right paddle R4"));
    }
    #[test]
    fn consent_changes_sound_comparison_without_exposing_paths_or_hashes() {
        let mut draft = Layout::default();
        let i = draft.add_layer("Photo", 16, true, 0).unwrap();
        let mut cue = Cue {
            on_sound: feedback::BUILTIN_SOUND.into(),
            ..Default::default()
        };
        draft.set_cue(i, cue.clone()).unwrap();
        let mut p = Proposal::copy("New", &draft);
        cue.on_sound = "c".repeat(64);
        p.layout.set_cue(i, cue).unwrap();
        assert!(pairs(&changes(&draft, &p, false)).is_empty());
        assert_eq!(
            pairs(&changes(&draft, &p, true)),
            [("Sound on", "Built-in chime", "Custom sound")]
        );
    }
}
