//! A simulated button cannot toggle a physical controller's set, fire its
//! chords or clear its latches. Only the readout is shared between the two.
use super::*;

pub(super) struct Diagram {
    pub(super) mapper: Mapper,
    target: usize,
    preheld: u64,
    offset: u64,
    started: Option<u64>,
}

impl Diagram {
    fn new(draft: &Profile, target: usize) -> Self {
        let mut mapper = Mapper::new(&draft.layout, draft.tuning.clone());
        let mut preheld = 0;
        let mut offset = 0;
        if let Some(shortcut) = draft.layout.switch(target) {
            // Fast-forward just the chosen shortcut, including chord priority,
            // hold delays and latches. Clicking Try shortcut starts from Base
            // instead and follows the actual clock.
            let blank = Frame::default();
            preheld = shortcut.mask();
            mapper.update(&blank, preheld, 0);
            offset = u64::from(shortcut.hold_ms);
            mapper.update(&blank, preheld, offset);
            if shortcut.toggle {
                preheld = 0;
                mapper.update(&blank, 0, offset);
            }
        }
        Self {
            mapper,
            target,
            preheld,
            offset,
            started: None,
        }
    }
}

impl Preview {
    fn clear_gestures(&mut self, pulses: u64) {
        self.count = pulses;
        self.sim = 0;
        self.assisted = 0;
        self.release_at = None;
        self.travel = [0; 2];
        self.movement = Default::default();
        self.new_source = true;
    }

    pub(super) fn begin_diagram(&mut self, draft: &Profile, target: usize) {
        self.clear_gestures(0);
        self.diagram = Some(Box::new(Diagram::new(draft, target)));
    }

    /// Return the frame to draw, the corresponding output and the previous
    /// layer of THAT mapper. Changing which source is visible is not a cue.
    pub(super) fn read(
        &mut self,
        layout: &Layout,
        physical: Option<Frame>,
        now: u64,
    ) -> (Frame, Sample, usize) {
        if let Some(frame) = physical {
            let before = self.controller_layer;
            let real = self.mapper.update(&frame, 0, now);
            self.controller_layer = real.layer;
            let current = activity(&frame, real.pressed);
            let prior = std::mem::replace(&mut self.controller_pulses, real.pulses);
            let fresh = current & !self.activity != 0;
            self.activity = current;
            if fresh && !self.new_source && self.diagram.is_some() {
                self.diagram = None;
                self.clear_gestures(prior);
            }
            if self.diagram.is_none() {
                return (frame, real, before);
            }
        }
        if self.diagram.is_none() {
            return (Frame::default(), Sample::default(), 0);
        }
        let (frame, simulated) = self.diagram_frame(layout);
        let diagram = self.diagram.as_mut().unwrap();
        let before = if self.new_source {
            diagram.target
        } else {
            self.layer
        };
        let elapsed = now.saturating_sub(*diagram.started.get_or_insert(now));
        let mut result = diagram.mapper.update(
            &frame,
            simulated | diagram.preheld,
            elapsed.saturating_add(diagram.offset),
        );
        result.pressed &= !diagram.preheld;
        (frame, result, before)
    }
}

// Count a new press, pad contact, trigger or deliberate deflection. Resting
// stick noise and a stream of gyro samples must not cancel a mouse click.
fn activity(f: &Frame, buttons: u64) -> u64 {
    let mut held = buttons;
    for side in 0..2 {
        if f.axes[2 * side]
            .unsigned_abs()
            .max(f.axes[2 * side + 1].unsigned_abs())
            >= 8192
        {
            held |= 1 << (48 + side);
        }
        if f.axes[4 + side] >= 4096 {
            held |= 1 << (50 + side);
        }
    }
    held
}

impl Editor {
    pub(in crate::editor) fn select_example(&mut self, w: &App, n: usize) {
        w.set_example(n as i32);
        self.preview.begin_diagram(self.book.profile(), n);
        self.simulate(w);
        self.shortcut_hint(w);
    }

    // A click on a shortcut itself should test the full press and release.
    // Do not pre-hold it, or re-enter assisted mode midway through a chord.
    pub(in crate::editor) fn prepare_click(&mut self, w: &App, controls: u64) {
        let draft = self.book.profile();
        let n = w.get_example() as usize;
        let manual = draft
            .layout
            .switch(n)
            .is_some_and(|s| s.mask() & controls != 0);
        if manual && self.preview.diagram.as_ref().is_none_or(|d| d.target != 0) {
            w.set_example(0);
            self.preview.begin_diagram(draft, 0);
            self.shortcut_hint(w);
        } else if self.preview.diagram.is_none() {
            self.preview.begin_diagram(draft, n);
        }
    }

    pub(in crate::editor) fn example(&mut self, w: &App) {
        let n = w.get_example() as usize;
        let draft = self.book.profile();
        let Some(switch) = draft.layout.switch(n) else {
            return;
        };
        if self.preview.diagram.as_ref().is_none_or(|d| d.target != 0) {
            self.preview.begin_diagram(draft, 0);
        }
        self.preview.try_switch(switch);
        self.simulate(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(first: usize, second: Option<usize>, toggle: bool, delay: u16) -> Profile {
        let mut profile = Profile::default();
        let layer = profile
            .layout
            .configure_set(
                None,
                "Custom",
                Shortcut {
                    source: first,
                    second,
                    toggle,
                    hold_ms: delay,
                },
            )
            .unwrap();
        profile.layout.set_binding(
            layer,
            16,
            Binding {
                output: 3,
                mode: Mode::Rapid,
                rate: 10,
                ..Default::default()
            },
        );
        profile
    }

    fn read(p: &mut Preview, d: &Profile, raw: Option<Frame>, now: u64) -> Sample {
        let (_, sample, _) = p.read(&d.layout, raw, now);
        p.view(sample, now);
        sample
    }

    #[test]
    fn one_click_uses_the_selected_set_even_for_a_delayed_pair_or_trigger() {
        for (first, second) in [
            (8, None),
            (8, Some(9)),
            (22, None),
            (25, Some(10)),
            (31, None),
        ] {
            for toggle in [true, false] {
                for delay in [0, 251, 3000] {
                    let d = draft(first, second, toggle, delay);
                    let mut p = Preview::new(&d);
                    p.begin_diagram(&d, 1);
                    let start = read(&mut p, &d, None, 0);
                    assert_eq!(
                        (start.layer, start.pressed, start.buttons),
                        (1, 0, 0),
                        "{first}/{second:?} toggle={toggle} delay={delay}"
                    );
                    p.toggle_input(16);
                    let first = read(&mut p, &d, None, 1);
                    assert_eq!(
                        (first.layer, first.pressed, first.buttons),
                        (1, 1 << 16, 1 << 3)
                    );
                    let next = read(&mut p, &d, None, 101);
                    assert_eq!(next.pulses, 2);
                    assert_eq!(p.describe_input(), NAMES[16]);
                    p.toggle_input(16);
                    assert_eq!(read(&mut p, &d, None, 110).layer, 1);
                }
            }
        }
    }

    #[test]
    fn trying_a_shortcut_still_runs_the_delay_and_both_edges() {
        let d = draft(8, Some(9), false, 251);
        let mut p = Preview::new(&d);
        let pair = d.layout.switch(1).unwrap();
        p.begin_diagram(&d, 0);
        p.try_switch(pair);
        assert_eq!(read(&mut p, &d, None, 0).layer, 0);
        assert_eq!(read(&mut p, &d, None, 250).layer, 0);
        let switched = read(&mut p, &d, None, 251);
        assert_eq!((switched.layer, switched.pressed), (1, pair.mask()));
        p.toggle_input(16);
        assert_eq!(read(&mut p, &d, None, 255).buttons, 1 << 3);
        p.try_switch(pair);
        let after = read(&mut p, &d, None, 256);
        assert_eq!((after.layer, after.buttons), (0, 0));
    }

    #[test]
    fn real_and_simulated_presses_do_not_share_latches_or_shortcuts() {
        let d = draft(8, Some(9), true, 0);
        let mut p = Preview::new(&d);
        let view = Frame {
            buttons: 1 << 8,
            ..Frame::default()
        };
        let pair = Frame {
            buttons: 1 << 8 | 1 << 9,
            ..Frame::default()
        };
        let neutral = Frame::default();
        read(&mut p, &d, Some(view), 0);
        p.begin_diagram(&d, 0);
        p.toggle_input(9);
        let click = read(&mut p, &d, Some(view), 1);
        assert_eq!((click.pressed, click.layer), (1 << 9, 0));
        // Release on the controller cannot finish a chord with a click.
        assert_eq!(read(&mut p, &d, Some(neutral), 2).layer, 0);
        assert_eq!(read(&mut p, &d, Some(pair), 3).layer, 1);
        assert!(p.diagram.is_none());
        assert_eq!(read(&mut p, &d, Some(neutral), 4).layer, 1);
        p.begin_diagram(&d, 0);
        p.toggle_input(16);
        assert_eq!(read(&mut p, &d, Some(neutral), 5).buttons, 0);
        let mut drift = Frame {
            gyro: [0.1, 0.2, 0.3],
            ..Frame::default()
        };
        drift.axes[0] = 83;
        assert_eq!(read(&mut p, &d, Some(drift), 6).layer, 0);
        // A real L4 press restores the controller's independent latched layer.
        let real = read(
            &mut p,
            &d,
            Some(Frame {
                buttons: 1 << 16,
                ..drift
            }),
            7,
        );
        assert_eq!((real.layer, real.buttons), (1, 1 << 3));
        assert_eq!((p.sim, p.assisted), (0, 0));

        // An old controller counter must not show up when we go back.
        let paddle = Frame {
            buttons: 1 << 16,
            ..drift
        };
        read(&mut p, &d, Some(paddle), 807);
        assert_eq!(p.rapid(), "Rapid  ·  10/s     Presses  9");
        read(&mut p, &d, Some(neutral), 810);
        p.begin_diagram(&d, 0);
        read(&mut p, &d, Some(neutral), 820);
        assert_eq!(p.action(), "—");
        read(&mut p, &d, Some(paddle), 900);
        assert_eq!(p.rapid(), "Rapid  ·  10/s     Presses  1");
    }
}
