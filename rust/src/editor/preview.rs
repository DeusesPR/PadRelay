use super::*;
use padrelay::{input::Frame, profiles::Profile, runtime::Sample};

pub(super) struct Preview {
    mapper: Mapper,
    pub sim: u64,
    pub assisted: u64,
    pub last: u64,
    pub layer: usize,
    started: Instant,
    release_at: Option<u64>,
    visible: Outputs,
    recent: u64,
    axes: [i16; 6],
    count: u64,
    rate_mask: u32,
    first_count: u64,
    held_repeats: Outputs,
}

impl Preview {
    pub fn new(draft: &Profile) -> Self {
        Self {
            mapper: Mapper::new(&draft.layout, draft.tuning.clone()),
            sim: 0,
            assisted: 0,
            last: 0,
            layer: 0,
            started: Instant::now(),
            release_at: None,
            visible: Outputs::default(),
            recent: 0,
            axes: [0; 6],
            count: 0,
            rate_mask: 0,
            first_count: 0,
            held_repeats: Outputs::default(),
        }
    }
    pub(super) fn toggle_input(&mut self, id: usize) {
        let bit = 1u64 << id;
        if self.assisted & bit != 0 {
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
            self.assisted = s.mask();
            self.release_at = s.toggle.then(|| self.now() + s.hold_ms as u64 + 50);
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.sim != 0
            || self.assisted != 0
            || self.release_at.is_some()
            || !self.held_repeats.is_empty()
            || !self.visible.is_empty()
    }
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn view(&mut self, s: Sample, now: u64) -> bool {
        let out = s.visible_actions();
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
        let percent = s.axes.map(|v| (v as i32 * 100 / 32767) as i16);
        if percent != self.axes {
            self.axes = percent;
            update = true;
        }
        update
    }

    fn rapid(&self) -> String {
        if self.held_repeats.is_empty() {
            return String::new();
        }
        let hz = if self.rate_mask.count_ones() == 1 {
            format!("{}/s", self.rate_mask.trailing_zeros())
        } else {
            "mixed rates".into()
        };
        format!(
            "Rapid  ·  {hz}     Presses  {}",
            self.count.saturating_sub(self.first_count)
        )
    }
    fn action(&self) -> String {
        let mut names = self
            .visible
            .iter()
            .map(|n| OUTPUT[n as usize])
            .collect::<Vec<_>>();
        if self.axes[0] != 0 || self.axes[1] != 0 {
            names.push("Xbox left stick");
        }
        if self.axes[2] != 0 || self.axes[3] != 0 {
            names.push("Xbox right stick");
        }
        if names.is_empty() {
            "—".into()
        } else {
            names.join(" + ")
        }
    }
}

impl Editor {
    pub(super) fn example(&mut self, w: &App) {
        let n = w.get_example() as usize;
        let Some(switch) = self.book.profile().layout.switch(n) else {
            return;
        };
        self.preview.try_switch(switch);
        self.simulate(w);
    }
    pub(super) fn simulate(&mut self, w: &App) {
        self.preview_frame(w, &self.snapshot.frames[self.slot].unwrap_or_default());
    }
    pub(super) fn preview_frame(&mut self, w: &App, frame: &Frame) {
        let p = &mut self.preview;
        let now = p.now();
        if p.release_at.is_some_and(|end| now >= end) {
            p.release_at = None;
            p.assisted = 0;
            w.set_simulating_switch(false);
        }
        let held = self
            .book
            .profile()
            .layout
            .switch(w.get_example() as usize)
            .is_some_and(|s| p.switch_held(s));
        if w.get_simulating_switch() != held {
            w.set_simulating_switch(held);
        }
        let before = (p.layer, p.last);
        let corrected = self.book.library.calibration[self.slot].apply(frame);
        let sample = p.mapper.update(&corrected, p.sim | p.assisted, now);
        if !p.view(sample, now) {
            return;
        }
        let [lx, ly, rx, ry, lt, rt] = p.axes;
        w.set_meters(format!("L2 {lt}%   ·   R2 {rt}%\nLS {lx}, {ly}   ·   RS {rx}, {ry}").into());
        w.set_result(p.action().into());
        w.set_count(p.rapid().into());
        if before.1 != p.last {
            w.set_input(describe(p.last, &NAMES));
        }
        if before.0 != p.layer {
            let layer = p.layer;
            let title = if layer == 0 {
                "Base controls".to_owned()
            } else {
                self.book.profile().layout.names()[layer].clone()
            };
            w.set_live_set(title.into());
            self.shortcut_hint(w);
            self.on_switch(w, self.slot, self.book.current, before.0, layer, true);
        }
        if before.0 != self.preview.layer {
            self.map(w);
        } else if before.1 != self.preview.last {
            self.light(w, before.1 ^ self.preview.last);
        }
    }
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
        assert!(p.action().contains("Xbox X"));
        assert!(p.action().contains("Key '"));
        assert_eq!(p.rapid(), "Rapid  ·  1/s     Presses  1");
        let s = p.mapper.update(&Frame::default(), 1 << 16, 800);
        p.view(s, 800);
        assert_eq!(p.layer, 0);
        assert!(p.rapid().is_empty());
        assert_eq!(p.action(), "—");
    }
}
