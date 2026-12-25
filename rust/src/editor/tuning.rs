use super::*;
use padrelay::axis::{
    self, Curve, Target,
    activation::{self, Behavior},
};

/// Physical button ID of the click (or full pull) for each analog control.
const MAIN: [usize; 6] = [6, 7, 22, 23, 21, 20];
const TOUCH: [usize; 6] = [26, 27, 24, 25, 30, 31];

impl Editor {
    pub(super) fn open_axis(&mut self, w: &App, index: usize) {
        if index >= axis::N || w.get_testing() || w.get_creating() {
            return;
        }
        self.close_panel(w);
        if index < MAIN.len() {
            self.source = MAIN[index];
        }
        w.set_axis_index(index as i32);
        w.set_tuning(true);
        w.set_details(true);
        w.set_hint("".into());
        self.refresh(w);
    }

    pub(super) fn digital_page(&mut self, w: &App, id: usize) {
        if id >= NAMES.len() {
            return;
        }
        self.close_panel(w);
        self.source = id;
        w.set_details(true);
        let layout = &self.book.profile().layout;
        let paired_tap = layout.is_instant_switch(id) && !layout.reserves_button(id);
        let b = layout.digital(self.layer, id);
        w.set_family(button_family(id, b));
        self.refresh(w);
        w.set_hint(if paired_tap {
            "Hold the other button of the set first, then tap this one.".into()
        } else {
            "".into()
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
        w.set_targets(strings(options.iter().map(|target| target.label())));
        w.set_axis_target(options.iter().position(|t| *t == a.target).unwrap_or(0) as i32);
        w.set_axis_active(a.target != Target::Off);
        w.set_axis_mouse(a.target == Target::Mouse);
        w.set_gyro_step(axis::GYRO_MOUSE_STEP);
        if index == 6 {
            let gyro = a.activation;
            w.set_gyro_members(strings(gyro.members().map(activation::label)));
            w.set_gyro_summary(gyro.summary().into());
            w.set_gyro_advanced(gyro.needs_v2());
            w.set_gyro_behavior(gyro.behavior() as i32);
            w.set_gyro_any(gyro.any());
            let editor = gyro.members().find(|&i| {
                i < NAMES.len()
                    && !l.reserves_button(i)
                    && l.digital(self.layer, i).output == EDITOR
            });
            w.set_gyro_pad_note(if let Some(id) = editor {
                format!(
                    "{} also opens PadRelay. Give it something else to do first.",
                    activation::label(id)
                )
                .into()
            } else if gyro.includes(10) && l.digital(self.layer, 10).output == 11 {
                "Steam still presses Guide too. Change what it does if something opens.".into()
            } else {
                "Pick a button here or on the picture. It keeps doing what it does now.".into()
            });
        }
        w.set_directions(if a.target.directional() {
            axis::directions(index).map_or(-1, |i| i as i32)
        } else {
            -1
        });
        w.set_axis_main(MAIN.get(index).map_or(-1, |&id| id as i32));
        w.set_axis_touch(TOUCH.get(index).map_or(-1, |&id| id as i32));
        w.set_values(model(
            [
                a.deadzone as i32,
                a.sensitivity as i32,
                a.soft_threshold() as i32,
                a.threshold as i32,
                a.curve as i32,
                a.invert_x as i32,
                a.invert_y as i32,
                a.activation
                    .controller()
                    .checked_ilog2()
                    .map_or(0, |i| i as i32 + 1),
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
        if w.get_testing() || !w.get_details() {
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
                a.activation = Default::default();
                if value > 0 {
                    a.activation.set((value - 1) as usize, true)?;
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
        l.change_axis(self.layer, index, a)?;
        self.refresh(w);
        // The panel already explains the sliders and shows what they do.
        if key == 8 {
            w.set_done(map::now_moves(index, a.target).into());
        }
        Ok(())
    }

    pub(super) fn change_gyro(&mut self, w: &App, key: &str, value: usize) -> Result<(), String> {
        if !w.get_gyro_setup()
            || !w.get_tuning()
            || w.get_axis_index() != 6
            || !w.get_page().is_empty()
            || w.get_testing()
        {
            return Ok(());
        }
        let mut gyro = self.book.profile().layout.axis(self.layer, 6);
        let before = gyro.activation;
        let a = &mut gyro.activation;
        match key {
            "gyro-pad" if value < NAMES.len() => a.set(value, true)?,
            "gyro-key" if value < activation::COUNT - activation::KEY_START => {
                a.set(activation::KEY_START + value, true)?
            }
            "gyro-mouse" if value < 5 => a.set(activation::MOUSE_START + value, true)?,
            "gyro-remove" => {
                let id = a.members().nth(value).ok_or("Choose a button to remove.")?;
                a.set(id, false)?;
            }
            "gyro-always" => *a = Default::default(),
            "gyro-any" => a.set_any(value != 0),
            "gyro-behavior" => a.set_behavior(match value {
                0 => Behavior::Hold,
                1 => Behavior::Toggle,
                2 => Behavior::Pause,
                _ => return Err("Choose how to activate the gyro.".into()),
            }),
            _ => return Err("Choose a button from the list.".into()),
        }
        if before == *a {
            w.set_hint("That one is already chosen.".into());
            return Ok(());
        }
        self.record();
        self.book
            .profile_mut()
            .layout
            .set_axis(self.layer, 6, gyro)?;
        self.refresh(w);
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
        assert!(l.assign_action(s, 25, action));
        assert_eq!(l.axis(s, 3).target, Target::Off);
        assert_eq!(l.axis(0, 3).target, Target::RightTrigger);
        l.set_axis(s, 3, axis::Axis::stock(3)).unwrap();
        assert!(!l.assign_action(s, 23, action));
        assert_eq!(l.axis(s, 3).target, Target::RightTrigger);
    }
}
