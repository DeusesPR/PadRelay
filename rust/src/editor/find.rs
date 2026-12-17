//! Search the selected profile and set on demand, without doing any work
//! in the controller polling loop. Each result opens the exact binding.
use super::*;
use crate::ui::ControlRow;
use padrelay::{axis, layout::INPUTS};

struct Entry {
    row: ControlRow,
    rank: u8,
}

fn key(s: &str) -> String {
    s.to_lowercase()
        .replace(['-', '_', '/', '·', '+'], " ")
        .replace("d pad", "dpad")
}

fn rank(name: &str, title: &str, other: &str, query: &str) -> Option<u8> {
    let name = key(name);
    let title = key(title);
    if query.is_empty() || query == name || query == title {
        return Some(0);
    }
    let words = format!("{name} {title} {}", key(other));
    if !query.split_whitespace().all(|term| words.contains(term)) {
        return None;
    }
    Some(if name.starts_with(query) || title.starts_with(query) {
        1
    } else if name.contains(query) || title.contains(query) {
        2
    } else {
        3
    })
}

fn digital_title(id: usize) -> String {
    let part = match id {
        0..=3 | 8..=10 | 19 => return format!("{} button", NAMES[id]),
        6 | 7 | 20 | 21 => "click",
        22 | 23 => "full pull",
        24 | 25 => "soft pull",
        26 | 27 | 30 | 31 => "touch",
        32..=47 => ["up", "down", "left", "right"][id % 4],
        28 | 29 => return format!("{} touch", NAMES[id]),
        _ => return map::control_name(id).into(),
    };
    let name = axis::LABELS[axis::source_axis(id).unwrap()];
    format!("{name} {part}")
}

fn catalog(l: &Layout, layer: usize, filter: &str) -> Vec<ControlRow> {
    let query = key(filter.trim());
    let names = l.names();
    let stock = Layout::default();
    let reference = if layer == 0 { &stock } else { l };
    let mut matches = Vec::new();
    let mut add = |id: usize,
                   name: &str,
                   title: String,
                   mapping: String,
                   changed: bool,
                   shortcut: bool,
                   extra: &str| {
        let other = format!(
            "{mapping} {extra} {} {}",
            if changed { "changed remapped" } else { "" },
            if shortcut { "switch shortcut" } else { "" }
        );
        if let Some(rank) = rank(name, &title, &other, &query) {
            matches.push(Entry {
                row: ControlRow {
                    id: id as i32,
                    code: name.into(),
                    title: title.into(),
                    mapping: mapping.into(),
                    modified: changed,
                    shortcut,
                },
                rank,
            });
        }
    };
    for (id, &name) in NAMES.iter().enumerate() {
        if id >= 32
            && !l
                .axis(layer, axis::source_axis(id).unwrap())
                .target
                .directional()
        {
            continue;
        }
        let binding = l.digital(layer, id);
        let reserved = l.reserves_button(id);
        let mut output = binding_text(binding);
        let mut shortcut = false;
        for (i, set) in names.iter().enumerate().skip(1) {
            let Some(s) = l.switch(i) else { continue };
            if s.source == id || s.second == Some(id) {
                if !shortcut && (reserved || binding.output == 0) {
                    output.clear();
                }
                if !output.is_empty() {
                    output.push_str("  ·  ");
                }
                output.push_str(&switch_text(s, set));
                shortcut = true;
            }
        }
        let mut aliases = INPUTS[id].to_string();
        match id {
            8 => aliases.push_str(" select"),
            10 => aliases.push_str(" home"),
            15..=18 => aliases.push_str(" rear back"),
            19 => aliases.push_str(" qam quick access"),
            _ => {}
        }
        if !reserved {
            for out in [binding.output, binding.also] {
                if out >= actions::KEYBOARD {
                    aliases.push_str(" keyboard ");
                    aliases.push_str(actions::IDS[out as usize]);
                }
            }
        }
        add(
            id,
            name,
            digital_title(id),
            output,
            !reserved && binding != reference.digital(0, id),
            shortcut,
            &aliases,
        );
    }
    for (i, label) in axis::LABELS.iter().enumerate() {
        let a = l.axis(layer, i);
        let name = ["LS", "RS", "L2", "R2", "L pad", "R pad", "Gyro"][i];
        let part = match i {
            2 | 3 => "travel",
            6 => "aim",
            _ => "movement",
        };
        let mut output = a.target.label().to_owned();
        if a.target != axis::Target::Off {
            if i == 6 && !a.activation.is_always() {
                output.push_str("  ·  ");
                output.push_str(&a.activation.summary());
            }
            output.push_str(&format!(
                "  ·  {}% sensitivity  ·  {}",
                a.sensitivity,
                a.deadzone_text(i)
            ));
        }
        let aliases = if i == 6 {
            "motion activation tilt shortcut aim"
        } else if matches!(i, 2 | 3) {
            "threshold pull analog"
        } else {
            "axis dpad direction move"
        };
        add(
            NAMES.len() + i,
            name,
            format!("{label} {part}"),
            output,
            map::visible_axes(a, i) != map::visible_axes(reference.axis(0, i), i),
            false,
            aliases,
        );
    }
    matches.sort_by_key(|entry| entry.rank);
    matches.into_iter().map(|entry| entry.row).collect()
}

impl Editor {
    pub(super) fn filter_controls(&self, w: &App, query: &str) {
        w.set_control_rows(model(
            catalog(&self.book.profile().layout, self.layer, query).into_iter(),
        ));
    }

    pub(super) fn find_controls(&self, w: &App) {
        if w.get_playing() || w.get_testing() || w.get_creating() {
            return;
        }
        w.set_capturing(false);
        w.set_listening(false);
        self.filter_controls(w, "");
        w.set_page("find".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_specific_controls_and_only_enabled_directions() {
        let mut l = Layout::default();
        assert_eq!(catalog(&l, 0, "").len(), 32 + axis::N);
        assert_eq!(catalog(&l, 0, "L4")[0].id, 16);
        assert_eq!(catalog(&l, 0, "rear L5")[0].id, 18);
        assert_eq!(catalog(&l, 0, "d-pad left")[0].id, 13);
        assert_eq!(catalog(&l, 0, "left stick touch")[0].id, 26);
        assert_eq!(catalog(&l, 0, "Soft L2")[0].id, 24);
        assert_eq!(catalog(&l, 0, "full pull right")[0].id, 23);
        assert_eq!(catalog(&l, 0, "gyro")[0].id, 54);
        assert_eq!(catalog(&l, 0, "left stick movement")[0].id, 48);
        assert!(catalog(&l, 0, "changed").is_empty());
        assert!(catalog(&l, 0, "LS up").is_empty());
        let mut axis = l.axis(0, 0);
        axis.target = axis::Target::DPad;
        l.set_axis(0, 0, axis).unwrap();
        assert_eq!(catalog(&l, 0, "LS up")[0].id, 40);
        assert_eq!(catalog(&l, 0, "").len(), 36 + axis::N);
    }

    #[test]
    fn search_respects_the_active_layer_and_ignores_consumed_bindings() {
        let mut l = Layout::default();
        let n = l.add_layer("Flight", 8, false, 0).unwrap();
        l.set_digital(
            0,
            8,
            Binding {
                output: actions::KEYBOARD,
                ..Default::default()
            },
        );
        l.set_digital(
            n,
            16,
            Binding {
                output: 3,
                also: actions::KEYBOARD,
                mode: Mode::Rapid,
                rate: 12,
                ..Default::default()
            },
        );
        assert!(catalog(&l, 0, "keyboard").is_empty());
        assert_eq!(catalog(&l, n, "keyboard rapid")[0].id, 16);
        assert_eq!(catalog(&l, n, "changed").len(), 1);
        let row = &catalog(&l, n, "flight")[0];
        assert!(row.shortcut);
        assert_eq!(row.id, 8);
        assert!(!row.modified);
    }
}
