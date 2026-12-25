//! Search the buttons of this game and set by name or by what they do. Each
//! result opens that exact part, such as a soft pull or a swipe up.
use super::*;
use crate::ui::Found;
use padrelay::{axis, layout::INPUTS};

struct Entry {
    row: Found,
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

fn catalog(l: &Layout, layer: usize, filter: &str) -> Vec<Found> {
    let query = key(filter.trim());
    let names = l.names();
    let stock = Layout::default();
    let reference = if layer == 0 { &stock } else { l };
    let mut matches = Vec::new();
    let mut add =
        |id: usize, title: String, does: String, changed: bool, shortcut: bool, aliases: &str| {
            let other = format!(
                "{does} {aliases} {} {}",
                if changed { "changed remapped" } else { "" },
                if shortcut { "button set shortcut" } else { "" }
            );
            if let Some(rank) = rank(aliases, &title, &other, &query) {
                matches.push(Entry {
                    row: Found {
                        id: id as i32,
                        title: title.into(),
                        does: does.into(),
                        changed: changed || shortcut,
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
        let mut output = l.app(layer, id).map_or_else(
            || padrelay::labels::binding_name(binding),
            |target| format!("Open {}", target.label()),
        );
        let mut shortcut = false;
        for (i, set) in names.iter().enumerate().skip(1) {
            let Some(s) = l.switch(i) else { continue };
            if s.source == id || s.second == Some(id) {
                if !shortcut && (reserved || binding.output == 0) {
                    output.clear();
                }
                if !output.is_empty() {
                    output.push_str(", ");
                }
                output.push_str(&format!("turns on {set}"));
                shortcut = true;
            }
        }
        let mut aliases = INPUTS[id].to_string();
        match id {
            6 | 22 => aliases.push_str(" left press"),
            7 | 23 => aliases.push_str(" right press"),
            4 => aliases.push_str(" lb left bumper"),
            5 => aliases.push_str(" rb right bumper"),
            24 => aliases.push_str(" lt left trigger"),
            25 => aliases.push_str(" rt right trigger"),
            8 => aliases.push_str(" select"),
            10 if !reserved => aliases
                .push_str(" home center open padrelay app launcher overlay big picture game bar"),
            15..=18 => aliases.push_str(" paddle rear back"),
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
            name.into(),
            output,
            !reserved
                && (binding != reference.digital(0, id)
                    || l.app(layer, id) != reference.app(0, id)),
            shortcut,
            &aliases,
        );
    }
    for i in 0..axis::N {
        let a = l.axis(layer, i);
        let title = [
            "Left stick, moving",
            "Right stick, moving",
            "L2 pull",
            "R2 pull",
            "Left trackpad, swiping",
            "Right trackpad, swiping",
            "Gyro",
        ][i];
        let aliases = if i == 6 {
            "motion tilt aim"
        } else if matches!(i, 2 | 3) {
            "left right trigger analog travel"
        } else {
            "movement dpad direction move"
        };
        add(
            NAMES.len() + i,
            title.into(),
            a.target.label().into(),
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
        w.set_found(model(
            catalog(&self.book.profile().layout, self.layer, query).into_iter(),
        ));
    }

    /// The search field sits above the full list.
    pub(super) fn find_controls(&self, w: &App) {
        if w.get_testing() || w.get_creating() {
            return;
        }
        self.close_panel(w);
        w.set_find_text("".into());
        w.set_list(1);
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
        for term in ["open padrelay", "steam overlay", "game bar", "open app"] {
            assert_eq!(catalog(&l, 0, term)[0].id, 10);
        }
        assert_eq!(catalog(&l, 0, "rear L5")[0].id, 18);
        assert_eq!(catalog(&l, 0, "d-pad left")[0].id, 13);
        assert_eq!(catalog(&l, 0, "left stick touch")[0].id, 26);
        assert_eq!(catalog(&l, 0, "Soft L2")[0].id, 24);
        assert_eq!(catalog(&l, 0, "full pull right")[0].id, 23);
        assert_eq!(catalog(&l, 0, "gyro")[0].id, 54);
        assert_eq!(catalog(&l, 0, "left stick moving")[0].id, 48);
        assert!(catalog(&l, 0, "changed").is_empty());
        assert!(catalog(&l, 0, "left stick up").is_empty());
        let mut axis = l.axis(0, 0);
        axis.target = axis::Target::DPad;
        l.set_axis(0, 0, axis).unwrap();
        assert_eq!(catalog(&l, 0, "left stick up")[0].id, 40);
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
        assert_eq!(catalog(&l, n, "keyboard turbo")[0].id, 16);
        assert_eq!(catalog(&l, n, "changed").len(), 1);
        let row = &catalog(&l, n, "flight")[0];
        assert_eq!(row.id, 8);
        assert_eq!(row.does, "turns on Flight");
    }
}
