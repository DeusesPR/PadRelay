use super::*;
use padrelay::axis::{self, Axis, Curve, Target};

/// Physical button ID of the click (or full pull) for each analog control.
const MAIN: [usize; 6] = [6, 7, 22, 23, 21, 20];
const TOUCH: [usize; 6] = [26, 27, 24, 25, 30, 31];

impl Editor {
    pub(super) fn open_axis(&mut self, w: &App, index: usize) {
        if index >= axis::N || w.get_playing() || w.get_testing() || w.get_creating() {
            return;
        }
        self.close_panel(w);
        if index < MAIN.len() {
            self.source = MAIN[index];
        }
        w.set_axis_index(index as i32);
        w.set_tuning(true);
        w.set_details(true);
        self.refresh(w);
        let a = self.book.profile().layout.axis(self.layer, index);
        w.set_hint(format!("{}   →   {}", axis::LABELS[index], a.target.label()).into());
    }

    pub(super) fn digital_page(&mut self, w: &App, id: usize) {
        if id >= NAMES.len() {
            return;
        }
        self.close_panel(w);
        self.source = id;
        w.set_details(true);
        let b = self.book.profile().layout.digital(self.layer, id);
        w.set_family(family(b.output));
        w.set_advanced(b.mode as u8 > Mode::Rapid as u8 || b.also != 0);
        self.refresh(w);
        w.set_hint(if w.get_reserved().is_empty() {
            format!("{}   →   {}", NAMES[id], binding_text(b)).into()
        } else {
            "This control switches sets.".into()
        });
    }

    pub(super) fn refresh_axis(&self, w: &App) {
        let index = if w.get_tuning() {
            usize::try_from(w.get_axis_index()).ok()
        } else {
            axis::source_axis(self.source)
        };
        let Some(index) = index.filter(|&i| i < axis::N) else {
            w.set_axis_index(-1);
            return;
        };
        w.set_axis_index(index as i32);
        let l = &self.book.profile().layout;
        let a = l.axis(self.layer, index);
        let options = axis::targets(index);
        w.set_axis_label(axis::LABELS[index].into());
        w.set_targets(strings(options.iter().map(|target| target.label())));
        w.set_axis_target(options.iter().position(|t| *t == a.target).unwrap_or(0) as i32);
        w.set_axis_active(a.target != Target::Off);
        w.set_directions(if a.target.directional() {
            axis::directions(index).map_or(-1, |i| i as i32)
        } else {
            -1
        });
        w.set_axis_main(MAIN.get(index).map_or(-1, |&id| id as i32));
        w.set_axis_touch(TOUCH.get(index).map_or(-1, |&id| id as i32));
        if matches!(index, 2 | 3) {
            w.set_stage_soft(binding_text(l.digital(self.layer, TOUCH[index])).into());
            w.set_stage_full(binding_text(l.digital(self.layer, MAIN[index])).into());
        }
        w.set_values(model(
            [
                a.deadzone as i32,
                a.sensitivity as i32,
                a.soft_threshold() as i32,
                a.threshold as i32,
                a.curve as i32,
                a.invert_x as i32,
                a.invert_y as i32,
                a.activation.map_or(0, |i| i as i32 + 1),
                a.radial as i32,
                a.target.directional() as i32,
            ]
            .into_iter(),
        ));
    }

    pub fn adjust(&mut self, w: &App, key: usize, value: i32) {
        if let Err(e) = self.set_option(w, key, value) {
            w.set_hint(e.into());
        }
    }
    fn set_option(&mut self, w: &App, key: usize, value: i32) -> Result<(), String> {
        if w.get_playing()
            || w.get_testing()
            || !w.get_details()
            || self.opening
            || w.get_ask_resume()
        {
            return Ok(());
        }
        let index = w.get_axis_index() as usize;
        if index >= axis::N {
            return Ok(());
        }
        let l = &self.book.profile().layout;
        let prev = l.axis(self.layer, index);
        let mut a = prev;
        match key {
            0 => a.deadzone = value.clamp(0, 95) as u8,
            1 => a.sensitivity = value.clamp(1, 300) as u16,
            2 if matches!(index, 2 | 3) => {
                // Moving either handle always leaves a valid pair of stages.
                a.soft = value.clamp(1, 99) as u8;
                a.threshold = a.threshold.max(a.soft + 1);
            }
            3 if matches!(index, 2 | 3) => {
                a.threshold = value.clamp(1, 100) as u8;
                if a.soft >= a.threshold {
                    a.soft = a.threshold - 1;
                }
            }
            4 => {
                a.curve = *Curve::ALL
                    .get(value as usize)
                    .ok_or("Choose a response curve.")?
            }
            5 => a.invert_x = value != 0,
            6 => a.invert_y = value != 0,
            7 if index == 6 => {
                a.activation = if value <= 0 {
                    None
                } else {
                    Some((value - 1) as u8)
                }
            }
            8 => {
                a.target = *axis::targets(index)
                    .get(value as usize)
                    .ok_or("Choose an output.")?
            }
            9 => a.radial = value != 0,
            10 if matches!(index, 4 | 5) && a.radial => a.threshold = value.clamp(0, 100) as u8,
            _ => return Ok(()),
        }
        if matches!(index, 2 | 3) && a.curve == Curve::Linear {
            a.radial = false;
        }
        a = a.checked(index)?;
        if a == prev {
            return Ok(());
        }
        let merge = if key < 4 || key == 10 {
            format!("axis-{index}-{key}")
        } else {
            String::new()
        };
        self.book.remember(self.layer, self.source, false, &merge);
        let l = &mut self.book.profile_mut().layout;
        l.set_axis(self.layer, index, a)?;
        if !prev.target.directional()
            && a.target.directional()
            && let Some(first) = axis::directions(index)
            && (first..first + 4).all(|id| l.digital(self.layer, id).output == 0)
        {
            for i in 0..4 {
                l.set_digital(
                    self.layer,
                    first + i,
                    Binding {
                        output: 12 + i as u8,
                        ..Default::default()
                    },
                );
            }
        }
        self.refresh(w);
        let hint = match key {
            9 if a.radial && !matches!(index, 2 | 3) => {
                "Circular response keeps your aim angle on diagonals.".into()
            }
            9 if a.radial => {
                "Gentler curves make the difference from linear travel smaller.".into()
            }
            10 => format!(
                "Directions start at {}% travel, outside the deadzone.",
                a.threshold.max(a.deadzone)
            ),
            _ => format!("{}   →   {}", axis::LABELS[index], a.target.label()),
        };
        w.set_hint(hint.into());
        Ok(())
    }

    pub(super) fn reset_axis(&mut self, w: &App) {
        let index = w.get_axis_index() as usize;
        if index < axis::N {
            self.record();
            self.book.profile_mut().layout.reset_axis(self.layer, index);
            self.open_axis(w, index);
        }
    }

    pub(super) fn assign_stage(
        layout: &mut Layout,
        layer: usize,
        source: usize,
        b: Binding,
    ) -> bool {
        let mut disabled = false;
        if (22..26).contains(&source) && b.output != 0 {
            let side = source % 2;
            let a = layout.axis(layer, 2 + side);
            if a.target == Axis::stock(2 + side).target
                && layout.digital(layer, 22 + side).output == 0
                && layout.digital(layer, 24 + side).output == 0
            {
                let _ = layout.set_axis(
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
        layout.set_digital(layer, source, b);
        disabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_stage_avoids_double_input_then_respects_explicit_mix() {
        let mut l = Layout::default();
        let s = l.add_layer("Drive", 8, false, 0).unwrap();
        let action = Binding {
            output: 1,
            ..Default::default()
        };
        assert!(Editor::assign_stage(&mut l, s, 25, action));
        assert_eq!(l.axis(s, 3).target, Target::Off);
        assert_eq!(l.axis(0, 3).target, Target::RightTrigger);
        l.set_axis(s, 3, Axis::stock(3)).unwrap();
        assert!(!Editor::assign_stage(&mut l, s, 23, action));
        assert_eq!(l.axis(s, 3).target, Target::RightTrigger);
    }
}
