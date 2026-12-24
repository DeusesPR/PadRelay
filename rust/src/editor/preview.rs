mod diagram;
mod movement;
mod timing;
use super::*;
use crate::ui::Press;
use padrelay::{
    axis::Target,
    input::Frame,
    labels::{binding_name, control_name, output_text, shortcut_buttons},
    profiles::Profile,
    runtime::Sample,
};

/// How many presses the list shows.
const LOG: usize = 6;

pub(super) struct Preview {
    mapper: Mapper,
    gyro_keys: padrelay::runtime::GyroKeys,
    diagram: Option<Box<diagram::Diagram>>,
    controller_layer: usize,
    controller_pulses: u64,
    activity: u64,
    new_source: bool,
    pub sim: u64,
    pub assisted: u64,
    last: u64,
    motion: u64,
    pub layer: usize,
    started: Instant,
    cursor: u64,
    shown: u64,
    last_input: u64,
    recent_motion: Option<u64>,
    timing: timing::Timing,
    movement: movement::Movement,
    travel: [u8; 2],
    release_at: Option<u64>,
    visible: Outputs,
    recent: u64,
    axes: [i16; 6],
    count: u64,
    rate_mask: u32,
    first_count: u64,
    held_repeats: Outputs,
    /// Each press and what it does, the newest first.
    log: Vec<Press>,
}

impl Preview {
    pub fn new(draft: &Profile) -> Self {
        Self {
            mapper: Mapper::new(&draft.layout, draft.tuning.clone()),
            gyro_keys: Default::default(),
            diagram: None,
            controller_layer: 0,
            controller_pulses: 0,
            activity: 0,
            new_source: false,
            sim: 0,
            assisted: 0,
            last: 0,
            motion: 0,
            layer: 0,
            started: Instant::now(),
            cursor: 0,
            shown: 0,
            last_input: 0,
            recent_motion: None,
            timing: Default::default(),
            movement: Default::default(),
            travel: [0; 2],
            release_at: None,
            visible: Outputs::default(),
            recent: 0,
            axes: [0; 6],
            count: 0,
            rate_mask: 0,
            first_count: 0,
            held_repeats: Outputs::default(),
            log: vec![],
        }
    }
    fn note(&mut self, button: &str, does: String) {
        self.log.insert(
            0,
            Press {
                button: button.into(),
                does: does.into(),
            },
        );
        self.log.truncate(LOG);
    }
    /// Add the inputs that just went down, before `view` remembers them.
    fn note_presses(&mut self, layout: &Layout, s: &Sample) {
        let before = if self.new_source { 0 } else { self.last };
        let mut fresh = s.pressed & !before;
        while fresh != 0 {
            let id = fresh.trailing_zeros() as usize;
            fresh &= fresh - 1;
            if let Some((name, does)) = press(layout, s.layer, id) {
                self.note(name, does);
            }
        }
    }
    pub(super) fn toggle_input(&mut self, id: usize) {
        let bit = 1u64 << id;
        if (22..=25).contains(&id) {
            let side = id % 2;
            let held = (self.sim | self.assisted) & bit != 0;
            self.clear_trigger(side);
            if !held {
                self.sim |= bit;
            }
        } else if self.assisted & bit != 0 {
            self.assisted = 0;
            self.release_at = None;
        } else {
            self.sim ^= bit;
        }
    }
    fn switch_held(&self, s: Shortcut) -> bool {
        (self.sim | self.assisted) & s.mask() == s.mask()
    }
    fn try_switch(&mut self, s: Shortcut) {
        if self.switch_held(s) {
            self.assisted = 0;
            self.sim &= !s.mask();
            self.release_at = None;
        } else {
            self.sim &= !s.mask();
            for side in 0..2 {
                if s.mask() & (5 << (22 + side)) != 0 {
                    self.clear_trigger(side);
                }
            }
            self.assisted = s.mask();
            self.release_at = s.toggle.then(|| self.now() + s.hold_ms as u64 + 50);
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.movement.active()
            || self.last != 0
            || self.shown != 0
            || self.recent_motion.is_some()
            || self.new_source
            || self.sim != 0
            || self.assisted != 0
            || self.release_at.is_some()
            || !self.held_repeats.is_empty()
            || !self.visible.is_empty()
    }
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub(super) fn timing(&self) -> String {
        self.timing.status(self.now())
    }
    fn edge_time(&mut self, elapsed: u64, age_ms: u64) -> u64 {
        self.cursor = self.cursor.max(elapsed.saturating_sub(age_ms));
        self.cursor
    }

    fn view(&mut self, s: Sample, now: u64) -> bool {
        let out = s.visible_actions();
        if std::mem::take(&mut self.new_source) {
            // Finish traces on their own source. A recent tap, old Rapid
            // count or mouse movement must never spill into the other one.
            self.shown = s.pressed;
            self.visible = out;
            self.recent_motion = None;
            self.held_repeats = Outputs::default();
        }
        if !out.is_empty() {
            self.recent = now;
        }
        let layer_changed = self.layer != s.layer;
        let mask_changed = self.held_repeats != s.repeats;
        if s.repeats.is_empty() {
            self.first_count = s.pulses;
        } else if mask_changed || layer_changed {
            self.first_count = self.count;
        }
        let mut update = layer_changed
            || mask_changed
            || s.pressed != self.last
            || self.count != s.pulses
            || self.rate_mask != s.rates;
        self.count = s.pulses;
        self.held_repeats = s.repeats;
        self.rate_mask = s.rates;
        self.last = s.pressed;
        self.layer = s.layer;
        if self.visible != out
            && (layer_changed
                || mask_changed
                || !out.is_empty()
                || now.saturating_sub(self.recent) > 140)
        {
            self.visible = out;
            update = true;
        }
        // Give a tap that began and ended inside one display frame time to be
        // read. Live lights and the mapper still release immediately.
        if s.pressed != 0 {
            self.last_input = now;
        }
        if self.shown != s.pressed
            && (layer_changed || s.pressed != 0 || now.saturating_sub(self.last_input) > 180)
        {
            self.shown = s.pressed;
            update = true;
        }
        let moving = self.recent_motion.is_some();
        if s.motion != [0, 0] {
            self.recent_motion = Some(now);
        } else if layer_changed
            || self
                .recent_motion
                .is_some_and(|t| now.saturating_sub(t) > 180)
        {
            self.recent_motion = None;
        }
        update |= moving != self.recent_motion.is_some();
        let mut percent = s
            .axes
            .map(|v| ((v as f32 * 100.0 / 32767.0).round()) as i16);
        for side in 0..2 {
            if s.repeats.contains(16 + side as u8) {
                percent[4 + side] = -1;
            }
        }
        if percent != self.axes {
            self.axes = percent;
            update = true;
        }
        update
    }

    fn meters(&self) -> String {
        let [lx, ly, rx, ry, lt, rt] = self.axes;
        let pull = |v: i16| {
            if v < 0 {
                "turbo".to_owned()
            } else {
                format!("{v}%")
            }
        };
        format!(
            "L2 {}   ·   R2 {}\nLeft stick {lx}, {ly}   ·   Right stick {rx}, {ry}",
            pull(lt),
            pull(rt)
        )
    }
    fn rapid(&self) -> String {
        if self.held_repeats.is_empty() {
            return String::new();
        }
        let hz = if self.rate_mask.count_ones() == 1 {
            format!("{}/s", self.rate_mask.trailing_zeros())
        } else {
            "at different speeds".into()
        };
        format!(
            "Turbo {hz}   ·   Presses {}",
            self.count.saturating_sub(self.first_count)
        )
    }
    fn action_key(&self) -> (Outputs, bool, bool, bool) {
        (
            self.visible,
            self.axes[..2] != [0, 0],
            self.axes[2..4] != [0, 0],
            self.recent_motion.is_some(),
        )
    }
    fn action(&self) -> String {
        let mut names = self
            .visible
            .iter()
            .map(|n| output_text(n, 0))
            .collect::<Vec<_>>();
        if self.axes[0] != 0 || self.axes[1] != 0 {
            names.push("Left stick".into());
        }
        if self.axes[2] != 0 || self.axes[3] != 0 {
            names.push("Right stick".into());
        }
        if self.recent_motion.is_some() {
            names.push("Mouse".into());
        }
        if names.is_empty() {
            "—".into()
        } else {
            names.join(" + ")
        }
    }
}

impl Editor {
    pub(super) fn test_gyro(w: &App, layout: &Layout, layer: usize) {
        let axis = layout.axis(layer, 6);
        let active = axis.target != padrelay::axis::Target::Off;
        let warm = axis.activation.is_always()
            || axis.activation.behavior() == padrelay::axis::activation::Behavior::Pause;
        w.set_gyro_enabled(active && warm);
        w.set_gyro_test_shortcut(if active {
            axis.activation.summary().into()
        } else {
            SharedString::default()
        });
    }

    pub(super) fn simulate(&mut self, w: &App) {
        self.preview_frame(
            w,
            &self.snapshot.frames[self.slot].unwrap_or_default(),
            None,
        );
    }
    pub(super) fn preview_frame(&mut self, w: &App, frame: &Frame, edge_ms: Option<u64>) {
        let corrected = self.calibration().for_mapping(frame);
        let p = &mut self.preview;
        let age = edge_ms.map_or(0, |ms| self.snapshot.time_ms.saturating_sub(ms));
        let now = p.edge_time(p.now(), age);
        if p.release_at.is_some_and(|end| now >= end) {
            p.release_at = None;
            p.assisted = 0;
            w.set_simulating_switch(false);
        }
        let layer_before = p.layer;
        let lights = p.lights();
        let labels = (p.shown, p.motion, p.travel);
        let readout = p.action_key();
        let repeats = (p.count, p.rate_mask, p.held_repeats);
        let axes = p.axes;
        let layout = &self.book.profile().layout;
        let connected = self.snapshot.ids[self.slot].is_some();
        let keys = p.mapper.gyro_buttons();
        if !keys.is_empty() {
            let listen = w.get_testing() && w.get_page().is_empty() && focus::active(w);
            let down = p
                .gyro_keys
                .read(if listen { keys } else { Default::default() });
            p.mapper.set_gyro_buttons(down);
            if let Some(warning) = p.gyro_keys.take_warning() {
                w.set_hint(warning.into());
            }
            if let Some(diagram) = &mut p.diagram {
                diagram.mapper.set_gyro_buttons(down);
            }
        }
        let (frame, sample, previous) = p.read(layout, connected.then_some(corrected), now);
        let held = layout
            .switch(w.get_example() as usize)
            .is_some_and(|s| p.switch_held(s));
        if w.get_simulating_switch() != held {
            w.set_simulating_switch(held);
        }
        let switched = p.new_source;
        if switched || layer_before != sample.layer {
            Self::test_gyro(w, layout, sample.layer);
        }
        if (connected || p.diagram.is_some()) && w.get_gyro_enabled() != sample.gyro_enabled {
            w.set_gyro_enabled(sample.gyro_enabled);
        }
        if edge_ms.is_none() {
            p.timing.mapped(self.snapshot.observation, self.slot, now);
            if w.get_page().is_empty() {
                self.live.draw(w, &frame, sample.pressed);
            }
        }
        let mut noted = sample.pressed & !p.last != 0;
        p.note_presses(layout, &sample);
        let changed = p.view(sample, now);
        p.sense_motion(&frame, sample.gyro_active);
        if switched || labels.2 != p.travel {
            p.update_movement_ui(w);
        }
        if !switched && !changed && labels == (p.shown, p.motion, p.travel) {
            return;
        }
        if switched || axes != p.axes || w.get_meters().is_empty() {
            w.set_meters(p.meters().into());
        }
        if switched || readout != p.action_key() {
            w.set_result(p.action().into());
        }
        if switched || repeats != (p.count, p.rate_mask, p.held_repeats) || layer_before != p.layer
        {
            w.set_count(p.rapid().into());
        }
        if switched || labels != (p.shown, p.motion, p.travel) {
            w.set_input(p.describe_input());
        }
        if layer_before != p.layer {
            self.shortcut_hint(w);
        }
        let layer = self.preview.layer;
        if previous != layer {
            // The set that came on, or the switch that was pressed to leave one.
            let switch = layout.switch(layer.max(previous));
            if let Some(s) = switch.filter(|s| layer != 0 || s.toggle) {
                let does = if layer == 0 {
                    "Back to the main buttons".into()
                } else {
                    format!("Turns on {}", layout.names()[layer])
                };
                self.preview.note(&shortcut_buttons(s), does);
                noted = true;
            }
            self.on_switch(w, self.slot, self.book.current, previous, layer, true);
        }
        if noted {
            w.set_log(map::keep_rows(w.get_log(), self.preview.log.clone()));
        }
        if layer_before != self.preview.layer {
            self.map(w);
        } else if lights != self.preview.lights() {
            self.light(w, lights ^ self.preview.lights(), self.preview.lights());
        }
        self.point_live(w);
    }
}

/// What one press does, for the list. A stage or a touch without a job stays out.
fn press(l: &Layout, layer: usize, id: usize) -> Option<(&'static str, String)> {
    if l.reserves_button(id) {
        return None;
    }
    let b = l.digital(layer, id);
    let trigger = matches!(id, 22 | 23);
    let pull = (trigger.then(|| l.axis(layer, id - 20).target)).filter(|t| *t != Target::Off);
    Some(match pull {
        Some(t) if b.output == 0 => (control_name(id), t.label().into()),
        Some(t) => (
            control_name(id),
            format!("{} + {}", t.label(), binding_name(b)),
        ),
        None if b.output != 0 => (NAMES[id], binding_name(b)),
        None if id < 24 || matches!(id, 28 | 29) => (NAMES[id], "Nothing".into()),
        None => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assisted_switch_survives_other_clicks_and_can_release_a_manual_switch() {
        let mut draft = Profile::default();
        draft.layout.add_layer("Alternate", 8, false, 0).unwrap();
        let switch = draft.layout.switch(1).unwrap();
        let mut p = Preview::new(&draft);
        p.try_switch(switch);
        p.toggle_input(16);
        assert!(p.switch_held(switch));
        assert_eq!(
            p.mapper
                .update(&Frame::default(), p.sim | p.assisted, 0)
                .layer,
            1
        );
        p.try_switch(switch);
        assert_eq!(p.sim, 1 << 16);
        assert!(!p.switch_held(switch));
        p.toggle_input(8);
        assert!(p.switch_held(switch));
        p.try_switch(switch);
        assert!(!p.switch_held(switch));
        assert_eq!(p.sim, 1 << 16);
    }
    #[test]
    fn preview_handles_high_index_key_toggle_and_held_layer() {
        let mut layout = Layout::default();
        let n = layout.add_layer("Alternate", 8, false, 0).unwrap();
        layout.set_binding(
            n,
            16,
            Binding {
                output: actions::index("key-222").unwrap(),
                also: 3,
                mode: Mode::Rapid,
                rate: 1,
                delay_ms: 0,
            },
        );
        let mut p = Preview::new(&Profile {
            layout,
            ..Default::default()
        });
        for (ms, mask) in [
            (0, 1 << 8),
            (10, (1 << 8) | (1 << 16)),
            (760, (1 << 8) | (1 << 16)),
        ] {
            let s = p.mapper.update(&Frame::default(), mask, ms);
            p.view(s, ms);
        }
        assert_eq!(p.action(), "X + ' key");
        assert_eq!(p.rapid(), "Turbo 1/s   ·   Presses 1");
        let s = p.mapper.update(&Frame::default(), 1 << 16, 800);
        p.view(s, 800);
        assert_eq!(p.layer, 0);
        assert!(p.rapid().is_empty());
        assert_eq!(p.action(), "—");
    }

    #[test]
    fn idle_sticks_and_a_disabled_gyro_do_not_claim_actions_in_test() {
        use padrelay::{axis::Target, calibration::Calibration};
        let mut draft = Profile::default();
        let mut raw = Frame {
            stick_sensors: 3,
            axes: [984, -655, 655, -655, 0, 0],
            gyro: [0.42, -0.37, 0.0],
            gyro_ns: Some(120_000_000),
            ..Default::default()
        };
        let mut p = Preview::new(&draft);
        let update = |p: &mut Preview, f: &Frame, t| {
            let f = Calibration::default().for_mapping(f);
            let s = p.mapper.update(&f, 0, t);
            p.view(s, t);
            p.sense_motion(&f, s.gyro_active);
        };
        update(&mut p, &raw, 0);
        assert_eq!(p.action(), "—");
        assert_eq!(p.describe_input(), "—");
        assert_eq!(p.axes, [0; 6]);
        raw.buttons = 1 << 27;
        update(&mut p, &raw, 8);
        assert_eq!(p.action(), "Right stick");
        raw.buttons = 0;
        update(&mut p, &raw, 300);
        assert_eq!(p.action(), "—");
        let mut g = draft.layout.axis(0, 6);
        g.target = Target::RightStick;
        g.activation = "lb".parse().unwrap();
        draft.layout.set_axis(0, 6, g).unwrap();
        let mut p = Preview::new(&draft);
        update(&mut p, &raw, 0);
        assert_eq!(p.describe_input(), "—");
        raw.buttons = 1 << 4;
        raw.gyro_ns = Some(125_000_000);
        update(&mut p, &raw, 5);
        assert!(p.describe_input().contains("Gyro"));
        assert!(p.action().contains("Right stick"));
        update(&mut p, &raw, 90);
        assert!(!p.describe_input().contains("Gyro"));
        assert!(!p.action().contains("stick"));
    }

    #[test]
    fn visible_taps_do_not_keep_game_input_active() {
        let mut p = Preview::new(&Profile::default());
        let down = p.mapper.update(&Frame::default(), 1, 90);
        p.view(down, 90);
        let up = p.mapper.update(&Frame::default(), 0, 91);
        p.view(up, 91);
        assert!(up.actions.is_empty());
        assert_eq!(p.last, 0);
        assert_eq!(p.describe_input(), "A");
        assert_eq!(p.action(), "A");
        p.view(up, 300);
        assert_eq!(p.describe_input(), "—");
        assert_eq!(p.action(), "—");
        p.view(
            Sample {
                motion: [1, 0],
                ..Default::default()
            },
            400,
        );
        assert_eq!(p.action(), "Mouse");
        p.view(Sample::default(), 610);
        assert_eq!(p.action(), "—");
    }

    #[test]
    fn the_list_names_each_press_once_and_leaves_idle_touches_out() {
        let mut draft = Profile::default();
        let n = draft.layout.add_layer("Mouse", 19, true, 0).unwrap();
        draft.layout.set_digital(
            0,
            16,
            Binding {
                output: actions::index("key-67").unwrap(),
                also: actions::index("key-162").unwrap(),
                ..Default::default()
            },
        );
        let l = &draft.layout;
        assert_eq!(press(l, 0, 0), Some(("A", "A".into())));
        assert_eq!(press(l, 0, 16), Some(("L4", "Ctrl + C".into())));
        assert_eq!(press(l, 0, 15), Some(("R4", "Nothing".into())));
        assert_eq!(press(l, 0, 22), Some(("L2", "LT".into())));
        // The switch is noted when its set comes on. A resting finger never is.
        for id in [19, 24, 26, 30, 40] {
            assert_eq!(press(l, 0, id), None, "{}", NAMES[id]);
        }
        assert_eq!(l.switch(n).map(shortcut_buttons), Some("Quick".into()));
        let mut p = Preview::new(&draft);
        for (ms, mask) in [(0, 1), (10, 1), (20, 0), (30, 1 | 1 << 16)] {
            let s = p.mapper.update(&Frame::default(), mask, ms);
            p.note_presses(l, &s);
            p.view(s, ms);
        }
        let names: Vec<_> = p.log.iter().map(|row| row.button.as_str()).collect();
        assert_eq!(names, ["L4", "A", "A"]);
        for _ in 0..9 {
            p.note("A", "A".into());
        }
        assert_eq!(p.log.len(), LOG);
    }

    #[test]
    fn queued_timestamps_keep_a_short_tap_and_a_latched_hold_distinct() {
        let mut draft = Profile::default();
        draft.layout.add_layer("Orbit", 8, true, 250).unwrap();
        for (held, layer) in [(245, 0), (250, 1), (320, 1)] {
            let mut p = Preview::new(&draft);
            let press = p.edge_time(490, held + 10);
            p.mapper.update(&Frame::default(), 1 << 8, press);
            let release = p.edge_time(490, 10);
            let s = p.mapper.update(&Frame::default(), 0, release);
            assert_eq!(s.layer, layer);
            assert_eq!(s.actions.contains(9), layer == 0);
            assert_eq!(p.edge_time(490, 500), release);
        }
    }

    #[test]
    fn rapid_trigger_readout_holds_through_off_phases() {
        let mut draft = Profile::default();
        draft.layout.set_digital(
            0,
            22,
            Binding {
                output: 16,
                mode: Mode::Rapid,
                rate: 1,
                ..Default::default()
            },
        );
        let mut p = Preview::new(&draft);
        p.toggle_input(22);
        for ms in [0, 650, 980, 1010, 1810] {
            let (f, digital) = p.diagram_frame(&draft.layout);
            let s = p.mapper.update(&f, digital, ms);
            assert_eq!(s.axes[4] != 0, ms % 1000 < 500);
            p.view(s, ms);
            assert!(p.action().contains("LT"), "{}", p.action());
            assert!(p.meters().contains("L2 turbo"));
            assert!(p.rapid().ends_with(if ms < 1000 { "1" } else { "2" }));
        }
        p.toggle_input(22);
        let (f, digital) = p.diagram_frame(&draft.layout);
        let s = p.mapper.update(&f, digital, 1840);
        p.view(s, 1840);
        assert!(p.rapid().is_empty());
        assert!(p.meters().contains("L2 0%"));
        assert!(p.action() == "—");
    }
}
