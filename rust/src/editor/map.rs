//! What each button does, for the pictures and the lists beside them. A stick,
//! a trackpad or a trigger counts as one button with all of its parts.
use super::*;
use crate::ui::Control;
use padrelay::axis::{self, Axis, Target};
use padrelay::labels::{binding_name, control_name};
use slint::Model;

/// The gyro follows the numbered inputs and the six other movements.
pub(super) const GYRO: usize = NAMES.len() + 6;
/// The lists start with the back, which people change the most.
const ORDER: [usize; 27] = [
    16, 18, 15, 17, 28, 29, 0, 1, 2, 3, 4, 5, 22, 23, 11, 12, 13, 14, 6, 7, 21, 20, GYRO, 8, 9, 10,
    19,
];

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

/// A button set and what "normal" means for it: the usual Xbox buttons for
/// the main one, and the main one for every other.
struct Sheet<'a> {
    layout: &'a Layout,
    reference: &'a Layout,
    names: &'a [String],
    layer: usize,
}

impl Sheet<'_> {
    fn moved(&self, i: usize) -> bool {
        visible_axes(self.layout.axis(self.layer, i), i)
            != visible_axes(self.reference.axis(0, i), i)
    }

    fn pressed_changed(&self, id: usize) -> bool {
        !self.layout.reserves_button(id)
            && (self.layout.digital(self.layer, id) != self.reference.digital(0, id)
                || self.layout.app(self.layer, id) != self.reference.app(0, id))
    }

    fn changed(&self, id: usize, mut mask: u64) -> bool {
        if id == GYRO {
            return self.moved(6);
        }
        if id < 24 && axis::source_axis(id).is_some_and(|i| self.moved(i)) {
            return true;
        }
        while mask != 0 {
            let source = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if self.pressed_changed(source) {
                return true;
            }
        }
        false
    }

    fn switch(&self, mask: u64) -> Option<usize> {
        (1..self.layout.layer_count())
            .find(|&n| self.layout.switch(n).is_some_and(|s| s.mask() & mask != 0))
    }

    /// Movement first, then the presses that add to it.
    fn does(&self, id: usize) -> String {
        let l = self.layout;
        if id == GYRO {
            return l.axis(self.layer, 6).target.label().into();
        }
        if l.reserves_button(id)
            && let Some(n) = l.switch_for(id)
        {
            return format!("Turns on {}", self.names[n]);
        }
        if let Some(app) = l.app(self.layer, id) {
            return format!("Open {}", app.label());
        }
        let Some(i) = axis::source_axis(id).filter(|_| id < 24) else {
            return binding_name(l.digital(self.layer, id));
        };
        let target = l.axis(self.layer, i).target;
        let mut parts = vec![];
        if target != Target::Off {
            parts.push(target.label().to_owned());
        }
        let trigger = matches!(i, 2 | 3);
        // The usual click goes without saying.
        let click = l.digital(self.layer, id);
        let usual = matches!(id, 6 | 7)
            && target != Target::Off
            && click == Layout::default().digital(0, id);
        if click.output != 0 && !usual {
            parts.push(if trigger && target != Target::Off {
                format!("full pull {}", binding_name(click))
            } else {
                binding_name(click)
            });
        }
        let other = if trigger { id + 2 } else { TOUCHES[i] };
        let light = l.digital(self.layer, other);
        if light.output != 0 && !l.reserves_button(other) {
            parts.push(format!(
                "{} {}",
                if trigger { "soft pull" } else { "touch" },
                binding_name(light)
            ));
        }
        if parts.is_empty() {
            "Off".into()
        } else {
            parts.join(", ")
        }
    }

    fn control(&self, id: usize) -> Control {
        let (name, about) = if id == GYRO {
            ("Gyro", "Aim by tilting the controller")
        } else {
            (control_name(id), about(id))
        };
        let mask = if id < NAMES.len() {
            active_members(self.layout, self.layer, id, false)
        } else {
            0
        };
        Control {
            name: name.into(),
            about: about.into(),
            does: self.does(id).into(),
            changed: self.changed(id, mask) || self.switch(mask).is_some(),
        }
    }

    fn point(&self, id: usize, separated: bool, pressed: u64) -> Point {
        let mask = active_members(self.layout, self.layer, id, separated);
        let changed = self.changed(id, mask);
        let switch = self.switch(mask);
        let does = self.does(id);
        let mut description = format!("{}, {does}", control_name(id));
        if let Some(n) = switch {
            description.push_str(". ");
            description.push_str(&switch_text(self.layout.switch(n).unwrap(), &self.names[n]));
        }
        Point {
            id: id as i32,
            note: match switch {
                _ if changed => does.into(),
                Some(n) => self.names[n].as_str().into(),
                None => Default::default(),
            },
            lit: mask & pressed != 0,
            changed,
            switcher: switch.is_some(),
            description: description.into(),
            ..Default::default()
        }
    }
}

const TOUCHES: [usize; 6] = [26, 27, 24, 25, 30, 31];

fn about(id: usize) -> &'static str {
    match id {
        0 => "Bottom face button",
        1 => "Right face button",
        2 => "Left face button",
        3 => "Top face button",
        4 => "Left bumper",
        5 => "Right bumper",
        6 | 7 => "Move it or click it",
        8 => "Small button on the left",
        9 => "Small button on the right",
        10 => "Center button",
        11..=14 => "Direction pad",
        15 => "Upper right paddle on the back",
        16 => "Upper left paddle on the back",
        17 => "Lower right paddle on the back",
        18 => "Lower left paddle on the back",
        19 => "The … button",
        20 | 21 => "Swipe it or click it",
        22 => "Left trigger",
        23 => "Right trigger",
        28 => "Where your left hand holds it",
        29 => "Where your right hand holds it",
        _ => "",
    }
}

/// What a change just did, for the message at the top.
pub(super) fn now(l: &Layout, layer: usize, id: usize) -> String {
    let b = l.digital(layer, id);
    if matches!(
        (b.output, b.also),
        actions::STEAM_OVERLAY | actions::GAME_BAR
    ) || b.output == EDITOR
    {
        format!("{} → {}", NAMES[id], binding_name(b))
    } else if b.output == 0 {
        format!("{} does nothing now", NAMES[id])
    } else {
        format!("{} is now {}", NAMES[id], binding_name(b))
    }
}

pub(super) fn now_moves(index: usize, target: Target) -> String {
    let name = [
        "Left stick",
        "Right stick",
        "L2",
        "R2",
        "Left trackpad",
        "Right trackpad",
        "The gyro",
    ][index];
    match target {
        Target::Off => format!("{name} moves nothing now"),
        Target::LeftTrigger | Target::RightTrigger => format!("{name} is now {}", target.label()),
        Target::DPad | Target::ClickDPad => format!("{name} is now a D-pad"),
        _ => format!("{name} now moves the {}", target.label().to_lowercase()),
    }
}

/// How much one game's controls differ from a normal Xbox controller.
pub(super) fn changes(l: &Layout) -> String {
    let stock = Layout::default();
    let sheet = Sheet {
        layout: l,
        reference: &stock,
        names: &[],
        layer: 0,
    };
    let n = ORDER
        .into_iter()
        .filter(|&id| {
            let mask = if id < NAMES.len() {
                active_members(l, 0, id, false)
            } else {
                0
            };
            sheet.changed(id, mask)
        })
        .count();
    let buttons = match n {
        0 => String::new(),
        1 => "1 button changed".into(),
        n => format!("{n} buttons changed"),
    };
    let sets = match l.layer_count() - 1 {
        0 => String::new(),
        1 => "a second button set".into(),
        n => format!("{n} more button sets"),
    };
    match (buttons.is_empty(), sets.is_empty()) {
        (true, true) => "Nothing changed yet".into(),
        (false, true) => buttons,
        (true, false) => format!("Has {sets}"),
        (false, false) => format!("{buttons}, {sets}"),
    }
}

/// Change rows in place. A new model would rebuild the buttons, and the keyboard
/// focus would go with the old ones.
pub(super) fn keep_rows<T: Clone + PartialEq + 'static>(
    model: ModelRc<T>,
    rows: Vec<T>,
) -> ModelRc<T> {
    let Some(kept) = model.as_any().downcast_ref::<VecModel<T>>() else {
        return Rc::new(VecModel::from(rows)).into();
    };
    while kept.row_count() > rows.len() {
        kept.remove(kept.row_count() - 1);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if i >= kept.row_count() {
            kept.push(row);
        } else if kept.row_data(i).as_ref() != Some(&row) {
            kept.set_row_data(i, row);
        }
    }
    model
}

impl Editor {
    /// The names on screen. The first set has another name in the file.
    pub(super) fn set_names(&self) -> Vec<String> {
        let mut names = self.book.profile().layout.names();
        names[0] = MAIN_SET.into();
        names
    }

    pub(super) fn map(&self, w: &App) {
        let testing = w.get_testing();
        let (layer, lights) = if testing {
            (self.preview.layer, self.preview.lights())
        } else {
            (self.layer, self.live.lit)
        };
        let layout = &self.book.profile().layout;
        let stock = Layout::default();
        let sheet = Sheet {
            layout,
            reference: if layer == 0 { &stock } else { layout },
            names: &self.set_names(),
            layer,
        };
        let stages = testing || w.get_creating() || w.get_gyro_setup();
        let side = |front: bool, items: &[(usize, i32, i32)]| {
            items
                .iter()
                .enumerate()
                .map(|(i, &(id, x, y))| Point {
                    cap: photo::cap(front, i),
                    cx: x as f32,
                    cy: y as f32,
                    ..sheet.point(id, stages && !front, lights)
                })
                .collect::<Vec<_>>()
        };
        w.set_front(keep_rows(w.get_front(), side(true, &FRONT)));
        w.set_rear(keep_rows(w.get_rear(), side(false, &REAR)));
        w.set_paddles(((lights >> 15) & 15) as i32);
        let controls: Vec<_> = (0..=GYRO).map(|id| sheet.control(id)).collect();
        let changed = ORDER.iter().filter(|&&id| controls[id].changed);
        w.set_changed_rows(keep_rows(
            w.get_changed_rows(),
            changed.map(|&id| id as i32).collect(),
        ));
        w.set_every_row(keep_rows(
            w.get_every_row(),
            ORDER.map(|id| id as i32).to_vec(),
        ));
        w.set_controls(keep_rows(w.get_controls(), controls));
        w.set_gyro_on(layout.axis(layer, 6).target != Target::Off);
        w.set_can_reset(if w.get_tuning() {
            usize::try_from(w.get_axis_index()).is_ok_and(|i| i < axis::N && sheet.moved(i))
        } else {
            sheet.pressed_changed(self.source)
        });
        self.point_live(w);
    }
    // Input edges change a handful of lights. Preserve keyboard focus and
    // hover by keeping the same model until a mapping actually changes.
    pub(super) fn light(&self, w: &App, mask: u64, lights: u64) {
        let stages = w.get_testing() || w.get_creating() || w.get_gyro_setup();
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

    fn sheet<T>(l: &Layout, layer: usize, see: impl FnOnce(&Sheet) -> T) -> T {
        let stock = Layout::default();
        see(&Sheet {
            layout: l,
            reference: if layer == 0 { &stock } else { l },
            names: &l.names(),
            layer,
        })
    }
    fn inspect(l: &Layout, layer: usize, id: usize) -> Point {
        sheet(l, layer, |s| s.point(id, false, 0))
    }
    fn does(l: &Layout, layer: usize, id: usize) -> String {
        sheet(l, layer, |s| s.does(id))
    }
    fn button(output: u8) -> Binding {
        Binding {
            output,
            ..Default::default()
        }
    }

    #[test]
    fn every_button_has_a_name_and_one_place_in_the_list() {
        let stock = Layout::default();
        let mut listed = ORDER.to_vec();
        listed.sort_unstable();
        let mut drawn: Vec<_> = FRONT
            .iter()
            .chain(&REAR)
            .map(|p| p.0)
            .filter(|id| !matches!(id, 24 | 25))
            .chain([GYRO])
            .collect();
        drawn.sort_unstable();
        drawn.dedup();
        assert_eq!(listed, drawn);
        for id in ORDER {
            let c = sheet(&stock, 0, |s| s.control(id));
            assert!(
                !c.name.is_empty() && !c.about.is_empty() && !c.changed,
                "{id}"
            );
        }
        assert_eq!(does(&stock, 0, 6), "Left stick");
        assert_eq!(does(&stock, 0, 22), "LT");
        assert_eq!(does(&stock, 0, 16), "Off");
        assert_eq!(does(&stock, 0, GYRO), "Off");
        assert_eq!(changes(&stock), "Nothing changed yet");
    }

    #[test]
    fn movement_comes_first_and_the_usual_click_is_left_out() {
        let mut l = Layout::default();
        l.set_digital(0, 6, button(1));
        assert_eq!(does(&l, 0, 6), "Left stick, A");
        l.set_digital(0, 26, button(2));
        assert_eq!(does(&l, 0, 6), "Left stick, A, touch B");
        l.set_digital(0, 24, button(3));
        assert_eq!(does(&l, 0, 22), "LT, soft pull X");
        let mut pad = l.axis(0, 5);
        pad.target = Target::Mouse;
        l.set_axis(0, 5, pad).unwrap();
        l.set_digital(0, 20, button(19));
        assert_eq!(does(&l, 0, 20), "Mouse, Left click");
        assert_eq!(changes(&l), "3 buttons changed");
        l.add_layer("Flight", 10, false, 0).unwrap();
        assert_eq!(changes(&l), "3 buttons changed, a second button set");
        assert_eq!(does(&l, 0, 10), "Turns on Flight");
        assert_eq!(now(&l, 0, 6), "Left stick click is now A");
        assert_eq!(now(&l, 0, 16), "L4 does nothing now");
        assert_eq!(
            now_moves(5, Target::Mouse),
            "Right trackpad now moves the mouse"
        );
        assert_eq!(now_moves(3, Target::Off), "R2 moves nothing now");
    }

    #[test]
    fn hidden_directions_and_shortcuts_do_not_add_false_marks() {
        let mut l = Layout::default();
        for id in 0..24 {
            assert!(!inspect(&l, 0, id).changed);
        }
        l.set_digital(0, 32, button(2));
        l.set_digital(0, 46, button(3));
        l.add_layer("Flight", 10, false, 0).unwrap();
        let switch = inspect(&l, 0, 10);
        assert!(switch.switcher && !switch.changed && switch.note == "Flight");
        assert!(sheet(&l, 0, |s| s.control(10)).changed);
        assert!(!inspect(&l, 0, 21).changed);
        assert!(!inspect(&l, 0, 7).changed);
        let mut a = l.axis(1, 4);
        a.target = Target::DPad;
        l.set_axis(1, 4, a).unwrap();
        assert!(inspect(&l, 1, 21).changed);
        assert!(!inspect(&l, 0, 21).changed);
    }

    #[test]
    fn grouped_switch_roles_and_partial_pulls_match_the_panel() {
        let mut l = Layout::default();
        l.add_layer("Zoom", 26, false, 0).unwrap();
        assert!(inspect(&l, 0, 6).switcher);
        assert!(!inspect(&l, 0, 6).changed);
        assert!(inspect(&l, 0, 6).description.contains("Zoom"));
        l.set_digital(0, 25, button(1));
        let rt = inspect(&l, 0, 23);
        assert!(rt.changed && rt.note == "RT, soft pull A");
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

    #[test]
    fn rows_change_in_place() {
        let first = keep_rows(ModelRc::default(), vec![1, 2, 3]);
        let same = keep_rows(first.clone(), vec![1, 5]);
        assert!(same == first);
        assert_eq!(same.iter().collect::<Vec<_>>(), [1, 5]);
        let same = keep_rows(same, vec![1, 5, 7, 8]);
        assert!(same == first);
        assert_eq!(same.iter().collect::<Vec<_>>(), [1, 5, 7, 8]);
    }
}
