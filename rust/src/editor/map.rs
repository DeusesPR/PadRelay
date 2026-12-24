//! Combine each control's movement, press, touch and directions on the map.
//! Hidden subpages are excluded from both indicators and their descriptions.
use super::*;
use padrelay::axis::{self, Axis, Target};
use slint::Model;

pub(super) fn members(id: usize, separated: bool) -> u64 {
    let extra = match id {
        6 => (1 << 26) | (15 << 40),
        7 => (1 << 27) | (15 << 44),
        21 => (1 << 30) | (15 << 32),
        20 => (1 << 31) | (15 << 36),
        22 | 23 if !separated => 1 << (id + 2),
        _ => 0,
    };
    (1 << id) | extra
}

pub(super) fn visible_axes(mut a: Axis, i: usize) -> Axis {
    // Imported layouts may spell out the default threshold, or remember
    // sensitivity for an output that's currently off.
    if a.target == Target::Off {
        a = Axis {
            target: a.target,
            threshold: a.threshold,
            soft: a.soft,
            ..Axis::stock(i)
        };
    }
    if matches!(i, 4 | 5) && !a.target.directional() {
        a.threshold = 0;
    }
    a.soft = a.soft_threshold();
    a
}

fn active_members(l: &Layout, layer: usize, id: usize, separated: bool) -> u64 {
    let mask = members(id, separated);
    if mask.count_ones() == 1 || id >= 22 {
        return mask;
    }
    let side = axis::source_axis(id).unwrap();
    if l.axis(layer, side).target.directional() {
        mask
    } else {
        mask & 0xffff_ffff
    }
}

fn changed(l: &Layout, layer: usize, id: usize, reference: &Layout, mut mask: u64) -> bool {
    if id < 24
        && let Some(i) = axis::source_axis(id)
        && visible_axes(l.axis(layer, i), i) != visible_axes(reference.axis(0, i), i)
    {
        return true;
    }
    while mask != 0 {
        let source = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        if !l.reserves_button(source) && l.digital(layer, source) != reference.digital(0, source) {
            return true;
        }
    }
    false
}

pub(super) use padrelay::labels::control_name;

fn summary(l: &Layout, layer: usize, id: usize, mask: u64) -> String {
    if let Some(i) = axis::source_axis(id).filter(|_| id < 24) {
        let a = l.axis(layer, i);
        let mut parts = vec![];
        if a.target != Target::Off && !(matches!(i, 2 | 3) && l.reserves_button(id)) {
            parts.push(a.target.label().to_owned());
        }
        let mut sub = mask & 0xffff_ffff;
        while sub != 0 {
            let source = sub.trailing_zeros() as usize;
            sub &= sub - 1;
            let action = l.digital(layer, source);
            if action.output != 0 {
                let part = match source {
                    22 | 23 => "Full",
                    24 | 25 => "Soft",
                    26..=31 => "Touch",
                    _ => "Click",
                };
                parts.push(format!("{part}  {}", binding_text(action)));
            }
        }
        if !parts.is_empty() {
            return parts.join("  ·  ");
        }
    }
    binding_text(l.digital(layer, id))
}

/// Sign chooses the column, magnitude gives the one-based row in zoomed
/// views. Keep the physical left/right reversal of the rear photograph.
fn column_row(front: bool, stages: bool, id: usize) -> i32 {
    let (left, right): (&[usize], &[usize]) = if front {
        (
            &[4, 8, 11, 13, 14, 12, 6, 21, 19],
            &[5, 9, 10, 3, 2, 1, 0, 7, 20],
        )
    } else if stages {
        (&[5, 23, 25, 15, 29, 17], &[4, 22, 24, 16, 28, 18])
    } else {
        (&[5, 23, 15, 29, 17], &[4, 22, 16, 28, 18])
    };
    if let Some(n) = left.iter().position(|i| *i == id) {
        -(n as i32) - 1
    } else {
        right
            .iter()
            .position(|i| *i == id)
            .map_or(0, |n| n as i32 + 1)
    }
}

/// The action in as few letters as possible, for a label on the photo.
fn short(action: &str) -> String {
    let main = action.split("  ·  ").next().unwrap_or(action);
    // The inspector has the exact timing. A label only has room for "X · Rapid".
    let end = main
        .find(" · ")
        .and_then(|at| Some(at + main[at..].find(|c: char| c.is_ascii_digit())?))
        .unwrap_or(main.len());
    main[..end]
        .trim_end()
        .replace("Xbox ", "")
        .replace("Key ", "")
}

fn point(
    l: &Layout,
    reference: &Layout,
    names: &[String],
    layer: usize,
    id: usize,
    separated: bool,
    pressed: u64,
) -> Point {
    let mask = active_members(l, layer, id, separated);
    let different = changed(l, layer, id, reference, mask);
    let switch = (1..l.layer_count()).find(|&n| l.switch(n).is_some_and(|s| s.mask() & mask != 0));
    let mut label = summary(l, layer, id, mask);
    let description = if let Some(n) = switch {
        let s = l.switch(n).unwrap();
        let mut text = switch_text(s, &names[n]);
        if s.hold_ms > 0 && s.second.is_none() && s.source == id && l.digital(layer, id).output != 0
        {
            text.push_str(&format!("  ·  Tap for {label}"));
        }
        label = format!("Switch to {}", names[n]);
        text
    } else {
        format!("{}  →  {label}", control_name(id))
    };
    Point {
        id: id as i32,
        note: if different && switch.is_none() {
            short(&label).into()
        } else {
            Default::default()
        },
        name: match id {
            28 => "L grip",
            29 => "R grip",
            24 => "L soft",
            25 => "R soft",
            _ => NAMES[id],
        }
        .into(),
        label: if matches!(id, 6 | 7)
            && switch.is_none()
            && l.axis(layer, id - 6).target == Axis::stock(id - 6).target
            && l.digital(layer, id)
                == (Binding {
                    output: id as u8 + 1,
                    ..Binding::default()
                })
            && l.digital(layer, id + 20).output == 0
        {
            format!("Xbox {} + click", NAMES[id]).into()
        } else {
            label.into()
        },
        long_name: match id {
            0 => "A button",
            1 => "B button",
            2 => "X button",
            3 => "Y button",
            8 => "View button",
            9 => "Menu button",
            10 => "Steam button",
            19 => "Quick access",
            _ => control_name(id),
        }
        .into(),
        lit: mask & pressed != 0,
        changed: different,
        switcher: switch.is_some(),
        description: description.into(),
        ..Default::default()
    }
}

/// Practice is independent of the editor, the profile store and the
/// hardware relay. Use the same mapper and control geometry as Edit.
pub(crate) fn practice(w: &App, paddle: usize, output: u8, test: bool) {
    if w.get_page() != "practice" || !(15..=18).contains(&paddle) || output > 4 {
        return;
    }
    let stock = Layout::default();
    let mut draft = stock.clone();
    draft.set_binding(
        0,
        paddle,
        Binding {
            output,
            ..Default::default()
        },
    );
    let pressed = if test && output != 0 { 1 << paddle } else { 0 };
    let result = if pressed == 0 {
        ""
    } else {
        let mut mapper = Mapper::new(&draft, Default::default());
        let sample = mapper.update(&Default::default(), pressed, 0);
        let button = sample.buttons.trailing_zeros() as usize;
        OUTPUT.get(button).copied().unwrap_or("")
    };
    let names = draft.names();
    let points = model(REAR.iter().enumerate().map(|(i, &(id, x, y))| {
        let mut p = point(&draft, &stock, &names, 0, id, false, pressed);
        p.rank = column_row(false, false, id);
        p.cap = photo::cap(false, i);
        p.cx = x as f32;
        p.cy = y as f32;
        p
    }));
    w.set_practice_points(points);
    w.set_practice_result(result.into());
}

/// Change rows in place. A new model would rebuild the buttons, and the keyboard
/// focus would go with the old ones.
fn keep_rows(model: ModelRc<Point>, rows: Vec<Point>) -> ModelRc<Point> {
    if model.row_count() != rows.len() {
        return Rc::new(VecModel::from(rows)).into();
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
    model
}

impl Editor {
    fn points(
        &self,
        layer: usize,
        items: &[(usize, i32, i32)],
        separated: bool,
        lights: u64,
    ) -> (Vec<Point>, SharedString) {
        let layout = &self.book.profile().layout;
        let names = layout.names();
        let stock;
        let reference = if layer == 0 {
            stock = Layout::default();
            &stock
        } else {
            layout
        };
        let mut changes = vec![];
        let mut switches = vec![];
        let front = items == FRONT;
        let rows = items.iter().enumerate().map(|(index, &(id, x, y))| {
            let mut p = point(layout, reference, &names, layer, id, separated, lights);
            p.rank = column_row(front, separated, id);
            p.cap = photo::cap(front, index);
            p.cx = x as f32;
            p.cy = y as f32;
            if !matches!(id, 24 | 25) || separated {
                if p.changed {
                    changes.push(NAMES[id]);
                }
                if p.switcher {
                    switches.push(NAMES[id]);
                }
            }
            p
        });
        let data = rows.collect();
        let mut parts = vec![];
        if !changes.is_empty() {
            let label = if layer == 0 { "custom" } else { "vs Base" };
            let names = if changes.len() <= 3 {
                format!(" ({})", changes.join(", "))
            } else {
                String::new()
            };
            parts.push(format!("●  {} {label}{names}", changes.len()));
        }
        if !switches.is_empty() {
            parts.push(format!("◆  Switch with {}", switches.join(", ")));
        }
        if parts.is_empty() {
            parts.push(
                if layer > 0 {
                    "Same as Base controls"
                } else if items == FRONT {
                    "Select a control to edit"
                } else {
                    "Select a paddle, grip or trigger"
                }
                .into(),
            );
        }
        (data, parts.join("     ").into())
    }
    pub(super) fn map(&self, w: &App) {
        let testing = w.get_testing();
        let layer = if testing {
            self.preview.layer
        } else {
            self.layer
        };
        let lights = if testing {
            self.preview.lights()
        } else {
            self.live.lit
        };
        let (front, a) = self.points(layer, &FRONT, false, lights);
        let (rear, b) = self.points(layer, &REAR, testing || w.get_creating(), lights);
        self.point_live(w);
        w.set_front(keep_rows(w.get_front(), front));
        w.set_rear(keep_rows(w.get_rear(), rear));
        w.set_paddles(((lights >> 15) & 15) as i32);
        w.set_front_summary(if testing {
            "Click to hold or release a control".into()
        } else {
            a
        });
        w.set_rear_summary(if testing {
            "Click a paddle, grip or trigger".into()
        } else {
            b
        });
    }
    // Input edges change a handful of lights. Preserve keyboard focus and
    // hover by keeping the same model until a mapping actually changes.
    pub(super) fn light(&self, w: &App, mask: u64, lights: u64) {
        let stages = w.get_testing() || w.get_creating();
        if mask & (15 << 15) != 0 {
            w.set_paddles(((lights >> 15) & 15) as i32);
        }
        for (display, coords) in [
            (w.get_front(), FRONT.as_slice()),
            (w.get_rear(), REAR.as_slice()),
        ] {
            for (i, &(id, _, _)) in coords.iter().enumerate() {
                let group = members(id, stages);
                if group & mask == 0 {
                    continue;
                }
                let Some(mut p) = display.row_data(i) else {
                    continue;
                };
                let lit = lights & group != 0;
                if p.lit != lit {
                    p.lit = lit;
                    display.set_row_data(i, p);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detailed_rows_each_occupy_one_visible_slot() {
        for (items, stages, rows) in [
            (FRONT.as_slice(), false, 9),
            (REAR.as_slice(), false, 5),
            (REAR.as_slice(), true, 6),
        ] {
            let mut slots = items
                .iter()
                .filter(|(i, _, _)| stages || !matches!(i, 24 | 25))
                .map(|(i, _, _)| column_row(items == FRONT, stages, *i))
                .collect::<Vec<_>>();
            slots.sort_unstable();
            assert_eq!(slots, (-rows..=-1).chain(1..=rows).collect::<Vec<_>>());
        }
    }

    fn inspect(l: &Layout, layer: usize, id: usize) -> Point {
        let stock = Layout::default();
        point(
            l,
            if layer == 0 { &stock } else { l },
            &l.names(),
            layer,
            id,
            false,
            0,
        )
    }
    #[test]
    fn notes_keep_the_action_and_leave_out_its_timing() {
        for (action, note) in [
            ("Xbox X · Rapid 10/s", "X · Rapid"),
            ("Ctrl + Key 1 · Toggle", "Ctrl + 1 · Toggle"),
            ("Key F5  ·  Switch to Driving", "F5"),
        ] {
            assert_eq!(short(action), note);
        }
    }

    #[test]
    fn hidden_directions_and_shortcuts_do_not_add_false_dots() {
        let mut l = Layout::default();
        for id in 0..24 {
            assert!(!inspect(&l, 0, id).changed);
        }
        l.set_digital(
            0,
            32,
            Binding {
                output: 2,
                ..Default::default()
            },
        );
        l.set_digital(
            0,
            46,
            Binding {
                output: 3,
                ..Default::default()
            },
        );
        l.add_layer("Flight", 10, false, 0).unwrap();
        assert!(inspect(&l, 0, 10).switcher && inspect(&l, 0, 10).note.is_empty());
        assert!(!inspect(&l, 0, 10).changed);
        assert!(!inspect(&l, 0, 21).changed);
        assert!(!inspect(&l, 0, 7).changed);
        let mut a = l.axis(1, 4);
        a.target = Target::DPad;
        l.set_axis(1, 4, a).unwrap();
        assert!(inspect(&l, 1, 21).changed);
        assert!(!inspect(&l, 0, 21).changed);
    }
    #[test]
    fn grouped_switch_roles_and_partial_pulls_match_the_inspector() {
        let mut l = Layout::default();
        l.add_layer("Zoom", 26, false, 0).unwrap();
        assert!(inspect(&l, 0, 6).switcher);
        assert!(!inspect(&l, 0, 6).changed);
        l.set_digital(
            0,
            25,
            Binding {
                output: 1,
                ..Default::default()
            },
        );
        let rt = inspect(&l, 0, 23);
        assert!(rt.changed && rt.description.contains("Xbox A") && rt.note == "RT");
        assert!(inspect(&l, 0, 22).note.is_empty());
        assert!(!inspect(&l, 1, 23).changed);
        let mut a = l.axis(1, 2);
        a.soft = 15;
        l.set_axis(1, 2, a).unwrap();
        assert!(!inspect(&l, 1, 22).changed);
        a.soft = 10;
        l.set_axis(1, 2, a).unwrap();
        assert!(inspect(&l, 1, 22).changed);
    }
}
