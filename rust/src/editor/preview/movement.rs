//! The diagram, sliders and vector pad share one virtual controller. It only
//! exists in Test and never leaves the editor process.
use super::*;
use crate::ui::Position;
use slint::Model;

const TRIGGER_BITS: u64 = 15 << 22;
const LABELS: [&str; 5] = [
    "Left stick",
    "Right stick",
    "L2 travel",
    "R2 travel",
    "Gyro",
];

#[derive(Default)]
pub(super) struct Movement {
    pub xy: [Option<(i32, i32)>; 5],
    pub triggers: [u8; 2],
}
impl Movement {
    pub fn active(&self) -> bool {
        self.triggers != [0; 2] || self.xy.iter().any(Option::is_some)
    }
    fn overlay(&self, frame: &mut Frame) {
        for (i, pos) in self.xy.iter().enumerate() {
            if let Some((x, y)) = *pos {
                let convert = |n: i32| {
                    if n < 0 {
                        (n * 32768 / 100) as i16
                    } else {
                        (n * 32767 / 100) as i16
                    }
                };
                match i {
                    0 | 1 => {
                        frame.axes[i * 2] = convert(x);
                        frame.axes[i * 2 + 1] = convert(y);
                    }
                    2 | 3 => {
                        frame.pads[i - 2] =
                            Some(((x + 100) as f32 * 0.005, (y + 100) as f32 * 0.005))
                    }
                    _ => {
                        frame.gyro_ns = None;
                        frame.gyro = [-(y as f32) * 0.035, -(x as f32) * 0.035, 0.0];
                    }
                }
            }
        }
    }
}

fn travel(percent: u8) -> i16 {
    // Round toward the threshold so entering exactly 70% engages a 70% stage.
    (u32::from(percent) * 32767).div_ceil(100) as i16
}

impl Preview {
    pub(in crate::editor) fn update_movement_ui(&self, w: &App) {
        let points = self.movement.xy.map(|p| {
            let (x, y) = p.unwrap_or_default();
            Position {
                dx: x,
                dy: y,
                active: p.is_some(),
                clicked: false,
            }
        });
        let displayed = w.get_positions();
        if displayed.row_count() != points.len() {
            w.set_positions(model(points.into_iter()));
        } else {
            for (i, point) in points.into_iter().enumerate() {
                if displayed.row_data(i).as_ref() != Some(&point) {
                    displayed.set_row_data(i, point);
                }
            }
        }
        w.set_left_pull(i32::from(self.travel[0]));
        w.set_right_pull(i32::from(self.travel[1]));
    }
    pub(super) fn clear_trigger(&mut self, side: usize) {
        let pair = 5 << (22 + side);
        self.sim &= !pair;
        if self.assisted & pair != 0 {
            self.assisted = 0;
            self.release_at = None;
        }
        self.movement.triggers[side] = 0;
    }
    /// A click on a trigger simulates travel through its
    /// stages, including a held modifier, soft cancellation, and analog mixing.
    pub(super) fn diagram_frame(&mut self, layout: &Layout) -> (Frame, u64) {
        let mut f = Frame::default();
        let pressed = self.sim | self.assisted;
        self.movement.overlay(&mut f);
        for side in 0..2 {
            let pct = if pressed & (1 << (22 + side)) != 0 {
                100
            } else if pressed & (1 << (24 + side)) != 0 {
                let layer = if layout.switch_for(24 + side).is_some() {
                    0
                } else {
                    self.layer
                };
                let axis = layout.axis(layer, 2 + side);
                let soft = axis.soft_threshold();
                if soft == 0 {
                    0
                } else {
                    soft + (axis.threshold - soft) / 2
                }
            } else {
                self.movement.triggers[side]
            };
            self.travel[side] = pct;
            f.axes[4 + side] = travel(pct);
        }
        (f, pressed & !TRIGGER_BITS)
    }

    // Show physical movement without representing it as a stick click in
    // either the bindings or the readout. Ignore resting sensor noise here.
    pub(super) fn sense_motion(&mut self, f: &Frame) {
        let mut mask = 0;
        for i in 0..2 {
            if f.axes[2 * i]
                .unsigned_abs()
                .max(f.axes[2 * i + 1].unsigned_abs())
                >= 1638
            {
                mask |= 1 << i;
            }
            if f.axes[4 + i] >= 328 && self.last & (5 << (22 + i)) == 0 {
                mask |= 1 << (2 + i);
            }
        }
        if f.gyro[0].abs().max(f.gyro[1].abs()) >= 0.14 {
            mask |= 16;
        }
        self.motion = mask;
    }
    pub(in crate::editor) fn lights(&self) -> u64 {
        self.last | ((self.motion & 3) << 6) | ((self.motion & 12) << 20)
    }
    pub(super) fn describe_input(&self) -> SharedString {
        let mut label = describe(self.shown, &NAMES);
        for (i, name) in LABELS.iter().enumerate() {
            if self.motion & (1 << i) == 0 || (i < 2 && self.shown & (15 << (40 + i * 4)) != 0) {
                continue;
            }
            if label == "—" {
                label = SharedString::default();
            }
            if !label.is_empty() {
                label.push_str(" + ");
            }
            label.push_str(name);
        }
        label
    }
}

impl Editor {
    pub fn move_input(&mut self, w: &App, which: i32, x: i32, y: i32, active: bool) {
        if !w.get_testing() || w.get_playing() || self.opening || !w.get_page().is_empty() {
            return;
        }
        let controls = match which {
            5 | 6 => 5 << (22 + (which - 5)),
            2 | 3 => 1 << (30 + (which - 2)),
            0 | 1 | 4 => 0,
            _ => return,
        };
        self.prepare_click(w, controls);
        let p = &mut self.preview;
        match which {
            0..=4 => {
                p.movement.xy[which as usize] =
                    active.then(|| (x.clamp(-100, 100), y.clamp(-100, 100)))
            }
            5 | 6 => {
                let side = (which - 5) as usize;
                p.clear_trigger(side);
                p.movement.triggers[side] = x.clamp(0, 100) as u8;
            }
            _ => return,
        }
        self.simulate(w);
        if which < 5 {
            self.preview.update_movement_ui(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trial_presses_match_raw_travel_and_switch_at_threshold() {
        let mut draft = Profile::default();
        draft.layout.add_layer("Zoom", 24, false, 0).unwrap();
        let mut p = Preview::new(&draft);
        p.toggle_input(24);
        let (f, b) = p.diagram_frame(&draft.layout);
        assert_eq!(b, 0);
        assert!(f.axes[4] > travel(15) && f.axes[4] < travel(70));
        assert_eq!(p.mapper.update(&f, b, 10).layer, 1);
        p.toggle_input(22);
        let (f, b) = p.diagram_frame(&draft.layout);
        assert_eq!(f.axes[4], 32767);
        assert_eq!(p.sim, 1 << 22);
        assert_eq!(p.mapper.update(&f, b, 20).layer, 1);
        p.toggle_input(22);
        let (f, b) = p.diagram_frame(&draft.layout);
        assert_eq!(p.mapper.update(&f, b, 30).layer, 0);
        p.movement.triggers[0] = 15;
        let (f, b) = p.diagram_frame(&draft.layout);
        assert_eq!(p.mapper.update(&f, b, 40).layer, 1);
    }
    #[test]
    fn simulated_motion_starts_from_neutral() {
        let mut p = Preview::new(&Profile::default());
        p.movement.xy[1] = Some((-100, 100));
        p.movement.xy[2] = Some((-100, 0));
        p.movement.xy[4] = Some((50, 0));
        p.movement.triggers[0] = 11;
        let (f, mask) = p.diagram_frame(&Layout::default());
        assert_eq!(mask, 0);
        assert_eq!(f.buttons, 0);
        assert_eq!(f.axes, [0, 0, -32768, 32767, travel(11), 0]);
        assert_eq!(f.pads, [Some((0., 0.5)), None]);
        assert_eq!(f.gyro, [0., -1.75, 0.]);
    }
}
