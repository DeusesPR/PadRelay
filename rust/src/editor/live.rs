//! A display-only representation of the selected pad. Movement can light
//! a stick or trigger without becoming a click or a switch activator.
use super::{App, Editor, FRONT, REAR, model};
use crate::ui::Position;
use padrelay::input::Frame;
use slint::Model;
use std::time::{Duration, Instant};

type Pose = [Option<(i32, i32)>; 6];
// Left and right stick, then left and right trackpad, then both triggers.
// A touch or deflection lights a control but never depresses the cap.
const CLICKS: [u64; 6] = [1 << 6, 1 << 7, 1 << 21, 1 << 20, 0, 0];
const MIN_VISIBLE: Duration = Duration::from_millis(125);

#[derive(Default)]
pub(super) struct Live {
    /// Preserve a brief click even if the corresponding up event was in
    /// the same relay batch. This never enters the mapping or shortcut path.
    transient: Option<(u64, Instant)>,
    pub(super) lit: u64,
    pose: Pose,
    motion: u64,
    clicks: u64,
}

fn position(index: usize, contact: Option<(i32, i32)>, clicks: u64) -> Position {
    let clicked = clicks & CLICKS[index] != 0;
    let (dx, dy) = contact.unwrap_or_default();
    Position {
        // On a pad, active represents finger contact, independent of
        // the mechanical switch. A centred stick can move straight down.
        active: contact.is_some() || (index < 2 && clicked),
        clicked,
        dx,
        dy,
    }
}

fn sample_pose(f: &Frame, previous: u64) -> (Pose, u64) {
    let mut pose = [None; 6];
    let mut motion = 0;
    for i in 0..2 {
        let stick = 1 << (6 + i);
        let trigger = 1 << (22 + i);
        let threshold = |mask| if previous & mask != 0 { 1966 } else { 2621 };
        let x = f.axes[i * 2] as i32;
        let y = f.axes[i * 2 + 1] as i32;
        if x.abs().max(y.abs()) >= threshold(stick) {
            motion |= stick;
            // Quantize before handing over to the UI. Movement smaller than
            // a visible step of the grip shouldn't repeatedly invalidate a photograph.
            pose[i] = Some((x * 50 / 32767 * 2, y * 50 / 32767 * 2));
        }
        if let Some((x, y)) = f.pads[i]
            && x.is_finite()
            && y.is_finite()
        {
            let axis = |v: f32| (v.clamp(0., 1.) * 100.).round() as i32 * 2 - 100;
            pose[2 + i] = Some((axis(x), axis(y)));
            motion |= 1 << (30 + i);
        }
        let t = f.axes[4 + i] as i32;
        if t >= threshold(trigger) {
            motion |= trigger;
        }
        if t >= 328 {
            pose[4 + i] = Some(((t * 100 + 16383) / 32767, 0));
        }
    }
    (pose, motion)
}

impl Live {
    pub(super) fn initialize(w: &App) {
        w.set_pose(model((0..6).map(|_| Position::default())));
        w.set_front_live(-1);
        w.set_rear_live(-1);
    }
    pub(super) fn draw(&mut self, w: &App, frame: &Frame, pressed: u64) {
        let (positions, motion) = sample_pose(frame, self.motion);
        self.motion = motion;
        let changed = self.clicks ^ pressed;
        self.clicks = pressed;
        if self.pose == positions && CLICKS.iter().all(|mask| mask & changed == 0) {
            return;
        }
        let model = w.get_pose();
        for (i, contact) in positions.into_iter().enumerate() {
            if self.pose[i] != contact || changed & CLICKS[i] != 0 {
                model.set_row_data(i, position(i, contact, pressed));
            }
        }
        self.pose = positions;
    }
    fn observe(&mut self, held: u64, down: u64, now: Instant) -> u64 {
        if down != 0 {
            self.transient = Some((down, now));
        }
        if self
            .transient
            .is_some_and(|(_, last)| now.saturating_duration_since(last) >= MIN_VISIBLE)
        {
            self.transient = None;
        }
        let active = held | self.transient.map_or(0, |(bits, _)| bits);
        // A partially pulled trigger must not look like a full pull when
        // the inspector offers a separate soft-pull shortcut.
        let mut motion = self.motion;
        for i in 0..2 {
            if active & (1 << (24 + i)) != 0 {
                motion &= !(1 << (22 + i));
            }
        }
        let last = self.lit;
        self.lit = active | motion;
        last ^ self.lit
    }
    pub(super) fn clear(&mut self, w: &App) {
        self.draw(w, &Frame::default(), 0);
        *self = Self::default();
        w.set_front_live(-1);
        w.set_rear_live(-1);
    }
}

fn active_row(items: &[(usize, i32, i32)], lit: u64, separated: bool) -> i32 {
    // Resting fingers often touch several pads. Give deliberate clicks
    // priority so the caption follows the button the player actually used.
    for bits in [lit & ((1 << 26) - 1), lit] {
        if let Some(i) = items.iter().position(|&(id, _, _)| {
            (separated || !matches!(id, 24 | 25)) && super::map::members(id, separated) & bits != 0
        }) {
            return i as i32;
        }
    }
    -1
}

impl Editor {
    pub(super) fn point_live(&self, w: &App) {
        let active = if w.get_testing() || w.get_playing() {
            0
        } else {
            self.live.lit
        };
        w.set_front_live(active_row(&FRONT, active, false));
        w.set_rear_live(active_row(&REAR, active, w.get_creating()));
    }
    pub(super) fn show_pad(&mut self, w: &App, frame: &Frame, down: u64) {
        self.live.draw(w, frame, self.physical | down);
        let changed = self.live.observe(self.physical, down, Instant::now());
        if changed != 0 {
            self.light(w, changed, self.live.lit);
            self.point_live(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touches_tilts_and_clicks_are_independent() {
        for (i, id) in [6, 7, 21, 20].into_iter().enumerate() {
            let bit = 1 << id;
            for (j, _) in CLICKS.iter().enumerate() {
                let click = position(j, None, bit);
                assert_eq!(click.clicked, j == i);
                assert_eq!(click.active, j == i && j < 2);
            }
            let motion = position(i, Some((-41, 9)), 15 << 26 | 3 << 30);
            let both = position(i, Some((-41, 9)), bit);
            assert!(motion.active && !motion.clicked);
            assert!(both.active && both.clicked);
            assert_eq!((motion.dx, motion.dy), (both.dx, both.dy));
            let released = position(i, None, 0);
            assert!(!released.clicked && !released.active);
        }
    }

    #[test]
    fn motion_is_display_only_with_hysteresis() {
        let mut f = Frame {
            axes: [122, -319, 2000, 0, 2000, 0],
            ..Frame::default()
        };
        assert_eq!(sample_pose(&f, 0).1, 0);
        f.axes = [-32768, 32767, 2621, 0, 16384, 32767];
        f.pads = [Some((0.25, 0.75)), Some((f32::NAN, 0.0))];
        let (pose, lit) = sample_pose(&f, 0);
        assert_eq!(lit, (3 << 6) | (3 << 22) | (1 << 30));
        assert_eq!(
            pose,
            [
                Some((-100, 100)),
                Some((6, 0)),
                Some((-50, 50)),
                None,
                Some((50, 0)),
                Some((100, 0))
            ]
        );
        f.axes = [0; 6];
        f.axes[2] = 1966;
        f.pads = [None; 2];
        assert_eq!(sample_pose(&f, lit).1, 1 << 7);
        f.axes[2] = 1965;
        assert_eq!(sample_pose(&f, lit).1, 0);
        assert_eq!(f.buttons, 0);
    }

    #[test]
    fn taps_are_readable_and_real_clicks_win_over_touches() {
        let mut view = Live::default();
        let now = Instant::now();
        let press = 1 << 15;
        let touch = (1 << 29) | (1 << 30);
        assert_eq!(view.observe(touch, press, now), press | touch);
        assert_eq!(REAR[active_row(&REAR, view.lit, false) as usize].0, 15);
        assert_eq!(FRONT[active_row(&FRONT, view.lit, false) as usize].0, 21);
        assert_eq!(view.observe(touch, 0, now + MIN_VISIBLE), press);
        assert_eq!(REAR[active_row(&REAR, view.lit, false) as usize].0, 29);
        assert_eq!(view.observe(0, 0, now + MIN_VISIBLE), touch);
        assert_eq!(active_row(&REAR, view.lit, false), -1);
    }

    #[test]
    fn combined_trigger_and_independent_stages_agree() {
        let mut view = Live {
            motion: 1 << 22,
            ..Live::default()
        };
        view.observe(1 << 24, 0, Instant::now());
        assert_eq!(view.lit, 1 << 24);
        assert_eq!(REAR[active_row(&REAR, view.lit, true) as usize].0, 24);
        assert_eq!(REAR[active_row(&REAR, view.lit, false) as usize].0, 22);
    }
}
